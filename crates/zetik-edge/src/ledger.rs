//! Append-only `print_ledger` chaining, periodic PQC sealing, and integrity verification.

// Rust guideline compliant 2026-12-13

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use zetik_crypto::{
    AUDIT_HASH_LEN, AuditChainEntry, AuditHash, CompositeSignature, CompositeSigningKey,
    CompositeVerifyingKey, Domain, SuiteId, compute_audit_entry_hash, verify_audit_chain,
};

use crate::cbor::{CborValue, encode_deterministic_cbor};
use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;

/// Default number of ledger entries between automatic composite PQC seals.
///
/// Chosen per EPIC 1.6 specification so every 1,000 print events are anchored
/// with a post-quantum `Ed25519 + ML-DSA-65` signature without per-label latency.
pub const DEFAULT_SEAL_EVERY_ENTRIES: u64 = 1_000;

/// Default maximum time interval (5 minutes) between periodic PQC seals.
///
/// Ensures low-volume sites still seal unsealed ledger entries every 5 minutes.
pub const DEFAULT_SEAL_INTERVAL_MS: i64 = 5 * 60 * 1_000;

/// Canonical event type for periodic PQC seal checkpoint entries.
pub const SEAL_CHECKPOINT_EVENT_TYPE: &str = "PERIODIC_PQC_SEAL";

/// Canonical event type for remote tele-maintenance session audit entries.
pub const SUPPORT_ASSIST_ACTION_EVENT_TYPE: &str = "SUPPORT_ASSIST_ACTION";

/// Canonical event type for license lifecycle audit entries.
///
/// Covers install, revocation, clock rollback, fingerprint drift and re-bind.
pub const LICENSE_EVENT_TYPE: &str = "LICENSE_EVENT";

/// Canonical event type for controlled reprint audit entries on Zetik Station.
pub const LABEL_REPRINTED_EVENT_TYPE: &str = "LABEL_REPRINTED";

/// Canonical event type for a label voided by an RFID read-after-write failure.
///
/// One row per dead attempt; the verified tag lands in the `PRINT_COMPLETED` row.
pub const VOID_RFID_EVENT_TYPE: &str = "VOID_RFID";

/// Canonical event type for the labels a job verified before it paused.
///
/// Carries the same fields as `PRINT_COMPLETED`, plus the pause `reason`. It
/// does not bind the idempotency key, so a resumed job can still complete.
pub const PRINT_PAUSED_EVENT_TYPE: &str = "PRINT_PAUSED";

/// Canonical event type for an authorized operator resuming a paused RFID job.
///
/// Records the operator `actor_id` and the resumed logical sequence and SSCC boundary.
pub const PRINT_RESUMED_EVENT_TYPE: &str = "PRINT_RESUMED";

/// Canonical event type for a lost read-back the `~RV` counters cannot explain.
///
/// The job pauses until the operator answers; the answer lands in a
/// [`RFID_RECONCILIATION_DECIDED_EVENT_TYPE`] row.
pub const RFID_RECONCILIATION_REQUIRED_EVENT_TYPE: &str = "RFID_RECONCILIATION_REQUIRED";

/// Canonical event type for the operator's confirm or void on a paused label.
pub const RFID_RECONCILIATION_DECIDED_EVENT_TYPE: &str = "RFID_RECONCILIATION_DECIDED";

/// Canonical event type for a Zetik OS A/B Root Slot that passed boot assessment.
///
/// Appended by `zetik-boot-assess` once the newly booted slot is blessed.
pub const SYSTEM_UPDATE_BLESSED_EVENT_TYPE: &str = "SYSTEM_UPDATE_BLESSED";

/// Canonical event type for an automatic fallback to the previous A/B Root Slot.
///
/// Appended by the previously blessed slot after a failed or timed-out boot assessment.
pub const SYSTEM_UPDATE_ROLLBACK_EVENT_TYPE: &str = "SYSTEM_UPDATE_ROLLBACK";

