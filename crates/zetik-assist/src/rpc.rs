//! Strict typed Level 1 & Level 2 RPC protocol and authorization policy.

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;

use serde::{Deserialize, Serialize};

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
}

impl AssistLevel {
    /// Returns the canonical short label (`"level1"` or `"level2"`) for audit records.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Level1 => "level1",
            Self::Level2 { .. } => "level2",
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
/// Returns [`AssistError::Forbidden`] if `request` exceeds `level` or targets an unauthorized IP/port.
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
            AssistLevel::Level1 => Err(AssistError::Forbidden(
                "replay_on_simulator requires Level 2 authorization".to_owned(),
            )),
            AssistLevel::Level2 { .. } => Ok("rpc:replay_on_simulator".to_owned()),
        },
        AssistRpcRequest::OpenPrinterPortForward {
            target_ip,
            target_port,
        } => match level {
            AssistLevel::Level1 => Err(AssistError::Forbidden(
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
    }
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
}
