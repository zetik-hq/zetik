//! Pure-Rust `SigV4` S3 Object Lock WORM client and in-process verification fake.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::fmt::{Debug, Display, Formatter, Write as _};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{head, put};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use http_body_util::{BodyExt as _, Full};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;
use zetik_crypto::{compute_hmac_sha256, compute_sha256, verify_hmac_sha256};

use crate::error::HubError;
use crate::migrations::format_unix_secs_rfc3339;
use crate::tls::build_strict_https_client_config;

/// Default WORM retention period in days (10 years).
///
/// Matches Zetik regulatory retention baseline for pharmaceutical and industrial audit archives.
pub const DEFAULT_WORM_RETENTION_DAYS: u32 = 3_650;

/// Maximum S3 HTTP response body size accepted by the client (32 MiB).
///
/// Checked incrementally before buffering to bound untrusted responses.
pub const MAX_S3_RESPONSE_BODY_BYTES: usize = 32 * 1024 * 1024;

/// Deployment profile governing whether non-production `GOVERNANCE` Object Lock is permitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WormDeploymentProfile {
    /// Production profile enforcing `COMPLIANCE` Object Lock exclusively.
    #[default]
    Production,
    /// Non-production staging or test profile permitting explicit `GOVERNANCE` opt-in.
    NonProduction,
}

/// S3 Object Lock retention mode applied to archived WORM objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ObjectLockMode {
    /// Immutable retention that cannot be shortened or bypassed by any user.
    #[default]
    Compliance,
    /// Retention mode permitted only in non-production staging or test deployments.
    Governance,
}

impl ObjectLockMode {
    /// Returns the canonical S3 header and XML string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Compliance => "COMPLIANCE",
            Self::Governance => "GOVERNANCE",
        }
    }

    /// Parses a canonical S3 Object Lock mode string.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `value` is not `COMPLIANCE` or `GOVERNANCE`.
    pub fn parse(value: &str) -> Result<Self, HubError> {
        match value {
            "COMPLIANCE" => Ok(Self::Compliance),
            "GOVERNANCE" => Ok(Self::Governance),
            other => Err(HubError::InvalidInput(format!(
                "unknown Object Lock mode: {other}"
            ))),
        }
    }
}

impl Display for ObjectLockMode {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Configuration for the pure-Rust `SigV4` S3 Object Lock WORM client.
#[derive(Clone, PartialEq, Eq)]
pub struct S3WormConfig {
    /// Base HTTP or HTTPS endpoint URL (e.g. `https://s3.eu-west-1.amazonaws.com`).
    pub endpoint: String,
    /// AWS region or S3-compatible region identifier (e.g. `eu-west-1` or `us-east-1`).
    pub region: String,
    /// Target S3 bucket configured with Object Lock enabled.
    pub bucket: String,
    /// Access key identifier used in `SigV4` credentials.
    pub access_key_id: String,
    /// Secret access key used for HMAC-SHA256 `SigV4` signing (redacted in `Debug`).
    pub secret_access_key: String,
    /// Deployment profile (`Production` rejects `GOVERNANCE` mode).
    pub deployment_profile: WormDeploymentProfile,
    /// Object Lock retention mode (`Compliance` default).
    pub object_lock_mode: ObjectLockMode,
    /// Object Lock retention period in days (default 3,650 days / 10 years).
    pub retention_days: u32,
    /// Optional PEM-encoded CA certificate bundle for HTTPS endpoints.
    pub ca_pem: Option<String>,
}

impl S3WormConfig {
    /// Creates a production `COMPLIANCE` WORM configuration with 10-year retention.
    #[must_use]
    pub fn production(
        endpoint: impl Into<String>,
        region: impl Into<String>,
        bucket: impl Into<String>,
        access_key_id: impl Into<String>,
        secret_access_key: impl Into<String>,
    ) -> Self {
        Self {
            endpoint: endpoint.into(),
            region: region.into(),
            bucket: bucket.into(),
            access_key_id: access_key_id.into(),
            secret_access_key: secret_access_key.into(),
            deployment_profile: WormDeploymentProfile::Production,
            object_lock_mode: ObjectLockMode::Compliance,
            retention_days: DEFAULT_WORM_RETENTION_DAYS,
            ca_pem: None,
        }
    }

