//! Background industrial scale driver lifecycle, telemetry broadcasting, and active commands.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tokio::sync::{Mutex, broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::clock::{Clock, format_unix_ms_rfc3339};
use crate::error::EdgeError;
use crate::events::EdgeEvent;
use crate::scale::protocol::{
    ParsedScaleFrame, encode_poll_command, encode_scale_command, parse_scale_frame,
};
use crate::scale::transport::ScaleConnection;
use crate::scale::{
    EdgeScaleRecord, SCALE_WEIGHT_UNIT, ScaleCommand, ScaleHealthDiagnostic, ScaleStatus,
    ScaleTransportType, ScaleWeightSnapshot, VirtualScaleReading, read_virtual_scale_weight,
};

/// Initial delay before retrying a disconnected scale transport (50 ms).
const INITIAL_RECONNECT_BACKOFF: Duration = Duration::from_millis(50);

/// Maximum delay between scale reconnection attempts (2 seconds).
const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(2);

/// Bounded command queue capacity per active scale worker.
const COMMAND_QUEUE_CAPACITY: usize = 8;

/// Maximum time to wait for a scale worker to acknowledge an active `T`/`Z` command.
const COMMAND_DISPATCH_TIMEOUT: Duration = Duration::from_secs(3);

struct ScaleCommandRequest {
    command: ScaleCommand,
    reply: oneshot::Sender<Result<(), EdgeError>>,
}

struct ScaleRuntimeState {
    snapshot: ScaleWeightSnapshot,
    health: ScaleHealthDiagnostic,
    known_tare_mg: i64,
    known_unit_raw: String,
}

impl ScaleRuntimeState {
    fn new_disconnected(scale_id: &str, now_unix_ms: i64) -> Self {
        let snapshot = ScaleWeightSnapshot::disconnected(scale_id, now_unix_ms);
        let health = ScaleHealthDiagnostic {
            scale_id: scale_id.to_owned(),
            connected: false,
            status: ScaleStatus::Disconnected,
            last_reading: None,
            last_error: None,
            permission_hint: None,
            reconnect_count: 0,
            frames_parsed: 0,
            parse_errors: 0,
        };
        Self {
            snapshot,
            health,
            known_tare_mg: 0,
            known_unit_raw: SCALE_WEIGHT_UNIT.to_owned(),
        }
    }
}

struct ScaleWorkerHandle {
    state: Arc<RwLock<ScaleRuntimeState>>,
    cmd_tx: mpsc::Sender<ScaleCommandRequest>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join_handle: JoinHandle<()>,
}

impl ScaleWorkerHandle {
    async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join_handle.await;
    }
}

/// Manages active background industrial scale drivers for an [`crate::EdgeServer`].
pub(crate) struct ScaleManager {
    clock: Arc<dyn Clock>,
    events_tx: broadcast::Sender<EdgeEvent>,
    virtual_overrides: BTreeMap<String, VirtualScaleReading>,
    workers: Mutex<BTreeMap<String, ScaleWorkerHandle>>,
}

impl ScaleManager {
    /// Creates a new manager wired to the server clock and SSE broadcaster.
    pub(crate) fn new(
        clock: Arc<dyn Clock>,
        events_tx: broadcast::Sender<EdgeEvent>,
        virtual_overrides: BTreeMap<String, VirtualScaleReading>,
    ) -> Self {
        Self {
            clock,
            events_tx,
            virtual_overrides,
            workers: Mutex::new(BTreeMap::new()),
        }
    }