/// Canonical event type for a vision read graded `A`, `B`, or `C`.
///
/// Appended by the OT Bridge with the ISO grade and its sub-grades.
pub const VISION_GRADED_EVENT_TYPE: &str = "VISION_GRADED";

/// Canonical event type for a vision read graded `D` or `F`.
///
/// Appended by the OT Bridge when the label is voided and the carton rejected.
pub const VISION_REJECTED_EVENT_TYPE: &str = "VISION_REJECTED";

/// Canonical event type for a line stop asserted on the PLC.
///
/// Appended when consecutive rejects reach the line's failover threshold.
pub const PLC_LINE_STOP_EVENT_TYPE: &str = "PLC_LINE_STOP";

/// Canonical event type for a job dispatched to an inline coder.
///
/// Appended once a Domino, Markem-Imaje, or Videojet coder accepts the job.
pub const CODER_DISPATCHED_EVENT_TYPE: &str = "CODER_DISPATCHED";

/// Canonical event type for an inbound ERP print job accepted by the ERP Bridge.
///
/// Appended once an SAP, Dynamics 365, or Sage X3 trigger is validated and dispatched.
pub const ERP_JOB_RECEIVED_EVENT_TYPE: &str = "ERP_JOB_RECEIVED";

/// Canonical event type for a status callback delivered back to an ERP system.
///
/// Appended when an outbound callback such as SAP `ALEAUD01` succeeds.
pub const ERP_CALLBACK_SENT_EVENT_TYPE: &str = "ERP_CALLBACK_SENT";

/// Canonical event type for an ERP status callback that failed delivery.
///
/// Appended when an outbound callback fails after retries or receives an error status.
pub const ERP_CALLBACK_FAILED_EVENT_TYPE: &str = "ERP_CALLBACK_FAILED";

/// Actor identifier recorded on daemon-generated periodic PQC seal checkpoints.
const SYSTEM_SEAL_ACTOR: &str = "system:zetik-edge";

/// Reason triggering a composite PQC seal on `print_ledger`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SealReason {
    /// Entry-count threshold (default 1,000 entries) was reached.
    EntryThreshold,
    /// Elapsed wall-clock interval (default 5 minutes) was reached.
    TimeInterval,
    /// Daemon initiated a graceful shutdown with unsealed entries.
    GracefulShutdown,
    /// Caller explicitly requested an immediate seal.
    Manual,
}

impl SealReason {
    /// Returns the canonical lowercase string label for CBOR audit payloads.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EntryThreshold => "entry_threshold",
            Self::TimeInterval => "time_interval",
            Self::GracefulShutdown => "graceful_shutdown",
            Self::Manual => "manual",
        }
    }
}

/// Input event appended to the strictly append-only `print_ledger`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerEventInput {
    /// Globally unique event identifier (e.g. `UUIDv7`).
    pub event_id: String,
    /// Canonical event type name (e.g. `"PRINT_COMPLETED"`).
    pub event_type: String,
    /// Optional associated print job identifier.
    pub job_id: Option<String>,
    /// Actor or service identity responsible for the event.
    pub actor_id: String,
    /// Structured event attributes serialized as deterministic RFC 8949 CBOR.
    pub payload: BTreeMap<String, CborValue>,
}

/// Composite `Ed25519 + ML-DSA-65` post-quantum seal attached to a ledger entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerSeal {
    /// Cryptographic suite identifier (must be [`SuiteId::Ed25519MlDsa65`]).
    pub suite_id: SuiteId,
    /// Composite classical + post-quantum signature over `seq_no || entry_hash`.
    pub signature: CompositeSignature,
    /// Public composite verifying key corresponding to the signer.
    pub verifying_key: CompositeVerifyingKey,
}