    /// Validates configuration invariants including production `COMPLIANCE` enforcement.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if any required field is empty, `retention_days` is
    /// zero, `endpoint` is malformed, or `Governance` is requested in `Production`.
    pub fn validate(&self) -> Result<(), HubError> {
        let _ = parse_endpoint(&self.endpoint)?;
        if self.region.trim().is_empty() {
            return Err(HubError::InvalidInput(
                "S3 region must not be empty".to_owned(),
            ));
        }
        if self.bucket.trim().is_empty() || self.bucket.contains('/') {
            return Err(HubError::InvalidInput(
                "S3 bucket must be non-empty and contain no slashes".to_owned(),
            ));
        }
        if self.access_key_id.trim().is_empty() {
            return Err(HubError::InvalidInput(
                "S3 access_key_id must not be empty".to_owned(),
            ));
        }
        if self.secret_access_key.trim().is_empty() {
            return Err(HubError::InvalidInput(
                "S3 secret_access_key must not be empty".to_owned(),
            ));
        }
        if self.retention_days == 0 {
            return Err(HubError::InvalidInput(
                "S3 WORM retention_days must be at least 1".to_owned(),
            ));
        }
        if self.deployment_profile == WormDeploymentProfile::Production
            && self.object_lock_mode == ObjectLockMode::Governance
        {
            return Err(HubError::InvalidInput(
                "GOVERNANCE Object Lock mode is forbidden in Production profile; use COMPLIANCE"
                    .to_owned(),
            ));
        }
        Ok(())
    }
}

impl Debug for S3WormConfig {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3WormConfig")
            .field("endpoint", &self.endpoint)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"[REDACTED]")
            .field("deployment_profile", &self.deployment_profile)
            .field("object_lock_mode", &self.object_lock_mode)
            .field("retention_days", &self.retention_days)
            .field("ca_pem", &self.ca_pem.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Metadata returned after uploading a WORM object to S3 Object Lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PutObjectResult {
    /// S3 object key written inside the configured bucket.
    pub key: String,
    /// Entity tag returned by the S3 server.
    pub etag: String,
    /// Active Object Lock mode applied to the object.
    pub retention_mode: ObjectLockMode,
    /// ISO-8601 UTC timestamp until which the object is locked.
    pub retain_until: String,
    /// Lowercase hex `SHA-256` digest of the uploaded object body.
    pub sha256_hex: String,
}

/// Object payload and metadata returned by [`S3WormClient::get_object`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetObjectResult {
    /// Raw object payload bytes.
    pub body: Vec<u8>,
    /// MIME content type returned by S3.
    pub content_type: Option<String>,
    /// Entity tag returned by S3.
    pub etag: Option<String>,
    /// Active Object Lock mode if returned by the server.
    pub retention_mode: Option<ObjectLockMode>,
    /// Active Object Lock retention timestamp if returned by the server.
    pub retain_until: Option<String>,
}

#[derive(Debug, Clone)]
struct ParsedEndpoint {
    is_https: bool,
    host: String,
    port: u16,
    host_header: String,
    base_path: String,
}

fn parse_endpoint(raw: &str) -> Result<ParsedEndpoint, HubError> {
    let trimmed = raw.trim().trim_end_matches('/');
    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(HubError::InvalidInput(format!(
            "S3 endpoint must start with http:// or https://: {raw}"
        )));
    };

    let (authority, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].trim_end_matches('/').to_owned()),
        None => (rest, String::new()),
    };
    if authority.is_empty() {
        return Err(HubError::InvalidInput(format!(
            "S3 endpoint missing host: {raw}"
        )));
    }

    let default_port: u16 = if is_https { 443 } else { 80 };
    let (host, port) = if let Some(bracket_end) = authority.strip_prefix('[') {
        let Some((ipv6_host, after)) = bracket_end.split_once(']') else {
            return Err(HubError::InvalidInput(format!(
                "invalid IPv6 host in S3 endpoint: {raw}"
            )));
        };
        let port = if let Some(port_str) = after.strip_prefix(':') {
            port_str.parse::<u16>().map_err(|_| {
                HubError::InvalidInput(format!("invalid port in S3 endpoint: {raw}"))
            })?
        } else if after.is_empty() {
            default_port
        } else {
            return Err(HubError::InvalidInput(format!(
                "invalid authority in S3 endpoint: {raw}"
            )));
        };
        (ipv6_host.to_owned(), port)
    } else if let Some((h, port_str)) = authority.rsplit_once(':') {
        let port = port_str
            .parse::<u16>()
            .map_err(|_| HubError::InvalidInput(format!("invalid port in S3 endpoint: {raw}")))?;
        (h.to_owned(), port)
    } else {
        (authority.to_owned(), default_port)
    };

    if host.is_empty() {
        return Err(HubError::InvalidInput(format!(
            "empty host in S3 endpoint: {raw}"
        )));
    }

    let host_header = if port == default_port {
        if host.contains(':') {
            format!("[{host}]")
        } else {
            host.clone()
        }
    } else if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    };

    Ok(ParsedEndpoint {
        is_https,
        host,
        port,
        host_header,
        base_path,
    })
}

/// Pure-Rust `SigV4` S3 Object Lock WORM client built on `hyper` and `rustls-pure`.
#[derive(Clone)]
pub struct S3WormClient {
    config: S3WormConfig,
    endpoint: ParsedEndpoint,
}

impl Debug for S3WormClient {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3WormClient")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl S3WormClient {
    /// Validates `config` and constructs a pure-Rust `SigV4` S3 WORM client.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `config` fails validation.
    pub fn new(config: S3WormConfig) -> Result<Self, HubError> {
        config.validate()?;
        let endpoint = parse_endpoint(&config.endpoint)?;
        if endpoint.is_https {
            let _ = build_strict_https_client_config(config.ca_pem.as_deref())?;
        }
        Ok(Self { config, endpoint })
    }

    /// Borrows the active WORM configuration.
    #[must_use]
    pub const fn config(&self) -> &S3WormConfig {
        &self.config
    }

    /// Computes the Object Lock `retain_until` RFC 3339 timestamp for `now_unix_secs`.
    #[must_use]
    pub fn retain_until_for(&self, now_unix_secs: u64) -> String {
        let retention_secs = u64::from(self.config.retention_days).saturating_mul(86_400);
        format_unix_secs_rfc3339(now_unix_secs.saturating_add(retention_secs))
    }

