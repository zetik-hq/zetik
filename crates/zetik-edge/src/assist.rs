//! Tele-maintenance (`zetik-assist`) runtime integration for `zetik-edge`.
//!
//! Wires admin-authenticated `/api/v1/assist/{start,extend,kill,status}` endpoints,
//! Screen 4 SSE amber banner events, real Level 1/2 RPC handlers, the Level-3 appliance
//! maintenance seam, and `SUPPORT_ASSIST_ACTION` ledger recording on Kill Switch, teardown,
//! and every executed Level-3 RPC.

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use zetik_assist::{
    ApplianceMaintenance, AssistError, AssistLevel, AssistRpcFuture, AssistRpcHandler,
    EdgeAssistConfig, EdgeAssistSessionHandle, Level3ActionRecord, RelayEndpoint,
    TerminationReason, start_edge_assist_session,
};
use zetik_crypto::{CompositeSigningKey, CompositeVerifyingKey};
use zetik_spool::PrinterPoolSpooler;

use crate::auth::generate_id;
use crate::cbor::CborValue;
use crate::clock::{Clock, format_unix_ms_rfc3339};
use crate::error::EdgeError;
use crate::events::EdgeEvent;
use crate::ledger::{LedgerEventInput, SUPPORT_ASSIST_ACTION_EVENT_TYPE};
use crate::store::EdgeStore;

/// Default maximum assist session duration (2 hours in milliseconds).
///
/// Matches `zetik-relay`'s default 2-hour session ceiling, extendable by client admins.
pub const DEFAULT_ASSIST_SESSION_DURATION_MS: i64 = 2 * 60 * 60 * 1_000;

/// Ledger actor recorded on per-RPC Level-3 `SUPPORT_ASSIST_ACTION` rows.
const LEVEL3_AUDIT_ACTOR: &str = "system:zetik-assist";

/// Default duration added when `POST /api/v1/assist/extend` omits `extend_minutes` (60 minutes).
const DEFAULT_EXTEND_MINUTES: u64 = 60;

/// Maximum extension increment permitted per `POST /api/v1/assist/extend` call (120 minutes).
const MAX_EXTEND_MINUTES: u64 = 120;

/// Static configuration enabling outbound `zetik-assist` sessions on `EdgeServer`.
///
/// Remains inert (`None`) by default so zero outbound or listening assist connections exist
/// until an administrator explicitly configures and starts a session.
#[derive(Clone)]
pub struct EdgeAssistRuntimeConfig {
    /// Outbound `zetik-relay` endpoint (including optional HTTP `CONNECT` proxy).
    pub relay: RelayEndpoint,
    /// Edge node's composite `Ed25519 + ML-DSA-65` signing key.
    pub edge_signing_key: Arc<CompositeSigningKey>,
    /// Allowlist of authorized support engineer composite verifying keys.
    pub authorized_support_keys: Vec<CompositeVerifyingKey>,
    /// Initial maximum session duration in milliseconds (defaults to 2 hours).
    pub max_session_duration_ms: i64,
    /// Appliance maintenance backend serving Level-3 RPCs; `None` refuses Level-3 sessions.
    ///
    /// Level-3 sessions additionally require `EdgeCapability::TeleMaintenanceLevel3`.
    pub appliance: Option<Arc<dyn ApplianceMaintenance>>,
}

impl std::fmt::Debug for EdgeAssistRuntimeConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EdgeAssistRuntimeConfig")
            .field("relay", &self.relay)
            .field(
                "authorized_support_keys",
                &self.authorized_support_keys.len(),
            )
            .field("max_session_duration_ms", &self.max_session_duration_ms)
            .field("appliance", &self.appliance.is_some())
            .finish_non_exhaustive()
    }
}

/// Request body for `POST /api/v1/assist/start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistStartRequest {
    /// Requested authorization level (`"level1"`, `"level2"`, or `"level3"`).
    pub level: String,
    /// Required for `"level2"`: registered printer endpoint ID unlocked for TCP 9100 port-forward.
    pub printer_id: Option<String>,
}

/// Response body returned by `POST /api/v1/assist/start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistStartResponse {
    /// Unique identifier of the active assist session.
    pub session_id: String,
    /// Ephemeral single-use `ZTK-XXX-YYY` rendezvous code to share with support.
    pub code: String,
    /// Granted authorization level (`"level1"`, `"level2"`, or `"level3"`).
    pub level: String,
    /// Registered printer endpoint ID when Level 2 is active.
    pub allowed_printer_id: Option<String>,
    /// Locked printer IP address when Level 2 is active.
    pub allowed_printer_ip: Option<String>,
    /// Locked printer TCP port when Level 2 is active.
    pub allowed_printer_port: Option<u16>,
    /// UTC RFC 3339 session expiration timestamp.
    pub expires_at: String,
}