/// Committed row stored in `print_ledger`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerEntry {
    /// Strictly monotonic sequence number starting at `1`.
    pub seq_no: u64,
    /// Globally unique event identifier.
    pub event_id: String,
    /// Canonical event type name.
    pub event_type: String,
    /// UTC RFC 3339 timestamp when the event was recorded.
    pub occurred_at: String,
    /// Optional associated print job identifier.
    pub job_id: Option<String>,
    /// Actor or service identity recorded on the row.
    pub actor_id: String,
    /// Deterministic RFC 8949 CBOR-encoded event payload.
    pub payload_cbor: Vec<u8>,
    /// `SHA-512` digest of the immediately preceding entry (or genesis zeros).
    pub prev_entry_hash: AuditHash,
    /// `SHA-512` digest of `seq_no || prev_entry_hash || payload_cbor`.
    pub entry_hash: AuditHash,
    /// Optional composite PQC seal anchoring the chain up to this entry.
    pub seal: Option<LedgerSeal>,
}

/// Summary returned by [`crate::EdgeStore::verify_ledger`] on a valid chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedgerVerificationReport {
    /// Total number of verified entries in `print_ledger`.
    pub total_entries: u64,
    /// Number of entries carrying verified composite PQC seals.
    pub sealed_entries: u64,
    /// Sequence number of the last entry (`0` when empty).
    pub last_seq_no: u64,
    /// Hash of the last entry (or [`AuditHash::GENESIS`] when empty).
    pub last_entry_hash: AuditHash,
    /// Sequence number of the most recent verified PQC seal (`None` if unsealed).
    pub last_sealed_seq_no: Option<u64>,
}

/// In-memory head state tracked by the single-writer actor.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LedgerHeadState {
    pub(crate) last_seq_no: u64,
    pub(crate) last_entry_hash: AuditHash,
    pub(crate) entries_since_last_seal: u64,
    pub(crate) last_seal_at_ms: i64,
}

/// Builds the canonical 72-byte seal message `seq_no (u64 BE) || entry_hash (64B)`.
#[must_use]
pub(crate) fn build_seal_message(seq_no: u64, entry_hash: &AuditHash) -> [u8; 8 + AUDIT_HASH_LEN] {
    let mut msg = [0_u8; 8 + AUDIT_HASH_LEN];
    msg[..8].copy_from_slice(&seq_no.to_be_bytes());
    msg[8..].copy_from_slice(entry_hash.as_bytes());
    msg
}