    /// Verifies bucket reachability and credentials with a signed `HeadBucket` request.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Io`] on transport failure, [`HubError::Unauthorized`] on `403`,
    /// [`HubError::NotFound`] on `404`, or [`HubError::Internal`] on unexpected status codes.
    pub async fn head_bucket(&self) -> Result<(), HubError> {
        let path = self.bucket_path();
        let resp = self
            .send_signed("HEAD", &path, "", Vec::new(), Vec::new())
            .await?;
        match resp.status {
            StatusCode::OK => Ok(()),
            StatusCode::FORBIDDEN => Err(HubError::Unauthorized(format!(
                "S3 HeadBucket forbidden: {}",
                resp.body_lossy()
            ))),
            StatusCode::NOT_FOUND => Err(HubError::NotFound(format!(
                "S3 bucket not found: {}",
                self.config.bucket
            ))),
            code => Err(HubError::Io(format!(
                "S3 HeadBucket failed with HTTP {code}: {}",
                resp.body_lossy()
            ))),
        }
    }

    /// Uploads `body` to `key` with S3 Object Lock headers derived from configuration.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for an empty key, [`HubError::Unauthorized`] on `403`,
    /// or [`HubError::Io`] on network or transient S3 error.
    pub async fn put_object(
        &self,
        key: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> Result<PutObjectResult, HubError> {
        let retain_until = self.retain_until_for(now_unix_secs());
        self.put_object_with_retention(
            key,
            content_type,
            body,
            self.config.object_lock_mode,
            &retain_until,
        )
        .await
    }

    /// Uploads `body` to `key` with explicit Object Lock mode and retention date.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `key` is empty or `Governance` is attempted in
    /// `Production`, [`HubError::Unauthorized`] on `403`, or [`HubError::Io`] on S3 error.
    pub async fn put_object_with_retention(
        &self,
        key: &str,
        content_type: &str,
        body: Vec<u8>,
        mode: ObjectLockMode,
        retain_until_rfc3339: &str,
    ) -> Result<PutObjectResult, HubError> {
        let clean_key = key.trim_start_matches('/');
        if clean_key.is_empty() {
            return Err(HubError::InvalidInput(
                "S3 object key must not be empty".to_owned(),
            ));
        }
        if self.config.deployment_profile == WormDeploymentProfile::Production
            && mode == ObjectLockMode::Governance
        {
            return Err(HubError::InvalidInput(
                "GOVERNANCE Object Lock mode is forbidden in Production profile".to_owned(),
            ));
        }

        let sha256_bytes = compute_sha256(&body);
        let sha256_hex = encode_hex(&sha256_bytes);
        let checksum_b64 = BASE64_STANDARD.encode(sha256_bytes);

        let extra_headers = vec![
            ("content-type".to_owned(), content_type.to_owned()),
            ("x-amz-checksum-sha256".to_owned(), checksum_b64),
            (
                "x-amz-object-lock-mode".to_owned(),
                mode.as_str().to_owned(),
            ),
            (
                "x-amz-object-lock-retain-until-date".to_owned(),
                retain_until_rfc3339.to_owned(),
            ),
        ];

        let path = self.object_path(clean_key);
        let resp = self
            .send_signed("PUT", &path, "", extra_headers, body)
            .await?;

        match resp.status {
            StatusCode::OK | StatusCode::CREATED => {
                let etag = resp
                    .headers
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map_or_else(|| format!("\"{sha256_hex}\""), str::to_owned);
                Ok(PutObjectResult {
                    key: clean_key.to_owned(),
                    etag,
                    retention_mode: mode,
                    retain_until: retain_until_rfc3339.to_owned(),
                    sha256_hex,
                })
            }
            StatusCode::FORBIDDEN => Err(HubError::Unauthorized(format!(
                "S3 PutObject forbidden: {}",
                resp.body_lossy()
            ))),
            code => Err(HubError::Io(format!(
                "S3 PutObject failed with HTTP {code}: {}",
                resp.body_lossy()
            ))),
        }
    }

    /// Downloads `key` from the configured S3 bucket with a bounded response cap.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] on `404`, [`HubError::Unauthorized`] on `403`,
    /// or [`HubError::Io`] on network or response-limit failure.
    pub async fn get_object(&self, key: &str) -> Result<GetObjectResult, HubError> {
        let clean_key = key.trim_start_matches('/');
        if clean_key.is_empty() {
            return Err(HubError::InvalidInput(
                "S3 object key must not be empty".to_owned(),
            ));
        }

        let path = self.object_path(clean_key);
        let resp = self
            .send_signed("GET", &path, "", Vec::new(), Vec::new())
            .await?;

        match resp.status {
            StatusCode::OK => {
                let content_type = resp
                    .headers
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                let etag = resp
                    .headers
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                let retention_mode = resp
                    .headers
                    .get("x-amz-object-lock-mode")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| ObjectLockMode::parse(s).ok());
                let retain_until = resp
                    .headers
                    .get("x-amz-object-lock-retain-until-date")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                Ok(GetObjectResult {
                    body: resp.body,
                    content_type,
                    etag,
                    retention_mode,
                    retain_until,
                })
            }
            StatusCode::NOT_FOUND => Err(HubError::NotFound(format!(
                "S3 object not found: {clean_key}"
            ))),
            StatusCode::FORBIDDEN => Err(HubError::Unauthorized(format!(
                "S3 GetObject forbidden: {}",
                resp.body_lossy()
            ))),
            code => Err(HubError::Io(format!(
                "S3 GetObject failed with HTTP {code}: {}",
                resp.body_lossy()
            ))),
        }
    }