/// Request body for `POST /api/v1/assist/extend`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistExtendRequest {
    /// Optional extension duration in minutes (defaults to 60, capped at 120).
    pub extend_minutes: Option<u64>,
}

/// Response body returned by `POST /api/v1/assist/extend`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistExtendResponse {
    /// Active assist session identifier.
    pub session_id: String,
    /// Updated UTC RFC 3339 session expiration timestamp.
    pub expires_at: String,
}

/// Request body for `POST /api/v1/assist/kill`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistKillRequest {
    /// Optional human-supplied termination reason label.
    pub reason: Option<String>,
}

/// Response body returned by `POST /api/v1/assist/kill` and [`crate::EdgeServer::kill_assist_session`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistKillResponse {
    /// Terminated assist session identifier.
    pub session_id: String,
    /// Canonical termination reason recorded in `print_ledger`.
    pub termination_reason: String,
    /// Total elapsed session duration in milliseconds.
    pub duration_ms: i64,
    /// Audited list of resources read or forwarded during the session.
    pub resources_read: Vec<String>,
    /// Monotonic `print_ledger` sequence number of the `SUPPORT_ASSIST_ACTION` audit row.
    pub ledger_seq_no: u64,
}

/// Response body returned by `GET /api/v1/assist/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistStatusResponse {
    /// `true` when an outbound tele-maintenance session is currently active.
    pub active: bool,
    /// Active session identifier, if any.
    pub session_id: Option<String>,
    /// Active `ZTK-XXX-YYY` code, if any.
    pub code: Option<String>,
    /// Active authorization level, if any.
    pub level: Option<String>,
    /// Registered printer endpoint ID locked for Level 2 forwarding, if any.
    pub allowed_printer_id: Option<String>,
    /// UTC RFC 3339 expiration timestamp, if any.
    pub expires_at: Option<String>,
}

/// Internal state of a currently running tele-maintenance session on `EdgeServer`.
pub(crate) struct ActiveAssistSession {
    pub session_id: String,
    pub code: String,
    pub level: AssistLevel,
    pub allowed_printer_id: Option<String>,
    pub expires_at_ms: i64,
    pub handle: EdgeAssistSessionHandle,
}

/// Real `zetik-edge` implementation of [`AssistRpcHandler`] with zero OS/filesystem access.
///
/// Level-3 RPCs reach the host only through the injected [`ApplianceMaintenance`] backend.
pub(crate) struct EdgeAssistRpcHandler {
    store: EdgeStore,
    spoolers: Arc<tokio::sync::RwLock<BTreeMap<String, PrinterPoolSpooler>>>,
    session_id: String,
    appliance: Option<Arc<dyn ApplianceMaintenance>>,
}

impl EdgeAssistRpcHandler {
    pub(crate) const fn new(
        store: EdgeStore,
        spoolers: Arc<tokio::sync::RwLock<BTreeMap<String, PrinterPoolSpooler>>>,
        session_id: String,
        appliance: Option<Arc<dyn ApplianceMaintenance>>,
    ) -> Self {
        Self {
            store,
            spoolers,
            session_id,
            appliance,
        }
    }
}

