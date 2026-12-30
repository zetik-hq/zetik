//! In-process shop-floor print pipeline decoupled from HTTP transport.
//!
//! [`EdgePrintPipeline`] owns spooler resolution, IR template compilation, RFID
//! planning and detached-decision resumption, idempotent job reservation through
//! [`EdgeWritePort`], Flight Recorder capture, odometer persistence, and
//! `print_ledger` sealing.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::{RwLock, broadcast};
use tracing::{Level, event};
use zetik_backends::PrintJobConfig;
use zetik_crypto::compute_content_hash;
use zetik_spool::{
    BurstReport, FailoverRecord, LabelUnit, PayloadFormat, PoolRole, PrinterConfig, PrinterHealth,
    PrinterPoolSpooler, PrinterSnapshot, SpoolEvent, SpoolerConfig, WearAlert, WearAlertLevel,
    WearThresholds,
};

use crate::auth::{encode_hex, generate_id, hash_domain_32};
use crate::cbor::{CborValue, encode_deterministic_cbor};
use crate::clock::Clock;
use crate::entitlement::{CommunityEntitlementProvider, EdgeCapability, EntitlementProvider};
use crate::error::EdgeError;
use crate::events::{EdgeEvent, EdgeEventSubscription, OdometerEvent, PoolStateEvent};
use crate::ledger::{
    LABEL_REPRINTED_EVENT_TYPE, LedgerEventInput, PRINT_PAUSED_EVENT_TYPE, PRINT_RESUMED_EVENT_TYPE,
};
use crate::models::{
    IdempotencyReservation, PrinterEndpointRecord, PrinterPoolRecord, PrinterRfidCalibration,
    ReservePrintJobInput, is_zero_u32, parse_printer_ip,
};
use crate::ot::{OtIdempotencyStateRecord, UpsertOtIdempotencyStateInput, is_coder_protocol};
use crate::ports::{
    EdgeWritePort, LeadershipGate, LeadershipState, LedgerWriteReceipt, LocalWritePort,
    StandaloneLeadershipGate,
};
use crate::render_pipeline::{compile_label_stream, decode_label_document};
use crate::rfid::{JobLabels, PausedRfidJobSummary, RfidPlanRequest, RfidPrintJob, RfidTagRecord};
use crate::rfid_dispatch::{
    PersistedReprintMetadata, PersistedScaleMetadata, ResumedRfidPlan, RfidContinuationState,
    RfidDispatchContext, RfidDispatchOutcome, RfidJobMetadata, append_decided_row,
    dispatch_resumed_rfid_job, dispatch_rfid_job, prepare_resumed_rfid_plan,
    record_operator_void_without_continuation, resume_detached_rfid_decision,
};
use crate::rfid_lock::RfidLockSecret;
use crate::rfid_reconcile::{
    DetachedPendingDecision, ResolveClaim, RfidDecision, RfidOperatorDecision, RfidPendingDecision,
    RfidReconciler,
};
use crate::store::EdgeStore;

/// Broadcast buffer size for live operational events.
const EVENT_CHANNEL_CAPACITY: usize = 512;

/// Default label height in integer micrometers (100 mm).
pub const DEFAULT_LABEL_HEIGHT_UM: i64 = 100_000;

/// Default inter-label gap in integer micrometers (3 mm).
pub const DEFAULT_LABEL_GAP_UM: i64 = 3_000;

/// Highest `quantity` accepted for one print job.
///
/// The edge keeps one copy of the label in memory per printed label, so an
/// unbounded quantity lets one request exhaust it. This is ten times the
/// largest SSCC allocation. Split a larger run into several jobs, each with
/// its own idempotency key.
pub const MAX_PRINT_QUANTITY: u32 = 10_000;

/// Memory in MiB that the per-label copies of one job may use.
///
/// [`MAX_PRINT_QUANTITY`] alone does not bound memory, because labels can be
/// large. This leaves about 26 KiB per label at the highest quantity, and
/// 268 KiB per label for a run of 1,000.
const MAX_JOB_COPIES_MIB: usize = 256;

/// Origin of a pool failover recorded in `print_ledger`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailoverTrigger {
    /// Operator requested failover through the management API.
    Manual,
    /// Edge triggered failover automatically after vision or printer escalation.
    Automatic,
}

/// Industrial scale weight metadata recorded in `print_ledger`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintScaleMetadata {
    /// Scale identifier that captured the weight.
    pub scale_id: String,
    /// Net weight in integer milligrams.
    pub weight_mg: i64,
    /// Tare weight in integer milligrams.
    pub tare_mg: i64,
}

/// Optional reprint, station, and scale audit metadata for `print_ledger`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PrintAuditMetadata {
    /// Override `print_ledger` event type (for example `LABEL_REPRINTED`).
    pub event_type: Option<String>,
    /// Station identifier when printed or reprinted from a shop-floor station.
    pub station_id: Option<String>,
    /// Original print job identifier for controlled reprints.
    pub original_job_id: Option<String>,
    /// Reason code or text for a reprint.
    pub reprint_reason: Option<String>,
    /// Optional operator note for a controlled reprint.
    pub reprint_note: Option<String>,
    /// Operator identifier who initiated the reprint.
    pub reprint_operator: Option<String>,
    /// Supervisor identifier who approved a controlled reprint.
    pub approver_operator: Option<String>,
    /// Optional industrial scale weight metadata.
    pub scale: Option<PrintScaleMetadata>,
}

impl PrintAuditMetadata {
    /// Builds reprint metadata from optional raw REST reason and operator fields.
    #[must_use]
    pub fn from_reprint_fields(reason: Option<String>, operator: Option<String>) -> Self {
        Self {
            reprint_reason: reason
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            reprint_operator: operator
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            ..Self::default()
        }
    }

    fn to_persisted(&self) -> PersistedReprintMetadata {
        PersistedReprintMetadata {
            is_label_reprint: self.event_type.as_deref() == Some(LABEL_REPRINTED_EVENT_TYPE),
            station_id: self.station_id.clone(),
            original_job_id: self.original_job_id.clone(),
            reason: self.reprint_reason.clone(),
            note: self.reprint_note.clone(),
            operator: self.reprint_operator.clone(),
            approver: self.approver_operator.clone(),
            scale: self.scale.as_ref().map(|s| PersistedScaleMetadata {
                scale_id: s.scale_id.clone(),
                weight_mg: s.weight_mg,
                tare_mg: s.tare_mg,
            }),
        }
    }

    fn from_persisted(persisted: PersistedReprintMetadata) -> Self {
        Self {
            event_type: persisted
                .is_label_reprint
                .then(|| LABEL_REPRINTED_EVENT_TYPE.to_owned()),
            station_id: persisted.station_id,
            original_job_id: persisted.original_job_id,
            reprint_reason: persisted.reason,
            reprint_note: persisted.note,
            reprint_operator: persisted.operator,
            approver_operator: persisted.approver,
            scale: persisted.scale.map(|s| PrintScaleMetadata {
                scale_id: s.scale_id,
                weight_mg: s.weight_mg,
                tare_mg: s.tare_mg,
            }),
        }
    }
}

/// One item in a batch print request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintBatchItem {
    /// JSON variables bound to this label.
    pub variables: serde_json::Value,
    /// Optional pre-rendered thermal stream bypassing IR compilation and RFID.
    pub raw_payload: Option<String>,
}

/// Label content supplied to [`EdgePrintPipeline::dispatch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrintInput {
    /// Compiles an IR template with optional RFID planning.
    Template {
        /// Optional template commit identifier resolved from `EdgeStore`.
        template_commit_id: Option<String>,
        /// JSON variables rendered into each label and hashed for deduplication.
        variables: serde_json::Value,
        /// Number of labels to print, from `1` to [`MAX_PRINT_QUANTITY`].
        quantity: u32,
    },
    /// Dispatches a pre-rendered thermal payload verbatim, bypassing IR and RFID.
    PreRendered {
        /// Pre-rendered thermal printer payload bytes.
        payload: Vec<u8>,
        /// Optional template commit identifier recorded for audit traceability.
        template_commit_id: Option<String>,
        /// JSON variables hashed for deduplication and captured in Flight Recorder.
        variables: serde_json::Value,
        /// Number of copies to print, from `1` to [`MAX_PRINT_QUANTITY`].
        quantity: u32,
    },
    /// Dispatches a heterogeneous batch of IR or per-item pre-rendered labels.
    Batch {
        /// Optional template commit identifier shared across the batch.
        template_commit_id: Option<String>,
        /// Ordered label items (must be non-empty).
        items: Vec<PrintBatchItem>,
    },
}

/// Unified print request dispatched through [`EdgePrintPipeline::dispatch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrintRequest {
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Caller-supplied deduplication key.
    pub idempotency_key: String,
    /// Label content (IR template, pre-rendered payload, or batch).
    pub input: PrintInput,
    /// Target thermal printer protocol format (`Zpl2`, `Tspl`, etc.).
    pub format: PayloadFormat,
    /// Default label height in integer micrometers.
    pub height_um: i64,
    /// Default inter-label gap in integer micrometers.
    pub gap_um: i64,
    /// Ingestion source recorded in `print_jobs` (`REST`, `UI`, `MQTT`, `ERP`, etc.).
    pub source: String,
    /// Actor identifier recorded in `print_ledger`.
    pub actor_id: String,
    /// Optional reprint, station, and scale audit metadata.
    pub audit: PrintAuditMetadata,
    /// Optional channel fingerprint tag included in the idempotency payload hash.
    pub fingerprint_tag: Option<String>,
}

/// Legacy single-label print request convertible into [`PrintRequest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgePrintRequest {
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Optional immutable template commit identifier.
    pub template_commit_id: Option<String>,
    /// Mandatory caller-supplied deduplication key.
    pub idempotency_key: String,
    /// Structured label variable payload.
    pub variables: serde_json::Value,
    /// Native printer protocol format (`Zpl2`, `Tspl`, etc.).
    pub format: PayloadFormat,
    /// Optional raw printer command payload overriding template rendering.
    pub raw_payload: Option<String>,
    /// Number of labels to print, from `1` to [`MAX_PRINT_QUANTITY`].
    pub quantity: u32,
    /// Label height in integer micrometers.
    pub height_um: i64,
    /// Inter-label gap in integer micrometers.
    pub gap_um: i64,
    /// Ingestion source recorded in `print_jobs` (`REST`, `MQTT`, `WATCHED_FOLDER`, `CLI`, `UI`).
    pub source: String,
    /// Actor identifier recorded in `print_ledger`.
    pub actor_id: String,
}

