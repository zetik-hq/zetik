//! Outbound PQC WSS/Yamux session lifecycle, E2E handshake, RPC dispatch, and Kill Switch.

// Rust guideline compliant 2026-12-12

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Instant;

use futures_util::future::poll_fn;
use futures_util::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{Level, event};
use yamux::{
    Config as YamuxConfig, Connection as YamuxConnection, Mode as YamuxMode, Stream as YamuxStream,
};
use zetik_crypto::{
    AssistCipherState, AssistEdgeHandshake, AssistRole, AssistSessionKeys, AssistSupportHandshake,
    CompositeSigningKey, CompositeVerifyingKey, EdgeHello, SupportAuth, compute_content_hash,
};

use crate::appliance::{
    ApplianceMaintenance, Level3ActionRecord, UnitLogReport, clamp_unit_log_lines,
};
use crate::error::AssistError;
use crate::rpc::{
    AssistLevel, AssistRpcHandler, AssistRpcRequest, AssistRpcResponse, authorize_rpc,
};
use crate::transport::{RelayEndpoint, connect_relay_ws, post_relay_extend};

/// Maximum encrypted frame payload accepted on a Yamux stream (4 MiB).
///
/// Caps per-frame allocation to prevent memory exhaustion over compromised relays.
const MAX_FRAME_LEN: usize = 4 * 1024 * 1024;
/// Buffer size in bytes for Level 2 single-IP printer TCP port-forward reads.
const PORT_FORWARD_CHUNK_LEN: usize = 8192;
/// Plaintext handshake confirmation sentinel exchanged over encrypted control stream 1.
const HANDSHAKE_ACK_PLAINTEXT: &[u8] = b"ZTK-ASSIST-OK-v1";
/// 4-byte trigger sent by Support on Yamux stream 1 to flush lazy Yamux SYN immediately.
const CONTROL_INIT_MAGIC: &[u8; 4] = b"ZTK1";

/// Reason a `zetik-assist` tele-maintenance session terminated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminationReason {
    /// Local administrator triggered the Kill Switch (`POST /api/v1/assist/kill` or CLI).
    KillSwitch,
    /// Session reached its maximum allowed duration.
    Expired,
    /// Remote support peer closed the tunnel.
    PeerDisconnected,
    /// Inner post-quantum mutual authentication failed or rejected an unauthorized key.
    AuthFailed,
    /// Operating system signal (e.g. `SIGTERM` / `SIGINT`) terminated the daemon.
    Signal,
}

impl TerminationReason {
    /// Returns the canonical lowercase label recorded in `print_ledger`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KillSwitch => "kill_switch",
            Self::Expired => "expired",
            Self::PeerDisconnected => "peer_disconnected",
            Self::AuthFailed => "auth_failed",
            Self::Signal => "signal",
        }
    }
}

/// Audit summary produced when an edge tele-maintenance session terminates.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AssistSessionSummary {
    /// Unique identifier of the terminated assist session.
    pub session_id: String,
    /// Single-use `ZTK-XXX-YYY` rendezvous code used for pairing.
    pub code: String,
    /// Authorization level active during the session.
    pub level: AssistLevel,
    /// Total elapsed session duration in milliseconds.
    pub duration_ms: i64,
    /// Ordered list of audited resources accessed during the session.
    pub resources_read: Vec<String>,
    /// Reason the session ended.
    pub termination_reason: TerminationReason,
}

/// Configuration for launching an outbound `zetik-edge` tele-maintenance session.
pub struct EdgeAssistConfig {
    /// Unique session identifier recorded in SSE events and `print_ledger`.
    pub session_id: String,
    /// Ephemeral `ZTK-XXX-YYY` rendezvous code registered on `zetik-relay`.
    pub code: String,
    /// Granted authorization level (Level 1 or Level 2 single-IP printer lock).
    pub level: AssistLevel,
    /// Outbound `zetik-relay` endpoint (with optional corporate HTTP `CONNECT` proxy).
    pub relay: RelayEndpoint,
    /// Edge node's composite `Ed25519 + ML-DSA-65` signing key.
    pub edge_signing_key: Arc<CompositeSigningKey>,
    /// Allowlist of authorized support engineer composite verifying keys.
    pub authorized_support_keys: Vec<CompositeVerifyingKey>,
}

impl std::fmt::Debug for EdgeAssistConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EdgeAssistConfig")
            .field("session_id", &self.session_id)
            .field("code", &self.code)
            .field("level", &self.level)
            .field("relay", &self.relay)
            .field(
                "authorized_support_keys",
                &self.authorized_support_keys.len(),
            )
            .finish_non_exhaustive()
    }
}