    /// Starts or reloads the background driver for `record`.
    pub(crate) async fn upsert_worker(&self, record: EdgeScaleRecord) {
        self.stop_worker(&record.id).await;
        if !record.enabled {
            return;
        }

        let now_ms = self.clock.now_unix_ms();
        let state = Arc::new(RwLock::new(ScaleRuntimeState::new_disconnected(
            &record.id, now_ms,
        )));
        let (cmd_tx, cmd_rx) = mpsc::channel(COMMAND_QUEUE_CAPACITY);
        let (shutdown_tx, shutdown_rx) = oneshot::channel();

        let worker_state = state.clone();
        let clock = self.clock.clone();
        let events_tx = self.events_tx.clone();
        let virtual_overrides = self.virtual_overrides.clone();
        let scale_id = record.id.clone();

        let join_handle = tokio::spawn(async move {
            run_scale_worker(
                record,
                worker_state,
                clock,
                events_tx,
                virtual_overrides,
                cmd_rx,
                shutdown_rx,
            )
            .await;
        });

        let mut guard = self.workers.lock().await;
        guard.insert(
            scale_id,
            ScaleWorkerHandle {
                state,
                cmd_tx,
                shutdown_tx: Some(shutdown_tx),
                join_handle,
            },
        );
    }

    /// Stops and removes the background worker for `scale_id`, if running.
    pub(crate) async fn stop_worker(&self, scale_id: &str) {
        let existing = {
            let mut guard = self.workers.lock().await;
            guard.remove(scale_id)
        };
        if let Some(handle) = existing {
            handle.shutdown().await;
        }
    }

    /// Gracefully stops all active scale workers.
    pub(crate) async fn shutdown_all(&self) {
        let drained: Vec<ScaleWorkerHandle> = {
            let mut guard = self.workers.lock().await;
            std::mem::take(&mut *guard).into_values().collect()
        };
        for handle in drained {
            handle.shutdown().await;
        }
    }

    /// Returns the latest live snapshot for a managed scale, if active.
    pub(crate) async fn latest_snapshot(&self, scale_id: &str) -> Option<ScaleWeightSnapshot> {
        let state = {
            let guard = self.workers.lock().await;
            guard.get(scale_id).map(|w| w.state.clone())
        }?;
        let guard = state.read().ok()?;
        Some(guard.snapshot.clone())
    }

    /// Returns the live health diagnostic for `scale_id`, or a default disconnected report.
    pub(crate) async fn health_for(&self, scale_id: &str) -> ScaleHealthDiagnostic {
        let state = {
            let guard = self.workers.lock().await;
            guard.get(scale_id).map(|w| w.state.clone())
        };
        if let Some(state) = state
            && let Ok(guard) = state.read()
        {
            return guard.health.clone();
        }
        ScaleHealthDiagnostic {
            scale_id: scale_id.to_owned(),
            connected: false,
            status: ScaleStatus::Disconnected,
            last_reading: None,
            last_error: None,
            permission_hint: None,
            reconnect_count: 0,
            frames_parsed: 0,
            parse_errors: 0,
        }
    }

    /// Dispatches an active Tare (`T`) or Zero (`Z`) command to a running scale worker.
    pub(crate) async fn send_command(
        &self,
        scale_id: &str,
        command: ScaleCommand,
    ) -> Result<(), EdgeError> {
        let cmd_tx = {
            let guard = self.workers.lock().await;
            guard.get(scale_id).map(|w| w.cmd_tx.clone())
        }
        .ok_or_else(|| {
            EdgeError::ServiceUnavailable(format!("scale `{scale_id}` driver is not running"))
        })?;

        let (reply_tx, reply_rx) = oneshot::channel();
        cmd_tx
            .send(ScaleCommandRequest {
                command,
                reply: reply_tx,
            })
            .await
            .map_err(|_| {
                EdgeError::ServiceUnavailable(format!("scale `{scale_id}` command channel closed"))
            })?;

        tokio::time::timeout(COMMAND_DISPATCH_TIMEOUT, reply_rx)
            .await
            .map_err(|_| {
                EdgeError::ServiceUnavailable(format!("scale `{scale_id}` command timed out"))
            })?
            .map_err(|_| {
                EdgeError::ServiceUnavailable(format!(
                    "scale `{scale_id}` command dropped before completion"
                ))
            })?
    }
}