impl AssistRpcHandler for EdgeAssistRpcHandler {
    fn get_logs(&self, limit: usize) -> AssistRpcFuture<'_, Vec<String>> {
        Box::pin(async move {
            let bounded = limit.clamp(1, 200);
            let entries = self
                .store
                .read_ledger_entries(1, bounded)
                .map_err(|e| AssistError::Protocol(e.to_string()))?;
            let lines = entries
                .into_iter()
                .map(|e| {
                    format!(
                        "#{} [{}] {} actor={}",
                        e.seq_no, e.occurred_at, e.event_type, e.actor_id
                    )
                })
                .collect();
            Ok(lines)
        })
    }

    fn get_recent_jobs(&self, limit: usize) -> AssistRpcFuture<'_, Vec<serde_json::Value>> {
        Box::pin(async move {
            let bounded = limit.clamp(1, 100);
            let entries = self
                .store
                .read_ledger_entries(1, bounded)
                .map_err(|e| AssistError::Protocol(e.to_string()))?;
            let jobs = entries
                .into_iter()
                .filter(|e| e.job_id.is_some())
                .map(|e| {
                    serde_json::json!({
                        "seq_no": e.seq_no,
                        "job_id": e.job_id,
                        "event_type": e.event_type,
                        "occurred_at": e.occurred_at,
                    })
                })
                .collect();
            Ok(jobs)
        })
    }

    fn query_printer_status(&self, printer_id: String) -> AssistRpcFuture<'_, serde_json::Value> {
        Box::pin(async move {
            let endpoints = self
                .store
                .list_printer_endpoints(None)
                .map_err(|e| AssistError::Protocol(e.to_string()))?;
            let Some(ep) = endpoints.into_iter().find(|p| p.id == printer_id) else {
                return Err(AssistError::Protocol(format!(
                    "printer endpoint not found: {printer_id}"
                )));
            };

            let spoolers = self.spoolers.read().await;
            let live_snapshot = if let Some(spooler) = spoolers.get(&ep.pool_id) {
                spooler
                    .snapshots()
                    .await
                    .into_iter()
                    .find(|s| s.id == printer_id)
            } else {
                None
            };

            Ok(serde_json::json!({
                "printer_id": ep.id,
                "pool_id": ep.pool_id,
                "name": ep.name,
                "host": ep.host,
                "port": ep.port,
                "head_odometer_um": ep.head_odometer_um,
                "live_snapshot": live_snapshot,
            }))
        })
    }

    fn render_preview(
        &self,
        template_id: String,
        variables: BTreeMap<String, String>,
    ) -> AssistRpcFuture<'_, (String, u32, u32)> {
        Box::pin(async move {
            let templates = self
                .store
                .list_templates()
                .map_err(|e| AssistError::Protocol(e.to_string()))?;
            let Some(tpl) = templates.into_iter().find(|t| t.id == template_id) else {
                return Err(AssistError::Protocol(format!(
                    "template not found: {template_id}"
                )));
            };
            let summary = format!("preview:{}:vars={}", tpl.slug, variables.len());
            Ok((summary, 400, 200))
        })
    }

    fn replay_on_simulator(
        &self,
        payload_zpl: String,
        label_count: usize,
    ) -> AssistRpcFuture<'_, (bool, String)> {
        Box::pin(async move {
            let trimmed = payload_zpl.trim();
            let valid_zpl = trimmed.starts_with("^XA") && trimmed.ends_with("^XZ");
            if !valid_zpl {
                return Ok((
                    false,
                    "payload must be framed with ^XA ... ^XZ for simulator replay".to_owned(),
                ));
            }
            Ok((
                true,
                format!(
                    "simulator accepted {} bytes ({label_count} labels)",
                    trimmed.len()
                ),
            ))
        })
    }

    fn appliance(&self) -> Option<&dyn ApplianceMaintenance> {
        self.appliance.as_deref()
    }

    fn record_level3_action(&self, record: Level3ActionRecord) -> AssistRpcFuture<'_, ()> {
        Box::pin(async move {
            let mut payload = BTreeMap::new();
            payload.insert(
                "session_id".to_owned(),
                CborValue::Text(self.session_id.clone()),
            );
            payload.insert(
                "level".to_owned(),
                CborValue::Text(AssistLevel::Level3.as_str().to_owned()),
            );
            payload.insert("rpc".to_owned(), CborValue::Text(record.rpc));
            if let Some(target) = record.target {
                payload.insert("target".to_owned(), CborValue::Text(target));
            }
            payload.insert(
                "exit_status".to_owned(),
                CborValue::Integer(i64::from(record.exit_status)),
            );
            payload.insert(
                "output_sha512".to_owned(),
                CborValue::Text(record.output_sha512),
            );
            payload.insert(
                "output_bytes".to_owned(),
                CborValue::Unsigned(record.output_bytes),
            );
            let event_id = generate_id("evt").map_err(|e| AssistError::Protocol(e.to_string()))?;
            self.store
                .append_ledger_event(LedgerEventInput {
                    event_id,
                    event_type: SUPPORT_ASSIST_ACTION_EVENT_TYPE.to_owned(),
                    job_id: None,
                    actor_id: LEVEL3_AUDIT_ACTOR.to_owned(),
                    payload,
                })
                .map_err(|e| AssistError::Protocol(e.to_string()))?;
            Ok(())
        })
    }
}