/// Active handle to a running outbound `zetik-assist` edge session with Kill Switch control.
pub struct EdgeAssistSessionHandle {
    cancel: CancellationToken,
    kill_reason: Arc<Mutex<Option<TerminationReason>>>,
    code: String,
    relay: RelayEndpoint,
    extend_token: Option<String>,
    negotiated_kx: Option<String>,
    join_handle: JoinHandle<AssistSessionSummary>,
}

impl std::fmt::Debug for EdgeAssistSessionHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EdgeAssistSessionHandle")
            .field("code", &self.code)
            .field("relay", &self.relay)
            .field(
                "extend_token",
                &self.extend_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("negotiated_kx", &self.negotiated_kx)
            .finish_non_exhaustive()
    }
}

impl EdgeAssistSessionHandle {
    /// Returns the opaque host extension token returned by `zetik-relay`, if any.
    #[must_use]
    pub fn extend_token(&self) -> Option<&str> {
        self.extend_token.as_deref()
    }

    /// Returns the outer TLS 1.3 negotiated key exchange group name (expected `"X25519MLKEM768"`).
    #[must_use]
    pub fn negotiated_kx(&self) -> Option<&str> {
        self.negotiated_kx.as_deref()
    }

    /// Returns a cloned [`CancellationToken`] for internal Kill Switch or signal wiring.
    #[must_use]
    #[expect(
        dead_code,
        reason = "Retained for internal kill-switch and signal wiring"
    )]
    pub(crate) fn cancellation_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    /// Propagates a session duration extension to `zetik-relay` via HTTPS `POST /v1/relay/extend/{code}`.
    ///
    /// # Errors
    ///
    /// Returns [`AssistError::Protocol`] if no extend token was issued or the relay rejects
    /// the extension, or [`AssistError::Io`] / [`AssistError::Tls`] on transport failure.
    pub async fn extend(&self, extra_ms: i64) -> Result<i64, AssistError> {
        let token = self.extend_token.as_deref().ok_or_else(|| {
            AssistError::Protocol("relay did not issue an extend token for this session".to_owned())
        })?;
        post_relay_extend(&self.relay, &self.code, token, extra_ms).await
    }

    /// Triggers the Kill Switch, zeroizes RAM session keys, and returns the audit summary.
    pub async fn kill(self, reason: TerminationReason) -> AssistSessionSummary {
        {
            let mut guard = self
                .kill_reason
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *guard = Some(reason);
        }
        self.cancel.cancel();
        self.wait_for_exit().await
    }

    /// Waits for the session to finish naturally (or after cancellation) and returns its summary.
    pub async fn wait_for_exit(self) -> AssistSessionSummary {
        match self.join_handle.await {
            Ok(summary) => summary,
            Err(_) => AssistSessionSummary {
                session_id: String::new(),
                code: String::new(),
                level: AssistLevel::Level1,
                duration_ms: 0,
                resources_read: Vec::new(),
                termination_reason: TerminationReason::KillSwitch,
            },
        }
    }
}

/// Initiates an outbound-only PQC WSS/Yamux tunnel from `zetik-edge` to `zetik-relay`.
///
/// Opens zero listening ports on the edge host.
///
/// # Errors
///
/// Returns [`AssistError`] if dialing the proxy/relay, TLS 1.3 handshake, or WSS upgrade fails.
pub async fn start_edge_assist_session(
    config: EdgeAssistConfig,
    handler: Arc<dyn AssistRpcHandler>,
) -> Result<EdgeAssistSessionHandle, AssistError> {
    let path = format!("/v1/relay/host/{}", config.code);
    let connected = connect_relay_ws(&config.relay, &path).await?;
    let extend_token = connected.extend_token;
    let negotiated_kx = connected.negotiated_kx;
    let code = config.code.clone();
    let relay = config.relay.clone();

    let cancel = CancellationToken::new();
    let kill_reason = Arc::new(Mutex::new(None));
    let yamux_conn =
        YamuxConnection::new(connected.stream, YamuxConfig::default(), YamuxMode::Server);

    let cancel_clone = cancel.clone();
    let kill_reason_clone = kill_reason.clone();
    let join_handle = tokio::spawn(async move {
        run_edge_session_loop(config, handler, yamux_conn, cancel_clone, kill_reason_clone).await
    });

    Ok(EdgeAssistSessionHandle {
        cancel,
        kill_reason,
        code,
        relay,
        extend_token,
        negotiated_kx,
        join_handle,
    })
}