impl From<EdgePrintRequest> for PrintRequest {
    fn from(req: EdgePrintRequest) -> Self {
        let input = match req.raw_payload {
            Some(raw) => PrintInput::PreRendered {
                payload: raw.into_bytes(),
                template_commit_id: req.template_commit_id,
                variables: req.variables,
                quantity: req.quantity,
            },
            None => PrintInput::Template {
                template_commit_id: req.template_commit_id,
                variables: req.variables,
                quantity: req.quantity,
            },
        };
        Self {
            pool_id: req.pool_id,
            idempotency_key: req.idempotency_key,
            input,
            format: req.format,
            height_um: req.height_um,
            gap_um: req.gap_um,
            source: req.source,
            actor_id: req.actor_id,
            audit: PrintAuditMetadata::default(),
            fingerprint_tag: None,
        }
    }
}

/// Response payload returned after dispatching a print job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintJobResponse {
    /// Stable print job identifier.
    pub job_id: String,
    /// Job completion status (`COMPLETED`, `DISPATCHING`, etc.).
    pub status: String,
    /// `true` when returned from an idempotent retry without reprinting.
    pub deduplicated: bool,
    /// Total number of labels printed; RFID jobs count verified tags only.
    pub total_labels: usize,
    /// Labels voided by RFID read-after-write failures, omitted from JSON when zero.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub void_count: u32,
    /// Per-printer label count breakdown for newly dispatched bursts.
    pub printed_by_printer: BTreeMap<String, usize>,
    /// Automatic failover transitions executed during dispatch.
    pub failovers: Vec<FailoverRecord>,
    /// Preventive printhead wear alerts emitted during dispatch.
    pub wear_alerts: Vec<WearAlert>,
    /// Optional `print_ledger` entry reference (`sha512:<hex>`) for audit traceability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger_ref: Option<String>,
}

/// Configuration for [`EdgePrintPipeline`].
#[derive(Debug, Clone)]
pub struct EdgePrintPipelineConfig {
    /// Write port for print jobs, ledger appends, serial allocations, and OT state.
    pub write_port: Arc<dyn EdgeWritePort>,
    /// Leadership gate guarding mutating dispatch operations.
    pub leadership_gate: Arc<dyn LeadershipGate>,
    /// Entitlement provider authorizing Enterprise capabilities.
    pub entitlements: Arc<dyn EntitlementProvider>,
    /// Optional stable edge node identifier for serial allocation and RFID logs.
    pub edge_node_id: Option<String>,
    /// TCP connect/write timeout for `zetik-spool` printer connections.
    pub spool_tcp_timeout: Duration,
    /// `~HS` health probe timeout for `zetik-spool` printers.
    pub spool_probe_timeout: Duration,
    /// Optional per-edge secret used to derive UHF RFID access passwords.
    pub rfid_lock_secret: Option<RfidLockSecret>,
}

impl Default for EdgePrintPipelineConfig {
    fn default() -> Self {
        Self {
            write_port: Arc::new(LocalWritePort::unbound()),
            leadership_gate: Arc::new(StandaloneLeadershipGate),
            entitlements: Arc::new(CommunityEntitlementProvider),
            edge_node_id: None,
            spool_tcp_timeout: Duration::from_secs(5),
            spool_probe_timeout: Duration::from_secs(2),
            rfid_lock_secret: None,
        }
    }
}

/// Deep in-process print execution pipeline for Zetik Edge.
#[derive(Clone)]
pub struct EdgePrintPipeline {
    inner: Arc<EdgePrintPipelineInner>,
}

struct EdgePrintPipelineInner {
    store: EdgeStore,
    clock: Arc<dyn Clock>,
    config: EdgePrintPipelineConfig,
    spoolers: Arc<RwLock<BTreeMap<String, PrinterPoolSpooler>>>,
    events_tx: broadcast::Sender<EdgeEvent>,
    rfid_reconciler: RfidReconciler,
}

impl std::fmt::Debug for EdgePrintPipeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EdgePrintPipeline")
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

/// Shared non-input fields of a [`PrintRequest`] during preparation.
struct PrintRequestCommon {
    idem_key: String,
    pool_id: String,
    format: PayloadFormat,
    height_um: i64,
    gap_um: i64,
    source: String,
    actor_id: String,
    audit: PrintAuditMetadata,
    fingerprint_tag: Option<String>,
}

/// Prepared job inputs derived from one [`PrintRequest`].
struct PreparedPrintJob {
    idem_key: String,
    pool_id: String,
    template_commit_id: Option<String>,
    quantity: u32,
    source: String,
    actor_id: String,
    vars_sha512_hex: String,
    payload_hash: [u8; 32],
    variables: serde_json::Value,
    labels: JobLabels,
    audit: PrintAuditMetadata,
}

/// Render parameters taken from the primary printer of a pool.
struct PoolRender {
    dpi: u32,
    job_config: PrintJobConfig,
}

/// Thermal payload sampled from a job before dispatch consumes its labels.
struct LabelSample {
    payload: Vec<u8>,
    format: PayloadFormat,
}

impl LabelSample {
    /// Keeps the first compiled label; RFID labels compile later, so only format is known.
    fn of(labels: &JobLabels) -> Option<Self> {
        match labels {
            JobLabels::Ready(units) => units.first().map(|unit| Self {
                payload: unit.payload.clone(),
                format: unit.format,
            }),
            JobLabels::Rfid(job) => Some(Self {
                payload: Vec::new(),
                format: job.format(),
            }),
        }
    }
}

/// Print transaction context a Flight Recorder frame is built from.
struct FlightCapture<'a> {
    job_id: &'a str,
    pool_id: &'a str,
    template_commit_id: Option<&'a str>,
    variables: &'a serde_json::Value,
    sample: Option<LabelSample>,
}

/// How a dispatched job ends once its labels have printed.
enum JobEnd {
    /// Every label printed; the job completes.
    Completed,
    /// The job paused mid-run for this reason; its verified labels stay sealed.
    Paused(String),
}

/// Post-burst ledger and telemetry commit context.
struct BurstLedgerCommit<'a> {
    spooler: &'a PrinterPoolSpooler,
    actor_id: &'a str,
    job_id: &'a str,
    pool_id: &'a str,
    idem_key: String,
    template_commit_id: Option<String>,
    vars_sha512_hex: String,
    report: &'a BurstReport,
    rfid_tags: Vec<RfidTagRecord>,
    void_count: u32,
    audit: PrintAuditMetadata,
    end: &'a JobEnd,
}

/// Validated inputs gathered before claiming and resuming a paused RFID job.
struct ValidatedPausedRfidResume {
    paused_summary: PausedRfidJobSummary,
    serials_released: bool,
    continuation: RfidContinuationState,
    spooler: PrinterPoolSpooler,
    calibrations: BTreeMap<String, PrinterRfidCalibration>,
    selected_printer_id: String,
    rfid_job: RfidPrintJob,
}

type PreparedDetachedContinuation = (
    Option<PrinterPoolSpooler>,
    Option<(PrinterPoolSpooler, RfidContinuationState, RfidPrintJob)>,
);

