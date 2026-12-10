//! Lightweight LAN HTTP leader proxy tracking Raft leadership across failovers.

// Rust guideline compliant 2026-10-09

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::header::{CONNECTION, CONTENT_LENGTH, HOST, TRANSFER_ENCODING};
use axum::http::{HeaderName, HeaderValue, Response, StatusCode};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, oneshot, watch};
use tokio::task::JoinHandle;

use crate::config::LeadershipSubscription;
use crate::error::HaError;

/// Maximum shop-floor HTTP body size forwarded by [`LanLeaderProxy`] (2 MiB).
pub const MAX_PROXY_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Default maximum time the proxy waits for a new leader during failover (500 ms).
pub const DEFAULT_PROXY_FAILOVER_TIMEOUT_MS: u64 = 500;

/// Configuration for the lightweight LAN HTTP leader proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanLeaderProxyConfig {
    /// Local TCP bind address for shop-floor clients (loopback by default).
    pub bind_addr: SocketAddr,
    /// Maximum HTTP request and response body bytes forwarded.
    pub max_body_bytes: usize,
    /// Maximum duration to wait for a newly elected leader when forwarding fails.
    pub failover_timeout: Duration,
}

impl Default for LanLeaderProxyConfig {
    fn default() -> Self {
        Self {
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            max_body_bytes: MAX_PROXY_BODY_BYTES,
            failover_timeout: Duration::from_millis(DEFAULT_PROXY_FAILOVER_TIMEOUT_MS),
        }
    }
}

impl LanLeaderProxyConfig {
    /// Validates proxy configuration bounds.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::InvalidConfig`] when `max_body_bytes` is zero.
    pub fn validate(&self) -> Result<(), HaError> {
        if self.max_body_bytes == 0 {
            return Err(HaError::InvalidConfig(
                "proxy max_body_bytes must be greater than zero".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrackedLeader {
    term: u64,
    leader_id: Option<u64>,
    http_url: Option<String>,
}

#[derive(Clone)]
struct ProxyState {
    leader_rx: watch::Receiver<TrackedLeader>,
    max_body_bytes: usize,
    failover_timeout: Duration,
}

/// Entrypoint for starting a lightweight LAN HTTP leader proxy.
#[derive(Debug, Clone, Copy)]
pub struct LanLeaderProxy;

impl LanLeaderProxy {
    /// Starts the LAN leader proxy watching one or more cluster [`LeadershipSubscription`]s.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::InvalidConfig`] on invalid config or empty subscriptions, or
    /// [`HaError::Proxy`] if the TCP listener fails to bind.
    pub async fn start(
        config: LanLeaderProxyConfig,
        subscriptions: Vec<LeadershipSubscription>,
    ) -> Result<LanLeaderProxyHandle, HaError> {
        config.validate()?;
        if subscriptions.is_empty() {
            return Err(HaError::InvalidConfig(
                "LanLeaderProxy requires at least one LeadershipSubscription".to_owned(),
            ));
        }

        let listener = TcpListener::bind(config.bind_addr).await.map_err(|err| {
            HaError::Proxy(format!(
                "failed to bind LAN leader proxy on {}: {err}",
                config.bind_addr
            ))
        })?;
        let local_addr = listener
            .local_addr()
            .map_err(|err| HaError::Proxy(format!("failed to read proxy local_addr: {err}")))?;

        let initial = subscriptions
            .iter()
            .map(LeadershipSubscription::current)
            .filter(|ev| ev.leader_http_url.is_some())
            .max_by_key(|ev| ev.term)
            .map_or(
                TrackedLeader {
                    term: 0,
                    leader_id: None,
                    http_url: None,
                },
                |ev| TrackedLeader {
                    term: ev.term,
                    leader_id: ev.leader_id,
                    http_url: ev.leader_http_url,
                },
            );

        let (leader_tx, leader_rx) = watch::channel(initial);
        let leader_tx = Arc::new(leader_tx);
        let best_term_lock = Arc::new(Mutex::new((0_u64, Option::<u64>::None)));

        let mut watcher_joins = Vec::with_capacity(subscriptions.len());
        for mut sub in subscriptions {
            let tx = leader_tx.clone();
            let guard_lock = best_term_lock.clone();
            watcher_joins.push(tokio::spawn(async move {
                loop {
                    let ev = sub.current();
                    if let Some(url) = ev.leader_http_url.clone() {
                        let mut best = guard_lock.lock().await;
                        if ev.term >= best.0 && (ev.term > best.0 || best.1 != ev.leader_id) {
                            *best = (ev.term, ev.leader_id);
                            let _ = tx.send(TrackedLeader {
                                term: ev.term,
                                leader_id: ev.leader_id,
                                http_url: Some(url),
                            });
                        }
                    }
                    if sub.changed().await.is_err() {
                        break;
                    }
                }
            }));
        }

        let state = ProxyState {
            leader_rx: leader_rx.clone(),
            max_body_bytes: config.max_body_bytes,
            failover_timeout: config.failover_timeout,
        };
        let app = Router::new().fallback(proxy_handler).with_state(state);

        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let server_join = tokio::spawn(async move {
            let server = axum::serve(listener, app).with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            });
            let _ = server.await;
        });

        Ok(LanLeaderProxyHandle {
            local_addr,
            leader_rx,
            lifecycle: Arc::new(Mutex::new(Some(ProxyLifecycle {
                shutdown_tx: Some(shutdown_tx),
                server_join,
                watcher_joins,
            }))),
        })
    }
}

struct ProxyLifecycle {
    shutdown_tx: Option<oneshot::Sender<()>>,
    server_join: JoinHandle<()>,
    watcher_joins: Vec<JoinHandle<()>>,
}

/// Handle to a running [`LanLeaderProxy`] instance.
#[derive(Clone)]
pub struct LanLeaderProxyHandle {
    local_addr: SocketAddr,
    leader_rx: watch::Receiver<TrackedLeader>,
    lifecycle: Arc<Mutex<Option<ProxyLifecycle>>>,
}

impl std::fmt::Debug for LanLeaderProxyHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanLeaderProxyHandle")
            .field("local_addr", &self.local_addr)
            .finish_non_exhaustive()
    }
}

impl LanLeaderProxyHandle {
    /// Returns the bound local TCP socket address of the LAN leader proxy.
    #[must_use]
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Returns the HTTP base URL (`http://host:port`) of this proxy.
    #[must_use]
    pub fn base_url(&self) -> String {
        format!("http://{}", self.local_addr)
    }