fn spawn_yamux_server_driver<T>(
    mut yamux_conn: YamuxConnection<T>,
    cancel: CancellationToken,
) -> (mpsc::Receiver<YamuxStream>, JoinHandle<()>)
where
    T: futures_util::io::AsyncRead + futures_util::io::AsyncWrite + Unpin + Send + 'static,
{
    let (inbound_tx, inbound_rx) = mpsc::channel::<YamuxStream>(32);
    let driver_handle = tokio::spawn(async move {
        loop {
            let next_stream = tokio::select! {
                () = cancel.cancelled() => break,
                res = poll_fn(|cx| yamux_conn.poll_next_inbound(cx)) => res,
            };
            match next_stream {
                Some(Ok(stream)) => {
                    if inbound_tx.send(stream).await.is_err() {
                        break;
                    }
                }
                Some(Err(_)) | None => break,
            }
        }
        let _ = poll_fn(|cx| yamux_conn.poll_close(cx)).await;
    });
    (inbound_rx, driver_handle)
}

async fn run_edge_session_loop<T>(
    config: EdgeAssistConfig,
    handler: Arc<dyn AssistRpcHandler>,
    yamux_conn: YamuxConnection<T>,
    cancel: CancellationToken,
    kill_reason: Arc<Mutex<Option<TerminationReason>>>,
) -> AssistSessionSummary
where
    T: futures_util::io::AsyncRead + futures_util::io::AsyncWrite + Unpin + Send + 'static,
{
    let started = Instant::now();
    let resources_read = Arc::new(Mutex::new(Vec::<String>::new()));
    let (mut inbound_rx, driver_handle) = spawn_yamux_server_driver(yamux_conn, cancel.clone());

    // Wait for Support's Yamux control stream (stream 1) or Kill Switch.
    let first_stream = tokio::select! {
        () = cancel.cancelled() => None,
        stream = inbound_rx.recv() => stream,
    };

    let mut termination_reason = TerminationReason::PeerDisconnected;
    let mut active_keys: Option<Arc<Mutex<AssistSessionKeys>>> = None;

    if let Some(mut control_stream) = first_stream {
        match perform_edge_e2e_handshake(&config, &mut control_stream, &cancel).await {
            Ok(keys) => {
                let shared_keys = Arc::new(Mutex::new(keys));
                active_keys = Some(shared_keys.clone());
                loop {
                    let next = tokio::select! {
                        biased;
                        () = cancel.cancelled() => {
                            termination_reason = resolve_cancel_reason(&kill_reason);
                            break;
                        }
                        stream = inbound_rx.recv() => stream,
                    };
                    let Some(stream) = next else {
                        termination_reason = if cancel.is_cancelled() {
                            resolve_cancel_reason(&kill_reason)
                        } else {
                            TerminationReason::PeerDisconnected
                        };
                        break;
                    };
                    let stream_keys = shared_keys.clone();
                    let stream_handler = handler.clone();
                    let stream_resources = resources_read.clone();
                    let stream_cancel = cancel.clone();
                    let level = config.level;
                    tokio::spawn(async move {
                        handle_edge_rpc_stream(
                            stream,
                            level,
                            stream_keys,
                            stream_handler,
                            stream_resources,
                            stream_cancel,
                        )
                        .await;
                    });
                }
            }
            Err(AssistError::Cancelled) => {
                termination_reason = resolve_cancel_reason(&kill_reason);
            }
            Err(err) => {
                event!(Level::WARN, error = %err, "inner PQC handshake rejected peer");
                termination_reason = TerminationReason::AuthFailed;
            }
        }
    } else if cancel.is_cancelled() {
        termination_reason = resolve_cancel_reason(&kill_reason);
    }

    // Explicitly zeroize session keys in RAM and tear down Yamux driver immediately.
    cancel.cancel();
    if let Some(keys_mutex) = active_keys {
        let mut guard = keys_mutex
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.zeroize_state();
    }
    driver_handle.abort();
    let _ = driver_handle.await;

    let duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
    let audited_resources = resources_read
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();

    AssistSessionSummary {
        session_id: config.session_id,
        code: config.code,
        level: config.level,
        duration_ms,
        resources_read: audited_resources,
        termination_reason,
    }
}

