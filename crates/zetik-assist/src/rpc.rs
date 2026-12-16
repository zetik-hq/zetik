//! Strict typed Level 1, 2, and 3 RPC protocol and authorization policy.

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;

use serde::{Deserialize, Serialize};

use crate::appliance::{
    AbRollbackReport, ApplianceMaintenance, DrStatusReport, HostDiagnosticsReport,
    Level3ActionRecord, LogByteLimit, LogLineLimit, ServiceRestartReport, SlotStatusReport,
    UnitLogReport, ZetikUnitName,
};
use crate::error::AssistError;

/// Default raw TCP printing port permitted for Level 2 single-IP port forwarding.
pub const DEFAULT_PRINTER_PORT: u16 = 9100;

/// Tele-maintenance authorization level granted by the local client administrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "level", rename_all = "snake_case")]
pub enum AssistLevel {
    /// Read-only diagnostics (`get_logs`, `get_recent_jobs`, `query_printer_status`, `render_preview`).
    Level1,
    /// Sandbox simulator replay plus TCP port-forward locked to one registered printer IP.
    Level2 {
        /// Exact registered printer IP address unlocked for port forwarding.
        allowed_printer_ip: IpAddr,
        /// Exact registered printer TCP port unlocked for port forwarding (normally `9100`).
        allowed_printer_port: u16,
    },
    /// Enterprise allowlisted OS maintenance on a Zetik OS appliance plus Level 1 reads.
    ///
    /// Level 2 simulator replay and port-forward stay refused.
    Level3,
}

impl AssistLevel {
    /// Returns the canonical short label (`"level1"`, `"level2"`, `"level3"`) for audit records.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Level1 => "level1",
            Self::Level2 { .. } => "level2",
            Self::Level3 => "level3",
        }
    }
}

/// Strictly typed RPC request accepted by `zetik-edge` over an encrypted Yamux stream.
///
/// Intentionally exposes zero Linux shell, OS execution, or arbitrary filesystem access.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "snake_case")]
pub enum AssistRpcRequest {
    /// Level 1: fetch recent daemon log lines.
    GetLogs {
        /// Maximum number of log entries to return.
        limit: usize,
    },
    /// Level 1: fetch recent print job metadata.
    GetRecentJobs {
        /// Maximum number of recent jobs to return.
        limit: usize,
    },
    /// Level 1: query a printer's live `~HS`/SNMP health snapshot.
    QueryPrinterStatus {
        /// Registered printer endpoint identifier.
        printer_id: String,
    },
    /// Level 1: render a template preview image with sample variables.
    RenderPreview {
        /// Template identifier to render.
        template_id: String,
        /// Variable substitutions used for preview rendering.
        variables: BTreeMap<String, String>,
    },
    /// Level 2: replay raw ZPL payload on the built-in printer simulator.
    ReplayOnSimulator {
        /// Raw ZPL payload to replay against the simulator.
        payload_zpl: String,
        /// Number of labels expected in the replay batch.
        label_count: usize,
    },
    /// Level 2: open a raw TCP port-forward strictly to the single admin-selected printer.
    OpenPrinterPortForward {
        /// Target printer IP address (must match `allowed_printer_ip`).
        target_ip: IpAddr,
        /// Target printer TCP port (must match `allowed_printer_port`).
        target_port: u16,
    },
    /// Level 3: report the active A/B Root Slot and every boot entry.
    GetSlotStatus,
    /// Level 3: read the newest journal lines of one `zetik-*` unit.
    GetUnitLogs {
        /// Allowlisted `zetik-*` unit.
        unit: ZetikUnitName,
        /// Line ceiling (at most [`crate::MAX_UNIT_LOG_LINES`]).
        max_lines: LogLineLimit,
        /// Byte ceiling (at most [`crate::MAX_UNIT_LOG_BYTES`]).
        max_bytes: LogByteLimit,
    },
    /// Level 3: report network, disk, NTP, and mount state.
    GetHostDiagnostics,
    /// Level 3: restart one service listed in [`crate::RESTARTABLE_ZETIK_UNITS`].
    RestartZetikService {
        /// Allowlisted `zetik-*` service.
        unit: ZetikUnitName,
    },
    /// Level 3: mark the active slot bad and reboot into the other slot.
    TriggerAbRollback,
    /// Level 3: report disaster-recovery archive health.
    CheckDrStatus,
}