async fn run_scale_worker(
    record: EdgeScaleRecord,
    state: Arc<RwLock<ScaleRuntimeState>>,
    clock: Arc<dyn Clock>,
    events_tx: broadcast::Sender<EdgeEvent>,
    virtual_overrides: BTreeMap<String, VirtualScaleReading>,
    mut cmd_rx: mpsc::Receiver<ScaleCommandRequest>,
    mut shutdown_rx: oneshot::Receiver<()>,
) {
    if record.transport_type == ScaleTransportType::Virtual {
        run_virtual_worker(
            record,
            state,
            clock,
            events_tx,
            virtual_overrides,
            cmd_rx,
            shutdown_rx,
        )
        .await;
        return;
    }

    let mut backoff = INITIAL_RECONNECT_BACKOFF;
    let poll_payload = encode_poll_command(record.protocol);
    let poll_duration = Duration::from_millis(record.poll_interval_ms);

    loop {
        if shutdown_rx.try_recv().is_ok() {
            break;
        }

        match ScaleConnection::connect(&record).await {
            Ok(conn) => {
                backoff = INITIAL_RECONNECT_BACKOFF;
                if let Ok(mut guard) = state.write() {
                    guard.health.connected = true;
                    guard.health.last_error = None;
                    guard.health.permission_hint = None;
                }

                match drive_connected_scale(
                    conn,
                    &record,
                    poll_payload,
                    poll_duration,
                    &state,
                    &clock,
                    &events_tx,
                    &mut cmd_rx,
                    &mut shutdown_rx,
                )
                .await
                {
                    ConnectedExit::Shutdown => return,
                    ConnectedExit::Disconnected(reason) => {
                        mark_disconnected(&record.id, reason, None, &state, &clock, &events_tx);
                    }
                }
            }
            Err(err) => {
                mark_disconnected(
                    &record.id,
                    err.message,
                    err.permission_hint,
                    &state,
                    &clock,
                    &events_tx,
                );
            }
        }

        // Drain any pending commands while disconnected so callers fail fast.
        while let Ok(cmd_req) = cmd_rx.try_recv() {
            let _ = cmd_req
                .reply
                .send(Err(EdgeError::ServiceUnavailable(format!(
                    "scale `{}` is currently disconnected",
                    record.id
                ))));
        }

        tokio::select! {
            _ = &mut shutdown_rx => break,
            () = tokio::time::sleep(backoff) => {}
        }
        backoff = backoff.saturating_mul(2).min(MAX_RECONNECT_BACKOFF);
    }
}

enum ConnectedExit {
    Shutdown,
    Disconnected(String),
}

#[expect(
    clippy::too_many_arguments,
    reason = "Async I/O loop owns transport, poll config, runtime state, and shutdown/command channels"
)]
async fn drive_connected_scale(
    mut conn: ScaleConnection,
    record: &EdgeScaleRecord,
    poll_payload: &[u8],
    poll_duration: Duration,
    state: &Arc<RwLock<ScaleRuntimeState>>,
    clock: &Arc<dyn Clock>,
    events_tx: &broadcast::Sender<EdgeEvent>,
    cmd_rx: &mut mpsc::Receiver<ScaleCommandRequest>,
    shutdown_rx: &mut oneshot::Receiver<()>,
) -> ConnectedExit {
    let mut poll_ticker = tokio::time::interval(poll_duration);
    poll_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = &mut *shutdown_rx => return ConnectedExit::Shutdown,
            Some(cmd_req) = cmd_rx.recv() => {
                let bytes = encode_scale_command(record.protocol, cmd_req.command);
                match conn.write_all(bytes).await {
                    Ok(()) => {
                        let _ = cmd_req.reply.send(Ok(()));
                    }
                    Err(err) => {
                        let msg = format!("scale command write failed: {err}");
                        let _ = cmd_req.reply.send(Err(EdgeError::ServiceUnavailable(msg.clone())));
                        return ConnectedExit::Disconnected(msg);
                    }
                }
            }
            _ = poll_ticker.tick() => {
                if let Err(err) = conn.write_all(poll_payload).await {
                    return ConnectedExit::Disconnected(format!("scale poll write failed: {err}"));
                }
            }
            read_res = conn.read_frame() => match read_res {
                Ok(Some(raw_frame)) => {
                    handle_raw_frame(record, &raw_frame, state, clock, events_tx);
                }
                Ok(None) => {
                    return ConnectedExit::Disconnected("scale transport closed by peer".to_owned());
                }
                Err(err) => {
                    return ConnectedExit::Disconnected(format!("scale read error: {err}"));
                }
            },
        }
    }
}