    /// Updates or extends the S3 Object Lock retention policy on `key`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `Governance` is attempted in `Production`,
    /// [`HubError::Unauthorized`] on `403` (including `COMPLIANCE` lock violation), or
    /// [`HubError::Io`] on network or S3 error.
    pub async fn put_object_retention(
        &self,
        key: &str,
        mode: ObjectLockMode,
        retain_until_rfc3339: &str,
    ) -> Result<(), HubError> {
        let clean_key = key.trim_start_matches('/');
        if clean_key.is_empty() {
            return Err(HubError::InvalidInput(
                "S3 object key must not be empty".to_owned(),
            ));
        }
        if self.config.deployment_profile == WormDeploymentProfile::Production
            && mode == ObjectLockMode::Governance
        {
            return Err(HubError::InvalidInput(
                "GOVERNANCE Object Lock mode is forbidden in Production profile".to_owned(),
            ));
        }

        let xml_body = format!(
            "<Retention xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Mode>{}</Mode><RetainUntilDate>{}</RetainUntilDate></Retention>",
            mode.as_str(),
            retain_until_rfc3339
        );
        let body_bytes = xml_body.into_bytes();
        let sha256_bytes = compute_sha256(&body_bytes);
        let checksum_b64 = BASE64_STANDARD.encode(sha256_bytes);

        let extra_headers = vec![
            ("content-type".to_owned(), "application/xml".to_owned()),
            ("x-amz-checksum-sha256".to_owned(), checksum_b64),
        ];

        let path = self.object_path(clean_key);
        let resp = self
            .send_signed("PUT", &path, "retention=", extra_headers, body_bytes)
            .await?;

        match resp.status {
            StatusCode::OK | StatusCode::NO_CONTENT => Ok(()),
            StatusCode::FORBIDDEN => Err(HubError::Unauthorized(format!(
                "S3 PutObjectRetention forbidden: {}",
                resp.body_lossy()
            ))),
            StatusCode::NOT_FOUND => Err(HubError::NotFound(format!(
                "S3 object not found for retention update: {clean_key}"
            ))),
            code => Err(HubError::Io(format!(
                "S3 PutObjectRetention failed with HTTP {code}: {}",
                resp.body_lossy()
            ))),
        }
    }

    fn bucket_path(&self) -> String {
        if self.endpoint.base_path.is_empty() {
            format!("/{}", uri_encode_segment(&self.config.bucket))
        } else {
            format!(
                "{}/{}",
                self.endpoint.base_path,
                uri_encode_segment(&self.config.bucket)
            )
        }
    }

    fn object_path(&self, key: &str) -> String {
        let encoded_key = encode_s3_key_path(key);
        format!("{}/{encoded_key}", self.bucket_path())
    }