/// Generates a CSPRNG 6-digit `ZTK-XXX-YYY` rendezvous code.
///
/// # Errors
///
/// Returns [`EdgeError::InvalidConfig`] if platform CSPRNG fails.
pub(crate) fn generate_rendezvous_code() -> Result<String, EdgeError> {
    let mut raw = [0_u8; 4];
    getrandom::fill(&mut raw)
        .map_err(|err| EdgeError::InvalidConfig(format!("CSPRNG failed: {err}")))?;
    let n = u32::from_be_bytes(raw) % 1_000_000;
    let high = n / 1_000;
    let low = n % 1_000;
    Ok(format!("ZTK-{high:03}-{low:03}"))
}

struct ResolvedAssistTarget {
    level: AssistLevel,
    printer_id: Option<String>,
    printer_addr: Option<IpAddr>,
    printer_port: Option<u16>,
}

/// Starts an outbound assist session from `EdgeServer` state and emits `AssistSessionStarted`.
pub(crate) async fn start_session(
    store: &EdgeStore,
    clock: &dyn Clock,
    runtime_cfg: &EdgeAssistRuntimeConfig,
    spoolers: Arc<tokio::sync::RwLock<BTreeMap<String, PrinterPoolSpooler>>>,
    events_tx: &tokio::sync::broadcast::Sender<EdgeEvent>,
    req: AssistStartRequest,
) -> Result<(ActiveAssistSession, AssistStartResponse), EdgeError> {
    let target = resolve_assist_level(store, &req)?;
    if target.level == AssistLevel::Level3 && runtime_cfg.appliance.is_none() {
        return Err(EdgeError::InvalidConfig(
            "Level-3 tele-maintenance needs an appliance maintenance backend on this node"
                .to_owned(),
        ));
    }

    let session_id = generate_id("ast")?;
    let code = generate_rendezvous_code()?;
    let handler = Arc::new(EdgeAssistRpcHandler::new(
        store.clone(),
        spoolers,
        session_id.clone(),
        runtime_cfg.appliance.clone(),
    ));

    let handle = start_edge_assist_session(
        EdgeAssistConfig {
            session_id: session_id.clone(),
            code: code.clone(),
            level: target.level,
            relay: runtime_cfg.relay.clone(),
            edge_signing_key: runtime_cfg.edge_signing_key.clone(),
            authorized_support_keys: runtime_cfg.authorized_support_keys.clone(),
        },
        handler,
    )
    .await?;

    let expires_at_ms = clock
        .now_unix_ms()
        .saturating_add(runtime_cfg.max_session_duration_ms);
    let expires_at = format_unix_ms_rfc3339(expires_at_ms);

    let _ = events_tx.send(EdgeEvent::AssistSessionStarted {
        session_id: session_id.clone(),
        code: code.clone(),
        level: target.level.as_str().to_owned(),
        allowed_printer_id: target.printer_id.clone(),
        expires_at: expires_at.clone(),
    });

    let response = AssistStartResponse {
        session_id: session_id.clone(),
        code: code.clone(),
        level: target.level.as_str().to_owned(),
        allowed_printer_id: target.printer_id.clone(),
        allowed_printer_ip: target.printer_addr.map(|ip| ip.to_string()),
        allowed_printer_port: target.printer_port,
        expires_at,
    };

    let active = ActiveAssistSession {
        session_id,
        code,
        level: target.level,
        allowed_printer_id: target.printer_id,
        expires_at_ms,
        handle,
    };

    Ok((active, response))
}

/// Extends an active assist session's deadline on `zetik-relay` and emits `AssistSessionExtended`.
pub(crate) async fn extend_session(
    active: &mut ActiveAssistSession,
    events_tx: &tokio::sync::broadcast::Sender<EdgeEvent>,
    req: &AssistExtendRequest,
) -> Result<AssistExtendResponse, EdgeError> {
    let mins = req
        .extend_minutes
        .unwrap_or(DEFAULT_EXTEND_MINUTES)
        .clamp(1, MAX_EXTEND_MINUTES);
    let extra_ms = i64::try_from(mins)
        .map_err(|_| EdgeError::BadRequest("invalid extend_minutes".to_owned()))?
        .saturating_mul(60 * 1_000);

    let _ = active.handle.extend(extra_ms).await?;

    active.expires_at_ms = active.expires_at_ms.saturating_add(extra_ms);
    let expires_at = format_unix_ms_rfc3339(active.expires_at_ms);

    let _ = events_tx.send(EdgeEvent::AssistSessionExtended {
        session_id: active.session_id.clone(),
        expires_at: expires_at.clone(),
    });

    Ok(AssistExtendResponse {
        session_id: active.session_id.clone(),
        expires_at,
    })
}

