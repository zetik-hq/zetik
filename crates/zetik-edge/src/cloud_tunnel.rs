//! Persistent outbound TLS 1.3 (`X25519MLKEM768`) WSS/Yamux Cloud tunnel client for `zetik-edge`.

// Rust guideline compliant 2026-12-08

use std::future::poll_fn;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use axum::Router;
use axum::serve::Listener;
use futures_util::io::{AsyncRead as FuturesAsyncRead, AsyncWrite as FuturesAsyncWrite};
use futures_util::{Sink as _, Stream as _};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, NamedGroup, RootCertStore};
use serde::{Deserialize, Serialize};
use tokio::io::{
    AsyncBufReadExt as _, AsyncRead as TokioAsyncRead, AsyncWrite as TokioAsyncWrite,
    AsyncWriteExt as _, BufReader, ReadBuf,
};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tracing::{Level, event};
use yamux::{
    Config as YamuxConfig, Connection as YamuxConnection, Mode as YamuxMode, Stream as YamuxStream,
};
use zetik_assist::HttpProxyConfig;
use zetik_relay::NODE_TUNNEL_TOKEN_HEADER;

use crate::error::EdgeError;

/// Default initial exponential-backoff delay after a Cloud tunnel disconnect (250 ms).
pub const DEFAULT_CLOUD_TUNNEL_INITIAL_BACKOFF: Duration = Duration::from_millis(250);

/// Default maximum exponential-backoff ceiling for Cloud tunnel reconnects (30 seconds).
pub const DEFAULT_CLOUD_TUNNEL_MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Maximum HTTP `CONNECT` proxy response header lines accepted before aborting.
const MAX_PROXY_HEADER_LINES: usize = 64;

/// Channel capacity for inbound Yamux streams handed to the local Axum HTTP/1.1 server.
const INBOUND_STREAM_QUEUE_CAPACITY: usize = 128;

/// Owned pure-Rust TLS 1.3 client configuration preferring post-quantum `X25519MLKEM768`.
#[derive(Clone)]
pub struct CloudTunnelTlsConfig {
    inner: Arc<ClientConfig>,
}

impl std::fmt::Debug for CloudTunnelTlsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudTunnelTlsConfig")
            .field("preferred_kx_group", &self.preferred_kx_group())
            .finish_non_exhaustive()
    }
}

impl CloudTunnelTlsConfig {
    /// Builds a pure-Rust TLS 1.3 client configuration trusting `root_certs_der`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if any DER root certificate or TLS setup fails.
    pub fn from_root_certs_der(root_certs_der: &[&[u8]]) -> Result<Self, EdgeError> {
        let mut root_certs = RootCertStore::empty();
        for der in root_certs_der {
            root_certs
                .add(CertificateDer::from((*der).to_vec()))
                .map_err(|err| {
                    EdgeError::BadRequest(format!("invalid root certificate DER: {err}"))
                })?;
        }
        let provider = Arc::new(rustls_pure::provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|err| EdgeError::BadRequest(format!("TLS 1.3 setup failed: {err}")))?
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

/// Configuration for the persistent outbound ERP Cloud tunnel on `zetik-edge`.
#[derive(Clone)]
pub struct CloudTunnelConfig {
    /// Target `zetik-relay` hostname or IP address for outbound TCP/proxy dialing.
    pub host: String,
    /// Target `zetik-relay` port (production default `443`).
    pub port: u16,
    /// TLS SNI server name verified against the relay certificate.
    pub tls_server_name: String,
    /// Pure-Rust TLS 1.3 client configuration preferring `X25519MLKEM768`.
    pub tls_config: CloudTunnelTlsConfig,
    /// Optional corporate HTTP `CONNECT` proxy for outbound port 443 traversal.
    pub proxy: Option<HttpProxyConfig>,
    /// Persistent node tunnel credential sent in `x-zetik-node-token`.
    pub tunnel_token: String,
    /// Optional explicit public HTTPS base URL advertised in Pairing Keys.
    pub public_relay_url: Option<String>,
    /// Initial exponential-backoff reconnect delay.
    pub initial_backoff: Duration,
    /// Maximum exponential-backoff reconnect delay.
    pub max_backoff: Duration,
}

impl std::fmt::Debug for CloudTunnelConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudTunnelConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls_server_name", &self.tls_server_name)
            .field("tls_config", &self.tls_config)
            .field("proxy", &self.proxy)
            .field("tunnel_token", &"[REDACTED]")
            .field("public_relay_url", &self.public_relay_url)
            .field("initial_backoff", &self.initial_backoff)
            .field("max_backoff", &self.max_backoff)
            .finish()
    }
}

impl CloudTunnelConfig {
    /// Computes the public HTTPS relay base URL advertised inside issued Pairing Keys.
    #[must_use]
    pub fn advertised_relay_url(&self, node_id: &str) -> String {
        if let Some(explicit) = self
            .public_relay_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return explicit.trim_end_matches('/').to_owned();
        }
        if self.port == 443 {
            format!("https://{}/nodes/{node_id}", self.tls_server_name)
        } else {
            format!(
                "https://{}:{}/nodes/{node_id}",
                self.tls_server_name, self.port
            )
        }
    }
}