async fn run_virtual_worker(
    record: EdgeScaleRecord,
    state: Arc<RwLock<ScaleRuntimeState>>,
    clock: Arc<dyn Clock>,
    events_tx: broadcast::Sender<EdgeEvent>,
    virtual_overrides: BTreeMap<String, VirtualScaleReading>,
    mut cmd_rx: mpsc::Receiver<ScaleCommandRequest>,
    mut shutdown_rx: oneshot::Receiver<()>,
) {
    let now_ms = clock.now_unix_ms();
    if let Ok(initial) = read_virtual_scale_weight(&record.id, &virtual_overrides, now_ms) {
        if let Ok(mut guard) = state.write() {
            guard.known_tare_mg = initial.tare_mg;
            guard.known_unit_raw.clone_from(&initial.unit_raw);
            guard.snapshot = initial.clone();
            guard.health.connected = true;
            guard.health.status = initial.status;
            guard.health.last_reading = Some(initial.clone());
            guard.health.frames_parsed = guard.health.frames_parsed.saturating_add(1);
        }
        let _ = events_tx.send(EdgeEvent::ScaleWeight(initial));
    }

    loop {
        tokio::select! {
            _ = &mut shutdown_rx => break,
            Some(cmd_req) = cmd_rx.recv() => {
                let now_ms = clock.now_unix_ms();
                let updated = state.write().ok().map(|mut guard| {
                    match cmd_req.command {
                        ScaleCommand::Tare => {
                            guard.known_tare_mg = guard.snapshot.gross_mg;
                            guard.snapshot.tare_mg = guard.snapshot.gross_mg;
                            guard.snapshot.net_mg = 0;
                            guard.snapshot.weight_mg = 0;
                        }
                        ScaleCommand::Zero => {
                            guard.known_tare_mg = 0;
                            guard.snapshot.gross_mg = 0;
                            guard.snapshot.tare_mg = 0;
                            guard.snapshot.net_mg = 0;
                            guard.snapshot.weight_mg = 0;
                        }
                    }
                    guard.snapshot.stable = true;
                    guard.snapshot.status = ScaleStatus::Ok;
                    guard.snapshot.timestamp_utc = format_unix_ms_rfc3339(now_ms);
                    guard.health.status = ScaleStatus::Ok;
                    guard.health.last_reading = Some(guard.snapshot.clone());
                    guard.snapshot.clone()
                });
                if let Some(snap) = updated {
                    let _ = events_tx.send(EdgeEvent::ScaleWeight(snap));
                }
                let _ = cmd_req.reply.send(Ok(()));
            }
        }
    }
}

