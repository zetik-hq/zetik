//! Persistent outbound ERP node tunnel registry and HTTPS-to-Yamux proxy for `zetik-relay`.

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::future::poll_fn;
use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::io::{
    AsyncRead as FuturesAsyncRead, AsyncReadExt as _, AsyncWrite as FuturesAsyncWrite,
    AsyncWriteExt as _,
};
use futures_util::{Sink as _, Stream as _};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio_rustls::server::TlsStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::http::StatusCode;
use tracing::{Level, event};
use yamux::{
    Config as YamuxConfig, Connection as YamuxConnection, Mode as YamuxMode, Stream as YamuxStream,
};
use zetik_crypto::{compute_content_hash, constant_time_eq_bytes};

use crate::error::RelayError;

/// HTTP header carrying the persistent edge node tunnel credential.
pub const NODE_TUNNEL_TOKEN_HEADER: &str = "x-zetik-node-token";

/// Default timeout for opening a Yamux stream and receiving upstream headers (30 seconds).
///
/// Gives thermal rendering and printer spooling enough headroom while allowing Odoo to
/// fall back cleanly to LAN browser mode when an edge node is unreachable.
pub const DEFAULT_NODE_PROXY_TIMEOUT_MS: u64 = 30_000;

/// Maximum permitted length of a `node_id` path segment.
const MAX_NODE_ID_LEN: usize = 128;

/// Maximum accepted HTTP request header size for `/nodes/{node_id}/api/v1/*` proxy requests (64 KiB).
const MAX_PROXY_HTTP_HEADER_BYTES: usize = 64 * 1024;

/// Maximum accepted single proxy request body size (16 MiB).
const MAX_PROXY_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Domain separation prefix for hashing persistent node tunnel credentials.
const NODE_TOKEN_HASH_DOMAIN: &[u8] = b"zetik:relay:node-tunnel-token:v1:";

/// Validates that `node_id` is a safe single URL path segment.
///
/// # Errors
///
/// Returns [`RelayError::InvalidNodeId`] if `node_id` is empty, too long, or contains
/// characters outside `[A-Za-z0-9._-]`.
pub fn validate_node_id(node_id: &str) -> Result<(), RelayError> {
    if node_id.is_empty() || node_id.len() > MAX_NODE_ID_LEN || node_id == "." || node_id == ".." {
        return Err(RelayError::InvalidNodeId);
    }
    if !node_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(RelayError::InvalidNodeId);
    }
    Ok(())
}

fn hash_node_tunnel_token(token: &str) -> [u8; 64] {
    let mut input = Vec::with_capacity(NODE_TOKEN_HASH_DOMAIN.len() + token.len());
    input.extend_from_slice(NODE_TOKEN_HASH_DOMAIN);
    input.extend_from_slice(token.as_bytes());
    *compute_content_hash(&input).as_bytes()
}

struct ActiveNodeTunnel {
    generation: u64,
    open_tx: mpsc::Sender<oneshot::Sender<Result<YamuxStream, RelayError>>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

struct NodeTunnelState {
    credentials: BTreeMap<String, [u8; 64]>,
    active: BTreeMap<String, ActiveNodeTunnel>,
    next_generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NodeProxyError {
    Disconnected,
    Timeout,
}

/// Thread-safe registry of persistent ERP node tunnel credentials and active Yamux sessions.
#[derive(Clone)]
pub(crate) struct NodeTunnelRegistry {
    inner: Arc<Mutex<NodeTunnelState>>,
    proxy_timeout: Duration,
}

impl std::fmt::Debug for NodeTunnelRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f.debug_struct("NodeTunnelRegistry")
            .field("registered_nodes", &guard.credentials.len())
            .field("connected_nodes", &guard.active.len())
            .field("proxy_timeout", &self.proxy_timeout)
            .finish_non_exhaustive()
    }
}

