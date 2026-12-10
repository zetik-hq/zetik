//! Deterministic replicated domain commands for the Edge HA Raft log.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zetik_edge::{
    CborValue, CreatePrinterEndpointInput, CreatePrinterPoolInput, FragmentRecord,
    IdempotencyReservation, LedgerEventInput, PrintJobRecord, PrinterEndpointRecord,
    PrinterPoolRecord, ReservePrintJobInput, SealReason, SerialLeaseRecord, SsccAllocateRequest,
    SsccAllocateResponse, SyncedFragmentInstall, SyncedRangeLeaseInstall, SyncedTemplateInstall,
    TemplateRecord,
};

/// Serializable CBOR value subset for replicated `print_ledger` payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ReplicatedCborValue {
    /// Unsigned 64-bit integer.
    Unsigned(u64),
    /// Signed 64-bit integer.
    Integer(i64),
    /// UTF-8 text string.
    Text(String),
    /// Raw byte string.
    Bytes(Vec<u8>),
    /// Boolean flag.
    Bool(bool),
    /// Null value.
    Null,
    /// Ordered array of CBOR values.
    Array(Vec<Self>),
    /// Canonical key-sorted CBOR map.
    Map(BTreeMap<String, Self>),
}

impl ReplicatedCborValue {
    /// Converts a `zetik-edge` deterministic [`CborValue`] into a replicated value.
    #[must_use]
    pub fn from_cbor_value(value: CborValue) -> Self {
        match value {
            CborValue::Unsigned(v) => Self::Unsigned(v),
            CborValue::Integer(v) => Self::Integer(v),
            CborValue::Text(v) => Self::Text(v),
            CborValue::Bytes(v) => Self::Bytes(v),
            CborValue::Bool(v) => Self::Bool(v),
            CborValue::Null => Self::Null,
            CborValue::Array(items) => {
                Self::Array(items.into_iter().map(Self::from_cbor_value).collect())
            }
            CborValue::Map(entries) => Self::Map(
                entries
                    .into_iter()
                    .map(|(k, v)| (k, Self::from_cbor_value(v)))
                    .collect(),
            ),
        }
    }

    /// Converts this replicated value into a `zetik-edge` deterministic [`CborValue`].
    #[must_use]
    pub fn into_cbor_value(self) -> CborValue {
        match self {
            Self::Unsigned(v) => CborValue::Unsigned(v),
            Self::Integer(v) => CborValue::Integer(v),
            Self::Text(v) => CborValue::Text(v),
            Self::Bytes(v) => CborValue::Bytes(v),
            Self::Bool(v) => CborValue::Bool(v),
            Self::Null => CborValue::Null,
            Self::Array(items) => {
                CborValue::Array(items.into_iter().map(Self::into_cbor_value).collect())
            }
            Self::Map(entries) => CborValue::Map(
                entries
                    .into_iter()
                    .map(|(k, v)| (k, v.into_cbor_value()))
                    .collect(),
            ),
        }
    }
}

/// Serializable `print_ledger` event replicated through the Raft log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplicatedLedgerEvent {
    /// Globally unique event identifier.
    pub event_id: String,
    /// Canonical event type name (for example `"PRINT_COMPLETED"`).
    pub event_type: String,
    /// Optional print job identifier associated with the event.
    pub job_id: Option<String>,
    /// Optional idempotency key used to resolve the local job identifier on replay.
    pub job_idempotency_key: Option<String>,
    /// Actor or service identity recorded on the ledger row.
    pub actor_id: String,
    /// Structured deterministic CBOR payload attributes.
    pub payload: BTreeMap<String, ReplicatedCborValue>,
}

impl ReplicatedLedgerEvent {
    /// Converts this replicated event into a [`LedgerEventInput`], optionally binding `resolved_job_id`.
    #[must_use]
    pub fn into_ledger_input(self, resolved_job_id: Option<String>) -> LedgerEventInput {
        LedgerEventInput {
            event_id: self.event_id,
            event_type: self.event_type,
            job_id: resolved_job_id.or(self.job_id),
            actor_id: self.actor_id,
            payload: self
                .payload
                .into_iter()
                .map(|(k, v)| (k, v.into_cbor_value()))
                .collect(),
        }
    }
}