async fn perform_edge_e2e_handshake(
    config: &EdgeAssistConfig,
    stream: &mut YamuxStream,
    cancel: &CancellationToken,
) -> Result<AssistSessionKeys, AssistError> {
    let mut magic = [0_u8; 4];
    tokio::select! {
        () = cancel.cancelled() => return Err(AssistError::Cancelled),
        res = stream.read_exact(&mut magic) => {
            res.map_err(|e| AssistError::Io(e.to_string()))?;
        }
    }
    if &magic != CONTROL_INIT_MAGIC {
        return Err(AssistError::Protocol(
            "invalid assist control stream magic".to_owned(),
        ));
    }

    let (edge_hs, hello) = AssistEdgeHandshake::initiate(
        config.code.clone(),
        &config.edge_signing_key,
        config.authorized_support_keys.clone(),
    )?;

    let hello_bytes = hello.to_bytes();
    tokio::select! {
        () = cancel.cancelled() => return Err(AssistError::Cancelled),
        res = write_len_frame(stream, &hello_bytes) => res?,
    }

    let auth_bytes = tokio::select! {
        () = cancel.cancelled() => return Err(AssistError::Cancelled),
        res = read_len_frame(stream) => res?,
    };
    let support_auth = SupportAuth::from_bytes(&auth_bytes)?;
    let keys = edge_hs.complete(&support_auth)?;

    let mut ack_cipher = keys.derive_stream_cipher(stream.id().val(), AssistRole::Edge)?;
    let ack_frame = ack_cipher.seal_frame(HANDSHAKE_ACK_PLAINTEXT)?;
    ack_cipher.zeroize_state();

    tokio::select! {
        () = cancel.cancelled() => return Err(AssistError::Cancelled),
        res = write_len_frame(stream, &ack_frame) => res?,
    }
    Ok(keys)
}

async fn handle_edge_rpc_stream(
    mut stream: YamuxStream,
    level: AssistLevel,
    keys: Arc<Mutex<AssistSessionKeys>>,
    handler: Arc<dyn AssistRpcHandler>,
    resources_read: Arc<Mutex<Vec<String>>>,
    cancel: CancellationToken,
) {
    let stream_id = stream.id().val();
    let mut cipher = {
        let guard = keys
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match guard.derive_stream_cipher(stream_id, AssistRole::Edge) {
            Ok(c) => c,
            Err(_) => return,
        }
    };

    let req_frame = tokio::select! {
        () = cancel.cancelled() => {
            cipher.zeroize_state();
            return;
        }
        res = read_len_frame(&mut stream) => {
            if let Ok(frame) = res {
                frame
            } else {
                cipher.zeroize_state();
                return;
            }
        }
    };

    let Ok(plaintext) = cipher.open_frame(&req_frame) else {
        cipher.zeroize_state();
        return;
    };

    let request: AssistRpcRequest = match serde_json::from_slice(&plaintext) {
        Ok(req) => req,
        Err(err) => {
            let _ = send_encrypted_response(
                &mut stream,
                &mut cipher,
                &AssistRpcResponse::Error {
                    code: "bad_request".to_owned(),
                    message: err.to_string(),
                },
            )
            .await;
            cipher.zeroize_state();
            return;
        }
    };

    let resource_label = match authorize_rpc(&level, &request) {
        Ok(label) => label,
        Err(err) => {
            let (code, message) = match err {
                AssistError::Forbidden(msg) => ("forbidden", msg),
                other => ("error", other.to_string()),
            };
            let _ = send_encrypted_response(
                &mut stream,
                &mut cipher,
                &AssistRpcResponse::Error {
                    code: code.to_owned(),
                    message,
                },
            )
            .await;
            cipher.zeroize_state();
            return;
        }
    };

    {
        let mut guard = resources_read
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.push(resource_label);
    }

    if let AssistRpcRequest::OpenPrinterPortForward {
        target_ip,
        target_port,
    } = request
    {
        run_printer_port_forward(stream, cipher, target_ip, target_port, cancel).await;
        return;
    }

    let response = if request.is_level3() {
        // The Kill Switch wins over a request that has not started yet.
        if cancel.is_cancelled() {
            cipher.zeroize_state();
            return;
        }
        execute_level3_rpc(handler.as_ref(), request).await
    } else {
        dispatch_rpc_handler(handler.as_ref(), request).await
    };
    if !cancel.is_cancelled() {
        let _ = send_encrypted_response(&mut stream, &mut cipher, &response).await;
    }
    cipher.zeroize_state();
}

