//! Outer TLS 1.3 (`X25519MLKEM768`) + WebSocket byte stream adapter for Yamux.

// Rust guideline compliant 2026-12-08

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use futures_util::io::{AsyncRead, AsyncWrite};
use futures_util::{Sink as _, Stream as _};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, NamedGroup, RootCertStore};
use serde::Deserialize;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::error::AssistError;
use crate::proxy::{HttpProxyConfig, connect_tcp_or_proxy};

/// HTTP header carrying the opaque host extend token on `zetik-relay`.
const EXTEND_TOKEN_HEADER: &str = "x-zetik-extend-token";

/// Owned pure-Rust TLS 1.3 client configuration preferring post-quantum `X25519MLKEM768`.
#[derive(Clone)]
pub struct AssistTlsConfig {
    inner: Arc<ClientConfig>,
}

impl std::fmt::Debug for AssistTlsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssistTlsConfig")
            .field("preferred_kx_group", &self.preferred_kx_group())
            .finish_non_exhaustive()
    }
}

impl AssistTlsConfig {
    /// Builds a pure-Rust TLS 1.3 client configuration trusting the supplied DER root certificates.
    ///
    /// # Errors
    ///
    /// Returns [`AssistError::Tls`] if any DER certificate is invalid or TLS 1.3 setup fails.
    pub fn from_root_certs_der(root_certs_der: &[&[u8]]) -> Result<Self, AssistError> {
        let mut root_certs = RootCertStore::empty();
        for der in root_certs_der {
            root_certs
                .add(CertificateDer::from((*der).to_vec()))
                .map_err(|err| AssistError::Tls(format!("invalid root certificate DER: {err}")))?;
        }
        let provider = Arc::new(rustls_pure::provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|err| AssistError::Tls(err.to_string()))?
            .with_root_certificates(root_certs)
            .with_no_client_auth();
        Ok(Self {
            inner: Arc::new(config),
        })
    }

    /// Returns the preferred post-quantum TLS 1.3 key exchange group name.
    #[must_use]
    pub const fn preferred_kx_group(&self) -> &'static str {
        "X25519MLKEM768"
    }
}

/// Target `zetik-relay` endpoint configuration for outbound port-443 WSS connections.
#[derive(Clone)]
pub struct RelayEndpoint {
    /// Relay hostname or IP address for TCP/proxy dialing.
    pub host: String,
    /// Relay TCP port (production default `443`).
    pub port: u16,
    /// TLS SNI server name verified against the relay certificate.
    pub tls_server_name: String,
    /// Pure-Rust TLS 1.3 client configuration with trusted root CAs.
    pub tls_config: AssistTlsConfig,
    /// Optional corporate HTTP `CONNECT` proxy configuration.
    pub proxy: Option<HttpProxyConfig>,
}

impl std::fmt::Debug for RelayEndpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayEndpoint")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls_server_name", &self.tls_server_name)
            .field("proxy", &self.proxy)
            .finish_non_exhaustive()
    }
}

/// Outbound WebSocket connection metadata returned by [`connect_relay_ws`].
pub(crate) struct ConnectedRelayWs {
    /// Byte-stream adapter wrapping binary WebSocket frames for Yamux.
    pub(crate) stream: WsByteStream<TlsStream<TcpStream>>,
    /// Optional opaque session extension token returned on `/v1/relay/host/{code}`.
    pub(crate) extend_token: Option<String>,
    /// Negotiated TLS 1.3 key exchange group name (expected `"X25519MLKEM768"`).
    pub(crate) negotiated_kx: Option<String>,
}

impl std::fmt::Debug for ConnectedRelayWs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectedRelayWs")
            .field("has_extend_token", &self.extend_token.is_some())
            .field("negotiated_kx", &self.negotiated_kx)
            .finish_non_exhaustive()
    }
}

/// Dials `endpoint` directly or via HTTP `CONNECT` proxy and upgrades to PQC WSS.
///
/// # Errors
///
/// Returns [`AssistError`] if proxy dialing, TLS 1.3 handshake, or WebSocket upgrade fails.
pub(crate) async fn connect_relay_ws(
    endpoint: &RelayEndpoint,
    path: &str,
) -> Result<ConnectedRelayWs, AssistError> {
    let tcp = connect_tcp_or_proxy(&endpoint.host, endpoint.port, endpoint.proxy.as_ref()).await?;
    let sni = ServerName::try_from(endpoint.tls_server_name.clone())
        .map_err(|err| AssistError::Tls(format!("invalid SNI: {err}")))?;
    let connector = TlsConnector::from(endpoint.tls_config.inner.clone());
    let tls_stream = connector
        .connect(sni, tcp)
        .await
        .map_err(|err| AssistError::Tls(err.to_string()))?;

    let negotiated_kx = tls_stream
        .get_ref()
        .1
        .negotiated_key_exchange_group()
        .map(|g| format_named_group(g.name()));

    let url = format!("wss://{}:{}{path}", endpoint.tls_server_name, endpoint.port);
    let (ws, response) = tokio_tungstenite::client_async(&url, tls_stream)
        .await
        .map_err(|err| AssistError::WebSocket(err.to_string()))?;

    let extend_token = response
        .headers()
        .get(EXTEND_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);

    Ok(ConnectedRelayWs {
        stream: WsByteStream::new(ws),
        extend_token,
        negotiated_kx,
    })
}

#[derive(Deserialize)]
struct ExtendRelayResponse {
    expires_at_ms: i64,
}