impl AssistRpcRequest {
    /// Returns the wire `method` name of the request.
    #[must_use]
    pub const fn method_name(&self) -> &'static str {
        match self {
            Self::GetLogs { .. } => "get_logs",
            Self::GetRecentJobs { .. } => "get_recent_jobs",
            Self::QueryPrinterStatus { .. } => "query_printer_status",
            Self::RenderPreview { .. } => "render_preview",
            Self::ReplayOnSimulator { .. } => "replay_on_simulator",
            Self::OpenPrinterPortForward { .. } => "open_printer_port_forward",
            Self::GetSlotStatus => "get_slot_status",
            Self::GetUnitLogs { .. } => "get_unit_logs",
            Self::GetHostDiagnostics => "get_host_diagnostics",
            Self::RestartZetikService { .. } => "restart_zetik_service",
            Self::TriggerAbRollback => "trigger_ab_rollback",
            Self::CheckDrStatus => "check_dr_status",
        }
    }

    /// Reports whether the request is one of the six Level-3 maintenance RPCs.
    #[must_use]
    pub const fn is_level3(&self) -> bool {
        matches!(
            self,
            Self::GetSlotStatus
                | Self::GetUnitLogs { .. }
                | Self::GetHostDiagnostics
                | Self::RestartZetikService { .. }
                | Self::TriggerAbRollback
                | Self::CheckDrStatus
        )
    }

    /// Returns the allowlisted unit a Level-3 request targets, if any.
    #[must_use]
    pub fn level3_target(&self) -> Option<&ZetikUnitName> {
        match self {
            Self::GetUnitLogs { unit, .. } | Self::RestartZetikService { unit } => Some(unit),
            _ => None,
        }
    }
}

/// Strictly typed RPC response returned by `zetik-edge` over an encrypted Yamux stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssistRpcResponse {
    /// Response to [`AssistRpcRequest::GetLogs`].
    Logs {
        /// Recent daemon log entries.
        entries: Vec<String>,
    },
    /// Response to [`AssistRpcRequest::GetRecentJobs`].
    RecentJobs {
        /// Recent print job JSON summaries.
        jobs_json: Vec<serde_json::Value>,
    },
    /// Response to [`AssistRpcRequest::QueryPrinterStatus`].
    PrinterStatus {
        /// Live printer `~HS`/SNMP status payload.
        status_json: serde_json::Value,
    },
    /// Response to [`AssistRpcRequest::RenderPreview`].
    Preview {
        /// Encoded preview payload (e.g. Base64 PNG or raster digest).
        preview_base64: String,
        /// Preview width in pixels.
        width_px: u32,
        /// Preview height in pixels.
        height_px: u32,
    },
    /// Response to [`AssistRpcRequest::ReplayOnSimulator`].
    SimulatorReplay {
        /// Whether the simulator accepted the replay payload.
        accepted: bool,
        /// Human-readable simulator replay summary.
        details: String,
    },
    /// Confirmation that the Level 2 single-IP printer TCP stream is open.
    PortForwardReady {
        /// Connected printer IP address.
        target_ip: IpAddr,
        /// Connected printer TCP port.
        target_port: u16,
    },
    /// Response to [`AssistRpcRequest::GetSlotStatus`].
    SlotStatus {
        /// Slot and boot entry status.
        report: SlotStatusReport,
    },
    /// Response to [`AssistRpcRequest::GetUnitLogs`].
    UnitLogs {
        /// Clamped journal lines.
        report: UnitLogReport,
    },
    /// Response to [`AssistRpcRequest::GetHostDiagnostics`].
    HostDiagnostics {
        /// Network, disk, NTP, and mount state.
        report: HostDiagnosticsReport,
    },
    /// Response to [`AssistRpcRequest::RestartZetikService`].
    ServiceRestarted {
        /// Restarted unit and exit status.
        report: ServiceRestartReport,
    },
    /// Response to [`AssistRpcRequest::TriggerAbRollback`].
    AbRollback {
        /// Rollback outcome.
        report: AbRollbackReport,
    },
    /// Response to [`AssistRpcRequest::CheckDrStatus`].
    DrStatus {
        /// Disaster-recovery health.
        report: DrStatusReport,
    },
    /// Structured error returned when an RPC is rejected or fails.
    Error {
        /// Machine-readable error code (e.g. `"forbidden"`).
        code: String,
        /// Human-readable error message.
        message: String,
    },
}

