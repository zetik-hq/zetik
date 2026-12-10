//! Pure-Rust HTTP/1.1 JSON Raft RPC transport with payload bounds and partition hooks.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeSet;
use std::fmt::{Debug, Formatter, Write as _};
use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use openraft::OptionalSend;
use openraft::errors::{RPCError, ReplicationClosed, StreamingError, Unreachable};
use openraft::network::{RPCOption, RaftNetworkFactory, RaftNetworkV2};
use openraft::raft::{
    AppendEntriesRequest, AppendResult, SnapshotResponse, StreamAppendResult, VoteRequest,
    VoteResponse,
};
use openraft::type_config::alias::{SnapshotMetaOf, SnapshotOf, VoteOf};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use zetik_crypto::{compute_hmac_sha256, verify_hmac_sha256};

use crate::error::HaError;
use crate::raft_types::{HaRaft, HaRaftNode, HaSnapshotData, HaTypeConfig};

/// Custom HTTP header identifying the sending Raft node for partition enforcement.
const HEADER_RAFT_SENDER: &str = "x-zetik-raft-sender";

/// Custom HTTP header carrying the hex-encoded HMAC-SHA256 tag over `path || body`.
const HEADER_RAFT_AUTH: &str = "x-zetik-raft-auth";

/// Shared bidirectional peer partition filter for deterministic network-split tests.
#[derive(Debug, Default, Clone)]
pub(crate) struct PeerPartitionFilter {
    blocked_peers: Arc<RwLock<BTreeSet<u64>>>,
}

impl PeerPartitionFilter {
    pub(crate) fn block_peer(&self, peer_id: u64) {
        if let Ok(mut guard) = self.blocked_peers.write() {
            guard.insert(peer_id);
        }
    }

    pub(crate) fn unblock_peer(&self, peer_id: u64) {
        if let Ok(mut guard) = self.blocked_peers.write() {
            guard.remove(&peer_id);
        }
    }

    pub(crate) fn is_blocked(&self, peer_id: u64) -> bool {
        self.blocked_peers
            .read()
            .is_ok_and(|guard| guard.contains(&peer_id))
    }
}

/// Wire payload for transferring a full Raft snapshot over HTTP/1.1 JSON.
#[derive(Debug, Serialize, Deserialize)]
struct FullSnapshotWireRequest {
    vote: VoteOf<HaTypeConfig>,
    meta: SnapshotMetaOf<HaTypeConfig>,
    data: Vec<u8>,
}

#[derive(Clone)]
struct RpcServerState {
    raft: HaRaft,
    partition: PeerPartitionFilter,
    cluster_auth_secret: Option<[u8; 32]>,
}

/// Running inter-node Raft RPC server handle.
pub(crate) struct RaftRpcServerHandle {
    pub(crate) local_addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: Option<JoinHandle<()>>,
}

impl RaftRpcServerHandle {
    pub(crate) fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(join) = self.join.take() {
            join.abort();
        }
    }
}

impl Drop for RaftRpcServerHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

