//! S3 Object Lock export target with AWS Signature Version 4 request signing.
//!
//! The transport is plain HTTP/1.1 over `std::net::TcpStream`, for on-site
//! S3-compatible stores (`MinIO`, Ceph RGW) on a trusted network. Uploads are
//! refused until the caller opts in with
//! [`S3ObjectLockTarget::allow_plain_http`]. `https://` endpoints are refused
//! until the appliance ships a TLS client.

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::fmt::{self, Debug, Formatter, Write as _};
use std::io::{Read as _, Write as _};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use zetik_crypto::{SecretString, compute_hmac_sha256, compute_sha256};

use super::error::DrError;
use super::hex_encode;
use crate::error::io_context;
use crate::paths::validate_file_name;

/// Largest S3 response read back, in bytes.
pub const MAX_S3_RESPONSE_BYTES: u64 = 64 * 1024;

/// Default Object Lock retention, in days.
pub const DEFAULT_S3_RETAIN_DAYS: u32 = 90;

/// Longest accepted Object Lock retention, in days (10 years).
pub const MAX_S3_RETAIN_DAYS: u32 = 3_650;

/// Default connect, read, and write timeout of one upload.
pub const DEFAULT_S3_TIMEOUT: Duration = Duration::from_secs(60);

const MS_PER_DAY: i64 = 86_400_000;
const SERVICE: &str = "s3";
const OBJECT_LOCK_MODE: &str = "COMPLIANCE";

/// An S3 bucket with Object Lock enabled, used as a WORM DR export target.
#[derive(Clone)]
pub struct S3ObjectLockTarget {
    host: String,
    port: u16,
    bucket: String,
    region: String,
    access_key_id: String,
    secret_access_key: SecretString,
    key_prefix: String,
    retain_days: u32,
    timeout: Duration,
    plain_http_allowed: bool,
}

impl Debug for S3ObjectLockTarget {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("S3ObjectLockTarget")
            .field("endpoint", &self.host_header())
            .field("bucket", &self.bucket)
            .field("region", &self.region)
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"[REDACTED]")
            .field("key_prefix", &self.key_prefix)
            .field("retain_days", &self.retain_days)
            .field("timeout", &self.timeout)
            .field("plain_http_allowed", &self.plain_http_allowed)
            .finish_non_exhaustive()
    }
}

/// Outcome of a successful [`S3ObjectLockTarget::put_object_locked`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3PutReceipt {
    /// Object key written in the bucket.
    pub object_key: String,
    /// Object Lock retain-until date sent with the upload (RFC 3339).
    pub retain_until: String,
    /// HTTP status returned by the store.
    pub http_status: u16,
}

impl S3ObjectLockTarget {
    /// Creates a target from an `http://host:port` endpoint and credentials.
    ///
    /// # Errors
    ///
    /// Returns [`DrError::Refused`] for an `https://` endpoint, and
    /// [`DrError::S3`] for a malformed endpoint, bucket, region, or access key id.
    pub fn new(
        endpoint: &str,
        bucket: &str,
        region: &str,
        access_key_id: &str,
        secret_access_key: &str,
    ) -> Result<Self, DrError> {
        if endpoint.starts_with("https://") {
            return Err(DrError::refused(
                "https S3 endpoints need a TLS client, which this build does not ship",
            ));
        }
        let authority = endpoint
            .strip_prefix("http://")
            .ok_or_else(|| DrError::s3("endpoint must start with http://"))?
            .trim_end_matches('/');
        let (host, port) = authority
            .rsplit_once(':')
            .ok_or_else(|| DrError::s3("endpoint must name a port"))?;
        let port = port
            .parse::<u16>()
            .map_err(|_| DrError::s3("endpoint port is invalid"))?;
        let host_ok = !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
        if !host_ok {
            return Err(DrError::s3(
                "endpoint host must be a DNS name or IPv4 address",
            ));
        }
        let bucket_ok = (3..=63).contains(&bucket.len())
            && bucket
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'));
        if !bucket_ok {
            return Err(DrError::s3("bucket name is invalid"));
        }
        let region_ok = !region.is_empty()
            && region.len() <= 32
            && region
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if !region_ok {
            return Err(DrError::s3("region is invalid"));
        }
        let key_ok = !access_key_id.is_empty()
            && access_key_id.len() <= 128
            && access_key_id.bytes().all(|b| b.is_ascii_alphanumeric());
        if !key_ok {
            return Err(DrError::s3("access key id is invalid"));
        }
        if secret_access_key.is_empty() {
            return Err(DrError::s3("secret access key is empty"));
        }
        Ok(Self {
            host: host.to_owned(),
            port,
            bucket: bucket.to_owned(),
            region: region.to_owned(),
            access_key_id: access_key_id.to_owned(),
            secret_access_key: SecretString::new(secret_access_key.to_owned()),
            key_prefix: String::new(),
            retain_days: DEFAULT_S3_RETAIN_DAYS,
            timeout: DEFAULT_S3_TIMEOUT,
            plain_http_allowed: false,
        })
    }