    /// Returns the HTTP base URL of the currently tracked Raft leader, if known.
    #[must_use]
    pub fn current_leader_url(&self) -> Option<String> {
        self.leader_rx.borrow().http_url.clone()
    }

    /// Gracefully shuts down the LAN leader proxy and its leadership watchers.
    pub async fn shutdown(&self) {
        let lifecycle = {
            let mut guard = self.lifecycle.lock().await;
            guard.take()
        };
        if let Some(mut lc) = lifecycle {
            if let Some(tx) = lc.shutdown_tx.take() {
                let _ = tx.send(());
            }
            for join in lc.watcher_joins {
                join.abort();
            }
            let _ = lc.server_join.await;
        }
    }
}

async fn proxy_handler(State(state): State<ProxyState>, req: Request) -> Response<Body> {
    let method = req.method().clone();
    let path_and_query = req
        .uri()
        .path_and_query()
        .map_or_else(|| "/".to_owned(), ToString::to_string);
    let headers = req.headers().clone();

    let Ok(body_bytes) = to_bytes(req.into_body(), state.max_body_bytes).await else {
        return Response::builder()
            .status(StatusCode::PAYLOAD_TOO_LARGE)
            .body(Body::from("request payload exceeds proxy size cap"))
            .unwrap_or_else(|_| Response::new(Body::empty()));
    };

    let deadline = Instant::now() + state.failover_timeout;
    let mut leader_rx = state.leader_rx.clone();

    loop {
        let tracked = leader_rx.borrow_and_update().clone();
        let Some(target_url) = tracked.http_url.clone() else {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return unavailable_response("no active Raft leader available");
            };
            if tokio::time::timeout(remaining, leader_rx.changed())
                .await
                .is_err()
            {
                return unavailable_response("timed out waiting for Raft leader");
            }
            continue;
        };

        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return unavailable_response("failover forwarding deadline exceeded");
        };

        match forward_http1(
            &target_url,
            method.as_str(),
            &path_and_query,
            &headers,
            &body_bytes,
            state.max_body_bytes,
            remaining,
        )
        .await
        {
            Ok(resp) if should_retry_leadership(&resp) => {
                let Some(wait_left) = deadline.checked_duration_since(Instant::now()) else {
                    return resp;
                };
                if tokio::time::timeout(wait_left, leader_rx.changed())
                    .await
                    .is_err()
                {
                    return resp;
                }
            }
            Ok(resp) => return resp,
            Err(_) => {
                let Some(wait_left) = deadline.checked_duration_since(Instant::now()) else {
                    return unavailable_response("active leader unreachable during failover");
                };
                if tokio::time::timeout(wait_left, leader_rx.changed())
                    .await
                    .is_err()
                {
                    return unavailable_response("timed out waiting for new leader after crash");
                }
            }
        }
    }
}