/// Loads the current ledger chain head and unsealed entry counter from SQLite.
pub(crate) fn load_ledger_head(
    conn: &Connection,
    now_unix_ms: i64,
) -> Result<LedgerHeadState, EdgeError> {
    let tip: Option<(i64, Vec<u8>)> = conn
        .query_row(
            "SELECT seq_no, entry_hash FROM print_ledger ORDER BY seq_no DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|err| EdgeError::Storage(format!("failed to read print_ledger head: {err}")))?;

    let Some((last_seq_i64, hash_bytes)) = tip else {
        return Ok(LedgerHeadState {
            last_seq_no: 0,
            last_entry_hash: AuditHash::GENESIS,
            entries_since_last_seal: 0,
            last_seal_at_ms: now_unix_ms,
        });
    };

    let last_seq_no = u64::try_from(last_seq_i64).map_err(|_| {
        EdgeError::Storage(format!("negative seq_no in print_ledger: {last_seq_i64}"))
    })?;
    let last_entry_hash = parse_audit_hash(&hash_bytes, last_seq_no, "entry_hash")?;

    let last_sealed_seq: Option<i64> = conn
        .query_row(
            "SELECT MAX(seq_no) FROM print_ledger WHERE seal_signature IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .map_err(|err| EdgeError::Storage(format!("failed to query last sealed seq_no: {err}")))?;

    let sealed_u64 = match last_sealed_seq {
        Some(v) => u64::try_from(v).unwrap_or(0),
        None => 0,
    };
    let entries_since_last_seal = last_seq_no.saturating_sub(sealed_u64);

    Ok(LedgerHeadState {
        last_seq_no,
        last_entry_hash,
        entries_since_last_seal,
        last_seal_at_ms: now_unix_ms,
    })
}

/// Appends one event to `print_ledger` inside an active `BEGIN IMMEDIATE` transaction.
pub(crate) fn append_entry_in_tx(
    tx: &Transaction<'_>,
    head: &mut LedgerHeadState,
    input: LedgerEventInput,
    now_unix_ms: i64,
    attach_seal: bool,
    signing_key: &CompositeSigningKey,
) -> Result<LedgerEntry, EdgeError> {
    let seq_no = head
        .last_seq_no
        .checked_add(1)
        .ok_or_else(|| EdgeError::Storage("print_ledger seq_no overflow".to_owned()))?;
    let seq_i64 = i64::try_from(seq_no)
        .map_err(|_| EdgeError::Storage("print_ledger seq_no exceeds SQLite i64".to_owned()))?;

    let idempotency_key = match input.event_type.as_str() {
        "PRINT_DISPATCHED" | "PRINT_COMPLETED" | LABEL_REPRINTED_EVENT_TYPE => {
            match input.payload.get("idempotency_key") {
                Some(CborValue::Text(key)) if !key.trim().is_empty() => Some(key.clone()),
                _ => None,
            }
        }
        _ => None,
    };

    let prev_entry_hash = head.last_entry_hash;
    let payload_cbor = encode_deterministic_cbor(&CborValue::Map(input.payload));
    let entry_hash = compute_audit_entry_hash(seq_no, &prev_entry_hash, &payload_cbor);
    let occurred_at = format_unix_ms_rfc3339(now_unix_ms);

    let seal = if attach_seal {
        let seal_msg = build_seal_message(seq_no, &entry_hash);
        let signature = signing_key.sign(Domain::AuditSeal, seal_msg)?;
        let verifying_key = signing_key.verifying_key();
        Some(LedgerSeal {
            suite_id: signing_key.suite(),
            signature,
            verifying_key,
        })
    } else {
        None
    };

    let (seal_suite_id, seal_sig_bytes, seal_vk_bytes) = match &seal {
        Some(s) => (
            Some(i64::from(s.suite_id.as_byte())),
            Some(s.signature.to_bytes()),
            Some(s.verifying_key.to_bytes()),
        ),
        None => (None, None, None),
    };

    tx.execute(
        "INSERT INTO print_ledger (
            seq_no,
            event_id,
            event_type,
            occurred_at,
            job_id,
            actor_id,
            idempotency_key,
            payload_cbor,
            prev_entry_hash,
            entry_hash,
            seal_suite_id,
            seal_signature,
            seal_verifying_key
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            seq_i64,
            input.event_id,
            input.event_type,
            occurred_at,
            input.job_id,
            input.actor_id,
            idempotency_key,
            payload_cbor,
            prev_entry_hash.as_bytes().as_slice(),
            entry_hash.as_bytes().as_slice(),
            seal_suite_id,
            seal_sig_bytes,
            seal_vk_bytes,
        ],
    )
    .map_err(|err| EdgeError::Storage(format!("failed to insert print_ledger row: {err}")))?;

    head.last_seq_no = seq_no;
    head.last_entry_hash = entry_hash;
    if seal.is_some() {
        head.entries_since_last_seal = 0;
        head.last_seal_at_ms = now_unix_ms;
    } else {
        head.entries_since_last_seal = head.entries_since_last_seal.saturating_add(1);
    }

    Ok(LedgerEntry {
        seq_no,
        event_id: input.event_id,
        event_type: input.event_type,
        occurred_at,
        job_id: input.job_id,
        actor_id: input.actor_id,
        payload_cbor,
        prev_entry_hash,
        entry_hash,
        seal,
    })
}

/// Appends a sealed `PERIODIC_PQC_SEAL` checkpoint entry inside an active transaction.
pub(crate) fn append_seal_checkpoint_in_tx(
    tx: &Transaction<'_>,
    head: &mut LedgerHeadState,
    reason: SealReason,
    now_unix_ms: i64,
    signing_key: &CompositeSigningKey,
) -> Result<LedgerEntry, EdgeError> {
    let next_seq = head.last_seq_no.saturating_add(1);
    let mut payload = BTreeMap::new();
    payload.insert(
        "entries_covered".to_owned(),
        CborValue::Unsigned(head.entries_since_last_seal.saturating_add(1)),
    );
    payload.insert(
        "reason".to_owned(),
        CborValue::Text(reason.as_str().to_owned()),
    );
    payload.insert(
        "sealed_at_unix_ms".to_owned(),
        CborValue::Integer(now_unix_ms),
    );
    payload.insert("sealed_seq_no".to_owned(), CborValue::Unsigned(next_seq));

    let input = LedgerEventInput {
        event_id: format!("seal-{next_seq}-{now_unix_ms}"),
        event_type: SEAL_CHECKPOINT_EVENT_TYPE.to_owned(),
        job_id: None,
        actor_id: SYSTEM_SEAL_ACTOR.to_owned(),
        payload,
    };

    append_entry_in_tx(tx, head, input, now_unix_ms, true, signing_key)
}

/// Reads a bounded range of `print_ledger` entries starting from `from_seq`.
pub(crate) fn read_entries_from_conn(
    conn: &Connection,
    from_seq: u64,
    limit: usize,
) -> Result<Vec<LedgerEntry>, EdgeError> {
    let from_i64 = i64::try_from(from_seq).unwrap_or(i64::MAX);
    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);

    let mut stmt = conn
        .prepare(
            "SELECT
                seq_no,
                event_id,
                event_type,
                occurred_at,
                job_id,
                actor_id,
                payload_cbor,
                prev_entry_hash,
                entry_hash,
                seal_suite_id,
                seal_signature,
                seal_verifying_key
             FROM print_ledger
             WHERE seq_no >= ?1
             ORDER BY seq_no ASC
             LIMIT ?2",
        )
        .map_err(|err| EdgeError::Storage(format!("failed to prepare ledger query: {err}")))?;

    let rows = stmt
        .query_map(params![from_i64, limit_i64], parse_ledger_row)
        .map_err(|err| EdgeError::Storage(format!("failed to query print_ledger: {err}")))?;

    let mut out = Vec::new();
    for row_res in rows {
        let raw = row_res.map_err(|err| {
            EdgeError::Storage(format!("failed to decode print_ledger row: {err}"))
        })?;
        out.push(raw.into_entry()?);
    }
    Ok(out)
}

