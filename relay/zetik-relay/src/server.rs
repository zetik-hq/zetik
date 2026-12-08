//! TLS 1.3 (`X25519MLKEM768`) stateless blind WebSocket bridge server for `zetik-relay`.

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::Deserialize;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use tokio_rustls::{TlsAcceptor, server::TlsStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::{HeaderValue, StatusCode};
use tracing::{Level, event};

use crate::clock::{RelayClock, SystemRelayClock};
use crate::code::RendezvousCode;
use crate::error::RelayError;
use crate::node_tunnel::{
    NODE_TUNNEL_TOKEN_HEADER, NodeTunnelRegistry, handle_node_proxy_http, run_node_tunnel_driver,
    validate_node_id,
};
use crate::registry::{DEFAULT_MAX_SESSION_DURATION_MS, RelayConfig, RelayRegistry};

/// HTTP header carrying the opaque host session extension token.
pub const EXTEND_TOKEN_HEADER: &str = "x-zetik-extend-token";

/// Maximum accepted byte length for an HTTP `POST /v1/relay/extend/{code}` request.
const MAX_EXTEND_HTTP_REQUEST_BYTES: usize = 8 * 1024;

/// Owned TLS 1.3 server configuration preferring post-quantum `X25519MLKEM768`.
#[derive(Clone)]
pub struct RelayTlsConfig {
    inner: Arc<ServerConfig>,
}

impl std::fmt::Debug for RelayTlsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayTlsConfig").finish_non_exhaustive()
    }
}

impl RelayTlsConfig {
    /// Builds a pure-Rust TLS 1.3 configuration from DER certificates and a PKCS#8 DER key.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Tls`] if the certificate chain or private key is invalid.
    pub fn from_der(cert_chain: &[Vec<u8>], pkcs8_private_key: &[u8]) -> Result<Self, RelayError> {
        let certs = cert_chain
            .iter()
            .map(|c| CertificateDer::from(c.clone()))
            .collect::<Vec<_>>();
        let private_key =
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8_private_key.to_vec()));
        let provider = Arc::new(rustls_pure::provider());
        let config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|err| RelayError::Tls(err.to_string()))?
            .with_no_client_auth()
            .with_single_cert(certs, private_key)
            .map_err(|err| RelayError::Tls(err.to_string()))?;
        Ok(Self {
            inner: Arc::new(config),
        })
    }
}

/// Async stream replaying already-peeked prefix bytes before delegating to the TLS stream.
struct PrefixedTlsStream {
    prefix: Vec<u8>,
    offset: usize,
    inner: TlsStream<TcpStream>,
}

impl AsyncRead for PrefixedTlsStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.offset < self.prefix.len() {
            let remaining = &self.prefix[self.offset..];
            let to_copy = remaining.len().min(buf.remaining());
            buf.put_slice(&remaining[..to_copy]);
            self.offset += to_copy;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for PrefixedTlsStream {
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
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

type ServerWsStream = WebSocketStream<PrefixedTlsStream>;

enum Route {
    Host(RendezvousCode),
    Join(RendezvousCode),
    NodeTunnel(String),
}

struct PendingHostSocket {
    ws_tx: oneshot::Sender<ServerWsStream>,
}

/// Stateless blind HTTPS 443 relay server bridging two opaque WebSocket streams.
#[derive(Clone)]
pub struct RelayServer {
    registry: RelayRegistry,
    node_tunnels: NodeTunnelRegistry,
    tls_acceptor: TlsAcceptor,
    pending_sockets: Arc<Mutex<BTreeMap<RendezvousCode, PendingHostSocket>>>,
}

impl std::fmt::Debug for RelayServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayServer")
            .field("registry", &self.registry)
            .field("node_tunnels", &self.node_tunnels)
            .finish_non_exhaustive()
    }
}

/// Running handle for a spawned [`RelayServer`].
#[derive(Debug)]
pub struct RelayServerHandle {
    local_addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join_handle: JoinHandle<()>,
}

impl RelayServerHandle {
    /// Returns the bound local socket address of the relay server.
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Gracefully stops the relay accept loop and awaits task completion.
    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join_handle.await;
    }
}