/// Starts the bounded Axum HTTP/1.1 Raft RPC server on `bind_addr`.
pub(crate) async fn spawn_raft_rpc_server(
    bind_addr: SocketAddr,
    raft: HaRaft,
    partition: PeerPartitionFilter,
    max_payload_bytes: usize,
    cluster_auth_secret: Option<[u8; 32]>,
) -> Result<RaftRpcServerHandle, HaError> {
    let listener = TcpListener::bind(bind_addr).await.map_err(|err| {
        HaError::Transport(format!(
            "failed to bind Raft RPC listener {bind_addr}: {err}"
        ))
    })?;
    let local_addr = listener.local_addr().map_err(|err| {
        HaError::Transport(format!("failed to inspect Raft RPC local addr: {err}"))
    })?;

    let state = RpcServerState {
        raft,
        partition,
        cluster_auth_secret,
    };
    let app = Router::new()
        .route("/raft/append", post(handle_append_entries))
        .route("/raft/vote", post(handle_vote))
        .route("/raft/pre-vote", post(handle_pre_vote))
        .route("/raft/snapshot", post(handle_full_snapshot))
        .layer(DefaultBodyLimit::max(max_payload_bytes))
        .with_state(state);

    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let join = tokio::spawn(async move {
        let server = axum::serve(listener, app).with_graceful_shutdown(async move {
            let _ = shutdown_rx.await;
        });
        let _ = server.await;
    });

    Ok(RaftRpcServerHandle {
        local_addr,
        shutdown_tx: Some(shutdown_tx),
        join: Some(join),
    })
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn decode_hex_32(raw: &str) -> Option<[u8; 32]> {
    let trimmed = raw.trim();
    if trimmed.len() != 64 {
        return None;
    }
    let mut out = [0_u8; 32];
    for (idx, pair) in trimmed.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let s = std::str::from_utf8(pair).ok()?;
        out[idx] = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

fn build_mac_message(path: &str, body: &[u8]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(path.len().saturating_add(body.len()));
    msg.extend_from_slice(path.as_bytes());
    msg.extend_from_slice(body);
    msg
}

fn check_raft_auth(
    headers: &HeaderMap,
    path: &str,
    body: &[u8],
    cluster_auth_secret: Option<&[u8; 32]>,
) -> Result<(), StatusCode> {
    let Some(secret) = cluster_auth_secret else {
        return Ok(());
    };
    let raw_mac = headers
        .get(HEADER_RAFT_AUTH)
        .and_then(|v| v.to_str().ok())
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let expected_tag = decode_hex_32(raw_mac).ok_or(StatusCode::UNAUTHORIZED)?;
    let msg = build_mac_message(path, body);
    if !verify_hmac_sha256(secret, &msg, &expected_tag) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(())
}

fn check_sender_allowed(
    headers: &HeaderMap,
    partition: &PeerPartitionFilter,
) -> Result<(), StatusCode> {
    if let Some(sender_id) = headers
        .get(HEADER_RAFT_SENDER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        && partition.is_blocked(sender_id)
    {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    Ok(())
}

async fn handle_append_entries(
    State(state): State<RpcServerState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<StreamAppendResult<HaTypeConfig>>, StatusCode> {
    check_raft_auth(
        &headers,
        "/raft/append",
        &body,
        state.cluster_auth_secret.as_ref(),
    )?;
    check_sender_allowed(&headers, &state.partition)?;
    let req: AppendEntriesRequest<HaTypeConfig> =
        serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let result = state
        .raft
        .append_entries(req)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(result.map_err(Into::into)))
}

async fn handle_vote(
    State(state): State<RpcServerState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<VoteResponse<HaTypeConfig>>, StatusCode> {
    check_raft_auth(
        &headers,
        "/raft/vote",
        &body,
        state.cluster_auth_secret.as_ref(),
    )?;
    check_sender_allowed(&headers, &state.partition)?;
    let req: VoteRequest<HaTypeConfig> =
        serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let resp = state
        .raft
        .vote(req)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(resp))
}

async fn handle_pre_vote(
    State(state): State<RpcServerState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<VoteResponse<HaTypeConfig>>, StatusCode> {
    check_raft_auth(
        &headers,
        "/raft/pre-vote",
        &body,
        state.cluster_auth_secret.as_ref(),
    )?;
    check_sender_allowed(&headers, &state.partition)?;
    let req: VoteRequest<HaTypeConfig> =
        serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let resp = state
        .raft
        .pre_vote(req)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(resp))
}

async fn handle_full_snapshot(
    State(state): State<RpcServerState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<SnapshotResponse<HaTypeConfig>>, StatusCode> {
    check_raft_auth(
        &headers,
        "/raft/snapshot",
        &body,
        state.cluster_auth_secret.as_ref(),
    )?;
    check_sender_allowed(&headers, &state.partition)?;
    let req: FullSnapshotWireRequest =
        serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let snapshot = SnapshotOf::<HaTypeConfig, HaSnapshotData> {
        meta: req.meta,
        snapshot: HaSnapshotData::new(req.data),
    };
    let resp = state
        .raft
        .install_full_snapshot(req.vote, snapshot)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(resp))
}

/// Factory creating bounded HTTP/1.1 JSON Raft RPC clients to cluster peers.
#[derive(Clone)]
pub(crate) struct HaNetworkFactory {
    local_node_id: u64,
    partition: PeerPartitionFilter,
    max_payload_bytes: usize,
    cluster_auth_secret: Option<[u8; 32]>,
}

impl Debug for HaNetworkFactory {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HaNetworkFactory")
            .field("local_node_id", &self.local_node_id)
            .field("max_payload_bytes", &self.max_payload_bytes)
            .field(
                "cluster_auth_secret",
                &self.cluster_auth_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .finish_non_exhaustive()
    }
}

impl HaNetworkFactory {
    pub(crate) fn new(
        local_node_id: u64,
        partition: PeerPartitionFilter,
        max_payload_bytes: usize,
        cluster_auth_secret: Option<[u8; 32]>,
    ) -> Self {
        Self {
            local_node_id,
            partition,
            max_payload_bytes,
            cluster_auth_secret,
        }
    }
}

/// Per-target HTTP/1.1 JSON Raft RPC client.
#[derive(Clone)]
pub(crate) struct HaNetworkClient {
    local_node_id: u64,
    target_id: u64,
    target_addr: String,
    partition: PeerPartitionFilter,
    max_payload_bytes: usize,
    cluster_auth_secret: Option<[u8; 32]>,
}

impl Debug for HaNetworkClient {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HaNetworkClient")
            .field("local_node_id", &self.local_node_id)
            .field("target_id", &self.target_id)
            .field("target_addr", &self.target_addr)
            .field("max_payload_bytes", &self.max_payload_bytes)
            .field(
                "cluster_auth_secret",
                &self.cluster_auth_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .finish_non_exhaustive()
    }
}

impl RaftNetworkFactory<HaTypeConfig> for HaNetworkFactory {
    type Network = HaNetworkClient;

    fn new_client(
        &mut self,
        target: u64,
        node: &HaRaftNode,
    ) -> impl Future<Output = Self::Network> {
        std::future::ready(HaNetworkClient {
            local_node_id: self.local_node_id,
            target_id: target,
            target_addr: node.raft_addr.clone(),
            partition: self.partition.clone(),
            max_payload_bytes: self.max_payload_bytes,
            cluster_auth_secret: self.cluster_auth_secret,
        })
    }
}

impl HaNetworkClient {
    async fn post_json<Req, Resp>(
        &self,
        path: &str,
        payload: &Req,
        timeout: Duration,
    ) -> Result<Resp, io::Error>
    where
        Req: Serialize,
        Resp: for<'de> Deserialize<'de>,
    {
        if self.partition.is_blocked(self.target_id) {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                format!("peer {} isolated by partition filter", self.target_id),
            ));
        }

        let body = serde_json::to_vec(payload)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        if body.len() > self.max_payload_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Raft RPC payload {} bytes exceeds max {} bytes",
                    body.len(),
                    self.max_payload_bytes
                ),
            ));
        }

        let max_resp = self.max_payload_bytes;
        let target_addr = self.target_addr.clone();
        let sender_id = self.local_node_id;
        let path_owned = path.to_owned();
        let auth_header = self.cluster_auth_secret.map(|secret| {
            let msg = build_mac_message(path, &body);
            let tag = compute_hmac_sha256(&secret, &msg);
            format!("{HEADER_RAFT_AUTH}: {}\r\n", encode_hex(&tag))
        });

        let fut = async move {
            let mut stream = TcpStream::connect(&target_addr).await?;
            let _ = stream.set_nodelay(true);

            let auth_line = auth_header.as_deref().unwrap_or("");
            let request_head = format!(
                "POST {path_owned} HTTP/1.1\r\nHost: {target_addr}\r\nContent-Type: application/json\r\n{HEADER_RAFT_SENDER}: {sender_id}\r\n{auth_line}Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(request_head.as_bytes()).await?;
            stream.write_all(&body).await?;
            stream.flush().await?;

            // Bound total HTTP response bytes (headers + body).
            let max_total = max_resp.saturating_add(16 * 1024);
            let mut raw = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
                let read = stream.read(&mut chunk).await?;
                if read == 0 {
                    break;
                }
                if raw.len().saturating_add(read) > max_total {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Raft RPC response exceeded bound of {max_resp} bytes"),
                    ));
                }
                raw.extend_from_slice(&chunk[..read]);
            }

            let header_end = raw
                .windows(4)
                .position(|w| w == b"\r\n\r\n")
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "malformed HTTP response from Raft peer",
                    )
                })?;
            let head_str = std::str::from_utf8(&raw[..header_end]).map_err(|err| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("non-UTF8 header: {err}"),
                )
            })?;
            let status_code = head_str
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|code| code.parse::<u16>().ok())
                .unwrap_or(500);
            let resp_body = &raw[header_end + 4..];
            if status_code != 200 {
                return Err(io::Error::new(
                    io::ErrorKind::ConnectionReset,
                    format!("Raft peer returned HTTP {status_code}"),
                ));
            }
            if resp_body.len() > max_resp {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "Raft RPC response body {} bytes exceeds max {max_resp}",
                        resp_body.len()
                    ),
                ));
            }
            serde_json::from_slice::<Resp>(resp_body)
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
        };

        tokio::time::timeout(timeout, fut)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Raft RPC timed out"))?
    }
}