/// Runs one authorized Level-3 RPC, clamps its output, and audits it.
///
/// An RPC that started always runs to completion and is always audited, even
/// when the Kill Switch fires meanwhile: the tunnel is already severed, but
/// the ledger must still show what touched the appliance.
async fn execute_level3_rpc(
    handler: &dyn AssistRpcHandler,
    request: AssistRpcRequest,
) -> AssistRpcResponse {
    let Some(appliance) = handler.appliance() else {
        return AssistRpcResponse::Error {
            code: "unavailable".to_owned(),
            message: "Level-3 maintenance needs a Zetik OS appliance host".to_owned(),
        };
    };
    let rpc = request.method_name().to_owned();
    let target = request.level3_target().map(|unit| unit.as_str().to_owned());
    let outcome = dispatch_level3(appliance, request).await;
    let exit_status = match &outcome {
        Ok(AssistRpcResponse::ServiceRestarted { report }) => report.exit_status,
        Ok(_) => 0,
        Err(_) => 1,
    };
    let response = outcome.unwrap_or_else(|err| AssistRpcResponse::Error {
        code: "handler_error".to_owned(),
        message: err.to_string(),
    });
    let output = match serde_json::to_vec(&response) {
        Ok(bytes) => bytes,
        Err(err) => {
            return AssistRpcResponse::Error {
                code: "internal".to_owned(),
                message: err.to_string(),
            };
        }
    };
    let record = Level3ActionRecord {
        rpc,
        target,
        exit_status,
        output_sha512: compute_content_hash(&output).to_string(),
        output_bytes: u64::try_from(output.len()).unwrap_or(u64::MAX),
    };
    match handler.record_level3_action(record).await {
        Ok(()) => response,
        Err(err) => {
            event!(Level::ERROR, error = %err, "Level-3 action could not be audited");
            AssistRpcResponse::Error {
                code: "audit_failed".to_owned(),
                message: err.to_string(),
            }
        }
    }
}

async fn dispatch_level3(
    appliance: &dyn ApplianceMaintenance,
    request: AssistRpcRequest,
) -> Result<AssistRpcResponse, AssistError> {
    Ok(match request {
        AssistRpcRequest::GetSlotStatus => AssistRpcResponse::SlotStatus {
            report: appliance.slot_status().await?,
        },
        AssistRpcRequest::GetUnitLogs {
            unit,
            max_lines,
            max_bytes,
        } => {
            let raw = appliance
                .unit_logs(unit.clone(), max_lines, max_bytes)
                .await?;
            let (lines, truncated) = clamp_unit_log_lines(raw, max_lines, max_bytes);
            AssistRpcResponse::UnitLogs {
                report: UnitLogReport {
                    unit,
                    lines,
                    truncated,
                },
            }
        }
        AssistRpcRequest::GetHostDiagnostics => AssistRpcResponse::HostDiagnostics {
            report: appliance.host_diagnostics().await?,
        },
        AssistRpcRequest::RestartZetikService { unit } => AssistRpcResponse::ServiceRestarted {
            report: appliance.restart_service(unit).await?,
        },
        AssistRpcRequest::TriggerAbRollback => AssistRpcResponse::AbRollback {
            report: appliance.trigger_ab_rollback().await?,
        },
        AssistRpcRequest::CheckDrStatus => AssistRpcResponse::DrStatus {
            report: appliance.dr_status().await?,
        },
        other => {
            return Err(AssistError::Protocol(format!(
                "{} is not a Level-3 RPC",
                other.method_name()
            )));
        }
    })
}