impl EdgePrintPipeline {
    /// Creates an in-process print pipeline wired to `store` and `clock`.
    ///
    /// Hydrates existing printer pools and persisted RFID reconciliation state
    /// from SQLite without binding any network listener.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if loading printer pools or RFID state from SQLite fails.
    pub fn new(
        store: EdgeStore,
        clock: Arc<dyn Clock>,
        config: EdgePrintPipelineConfig,
    ) -> Result<Self, EdgeError> {
        let (events_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        config.write_port.bind_local_store(&store);
        let rfid_reconciler = RfidReconciler::hydrate(store.clone())?;
        let pipeline = Self {
            inner: Arc::new(EdgePrintPipelineInner {
                store,
                clock,
                config,
                spoolers: Arc::new(RwLock::new(BTreeMap::new())),
                events_tx,
                rfid_reconciler,
            }),
        };
        pipeline.hydrate_existing_pools_sync()?;
        Ok(pipeline)
    }

    /// Returns a clone of the underlying [`EdgeStore`].
    #[must_use]
    pub fn store(&self) -> EdgeStore {
        self.inner.store.clone()
    }

    /// Returns the configured [`EdgeWritePort`].
    #[must_use]
    pub fn write_port(&self) -> Arc<dyn EdgeWritePort> {
        Arc::clone(&self.inner.config.write_port)
    }

    /// Returns the current clock timestamp in Unix milliseconds.
    #[must_use]
    pub fn clock_unix_ms(&self) -> i64 {
        self.inner.clock.now_unix_ms()
    }

    /// Broadcasts an operational [`EdgeEvent`] to all live subscribers.
    pub fn publish_event(&self, event: EdgeEvent) {
        let _ = self.inner.events_tx.send(event);
    }

    /// Subscribes to live operational [`EdgeEvent`] notifications.
    #[must_use]
    pub fn subscribe_events(&self) -> EdgeEventSubscription {
        EdgeEventSubscription::new(self.inner.events_tx.subscribe())
    }

    /// Returns whether the configured entitlement enables `capability`.
    #[must_use]
    pub fn capability_enabled(&self, capability: EdgeCapability) -> bool {
        self.inner.config.entitlements.is_enabled(capability)
    }

    /// Returns the current node [`LeadershipState`].
    #[must_use]
    pub fn leadership_state(&self) -> LeadershipState {
        self.inner.config.leadership_gate.state()
    }

    /// Appends one `print_ledger` entry through the configured [`EdgeWritePort`].
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if the write port fails to persist or replicate the entry.
    pub async fn append_ledger_event(
        &self,
        input: LedgerEventInput,
        job_idempotency_key: Option<String>,
    ) -> Result<LedgerWriteReceipt, EdgeError> {
        self.inner
            .config
            .write_port
            .append_ledger_event(input, job_idempotency_key)
            .await
    }

    /// Upserts one OT idempotency state record through [`EdgeWritePort`].
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if the write port fails to persist or replicate the state.
    pub async fn upsert_ot_idempotency_state(
        &self,
        input: UpsertOtIdempotencyStateInput,
    ) -> Result<OtIdempotencyStateRecord, EdgeError> {
        self.inner
            .config
            .write_port
            .upsert_ot_idempotency_state(input)
            .await
    }

    /// Returns live pool health and odometer snapshots across all pools.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] if listing pools from SQLite fails.
    pub async fn pool_states(&self) -> Result<Vec<PoolStateEvent>, EdgeError> {
        let pools = self.inner.store.list_printer_pools()?;
        let mut out = Vec::with_capacity(pools.len());
        for pool in pools {
            let printers = self.live_printers(&pool.id).await?;
            out.push(PoolStateEvent {
                pool_id: pool.id,
                printers,
            });
        }
        Ok(out)
    }

    /// Returns the printers of the spooler, then the ones it had to leave out.
    pub(crate) async fn live_printers(
        &self,
        pool_id: &str,
    ) -> Result<Vec<PrinterSnapshot>, EdgeError> {
        let mut printers = match self.spooler_for_pool(pool_id).await {
            Some(spooler) => spooler.snapshots().await,
            None => Vec::new(),
        };
        printers.extend(self.unusable_printers(pool_id)?);
        Ok(printers)
    }

    /// Reports each printer of the pool without a usable address as faulted.
    fn unusable_printers(&self, pool_id: &str) -> Result<Vec<PrinterSnapshot>, EdgeError> {
        let endpoints = self.inner.store.list_printer_endpoints(Some(pool_id))?;
        Ok(endpoints
            .into_iter()
            .filter_map(|ep| {
                let reason = ep.address_fault()?;
                Some(PrinterSnapshot {
                    id: ep.id,
                    name: ep.name,
                    role: ep.role,
                    health: PrinterHealth::Faulted { reason },
                    printed_labels: 0,
                    head_odometer_mm: ep.head_odometer_um / 1_000,
                    total_um: ep.head_odometer_um,
                    head_limit_mm: ep.head_max_um / 1_000,
                    wear_level: WearAlertLevel::Normal,
                })
            })
            .collect())
    }

    /// Explains why `pool_id` has no spooler to print with.
    fn no_spooler_error(&self, pool_id: &str) -> EdgeError {
        let reasons: Vec<String> = match self.inner.store.list_printer_endpoints(Some(pool_id)) {
            Ok(endpoints) => endpoints
                .iter()
                .filter_map(PrinterEndpointRecord::address_fault)
                .collect(),
            Err(err) => return err,
        };
        if reasons.is_empty() {
            EdgeError::NotFound(format!(
                "printer pool `{pool_id}` has no registered printers"
            ))
        } else {
            EdgeError::Conflict(format!(
                "printer pool `{pool_id}` has no usable printer: {}",
                reasons.join("; ")
            ))
        }
    }

    /// Returns the spooler of the pool that holds `printer_id`.
    ///
    /// Fails with the address fault when the spooler had to leave the printer out.
    pub(crate) async fn spooler_for_printer(
        &self,
        pool_id: &str,
        printer_id: &str,
    ) -> Result<PrinterPoolSpooler, EdgeError> {
        let Some(spooler) = self.spooler_for_pool(pool_id).await else {
            return Err(self.no_spooler_error(pool_id));
        };
        let endpoints = self.inner.store.list_printer_endpoints(Some(pool_id))?;
        match endpoints
            .iter()
            .find(|ep| ep.id == printer_id)
            .and_then(PrinterEndpointRecord::address_fault)
        {
            Some(reason) => Err(EdgeError::Conflict(reason)),
            None => Ok(spooler),
        }
    }

    /// Rebuilds the in-memory spooler for `pool_id` from SQLite endpoints.
    ///
    /// Leaves out each printer without a usable address. A pool with no usable
    /// printer left has no spooler.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the pool does not exist, or [`EdgeError`]
    /// if endpoint configuration is invalid.
    pub async fn rebuild_pool_spooler(&self, pool_id: &str) -> Result<(), EdgeError> {
        let Some(pool) = self.inner.store.get_printer_pool(pool_id)? else {
            return Err(EdgeError::NotFound(format!(
                "printer pool `{pool_id}` not found"
            )));
        };
        // Held from the read to the swap, so that a slower rebuild cannot put
        // back a printer that was removed in the meantime.
        let mut guard = self.inner.spoolers.write().await;
        let endpoints = self.inner.store.list_printer_endpoints(Some(pool_id))?;
        let built = build_spooler_for_pool(&pool, &endpoints, &self.inner.config)?;
        if let Some(spooler) = built {
            let mut rx = spooler.subscribe();
            let events_tx = self.inner.events_tx.clone();
            let pid = pool.id.clone();
            tokio::spawn(async move {
                while let Ok(evt) = rx.recv().await {
                    let mapped = match evt {
                        SpoolEvent::PrinterFaulted { printer_id, reason } => {
                            Some(EdgeEvent::PrinterFaulted {
                                pool_id: pid.clone(),
                                printer_id,
                                reason,
                            })
                        }
                        SpoolEvent::FailoverCompleted(record) => {
                            Some(EdgeEvent::FailoverTriggered {
                                pool_id: pid.clone(),
                                record,
                            })
                        }
                        SpoolEvent::WearAlert(alert) => Some(EdgeEvent::WearAlert {
                            pool_id: pid.clone(),
                            alert,
                        }),
                        SpoolEvent::BurstCompleted { .. } => None,
                    };
                    if let Some(edge_evt) = mapped {
                        let _ = events_tx.send(edge_evt);
                    }
                }
            });
            guard.insert(pool.id, spooler);
        } else {
            guard.remove(pool_id);
        }
        Ok(())
    }

    /// Faults `from_printer_id` in `pool_id`, activating a standby printer.
    ///
    /// Persists telemetry, appends `FAILOVER_TRIGGERED` to `print_ledger`, and
    /// broadcasts failover and pool-state events.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the pool has no registered printers,
    /// [`EdgeError::Conflict`] if the printer has no usable address,
    /// [`EdgeError::Spool`] if failover fails, or [`EdgeError::Storage`] on SQLite error.
    pub async fn fail_over_printer(
        &self,
        pool_id: &str,
        from_printer_id: &str,
        reason: &str,
        actor_id: &str,
        trigger: FailoverTrigger,
    ) -> Result<FailoverRecord, EdgeError> {
        let spooler = self.spooler_for_printer(pool_id, from_printer_id).await?;
        let record = spooler
            .trigger_manual_failover(from_printer_id, reason)
            .await
            .map_err(EdgeError::Spool)?;

        let mut snapshots = spooler.snapshots().await;
        for snap in &snapshots {
            let status_str = match snap.health {
                PrinterHealth::Online => "ONLINE",
                PrinterHealth::Faulted { .. } => "FAULT",
            };
            self.inner
                .store
                .update_printer_telemetry(&snap.id, snap.total_um, status_str)?;
        }
        snapshots.extend(self.unusable_printers(pool_id)?);

        let mut fo_payload = BTreeMap::new();
        fo_payload.insert("pool_id".to_owned(), CborValue::Text(pool_id.to_owned()));
        fo_payload.insert(
            "from_printer_id".to_owned(),
            CborValue::Text(record.from_printer_id.clone()),
        );
        fo_payload.insert(
            "to_printer_id".to_owned(),
            CborValue::Text(record.to_printer_id.clone()),
        );
        fo_payload.insert("reason".to_owned(), CborValue::Text(record.reason.clone()));
        fo_payload.insert(
            "manual".to_owned(),
            CborValue::Bool(trigger == FailoverTrigger::Manual),
        );
        let _ = self
            .append_ledger_event(
                LedgerEventInput {
                    event_id: generate_id("evt")?,
                    event_type: "FAILOVER_TRIGGERED".to_owned(),
                    job_id: None,
                    actor_id: actor_id.to_owned(),
                    payload: fo_payload,
                },
                None,
            )
            .await?;

        let _ = self.inner.events_tx.send(EdgeEvent::PrinterFaulted {
            pool_id: pool_id.to_owned(),
            printer_id: record.from_printer_id.clone(),
            reason: record.reason.clone(),
        });
        let _ = self.inner.events_tx.send(EdgeEvent::FailoverTriggered {
            pool_id: pool_id.to_owned(),
            record: record.clone(),
        });
        let _ = self.inner.events_tx.send(EdgeEvent::PoolState {
            pools: vec![PoolStateEvent {
                pool_id: pool_id.to_owned(),
                printers: snapshots,
            }],
        });
        Ok(record)
    }

    /// Dispatches one deduplicated print request through the unified pipeline.
    ///
    /// Supports IR template compilation (with optional RFID planning), pre-rendered
    /// payloads, and heterogeneous batches, executing idempotency reservation,
    /// spool dispatch, Flight Recorder capture, odometer persistence, and
    /// `print_ledger` sealing.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ServiceUnavailable`] if not leader or shutting down
    /// during RFID reconciliation, [`EdgeError::BadRequest`] on invalid inputs,
    /// [`EdgeError::NotFound`] if the pool has no printers, [`EdgeError::Conflict`]
    /// on idempotency mismatch or RFID pause, or [`EdgeError::Spool`]/[`EdgeError::Storage`].
    pub async fn dispatch(&self, request: PrintRequest) -> Result<PrintJobResponse, EdgeError> {
        self.inner.config.leadership_gate.require_leader()?;
        let prepared = self.prepare_request(request)?;
        self.execute_prepared_job(prepared).await
    }

    /// Returns all currently pending RFID reconciliation decisions.
    #[must_use]
    pub fn pending_rfid_decisions(&self) -> Vec<RfidPendingDecision> {
        self.inner.rfid_reconciler.pending()
    }

    /// Detaches any in-process RFID reconciliation waiters before shutdown.
    pub fn detach_live_rfid_waiters(&self) {
        self.inner.rfid_reconciler.detach_live_waiters();
    }

    /// Resolves a pending RFID reconciliation decision by confirming or voiding it.
    ///
    /// Delivers the answer to a live waiter when active, or resumes and seals the
    /// persisted post-restart continuation when detached.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if `decision_id` is unknown, [`EdgeError::Conflict`]
    /// if already resolved, or another [`EdgeError`] if detached resumption fails.
    pub async fn resolve_rfid_decision(
        &self,
        decision_id: &str,
        decision: RfidDecision,
        actor_id: &str,
    ) -> Result<(), EdgeError> {
        let operator_decision = RfidOperatorDecision {
            decision,
            actor_id: actor_id.to_owned(),
        };
        match self
            .inner
            .rfid_reconciler
            .claim_resolve(decision_id, &operator_decision)?
        {
            ResolveClaim::LiveDelivered => Ok(()),
            ResolveClaim::Detached(detached) => {
                self.complete_detached_rfid_decision(*detached, operator_decision)
                    .await
            }
        }
    }

    /// Resumes a `PAUSED` RFID print job from its next unallocated SSCC.
    ///
    /// Validates leadership, `PAUSED` state, persisted RFID continuation, and online
    /// RFID-capable printer availability before mutating state or dispatching labels.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if `job_id` does not exist, [`EdgeError::Conflict`]
    /// if the job is not `PAUSED`, lacks continuation state, or has no online
    /// RFID-capable printer, or another [`EdgeError`] on dispatch/storage failure.
    pub async fn resume_paused_rfid_job(
        &self,
        job_id: &str,
        actor_id: &str,
    ) -> Result<PrintJobResponse, EdgeError> {
        let ValidatedPausedRfidResume {
            paused_summary,
            serials_released,
            continuation,
            spooler,
            calibrations,
            selected_printer_id,
            rfid_job,
        } = self.validate_paused_rfid_resume(job_id).await?;
        let pool_id = paused_summary.pool_id.clone();

        // Atomically transition PAUSED -> DISPATCHING before any serial allocation or ledger write.
        self.inner.store.claim_paused_print_job(job_id)?;

        let edge_node_id = self.resolve_node_id();
        let plan = match prepare_resumed_rfid_plan(
            &self.inner.store,
            &edge_node_id,
            &rfid_job,
            &continuation,
            serials_released,
        ) {
            Ok(plan) => plan,
            Err(err) => {
                self.rollback_failed_rfid_resume(job_id, &paused_summary, false, None, None);
                return Err(err);
            }
        };

        if let Err(err) = self
            .append_rfid_resumed_ledger_event(
                job_id,
                &pool_id,
                actor_id,
                &selected_printer_id,
                &plan,
            )
            .await
        {
            self.rollback_failed_rfid_resume(
                job_id,
                &paused_summary,
                serials_released,
                Some(&plan.reservation),
                Some(plan.reserved_prefix_len),
            );
            return Err(err);
        }

        let _ = self.inner.events_tx.send(EdgeEvent::RfidResumed {
            job_id: job_id.to_owned(),
            pool_id: pool_id.clone(),
            actor_id: actor_id.to_owned(),
            resumed_from_sequence: plan.resumed_from_sequence,
            sscc: plan.resumed_from_sscc.clone(),
        });

        let job_meta = RfidJobMetadata {
            actor_id: continuation.job_actor_id.clone(),
            idempotency_key: continuation.idempotency_key.clone(),
            template_commit_id: Some(continuation.template_commit_id.clone()),
            vars_sha512_hex: continuation.vars_sha512_hex.clone(),
            reprint: continuation.reprint.clone(),
        };
        let ctx = RfidDispatchContext {
            store: &self.inner.store,
            events: &self.inner.events_tx,
            spooler: &spooler,
            job_id,
            pool_id: &pool_id,
            edge_node_id: &edge_node_id,
            reconciler: &self.inner.rfid_reconciler,
            calibrations: &calibrations,
            job_meta: &job_meta,
        };

        let dispatched =
            match dispatch_resumed_rfid_job(&ctx, &rfid_job, continuation, &plan.reservation).await
            {
                Ok(dispatched) => dispatched,
                Err(failed) => {
                    if failed.progress_persisted {
                        let printed_u32 = u32::try_from(failed.confirmed_count).unwrap_or(u32::MAX);
                        let _ = self.inner.store.pause_print_job(
                            job_id,
                            &failed.error.to_string(),
                            printed_u32,
                        );
                    } else {
                        self.rollback_failed_rfid_resume(
                            job_id,
                            &paused_summary,
                            serials_released,
                            Some(&plan.reservation),
                            Some(plan.reserved_prefix_len),
                        );
                    }
                    return Err(failed.error);
                }
            };
        self.finalize_resumed_rfid_outcome(&spooler, job_id, &pool_id, job_meta, dispatched)
            .await
    }

    pub(crate) fn event_sender(&self) -> broadcast::Sender<EdgeEvent> {
        self.inner.events_tx.clone()
    }

    pub(crate) fn events_tx_ref(&self) -> &broadcast::Sender<EdgeEvent> {
        &self.inner.events_tx
    }

    pub(crate) fn event_receiver(&self) -> broadcast::Receiver<EdgeEvent> {
        self.inner.events_tx.subscribe()
    }

    pub(crate) fn spoolers_arc(&self) -> Arc<RwLock<BTreeMap<String, PrinterPoolSpooler>>> {
        Arc::clone(&self.inner.spoolers)
    }

    pub(crate) fn resolve_node_id(&self) -> String {
        if let Some(configured) = self
            .inner
            .config
            .edge_node_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return configured.to_owned();
        }
        let vk_bytes = self.inner.store.verifying_key().to_bytes();
        let digest = compute_content_hash(&vk_bytes);
        format!("edge-{}", encode_hex(&digest.as_bytes()[..8]))
    }