/// Verifies complete `SHA-512` chain continuity and all composite PQC seals in `print_ledger`.
pub(crate) fn verify_ledger_from_conn(
    conn: &Connection,
    expected_verifying_key: Option<&CompositeVerifyingKey>,
) -> Result<LedgerVerificationReport, EdgeError> {
    let mut stmt = conn
        .prepare(
            "SELECT
                seq_no,
                event_id,
                event_type,
                occurred_at,
                job_id,
                actor_id,
                payload_cbor,
                prev_entry_hash,
                entry_hash,
                seal_suite_id,
                seal_signature,
                seal_verifying_key
             FROM print_ledger
             ORDER BY seq_no ASC",
        )
        .map_err(|err| EdgeError::Storage(format!("failed to prepare verify query: {err}")))?;

    let rows = stmt
        .query_map([], parse_ledger_row)
        .map_err(|err| EdgeError::Storage(format!("failed to scan print_ledger: {err}")))?;

    let mut parsed_rows = Vec::new();
    for row_res in rows {
        let raw = row_res.map_err(|err| {
            EdgeError::Storage(format!("failed to decode print_ledger row: {err}"))
        })?;
        parsed_rows.push(raw.into_entry()?);
    }

    if parsed_rows.is_empty() {
        return Ok(LedgerVerificationReport {
            total_entries: 0,
            sealed_entries: 0,
            last_seq_no: 0,
            last_entry_hash: AuditHash::GENESIS,
            last_sealed_seq_no: None,
        });
    }

    let chain_entries: Vec<AuditChainEntry<'_>> = parsed_rows
        .iter()
        .map(|entry| AuditChainEntry {
            seq_no: entry.seq_no,
            prev_hash: entry.prev_entry_hash,
            payload: &entry.payload_cbor,
            entry_hash: entry.entry_hash,
        })
        .collect();

    verify_audit_chain(&AuditHash::GENESIS, 1, &chain_entries).map_err(|err| match err {
        zetik_crypto::CryptoError::AuditChainBroken { seq_no } => {
            EdgeError::LedgerIntegrityViolation {
                seq_no,
                reason: "SHA-512 audit chain continuity or digest check failed".to_owned(),
            }
        }
        other => EdgeError::Crypto(other),
    })?;

    let (sealed_entries, last_sealed_seq_no) =
        verify_entry_seals(&parsed_rows, expected_verifying_key)?;

    let Some(last) = parsed_rows.last() else {
        return Ok(LedgerVerificationReport {
            total_entries: 0,
            sealed_entries: 0,
            last_seq_no: 0,
            last_entry_hash: AuditHash::GENESIS,
            last_sealed_seq_no: None,
        });
    };

    Ok(LedgerVerificationReport {
        total_entries: u64::try_from(parsed_rows.len()).unwrap_or(u64::MAX),
        sealed_entries,
        last_seq_no: last.seq_no,
        last_entry_hash: last.entry_hash,
        last_sealed_seq_no,
    })
}