async fn dispatch_rpc_handler(
    handler: &dyn AssistRpcHandler,
    request: AssistRpcRequest,
) -> AssistRpcResponse {
    match request {
        AssistRpcRequest::GetLogs { limit } => match handler.get_logs(limit).await {
            Ok(entries) => AssistRpcResponse::Logs { entries },
            Err(err) => AssistRpcResponse::Error {
                code: "handler_error".to_owned(),
                message: err.to_string(),
            },
        },
        AssistRpcRequest::GetRecentJobs { limit } => match handler.get_recent_jobs(limit).await {
            Ok(jobs_json) => AssistRpcResponse::RecentJobs { jobs_json },
            Err(err) => AssistRpcResponse::Error {
                code: "handler_error".to_owned(),
                message: err.to_string(),
            },
        },
        AssistRpcRequest::QueryPrinterStatus { printer_id } => {
            match handler.query_printer_status(printer_id).await {
                Ok(status_json) => AssistRpcResponse::PrinterStatus { status_json },
                Err(err) => AssistRpcResponse::Error {
                    code: "handler_error".to_owned(),
                    message: err.to_string(),
                },
            }
        }
        AssistRpcRequest::RenderPreview {
            template_id,
            variables,
        } => match handler.render_preview(template_id, variables).await {
            Ok((preview_base64, width_px, height_px)) => AssistRpcResponse::Preview {
                preview_base64,
                width_px,
                height_px,
            },
            Err(err) => AssistRpcResponse::Error {
                code: "handler_error".to_owned(),
                message: err.to_string(),
            },
        },
        AssistRpcRequest::ReplayOnSimulator {
            payload_zpl,
            label_count,
        } => match handler.replay_on_simulator(payload_zpl, label_count).await {
            Ok((accepted, details)) => AssistRpcResponse::SimulatorReplay { accepted, details },
            Err(err) => AssistRpcResponse::Error {
                code: "handler_error".to_owned(),
                message: err.to_string(),
            },
        },
        AssistRpcRequest::OpenPrinterPortForward { .. } => AssistRpcResponse::Error {
            code: "internal".to_owned(),
            message: "port-forward handled separately".to_owned(),
        },
        AssistRpcRequest::GetSlotStatus
        | AssistRpcRequest::GetUnitLogs { .. }
        | AssistRpcRequest::GetHostDiagnostics
        | AssistRpcRequest::RestartZetikService { .. }
        | AssistRpcRequest::TriggerAbRollback
        | AssistRpcRequest::CheckDrStatus => AssistRpcResponse::Error {
            code: "internal".to_owned(),
            message: "Level-3 RPCs are handled separately".to_owned(),
        },
    }
}

async fn run_printer_port_forward(
    mut stream: YamuxStream,
    mut cipher: AssistCipherState,
    target_ip: IpAddr,
    target_port: u16,
    cancel: CancellationToken,
) {
    let mut printer_tcp = match TcpStream::connect((target_ip, target_port)).await {
        Ok(sock) => sock,
        Err(err) => {
            let _ = send_encrypted_response(
                &mut stream,
                &mut cipher,
                &AssistRpcResponse::Error {
                    code: "printer_connect_failed".to_owned(),
                    message: err.to_string(),
                },
            )
            .await;
            cipher.zeroize_state();
            return;
        }
    };

    if send_encrypted_response(
        &mut stream,
        &mut cipher,
        &AssistRpcResponse::PortForwardReady {
            target_ip,
            target_port,
        },
    )
    .await
    .is_err()
    {
        cipher.zeroize_state();
        return;
    }

    let mut tcp_buf = vec![0_u8; PORT_FORWARD_CHUNK_LEN];
    loop {
        tokio::select! {
            () = cancel.cancelled() => break,
            frame_res = read_len_frame(&mut stream) => {
                let Ok(frame) = frame_res else { break };
                let Ok(plain) = cipher.open_frame(&frame) else { break };
                if plain.is_empty() || printer_tcp.write_all(&plain).await.is_err() {
                    break;
                }
            }
            read_res = printer_tcp.read(&mut tcp_buf) => {
                let Ok(n) = read_res else { break };
                if n == 0 {
                    break;
                }
                let Ok(enc) = cipher.seal_frame(&tcp_buf[..n]) else { break };
                if write_len_frame(&mut stream, &enc).await.is_err() {
                    break;
                }
            }
        }
    }

    cipher.zeroize_state();
}

/// Encrypted bidirectional Level 2 printer port-forward stream held by a support client.
#[derive(Debug)]
pub struct EncryptedPortForwardStream {
    stream: YamuxStream,
    cipher: AssistCipherState,
}

impl EncryptedPortForwardStream {
    /// Encrypts and forwards raw printer bytes (e.g. ZPL) to the locked printer TCP endpoint.
    ///
    /// # Errors
    ///
    /// Returns [`AssistError`] if encryption or stream writing fails.
    pub async fn send(&mut self, data: &[u8]) -> Result<(), AssistError> {
        let frame = self.cipher.seal_frame(data)?;
        write_len_frame(&mut self.stream, &frame).await
    }

    /// Reads and decrypts raw response bytes from the locked printer TCP endpoint.
    ///
    /// # Errors
    ///
    /// Returns [`AssistError`] if reading or AEAD decryption fails.
    pub async fn recv(&mut self) -> Result<Vec<u8>, AssistError> {
        let frame = read_len_frame(&mut self.stream).await?;
        Ok(self.cipher.open_frame(&frame)?)
    }
}