    async fn send_signed(
        &self,
        method: &str,
        canonical_uri: &str,
        canonical_query: &str,
        extra_headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> Result<RawHttpResponse, HubError> {
        let now_secs = now_unix_secs();
        let (date_stamp, amz_date) = format_amz_timestamps(now_secs);
        let payload_hash_hex = encode_hex(&compute_sha256(&body));

        let mut header_map: BTreeMap<String, String> = BTreeMap::new();
        header_map.insert("host".to_owned(), self.endpoint.host_header.clone());
        header_map.insert("x-amz-content-sha256".to_owned(), payload_hash_hex.clone());
        header_map.insert("x-amz-date".to_owned(), amz_date.clone());
        for (name, value) in extra_headers {
            header_map.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }

        let auth_header = build_sigv4_authorization(
            &self.config.access_key_id,
            &self.config.secret_access_key,
            &self.config.region,
            method,
            canonical_uri,
            canonical_query,
            &header_map,
            &payload_hash_hex,
            &date_stamp,
            &amz_date,
        );

        let request_target = if canonical_query.is_empty() {
            canonical_uri.to_owned()
        } else {
            format!("{canonical_uri}?{canonical_query}")
        };

        let parsed_method = Method::from_bytes(method.as_bytes())
            .map_err(|err| HubError::Internal(format!("invalid HTTP method: {err}")))?;
        let uri: Uri = request_target
            .parse()
            .map_err(|err| HubError::InvalidInput(format!("invalid S3 URI: {err}")))?;

        let mut req_builder = Request::builder().method(parsed_method).uri(uri);
        for (k, v) in &header_map {
            req_builder = req_builder.header(k.as_str(), v.as_str());
        }
        req_builder = req_builder
            .header("authorization", auth_header)
            .header("content-length", body.len().to_string());

        let request = req_builder
            .body(Full::new(Bytes::from(body)))
            .map_err(|err| HubError::Internal(format!("build S3 HTTP request: {err}")))?;

        let tcp = TcpStream::connect((self.endpoint.host.as_str(), self.endpoint.port))
            .await
            .map_err(|err| {
                HubError::Io(format!(
                    "connect S3 {}:{}: {err}",
                    self.endpoint.host, self.endpoint.port
                ))
            })?;

        if self.endpoint.is_https {
            let tls_cfg = build_strict_https_client_config(self.config.ca_pem.as_deref())?;
            let connector = TlsConnector::from(Arc::new(tls_cfg));
            let server_name = rustls_pki_types::ServerName::try_from(self.endpoint.host.clone())
                .map_err(|err| HubError::Tls(format!("invalid S3 TLS server name: {err}")))?;
            let tls_stream = connector
                .connect(server_name, tcp)
                .await
                .map_err(|err| HubError::Tls(format!("S3 TLS handshake failed: {err}")))?;
            execute_http1_request(TokioIo::new(tls_stream), request).await
        } else {
            execute_http1_request(TokioIo::new(tcp), request).await
        }
    }
}

struct RawHttpResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl RawHttpResponse {
    fn body_lossy(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

async fn execute_http1_request<I>(
    io: I,
    request: Request<Full<Bytes>>,
) -> Result<RawHttpResponse, HubError>
where
    I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
{
    let (mut sender, conn) = http1::handshake(io)
        .await
        .map_err(|err| HubError::Io(format!("S3 HTTP/1.1 handshake failed: {err}")))?;

    let conn_task = tokio::spawn(async move {
        let _ = conn.await;
    });

    let response = sender
        .send_request(request)
        .await
        .map_err(|err| HubError::Io(format!("S3 HTTP request failed: {err}")))?;

    let status = response.status();
    let headers = response.headers().clone();
    let mut incoming = response.into_body();
    let mut collected = Vec::new();

    while let Some(frame_res) = incoming.frame().await {
        let frame =
            frame_res.map_err(|err| HubError::Io(format!("read S3 HTTP response frame: {err}")))?;
        if let Some(chunk) = frame.data_ref() {
            if collected.len().saturating_add(chunk.len()) > MAX_S3_RESPONSE_BODY_BYTES {
                conn_task.abort();
                return Err(HubError::Io(format!(
                    "S3 response exceeds maximum size of {MAX_S3_RESPONSE_BODY_BYTES} bytes"
                )));
            }
            collected.extend_from_slice(chunk);
        }
    }

    conn_task.abort();
    Ok(RawHttpResponse {
        status,
        headers,
        body: collected,
    })
}

/// Computes an AWS Signature Version 4 `Authorization` header using `zetik-crypto`.
#[expect(
    clippy::too_many_arguments,
    reason = "SigV4 signing requires explicit AWS request canonicalization inputs"
)]
fn build_sigv4_authorization(
    access_key_id: &str,
    secret_access_key: &str,
    region: &str,
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    headers: &BTreeMap<String, String>,
    payload_sha256_hex: &str,
    date_stamp: &str,
    amz_date: &str,
) -> String {
    let mut canonical_headers = String::new();
    let mut signed_headers = String::new();
    for (idx, (k, v)) in headers.iter().enumerate() {
        let _ = writeln!(&mut canonical_headers, "{k}:{v}");
        if idx > 0 {
            signed_headers.push(';');
        }
        signed_headers.push_str(k);
    }

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_sha256_hex}"
    );
    let canonical_request_hash = encode_hex(&compute_sha256(canonical_request.as_bytes()));
    let credential_scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign =
        format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{canonical_request_hash}");

    let signing_key = derive_sigv4_signing_key(secret_access_key, date_stamp, region, "s3");
    let signature_bytes = compute_hmac_sha256(&signing_key, string_to_sign.as_bytes());
    let signature_hex = encode_hex(&signature_bytes);

    format!(
        "AWS4-HMAC-SHA256 Credential={access_key_id}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature_hex}"
    )
}

fn derive_sigv4_signing_key(
    secret_access_key: &str,
    date_stamp: &str,
    region: &str,
    service: &str,
) -> [u8; 32] {
    let initial_key = format!("AWS4{secret_access_key}");
    let k_date = compute_hmac_sha256(initial_key.as_bytes(), date_stamp.as_bytes());
    let k_region = compute_hmac_sha256(&k_date, region.as_bytes());
    let k_service = compute_hmac_sha256(&k_region, service.as_bytes());
    compute_hmac_sha256(&k_service, b"aws4_request")
}

fn format_amz_timestamps(unix_secs: u64) -> (String, String) {
    let rfc = format_unix_secs_rfc3339(unix_secs);
    // rfc is YYYY-MM-DDTHH:MM:SSZ (20 ASCII chars)
    let date_stamp = format!("{}{}{}", &rfc[0..4], &rfc[5..7], &rfc[8..10]);
    let amz_date = format!(
        "{date_stamp}T{}{}{}Z",
        &rfc[11..13],
        &rfc[14..16],
        &rfc[17..19]
    );
    (date_stamp, amz_date)
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_u64, |d| d.as_secs())
}

fn encode_s3_key_path(key: &str) -> String {
    key.split('/')
        .map(uri_encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn uri_encode_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let is_unreserved =
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(char::from(byte));
        } else {
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

// ============================================================================
// In-process S3 Object Lock WORM fake server for deterministic CI verification
// ============================================================================

#[derive(Debug, Clone)]
struct FakeStoredObject {
    body: Vec<u8>,
    content_type: String,
    etag: String,
    retention_mode: ObjectLockMode,
    retain_until: String,
}

struct FakeS3State {
    region: String,
    bucket: String,
    access_key_id: String,
    secret_access_key: String,
    objects: BTreeMap<String, FakeStoredObject>,
    remaining_transient_put_failures: usize,
    put_request_count: usize,
}

impl Debug for FakeS3State {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeS3State")
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"[REDACTED]")
            .field("object_count", &self.objects.len())
            .field(
                "remaining_transient_put_failures",
                &self.remaining_transient_put_failures,
            )
            .field("put_request_count", &self.put_request_count)
            .finish()
    }
}