    pub(crate) async fn spooler_for_pool(&self, pool_id: &str) -> Option<PrinterPoolSpooler> {
        self.inner.spoolers.read().await.get(pool_id).cloned()
    }

    /// Checks that each pool with usable printers has a live spooler tracking them.
    pub(crate) async fn spooler_self_test(&self) -> Result<usize, EdgeError> {
        let pools = self.inner.store.list_printer_pools()?;
        let spoolers = self.inner.spoolers.read().await;
        let mut checked = 0_usize;
        for pool in pools {
            let thermal = self
                .inner
                .store
                .list_printer_endpoints(Some(&pool.id))?
                .into_iter()
                .filter(|ep| !is_coder_protocol(&ep.protocol) && ep.address_fault().is_none())
                .count();
            if thermal == 0 {
                continue;
            }
            let Some(spooler) = spoolers.get(&pool.id) else {
                return Err(EdgeError::ServiceUnavailable(format!(
                    "printer pool `{}` has no running spooler",
                    pool.id
                )));
            };
            let tracked = spooler.snapshots().await.len();
            if tracked != thermal {
                return Err(EdgeError::ServiceUnavailable(format!(
                    "printer pool `{}` spooler tracks {tracked} of {thermal} printers",
                    pool.id
                )));
            }
            checked += 1;
        }
        Ok(checked)
    }

    fn hydrate_existing_pools_sync(&self) -> Result<(), EdgeError> {
        let pools = self.inner.store.list_printer_pools()?;
        if let Ok(mut guard) = self.inner.spoolers.try_write() {
            for pool in pools {
                let endpoints = self.inner.store.list_printer_endpoints(Some(&pool.id))?;
                if let Some(spooler) =
                    build_spooler_for_pool(&pool, &endpoints, &self.inner.config)?
                {
                    guard.insert(pool.id, spooler);
                }
            }
        }
        Ok(())
    }

    fn prepare_request(&self, request: PrintRequest) -> Result<PreparedPrintJob, EdgeError> {
        let idem_key = request.idempotency_key.trim().to_owned();
        if idem_key.is_empty() {
            return Err(EdgeError::BadRequest(
                "idempotency_key must not be empty".to_owned(),
            ));
        }

        let common = PrintRequestCommon {
            idem_key,
            pool_id: request.pool_id,
            format: request.format,
            height_um: request.height_um,
            gap_um: request.gap_um,
            source: request.source,
            actor_id: request.actor_id,
            audit: request.audit,
            fingerprint_tag: request.fingerprint_tag,
        };

        match request.input {
            PrintInput::Template {
                template_commit_id,
                variables,
                quantity,
            } => self.prepare_template_job(common, template_commit_id, variables, quantity),
            PrintInput::PreRendered {
                payload,
                template_commit_id,
                variables,
                quantity,
            } => self.prepare_pre_rendered_job(
                common,
                &payload,
                template_commit_id,
                variables,
                quantity,
            ),
            PrintInput::Batch {
                template_commit_id,
                items,
            } => self.prepare_batch_job(common, template_commit_id, &items),
        }
    }

    fn prepare_template_job(
        &self,
        common: PrintRequestCommon,
        template_commit_id: Option<String>,
        variables: serde_json::Value,
        quantity: u32,
    ) -> Result<PreparedPrintJob, EdgeError> {
        let label_count = checked_label_count(quantity, json_memory_bytes(&variables))?;
        let extra = match common.fingerprint_tag {
            Some(tag) => format!("{tag}|{quantity}|{}|{}", common.height_um, common.gap_um),
            None => format!("single|{quantity}|{}|{}|", common.height_um, common.gap_um),
        };
        let (vars_sha512_hex, payload_hash) = compute_idempotency_hashes(
            template_commit_id.as_deref(),
            &common.pool_id,
            &variables,
            extra.as_bytes(),
        )?;
        let pool_render = self.resolve_pool_render(&common.pool_id);
        let compiled_doc = self.load_compiled_template_doc(template_commit_id.as_deref())?;
        let rfid_job = RfidPrintJob::plan(RfidPlanRequest {
            doc: compiled_doc.as_ref(),
            has_raw_payload: false,
            format: common.format,
            dpi: pool_render.dpi,
            items: vec![variables.clone(); label_count],
            lock_secret: self.inner.config.rfid_lock_secret.as_ref(),
        })?;
        let labels = if let Some(job) = rfid_job {
            JobLabels::Rfid(Box::new(job))
        } else {
            let mut units = Vec::with_capacity(label_count);
            let mut compiled_bytes = 0_usize;
            for idx in 0..u64::from(quantity) {
                let unit = build_label_unit(
                    compiled_doc.as_ref(),
                    template_commit_id.as_deref(),
                    idx,
                    &variables,
                    None,
                    common.format,
                    &pool_render,
                    common.height_um,
                    common.gap_um,
                )?;
                compiled_bytes = compiled_bytes.saturating_add(unit.payload.len());
                ensure_copies_fit(compiled_bytes)?;
                units.push(unit);
            }
            JobLabels::Ready(units)
        };
        Ok(PreparedPrintJob {
            idem_key: common.idem_key,
            pool_id: common.pool_id,
            template_commit_id,
            quantity,
            source: common.source,
            actor_id: common.actor_id,
            vars_sha512_hex,
            payload_hash,
            variables,
            labels,
            audit: common.audit,
        })
    }

    fn prepare_pre_rendered_job(
        &self,
        common: PrintRequestCommon,
        payload: &[u8],
        template_commit_id: Option<String>,
        variables: serde_json::Value,
        quantity: u32,
    ) -> Result<PreparedPrintJob, EdgeError> {
        let _ = self;
        let label_count = checked_label_count(quantity, payload.len())?;
        let prefix = match common.fingerprint_tag {
            Some(tag) => format!("{tag}|{quantity}|{}|{}|", common.height_um, common.gap_um),
            None => format!("single|{quantity}|{}|{}|", common.height_um, common.gap_um),
        };
        let mut extra = Vec::with_capacity(prefix.len().saturating_add(payload.len()));
        extra.extend_from_slice(prefix.as_bytes());
        extra.extend_from_slice(payload);
        let (vars_sha512_hex, payload_hash) = compute_idempotency_hashes(
            template_commit_id.as_deref(),
            &common.pool_id,
            &variables,
            &extra,
        )?;
        let mut units = Vec::with_capacity(label_count);
        for idx in 0..u64::from(quantity) {
            units.push(LabelUnit {
                sequence: idx,
                format: common.format,
                payload: payload.to_owned(),
                height_um: common.height_um,
                gap_um: common.gap_um,
                rfid_read_back: false,
            });
        }
        Ok(PreparedPrintJob {
            idem_key: common.idem_key,
            pool_id: common.pool_id,
            template_commit_id,
            quantity,
            source: common.source,
            actor_id: common.actor_id,
            vars_sha512_hex,
            payload_hash,
            variables,
            labels: JobLabels::Ready(units),
            audit: common.audit,
        })
    }

