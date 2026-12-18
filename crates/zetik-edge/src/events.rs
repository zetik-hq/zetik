//! Live Server-Sent Events (SSE) payloads broadcast by `zetik-edge`.

// Rust guideline compliant 2026-12-09

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use zetik_spool::{FailoverRecord, PrinterSnapshot, WearAlert};

use crate::erp::ErpConnectorStatus;
use crate::match_verify::{MatchVerifyClearedEvent, MatchVerifyLockedEvent};
use crate::models::is_zero_u32;
use crate::ot::OtHandshakeEvent;
use crate::rfid::{RfidTagRecord, RfidVoidReason};
use crate::rfid_reconcile::{RfidDecision, RfidPendingDecision};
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

/// Auto-Print on Stable Weight dispatch payload broadcast over SSE.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoPrintTriggeredEvent {
    /// Station profile identifier that triggered the print.
    pub station_id: String,
    /// Certified scale identifier that produced the stable reading.
    pub scale_id: String,
    /// Dispatched print job identifier.
    pub job_id: String,
    /// Monotonic weighing cycle counter on this station.
    pub cycle_id: u64,
    /// Captured net weight in integer milligrams.
    pub weight_net_mg: i64,
    /// Captured tare weight in integer milligrams.
    pub weight_tare_mg: i64,
    /// Captured gross weight in integer milligrams.
    pub weight_gross_mg: i64,
    /// Formatted GS1 Application Identifier (e.g. `"3103"`).
    pub gs1_310n_ai: String,
    /// Six-digit GS1 AI `310n` value (e.g. `"001250"`).
    pub gs1_310n_value: String,
    /// Optional `print_ledger` hash reference for the sealed entry.
    pub ledger_ref: Option<String>,
    /// UTC RFC 3339 timestamp when the print was triggered.
    pub triggered_at: String,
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
        /// RFID tags encoded and verified for the job's labels, in label order.
        ///
        /// Empty, and omitted from JSON, when the template encodes no RFID tag.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rfid: Vec<RfidTagRecord>,
        /// Labels voided because their RFID tag failed read-after-write.
        ///
        /// Zero, and omitted from JSON, when no tag was voided.
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        void_count: u32,
    },
    /// A label was voided because its RFID tag failed read-after-write.
    ///
    /// The serial is re-issued on the next tag, so the job keeps a contiguous range.
    RfidVoided {
        /// Print job identifier.
        job_id: String,
        /// Target printer pool identifier.
        pool_id: String,
        /// Zero-based logical label sequence whose tag was voided.
        sequence: u64,
        /// 18-digit SSCC that the next tag re-uses, for `sscc_96` labels only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sscc: Option<String>,
        /// One-based write attempt for this serial.
        attempt: u32,
        /// Why the tag was voided.
        reason: RfidVoidReason,
        /// EPC the edge asked the printer to write, as uppercase hex.
        intended_epc: String,
        /// EPC the printer read back, when it returned one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        read_back_epc: Option<String>,
        /// Labels voided so far in this job, this one included.
        void_count: u32,
    },
    /// Consecutive dead chips moved an RFID job to an RFID-capable backup printer.
    ///
    /// The backup resumes at the serial cursor, so the job keeps a contiguous range.
    RfidFailover {
        /// Print job identifier.
        job_id: String,
        /// Target printer pool identifier.
        pool_id: String,
        /// SSCC the backup re-issues first, for `sscc_96` labels only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sscc: Option<String>,
        /// Consecutive voided tags that triggered the failover.
        consecutive_voids: u32,
        /// Source and target printers, with `at_sequence` as the logical cursor.
        record: FailoverRecord,
    },
    /// Consecutive dead chips paused an RFID job with no RFID-capable backup online.
    ///
    /// No label of the job goes to a printer without an RFID encoder.
    RfidPaused {
        /// Print job identifier.
        job_id: String,
        /// Target printer pool identifier.
        pool_id: String,
        /// Printer whose chips kept failing, when known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        printer_id: Option<String>,
        /// Zero-based logical label sequence the job stopped at.
        sequence: u64,
        /// SSCC still to be issued at the cursor, for `sscc_96` labels only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sscc: Option<String>,
        /// Consecutive voided tags that triggered the pause.
        consecutive_voids: u32,
    },
    /// An authorized operator resumed a paused RFID job from its next unallocated sequence.
    RfidResumed {
        /// Resumed print job identifier.
        job_id: String,
        /// Target printer pool identifier.
        pool_id: String,
        /// Principal that authorized the resume.
        actor_id: String,
        /// Zero-based logical label sequence the job resumed at.
        resumed_from_sequence: u64,
        /// Next SSCC issued at the resumed cursor, for `sscc_96` labels only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sscc: Option<String>,
    },
    /// A lost read-back the `~RV` counters cannot explain paused an RFID job.
    ///
    /// The job waits until an operator confirms or voids the label.
    RfidReconciliationRequired(RfidPendingDecision),
    /// An operator confirmed or voided a paused RFID label.
    RfidReconciliationResolved {
        /// Answered decision identifier.
        decision_id: String,
        /// Resumed print job identifier.
        job_id: String,
        /// Target printer pool identifier.
        pool_id: String,
        /// Operator answer: `confirm` or `void`.
        decision: RfidDecision,
        /// Principal that answered.
        actor_id: String,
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
    /// Server-side Auto-Print on Stable Weight dispatched a catch-weight label.
    AutoPrintTriggered(Box<AutoPrintTriggeredEvent>),
    /// A shadow campaign reached its size cap and stopped capturing streams.
    ShadowCaptureStopped {
        /// Shadow campaign whose capture stopped.
        campaign_id: String,
        /// Site the campaign observes.
        site_id: String,
        /// Size cap of the campaign in received bytes.
        size_cap_bytes: u64,
        /// Bytes captured before the stop.
        captured_bytes: u64,
        /// UTC RFC 3339 timestamp at which capture stopped.
        stopped_at: String,
    },
    /// An OT Bridge line moved through its PLC handshake.
    OtHandshake(Box<OtHandshakeEvent>),
    /// An ERP Bridge connector changed health or processed an event.
    ErpStatus(Box<ErpConnectorStatus>),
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
            Self::RfidVoided { .. } => "rfid_voided",
            Self::RfidFailover { .. } => "rfid_failover",
            Self::RfidPaused { .. } => "rfid_paused",
            Self::RfidResumed { .. } => "rfid_resumed",
            Self::RfidReconciliationRequired(_) => "rfid_reconciliation_required",
            Self::RfidReconciliationResolved { .. } => "rfid_reconciliation_resolved",
            Self::AssistSessionStarted { .. } => "assist_session_started",
            Self::AssistSessionExtended { .. } => "assist_session_extended",
            Self::AssistSessionEnded { .. } => "assist_session_ended",
            Self::ScaleWeight(_) => "scale_weight",
            Self::StationState(_) => "station_state",
            Self::MatchVerifyLocked(_) => "match_verify_locked",
            Self::MatchVerifyCleared(_) => "match_verify_cleared",
            Self::AutoPrintTriggered(_) => "auto_print_triggered",
            Self::ShadowCaptureStopped { .. } => "shadow_capture_stopped",
            Self::OtHandshake(_) => "ot_handshake",
            Self::ErpStatus(_) => "erp_status",
        }
    }
}