impl NodeTunnelRegistry {
    pub(crate) fn new(proxy_timeout: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(NodeTunnelState {
                credentials: BTreeMap::new(),
                active: BTreeMap::new(),
                next_generation: 1,
            })),
            proxy_timeout,
        }
    }

    pub(crate) const fn proxy_timeout(&self) -> Duration {
        self.proxy_timeout
    }

    pub(crate) fn register_credential(
        &self,
        node_id: impl Into<String>,
        token: impl AsRef<str>,
    ) -> Result<(), RelayError> {
        let node_id = node_id.into();
        validate_node_id(&node_id)?;
        let token = token.as_ref().trim();
        if token.is_empty() {
            return Err(RelayError::UnauthorizedNodeTunnel);
        }
        let digest = hash_node_tunnel_token(token);
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.credentials.insert(node_id, digest);
        Ok(())
    }

    pub(crate) fn revoke_credential(&self, node_id: &str) {
        let old_shutdown = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.credentials.remove(node_id);
            guard
                .active
                .remove(node_id)
                .and_then(|mut active| active.shutdown_tx.take())
        };
        if let Some(tx) = old_shutdown {
            let _ = tx.send(());
        }
    }

    pub(crate) fn verify_credential(&self, node_id: &str, supplied_token: &str) -> bool {
        let supplied_digest = hash_node_tunnel_token(supplied_token.trim());
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .credentials
            .get(node_id)
            .is_some_and(|expected| constant_time_eq_bytes(expected, &supplied_digest))
    }

    pub(crate) fn is_connected(&self, node_id: &str) -> bool {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .active
            .get(node_id)
            .is_some_and(|tunnel| !tunnel.open_tx.is_closed())
    }

    fn attach_tunnel(
        &self,
        node_id: &str,
        open_tx: mpsc::Sender<oneshot::Sender<Result<YamuxStream, RelayError>>>,
        shutdown_tx: oneshot::Sender<()>,
    ) -> u64 {
        let (generation, replaced_shutdown) = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let generation = guard.next_generation;
            guard.next_generation = guard.next_generation.saturating_add(1);
            let old = guard.active.insert(
                node_id.to_owned(),
                ActiveNodeTunnel {
                    generation,
                    open_tx,
                    shutdown_tx: Some(shutdown_tx),
                },
            );
            (generation, old.and_then(|mut t| t.shutdown_tx.take()))
        };
        if let Some(tx) = replaced_shutdown {
            let _ = tx.send(());
        }
        generation
    }

    fn detach_tunnel(&self, node_id: &str, generation: u64) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let should_remove = guard
            .active
            .get(node_id)
            .is_some_and(|active| active.generation == generation);
        if should_remove {
            guard.active.remove(node_id);
        }
    }

    pub(crate) fn disconnect_node(&self, node_id: &str) {
        let shutdown = {
            let mut guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard
                .active
                .remove(node_id)
                .and_then(|mut active| active.shutdown_tx.take())
        };
        if let Some(tx) = shutdown {
            let _ = tx.send(());
        }
    }

    pub(crate) async fn open_stream(&self, node_id: &str) -> Result<YamuxStream, NodeProxyError> {
        let open_tx = {
            let guard = self
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.active.get(node_id).map(|t| t.open_tx.clone())
        };
        let Some(open_tx) = open_tx else {
            return Err(NodeProxyError::Disconnected);
        };

        let (reply_tx, reply_rx) = oneshot::channel();
        if open_tx.send(reply_tx).await.is_err() {
            return Err(NodeProxyError::Disconnected);
        }

        match tokio::time::timeout(self.proxy_timeout, reply_rx).await {
            Ok(Ok(Ok(stream))) => Ok(stream),
            Ok(Ok(Err(_)) | Err(_)) => Err(NodeProxyError::Disconnected),
            Err(_) => Err(NodeProxyError::Timeout),
        }
    }
}

/// Adapts a [`WebSocketStream`] carrying binary frames into a `futures_util::io` byte stream.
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

impl<S> FuturesAsyncWrite for WsByteStream<S>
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