/// Support-engineer client for connecting through `zetik-relay` to a `zetik-edge` session.
#[derive(Debug)]
pub struct SupportAssistClient {
    open_tx: mpsc::Sender<oneshot::Sender<Result<YamuxStream, AssistError>>>,
    keys: AssistSessionKeys,
    cancel: CancellationToken,
    driver_handle: JoinHandle<()>,
}

impl Drop for SupportAssistClient {
    fn drop(&mut self) {
        self.keys.zeroize_state();
        self.cancel.cancel();
        self.driver_handle.abort();
    }
}

impl SupportAssistClient {
    /// Connects to `relay` using `code` and completes the mutual PQC handshake.
    ///
    /// # Errors
    ///
    /// Returns [`AssistError`] if relay dialing, TLS 1.3 handshake, WSS upgrade, or PQC auth fails.
    pub async fn connect(
        relay: &RelayEndpoint,
        code: &str,
        support_signing_key: &CompositeSigningKey,
        expected_edge_key: Option<&CompositeVerifyingKey>,
    ) -> Result<Self, AssistError> {
        let path = format!("/v1/relay/join/{code}");
        let connected = connect_relay_ws(relay, &path).await?;
        let mut yamux_conn =
            YamuxConnection::new(connected.stream, YamuxConfig::default(), YamuxMode::Client);

        let cancel = CancellationToken::new();
        let (open_tx, mut open_rx) =
            mpsc::channel::<oneshot::Sender<Result<YamuxStream, AssistError>>>(16);

        let driver_cancel = cancel.clone();
        let driver_handle = tokio::spawn(async move {
            let mut pending_open: Option<oneshot::Sender<Result<YamuxStream, AssistError>>> = None;
            loop {
                if driver_cancel.is_cancelled() {
                    break;
                }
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
                            let _ = reply.send(res.map_err(|e| AssistError::Yamux(e.to_string())));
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
                    () = driver_cancel.cancelled() => false,
                    ok = step => ok,
                };
                if !keep_going {
                    break;
                }
            }
            let _ = poll_fn(|cx| yamux_conn.poll_close(cx)).await;
        });

        let mut control = open_outbound_stream(&open_tx).await?;
        control
            .write_all(CONTROL_INIT_MAGIC)
            .await
            .map_err(|e| AssistError::Io(e.to_string()))?;
        control
            .flush()
            .await
            .map_err(|e| AssistError::Io(e.to_string()))?;
        let hello_bytes = read_len_frame(&mut control).await?;
        let edge_hello = EdgeHello::from_bytes(&hello_bytes)?;
        let (keys, support_auth) = AssistSupportHandshake::respond(
            code,
            &edge_hello,
            support_signing_key,
            expected_edge_key,
        )?;
        write_len_frame(&mut control, &support_auth.to_bytes()).await?;

        let mut ack_cipher = keys.derive_stream_cipher(control.id().val(), AssistRole::Support)?;
        let ack_frame = read_len_frame(&mut control).await?;
        let ack_plain = ack_cipher.open_frame(&ack_frame)?;
        ack_cipher.zeroize_state();
        if ack_plain != HANDSHAKE_ACK_PLAINTEXT {
            return Err(AssistError::Protocol(
                "unexpected handshake confirmation payload".to_owned(),
            ));
        }