/// Subscription receive error returned by [`EdgeEventSubscription::recv`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeSubscriptionError {
    /// Event stream closed because the edge pipeline dropped.
    Closed,
    /// Subscriber lagged behind the broadcast buffer and missed events.
    Lagged {
        /// Number of missed events.
        skipped: u64,
    },
}

/// Owned subscription handle for live [`EdgeEvent`] notifications.
#[derive(Debug)]
pub struct EdgeEventSubscription {
    rx: broadcast::Receiver<EdgeEvent>,
}

impl EdgeEventSubscription {
    /// Wraps a broadcast receiver in an [`EdgeEventSubscription`].
    #[must_use]
    pub(crate) const fn new(rx: broadcast::Receiver<EdgeEvent>) -> Self {
        Self { rx }
    }

    /// Awaits the next [`EdgeEvent`] emitted by the edge pipeline.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeSubscriptionError::Lagged`] if buffered events were overwritten or
    /// [`EdgeSubscriptionError::Closed`] when the pipeline shuts down.
    pub async fn recv(&mut self) -> Result<EdgeEvent, EdgeSubscriptionError> {
        self.rx.recv().await.map_err(|err| match err {
            broadcast::error::RecvError::Closed => EdgeSubscriptionError::Closed,
            broadcast::error::RecvError::Lagged(skipped) => {
                EdgeSubscriptionError::Lagged { skipped }
            }
        })
    }

    /// Attempts to receive a buffered [`EdgeEvent`] without awaiting.
    #[must_use]
    pub fn try_recv(&mut self) -> Option<EdgeEvent> {
        self.rx.try_recv().ok()
    }
}