/// Snapshot of an object stored inside [`S3WormFakeHandle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeWormObjectInfo {
    /// S3 object key.
    pub key: String,
    /// Stored byte length.
    pub size_bytes: usize,
    /// Active Object Lock mode.
    pub retention_mode: ObjectLockMode,
    /// Active RFC 3339 retention expiry timestamp.
    pub retain_until: String,
    /// Entity tag assigned to the object.
    pub etag: String,
}

/// Running in-process S3 Object Lock fake verifying `SigV4` and `COMPLIANCE` immutability.
pub struct S3WormFakeHandle {
    local_addr: SocketAddr,
    state: Arc<Mutex<FakeS3State>>,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Debug for S3WormFakeHandle {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3WormFakeHandle")
            .field("local_addr", &self.local_addr)
            .finish_non_exhaustive()
    }
}

impl S3WormFakeHandle {
    /// Starts an in-process S3 Object Lock fake bound to loopback `127.0.0.1:0`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Io`] if binding the loopback TCP listener fails.
    pub async fn start(
        region: impl Into<String>,
        bucket: impl Into<String>,
        access_key_id: impl Into<String>,
        secret_access_key: impl Into<String>,
    ) -> Result<Self, HubError> {
        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .map_err(|err| HubError::Io(format!("bind S3 fake listener: {err}")))?;
        let local_addr = listener
            .local_addr()
            .map_err(|err| HubError::Io(format!("resolve S3 fake local_addr: {err}")))?;

        let state = Arc::new(Mutex::new(FakeS3State {
            region: region.into(),
            bucket: bucket.into(),
            access_key_id: access_key_id.into(),
            secret_access_key: secret_access_key.into(),
            objects: BTreeMap::new(),
            remaining_transient_put_failures: 0,
            put_request_count: 0,
        }));

        let router = Router::new()
            .route("/{bucket}", head(fake_head_bucket))
            .route(
                "/{bucket}/{*key}",
                put(fake_put_object)
                    .get(fake_get_object)
                    .delete(fake_delete_object),
            )
            .with_state(Arc::clone(&state));

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await;
        });

        Ok(Self {
            local_addr,
            state,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            task: Mutex::new(Some(task)),
        })
    }

    /// Returns the base `http://127.0.0.1:<port>` endpoint URL of this fake server.
    #[must_use]
    pub fn endpoint_url(&self) -> String {
        format!("http://{}", self.local_addr)
    }

    /// Injects `count` simulated `503 Service Unavailable` responses on subsequent `PutObject` calls.
    pub fn inject_transient_put_failures(&self, count: usize) {
        if let Ok(mut guard) = self.state.lock() {
            guard.remaining_transient_put_failures = count;
        }
    }

    /// Returns the total number of authenticated `PutObject` attempts observed.
    #[must_use]
    pub fn put_request_count(&self) -> usize {
        self.state.lock().map_or(0, |guard| guard.put_request_count)
    }

    /// Lists metadata for all WORM objects currently persisted in the fake bucket.
    #[must_use]
    pub fn list_objects(&self) -> Vec<FakeWormObjectInfo> {
        let Ok(guard) = self.state.lock() else {
            return Vec::new();
        };
        guard
            .objects
            .iter()
            .map(|(k, obj)| FakeWormObjectInfo {
                key: k.clone(),
                size_bytes: obj.body.len(),
                retention_mode: obj.retention_mode,
                retain_until: obj.retain_until.clone(),
                etag: obj.etag.clone(),
            })
            .collect()
    }

    /// Gracefully shuts down the in-process S3 Object Lock fake server.
    pub async fn shutdown(self) {
        let tx = self.shutdown_tx.lock().ok().and_then(|mut g| g.take());
        if let Some(sender) = tx {
            let _ = sender.send(());
        }
        let handle = self.task.lock().ok().and_then(|mut g| g.take());
        if let Some(join_handle) = handle {
            let _ = join_handle.await;
        }
    }
}

#[derive(serde::Deserialize)]
struct FakePutQuery {
    retention: Option<String>,
}

async fn fake_head_bucket(
    State(state): State<Arc<Mutex<FakeS3State>>>,
    Path(bucket): Path<String>,
    headers: HeaderMap,
) -> Response {
    let canonical_uri = format!("/{}", uri_encode_segment(&bucket));
    if let Err(resp) = verify_fake_sigv4(&state, "HEAD", &canonical_uri, "", &headers, &[]) {
        return resp;
    }
    let Ok(guard) = state.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if guard.bucket != bucket {
        return (StatusCode::NOT_FOUND, "NoSuchBucket").into_response();
    }
    StatusCode::OK.into_response()
}

