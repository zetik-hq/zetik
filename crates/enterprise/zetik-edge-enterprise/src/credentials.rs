//! Edge node enrollment, confined credential persistence, and certificate renewal checks.

// Rust guideline compliant 2026-10-09

use std::fmt::{Debug, Formatter};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use http_body_util::{BodyExt as _, Full};
use hyper::body::Bytes;
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_hub::{EnrollEdgeRequest, EnrollEdgeResponse};

use crate::error::EdgeEnterpriseError;

/// Default leaf certificate renewal lead window in seconds (30 days on a 90-day leaf).
pub const DEFAULT_RENEWAL_WINDOW_SECS: u64 = 30 * 86_400;

/// Maximum accepted enrollment HTTP response body size in bytes (128 KiB).
pub const MAX_ENROLL_RESPONSE_BYTES: usize = 128 * 1024;

/// Maximum accepted credentials file size on disk in bytes (128 KiB).
pub const MAX_CREDENTIALS_FILE_BYTES: usize = 128 * 1024;

/// Persisted Edge node mTLS credentials with redacted `Debug` formatting.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeCredentials {
    /// Assigned Hub `edge_node_id`.
    pub edge_node_id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Owning factory site identifier.
    pub site_id: String,
    /// Optional owning production line identifier.
    pub line_id: Option<String>,
    /// Hub internal CA root certificate PEM.
    pub ca_cert_pem: String,
    /// Edge Ed25519 mTLS client certificate PEM.
    pub client_cert_pem: String,
    /// Edge Ed25519 PKCS#8 private key PEM (redacted in `Debug` output).
    pub client_key_pem: String,
    /// RFC 3339 validity end timestamp of `client_cert_pem`.
    pub not_after: String,
    /// Parsed UTC unix epoch seconds of `not_after`.
    pub not_after_unix: i64,
}

impl Debug for EdgeCredentials {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EdgeCredentials")
            .field("edge_node_id", &self.edge_node_id)
            .field("tenant_id", &self.tenant_id)
            .field("site_id", &self.site_id)
            .field("line_id", &self.line_id)
            .field("ca_cert_pem_len", &self.ca_cert_pem.len())
            .field("client_cert_pem_len", &self.client_cert_pem.len())
            .field("client_key_pem", &"[REDACTED]")
            .field("not_after", &self.not_after)
            .field("not_after_unix", &self.not_after_unix)
            .finish()
    }
}

impl EdgeCredentials {
    /// Returns whether the leaf certificate is within `renewal_window_secs` of expiry.
    #[must_use]
    pub fn needs_renewal(&self, now_unix_secs: i64, renewal_window_secs: u64) -> bool {
        let window = i64::try_from(renewal_window_secs).unwrap_or(i64::MAX);
        self.not_after_unix.saturating_sub(now_unix_secs) <= window
    }

    /// Saves credentials atomically to `path` under `confined_root` with owner-only permissions.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError::InvalidInput`] if `path` escapes `confined_root` or
    /// traverses a symlink, or [`EdgeEnterpriseError::Io`] on filesystem failure.
    pub fn save_confined(
        &self,
        confined_root: &Path,
        path: &Path,
    ) -> Result<(), EdgeEnterpriseError> {
        let target = resolve_confined_path(confined_root, path)?;
        let json = serde_json::to_vec_pretty(self)
            .map_err(|err| EdgeEnterpriseError::Io(format!("serialize credentials: {err}")))?;
        write_atomic_secret_file(&target, &json)
    }

    /// Loads persisted credentials from `path` under `confined_root`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError::InvalidInput`] if `path` escapes `confined_root`,
    /// traverses a symlink, or exceeds [`MAX_CREDENTIALS_FILE_BYTES`], or
    /// [`EdgeEnterpriseError::Io`] on read or parse failure.
    pub fn load_confined(confined_root: &Path, path: &Path) -> Result<Self, EdgeEnterpriseError> {
        let target = resolve_confined_path(confined_root, path)?;
        let meta = fs::symlink_metadata(&target)
            .map_err(|err| EdgeEnterpriseError::Io(format!("stat credentials: {err}")))?;
        if meta.file_type().is_symlink() {
            return Err(EdgeEnterpriseError::InvalidInput(
                "credentials path must not be a symlink".to_owned(),
            ));
        }
        let len = usize::try_from(meta.len()).unwrap_or(usize::MAX);
        if len > MAX_CREDENTIALS_FILE_BYTES {
            return Err(EdgeEnterpriseError::InvalidInput(format!(
                "credentials file exceeds {MAX_CREDENTIALS_FILE_BYTES} bytes"
            )));
        }
        let bytes = fs::read(&target)
            .map_err(|err| EdgeEnterpriseError::Io(format!("read credentials: {err}")))?;
        serde_json::from_slice(&bytes)
            .map_err(|err| EdgeEnterpriseError::Io(format!("parse credentials JSON: {err}")))
    }
}

