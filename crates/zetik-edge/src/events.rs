//! Live Server-Sent Events (SSE) payloads broadcast by `zetik-edge`.

// Rust guideline compliant 2026-12-08

use serde::{Deserialize, Serialize};
use zetik_spool::{FailoverRecord, PrinterSnapshot, WearAlert};

use crate::match_verify::{MatchVerifyClearedEvent, MatchVerifyLockedEvent};
use crate::scale::ScaleWeightSnapshot;
use crate::station::StationStateSnapshot;

/// Live pool summary included in `pool_state` SSE broadcasts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolStateEvent {
    /// Identifier of the printer pool.
    pub pool_id: String,
    /// Current per-printer health and odometer snapshots.
    pub printers: Vec<PrinterSnapshot>,
}

/// Real-time printhead odometer update emitted after printing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OdometerEvent {
    /// Identifier of the printer pool.
    pub pool_id: String,
    /// Identifier of the printer endpoint.
    pub printer_id: String,
    /// Accumulated printhead linear travel in whole millimeters.
    pub head_odometer_mm: i64,
    /// Exact accumulated printhead travel in integer micrometers.
    pub total_um: i64,
    /// Rated printhead lifetime limit in millimeters.
    pub head_limit_mm: i64,
}

/// Typed live operational event streamed over `GET /api/v1/events`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EdgeEvent {
    /// Snapshot of all printer pools and their live health.
    PoolState {
        /// Pool health snapshots across the edge node.
        pools: Vec<PoolStateEvent>,
    },
    /// A printer encountered a hardware or socket fault.
    PrinterFaulted {
        /// Identifier of the owning pool.
        pool_id: String,
        /// Identifier of the faulted printer.
        printer_id: String,
        /// Fault reason detected by `~HS` or transport I/O.
        reason: String,
    },
    /// Automatic failover transitioned active traffic to a standby printer.
    FailoverTriggered {
        /// Identifier of the owning pool.
        pool_id: String,
        /// Failover transition details including measured latency.
        record: FailoverRecord,
    },
    /// Printhead linear travel odometer advanced.
    OdometerUpdated(OdometerEvent),
    /// Printhead crossed an Amber or Red preventive wear threshold.
    WearAlert {
        /// Identifier of the owning pool.
        pool_id: String,
        /// Preventive maintenance wear alert details.
        alert: WearAlert,
    },
    /// A print job completed dispatch on a printer pool.
    JobCompleted {
        /// Completed print job identifier.
        job_id: String,
        /// Target printer pool identifier.
        pool_id: String,
        /// Total labels printed in the job.
        total_labels: usize,
    },
    /// A zero-SSH post-quantum tele-maintenance session became active (shows amber banner).
    AssistSessionStarted {
        /// Unique assist session identifier.
        session_id: String,
        /// Single-use `ZTK-XXX-YYY` rendezvous code.
        code: String,
        /// Active authorization level (`"level1"` or `"level2"`).
        level: String,
        /// Optional registered printer ID locked for Level 2 port forwarding.
        allowed_printer_id: Option<String>,
        /// UTC RFC 3339 session expiration timestamp.
        expires_at: String,
    },
    /// An active tele-maintenance session duration was extended by the administrator.
    AssistSessionExtended {
        /// Unique assist session identifier.
        session_id: String,
        /// Updated UTC RFC 3339 session expiration timestamp.
        expires_at: String,
    },
    /// An active tele-maintenance session terminated (clears amber banner).
    AssistSessionEnded {
        /// Unique assist session identifier.
        session_id: String,
        /// Canonical termination reason (e.g. `"kill_switch"`).
        termination_reason: String,
        /// Total session duration in milliseconds.
        duration_ms: i64,
    },
    /// Live metrological weight telemetry reading from an industrial scale.
    ScaleWeight(ScaleWeightSnapshot),
    /// Live Zetik Station kiosk operational state changed.
    StationState(Box<StationStateSnapshot>),
    /// Station locked server-side following a Match & Verify barcode mismatch.
    MatchVerifyLocked(MatchVerifyLockedEvent),
    /// Station Match & Verify lock cleared by an authorized supervisor.
    MatchVerifyCleared(MatchVerifyClearedEvent),
}

impl EdgeEvent {
    /// Returns the SSE `event:` name for this operational event.
    #[must_use]
    pub const fn event_name(&self) -> &'static str {
        match self {
            Self::PoolState { .. } => "pool_state",
            Self::PrinterFaulted { .. } => "printer_faulted",
            Self::FailoverTriggered { .. } => "failover_triggered",
            Self::OdometerUpdated(_) => "odometer_updated",
            Self::WearAlert { .. } => "wear_alert",
            Self::JobCompleted { .. } => "job_completed",
            Self::AssistSessionStarted { .. } => "assist_session_started",
            Self::AssistSessionExtended { .. } => "assist_session_extended",
            Self::AssistSessionEnded { .. } => "assist_session_ended",
            Self::ScaleWeight(_) => "scale_weight",
            Self::StationState(_) => "station_state",
            Self::MatchVerifyLocked(_) => "match_verify_locked",
            Self::MatchVerifyCleared(_) => "match_verify_cleared",
        }
    }
}