/// Observable runtime snapshot of the persistent outbound Cloud tunnel task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudTunnelStatus {
    /// Whether persistent outbound Cloud tunnel mode is configured.
    pub enabled: bool,
    /// Whether the outbound WSS/Yamux tunnel is currently connected.
    pub connected: bool,
    /// Total number of successful tunnel connections established (including reconnects).
    pub connect_count: u64,
    /// Negotiated TLS 1.3 key exchange group name (expected `"X25519MLKEM768"`).
    pub negotiated_kx: Option<String>,
    /// Most recent connection or transport error message, if any.
    pub last_error: Option<String>,
}

/// Running handle for the background outbound Cloud tunnel and local Axum multiplexer.
#[derive(Debug)]
pub(crate) struct CloudTunnelHandle {
    shutdown_tx: Option<watch::Sender<bool>>,
    axum_shutdown_tx: Option<oneshot::Sender<()>>,
    tunnel_task: JoinHandle<()>,
    axum_task: JoinHandle<()>,
}

impl CloudTunnelHandle {
    /// Gracefully stops the outbound Cloud tunnel reconnect loop and stream server.
    pub(crate) async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(true);
        }
        if let Some(tx) = self.axum_shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.tunnel_task.await;
        let _ = self.axum_task.await;
    }
}

struct YamuxTokioStream {
    inner: YamuxStream,
}

impl TokioAsyncRead for YamuxTokioStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let slice = buf.initialize_unfilled();
        match Pin::new(&mut self.inner).poll_read(cx, slice) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(n)) => {
                buf.advance(n);
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(err)) => Poll::Ready(Err(err)),
        }
    }
}

impl TokioAsyncWrite for YamuxTokioStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_close(cx)
    }
}

struct ChannelListener {
    rx: mpsc::Receiver<YamuxTokioStream>,
}

impl Listener for ChannelListener {
    type Io = YamuxTokioStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        if let Some(stream) = self.rx.recv().await {
            return (stream, addr);
        }
        std::future::pending().await
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        Ok(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
    }
}

struct WsByteStream<S> {
    ws: WebSocketStream<S>,
    read_buf: Vec<u8>,
    read_pos: usize,
}

impl<S> WsByteStream<S> {
    const fn new(ws: WebSocketStream<S>) -> Self {
        Self {
            ws,
            read_buf: Vec::new(),
            read_pos: 0,
        }
    }
}

impl<S> FuturesAsyncRead for WsByteStream<S>
where
    S: TokioAsyncRead + TokioAsyncWrite + Unpin,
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

impl<S> FuturesAsyncWrite for WsByteStream<S>
where
    S: TokioAsyncRead + TokioAsyncWrite + Unpin,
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