fn should_retry_leadership(resp: &Response<Body>) -> bool {
    resp.status() == StatusCode::SERVICE_UNAVAILABLE
}

fn unavailable_response(msg: &str) -> Response<Body> {
    Response::builder()
        .status(StatusCode::SERVICE_UNAVAILABLE)
        .body(Body::from(msg.to_owned()))
        .unwrap_or_else(|_| Response::new(Body::empty()))
}

async fn forward_http1(
    base_url: &str,
    method: &str,
    path_and_query: &str,
    headers: &axum::http::HeaderMap,
    body: &[u8],
    max_body_bytes: usize,
    timeout: Duration,
) -> Result<Response<Body>, HaError> {
    let authority = base_url
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_owned();
    let request_head =
        build_forward_request_head(method, path_and_query, &authority, headers, body.len());

    let fut = async move {
        let mut stream = TcpStream::connect(&authority).await.map_err(|err| {
            HaError::Proxy(format!("connect to leader `{authority}` failed: {err}"))
        })?;
        let _ = stream.set_nodelay(true);

        stream
            .write_all(request_head.as_bytes())
            .await
            .map_err(|err| HaError::Proxy(format!("write request head failed: {err}")))?;
        if !body.is_empty() {
            stream
                .write_all(body)
                .await
                .map_err(|err| HaError::Proxy(format!("write request body failed: {err}")))?;
        }
        stream
            .flush()
            .await
            .map_err(|err| HaError::Proxy(format!("flush request failed: {err}")))?;

        let raw = read_bounded_http_response(&mut stream, max_body_bytes).await?;
        parse_http1_response(&raw)
    };

    tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| HaError::Timeout("upstream leader request timed out".to_owned()))?
}

fn build_forward_request_head(
    method: &str,
    path_and_query: &str,
    authority: &str,
    headers: &axum::http::HeaderMap,
    body_len: usize,
) -> String {
    use std::fmt::Write as _;

    let mut head = format!("{method} {path_and_query} HTTP/1.1\r\nHost: {authority}\r\n");
    for (name, value) in headers {
        if *name == HOST
            || *name == CONNECTION
            || *name == CONTENT_LENGTH
            || *name == TRANSFER_ENCODING
        {
            continue;
        }
        if let Ok(val_str) = value.to_str() {
            let _ = write!(head, "{}: {val_str}\r\n", name.as_str());
        }
    }
    let _ = write!(
        head,
        "content-length: {body_len}\r\nconnection: close\r\n\r\n"
    );
    head
}

async fn read_bounded_http_response(
    stream: &mut TcpStream,
    max_body_bytes: usize,
) -> Result<Vec<u8>, HaError> {
    let max_total = max_body_bytes.saturating_add(16 * 1024);
    let mut raw = Vec::new();
    let mut buf = [0_u8; 4096];
    loop {
        let n = stream
            .read(&mut buf)
            .await
            .map_err(|err| HaError::Proxy(format!("read response failed: {err}")))?;
        if n == 0 {
            break;
        }
        if raw.len().saturating_add(n) > max_total {
            return Err(HaError::Proxy(
                "upstream response exceeded proxy size cap".to_owned(),
            ));
        }
        raw.extend_from_slice(&buf[..n]);
    }
    Ok(raw)
}

fn parse_http1_response(raw: &[u8]) -> Result<Response<Body>, HaError> {
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| HaError::Proxy("malformed HTTP response from leader".to_owned()))?;
    let head_str = std::str::from_utf8(&raw[..header_end])
        .map_err(|err| HaError::Proxy(format!("non-UTF8 response headers: {err}")))?;
    let mut lines = head_str.lines();
    let status_code = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .and_then(|code| StatusCode::from_u16(code).ok())
        .unwrap_or(StatusCode::BAD_GATEWAY);

    let mut builder = Response::builder().status(status_code);
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if key.eq_ignore_ascii_case("transfer-encoding")
                || key.eq_ignore_ascii_case("connection")
                || key.eq_ignore_ascii_case("content-length")
            {
                continue;
            }
            if let (Ok(hname), Ok(hval)) = (
                HeaderName::from_bytes(key.as_bytes()),
                HeaderValue::from_str(val),
            ) {
                builder = builder.header(hname, hval);
            }
        }
    }

    let resp_body = raw[header_end + 4..].to_vec();
    builder
        .body(Body::from(resp_body))
        .map_err(|err| HaError::Proxy(format!("failed to build proxy response: {err}")))
}