impl RaftNetworkV2<HaTypeConfig> for HaNetworkClient {
    type SnapshotData = HaSnapshotData;

    async fn append_entries(
        &mut self,
        rpc: AppendEntriesRequest<HaTypeConfig>,
        option: RPCOption,
    ) -> Result<AppendResult<HaTypeConfig>, RPCError<HaTypeConfig>> {
        let timeout = option.soft_ttl().max(Duration::from_millis(250));
        let wire: StreamAppendResult<HaTypeConfig> = self
            .post_json("/raft/append", &rpc, timeout)
            .await
            .map_err(|err| RPCError::Unreachable(Unreachable::new(&err)))?;
        Ok(wire.map_err(Into::into))
    }

    async fn vote(
        &mut self,
        rpc: VoteRequest<HaTypeConfig>,
        option: RPCOption,
    ) -> Result<VoteResponse<HaTypeConfig>, RPCError<HaTypeConfig>> {
        let timeout = option.soft_ttl().max(Duration::from_millis(250));
        self.post_json("/raft/vote", &rpc, timeout)
            .await
            .map_err(|err| RPCError::Unreachable(Unreachable::new(&err)))
    }

    async fn pre_vote(
        &mut self,
        rpc: VoteRequest<HaTypeConfig>,
        option: RPCOption,
    ) -> Result<VoteResponse<HaTypeConfig>, RPCError<HaTypeConfig>> {
        let timeout = option.soft_ttl().max(Duration::from_millis(250));
        self.post_json("/raft/pre-vote", &rpc, timeout)
            .await
            .map_err(|err| RPCError::Unreachable(Unreachable::new(&err)))
    }

    async fn full_snapshot(
        &mut self,
        vote: VoteOf<HaTypeConfig>,
        snapshot: SnapshotOf<HaTypeConfig, Self::SnapshotData>,
        cancel: impl Future<Output = ReplicationClosed> + OptionalSend + 'static,
        option: RPCOption,
    ) -> Result<SnapshotResponse<HaTypeConfig>, StreamingError<HaTypeConfig>> {
        let timeout = option.soft_ttl().max(Duration::from_secs(2));
        let req = FullSnapshotWireRequest {
            vote,
            meta: snapshot.meta,
            data: snapshot.snapshot.into_inner(),
        };
        tokio::select! {
            closed = cancel => Err(StreamingError::Closed(closed)),
            res = self.post_json::<_, SnapshotResponse<HaTypeConfig>>("/raft/snapshot", &req, timeout) => {
                res.map_err(|err| StreamingError::Unreachable(Unreachable::new(&err)))
            }
        }
    }
}