        Ok(Self {
            open_tx,
            keys,
            cancel,
            driver_handle,
        })
    }

    /// Sends one typed [`AssistRpcRequest`] on a fresh encrypted Yamux stream and awaits the reply.
    ///
    /// # Errors
    ///
    /// Returns [`AssistError`] if opening the stream, encryption, transport, or decoding fails.
    pub async fn call_rpc(
        &mut self,
        request: AssistRpcRequest,
    ) -> Result<AssistRpcResponse, AssistError> {
        let mut stream = open_outbound_stream(&self.open_tx).await?;
        let mut cipher = self
            .keys
            .derive_stream_cipher(stream.id().val(), AssistRole::Support)?;

        let req_json =
            serde_json::to_vec(&request).map_err(|e| AssistError::Serialization(e.to_string()))?;
        let enc_req = cipher.seal_frame(&req_json)?;
        write_len_frame(&mut stream, &enc_req).await?;

        let enc_resp = read_len_frame(&mut stream).await?;
        let resp_json = cipher.open_frame(&enc_resp)?;
        cipher.zeroize_state();
        serde_json::from_slice(&resp_json).map_err(|e| AssistError::Serialization(e.to_string()))
    }

    /// Opens an encrypted Level 2 single-IP printer port-forward stream to `target_ip:target_port`.
    ///
    /// # Errors
    ///
    /// Returns [`AssistError::Forbidden`] if the edge node rejects the level/IP/port,
    /// or [`AssistError`] on transport or cryptographic errors.
    pub async fn open_port_forward(
        &mut self,
        target_ip: IpAddr,
        target_port: u16,
    ) -> Result<EncryptedPortForwardStream, AssistError> {
        let mut stream = open_outbound_stream(&self.open_tx).await?;
        let mut cipher = self
            .keys
            .derive_stream_cipher(stream.id().val(), AssistRole::Support)?;

        let req = AssistRpcRequest::OpenPrinterPortForward {
            target_ip,
            target_port,
        };
        let req_json =
            serde_json::to_vec(&req).map_err(|e| AssistError::Serialization(e.to_string()))?;
        let enc_req = cipher.seal_frame(&req_json)?;
        write_len_frame(&mut stream, &enc_req).await?;

        let enc_resp = read_len_frame(&mut stream).await?;
        let resp_json = cipher.open_frame(&enc_resp)?;
        let resp: AssistRpcResponse = serde_json::from_slice(&resp_json)
            .map_err(|e| AssistError::Serialization(e.to_string()))?;

        match resp {
            AssistRpcResponse::PortForwardReady { .. } => {
                Ok(EncryptedPortForwardStream { stream, cipher })
            }
            AssistRpcResponse::Error { code, message } if code == "forbidden" => {
                cipher.zeroize_state();
                Err(AssistError::Forbidden(message))
            }
            AssistRpcResponse::Error { message, .. } => {
                cipher.zeroize_state();
                Err(AssistError::Protocol(message))
            }
            other => {
                cipher.zeroize_state();
                Err(AssistError::Protocol(format!(
                    "unexpected port-forward response: {other:?}"
                )))
            }
        }
    }
}

async fn open_outbound_stream(
    open_tx: &mpsc::Sender<oneshot::Sender<Result<YamuxStream, AssistError>>>,
) -> Result<YamuxStream, AssistError> {
    let (tx, rx) = oneshot::channel();
    open_tx.send(tx).await.map_err(|_| AssistError::Cancelled)?;
    rx.await.map_err(|_| AssistError::Cancelled)?
}

async fn send_encrypted_response(
    stream: &mut YamuxStream,
    cipher: &mut AssistCipherState,
    response: &AssistRpcResponse,
) -> Result<(), AssistError> {
    let json =
        serde_json::to_vec(response).map_err(|e| AssistError::Serialization(e.to_string()))?;
    let frame = cipher.seal_frame(&json)?;
    write_len_frame(stream, &frame).await
}

async fn write_len_frame(stream: &mut YamuxStream, payload: &[u8]) -> Result<(), AssistError> {
    let len = u32::try_from(payload.len())
        .map_err(|_| AssistError::Protocol("frame exceeds u32 length".to_owned()))?;
    stream
        .write_all(&len.to_be_bytes())
        .await
        .map_err(|e| AssistError::Io(e.to_string()))?;
    stream
        .write_all(payload)
        .await
        .map_err(|e| AssistError::Io(e.to_string()))?;
    stream
        .flush()
        .await
        .map_err(|e| AssistError::Io(e.to_string()))
}

async fn read_len_frame(stream: &mut YamuxStream) -> Result<Vec<u8>, AssistError> {
    let mut len_buf = [0_u8; 4];
    stream
        .read_exact(&mut len_buf)
        .await
        .map_err(|e| AssistError::Io(e.to_string()))?;
    let len = usize::try_from(u32::from_be_bytes(len_buf))
        .map_err(|_| AssistError::Protocol("frame length overflow".to_owned()))?;
    if len > MAX_FRAME_LEN {
        return Err(AssistError::Protocol(format!(
            "frame length {len} exceeds maximum {MAX_FRAME_LEN}"
        )));
    }
    let mut buf = vec![0_u8; len];
    stream
        .read_exact(&mut buf)
        .await
        .map_err(|e| AssistError::Io(e.to_string()))?;
    Ok(buf)
}

fn resolve_cancel_reason(kill_reason: &Mutex<Option<TerminationReason>>) -> TerminationReason {
    kill_reason
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .unwrap_or(TerminationReason::KillSwitch)
}