/// Spawns the persistent outbound Cloud tunnel task and local Axum stream server.
pub(crate) fn spawn_cloud_tunnel(
    node_id: String,
    config: CloudTunnelConfig,
    router: Router,
    status: Arc<Mutex<CloudTunnelStatus>>,
) -> CloudTunnelHandle {
    {
        let mut guard = status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.enabled = true;
    }

    let (stream_tx, stream_rx) = mpsc::channel::<YamuxTokioStream>(INBOUND_STREAM_QUEUE_CAPACITY);
    let (axum_shutdown_tx, axum_shutdown_rx) = oneshot::channel::<()>();
    let axum_task = tokio::spawn(async move {
        let listener = ChannelListener { rx: stream_rx };
        let server = axum::serve(listener, router).with_graceful_shutdown(async {
            let _ = axum_shutdown_rx.await;
        });
        if let Err(err) = server.await {
            event!(
                name: "edge.cloud_tunnel.router_error",
                Level::ERROR,
                error = %err,
                "cloud tunnel local Axum server exited with error",
            );
        }
    });

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let tunnel_task = tokio::spawn(async move {
        let initial_backoff = config.initial_backoff.max(Duration::from_millis(10));
        let max_backoff = config.max_backoff.max(initial_backoff);
        let mut backoff = initial_backoff;

        loop {
            if *shutdown_rx.borrow() {
                break;
            }

            match run_single_tunnel_connection(
                &node_id,
                &config,
                &stream_tx,
                &status,
                &mut shutdown_rx,
            )
            .await
            {
                Ok(was_connected) => {
                    if was_connected {
                        backoff = initial_backoff;
                    }
                }
                Err(err) => {
                    let mut guard = status
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.connected = false;
                    guard.last_error = Some(err.clone());
                    drop(guard);
                    event!(
                        name: "edge.cloud_tunnel.connect_failed",
                        Level::WARN,
                        node.id = %node_id,
                        error = %err,
                        backoff_ms = u64::try_from(backoff.as_millis()).unwrap_or(u64::MAX),
                        "outbound cloud tunnel connection failed; scheduling reconnect",
                    );
                }
            }

            if *shutdown_rx.borrow() {
                break;
            }

            tokio::select! {
                () = tokio::time::sleep(backoff) => {}
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
            backoff = backoff.saturating_mul(2).min(max_backoff);
        }

        let mut guard = status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.connected = false;
    });

    CloudTunnelHandle {
        shutdown_tx: Some(shutdown_tx),
        axum_shutdown_tx: Some(axum_shutdown_tx),
        tunnel_task,
        axum_task,
    }
}

async fn run_single_tunnel_connection(
    node_id: &str,
    config: &CloudTunnelConfig,
    stream_tx: &mpsc::Sender<YamuxTokioStream>,
    status: &Arc<Mutex<CloudTunnelStatus>>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> Result<bool, String> {
    let tcp = connect_tcp_or_proxy(&config.host, config.port, config.proxy.as_ref()).await?;
    let sni = ServerName::try_from(config.tls_server_name.clone())
        .map_err(|err| format!("invalid TLS SNI: {err}"))?;
    let connector = TlsConnector::from(config.tls_config.inner.clone());
    let tls_stream = connector
        .connect(sni, tcp)
        .await
        .map_err(|err| format!("TLS 1.3 handshake failed: {err}"))?;

    let negotiated_kx = tls_stream
        .get_ref()
        .1
        .negotiated_key_exchange_group()
        .map(|g| format_named_group(g.name()));

    let url = format!(
        "wss://{}:{}/v1/nodes/{node_id}/tunnel",
        config.tls_server_name, config.port
    );
    let mut request = url
        .into_client_request()
        .map_err(|err| format!("invalid tunnel WebSocket URL: {err}"))?;
    let token_val = HeaderValue::from_str(config.tunnel_token.trim())
        .map_err(|err| format!("invalid tunnel token header value: {err}"))?;
    request
        .headers_mut()
        .insert(NODE_TUNNEL_TOKEN_HEADER, token_val);

    let (ws, _response) = tokio_tungstenite::client_async(request, tls_stream)
        .await
        .map_err(|err| format!("WebSocket upgrade failed: {err}"))?;

    {
        let mut guard = status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.connected = true;
        guard.connect_count = guard.connect_count.saturating_add(1);
        guard.negotiated_kx.clone_from(&negotiated_kx);
        guard.last_error = None;
    }

    event!(
        name: "edge.cloud_tunnel.connected",
        Level::INFO,
        node.id = %node_id,
        kx = negotiated_kx.as_deref().unwrap_or("unknown"),
        "outbound cloud tunnel connected",
    );

    let mut yamux_conn = YamuxConnection::new(
        WsByteStream::new(ws),
        YamuxConfig::default(),
        YamuxMode::Server,
    );

    loop {
        let next = tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
            res = poll_fn(|cx| yamux_conn.poll_next_inbound(cx)) => res,
        };

        match next {
            Some(Ok(stream)) => {
                if stream_tx
                    .send(YamuxTokioStream { inner: stream })
                    .await
                    .is_err()
                {
                    break;
                }
            }
            Some(Err(err)) => {
                let mut guard = status
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.connected = false;
                guard.last_error = Some(err.to_string());
                break;
            }
            None => {
                let mut guard = status
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.connected = false;
                break;
            }
        }
    }

    let _ = poll_fn(|cx| yamux_conn.poll_close(cx)).await;
    {
        let mut guard = status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.connected = false;
    }
    Ok(true)
}

async fn connect_tcp_or_proxy(
    target_host: &str,
    target_port: u16,
    proxy: Option<&HttpProxyConfig>,
) -> Result<TcpStream, String> {
    let Some(proxy_cfg) = proxy else {
        return TcpStream::connect((target_host, target_port))
            .await
            .map_err(|err| format!("TCP connect to {target_host}:{target_port} failed: {err}"));
    };

    let mut stream = TcpStream::connect(proxy_cfg.addr)
        .await
        .map_err(|err| format!("TCP connect to HTTP proxy failed: {err}"))?;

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
        .map_err(|err| format!("proxy CONNECT write failed: {err}"))?;
    stream
        .flush()
        .await
        .map_err(|err| format!("proxy CONNECT flush failed: {err}"))?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .await
        .map_err(|err| format!("proxy CONNECT read status failed: {err}"))?;
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed proxy CONNECT status: {status_line:?}"))?;
    if status_code != 200 {
        return Err(format!("HTTP proxy rejected CONNECT with {status_code}"));
    }

    for _ in 0..MAX_PROXY_HEADER_LINES {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|err| format!("proxy CONNECT read header failed: {err}"))?;
        if n == 0 || line == "\r\n" || line == "\n" {
            return Ok(reader.into_inner());
        }
    }

    Err("HTTP proxy response exceeded maximum header count".to_owned())
}

fn format_named_group(group: NamedGroup) -> String {
    match group {
        NamedGroup::X25519MLKEM768 => "X25519MLKEM768".to_owned(),
        other => format!("{other:?}"),
    }
}