/// Parameters for one-command Edge enrollment against `zetik-hub`.
#[derive(Clone, PartialEq, Eq)]
pub struct EnrollOptions {
    /// Hub HTTP base URL (for example `"http://127.0.0.1:4180"`).
    pub hub_http_url: String,
    /// Single-use enrollment token issued by `zetik-hub` (redacted in `Debug` output).
    pub enrollment_token: String,
    /// Hostname reported by this Edge appliance.
    pub hostname: String,
    /// Human-readable display name for this Edge appliance.
    pub display_name: String,
}

impl Debug for EnrollOptions {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnrollOptions")
            .field("hub_http_url", &self.hub_http_url)
            .field("enrollment_token", &"[REDACTED]")
            .field("hostname", &self.hostname)
            .field("display_name", &self.display_name)
            .finish()
    }
}

/// Redeems a single-use `Enrollment Token` against `zetik-hub` and returns [`EdgeCredentials`].
///
/// # Errors
///
/// Returns [`EdgeEnterpriseError::InvalidInput`] for a malformed URL, or
/// [`EdgeEnterpriseError::Enrollment`] if the Hub rejects the token or returns malformed JSON.
pub async fn enroll_edge_node(
    options: &EnrollOptions,
) -> Result<EdgeCredentials, EdgeEnterpriseError> {
    let trimmed = options.hub_http_url.trim().trim_end_matches('/');
    let authority = trimmed.strip_prefix("http://").ok_or_else(|| {
        EdgeEnterpriseError::InvalidInput(
            "hub_http_url must start with `http://` for direct enrollment".to_owned(),
        )
    })?;
    let host_port = authority.split('/').next().unwrap_or("");
    if host_port.is_empty() {
        return Err(EdgeEnterpriseError::InvalidInput(
            "hub_http_url missing host:port".to_owned(),
        ));
    }

    let req_payload = EnrollEdgeRequest {
        enrollment_token: options.enrollment_token.clone(),
        hostname: options.hostname.clone(),
        display_name: options.display_name.clone(),
    };
    let body_bytes = serde_json::to_vec(&req_payload).map_err(|err| {
        EdgeEnterpriseError::Enrollment(format!("serialize enroll request: {err}"))
    })?;

    let stream = TcpStream::connect(host_port)
        .await
        .map_err(|err| EdgeEnterpriseError::Enrollment(format!("connect {host_port}: {err}")))?;
    let io = TokioIo::new(stream);
    let (mut sender, conn) = http1::handshake(io)
        .await
        .map_err(|err| EdgeEnterpriseError::Enrollment(format!("HTTP handshake: {err}")))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let req = http::Request::builder()
        .method(http::Method::POST)
        .uri("/api/v1/pki/enroll")
        .header(http::header::HOST, host_port)
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(body_bytes)))
        .map_err(|err| EdgeEnterpriseError::Enrollment(format!("build HTTP request: {err}")))?;

    let resp = sender
        .send_request(req)
        .await
        .map_err(|err| EdgeEnterpriseError::Enrollment(format!("send enroll request: {err}")))?;
    let status = resp.status();

    let mut collected = Vec::new();
    let mut body = resp.into_body();
    while let Some(frame_res) = body.frame().await {
        let frame = frame_res
            .map_err(|err| EdgeEnterpriseError::Enrollment(format!("read response body: {err}")))?;
        if let Some(chunk) = frame.data_ref() {
            if collected.len().saturating_add(chunk.len()) > MAX_ENROLL_RESPONSE_BYTES {
                return Err(EdgeEnterpriseError::Enrollment(format!(
                    "enrollment response exceeds {MAX_ENROLL_RESPONSE_BYTES} bytes"
                )));
            }
            collected.extend_from_slice(chunk);
        }
    }

    if !status.is_success() {
        let msg = String::from_utf8_lossy(&collected);
        return Err(EdgeEnterpriseError::Enrollment(format!(
            "Hub rejected enrollment ({status}): {msg}"
        )));
    }

    let parsed: EnrollEdgeResponse = serde_json::from_slice(&collected)
        .map_err(|err| EdgeEnterpriseError::Enrollment(format!("parse enroll response: {err}")))?;
    let not_after_unix = parse_rfc3339_unix_secs(&parsed.not_after)?;

    Ok(EdgeCredentials {
        edge_node_id: parsed.edge_node_id,
        tenant_id: parsed.tenant_id,
        site_id: parsed.site_id,
        line_id: parsed.line_id,
        ca_cert_pem: parsed.ca_cert_pem,
        client_cert_pem: parsed.cert_pem,
        client_key_pem: parsed.private_key_pem,
        not_after: parsed.not_after,
        not_after_unix,
    })
}

