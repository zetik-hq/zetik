//! Minimal blocking HTTP/1.1 client for the loopback `zetik-edge` API.

// Rust guideline compliant 2026-12-12

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use crate::error::{OsError, io_context};

/// Largest edge response (headers and body) the client buffers, in bytes.
pub const MAX_EDGE_RESPONSE_BYTES: u64 = 1024 * 1024;

/// Default loopback port of the `zetik-edge` HTTP API.
pub const DEFAULT_EDGE_PORT: u16 = 4175;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

/// Loopback socket address of the local `zetik-edge` API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EdgeEndpoint {
    addr: SocketAddr,
}

impl EdgeEndpoint {
    /// Wraps `addr`, refusing any address that is not loopback.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::NonLoopbackEndpoint`] for non-loopback addresses.
    pub fn new(addr: SocketAddr) -> Result<Self, OsError> {
        if addr.ip().is_loopback() {
            Ok(Self { addr })
        } else {
            Err(OsError::NonLoopbackEndpoint { addr })
        }
    }

    /// Returns the wrapped loopback socket address.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Default for EdgeEndpoint {
    fn default() -> Self {
        Self {
            addr: SocketAddr::from(([127, 0, 0, 1], DEFAULT_EDGE_PORT)),
        }
    }
}

/// Status code and body of one edge HTTP response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeResponse {
    /// HTTP status code.
    pub status: u16,
    /// Decoded response body (chunked transfer encoding removed).
    pub body: Vec<u8>,
}