async fn fake_put_object(
    State(state): State<Arc<Mutex<FakeS3State>>>,
    Path((bucket, key)): Path<(String, String)>,
    Query(query): Query<FakePutQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let canonical_uri = format!(
        "/{}/{}",
        uri_encode_segment(&bucket),
        encode_s3_key_path(&key)
    );
    let is_retention = query.retention.is_some();
    let canonical_query = if is_retention { "retention=" } else { "" };

    if let Err(resp) = verify_fake_sigv4(
        &state,
        "PUT",
        &canonical_uri,
        canonical_query,
        &headers,
        &body,
    ) {
        return resp;
    }

    let Ok(mut guard) = state.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if guard.bucket != bucket {
        return (StatusCode::NOT_FOUND, "NoSuchBucket").into_response();
    }

    if is_retention {
        return handle_fake_put_retention(&mut guard, &key, &body);
    }

    guard.put_request_count = guard.put_request_count.saturating_add(1);
    if guard.remaining_transient_put_failures > 0 {
        guard.remaining_transient_put_failures -= 1;
        return (StatusCode::SERVICE_UNAVAILABLE, "SlowDown").into_response();
    }

    let Some(mode_raw) = headers
        .get("x-amz-object-lock-mode")
        .and_then(|v| v.to_str().ok())
    else {
        return (StatusCode::BAD_REQUEST, "MissingObjectLockMode").into_response();
    };
    let Ok(mode) = ObjectLockMode::parse(mode_raw) else {
        return (StatusCode::BAD_REQUEST, "InvalidObjectLockMode").into_response();
    };
    let Some(retain_until) = headers
        .get("x-amz-object-lock-retain-until-date")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
    else {
        return (StatusCode::BAD_REQUEST, "MissingRetainUntilDate").into_response();
    };

    if let Some(existing) = guard.objects.get(&key)
        && existing.retention_mode == ObjectLockMode::Compliance
    {
        return (
            StatusCode::FORBIDDEN,
            "AccessDenied: object is locked in COMPLIANCE mode",
        )
            .into_response();
    }

    let content_type = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    let etag = format!("\"{}\"", encode_hex(&compute_sha256(&body)));

    guard.objects.insert(
        key,
        FakeStoredObject {
            body: body.to_vec(),
            content_type,
            etag: etag.clone(),
            retention_mode: mode,
            retain_until,
        },
    );

    let mut resp = StatusCode::OK.into_response();
    if let Ok(val) = HeaderValue::from_str(&etag) {
        resp.headers_mut().insert("etag", val);
    }
    resp
}

fn handle_fake_put_retention(state: &mut FakeS3State, key: &str, body: &[u8]) -> Response {
    let body_str = String::from_utf8_lossy(body);
    let Some(new_mode_str) = extract_xml_tag(&body_str, "Mode") else {
        return (StatusCode::BAD_REQUEST, "MalformedXML: missing Mode").into_response();
    };
    let Ok(new_mode) = ObjectLockMode::parse(new_mode_str) else {
        return (StatusCode::BAD_REQUEST, "MalformedXML: invalid Mode").into_response();
    };
    let Some(new_retain_until) = extract_xml_tag(&body_str, "RetainUntilDate") else {
        return (
            StatusCode::BAD_REQUEST,
            "MalformedXML: missing RetainUntilDate",
        )
            .into_response();
    };

    let Some(existing) = state.objects.get_mut(key) else {
        return (StatusCode::NOT_FOUND, "NoSuchKey").into_response();
    };

    if existing.retention_mode == ObjectLockMode::Compliance
        && (new_mode != ObjectLockMode::Compliance
            || new_retain_until < existing.retain_until.as_str())
    {
        return (
            StatusCode::FORBIDDEN,
            "AccessDenied: COMPLIANCE retention cannot be downgraded or shortened",
        )
            .into_response();
    }

    existing.retention_mode = new_mode;
    new_retain_until.clone_into(&mut existing.retain_until);
    StatusCode::OK.into_response()
}

fn extract_xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim())
}