/// Serializable seal reason replicated through the Raft log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplicatedSealReason {
    /// Entry-count threshold was reached.
    EntryThreshold,
    /// Elapsed wall-clock interval was reached.
    TimeInterval,
    /// Graceful daemon shutdown checkpoint.
    GracefulShutdown,
    /// Explicit manual seal request.
    Manual,
}

impl From<ReplicatedSealReason> for SealReason {
    fn from(reason: ReplicatedSealReason) -> Self {
        match reason {
            ReplicatedSealReason::EntryThreshold => Self::EntryThreshold,
            ReplicatedSealReason::TimeInterval => Self::TimeInterval,
            ReplicatedSealReason::GracefulShutdown => Self::GracefulShutdown,
            ReplicatedSealReason::Manual => Self::Manual,
        }
    }
}

/// Serializable print job reservation input replicated through the Raft log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplicatedPrintJobInput {
    /// Stable client idempotency key deduplicating retries across failovers.
    pub idempotency_key: String,
    /// Canonical 32-byte payload hash guarding against mismatched key reuse.
    pub payload_hash: [u8; 32],
    /// Optional template commit identifier associated with the job.
    pub template_commit_id: Option<String>,
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Number of labels requested.
    pub quantity: u32,
    /// Ingestion source (`REST`, `WATCHED_FOLDER`, `MQTT`, `CLI`, `UI`).
    pub source: String,
}

impl From<ReservePrintJobInput> for ReplicatedPrintJobInput {
    fn from(input: ReservePrintJobInput) -> Self {
        Self {
            idempotency_key: input.idempotency_key,
            payload_hash: input.payload_hash,
            template_commit_id: input.template_commit_id,
            pool_id: input.pool_id,
            quantity: input.quantity,
            source: input.source,
        }
    }
}

impl From<ReplicatedPrintJobInput> for ReservePrintJobInput {
    fn from(input: ReplicatedPrintJobInput) -> Self {
        Self {
            idempotency_key: input.idempotency_key,
            payload_hash: input.payload_hash,
            template_commit_id: input.template_commit_id,
            pool_id: input.pool_id,
            quantity: input.quantity,
            source: input.source,
        }
    }
}

/// Authoritative domain mutation replicated through the Edge HA Raft log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ReplicatedCommand {
    /// Installs an exclusive Hub-allocated Range Lease into `serial_leases`.
    InstallSyncedRangeLease(SyncedRangeLeaseInstall),
    /// Deterministically allocates SSCC-18 serials, advancing `serial_leases.cursor`.
    AllocateSerials {
        /// Serial allocation request parameters.
        request: SsccAllocateRequest,
        /// Edge node identifier credited with the allocation.
        edge_node_id: String,
    },
    /// Installs a Hub-synced template and its 64-byte `SHA-512` commit.
    InstallSyncedTemplate(SyncedTemplateInstall),
    /// Installs a Hub-synced fragment and its 64-byte `SHA-512` commit.
    InstallSyncedFragment(SyncedFragmentInstall),
    /// Replicates a printer pool definition.
    CreatePrinterPool(CreatePrinterPoolInput),
    /// Replicates a printer endpoint definition.
    CreatePrinterEndpoint(CreatePrinterEndpointInput),
    /// Reserves a deduplicated print job in `DISPATCHING` state with optional raw label payload.
    ReservePrintJob {
        /// Canonical print job reservation input.
        input: ReplicatedPrintJobInput,
        /// Optional pre-rendered thermal payload bytes (ZPL/ESC/TSPL) for failover resume.
        raw_payload: Option<String>,
        /// Optional allocated serials bound to this print job for failover continuity.
        allocated_serials: Vec<String>,
    },
    /// Marks a replicated print job as `COMPLETED` by its stable `idempotency_key`.
    CompletePrintJob {
        /// Idempotency key uniquely identifying the print job across all voters.
        idempotency_key: String,
        /// Printer endpoint identifier that printed the job, if any.
        printer_endpoint_id: Option<String>,
        /// Total printed label count.
        printed_count: u32,
    },
    /// Marks a replicated print job as `FAILED` by its stable `idempotency_key`.
    FailPrintJob {
        /// Idempotency key uniquely identifying the print job across all voters.
        idempotency_key: String,
        /// Human-readable error reason.
        error_message: String,
    },
    /// Appends one chained entry to `print_ledger`.
    AppendLedgerEvent(ReplicatedLedgerEvent),
    /// Seals unsealed `print_ledger` entries with a composite PQC signature.
    SealLedger {
        /// Reason triggering the composite PQC seal.
        reason: ReplicatedSealReason,
    },
}