/// Verifies the `print_ledger` chain and seals of a database file opened read-only.
///
/// Used to check a database copy, such as a restored DR snapshot, before it goes live.
///
/// # Errors
///
/// Returns [`EdgeError::Storage`] when the file cannot be opened or read, and
/// [`EdgeError::LedgerIntegrityViolation`] or [`EdgeError::Crypto`] when the chain or
/// a seal does not verify.
pub fn verify_ledger_file(
    path: &std::path::Path,
    expected_verifying_key: Option<&CompositeVerifyingKey>,
) -> Result<LedgerVerificationReport, EdgeError> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| EdgeError::Storage(format!("failed to open ledger database: {err}")))?;
    verify_ledger_from_conn(&conn, expected_verifying_key)
}

fn verify_entry_seals(
    entries: &[LedgerEntry],
    expected_verifying_key: Option<&CompositeVerifyingKey>,
) -> Result<(u64, Option<u64>), EdgeError> {
    let mut sealed_entries = 0_u64;
    let mut last_sealed_seq_no = None;

    for entry in entries {
        if let Some(seal) = &entry.seal {
            if seal.suite_id != SuiteId::Ed25519MlDsa65 {
                return Err(EdgeError::LedgerIntegrityViolation {
                    seq_no: entry.seq_no,
                    reason: format!("unexpected seal suite {}", seal.suite_id),
                });
            }
            if let Some(expected_vk) = expected_verifying_key
                && &seal.verifying_key != expected_vk
            {
                return Err(EdgeError::LedgerIntegrityViolation {
                    seq_no: entry.seq_no,
                    reason: "seal verifying key does not match expected edge key".to_owned(),
                });
            }

            let seal_msg = build_seal_message(entry.seq_no, &entry.entry_hash);
            seal.verifying_key
                .verify(Domain::AuditSeal, seal_msg, &seal.signature)
                .map_err(|_| EdgeError::LedgerIntegrityViolation {
                    seq_no: entry.seq_no,
                    reason: "composite Ed25519+ML-DSA-65 seal verification failed".to_owned(),
                })?;

            sealed_entries = sealed_entries.saturating_add(1);
            last_sealed_seq_no = Some(entry.seq_no);
        }
    }

    Ok((sealed_entries, last_sealed_seq_no))
}