async fn fake_get_object(
    State(state): State<Arc<Mutex<FakeS3State>>>,
    Path((bucket, key)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let canonical_uri = format!(
        "/{}/{}",
        uri_encode_segment(&bucket),
        encode_s3_key_path(&key)
    );
    if let Err(resp) = verify_fake_sigv4(&state, "GET", &canonical_uri, "", &headers, &[]) {
        return resp;
    }

    let Ok(guard) = state.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if guard.bucket != bucket {
        return (StatusCode::NOT_FOUND, "NoSuchBucket").into_response();
    }
    let Some(obj) = guard.objects.get(&key) else {
        return (StatusCode::NOT_FOUND, "NoSuchKey").into_response();
    };

    let mut resp = (StatusCode::OK, obj.body.clone()).into_response();
    if let Ok(ct) = HeaderValue::from_str(&obj.content_type) {
        resp.headers_mut().insert("content-type", ct);
    }
    if let Ok(etag) = HeaderValue::from_str(&obj.etag) {
        resp.headers_mut().insert("etag", etag);
    }
    if let Ok(mode) = HeaderValue::from_str(obj.retention_mode.as_str()) {
        resp.headers_mut().insert("x-amz-object-lock-mode", mode);
    }
    if let Ok(until) = HeaderValue::from_str(&obj.retain_until) {
        resp.headers_mut()
            .insert("x-amz-object-lock-retain-until-date", until);
    }
    resp
}

async fn fake_delete_object(
    State(state): State<Arc<Mutex<FakeS3State>>>,
    Path((bucket, key)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let canonical_uri = format!(
        "/{}/{}",
        uri_encode_segment(&bucket),
        encode_s3_key_path(&key)
    );
    if let Err(resp) = verify_fake_sigv4(&state, "DELETE", &canonical_uri, "", &headers, &[]) {
        return resp;
    }

    let Ok(mut guard) = state.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    if guard.bucket != bucket {
        return (StatusCode::NOT_FOUND, "NoSuchBucket").into_response();
    }
    if let Some(existing) = guard.objects.get(&key)
        && existing.retention_mode == ObjectLockMode::Compliance
    {
        return (
            StatusCode::FORBIDDEN,
            "AccessDenied: COMPLIANCE object cannot be deleted",
        )
            .into_response();
    }
    guard.objects.remove(&key);
    StatusCode::NO_CONTENT.into_response()
}

fn verify_fake_sigv4(
    state: &Arc<Mutex<FakeS3State>>,
    method: &str,
    canonical_uri: &str,
    canonical_query: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<(), Response> {
    let (expected_region, expected_access_key, secret_access_key) = {
        let Ok(guard) = state.lock() else {
            return Err(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        };
        (
            guard.region.clone(),
            guard.access_key_id.clone(),
            guard.secret_access_key.clone(),
        )
    };

    let Some(auth_raw) = headers.get("authorization").and_then(|v| v.to_str().ok()) else {
        return Err((StatusCode::FORBIDDEN, "AccessDenied: missing Authorization").into_response());
    };
    let Some(rest) = auth_raw.strip_prefix("AWS4-HMAC-SHA256 ") else {
        return Err((StatusCode::FORBIDDEN, "InvalidAuthorizationScheme").into_response());
    };

    let mut credential = None;
    let mut signed_headers_raw = None;
    let mut provided_sig_hex = None;
    for part in rest.split(',') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix("Credential=") {
            credential = Some(val);
        } else if let Some(val) = trimmed.strip_prefix("SignedHeaders=") {
            signed_headers_raw = Some(val);
        } else if let Some(val) = trimmed.strip_prefix("Signature=") {
            provided_sig_hex = Some(val);
        }
    }

    let (Some(cred), Some(signed_headers_str), Some(sig_hex)) =
        (credential, signed_headers_raw, provided_sig_hex)
    else {
        return Err((StatusCode::FORBIDDEN, "MalformedAuthorizationHeader").into_response());
    };

    let cred_parts: Vec<&str> = cred.split('/').collect();
    if cred_parts.len() != 5
        || cred_parts[0] != expected_access_key
        || cred_parts[2] != expected_region
        || cred_parts[3] != "s3"
        || cred_parts[4] != "aws4_request"
    {
        return Err((StatusCode::FORBIDDEN, "InvalidAccessKeyId").into_response());
    }
    let date_stamp = cred_parts[1];

    let Some(amz_date) = headers.get("x-amz-date").and_then(|v| v.to_str().ok()) else {
        return Err((StatusCode::FORBIDDEN, "MissingAmzDate").into_response());
    };
    let Some(content_sha256_hdr) = headers
        .get("x-amz-content-sha256")
        .and_then(|v| v.to_str().ok())
    else {
        return Err((StatusCode::FORBIDDEN, "MissingContentSha256").into_response());
    };

    let actual_body_sha256 = compute_sha256(body);
    let actual_body_sha256_hex = encode_hex(&actual_body_sha256);
    if content_sha256_hdr != actual_body_sha256_hex {
        return Err((StatusCode::BAD_REQUEST, "XAmzContentSHA256Mismatch").into_response());
    }

    if let Some(checksum_hdr) = headers
        .get("x-amz-checksum-sha256")
        .and_then(|v| v.to_str().ok())
    {
        let expected_b64 = BASE64_STANDARD.encode(actual_body_sha256);
        if checksum_hdr != expected_b64 {
            return Err((StatusCode::BAD_REQUEST, "BadDigest: checksum mismatch").into_response());
        }
    }

    let mut canonical_headers = String::new();
    for header_name in signed_headers_str.split(';') {
        let Some(val) = headers.get(header_name).and_then(|v| v.to_str().ok()) else {
            return Err((StatusCode::FORBIDDEN, "MissingSignedHeader").into_response());
        };
        let _ = writeln!(&mut canonical_headers, "{header_name}:{}", val.trim());
    }

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers_str}\n{actual_body_sha256_hex}"
    );
    let canonical_request_hash = encode_hex(&compute_sha256(canonical_request.as_bytes()));
    let credential_scope = format!("{date_stamp}/{expected_region}/s3/aws4_request");
    let string_to_sign =
        format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{canonical_request_hash}");

    let signing_key =
        derive_sigv4_signing_key(&secret_access_key, date_stamp, &expected_region, "s3");
    let Some(provided_sig_bytes) = decode_hex(sig_hex) else {
        return Err((StatusCode::FORBIDDEN, "SignatureDoesNotMatch").into_response());
    };
    if !verify_hmac_sha256(&signing_key, string_to_sign.as_bytes(), &provided_sig_bytes) {
        return Err((StatusCode::FORBIDDEN, "SignatureDoesNotMatch").into_response());
    }

    Ok(())
}