impl RelayServer {
    /// Creates a new [`RelayServer`] using the system wall clock.
    #[must_use]
    pub fn new(config: RelayConfig, tls_config: RelayTlsConfig) -> Self {
        Self::with_clock(Arc::new(SystemRelayClock), config, tls_config)
    }

    /// Creates a new [`RelayServer`] backed by a custom [`RelayClock`].
    #[must_use]
    pub fn with_clock(
        clock: Arc<dyn RelayClock>,
        config: RelayConfig,
        tls_config: RelayTlsConfig,
    ) -> Self {
        let proxy_timeout = Duration::from_millis(config.node_proxy_timeout_ms.max(100));
        Self {
            registry: RelayRegistry::new(clock, config),
            node_tunnels: NodeTunnelRegistry::new(proxy_timeout),
            tls_acceptor: TlsAcceptor::from(tls_config.inner),
            pending_sockets: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    /// Registers a persistent node tunnel credential for `node_id`.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::InvalidNodeId`] or [`RelayError::UnauthorizedNodeTunnel`]
    /// if `node_id` or `token` is invalid.
    pub fn register_node_credential(
        &self,
        node_id: impl Into<String>,
        token: impl AsRef<str>,
    ) -> Result<(), RelayError> {
        self.node_tunnels.register_credential(node_id, token)
    }

    /// Revokes a persistent node tunnel credential and disconnects any active tunnel.
    pub fn revoke_node_credential(&self, node_id: &str) {
        self.node_tunnels.revoke_credential(node_id);
    }

    /// Disconnects an active node tunnel without revoking its credential.
    pub fn disconnect_node_tunnel(&self, node_id: &str) {
        self.node_tunnels.disconnect_node(node_id);
    }

    /// Returns whether `node_id` currently has an active outbound tunnel.
    #[must_use]
    pub fn is_node_connected(&self, node_id: &str) -> bool {
        self.node_tunnels.is_connected(node_id)
    }

    /// Returns a reference to the underlying [`RelayRegistry`].
    #[must_use]
    pub const fn registry(&self) -> &RelayRegistry {
        &self.registry
    }

    /// Extends an active paired session's max duration using its host `extend_token`.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::UnauthorizedExtension`] if the session or token is invalid.
    pub fn extend_session(
        &self,
        code: &RendezvousCode,
        extend_token: &str,
        extra_ms: i64,
    ) -> Result<i64, RelayError> {
        self.registry.extend_session(code, extend_token, extra_ms)
    }

    /// Binds a TCP listener on `bind_addr` and spawns the blind TLS/WebSocket relay loop.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::Io`] if binding the listener fails.
    pub async fn spawn(&self, bind_addr: SocketAddr) -> Result<RelayServerHandle, RelayError> {
        let listener = TcpListener::bind(bind_addr)
            .await
            .map_err(|err| RelayError::Io(err.to_string()))?;
        let local_addr = listener
            .local_addr()
            .map_err(|err| RelayError::Io(err.to_string()))?;
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
        let server = self.clone();

        let join_handle = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => {
                        break;
                    }
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((tcp, peer_addr)) => {
                                let conn_server = server.clone();
                                tokio::spawn(async move {
                                    conn_server.handle_connection(tcp, peer_addr.ip()).await;
                                });
                            }
                            Err(err) => {
                                event!(Level::WARN, error = %err, "relay accept failed");
                            }
                        }
                    }
                }
            }
        });

        Ok(RelayServerHandle {
            local_addr,
            shutdown_tx: Some(shutdown_tx),
            join_handle,
        })
    }

    #[expect(
        clippy::too_many_lines,
        reason = "dispatches TLS 1.3 connections across assist HTTP/WSS and ERP node tunnel routes"
    )]
    async fn handle_connection(&self, tcp: TcpStream, peer_ip: IpAddr) {
        let mut tls_stream = match self.tls_acceptor.accept(tcp).await {
            Ok(stream) => stream,
            Err(err) => {
                event!(Level::DEBUG, error = %err, "relay TLS handshake failed");
                return;
            }
        };

        let mut probe = [0_u8; 512];
        let n = match tls_stream.read(&mut probe).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let initial = probe[..n].to_vec();

        if let Some(target) = extract_request_target(&initial) {
            if target.starts_with("/v1/relay/extend/") {
                self.handle_extend_http(tls_stream, initial).await;
                return;
            }
            if target.starts_with("/nodes/") {
                handle_node_proxy_http(&self.node_tunnels, tls_stream, initial).await;
                return;
            }
        } else if initial.starts_with(b"POST ") {
            self.handle_extend_http(tls_stream, initial).await;
            return;
        }

        let prefixed = PrefixedTlsStream {
            prefix: initial,
            offset: 0,
            inner: tls_stream,
        };

        let registry = self.registry.clone();
        let node_tunnels = self.node_tunnels.clone();
        let mut parsed_route: Option<Route> = None;
        let mut host_registration = None;
        let mut join_ticket = None;

        let callback = |req: &Request, mut response: Response| -> Result<Response, ErrorResponse> {
            let path = req.uri().path();
            let route = parse_route(path)
                .ok_or_else(|| make_http_error(StatusCode::NOT_FOUND, "unknown relay route"))?;

            match &route {
                Route::Host(code) => {
                    let reg = registry.register_host(code.clone()).map_err(|err| {
                        make_http_error(relay_error_status(&err), &err.to_string())
                    })?;
                    if let Ok(val) = HeaderValue::from_str(&reg.extend_token) {
                        response.headers_mut().insert(EXTEND_TOKEN_HEADER, val);
                    }
                    host_registration = Some(reg);
                }
                Route::Join(code) => {
                    let effective_ip = extract_client_ip(req, peer_ip);
                    let ticket = registry.try_join(code, effective_ip).map_err(|err| {
                        make_http_error(relay_error_status(&err), &err.to_string())
                    })?;
                    join_ticket = Some(ticket);
                }
                Route::NodeTunnel(node_id) => {
                    let supplied = req
                        .headers()
                        .get(NODE_TUNNEL_TOKEN_HEADER)
                        .and_then(|v| v.to_str().ok())
                        .ok_or_else(|| {
                            make_http_error(StatusCode::UNAUTHORIZED, "missing node tunnel token")
                        })?;
                    if !node_tunnels.verify_credential(node_id, supplied) {
                        return Err(make_http_error(
                            StatusCode::FORBIDDEN,
                            "invalid node tunnel credential",
                        ));
                    }
                }
            }

            parsed_route = Some(route);
            Ok(response)
        };

        let ws = match tokio_tungstenite::accept_hdr_async(prefixed, callback).await {
            Ok(stream) => stream,
            Err(err) => {
                event!(Level::DEBUG, error = %err, "relay WebSocket upgrade rejected");
                return;
            }
        };

        match parsed_route {
            Some(Route::Host(code)) => {
                if let Some(reg) = host_registration {
                    self.run_host_slot(code, reg, ws).await;
                }
            }
            Some(Route::Join(code)) => {
                let _ = join_ticket;
                let pending = {
                    let mut guard = self
                        .pending_sockets
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.remove(&code)
                };
                if let Some(host_slot) = pending {
                    let _ = host_slot.ws_tx.send(ws);
                }
            }
            Some(Route::NodeTunnel(node_id)) => {
                run_node_tunnel_driver(self.node_tunnels.clone(), node_id, ws).await;
            }
            None => {}
        }
    }

    async fn handle_extend_http(&self, mut tls_stream: TlsStream<TcpStream>, mut buf: Vec<u8>) {
        let header_end = loop {
            if let Some(pos) = find_header_end(&buf) {
                break pos;
            }
            if buf.len() >= MAX_EXTEND_HTTP_REQUEST_BYTES {
                let _ = write_http_response(&mut tls_stream, StatusCode::BAD_REQUEST, "too large")
                    .await;
                return;
            }
            let mut chunk = [0_u8; 512];
            match tls_stream.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        };

        let (code, token, content_length) = match parse_extend_headers(&buf[..header_end]) {
            Ok(parsed) => parsed,
            Err((status, msg)) => {
                let _ = write_http_response(&mut tls_stream, status, msg).await;
                return;
            }
        };

        let body_start = header_end + 4;
        let target_len = body_start.saturating_add(content_length);
        if target_len > MAX_EXTEND_HTTP_REQUEST_BYTES {
            let _ = write_http_response(&mut tls_stream, StatusCode::BAD_REQUEST, "body too large")
                .await;
            return;
        }
        while buf.len() < target_len {
            let mut chunk = [0_u8; 512];
            match tls_stream.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }

        let body_bytes = &buf[body_start..buf.len().min(target_len)];
        let extra_ms = if body_bytes.is_empty() {
            DEFAULT_MAX_SESSION_DURATION_MS
        } else if let Ok(req) = serde_json::from_slice::<ExtendHttpRequest>(body_bytes) {
            req.extra_ms
        } else {
            let _ = write_http_response(
                &mut tls_stream,
                StatusCode::BAD_REQUEST,
                "invalid extend payload",
            )
            .await;
            return;
        };

        match self.registry.extend_session(&code, &token, extra_ms) {
            Ok(new_expiry) => {
                let body = format!("{{\"expires_at_ms\":{new_expiry}}}");
                let _ = write_http_json_response(&mut tls_stream, StatusCode::OK, &body).await;
            }
            Err(err) => {
                let _ = write_http_response(
                    &mut tls_stream,
                    relay_error_status(&err),
                    &err.to_string(),
                )
                .await;
            }
        }
    }

    async fn run_host_slot(
        &self,
        code: RendezvousCode,
        reg: crate::registry::HostRegistration,
        ws: ServerWsStream,
    ) {
        let (ws_tx, ws_rx) = oneshot::channel();
        {
            let mut guard = self
                .pending_sockets
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.insert(code.clone(), PendingHostSocket { ws_tx });
        }

        let pairing_wait_ms = u64::try_from(
            reg.pairing_expires_at_ms
                .saturating_sub(self.registry.now_ms())
                .max(0),
        )
        .unwrap_or(0);

        let paired = tokio::select! {
            res = reg.paired_rx => res.ok(),
            () = tokio::time::sleep(Duration::from_millis(pairing_wait_ms)) => None,
        };

        if let Some(ticket) = paired {
            if let Ok(support_ws) = ws_rx.await {
                bridge_blind_websockets(ws, support_ws, ticket.deadline_rx, self.registry.clone())
                    .await;
            }
        } else {
            let mut guard = self
                .pending_sockets
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.remove(&code);
        }
        self.registry.close_slot(&code);
    }
}