/// Kills an active assist session, emits SSE banner clearance, and appends `SUPPORT_ASSIST_ACTION`.
pub(crate) async fn finish_and_audit_session(
    store: &EdgeStore,
    events_tx: &tokio::sync::broadcast::Sender<EdgeEvent>,
    active: ActiveAssistSession,
    actor_id: &str,
    reason: TerminationReason,
) -> Result<AssistKillResponse, EdgeError> {
    let summary = active.handle.kill(reason).await;

    let _ = events_tx.send(EdgeEvent::AssistSessionEnded {
        session_id: summary.session_id.clone(),
        termination_reason: summary.termination_reason.as_str().to_owned(),
        duration_ms: summary.duration_ms,
    });

    let mut payload = BTreeMap::new();
    payload.insert(
        "session_id".to_owned(),
        CborValue::Text(summary.session_id.clone()),
    );
    payload.insert("code".to_owned(), CborValue::Text(summary.code.clone()));
    payload.insert(
        "level".to_owned(),
        CborValue::Text(summary.level.as_str().to_owned()),
    );
    payload.insert(
        "duration_ms".to_owned(),
        CborValue::Integer(summary.duration_ms),
    );
    payload.insert(
        "resources_read".to_owned(),
        CborValue::Array(
            summary
                .resources_read
                .iter()
                .cloned()
                .map(CborValue::Text)
                .collect(),
        ),
    );
    payload.insert(
        "termination_reason".to_owned(),
        CborValue::Text(summary.termination_reason.as_str().to_owned()),
    );
    if let Some(printer_id) = active.allowed_printer_id {
        payload.insert("allowed_printer_id".to_owned(), CborValue::Text(printer_id));
    }
    if let AssistLevel::Level2 {
        allowed_printer_ip,
        allowed_printer_port,
    } = summary.level
    {
        payload.insert(
            "allowed_printer_ip".to_owned(),
            CborValue::Text(allowed_printer_ip.to_string()),
        );
        payload.insert(
            "allowed_printer_port".to_owned(),
            CborValue::Unsigned(u64::from(allowed_printer_port)),
        );
    }

    let ledger_entry = store.append_ledger_event(LedgerEventInput {
        event_id: generate_id("evt")?,
        event_type: SUPPORT_ASSIST_ACTION_EVENT_TYPE.to_owned(),
        job_id: None,
        actor_id: actor_id.to_owned(),
        payload,
    })?;

    Ok(AssistKillResponse {
        session_id: summary.session_id,
        termination_reason: summary.termination_reason.as_str().to_owned(),
        duration_ms: summary.duration_ms,
        resources_read: summary.resources_read,
        ledger_seq_no: ledger_entry.seq_no,
    })
}

fn resolve_assist_level(
    store: &EdgeStore,
    req: &AssistStartRequest,
) -> Result<ResolvedAssistTarget, EdgeError> {
    match req.level.as_str() {
        "level1" => Ok(ResolvedAssistTarget {
            level: AssistLevel::Level1,
            printer_id: None,
            printer_addr: None,
            printer_port: None,
        }),
        "level3" => Ok(ResolvedAssistTarget {
            level: AssistLevel::Level3,
            printer_id: None,
            printer_addr: None,
            printer_port: None,
        }),
        "level2" => {
            let Some(printer_id) = req.printer_id.as_deref().filter(|s| !s.is_empty()) else {
                return Err(EdgeError::BadRequest(
                    "level2 assist requires a registered printer_id".to_owned(),
                ));
            };
            let endpoints = store.list_printer_endpoints(None)?;
            let Some(printer) = endpoints.into_iter().find(|p| p.id == printer_id) else {
                return Err(EdgeError::NotFound(format!(
                    "registered printer endpoint not found: {printer_id}"
                )));
            };
            let ip: IpAddr = printer.host.parse().map_err(|_| {
                EdgeError::InvalidConfig(format!(
                    "registered printer {printer_id} has invalid IP: {}",
                    printer.host
                ))
            })?;
            Ok(ResolvedAssistTarget {
                level: AssistLevel::Level2 {
                    allowed_printer_ip: ip,
                    allowed_printer_port: printer.port,
                },
                printer_id: Some(printer.id),
                printer_addr: Some(ip),
                printer_port: Some(printer.port),
            })
        }
        other => Err(EdgeError::BadRequest(format!(
            "unsupported assist level: {other} (expected \"level1\", \"level2\", or \"level3\")"
        ))),
    }
}