/// Validates `request` against `level` and returns its audit resource label when permitted.
///
/// # Errors
///
/// Returns [`AssistError::Forbidden`] if `request` exceeds `level`, targets an unauthorized
/// IP/port, or asks to restart a unit outside [`crate::RESTARTABLE_ZETIK_UNITS`].
pub fn authorize_rpc(
    level: &AssistLevel,
    request: &AssistRpcRequest,
) -> Result<String, AssistError> {
    match request {
        AssistRpcRequest::GetLogs { .. } => Ok("rpc:get_logs".to_owned()),
        AssistRpcRequest::GetRecentJobs { .. } => Ok("rpc:get_recent_jobs".to_owned()),
        AssistRpcRequest::QueryPrinterStatus { printer_id } => {
            Ok(format!("rpc:query_printer_status:{printer_id}"))
        }
        AssistRpcRequest::RenderPreview { template_id, .. } => {
            Ok(format!("rpc:render_preview:{template_id}"))
        }
        AssistRpcRequest::ReplayOnSimulator { .. } => match level {
            AssistLevel::Level1 | AssistLevel::Level3 => Err(AssistError::Forbidden(
                "replay_on_simulator requires Level 2 authorization".to_owned(),
            )),
            AssistLevel::Level2 { .. } => Ok("rpc:replay_on_simulator".to_owned()),
        },
        AssistRpcRequest::OpenPrinterPortForward {
            target_ip,
            target_port,
        } => match level {
            AssistLevel::Level1 | AssistLevel::Level3 => Err(AssistError::Forbidden(
                "printer port-forward requires Level 2 authorization".to_owned(),
            )),
            AssistLevel::Level2 {
                allowed_printer_ip,
                allowed_printer_port,
            } => {
                if target_ip == allowed_printer_ip && target_port == allowed_printer_port {
                    Ok(format!("port_forward:{target_ip}:{target_port}"))
                } else {
                    Err(AssistError::Forbidden(format!(
                        "port-forward locked exclusively to {allowed_printer_ip}:{allowed_printer_port}; rejected {target_ip}:{target_port}"
                    )))
                }
            }
        },
        AssistRpcRequest::GetSlotStatus
        | AssistRpcRequest::GetUnitLogs { .. }
        | AssistRpcRequest::GetHostDiagnostics
        | AssistRpcRequest::RestartZetikService { .. }
        | AssistRpcRequest::TriggerAbRollback
        | AssistRpcRequest::CheckDrStatus => authorize_level3(level, request),
    }
}

fn authorize_level3(
    level: &AssistLevel,
    request: &AssistRpcRequest,
) -> Result<String, AssistError> {
    let method = request.method_name();
    if !matches!(level, AssistLevel::Level3) {
        return Err(AssistError::Forbidden(format!(
            "{method} requires Level 3 authorization (Enterprise edition)"
        )));
    }
    if let AssistRpcRequest::RestartZetikService { unit } = request
        && !unit.is_restartable()
    {
        return Err(AssistError::Forbidden(format!(
            "{unit} is not in the restartable zetik-* service allowlist"
        )));
    }
    Ok(match request.level3_target() {
        Some(unit) => format!("rpc:{method}:{unit}"),
        None => format!("rpc:{method}"),
    })
}

/// Boxed `Send` future alias returned by [`AssistRpcHandler`] methods.
pub type AssistRpcFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AssistError>> + Send + 'a>>;

/// Backend handler implemented by `zetik-edge` to serve authorized diagnostic RPCs.
pub trait AssistRpcHandler: Send + Sync {
    /// Returns up to `limit` recent daemon log lines.
    fn get_logs(&self, limit: usize) -> AssistRpcFuture<'_, Vec<String>>;

    /// Returns up to `limit` recent print jobs as JSON summaries.
    fn get_recent_jobs(&self, limit: usize) -> AssistRpcFuture<'_, Vec<serde_json::Value>>;

    /// Queries a printer's live `~HS`/SNMP health status.
    fn query_printer_status(&self, printer_id: String) -> AssistRpcFuture<'_, serde_json::Value>;

    /// Renders a template preview with `variables`, returning `(preview_base64, width_px, height_px)`.
    fn render_preview(
        &self,
        template_id: String,
        variables: BTreeMap<String, String>,
    ) -> AssistRpcFuture<'_, (String, u32, u32)>;

    /// Replays `payload_zpl` on the simulator for `label_count` labels.
    fn replay_on_simulator(
        &self,
        payload_zpl: String,
        label_count: usize,
    ) -> AssistRpcFuture<'_, (bool, String)>;

    /// Returns the appliance port serving Level-3 RPCs, or `None` off Zetik OS.
    fn appliance(&self) -> Option<&dyn ApplianceMaintenance> {
        None
    }

    /// Appends the audit record of one executed Level-3 RPC.
    ///
    /// The session calls it before the response leaves the node and answers
    /// `audit_failed` instead when it errors. The default refuses, so a
    /// handler without an audit sink cannot leak Level-3 output.
    fn record_level3_action(&self, record: Level3ActionRecord) -> AssistRpcFuture<'_, ()> {
        Box::pin(async move {
            Err(AssistError::Protocol(format!(
                "Level-3 audit sink not configured; {} not recorded",
                record.rpc
            )))
        })
    }
}