/// Runs the Yamux client multiplexer for a connected `zetik-edge` node tunnel.
pub(crate) async fn run_node_tunnel_driver<S>(
    registry: NodeTunnelRegistry,
    node_id: String,
    ws: WebSocketStream<S>,
) where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let mut yamux_conn = YamuxConnection::new(
        WsByteStream::new(ws),
        YamuxConfig::default(),
        YamuxMode::Client,
    );
    let (open_tx, mut open_rx) =
        mpsc::channel::<oneshot::Sender<Result<YamuxStream, RelayError>>>(64);
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
    let generation = registry.attach_tunnel(&node_id, open_tx, shutdown_tx);

    event!(
        name: "relay.node_tunnel.connected",
        Level::INFO,
        node.id = %node_id,
        tunnel.generation = generation,
        "persistent ERP node tunnel connected",
    );

    let mut pending_open: Option<oneshot::Sender<Result<YamuxStream, RelayError>>> = None;
    loop {
        let step = poll_fn(|cx| {
            if pending_open.is_none()
                && let Poll::Ready(Some(req)) = open_rx.poll_recv(cx)
            {
                pending_open = Some(req);
            }
            if pending_open.is_some()
                && let Poll::Ready(res) = yamux_conn.poll_new_outbound(cx)
            {
                if let Some(reply) = pending_open.take() {
                    let _ = reply.send(res.map_err(|err| RelayError::Yamux(err.to_string())));
                }
                return Poll::Ready(true);
            }
            match yamux_conn.poll_next_inbound(cx) {
                Poll::Ready(Some(Ok(_))) => Poll::Ready(true),
                Poll::Ready(Some(Err(_)) | None) => Poll::Ready(false),
                Poll::Pending => Poll::Pending,
            }
        });

        let keep_going = tokio::select! {
            _ = &mut shutdown_rx => false,
            ok = step => ok,
        };
        if !keep_going {
            break;
        }
    }

    if let Some(reply) = pending_open.take() {
        let _ = reply.send(Err(RelayError::Yamux("node tunnel closed".to_owned())));
    }
    let _ = poll_fn(|cx| yamux_conn.poll_close(cx)).await;
    registry.detach_tunnel(&node_id, generation);

    event!(
        name: "relay.node_tunnel.disconnected",
        Level::INFO,
        node.id = %node_id,
        tunnel.generation = generation,
        "persistent ERP node tunnel disconnected",
    );
}

struct ParsedProxyRequest {
    node_id: String,
    rewritten_headers: Vec<u8>,
    content_length: usize,
    is_chunked: bool,
}

fn parse_node_proxy_headers(
    header_bytes: &[u8],
) -> Result<ParsedProxyRequest, (StatusCode, &'static str, String)> {
    let Ok(header_str) = std::str::from_utf8(header_bytes) else {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "invalid utf-8 headers".to_owned(),
        ));
    };
    let mut lines = header_str.split("\r\n");
    let Some(request_line) = lines.next() else {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "empty HTTP request".to_owned(),
        ));
    };
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "malformed HTTP request line".to_owned(),
        ));
    };
    if !matches!(version, "HTTP/1.1" | "HTTP/1.0") {
        return Err((
            StatusCode::HTTP_VERSION_NOT_SUPPORTED,
            "unsupported_http_version",
            "unsupported HTTP version".to_owned(),
        ));
    }

    let Some(after_nodes) = target.strip_prefix("/nodes/") else {
        return Err((
            StatusCode::NOT_FOUND,
            "not_found",
            "unknown relay proxy route".to_owned(),
        ));
    };
    let Some(slash_idx) = after_nodes.find('/') else {
        return Err((
            StatusCode::NOT_FOUND,
            "not_found",
            "missing /api/v1/* path after node_id".to_owned(),
        ));
    };
    let node_id = &after_nodes[..slash_idx];
    if validate_node_id(node_id).is_err() {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_node_id",
            "invalid node_id format".to_owned(),
        ));
    }

    let rewritten_target = &after_nodes[slash_idx..];
    let path_only = rewritten_target
        .split('?')
        .next()
        .unwrap_or(rewritten_target);

    if path_only == "/api/v1/assist" || path_only.starts_with("/api/v1/assist/") {
        return Err((
            StatusCode::FORBIDDEN,
            "assist_route_forbidden",
            "zetik-assist endpoints are isolated from the ERP cloud tunnel".to_owned(),
        ));
    }
    if !path_only.starts_with("/api/v1/") {
        return Err((
            StatusCode::NOT_FOUND,
            "not_found",
            "only /api/v1/* endpoints are accessible through /nodes/{node_id}".to_owned(),
        ));
    }

    let mut rewritten = String::with_capacity(header_str.len() + 32);
    let _ = write!(rewritten, "{method} {rewritten_target} HTTP/1.1\r\n");

    let mut content_length: usize = 0;
    let mut is_chunked = false;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            let trimmed_name = name.trim();
            if trimmed_name.eq_ignore_ascii_case("connection") {
                continue;
            }
            if trimmed_name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse::<usize>().map_err(|_| {
                    (
                        StatusCode::BAD_REQUEST,
                        "invalid_content_length",
                        "invalid Content-Length header".to_owned(),
                    )
                })?;
                if content_length > MAX_PROXY_BODY_BYTES {
                    return Err((
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "payload_too_large",
                        "request body exceeds relay limit".to_owned(),
                    ));
                }
            } else if trimmed_name.eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
            let _ = write!(rewritten, "{line}\r\n");
        }
    }
    rewritten.push_str("Connection: close\r\n\r\n");

    Ok(ParsedProxyRequest {
        node_id: node_id.to_owned(),
        rewritten_headers: rewritten.into_bytes(),
        content_length,
        is_chunked,
    })
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