struct RawLedgerRow {
    seq_no: i64,
    event_id: String,
    event_type: String,
    occurred_at: String,
    job_id: Option<String>,
    actor_id: String,
    payload_cbor: Vec<u8>,
    prev_entry_hash: Vec<u8>,
    entry_hash: Vec<u8>,
    seal_suite_id: Option<i64>,
    seal_signature: Option<Vec<u8>>,
    seal_verifying_key: Option<Vec<u8>>,
}

impl RawLedgerRow {
    fn into_entry(self) -> Result<LedgerEntry, EdgeError> {
        let seq_no =
            u64::try_from(self.seq_no).map_err(|_| EdgeError::LedgerIntegrityViolation {
                seq_no: 0,
                reason: format!("negative seq_no {}", self.seq_no),
            })?;
        let prev_entry_hash = parse_audit_hash(&self.prev_entry_hash, seq_no, "prev_entry_hash")?;
        let entry_hash = parse_audit_hash(&self.entry_hash, seq_no, "entry_hash")?;

        let seal = match (
            self.seal_suite_id,
            self.seal_signature,
            self.seal_verifying_key,
        ) {
            (None, None, None) => None,
            (Some(suite_i64), Some(sig_bytes), Some(vk_bytes)) => {
                let suite_byte =
                    u8::try_from(suite_i64).map_err(|_| EdgeError::LedgerIntegrityViolation {
                        seq_no,
                        reason: format!("invalid seal_suite_id {suite_i64}"),
                    })?;
                let suite_id = SuiteId::from_byte(suite_byte).map_err(|_| {
                    EdgeError::LedgerIntegrityViolation {
                        seq_no,
                        reason: format!("unknown seal_suite_id 0x{suite_byte:02x}"),
                    }
                })?;
                let signature = CompositeSignature::from_bytes(&sig_bytes).map_err(|err| {
                    EdgeError::LedgerIntegrityViolation {
                        seq_no,
                        reason: format!("malformed seal_signature: {err}"),
                    }
                })?;
                let verifying_key =
                    CompositeVerifyingKey::from_bytes(&vk_bytes).map_err(|err| {
                        EdgeError::LedgerIntegrityViolation {
                            seq_no,
                            reason: format!("malformed seal_verifying_key: {err}"),
                        }
                    })?;
                Some(LedgerSeal {
                    suite_id,
                    signature,
                    verifying_key,
                })
            }
            _ => {
                return Err(EdgeError::LedgerIntegrityViolation {
                    seq_no,
                    reason: "partially populated seal columns detected".to_owned(),
                });
            }
        };

        Ok(LedgerEntry {
            seq_no,
            event_id: self.event_id,
            event_type: self.event_type,
            occurred_at: self.occurred_at,
            job_id: self.job_id,
            actor_id: self.actor_id,
            payload_cbor: self.payload_cbor,
            prev_entry_hash,
            entry_hash,
            seal,
        })
    }
}

fn parse_ledger_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawLedgerRow> {
    Ok(RawLedgerRow {
        seq_no: row.get(0)?,
        event_id: row.get(1)?,
        event_type: row.get(2)?,
        occurred_at: row.get(3)?,
        job_id: row.get(4)?,
        actor_id: row.get(5)?,
        payload_cbor: row.get(6)?,
        prev_entry_hash: row.get(7)?,
        entry_hash: row.get(8)?,
        seal_suite_id: row.get(9)?,
        seal_signature: row.get(10)?,
        seal_verifying_key: row.get(11)?,
    })
}

fn parse_audit_hash(bytes: &[u8], seq_no: u64, field: &str) -> Result<AuditHash, EdgeError> {
    let arr: [u8; AUDIT_HASH_LEN] =
        bytes
            .try_into()
            .map_err(|_| EdgeError::LedgerIntegrityViolation {
                seq_no,
                reason: format!(
                    "invalid {field} length: expected {AUDIT_HASH_LEN} bytes, got {}",
                    bytes.len()
                ),
            })?;
    Ok(AuditHash::from_bytes(arr))
}