async fn bridge_blind_websockets(
    host_ws: ServerWsStream,
    support_ws: ServerWsStream,
    mut deadline_rx: watch::Receiver<i64>,
    registry: RelayRegistry,
) {
    let (mut host_sink, mut host_stream) = host_ws.split();
    let (mut support_sink, mut support_stream) = support_ws.split();

    let h2s = async {
        while let Some(Ok(msg)) = host_stream.next().await {
            if matches!(msg, Message::Close(_)) {
                let _ = support_sink.send(msg).await;
                break;
            }
            if matches!(
                msg,
                Message::Binary(_) | Message::Ping(_) | Message::Pong(_)
            ) && support_sink.send(msg).await.is_err()
            {
                break;
            }
        }
    };

    let s2h = async {
        while let Some(Ok(msg)) = support_stream.next().await {
            if matches!(msg, Message::Close(_)) {
                let _ = host_sink.send(msg).await;
                break;
            }
            if matches!(
                msg,
                Message::Binary(_) | Message::Ping(_) | Message::Pong(_)
            ) && host_sink.send(msg).await.is_err()
            {
                break;
            }
        }
    };

    let deadline_watcher = async {
        loop {
            let expires_at_ms = *deadline_rx.borrow_and_update();
            let remaining_ms = expires_at_ms.saturating_sub(registry.now_ms());
            if remaining_ms <= 0 {
                break;
            }
            let wait = Duration::from_millis(u64::try_from(remaining_ms).unwrap_or(u64::MAX));
            tokio::select! {
                () = tokio::time::sleep(wait) => {
                    if registry.now_ms() >= *deadline_rx.borrow() {
                        break;
                    }
                }
                changed = deadline_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                }
            }
        }
    };

    tokio::select! {
        () = h2s => {}
        () = s2h => {}
        () = deadline_watcher => {}
    }
}