/// Proxies an HTTPS `/nodes/{node_id}/api/v1/*` request over the matching node's Yamux tunnel.
pub(crate) async fn handle_node_proxy_http(
    registry: &NodeTunnelRegistry,
    mut tls_stream: TlsStream<TcpStream>,
    mut buf: Vec<u8>,
) {
    let Some(header_end) = read_proxy_headers(&mut tls_stream, &mut buf).await else {
        return;
    };

    let parsed = match parse_node_proxy_headers(&buf[..header_end]) {
        Ok(parsed) => parsed,
        Err((status, code, msg)) => {
            let _ = write_proxy_json_error(&mut tls_stream, status, code, None, &msg).await;
            return;
        }
    };

    let mut yamux_stream = match registry.open_stream(&parsed.node_id).await {
        Ok(stream) => stream,
        Err(NodeProxyError::Disconnected) => {
            let _ = write_proxy_json_error(
                &mut tls_stream,
                StatusCode::BAD_GATEWAY,
                "edge_node_disconnected",
                Some(&parsed.node_id),
                "edge node tunnel is not connected",
            )
            .await;
            return;
        }
        Err(NodeProxyError::Timeout) => {
            let _ = write_proxy_json_error(
                &mut tls_stream,
                StatusCode::GATEWAY_TIMEOUT,
                "edge_node_timeout",
                Some(&parsed.node_id),
                "timed out opening stream to edge node",
            )
            .await;
            return;
        }
    };

    let body_start = header_end + 4;
    if !forward_request_to_yamux(
        &mut tls_stream,
        &mut yamux_stream,
        &parsed,
        &buf[body_start..],
    )
    .await
    {
        return;
    }

    relay_response_from_yamux(
        &mut tls_stream,
        &mut yamux_stream,
        &parsed.node_id,
        registry.proxy_timeout(),
    )
    .await;
}