/// Parses a UTC RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SSZ`) into Unix epoch seconds.
///
/// # Errors
///
/// Returns [`EdgeEnterpriseError::InvalidInput`] if `timestamp` is not a valid UTC timestamp.
pub fn parse_rfc3339_unix_secs(timestamp: &str) -> Result<i64, EdgeEnterpriseError> {
    let trimmed = timestamp.trim();
    let core = trimmed.strip_suffix('Z').ok_or_else(|| {
        EdgeEnterpriseError::InvalidInput(format!("non-UTC timestamp: {trimmed}"))
    })?;
    let (date_part, time_part) = core.split_once('T').ok_or_else(|| {
        EdgeEnterpriseError::InvalidInput(format!("malformed RFC 3339 timestamp: {trimmed}"))
    })?;
    let mut d_parts = date_part.split('-');
    let year: i64 = d_parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| EdgeEnterpriseError::InvalidInput(format!("invalid year: {trimmed}")))?;
    let month: i64 = d_parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| EdgeEnterpriseError::InvalidInput(format!("invalid month: {trimmed}")))?;
    let day: i64 = d_parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| EdgeEnterpriseError::InvalidInput(format!("invalid day: {trimmed}")))?;

    let time_no_frac = time_part.split('.').next().unwrap_or(time_part);
    let mut t_parts = time_no_frac.split(':');
    let hour: i64 = t_parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| EdgeEnterpriseError::InvalidInput(format!("invalid hour: {trimmed}")))?;
    let minute: i64 = t_parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| EdgeEnterpriseError::InvalidInput(format!("invalid minute: {trimmed}")))?;
    let second: i64 = t_parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| EdgeEnterpriseError::InvalidInput(format!("invalid second: {trimmed}")))?;

    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return Err(EdgeEnterpriseError::InvalidInput(format!(
            "out-of-range RFC 3339 fields: {trimmed}"
        )));
    }

    // Howard Hinnant's days-from-civil algorithm (exact Gregorian calendar).
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Ok(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

pub(crate) fn resolve_confined_path(
    confined_root: &Path,
    path: &Path,
) -> Result<PathBuf, EdgeEnterpriseError> {
    if !confined_root.exists() {
        fs::create_dir_all(confined_root)
            .map_err(|err| EdgeEnterpriseError::Io(format!("create root dir: {err}")))?;
    }
    let canon_root = fs::canonicalize(confined_root)
        .map_err(|err| EdgeEnterpriseError::Io(format!("canonicalize root dir: {err}")))?;

    for comp in path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(EdgeEnterpriseError::InvalidInput(
                "path must not contain `..` parent traversal".to_owned(),
            ));
        }
    }

    let relative = if path.is_absolute() {
        if let Ok(rel) = path.strip_prefix(&canon_root) {
            rel.to_path_buf()
        } else if let Ok(rel) = path.strip_prefix(confined_root) {
            rel.to_path_buf()
        } else {
            return Err(EdgeEnterpriseError::InvalidInput(format!(
                "path `{}` escapes confined root `{}`",
                path.display(),
                canon_root.display()
            )));
        }
    } else {
        path.to_path_buf()
    };

    let normal_parts: Vec<_> = relative
        .components()
        .filter_map(|comp| match comp {
            Component::Normal(part) => Some(part.to_os_string()),
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => None,
        })
        .collect();

    if normal_parts.is_empty() {
        return Err(EdgeEnterpriseError::InvalidInput(
            "target path must name a file".to_owned(),
        ));
    }

    let (dir_parts, file_name) = normal_parts.split_at(normal_parts.len() - 1);
    let mut current = canon_root.clone();
    for part in dir_parts {
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(EdgeEnterpriseError::InvalidInput(format!(
                        "ancestor path `{}` must not be a symlink",
                        current.display()
                    )));
                }
                if !meta.is_dir() {
                    return Err(EdgeEnterpriseError::InvalidInput(format!(
                        "ancestor path `{}` is not a directory",
                        current.display()
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(|create_err| {
                    EdgeEnterpriseError::Io(format!("create parent dir: {create_err}"))
                })?;
            }
            Err(err) => {
                return Err(EdgeEnterpriseError::Io(format!(
                    "inspect parent dir `{}`: {err}",
                    current.display()
                )));
            }
        }
    }

    let canon_parent = fs::canonicalize(&current)
        .map_err(|err| EdgeEnterpriseError::Io(format!("canonicalize parent dir: {err}")))?;
    if !canon_parent.starts_with(&canon_root) {
        return Err(EdgeEnterpriseError::InvalidInput(format!(
            "path `{}` escapes confined root `{}`",
            path.display(),
            canon_root.display()
        )));
    }

    let resolved = canon_parent.join(&file_name[0]);
    if let Ok(meta) = fs::symlink_metadata(&resolved)
        && meta.file_type().is_symlink()
    {
        return Err(EdgeEnterpriseError::InvalidInput(
            "target file must not be a symlink".to_owned(),
        ));
    }
    Ok(resolved)
}