fn extract_request_target(initial: &[u8]) -> Option<&str> {
    let line_end = initial
        .windows(2)
        .position(|w| w == b"\r\n")
        .unwrap_or(initial.len());
    let line = std::str::from_utf8(&initial[..line_end]).ok()?;
    let mut parts = line.split_whitespace();
    let _method = parts.next()?;
    parts.next()
}

fn parse_route(path: &str) -> Option<Route> {
    if let Some(code_str) = path.strip_prefix("/v1/relay/host/") {
        return RendezvousCode::parse(code_str).ok().map(Route::Host);
    }
    if let Some(code_str) = path.strip_prefix("/v1/relay/join/") {
        return RendezvousCode::parse(code_str).ok().map(Route::Join);
    }
    if let Some(rest) = path.strip_prefix("/v1/nodes/")
        && let Some(node_id) = rest.strip_suffix("/tunnel")
        && validate_node_id(node_id).is_ok()
    {
        return Some(Route::NodeTunnel(node_id.to_owned()));
    }
    None
}

fn extract_client_ip(req: &Request, peer_ip: IpAddr) -> IpAddr {
    req.headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(',').next())
        .and_then(|first| first.trim().parse::<IpAddr>().ok())
        .unwrap_or(peer_ip)
}

const fn relay_error_status(err: &RelayError) -> StatusCode {
    match err {
        RelayError::InvalidCode | RelayError::InvalidNodeId => StatusCode::BAD_REQUEST,
        RelayError::CodeAlreadyRegistered | RelayError::CodeAlreadyUsed => StatusCode::CONFLICT,
        RelayError::CodeNotFound => StatusCode::NOT_FOUND,
        RelayError::CodeExpired | RelayError::CodeRevoked => StatusCode::GONE,
        RelayError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        RelayError::UnauthorizedExtension | RelayError::UnauthorizedNodeTunnel => {
            StatusCode::FORBIDDEN
        }
        RelayError::RngFailure | RelayError::Tls(_) | RelayError::Io(_) | RelayError::Yamux(_) => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

#[derive(Deserialize)]
struct ExtendHttpRequest {
    extra_ms: i64,
}

fn parse_extend_headers(
    header_bytes: &[u8],
) -> Result<(RendezvousCode, String, usize), (StatusCode, &'static str)> {
    let Ok(header_str) = std::str::from_utf8(header_bytes) else {
        return Err((StatusCode::BAD_REQUEST, "invalid utf-8 headers"));
    };
    let mut lines = header_str.split("\r\n");
    let Some(request_line) = lines.next() else {
        return Err((StatusCode::BAD_REQUEST, "empty request"));
    };
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Err((StatusCode::BAD_REQUEST, "malformed request line"));
    };
    if method != "POST" {
        return Err((StatusCode::METHOD_NOT_ALLOWED, "method not allowed"));
    }

    let path = target.split('?').next().unwrap_or(target);
    let Some(code_str) = path.strip_prefix("/v1/relay/extend/") else {
        return Err((StatusCode::NOT_FOUND, "unknown route"));
    };
    let Ok(code) = RendezvousCode::parse(code_str) else {
        return Err((StatusCode::BAD_REQUEST, "invalid code"));
    };

    let mut extend_token: Option<String> = None;
    let mut content_length: usize = 0;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case(EXTEND_TOKEN_HEADER) {
                extend_token = Some(value.trim().to_owned());
            } else if name.trim().eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }

    let Some(token) = extend_token else {
        return Err((StatusCode::FORBIDDEN, "missing extend token"));
    };
    Ok((code, token, content_length))
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

async fn write_http_response(
    stream: &mut TlsStream<TcpStream>,
    status: StatusCode,
    body: &str,
) -> io::Result<()> {
    let reason = status.canonical_reason().unwrap_or("Error");
    let response = format!(
        "HTTP/1.1 {} {reason}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        status.as_u16(),
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    let _ = stream.shutdown().await;
    Ok(())
}

async fn write_http_json_response(
    stream: &mut TlsStream<TcpStream>,
    status: StatusCode,
    body: &str,
) -> io::Result<()> {
    let reason = status.canonical_reason().unwrap_or("OK");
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

fn make_http_error(status: StatusCode, body: &str) -> ErrorResponse {
    let mut resp = ErrorResponse::new(Some(body.to_owned()));
    *resp.status_mut() = status;
    resp
}