/// Sends an HTTPS `POST /v1/relay/extend/{code}` request to extend the relay deadline.
///
/// # Errors
///
/// Returns [`AssistError`] if dialing, TLS handshake, HTTP exchange, or relay authorization fails.
pub(crate) async fn post_relay_extend(
    endpoint: &RelayEndpoint,
    code: &str,
    extend_token: &str,
    extra_ms: i64,
) -> Result<i64, AssistError> {
    let tcp = connect_tcp_or_proxy(&endpoint.host, endpoint.port, endpoint.proxy.as_ref()).await?;
    let sni = ServerName::try_from(endpoint.tls_server_name.clone())
        .map_err(|err| AssistError::Tls(format!("invalid SNI: {err}")))?;
    let connector = TlsConnector::from(endpoint.tls_config.inner.clone());
    let mut tls_stream = connector
        .connect(sni, tcp)
        .await
        .map_err(|err| AssistError::Tls(err.to_string()))?;

    let body = format!("{{\"extra_ms\":{extra_ms}}}");
    let request = format!(
        "POST /v1/relay/extend/{code} HTTP/1.1\r\n\
         Host: {}\r\n\
         {EXTEND_TOKEN_HEADER}: {extend_token}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n\
         {body}",
        endpoint.tls_server_name,
        body.len()
    );
    tls_stream
        .write_all(request.as_bytes())
        .await
        .map_err(|err| AssistError::Io(format!("write relay extend request: {err}")))?;
    tls_stream
        .flush()
        .await
        .map_err(|err| AssistError::Io(format!("flush relay extend request: {err}")))?;

    let mut raw = Vec::new();
    tls_stream
        .read_to_end(&mut raw)
        .await
        .map_err(|err| AssistError::Io(format!("read relay extend response: {err}")))?;
    let response_text = String::from_utf8(raw)
        .map_err(|err| AssistError::Protocol(format!("non-utf8 relay extend response: {err}")))?;
    let (headers, resp_body) = response_text
        .split_once("\r\n\r\n")
        .ok_or_else(|| AssistError::Protocol("malformed HTTP response from relay".to_owned()))?;
    let status_line = headers.lines().next().unwrap_or_default();
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| AssistError::Protocol(format!("malformed relay status: {status_line:?}")))?;
    if status_code != 200 {
        return Err(AssistError::Protocol(format!(
            "relay rejected session extension with HTTP {status_code}: {}",
            resp_body.trim()
        )));
    }

    let parsed: ExtendRelayResponse = serde_json::from_str(resp_body.trim())
        .map_err(|err| AssistError::Protocol(format!("invalid relay extend JSON: {err}")))?;
    Ok(parsed.expires_at_ms)
}

fn format_named_group(group: NamedGroup) -> String {
    match group {
        NamedGroup::X25519MLKEM768 => "X25519MLKEM768".to_owned(),
        other => format!("{other:?}"),
    }
}

/// Adapts a [`WebSocketStream`] carrying binary frames into a `futures_util::io` byte stream.
pub(crate) struct WsByteStream<S> {
    ws: WebSocketStream<S>,
    read_buf: Vec<u8>,
    read_pos: usize,
}

impl<S> WsByteStream<S> {
    /// Creates a new [`WsByteStream`] wrapping `ws`.
    #[must_use]
    pub(crate) const fn new(ws: WebSocketStream<S>) -> Self {
        Self {
            ws,
            read_buf: Vec::new(),
            read_pos: 0,
        }
    }
}

impl<S> AsyncRead for WsByteStream<S>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        if this.read_pos < this.read_buf.len() {
            let available = &this.read_buf[this.read_pos..];
            let to_copy = available.len().min(buf.len());
            buf[..to_copy].copy_from_slice(&available[..to_copy]);
            this.read_pos += to_copy;
            if this.read_pos == this.read_buf.len() {
                this.read_buf.clear();
                this.read_pos = 0;
            }
            return Poll::Ready(Ok(to_copy));
        }

        loop {
            match Pin::new(&mut this.ws).poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => return Poll::Ready(Ok(0)),
                Poll::Ready(Some(Err(err))) => {
                    return Poll::Ready(Err(io::Error::other(err.to_string())));
                }
                Poll::Ready(Some(Ok(msg))) => match msg {
                    Message::Binary(bytes) => {
                        if bytes.is_empty() {
                            continue;
                        }
                        let to_copy = bytes.len().min(buf.len());
                        buf[..to_copy].copy_from_slice(&bytes[..to_copy]);
                        if to_copy < bytes.len() {
                            this.read_buf.clear();
                            this.read_buf.extend_from_slice(&bytes[to_copy..]);
                            this.read_pos = 0;
                        }
                        return Poll::Ready(Ok(to_copy));
                    }
                    Message::Close(_) => return Poll::Ready(Ok(0)),
                    Message::Ping(_) | Message::Pong(_) | Message::Text(_) | Message::Frame(_) => {}
                },
            }
        }
    }
}

impl<S> AsyncWrite for WsByteStream<S>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        match Pin::new(&mut this.ws).poll_ready(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(err)) => {
                return Poll::Ready(Err(io::Error::other(err.to_string())));
            }
            Poll::Ready(Ok(())) => {}
        }

        let payload = buf.to_vec();
        if let Err(err) = Pin::new(&mut this.ws).start_send(Message::Binary(payload.into())) {
            return Poll::Ready(Err(io::Error::other(err.to_string())));
        }
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        Pin::new(&mut this.ws)
            .poll_flush(cx)
            .map_err(|err| io::Error::other(err.to_string()))
    }

    fn poll_close(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        Pin::new(&mut this.ws)
            .poll_close(cx)
            .map_err(|err| io::Error::other(err.to_string()))
    }
}