impl std::fmt::Display for ReplicatedCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InstallSyncedRangeLease(l) => {
                write!(f, "InstallSyncedRangeLease({})", l.lease_id)
            }
            Self::AllocateSerials { request, .. } => {
                write!(f, "AllocateSerials(pool={:?})", request.pool_id)
            }
            Self::InstallSyncedTemplate(t) => write!(f, "InstallSyncedTemplate({})", t.template_id),
            Self::InstallSyncedFragment(fr) => {
                write!(f, "InstallSyncedFragment({})", fr.fragment_id)
            }
            Self::CreatePrinterPool(p) => write!(f, "CreatePrinterPool({:?})", p.id),
            Self::CreatePrinterEndpoint(e) => write!(f, "CreatePrinterEndpoint({:?})", e.id),
            Self::ReservePrintJob { input, .. } => {
                write!(f, "ReservePrintJob({})", input.idempotency_key)
            }
            Self::CompletePrintJob {
                idempotency_key, ..
            } => write!(f, "CompletePrintJob({idempotency_key})"),
            Self::FailPrintJob {
                idempotency_key, ..
            } => write!(f, "FailPrintJob({idempotency_key})"),
            Self::AppendLedgerEvent(e) => write!(f, "AppendLedgerEvent({})", e.event_id),
            Self::SealLedger { reason } => write!(f, "SealLedger({reason:?})"),
        }
    }
}

/// Pending `QUEUED` or `DISPATCHING` print job tracked for automatic failover resume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPrintJob {
    /// Local SQLite `print_jobs.id` on this voter.
    pub local_job_id: String,
    /// Stable idempotency key shared across all cluster voters.
    pub idempotency_key: String,
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Number of labels requested.
    pub quantity: u32,
    /// Pre-rendered thermal payload string for resumption, if provided.
    pub raw_payload: Option<String>,
    /// Allocated serials associated with this job.
    pub allocated_serials: Vec<String>,
}

/// Result produced by applying a [`ReplicatedCommand`] on the Raft state machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum ReplicatedResponse {
    /// Witness voter acknowledged the Raft log entry without a local SQLite store.
    WitnessAck,
    /// Range Lease installed into `serial_leases`.
    RangeLeaseInstalled(SerialLeaseRecord),
    /// SSCC-18 serials allocated deterministically from `serial_leases`.
    SerialsAllocated(SsccAllocateResponse),
    /// Template and commit installed.
    TemplateInstalled(TemplateRecord),
    /// Fragment and commit installed.
    FragmentInstalled(FragmentRecord),
    /// Printer pool created or already present.
    PrinterPoolCreated(PrinterPoolRecord),
    /// Printer endpoint created or already present.
    PrinterEndpointCreated(PrinterEndpointRecord),
    /// New print job reserved in `DISPATCHING` state.
    PrintJobCreated(PrintJobRecord),
    /// Existing print job returned via idempotency replay.
    PrintJobReplayed(PrintJobRecord),
    /// Idempotency key conflict with a different payload hash.
    PrintJobConflict {
        /// Existing job identifier holding the conflicting key.
        existing_job_id: String,
    },
    /// Print job marked `COMPLETED` or `FAILED`.
    PrintJobUpdated,
    /// Chained `print_ledger` entry appended.
    LedgerAppended {
        /// Monotonic ledger sequence number.
        seq_no: u64,
        /// Lowercase hex encoding of the 64-byte `SHA-512` entry hash.
        entry_hash_hex: String,
    },
    /// Optional composite PQC seal entry appended.
    LedgerSealed {
        /// Sequence number of the seal checkpoint, if unsealed entries existed.
        seq_no: Option<u64>,
    },
    /// Deterministic domain error returned by the state machine.
    DomainError {
        /// Human-readable error message.
        message: String,
    },
}

impl From<IdempotencyReservation> for ReplicatedResponse {
    fn from(reservation: IdempotencyReservation) -> Self {
        match reservation {
            IdempotencyReservation::Created(rec) => Self::PrintJobCreated(rec),
            IdempotencyReservation::Replay(rec) => Self::PrintJobReplayed(rec),
            IdempotencyReservation::Conflict { existing_job_id } => {
                Self::PrintJobConflict { existing_job_id }
            }
        }
    }
}