    fn prepare_batch_job(
        &self,
        common: PrintRequestCommon,
        template_commit_id: Option<String>,
        items: &[PrintBatchItem],
    ) -> Result<PreparedPrintJob, EdgeError> {
        if items.is_empty() {
            return Err(EdgeError::BadRequest(
                "batch items must not be empty".to_owned(),
            ));
        }
        let quantity = u32::try_from(items.len())
            .map_err(|_| EdgeError::BadRequest("batch size exceeds u32::MAX".to_owned()))?;
        let batch_vars = serde_json::Value::Array(
            items
                .iter()
                .map(|item| {
                    serde_json::json!({
                        "variables": item.variables,
                        "raw_payload": item.raw_payload,
                    })
                })
                .collect(),
        );
        let extra = match common.fingerprint_tag {
            Some(tag) => format!(
                "{tag}|{}|{}|{}",
                items.len(),
                common.height_um,
                common.gap_um
            ),
            None => format!(
                "batch|{}|{}|{}",
                items.len(),
                common.height_um,
                common.gap_um
            ),
        };
        let (vars_sha512_hex, payload_hash) = compute_idempotency_hashes(
            template_commit_id.as_deref(),
            &common.pool_id,
            &batch_vars,
            extra.as_bytes(),
        )?;
        let pool_render = self.resolve_pool_render(&common.pool_id);
        let compiled_doc = self.load_compiled_template_doc(template_commit_id.as_deref())?;
        let rfid_job = RfidPrintJob::plan(RfidPlanRequest {
            doc: compiled_doc.as_ref(),
            has_raw_payload: items.iter().any(|item| item.raw_payload.is_some()),
            format: common.format,
            dpi: pool_render.dpi,
            items: items.iter().map(|item| item.variables.clone()).collect(),
            lock_secret: self.inner.config.rfid_lock_secret.as_ref(),
        })?;
        let labels = if let Some(job) = rfid_job {
            JobLabels::Rfid(Box::new(job))
        } else {
            let mut units = Vec::with_capacity(items.len());
            for (seq, item) in (0_u64..).zip(items) {
                units.push(build_label_unit(
                    compiled_doc.as_ref(),
                    template_commit_id.as_deref(),
                    seq,
                    &item.variables,
                    item.raw_payload.as_deref(),
                    common.format,
                    &pool_render,
                    common.height_um,
                    common.gap_um,
                )?);
            }
            JobLabels::Ready(units)
        };
        Ok(PreparedPrintJob {
            idem_key: common.idem_key,
            pool_id: common.pool_id,
            template_commit_id,
            quantity,
            source: common.source,
            actor_id: common.actor_id,
            vars_sha512_hex,
            payload_hash,
            variables: batch_vars,
            labels,
            audit: common.audit,
        })
    }

    async fn execute_prepared_job(
        &self,
        prepared: PreparedPrintJob,
    ) -> Result<PrintJobResponse, EdgeError> {
        let spooler = self.resolve_or_rebuild_spooler(&prepared.pool_id).await?;
        let reservation = self
            .inner
            .config
            .write_port
            .reserve_print_job(ReservePrintJobInput {
                idempotency_key: prepared.idem_key.clone(),
                payload_hash: prepared.payload_hash,
                template_commit_id: prepared.template_commit_id.clone(),
                pool_id: prepared.pool_id.clone(),
                quantity: prepared.quantity,
                source: prepared.source,
            })
            .await?;

        let job = match reservation {
            IdempotencyReservation::Replay(existing) => {
                return Ok(replay_job_response(existing));
            }
            IdempotencyReservation::Conflict { existing_job_id } => {
                return Err(EdgeError::Conflict(format!(
                    "Idempotency-Key `{}` already bound to job `{existing_job_id}` with a different payload",
                    prepared.idem_key
                )));
            }
            IdempotencyReservation::Created(created) => created,
        };

        let flight = FlightCapture {
            job_id: &job.id,
            pool_id: &prepared.pool_id,
            template_commit_id: prepared.template_commit_id.as_deref(),
            variables: &prepared.variables,
            sample: LabelSample::of(&prepared.labels),
        };
        let job_meta = RfidJobMetadata {
            actor_id: prepared.actor_id.clone(),
            idempotency_key: prepared.idem_key.clone(),
            template_commit_id: prepared.template_commit_id.clone(),
            vars_sha512_hex: prepared.vars_sha512_hex.clone(),
            reprint: prepared.audit.to_persisted(),
        };
        let dispatched = match self
            .dispatch_job_labels(
                &spooler,
                &job.id,
                &prepared.pool_id,
                prepared.labels,
                &job_meta,
            )
            .await
        {
            Ok(dispatched) => dispatched,
            Err(err) => {
                self.capture_flight_frame(&flight, None, Some(&err));
                self.mark_print_job_failed(&prepared.idem_key, &err).await;
                return Err(err);
            }
        };
        if dispatched.awaiting_decision {
            return Err(EdgeError::ServiceUnavailable(
                "edge server shutting down while RFID reconciliation decision is pending"
                    .to_owned(),
            ));
        }
        let RfidDispatchOutcome {
            mut report,
            tags: rfid_tags,
            void_count,
            rfid_failovers,
            pause_reason,
            awaiting_decision: _,
        } = dispatched;
        self.capture_flight_frame(&flight, Some(&report), None);
        // No RFID backup left: the job pauses, and the tags it verified are sealed.
        let end = pause_reason.map_or(JobEnd::Completed, JobEnd::Paused);
        let ledger_ref = self
            .record_burst_ledger_and_telemetry(BurstLedgerCommit {
                spooler: &spooler,
                actor_id: &prepared.actor_id,
                job_id: &job.id,
                pool_id: &prepared.pool_id,
                idem_key: prepared.idem_key,
                template_commit_id: prepared.template_commit_id,
                vars_sha512_hex: prepared.vars_sha512_hex,
                report: &report,
                rfid_tags,
                void_count,
                audit: prepared.audit,
                end: &end,
            })
            .await?;
        if let JobEnd::Paused(reason) = end {
            return Err(EdgeError::Conflict(reason));
        }
        // RFID failovers were sealed in the ledger as they happened; only report them.
        report.failovers.extend(rfid_failovers);
        Ok(completed_job_response(
            job.id, report, void_count, ledger_ref,
        ))
    }

    async fn resolve_or_rebuild_spooler(
        &self,
        pool_id: &str,
    ) -> Result<PrinterPoolSpooler, EdgeError> {
        if let Some(sp) = self.inner.spoolers.read().await.get(pool_id).cloned() {
            return Ok(sp);
        }
        self.rebuild_pool_spooler(pool_id).await?;
        self.spooler_for_pool(pool_id)
            .await
            .ok_or_else(|| self.no_spooler_error(pool_id))
    }

    async fn mark_print_job_failed(&self, idem_key: &str, err: &EdgeError) {
        if let Err(fail_err) = self
            .inner
            .config
            .write_port
            .fail_print_job(idem_key, &err.to_string())
            .await
        {
            tracing::warn!(
                idempotency_key = idem_key,
                error = %fail_err,
                "failed to persist FAILED status for print job"
            );
        }
    }