    /// Accepts the unencrypted transport for uploads to this target.
    ///
    /// Without this opt-in, [`Self::put_object_locked`] refuses to connect:
    /// the archive and the request metadata would cross the network in clear.
    #[must_use]
    pub fn allow_plain_http(mut self) -> Self {
        self.plain_http_allowed = true;
        self
    }

    /// Returns whether uploads over plain HTTP were explicitly allowed.
    #[must_use]
    pub fn plain_http_allowed(&self) -> bool {
        self.plain_http_allowed
    }

    /// Sets the Object Lock retention period, in days.
    ///
    /// # Errors
    ///
    /// Returns [`DrError::S3`] for zero or more than [`MAX_S3_RETAIN_DAYS`].
    pub fn with_retain_days(mut self, days: u32) -> Result<Self, DrError> {
        if days == 0 || days > MAX_S3_RETAIN_DAYS {
            return Err(DrError::s3(format!(
                "retention must be 1 to {MAX_S3_RETAIN_DAYS} days"
            )));
        }
        self.retain_days = days;
        Ok(self)
    }

    /// Places objects under `prefix/` in the bucket.
    ///
    /// # Errors
    ///
    /// Returns [`DrError::Os`] when the prefix is not an allowlisted file name.
    pub fn with_key_prefix(mut self, prefix: &str) -> Result<Self, DrError> {
        validate_file_name(prefix, &[])?;
        self.key_prefix = format!("{prefix}/");
        Ok(self)
    }

    /// Sets the connect, read, and write timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Returns the bucket name.
    #[must_use]
    pub fn bucket(&self) -> &str {
        &self.bucket
    }

    fn host_header(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// Uploads `body` as `object_name` under COMPLIANCE-mode Object Lock.
    ///
    /// The request carries `SigV4` `Authorization`, `x-amz-content-sha256`,
    /// `x-amz-checksum-sha256`, and the Object Lock mode and retain-until headers.
    ///
    /// # Errors
    ///
    /// Returns [`DrError::Refused`] unless [`Self::allow_plain_http`] was called,
    /// [`DrError::Os`] for an invalid object name or a network failure,
    /// and [`DrError::S3`] for a malformed or non-2xx response.
    pub fn put_object_locked(
        &self,
        object_name: &str,
        body: &[u8],
        now_unix_ms: i64,
    ) -> Result<S3PutReceipt, DrError> {
        if !self.plain_http_allowed {
            return Err(DrError::refused(
                "S3 export over plain HTTP needs an explicit insecure opt-in",
            ));
        }
        validate_file_name(object_name, &[])?;
        let object_key = format!("{}{object_name}", self.key_prefix);
        let canonical_uri = format!("/{}/{object_key}", self.bucket);
        let now = zetik_edge::format_unix_ms_rfc3339(now_unix_ms);
        let (date_stamp, amz_date) = amz_timestamps(&now);
        let retain_until = zetik_edge::format_unix_ms_rfc3339(
            now_unix_ms.saturating_add(i64::from(self.retain_days).saturating_mul(MS_PER_DAY)),
        );
        let payload_digest = compute_sha256(body);

        let mut headers = BTreeMap::new();
        headers.insert("host".to_owned(), self.host_header());
        headers.insert(
            "x-amz-checksum-sha256".to_owned(),
            BASE64.encode(payload_digest),
        );
        headers.insert(
            "x-amz-content-sha256".to_owned(),
            hex_encode(&payload_digest),
        );
        headers.insert("x-amz-date".to_owned(), amz_date.clone());
        headers.insert(
            "x-amz-object-lock-mode".to_owned(),
            OBJECT_LOCK_MODE.to_owned(),
        );
        headers.insert(
            "x-amz-object-lock-retain-until-date".to_owned(),
            retain_until.clone(),
        );
        let authorization = sigv4_authorization(&SigV4Request {
            access_key_id: &self.access_key_id,
            secret_access_key: self.secret_access_key.as_str(),
            region: &self.region,
            method: "PUT",
            canonical_uri: &canonical_uri,
            headers: &headers,
            payload_sha256_hex: &hex_encode(&payload_digest),
            date_stamp: &date_stamp,
            amz_date: &amz_date,
        });

        let mut request = format!("PUT {canonical_uri} HTTP/1.1\r\n");
        for (name, value) in &headers {
            let _ = write!(request, "{name}: {value}\r\n");
        }
        let _ = write!(
            request,
            "authorization: {authorization}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            body.len()
        );
        let (status, response_body) = self.exchange(request.as_bytes(), body)?;
        if !(200..300).contains(&status) {
            return Err(DrError::s3(format!(
                "PUT {object_key} returned HTTP {status}: {}",
                String::from_utf8_lossy(&response_body)
                    .chars()
                    .take(256)
                    .collect::<String>()
            )));
        }
        Ok(S3PutReceipt {
            object_key,
            retain_until,
            http_status: status,
        })
    }

    fn exchange(&self, head: &[u8], body: &[u8]) -> Result<(u16, Vec<u8>), DrError> {
        let context = || format!("talking to S3 at {}", self.host_header());
        let addr = (self.host.as_str(), self.port)
            .to_socket_addrs()
            .map_err(io_context(context()))?
            .next()
            .ok_or_else(|| DrError::s3("endpoint host did not resolve"))?;
        let mut stream =
            TcpStream::connect_timeout(&addr, self.timeout).map_err(io_context(context()))?;
        stream
            .set_read_timeout(Some(self.timeout))
            .map_err(io_context(context()))?;
        stream
            .set_write_timeout(Some(self.timeout))
            .map_err(io_context(context()))?;
        stream.write_all(head).map_err(io_context(context()))?;
        stream.write_all(body).map_err(io_context(context()))?;
        stream.flush().map_err(io_context(context()))?;
        let mut raw = Vec::new();
        stream
            .take(MAX_S3_RESPONSE_BYTES + 1)
            .read_to_end(&mut raw)
            .map_err(io_context(context()))?;
        if u64::try_from(raw.len()).unwrap_or(u64::MAX) > MAX_S3_RESPONSE_BYTES {
            return Err(crate::error::OsError::InputTooLarge {
                what: "S3 HTTP response",
                limit: MAX_S3_RESPONSE_BYTES,
            }
            .into());
        }
        parse_status(&raw)
    }
}

fn parse_status(raw: &[u8]) -> Result<(u16, Vec<u8>), DrError> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| DrError::s3("response has no end of headers"))?;
    let head = std::str::from_utf8(&raw[..split])
        .map_err(|_| DrError::s3("response headers are not UTF-8"))?;
    let status_line = head.split("\r\n").next().unwrap_or_default();
    let mut parts = status_line.splitn(3, ' ');
    if !parts.next().unwrap_or_default().starts_with("HTTP/1.") {
        return Err(DrError::s3("response is not HTTP/1.x"));
    }
    let status = parts
        .next()
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| DrError::s3("response status code is invalid"))?;
    Ok((status, raw[split + 4..].to_vec()))
}