/// Atomically writes `data` to `path` confined under `confined_root` with mode `0600`.
///
/// # Errors
///
/// Returns [`EdgeEnterpriseError::InvalidInput`] if `path` escapes `confined_root` or
/// traverses a symlink, or [`EdgeEnterpriseError::Io`] on filesystem failure.
pub fn persist_confined_secret_file(
    confined_root: &Path,
    path: &Path,
    data: &[u8],
) -> Result<PathBuf, EdgeEnterpriseError> {
    let resolved = resolve_confined_path(confined_root, path)?;
    write_atomic_secret_file(&resolved, data)?;
    Ok(resolved)
}

/// Loads or generates and atomically persists `<db_path>.key` under `confined_root`.
///
/// Ensures composite PQC ledger signing key continuity across Edge process restarts
/// with mode `0600` confinement and symlink rejection.
///
/// # Errors
///
/// Returns [`EdgeEnterpriseError::InvalidInput`] if the derived key path escapes
/// `confined_root` or contains invalid seed bytes, or [`EdgeEnterpriseError::Io`] /
/// [`EdgeEnterpriseError::Crypto`] on filesystem or key derivation failure.
pub fn load_or_generate_signing_key(
    confined_root: &Path,
    db_path: &Path,
) -> Result<CompositeSigningKey, EdgeEnterpriseError> {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(".key");
    let key_path = PathBuf::from(os);
    let resolved = resolve_confined_path(confined_root, &key_path)?;

    if resolved.exists() {
        let bytes = fs::read(&resolved)
            .map_err(|err| EdgeEnterpriseError::Io(format!("read signing key: {err}")))?;
        let seed: [u8; 64] = bytes.try_into().map_err(|_| {
            EdgeEnterpriseError::InvalidInput(
                "signing key seed file must be exactly 64 bytes".to_owned(),
            )
        })?;
        return CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &seed)
            .map_err(|err| EdgeEnterpriseError::Crypto(err.to_string()));
    }

    let mut seed = [0_u8; 64];
    getrandom::fill(&mut seed)
        .map_err(|err| EdgeEnterpriseError::Crypto(format!("generate signing key seed: {err}")))?;
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &seed)
        .map_err(|err| EdgeEnterpriseError::Crypto(err.to_string()))?;
    write_atomic_secret_file(&resolved, &seed)?;
    Ok(key)
}

pub(crate) fn write_atomic_secret_file(
    path: &Path,
    data: &[u8],
) -> Result<(), EdgeEnterpriseError> {
    static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(EdgeEnterpriseError::InvalidInput(
            "target file must not be a symlink".to_owned(),
        ));
    }

    let parent = path.parent().ok_or_else(|| {
        EdgeEnterpriseError::InvalidInput("target path must have a parent directory".to_owned())
    })?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("secret");

    let seq = TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let pid = std::process::id();
    let tmp_path = parent.join(format!(".{file_name}.{pid}.{seq}.tmp"));

    if let Ok(meta) = fs::symlink_metadata(&tmp_path)
        && meta.file_type().is_symlink()
    {
        return Err(EdgeEnterpriseError::InvalidInput(
            "temporary file path must not be a symlink".to_owned(),
        ));
    }

    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }

    let mut file = opts
        .open(&tmp_path)
        .map_err(|err| EdgeEnterpriseError::Io(format!("open temp file: {err}")))?;
    let write_res = file
        .write_all(data)
        .and_then(|()| file.sync_all())
        .map_err(|err| EdgeEnterpriseError::Io(format!("write/fsync temp file: {err}")));
    drop(file);
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(EdgeEnterpriseError::Io(format!("rename temp file: {err}")));
    }
    Ok(())
}