    fn pool_rfid_calibrations(&self, pool_id: &str) -> BTreeMap<String, PrinterRfidCalibration> {
        self.inner
            .store
            .list_printer_endpoints(Some(pool_id))
            .map(|endpoints| {
                endpoints
                    .into_iter()
                    .map(|endpoint| (endpoint.id, endpoint.rfid))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn resolve_pool_render(&self, pool_id: &str) -> PoolRender {
        let fallback = || PoolRender {
            dpi: 203,
            job_config: PrintJobConfig::default(),
        };
        let Ok(mut endpoints) = self.inner.store.list_printer_endpoints(Some(pool_id)) else {
            return fallback();
        };
        endpoints.retain(|ep| ep.address_fault().is_none());
        let Some(primary) = endpoints
            .iter()
            .find(|ep| ep.role == PoolRole::Primary)
            .or_else(|| endpoints.first())
        else {
            return fallback();
        };
        let dpi = match primary.dpi {
            dpi @ (203 | 300 | 600) => dpi,
            _ => 203,
        };
        PoolRender {
            dpi,
            job_config: PrintJobConfig {
                offset_x_um: primary.offset_x_um,
                offset_y_um: primary.offset_y_um,
                ..PrintJobConfig::default()
            },
        }
    }

    fn load_compiled_template_doc(
        &self,
        commit_id: Option<&str>,
    ) -> Result<Option<zetik_ir::LabelDocument>, EdgeError> {
        let Some(cid) = commit_id else {
            return Ok(None);
        };
        let Some(ir_bytes) = self.inner.store.get_template_commit_ir(cid)? else {
            return Ok(None);
        };
        Ok(decode_label_document(&ir_bytes).ok())
    }

    async fn dispatch_job_labels(
        &self,
        spooler: &PrinterPoolSpooler,
        job_id: &str,
        pool_id: &str,
        labels: JobLabels,
        job_meta: &RfidJobMetadata,
    ) -> Result<RfidDispatchOutcome, EdgeError> {
        match labels {
            JobLabels::Ready(labels) => Ok(RfidDispatchOutcome::plain(
                spooler.dispatch_burst(&labels).await?,
            )),
            JobLabels::Rfid(rfid_job) => {
                let edge_node_id = self.resolve_node_id();
                let calibrations = self.pool_rfid_calibrations(pool_id);
                let ctx = RfidDispatchContext {
                    store: &self.inner.store,
                    events: &self.inner.events_tx,
                    spooler,
                    job_id,
                    pool_id,
                    edge_node_id: &edge_node_id,
                    reconciler: &self.inner.rfid_reconciler,
                    calibrations: &calibrations,
                    job_meta,
                };
                dispatch_rfid_job(&ctx, &rfid_job).await
            }
        }
    }

    async fn complete_detached_rfid_decision(
        &self,
        detached: DetachedPendingDecision,
        answer: RfidOperatorDecision,
    ) -> Result<(), EdgeError> {
        let decision_id = detached.summary.decision_id.clone();
        let prepared = self.prepare_detached_continuation(&detached).await;
        let (spooler, continuation_and_job) = match prepared {
            Ok(ready) => ready,
            Err(err) => {
                self.inner
                    .rfid_reconciler
                    .abort_detached_resolve(&decision_id);
                return Err(err);
            }
        };

        if let Err(err) = self
            .seal_detached_decision_resolution(spooler.as_ref(), &detached.summary, &answer)
            .await
        {
            self.inner
                .rfid_reconciler
                .abort_detached_resolve(&decision_id);
            return Err(err);
        }

        let Some((spooler, continuation, rfid_job)) = continuation_and_job else {
            if answer.decision == RfidDecision::Void {
                record_operator_void_without_continuation(
                    &self.inner.store,
                    &self.inner.events_tx,
                    &detached.summary,
                    &answer.actor_id,
                )?;
            }
            return Ok(());
        };

        let job_actor_id = continuation.job_actor_id.clone();
        let idem_key = continuation.idempotency_key.clone();
        let template_commit_id = Some(continuation.template_commit_id.clone());
        let vars_sha512_hex = continuation.vars_sha512_hex.clone();
        let audit = PrintAuditMetadata::from_persisted(continuation.reprint.clone());
        let job_meta = RfidJobMetadata {
            actor_id: job_actor_id.clone(),
            idempotency_key: idem_key.clone(),
            template_commit_id: template_commit_id.clone(),
            vars_sha512_hex: vars_sha512_hex.clone(),
            reprint: continuation.reprint.clone(),
        };
        let edge_node_id = self.resolve_node_id();
        let calibrations = self.pool_rfid_calibrations(&detached.summary.pool_id);
        let ctx = RfidDispatchContext {
            store: &self.inner.store,
            events: &self.inner.events_tx,
            spooler: &spooler,
            job_id: &detached.summary.job_id,
            pool_id: &detached.summary.pool_id,
            edge_node_id: &edge_node_id,
            reconciler: &self.inner.rfid_reconciler,
            calibrations: &calibrations,
            job_meta: &job_meta,
        };

        let dispatched =
            resume_detached_rfid_decision(&ctx, &rfid_job, &detached.summary, continuation, answer)
                .await?;
        if dispatched.awaiting_decision {
            return Ok(());
        }

        let RfidDispatchOutcome {
            report,
            tags: rfid_tags,
            void_count,
            pause_reason,
            ..
        } = dispatched;
        let end = pause_reason.map_or(JobEnd::Completed, JobEnd::Paused);
        let _ = self
            .record_burst_ledger_and_telemetry(BurstLedgerCommit {
                spooler: &spooler,
                actor_id: &job_actor_id,
                job_id: &detached.summary.job_id,
                pool_id: &detached.summary.pool_id,
                idem_key,
                template_commit_id,
                vars_sha512_hex,
                report: &report,
                rfid_tags,
                void_count,
                audit,
                end: &end,
            })
            .await?;
        Ok(())
    }

    async fn seal_detached_decision_resolution(
        &self,
        spooler: Option<&PrinterPoolSpooler>,
        summary: &RfidPendingDecision,
        answer: &RfidOperatorDecision,
    ) -> Result<(), EdgeError> {
        append_decided_row(&self.inner.store, summary, answer)?;
        if let (Some(spooler), Some(printer_id)) = (spooler, &summary.printer_id) {
            let fresh = spooler.read_rfid_counters(printer_id).await.ok();
            self.inner.rfid_reconciler.resync(printer_id, fresh)?;
        }
        let _ = self
            .inner
            .events_tx
            .send(EdgeEvent::RfidReconciliationResolved {
                decision_id: summary.decision_id.clone(),
                job_id: summary.job_id.clone(),
                pool_id: summary.pool_id.clone(),
                decision: answer.decision,
                actor_id: answer.actor_id.clone(),
            });
        self.inner.rfid_reconciler.finish_detached_resolve(
            &summary.decision_id,
            answer.decision,
            &answer.actor_id,
        )
    }

    async fn prepare_detached_continuation(
        &self,
        detached: &DetachedPendingDecision,
    ) -> Result<PreparedDetachedContinuation, EdgeError> {
        let Some(raw_cont) = detached.continuation_json.as_deref() else {
            let spooler = self
                .resolve_or_rebuild_spooler(&detached.summary.pool_id)
                .await
                .ok();
            return Ok((spooler, None));
        };
        let continuation: RfidContinuationState =
            serde_json::from_str(raw_cont).map_err(|err| {
                EdgeError::Storage(format!("corrupt RFID continuation state in SQLite: {err}"))
            })?;
        let spooler = self
            .resolve_or_rebuild_spooler(&detached.summary.pool_id)
            .await?;
        let rfid_job = self.plan_rfid_job_from_continuation(&continuation)?;
        Ok((
            Some(spooler.clone()),
            Some((spooler, continuation, rfid_job)),
        ))
    }

    fn plan_rfid_job_from_continuation(
        &self,
        continuation: &RfidContinuationState,
    ) -> Result<RfidPrintJob, EdgeError> {
        let ir_bytes = self
            .inner
            .store
            .get_template_commit_ir(&continuation.template_commit_id)?
            .ok_or_else(|| {
                EdgeError::NotFound(format!(
                    "template commit `{}` not found for RFID continuation",
                    continuation.template_commit_id
                ))
            })?;
        let doc = decode_label_document(&ir_bytes)?;
        RfidPrintJob::plan(RfidPlanRequest {
            doc: Some(&doc),
            has_raw_payload: false,
            format: continuation.format,
            dpi: continuation.dpi,
            items: continuation.items.clone(),
            lock_secret: self.inner.config.rfid_lock_secret.as_ref(),
        })?
        .ok_or_else(|| {
            EdgeError::Conflict(format!(
                "template commit `{}` no longer configures RFID encoding",
                continuation.template_commit_id
            ))
        })
    }

    async fn validate_paused_rfid_resume(
        &self,
        job_id: &str,
    ) -> Result<ValidatedPausedRfidResume, EdgeError> {
        self.inner.config.leadership_gate.require_leader()?;
        let Some(existing_job) = self.inner.store.get_print_job(job_id)? else {
            return Err(EdgeError::NotFound(format!(
                "print job `{job_id}` not found"
            )));
        };
        if existing_job.status != "PAUSED" {
            return Err(EdgeError::Conflict(format!(
                "print job `{job_id}` is in state `{}` and cannot be resumed (must be PAUSED)",
                existing_job.status
            )));
        }
        let Some((paused_summary, serials_released, raw_continuation)) = self
            .inner
            .store
            .get_paused_rfid_job_with_continuation(job_id)?
        else {
            return Err(EdgeError::Conflict(format!(
                "print job `{job_id}` has no resumable RFID continuation state"
            )));
        };
        let continuation: RfidContinuationState =
            serde_json::from_str(&raw_continuation).map_err(|err| {
                EdgeError::Storage(format!("corrupt paused RFID continuation in SQLite: {err}"))
            })?;
        let pool_id = &paused_summary.pool_id;
        let spooler = self.resolve_or_rebuild_spooler(pool_id).await?;
        let calibrations = self.pool_rfid_calibrations(pool_id);
        let snapshots = spooler.snapshots().await;
        let selected_printer_id = snapshots
            .iter()
            .find_map(|snap| {
                let is_rfid = calibrations
                    .get(&snap.id)
                    .is_some_and(|cal| cal.rfid_capable);
                (matches!(snap.health, PrinterHealth::Online) && is_rfid).then(|| snap.id.clone())
            })
            .ok_or_else(|| {
                EdgeError::Conflict(format!(
                    "no RFID-capable printer is online in pool `{pool_id}`"
                ))
            })?;
        let rfid_job = self.plan_rfid_job_from_continuation(&continuation)?;
        Ok(ValidatedPausedRfidResume {
            paused_summary,
            serials_released,
            continuation,
            spooler,
            calibrations,
            selected_printer_id,
            rfid_job,
        })
    }

    async fn append_rfid_resumed_ledger_event(
        &self,
        job_id: &str,
        pool_id: &str,
        actor_id: &str,
        selected_printer_id: &str,
        plan: &ResumedRfidPlan,
    ) -> Result<(), EdgeError> {
        let mut resume_payload = BTreeMap::new();
        resume_payload.insert("pool_id".to_owned(), CborValue::Text(pool_id.to_owned()));
        resume_payload.insert(
            "resumed_from_sequence".to_owned(),
            CborValue::Unsigned(plan.resumed_from_sequence),
        );
        resume_payload.insert(
            "remaining_labels".to_owned(),
            CborValue::Unsigned(plan.remaining_labels),
        );
        resume_payload.insert(
            "printer_id".to_owned(),
            CborValue::Text(selected_printer_id.to_owned()),
        );
        if let Some(sscc) = &plan.resumed_from_sscc {
            resume_payload.insert(
                "resumed_from_sscc".to_owned(),
                CborValue::Text(sscc.clone()),
            );
        }
        let resume_ledger_input = LedgerEventInput {
            event_id: generate_id("evt")?,
            event_type: PRINT_RESUMED_EVENT_TYPE.to_owned(),
            job_id: Some(job_id.to_owned()),
            actor_id: actor_id.to_owned(),
            payload: resume_payload,
        };
        self.append_ledger_event(resume_ledger_input, None)
            .await
            .map(drop)
    }

    fn rollback_failed_rfid_resume(
        &self,
        job_id: &str,
        paused_summary: &PausedRfidJobSummary,
        serials_released: bool,
        reservation: Option<&crate::rfid::SerialReservation>,
        reserved_prefix_len: Option<usize>,
    ) {
        if serials_released && let Some(res) = reservation {
            let keep = reserved_prefix_len
                .unwrap_or_else(|| usize::try_from(paused_summary.confirmed_count).unwrap_or(0));
            if let Err(err) = res.release_unused(&self.inner.store, keep) {
                tracing::warn!(
                    job_id,
                    error = %err,
                    "failed to release unused SSCC tail during resume rollback"
                );
            }
        }
        let printed_u32 = u32::try_from(paused_summary.confirmed_count).unwrap_or(u32::MAX);
        if let Err(err) =
            self.inner
                .store
                .pause_print_job(job_id, &paused_summary.pause_reason, printed_u32)
        {
            tracing::warn!(
                job_id,
                error = %err,
                "failed to restore PAUSED status during resume rollback"
            );
        }
    }

    async fn finalize_resumed_rfid_outcome(
        &self,
        spooler: &PrinterPoolSpooler,
        job_id: &str,
        pool_id: &str,
        job_meta: RfidJobMetadata,
        dispatched: RfidDispatchOutcome,
    ) -> Result<PrintJobResponse, EdgeError> {
        if dispatched.awaiting_decision {
            let _ = self.inner.store.delete_paused_rfid_job(job_id);
            return Err(EdgeError::ServiceUnavailable(
                "edge server shutting down while RFID reconciliation decision is pending"
                    .to_owned(),
            ));
        }

        let RfidDispatchOutcome {
            mut report,
            tags: rfid_tags,
            void_count,
            rfid_failovers,
            pause_reason,
            awaiting_decision: _,
        } = dispatched;
        let end = pause_reason.map_or(JobEnd::Completed, JobEnd::Paused);
        if matches!(end, JobEnd::Completed) {
            self.inner.store.delete_paused_rfid_job(job_id)?;
        }
        let audit = PrintAuditMetadata::from_persisted(job_meta.reprint);
        let ledger_ref = self
            .record_burst_ledger_and_telemetry(BurstLedgerCommit {
                spooler,
                actor_id: &job_meta.actor_id,
                job_id,
                pool_id,
                idem_key: job_meta.idempotency_key,
                template_commit_id: job_meta.template_commit_id,
                vars_sha512_hex: job_meta.vars_sha512_hex,
                report: &report,
                rfid_tags,
                void_count,
                audit,
                end: &end,
            })
            .await?;
        if let JobEnd::Paused(reason) = end {
            return Err(EdgeError::Conflict(reason));
        }
        report.failovers.extend(rfid_failovers);

        Ok(PrintJobResponse {
            job_id: job_id.to_owned(),
            status: "COMPLETED".to_owned(),
            deduplicated: false,
            total_labels: verified_label_count(&report, void_count),
            void_count,
            printed_by_printer: report.printed_by_printer,
            failovers: report.failovers,
            wear_alerts: report.wear_alerts,
            ledger_ref: Some(ledger_ref),
        })
    }

    fn capture_flight_frame(
        &self,
        flight: &FlightCapture<'_>,
        report: Option<&BurstReport>,
        error: Option<&EdgeError>,
    ) {
        let endpoints = self
            .inner
            .store
            .list_printer_endpoints(Some(flight.pool_id))
            .unwrap_or_default();
        let busiest = report.and_then(|r| {
            r.printed_by_printer
                .iter()
                .max_by_key(|(_, count)| **count)
                .map(|(id, _)| id.clone())
        });
        let endpoint = busiest
            .as_deref()
            .and_then(|id| endpoints.iter().find(|ep| ep.id == id))
            .or_else(|| endpoints.iter().find(|ep| ep.role == PoolRole::Primary))
            .or_else(|| endpoints.first());
        let protocol = flight
            .sample
            .as_ref()
            .and_then(|sample| serde_json::to_value(sample.format).ok())
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        let printer = zetik_assist::PrinterProfile {
            printer_id: endpoint
                .map(|ep| ep.id.clone())
                .or(busiest)
                .unwrap_or_else(|| flight.pool_id.to_owned()),
            host: endpoint.map(|ep| ep.host.clone()),
            protocol,
            dpi: endpoint.map_or(203, |ep| ep.dpi),
        };

        let mut fault_kind = None;
        let mut status = None;
        let mut fault_metadata = BTreeMap::new();
        if let Some(failover) = report.and_then(|r| r.failovers.last()) {
            status = status_from_fault(&failover.reason);
            fault_kind = Some(failover.reason.clone());
            fault_metadata.insert(
                "from_printer_id".to_owned(),
                failover.from_printer_id.clone(),
            );
            fault_metadata.insert("to_printer_id".to_owned(), failover.to_printer_id.clone());
            fault_metadata.insert("at_sequence".to_owned(), failover.at_sequence.to_string());
        }
        if let Some(err) = error {
            fault_kind.get_or_insert_with(|| "dispatch_failed".to_owned());
            fault_metadata.insert("error".to_owned(), err.to_string());
        }

        let template_ir_json = flight.template_commit_id.and_then(|cid| {
            let bytes = self.inner.store.get_template_commit_ir(cid).ok()??;
            decode_label_document(&bytes).ok()?.to_canonical_json().ok()
        });
        let frame = zetik_assist::FlightRecorderFrame {
            recorded_at_utc: crate::clock::format_unix_ms_rfc3339(self.clock_unix_ms()),
            job_id: Some(flight.job_id.to_owned()),
            template_commit_id: flight.template_commit_id.map(str::to_owned),
            template_ir_json,
            variables_json: serde_json::to_string(flight.variables).ok(),
            printer,
            payload: flight
                .sample
                .as_ref()
                .map(|sample| sample.payload.clone())
                .unwrap_or_default(),
            status,
            fault_kind,
            fault_metadata,
        };
        if let Err(err) = self.inner.store.record_flight_frame(&frame) {
            event!(
                Level::WARN,
                job_id = flight.job_id,
                error = %err,
                "flight recorder frame was not recorded"
            );
        }
    }

    async fn record_spool_alerts_to_ledger(
        &self,
        job_id: &str,
        idem_key: &str,
        pool_id: &str,
        report: &BurstReport,
    ) -> Result<(), EdgeError> {
        for fo in &report.failovers {
            let mut fo_payload = BTreeMap::new();
            fo_payload.insert("pool_id".to_owned(), CborValue::Text(pool_id.to_owned()));
            fo_payload.insert(
                "from_printer_id".to_owned(),
                CborValue::Text(fo.from_printer_id.clone()),
            );
            fo_payload.insert(
                "to_printer_id".to_owned(),
                CborValue::Text(fo.to_printer_id.clone()),
            );
            fo_payload.insert("reason".to_owned(), CborValue::Text(fo.reason.clone()));
            fo_payload.insert(
                "at_sequence".to_owned(),
                CborValue::Unsigned(fo.at_sequence),
            );
            fo_payload.insert(
                "failover_latency_ms".to_owned(),
                CborValue::Unsigned(fo.failover_latency_ms),
            );
            let input = LedgerEventInput {
                event_id: generate_id("evt")?,
                event_type: "FAILOVER_TRIGGERED".to_owned(),
                job_id: Some(job_id.to_owned()),
                actor_id: "system:zetik-spool".to_owned(),
                payload: fo_payload,
            };
            let _ = self
                .inner
                .config
                .write_port
                .append_ledger_event(input, Some(idem_key.to_owned()))
                .await?;
        }

        for alert in &report.wear_alerts {
            let mut w_payload = BTreeMap::new();
            w_payload.insert("pool_id".to_owned(), CborValue::Text(pool_id.to_owned()));
            w_payload.insert(
                "printer_id".to_owned(),
                CborValue::Text(alert.printer_id.clone()),
            );
            w_payload.insert(
                "head_odometer_mm".to_owned(),
                CborValue::Integer(alert.head_odometer_mm),
            );
            w_payload.insert(
                "head_limit_mm".to_owned(),
                CborValue::Integer(alert.head_limit_mm),
            );
            let input = LedgerEventInput {
                event_id: generate_id("evt")?,
                event_type: "PRINTHEAD_WEAR_ALERT".to_owned(),
                job_id: Some(job_id.to_owned()),
                actor_id: "system:zetik-spool".to_owned(),
                payload: w_payload,
            };
            let _ = self
                .inner
                .config
                .write_port
                .append_ledger_event(input, Some(idem_key.to_owned()))
                .await?;
        }
        Ok(())
    }

    async fn end_print_job(
        &self,
        job_id: &str,
        idem_key: &str,
        primary_printer: Option<&str>,
        printed: u32,
        end: &JobEnd,
    ) -> Result<(), EdgeError> {
        match end {
            JobEnd::Completed => {
                self.inner
                    .config
                    .write_port
                    .complete_print_job(idem_key, primary_printer, printed)
                    .await
            }
            JobEnd::Paused(reason) => {
                // Verified tags must still reach the ledger, so a failed status update only logs.
                if let Err(err) = self.inner.store.pause_print_job(job_id, reason, printed) {
                    event!(
                        Level::WARN,
                        job_id = %job_id,
                        error = %err,
                        "failed to mark print job paused"
                    );
                }
                Ok(())
            }
        }
    }

    async fn persist_spool_snapshots(
        &self,
        spooler: &PrinterPoolSpooler,
        pool_id: &str,
    ) -> Result<Vec<PrinterSnapshot>, EdgeError> {
        let mut snapshots = spooler.snapshots().await;
        for snap in &snapshots {
            let status_str = match snap.health {
                PrinterHealth::Online => "ONLINE",
                PrinterHealth::Faulted { .. } => "FAULT",
            };
            self.inner
                .store
                .update_printer_telemetry(&snap.id, snap.total_um, status_str)?;
            let _ = self
                .inner
                .events_tx
                .send(EdgeEvent::OdometerUpdated(OdometerEvent {
                    pool_id: pool_id.to_owned(),
                    printer_id: snap.id.clone(),
                    head_odometer_mm: snap.head_odometer_mm,
                    total_um: snap.total_um,
                    head_limit_mm: snap.head_limit_mm,
                }));
        }
        snapshots.extend(self.unusable_printers(pool_id)?);
        Ok(snapshots)
    }

    async fn record_burst_ledger_and_telemetry(
        &self,
        commit: BurstLedgerCommit<'_>,
    ) -> Result<String, EdgeError> {
        let printed_labels = verified_label_count(commit.report, commit.void_count);
        self.record_spool_alerts_to_ledger(
            commit.job_id,
            &commit.idem_key,
            commit.pool_id,
            commit.report,
        )
        .await?;

        let snapshots = self
            .persist_spool_snapshots(commit.spooler, commit.pool_id)
            .await?;

        let primary_printer = commit
            .report
            .printed_by_printer
            .keys()
            .next()
            .map(String::as_str);
        let printed_u32 = u32::try_from(printed_labels).unwrap_or(u32::MAX);
        self.end_print_job(
            commit.job_id,
            &commit.idem_key,
            primary_printer,
            printed_u32,
            commit.end,
        )
        .await?;

        let (event_type, print_payload) = build_print_ledger_payload(&commit, printed_labels);
        let ledger_input = LedgerEventInput {
            event_id: generate_id("evt")?,
            event_type,
            job_id: Some(commit.job_id.to_owned()),
            actor_id: commit.actor_id.to_owned(),
            payload: print_payload,
        };
        let receipt = self
            .inner
            .config
            .write_port
            .append_ledger_event(ledger_input, Some(commit.idem_key))
            .await?;
        let ledger_ref = format!("sha512:{}", receipt.entry_hash_hex);

        if matches!(commit.end, JobEnd::Completed) {
            let _ = self.inner.events_tx.send(EdgeEvent::JobCompleted {
                job_id: commit.job_id.to_owned(),
                pool_id: commit.pool_id.to_owned(),
                total_labels: printed_labels,
                rfid: commit.rfid_tags,
                void_count: commit.void_count,
            });
        }
        let _ = self.inner.events_tx.send(EdgeEvent::PoolState {
            pools: vec![PoolStateEvent {
                pool_id: commit.pool_id.to_owned(),
                printers: snapshots,
            }],
        });
        Ok(ledger_ref)
    }
}

fn build_spooler_for_pool(
    pool: &PrinterPoolRecord,
    endpoints: &[PrinterEndpointRecord],
    config: &EdgePrintPipelineConfig,
) -> Result<Option<PrinterPoolSpooler>, EdgeError> {
    let mut printers = Vec::with_capacity(endpoints.len());
    for ep in endpoints
        .iter()
        .filter(|ep| !is_coder_protocol(&ep.protocol))
    {
        let ip = match parse_printer_ip(&ep.name, &ep.host) {
            Ok(ip) => ip,
            Err(reason) => {
                event!(
                    Level::WARN,
                    pool_id = %pool.id,
                    printer_id = %ep.id,
                    host = %ep.host,
                    reason = %reason,
                    "left a printer out of its pool: its address is not usable"
                );
                continue;
            }
        };
        let addr = SocketAddr::new(ip, ep.port);
        let head_limit_mm = (ep.head_max_um / 1_000).max(1);
        printers.push(
            PrinterConfig::tcp(&ep.id, &ep.name, ep.role, addr)
                .with_head_limit_mm(head_limit_mm)
                .with_wear_thresholds(WearThresholds::DEFAULT)
                .with_rfid_capable(ep.rfid.rfid_capable),
        );
    }
    if printers.is_empty() {
        return Ok(None);
    }
    let spooler_cfg = SpoolerConfig::new(&pool.id)
        .with_window_size(pool.max_in_flight)
        .with_tcp_timeout(config.spool_tcp_timeout)
        .with_probe_timeout(config.spool_probe_timeout);
    Ok(Some(PrinterPoolSpooler::new(spooler_cfg, printers)?))
}

/// Validates `quantity` and the memory its copies need, before allocating any.
fn checked_label_count(quantity: u32, bytes_per_label: usize) -> Result<usize, EdgeError> {
    if quantity == 0 {
        return Err(EdgeError::BadRequest(
            "quantity must be at least 1".to_owned(),
        ));
    }
    if quantity > MAX_PRINT_QUANTITY {
        return Err(EdgeError::BadRequest(format!(
            "quantity must be at most {MAX_PRINT_QUANTITY} per print job"
        )));
    }
    let label_count = usize::try_from(quantity)
        .map_err(|_| EdgeError::BadRequest("quantity exceeds usize::MAX".to_owned()))?;
    ensure_copies_fit(label_count.saturating_mul(bytes_per_label))?;
    Ok(label_count)
}

/// Rejects a job whose per-label copies use more than [`MAX_JOB_COPIES_MIB`].
pub(crate) fn ensure_copies_fit(total_bytes: usize) -> Result<(), EdgeError> {
    if total_bytes > MAX_JOB_COPIES_MIB * 1024 * 1024 {
        return Err(EdgeError::BadRequest(format!(
            "print job needs more than {MAX_JOB_COPIES_MIB} MiB for its labels; \
             lower the quantity or the label size"
        )));
    }
    Ok(())
}

/// Approximates the memory one clone of `value` uses.
///
/// The length of the JSON text would be misleading: a one-digit array element
/// is two bytes of text and a whole [`serde_json::Value`] in memory.
fn json_memory_bytes(value: &serde_json::Value) -> usize {
    let content = match value {
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => 0,
        serde_json::Value::String(text) => text.len(),
        serde_json::Value::Array(items) => items.iter().map(json_memory_bytes).sum(),
        serde_json::Value::Object(map) => map
            .iter()
            .map(|(key, item)| size_of::<String>() + key.len() + json_memory_bytes(item))
            .sum(),
    };
    size_of::<serde_json::Value>() + content
}

fn compute_idempotency_hashes(
    commit_id: Option<&str>,
    pool_id: &str,
    variables_json: &serde_json::Value,
    extra_fingerprint: &[u8],
) -> Result<(String, [u8; 32]), EdgeError> {
    let vars_cbor = encode_deterministic_cbor(&json_to_cbor(variables_json)?);
    let variables_sha512 = compute_content_hash(&vars_cbor);
    let variables_sha512_hex = variables_sha512.to_string();

    let mut combined = Vec::new();
    combined.extend_from_slice(commit_id.unwrap_or("").as_bytes());
    combined.push(0);
    combined.extend_from_slice(variables_sha512.as_bytes());
    combined.push(0);
    combined.extend_from_slice(pool_id.as_bytes());
    combined.push(0);
    combined.extend_from_slice(extra_fingerprint);

    let payload_hash = hash_domain_32(b"zetik:edge:idempotency:v1:", &combined);
    Ok((variables_sha512_hex, payload_hash))
}

fn render_fallback_label_payload(
    commit_id: Option<&str>,
    seq: u64,
    variables: &serde_json::Value,
    raw_payload: Option<&str>,
) -> Vec<u8> {
    if let Some(raw) = raw_payload {
        return raw.as_bytes().to_vec();
    }
    let commit = commit_id.unwrap_or("adhoc");
    let vars_str = serde_json::to_string(variables).unwrap_or_else(|_| "{}".to_owned());
    format!("^XA^FO20,20^FD{commit}|{seq:06}|{vars_str}^FS^XZ").into_bytes()
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal label builder binds explicit per-unit render parameters without heap indirection"
)]
fn build_label_unit(
    doc: Option<&zetik_ir::LabelDocument>,
    commit_id: Option<&str>,
    seq: u64,
    variables: &serde_json::Value,
    raw_payload: Option<&str>,
    format: PayloadFormat,
    render: &PoolRender,
    default_height_um: i64,
    default_gap_um: i64,
) -> Result<LabelUnit, EdgeError> {
    if let Some(raw) = raw_payload {
        return Ok(LabelUnit {
            sequence: seq,
            format,
            payload: raw.as_bytes().to_vec(),
            height_um: default_height_um,
            gap_um: default_gap_um,
            rfid_read_back: false,
        });
    }
    if let Some(label_doc) = doc {
        let compiled =
            compile_label_stream(label_doc, variables, render.dpi, format, &render.job_config)?;
        return Ok(LabelUnit {
            sequence: seq,
            format,
            payload: compiled.payload,
            height_um: compiled.height_um,
            gap_um: compiled.gap_um,
            rfid_read_back: false,
        });
    }
    Ok(LabelUnit {
        sequence: seq,
        format,
        payload: render_fallback_label_payload(commit_id, seq, variables, None),
        height_um: default_height_um,
        gap_um: default_gap_um,
        rfid_read_back: false,
    })
}

/// Labels that count toward the job: physical labels minus voided ones.
fn verified_label_count(report: &BurstReport, void_count: u32) -> usize {
    report
        .total_labels
        .saturating_sub(usize::try_from(void_count).unwrap_or(usize::MAX))
}

/// Status flags a canonical `~HS` fault name implies; counters stay unknown (zero).
fn status_from_fault(reason: &str) -> Option<zetik_assist::PrinterStatusSnapshot> {
    let mut status = zetik_assist::PrinterStatusSnapshot::default();
    match reason {
        "ribbon_out" => status.ribbon_out = true,
        "paper_out" => status.paper_out = true,
        "head_open" => status.head_open = true,
        "paused" => status.paused = true,
        "buffer_full" => status.buffer_full = true,
        _ => return None,
    }
    Some(status)
}

/// Builds a completed [`PrintJobResponse`] from a dispatched burst report.
fn completed_job_response(
    job_id: String,
    report: BurstReport,
    void_count: u32,
    ledger_ref: String,
) -> PrintJobResponse {
    PrintJobResponse {
        job_id,
        status: "COMPLETED".to_owned(),
        deduplicated: false,
        total_labels: verified_label_count(&report, void_count),
        void_count,
        printed_by_printer: report.printed_by_printer,
        failovers: report.failovers,
        wear_alerts: report.wear_alerts,
        ledger_ref: Some(ledger_ref),
    }
}

/// Builds a deduplicated replay response from an existing print job record.
fn replay_job_response(existing: crate::models::PrintJobRecord) -> PrintJobResponse {
    PrintJobResponse {
        job_id: existing.id,
        status: existing.status,
        deduplicated: true,
        total_labels: usize::try_from(existing.printed_count).unwrap_or(0),
        void_count: existing.void_count,
        printed_by_printer: BTreeMap::new(),
        failovers: Vec::new(),
        wear_alerts: Vec::new(),
        ledger_ref: existing.ledger_ref,
    }
}

/// Builds the `print_ledger` event type and CBOR payload for a completed or paused burst.
fn build_print_ledger_payload(
    commit: &BurstLedgerCommit<'_>,
    printed_labels: usize,
) -> (String, BTreeMap<String, CborValue>) {
    let mut print_payload = BTreeMap::new();
    print_payload.insert(
        "pool_id".to_owned(),
        CborValue::Text(commit.pool_id.to_owned()),
    );
    print_payload.insert(
        "idempotency_key".to_owned(),
        CborValue::Text(commit.idem_key.clone()),
    );
    if let Some(cid) = &commit.template_commit_id {
        print_payload.insert("commit_id".to_owned(), CborValue::Text(cid.clone()));
    }
    print_payload.insert(
        "variables_sha512".to_owned(),
        CborValue::Text(commit.vars_sha512_hex.clone()),
    );
    print_payload.insert(
        "printed_count".to_owned(),
        CborValue::Unsigned(u64::try_from(printed_labels).unwrap_or(0)),
    );
    if commit.void_count > 0 {
        print_payload.insert(
            "void_count".to_owned(),
            CborValue::Unsigned(u64::from(commit.void_count)),
        );
    }
    let event_type = match commit.end {
        JobEnd::Completed => commit
            .audit
            .event_type
            .as_deref()
            .unwrap_or("PRINT_COMPLETED")
            .to_owned(),
        JobEnd::Paused(reason) => {
            print_payload.insert("reason".to_owned(), CborValue::Text(reason.clone()));
            PRINT_PAUSED_EVENT_TYPE.to_owned()
        }
    };
    insert_audit_metadata(&mut print_payload, commit.audit.clone());
    if !commit.rfid_tags.is_empty() {
        print_payload.insert(
            "rfid".to_owned(),
            CborValue::Array(
                commit
                    .rfid_tags
                    .iter()
                    .map(RfidTagRecord::to_cbor)
                    .collect(),
            ),
        );
    }
    (event_type, print_payload)
}

/// Adds station, reprint, approval, and scale fields to a `print_ledger` payload.
fn insert_audit_metadata(payload: &mut BTreeMap<String, CborValue>, audit: PrintAuditMetadata) {
    let texts = [
        ("station_id", audit.station_id),
        ("original_job_id", audit.original_job_id),
        ("reprint_reason", audit.reprint_reason),
        ("reprint_note", audit.reprint_note),
        ("reprint_operator", audit.reprint_operator),
        ("approver_operator", audit.approver_operator),
    ];
    for (key, value) in texts {
        if let Some(value) = value {
            payload.insert(key.to_owned(), CborValue::Text(value));
        }
    }
    if let Some(scale) = audit.scale {
        payload.insert("scale_id".to_owned(), CborValue::Text(scale.scale_id));
        payload.insert("weight_mg".to_owned(), CborValue::Integer(scale.weight_mg));
        payload.insert("tare_mg".to_owned(), CborValue::Integer(scale.tare_mg));
    }
}

pub(crate) fn json_to_cbor(value: &serde_json::Value) -> Result<CborValue, EdgeError> {
    match value {
        serde_json::Value::Null => Ok(CborValue::Null),
        serde_json::Value::Bool(b) => Ok(CborValue::Bool(*b)),
        serde_json::Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                Ok(CborValue::Unsigned(u))
            } else if let Some(i) = n.as_i64() {
                Ok(CborValue::Integer(i))
            } else {
                Ok(CborValue::Text(n.to_string()))
            }
        }
        serde_json::Value::String(s) => Ok(CborValue::Text(s.clone())),
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_cbor(item)?);
            }
            Ok(CborValue::Array(out))
        }
        serde_json::Value::Object(map) => {
            let mut out = BTreeMap::new();
            for (k, v) in map {
                out.insert(k.clone(), json_to_cbor(v)?);
            }
            Ok(CborValue::Map(out))
        }
    }
}