/// Splits `YYYY-MM-DDTHH:MM:SS.mmmZ` into the `SigV4` date stamp and `x-amz-date`.
fn amz_timestamps(rfc3339: &str) -> (String, String) {
    let digits: String = rfc3339
        .chars()
        .take(19)
        .filter(char::is_ascii_digit)
        .collect();
    let date_stamp = digits.get(..8).unwrap_or_default().to_owned();
    let time = digits.get(8..).unwrap_or_default();
    (date_stamp.clone(), format!("{date_stamp}T{time}Z"))
}

struct SigV4Request<'a> {
    access_key_id: &'a str,
    secret_access_key: &'a str,
    region: &'a str,
    method: &'a str,
    canonical_uri: &'a str,
    headers: &'a BTreeMap<String, String>,
    payload_sha256_hex: &'a str,
    date_stamp: &'a str,
    amz_date: &'a str,
}

/// Computes an AWS Signature Version 4 `Authorization` header value.
fn sigv4_authorization(req: &SigV4Request<'_>) -> String {
    let mut canonical_headers = String::new();
    let mut signed_headers = Vec::new();
    for (name, value) in req.headers {
        let _ = writeln!(canonical_headers, "{name}:{}", value.trim());
        signed_headers.push(name.as_str());
    }
    let signed_headers = signed_headers.join(";");
    let canonical_request = format!(
        "{}\n{}\n\n{canonical_headers}\n{signed_headers}\n{}",
        req.method, req.canonical_uri, req.payload_sha256_hex
    );
    let scope = format!("{}/{}/{SERVICE}/aws4_request", req.date_stamp, req.region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{scope}\n{}",
        req.amz_date,
        hex_encode(&compute_sha256(canonical_request.as_bytes()))
    );
    let initial = SecretString::new(format!("AWS4{}", req.secret_access_key));
    let k_date = compute_hmac_sha256(initial.as_str().as_bytes(), req.date_stamp.as_bytes());
    let k_region = compute_hmac_sha256(&k_date, req.region.as_bytes());
    let k_service = compute_hmac_sha256(&k_region, SERVICE.as_bytes());
    let k_signing = compute_hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_encode(&compute_hmac_sha256(&k_signing, string_to_sign.as_bytes()));
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        req.access_key_id
    )
}