fn handle_raw_frame(
    record: &EdgeScaleRecord,
    raw_frame: &[u8],
    state: &Arc<RwLock<ScaleRuntimeState>>,
    clock: &Arc<dyn Clock>,
    events_tx: &broadcast::Sender<EdgeEvent>,
) {
    match parse_scale_frame(record.protocol, raw_frame) {
        Ok(parsed) => {
            let now_ms = clock.now_unix_ms();
            let maybe_snap = state.write().ok().map(|mut guard| {
                let snap = apply_parsed_frame(&record.id, &parsed, &mut guard, now_ms);
                guard.snapshot = snap.clone();
                guard.health.connected = true;
                guard.health.status = snap.status;
                guard.health.last_reading = Some(snap.clone());
                guard.health.last_error = None;
                guard.health.permission_hint = None;
                guard.health.frames_parsed = guard.health.frames_parsed.saturating_add(1);
                snap
            });
            if let Some(snap) = maybe_snap {
                let _ = events_tx.send(EdgeEvent::ScaleWeight(snap));
            }
        }
        Err(err) => {
            if let Ok(mut guard) = state.write() {
                guard.health.parse_errors = guard.health.parse_errors.saturating_add(1);
                guard.health.last_error = Some(err.to_string());
            }
        }
    }
}

fn apply_parsed_frame(
    scale_id: &str,
    parsed: &ParsedScaleFrame,
    state: &mut ScaleRuntimeState,
    now_unix_ms: i64,
) -> ScaleWeightSnapshot {
    if let Some(tare) = parsed.tare_mg {
        state.known_tare_mg = tare;
    }
    if let Some(unit) = &parsed.unit_raw {
        state.known_unit_raw.clone_from(unit);
    }

    let (gross_mg, tare_mg, net_mg) = match (parsed.gross_mg, parsed.tare_mg, parsed.net_mg) {
        (Some(gross), Some(tare), Some(net)) => (gross, tare, net),
        (Some(gross), None, Some(net)) => (gross, gross.saturating_sub(net), net),
        (None, Some(tare), Some(net)) => (net.saturating_add(tare), tare, net),
        (None, None, Some(net)) => (
            net.saturating_add(state.known_tare_mg),
            state.known_tare_mg,
            net,
        ),
        (Some(gross), Some(tare), None) => (gross, tare, gross.saturating_sub(tare)),
        (Some(gross), None, None) => (
            gross,
            state.known_tare_mg,
            gross.saturating_sub(state.known_tare_mg),
        ),
        (None, Some(tare), None) => {
            // Tare-only confirmation (e.g. MT-SICS `T S` / `TA A` or Ohaus `T`).
            let gross = state.snapshot.gross_mg.max(tare);
            let net = gross.saturating_sub(tare);
            (gross, tare, net)
        }
        (None, None, None) => (0, state.known_tare_mg, 0),
    };

    ScaleWeightSnapshot {
        scale_id: scale_id.to_owned(),
        weight_mg: net_mg,
        gross_mg,
        tare_mg,
        net_mg,
        unit: SCALE_WEIGHT_UNIT.to_owned(),
        unit_raw: state.known_unit_raw.clone(),
        stable: parsed.stable,
        status: parsed.status,
        timestamp_utc: format_unix_ms_rfc3339(now_unix_ms),
    }
}

fn mark_disconnected(
    scale_id: &str,
    error_message: String,
    permission_hint: Option<String>,
    state: &Arc<RwLock<ScaleRuntimeState>>,
    clock: &Arc<dyn Clock>,
    events_tx: &broadcast::Sender<EdgeEvent>,
) {
    let now_ms = clock.now_unix_ms();
    let snap = ScaleWeightSnapshot::disconnected(scale_id, now_ms);
    let should_emit = if let Ok(mut guard) = state.write() {
        let was_connected = guard.health.connected || guard.health.reconnect_count == 0;
        guard.snapshot = snap.clone();
        guard.health.connected = false;
        guard.health.status = ScaleStatus::Disconnected;
        guard.health.last_error = Some(error_message);
        guard.health.permission_hint = permission_hint;
        guard.health.reconnect_count = guard.health.reconnect_count.saturating_add(1);
        was_connected
    } else {
        false
    };
    if should_emit {
        let _ = events_tx.send(EdgeEvent::ScaleWeight(snap));
    }
}