impl EdgeResponse {
    /// Reports whether the status is in the 2xx range.
    #[must_use]
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Blocking client that sends one request per loopback TCP connection.
#[derive(Debug, Clone)]
pub struct EdgeClient {
    endpoint: EdgeEndpoint,
    timeout: Duration,
}

impl EdgeClient {
    /// Creates a client for `endpoint` with a five-second I/O timeout.
    #[must_use]
    pub fn new(endpoint: EdgeEndpoint) -> Self {
        Self {
            endpoint,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// Returns the client with a different connect, read, and write timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Returns the endpoint this client talks to.
    #[must_use]
    pub fn endpoint(&self) -> EdgeEndpoint {
        self.endpoint
    }

    /// Sends `GET path`, with an optional bearer credential.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidValue`] for an unsafe path or credential,
    /// [`OsError::Io`] on socket failures, [`OsError::InputTooLarge`] past
    /// [`MAX_EDGE_RESPONSE_BYTES`], or [`OsError::EdgeProtocol`] for an
    /// unreadable response.
    pub fn get(&self, path: &str, bearer: Option<&str>) -> Result<EdgeResponse, OsError> {
        self.send("GET", path, None, bearer)
    }

    /// Sends `POST path` with `body` of type `content_type`.
    ///
    /// # Errors
    ///
    /// Same failures as [`EdgeClient::get`], plus an unsafe `content_type`.
    pub fn post(
        &self,
        path: &str,
        content_type: &str,
        body: &[u8],
        bearer: Option<&str>,
    ) -> Result<EdgeResponse, OsError> {
        self.send("POST", path, Some((content_type, body)), bearer)
    }

    fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<(&str, &[u8])>,
        bearer: Option<&str>,
    ) -> Result<EdgeResponse, OsError> {
        if !path.starts_with('/') || !is_header_safe(path) || path.contains(' ') {
            return Err(OsError::InvalidValue {
                what: "edge request path",
                reason: "must start with '/' and hold only visible ASCII".to_owned(),
            });
        }
        let addr = self.endpoint.addr;
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAccept: application/json\r\n"
        );
        if let Some(credential) = bearer {
            if credential.is_empty() || !is_header_safe(credential) {
                return Err(OsError::InvalidValue {
                    what: "edge bearer credential",
                    reason: "must be non-empty visible ASCII".to_owned(),
                });
            }
            request.push_str("Authorization: Bearer ");
            request.push_str(credential);
            request.push_str("\r\n");
        }
        let payload: &[u8] = match body {
            Some((content_type, bytes)) => {
                if !is_header_safe(content_type) {
                    return Err(OsError::InvalidValue {
                        what: "edge content type",
                        reason: "must hold only visible ASCII".to_owned(),
                    });
                }
                request.push_str("Content-Type: ");
                request.push_str(content_type);
                request.push_str("\r\nContent-Length: ");
                request.push_str(&bytes.len().to_string());
                request.push_str("\r\n");
                bytes
            }
            None => &[],
        };
        request.push_str("\r\n");

        let context = || format!("talking to zetik-edge at {addr}");
        let mut stream =
            TcpStream::connect_timeout(&addr, self.timeout).map_err(io_context(context()))?;
        stream
            .set_read_timeout(Some(self.timeout))
            .map_err(io_context(context()))?;
        stream
            .set_write_timeout(Some(self.timeout))
            .map_err(io_context(context()))?;
        stream
            .write_all(request.as_bytes())
            .map_err(io_context(context()))?;
        stream.write_all(payload).map_err(io_context(context()))?;
        stream.flush().map_err(io_context(context()))?;

        let mut raw = Vec::new();
        stream
            .take(MAX_EDGE_RESPONSE_BYTES + 1)
            .read_to_end(&mut raw)
            .map_err(io_context(context()))?;
        if u64::try_from(raw.len()).unwrap_or(u64::MAX) > MAX_EDGE_RESPONSE_BYTES {
            return Err(OsError::InputTooLarge {
                what: "edge HTTP response",
                limit: MAX_EDGE_RESPONSE_BYTES,
            });
        }
        parse_response(&raw)
    }
}

fn is_header_safe(value: &str) -> bool {
    value.bytes().all(|b| (0x20..0x7f).contains(&b))
}

fn protocol(reason: &str) -> OsError {
    OsError::EdgeProtocol {
        reason: reason.to_owned(),
    }
}

fn parse_response(raw: &[u8]) -> Result<EdgeResponse, OsError> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| protocol("missing end of headers"))?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| protocol("non-UTF-8 headers"))?;
    let rest = &raw[split + 4..];
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().unwrap_or_default();
    if !version.starts_with("HTTP/1.") {
        return Err(protocol("not an HTTP/1.x response"));
    }
    let status = parts
        .next()
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| protocol("invalid status code"))?;

    let mut content_length = None;
    let mut chunked = false;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Err(protocol("malformed header line"));
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            content_length = Some(
                value
                    .parse::<usize>()
                    .map_err(|_| protocol("invalid Content-Length"))?,
            );
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.eq_ignore_ascii_case("chunked");
        }
    }

    let body = if chunked {
        decode_chunked(rest)?
    } else if let Some(length) = content_length {
        rest.get(..length)
            .ok_or_else(|| protocol("body shorter than Content-Length"))?
            .to_vec()
    } else {
        rest.to_vec()
    };
    Ok(EdgeResponse { status, body })
}

fn decode_chunked(mut input: &[u8]) -> Result<Vec<u8>, OsError> {
    let mut body = Vec::new();
    loop {
        let line_end = input
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| protocol("truncated chunk size"))?;
        let size_line =
            std::str::from_utf8(&input[..line_end]).map_err(|_| protocol("bad chunk size"))?;
        let size_hex = size_line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size_hex, 16).map_err(|_| protocol("bad chunk size"))?;
        input = &input[line_end + 2..];
        if size == 0 {
            return Ok(body);
        }
        let chunk = input
            .get(..size)
            .ok_or_else(|| protocol("truncated chunk"))?;
        body.extend_from_slice(chunk);
        input = input
            .get(size..)
            .and_then(|tail| tail.strip_prefix(b"\r\n"))
            .ok_or_else(|| protocol("missing chunk terminator"))?;
    }
}