async fn read_proxy_headers(
    tls_stream: &mut TlsStream<TcpStream>,
    buf: &mut Vec<u8>,
) -> Option<usize> {
    let mut chunk = vec![0_u8; 2048];
    loop {
        if let Some(pos) = find_header_end(buf) {
            return Some(pos);
        }
        if buf.len() >= MAX_PROXY_HTTP_HEADER_BYTES {
            let _ = write_proxy_json_error(
                tls_stream,
                StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                "headers_too_large",
                None,
                "HTTP request headers exceed limit",
            )
            .await;
            return None;
        }
        match tls_stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

async fn forward_request_to_yamux(
    tls_stream: &mut TlsStream<TcpStream>,
    yamux_stream: &mut YamuxStream,
    parsed: &ParsedProxyRequest,
    initial_body: &[u8],
) -> bool {
    if yamux_stream
        .write_all(&parsed.rewritten_headers)
        .await
        .is_err()
    {
        let _ = write_proxy_json_error(
            tls_stream,
            StatusCode::BAD_GATEWAY,
            "edge_node_disconnected",
            Some(&parsed.node_id),
            "edge node tunnel closed while forwarding request",
        )
        .await;
        return false;
    }

    if parsed.content_length > 0 {
        let first_len = initial_body.len().min(parsed.content_length);
        if first_len > 0
            && yamux_stream
                .write_all(&initial_body[..first_len])
                .await
                .is_err()
        {
            let _ = write_proxy_json_error(
                tls_stream,
                StatusCode::BAD_GATEWAY,
                "edge_node_disconnected",
                Some(&parsed.node_id),
                "edge node tunnel closed while forwarding body",
            )
            .await;
            return false;
        }
        let mut remaining = parsed.content_length - first_len;
        let mut copy_buf = vec![0_u8; 8192];
        while remaining > 0 {
            let to_read = remaining.min(copy_buf.len());
            match tls_stream.read(&mut copy_buf[..to_read]).await {
                Ok(0) | Err(_) => return false,
                Ok(n) => {
                    if yamux_stream.write_all(&copy_buf[..n]).await.is_err() {
                        let _ = write_proxy_json_error(
                            tls_stream,
                            StatusCode::BAD_GATEWAY,
                            "edge_node_disconnected",
                            Some(&parsed.node_id),
                            "edge node tunnel closed while streaming body",
                        )
                        .await;
                        return false;
                    }
                    remaining -= n;
                }
            }
        }
    } else if parsed.is_chunked
        && !initial_body.is_empty()
        && yamux_stream.write_all(initial_body).await.is_err()
    {
        let _ = write_proxy_json_error(
            tls_stream,
            StatusCode::BAD_GATEWAY,
            "edge_node_disconnected",
            Some(&parsed.node_id),
            "edge node tunnel closed while forwarding chunked body",
        )
        .await;
        return false;
    }

    if yamux_stream.flush().await.is_err() {
        let _ = write_proxy_json_error(
            tls_stream,
            StatusCode::BAD_GATEWAY,
            "edge_node_disconnected",
            Some(&parsed.node_id),
            "edge node tunnel failed to flush request",
        )
        .await;
        return false;
    }
    true
}

async fn relay_response_from_yamux(
    tls_stream: &mut TlsStream<TcpStream>,
    yamux_stream: &mut YamuxStream,
    node_id: &str,
    proxy_timeout: Duration,
) {
    let mut resp_buf = vec![0_u8; 16 * 1024];
    let first_read = tokio::time::timeout(proxy_timeout, yamux_stream.read(&mut resp_buf)).await;
    let first_n = match first_read {
        Ok(Ok(0) | Err(_)) => {
            let _ = write_proxy_json_error(
                tls_stream,
                StatusCode::BAD_GATEWAY,
                "edge_node_disconnected",
                Some(node_id),
                "edge node closed stream before sending response",
            )
            .await;
            return;
        }
        Err(_) => {
            let _ = write_proxy_json_error(
                tls_stream,
                StatusCode::GATEWAY_TIMEOUT,
                "edge_node_timeout",
                Some(node_id),
                "edge node did not respond before timeout",
            )
            .await;
            return;
        }
        Ok(Ok(n)) => n,
    };

    if tls_stream.write_all(&resp_buf[..first_n]).await.is_err()
        || tls_stream.flush().await.is_err()
    {
        let _ = yamux_stream.close().await;
        return;
    }

    loop {
        match yamux_stream.read(&mut resp_buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if tls_stream.write_all(&resp_buf[..n]).await.is_err()
                    || tls_stream.flush().await.is_err()
                {
                    break;
                }
            }
        }
    }

    let _ = yamux_stream.close().await;
    let _ = tls_stream.flush().await;
    let _ = tls_stream.shutdown().await;
}

async fn write_proxy_json_error(
    stream: &mut TlsStream<TcpStream>,
    status: StatusCode,
    error_code: &str,
    node_id: Option<&str>,
    message: &str,
) -> io::Result<()> {
    let payload = match node_id {
        Some(id) => serde_json::json!({
            "error": error_code,
            "node_id": id,
            "message": message,
        }),
        None => serde_json::json!({
            "error": error_code,
            "message": message,
        }),
    };
    let body = payload.to_string();
    let reason = status.canonical_reason().unwrap_or("Error");
    let response = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        status.as_u16(),
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    let _ = stream.shutdown().await;
    Ok(())
}
