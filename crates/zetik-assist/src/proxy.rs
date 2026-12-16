//! Outbound TCP and corporate HTTP `CONNECT` proxy connector for `zetik-assist`.

// Rust guideline compliant 2026-12-08

use std::net::SocketAddr;

use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;

use crate::error::AssistError;

/// Maximum header lines accepted from an HTTP `CONNECT` proxy response.
///
/// Prevents unbounded memory consumption from a misbehaving or hostile proxy.
const MAX_PROXY_HEADER_LINES: usize = 64;

/// Configuration for traversing a corporate HTTP `CONNECT` proxy on outbound port 443.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpProxyConfig {
    /// Socket address of the HTTP `CONNECT` proxy server.
    pub addr: SocketAddr,
    /// Optional pre-encoded `Proxy-Authorization` header value (e.g. `"Basic ..."`).
    pub basic_auth_header: Option<String>,
}

impl std::fmt::Debug for HttpProxyConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpProxyConfig")
            .field("addr", &self.addr)
            .field(
                "basic_auth_header",
                &self.basic_auth_header.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Opens an outbound TCP stream to `target_host:target_port`, optionally via an HTTP `CONNECT` proxy.
///
/// # Errors
///
/// Returns [`AssistError::Io`] if TCP connection fails or [`AssistError::Proxy`] if the
/// HTTP `CONNECT` proxy rejects the tunnel request.
pub(crate) async fn connect_tcp_or_proxy(
    target_host: &str,
    target_port: u16,
    proxy: Option<&HttpProxyConfig>,
) -> Result<TcpStream, AssistError> {
    let Some(proxy_cfg) = proxy else {
        return TcpStream::connect((target_host, target_port))
            .await
            .map_err(|err| AssistError::Io(err.to_string()));
    };

    let mut stream = TcpStream::connect(proxy_cfg.addr)
        .await
        .map_err(|err| AssistError::Proxy(format!("connect to proxy failed: {err}")))?;

    let mut req = format!(
        "CONNECT {target_host}:{target_port} HTTP/1.1\r\nHost: {target_host}:{target_port}\r\n"
    );
    if let Some(auth) = &proxy_cfg.basic_auth_header {
        use std::fmt::Write as _;
        let _ = write!(req, "Proxy-Authorization: {auth}\r\n");
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .await
        .map_err(|err| AssistError::Proxy(format!("write CONNECT request failed: {err}")))?;
    stream
        .flush()
        .await
        .map_err(|err| AssistError::Proxy(format!("flush CONNECT request failed: {err}")))?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .await
        .map_err(|err| AssistError::Proxy(format!("read CONNECT response failed: {err}")))?;

    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| AssistError::Proxy(format!("malformed proxy status: {status_line:?}")))?;

    if status_code != 200 {
        return Err(AssistError::Proxy(format!(
            "proxy rejected CONNECT with HTTP {status_code}"
        )));
    }

    for _ in 0..MAX_PROXY_HEADER_LINES {
        let mut line = String::new();
        let read = reader
            .read_line(&mut line)
            .await
            .map_err(|err| AssistError::Proxy(format!("read proxy header failed: {err}")))?;
        if read == 0 || line == "\r\n" || line == "\n" {
            return Ok(reader.into_inner());
        }
    }

    Err(AssistError::Proxy(
        "proxy response exceeded maximum header count".to_owned(),
    ))
}
