//! Bounded Zstd `Ledger Segment` ingestion, `SHA-512` + PQC seal verification, and SIEM hook.

// Rust guideline compliant 2026-10-09

use std::io::{Cursor, Read as _};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use ruzstd::decoding::{FrameDecoder, StreamingDecoder};
use ruzstd::encoding::{CompressionLevel, compress_to_vec};
use serde::{Deserialize, Serialize};
use zetik_crypto::{
    AUDIT_HASH_LEN, AuditChainEntry, AuditHash, CompositeSignature, CompositeVerifyingKey, Domain,
    SuiteId, compute_sha256, verify_audit_chain,
};

use crate::error::HubError;
use crate::inspection::{IndexedLedgerEntry, index_print_entry_in_tx};
use crate::migrations::now_rfc3339;
use crate::outbox::{OutboxArtifactKind, OutboxInsertParams, enqueue_outbox_in_tx};
use crate::store::{HubStore, encode_hex, generate_id, map_pg_err};

/// Maximum accepted compressed Zstd `Ledger Segment` payload size in bytes (4 MiB).
pub const MAX_LEDGER_SEGMENT_COMPRESSED_BYTES: usize = 4 * 1024 * 1024;

/// Maximum accepted decompressed `Ledger Segment` payload size in bytes (16 MiB).
///
/// Checked against the Zstd frame header and enforced incrementally during streaming decode
/// so zip bombs cannot trigger unbounded allocations.
pub const MAX_LEDGER_SEGMENT_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;

/// Advisory lock key serializing per-hub Edge `Ledger Segment` ingestion transactions.
///
/// Derived from ASCII `ZTKHELG1` (`0x5A54_4B48_454C_4731`).
const EDGE_LEDGER_ADVISORY_LOCK_KEY: i64 = 0x5A54_4B48_454C_4731;

/// Composite `Ed25519 + ML-DSA-65` seal wire DTO inside a `Ledger Segment`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeLedgerSealDto {
    /// Cryptographic suite identifier (`0x01` for `Ed25519 + ML-DSA-65`).
    pub suite_id: u8,
    /// Hex-encoded composite signature bytes.
    pub signature_hex: String,
    /// Hex-encoded composite verifying key bytes.
    pub verifying_key_hex: String,
}

/// Single `print_ledger` entry wire DTO inside a Zstd-compressed `Ledger Segment`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeLedgerEntryDto {
    /// Strictly monotonic Edge sequence number starting at `1`.
    pub seq_no: u64,
    /// Globally unique event identifier.
    pub event_id: String,
    /// Canonical event type name (e.g. `PRINT_COMPLETED`, `PERIODIC_PQC_SEAL`).
    pub event_type: String,
    /// UTC RFC 3339 timestamp when the event was recorded on Edge.
    pub occurred_at: String,
    /// Optional associated print job identifier.
    pub job_id: Option<String>,
    /// Actor or service identity recorded on the Edge entry.
    pub actor_id: String,
    /// Base64-encoded deterministic RFC 8949 CBOR payload hashed into `entry_hash`.
    pub payload_cbor_b64: String,
    /// 128-char lowercase hex `SHA-512` hash of the preceding entry (or genesis zeros).
    pub prev_entry_hash_hex: String,
    /// 128-char lowercase hex `SHA-512` hash of `seq_no || prev_entry_hash || payload_cbor`.
    pub entry_hash_hex: String,
    /// Optional composite `Ed25519 + ML-DSA-65` seal anchoring the chain at this entry.
    pub seal: Option<EdgeLedgerSealDto>,
}

/// Contiguous batch of Edge `print_ledger` entries serialized inside a Zstd `Ledger Segment`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerSegmentPayload {
    /// Originating Edge node identifier.
    pub edge_node_id: String,
    /// Contiguous sequence of append-only ledger entries.
    pub entries: Vec<EdgeLedgerEntryDto>,
}

/// Result returned after verifying and persisting an ingested `Ledger Segment`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestLedgerSegmentResult {
    /// Unique segment identifier stored in `edge_ledger_segments`.
    pub segment_id: String,
    /// Originating Edge node identifier.
    pub edge_node_id: String,
    /// First sequence number in the segment.
    pub first_seq_no: u64,
    /// Last sequence number in the segment.
    pub last_seq_no: u64,
    /// Number of entries in the segment.
    pub entry_count: u64,
    /// Number of verified composite PQC seals in the segment.
    pub sealed_count: u64,
    /// Destination S3 WORM object key queued in `s3_archive_outbox`.
    pub s3_object_key: String,
    /// `true` when this exact segment was already ingested previously (idempotent replay).
    pub already_ingested: bool,
}

/// Stored consolidated Edge `print_ledger` entry returned by REST inspection endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeLedgerEntryRecord {
    /// Originating Edge node identifier.
    pub edge_node_id: String,
    /// Monotonic sequence number on the originating Edge node.
    pub seq_no: u64,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Owning site identifier.
    pub site_id: String,
    /// Optional owning production line identifier.
    pub line_id: Option<String>,
    /// Parent segment identifier.
    pub segment_id: String,
    /// Globally unique event identifier.
    pub event_id: String,
    /// Canonical event type name.
    pub event_type: String,
    /// UTC RFC 3339 timestamp when the event occurred on Edge.
    pub occurred_at: String,
    /// Optional associated print job identifier.
    pub job_id: Option<String>,
    /// Actor or service identity.
    pub actor_id: String,
    /// Base64-encoded CBOR payload.
    pub payload_cbor_b64: String,
    /// Hex-encoded 64-byte `prev_entry_hash`.
    pub prev_entry_hash_hex: String,
    /// Hex-encoded 64-byte `entry_hash`.
    pub entry_hash_hex: String,
    /// Optional seal suite identifier if this entry carries a composite PQC seal.
    pub seal_suite_id: Option<u8>,
    /// Whether this entry carries a verified composite PQC seal.
    pub has_seal: bool,
    /// UTC RFC 3339 timestamp when the Hub ingested this entry.
    pub ingested_at: String,
}

/// Stored `Ledger Segment` metadata joined with its S3 WORM outbox archival status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeLedgerSegmentRecord {
    /// Unique segment identifier.
    pub id: String,
    /// Originating Edge node identifier.
    pub edge_node_id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Owning site identifier.
    pub site_id: String,
    /// Optional owning production line identifier.
    pub line_id: Option<String>,
    /// First sequence number in the segment.
    pub first_seq_no: u64,
    /// Last sequence number in the segment.
    pub last_seq_no: u64,
    /// Number of entries in the segment.
    pub entry_count: u64,
    /// Number of verified PQC seals in the segment.
    pub sealed_count: u64,
    /// Lowercase hex `SHA-256` digest of the Zstd-compressed segment bytes.
    pub segment_sha256_hex: String,
    /// Compressed Zstd byte length.
    pub compressed_bytes_len: u64,
    /// Decompressed JSON payload byte length.
    pub decompressed_bytes_len: u64,
    /// S3 WORM object key in `s3_archive_outbox`.
    pub s3_object_key: String,
    /// Outbox archival status (`PENDING`, `ARCHIVED`, `FAILED`).
    pub outbox_status: Option<String>,
    /// Active S3 Object Lock mode once archived.
    pub retention_mode: Option<String>,
    /// Active RFC 3339 retention expiry timestamp once archived.
    pub retain_until: Option<String>,
    /// UTC RFC 3339 ingestion timestamp.
    pub ingested_at: String,
}

/// Cryptographic verification report for an Edge node's consolidated ledger chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeLedgerVerificationReport {
    /// Verified Edge node identifier.
    pub edge_node_id: String,
    /// Always `true` when returned as `Ok`; cryptographic failures return an error.
    pub valid: bool,
    /// Total number of verified entries in `edge_ledger_entries`.
    pub total_entries: u64,
    /// Total number of verified composite `Ed25519 + ML-DSA-65` seals.
    pub sealed_entries: u64,
    /// Sequence number of the last verified entry (`0` when empty).
    pub last_seq_no: u64,
    /// Hex-encoded 64-byte `SHA-512` hash of the last verified entry (or genesis zeros).
    pub last_entry_hash_hex: String,
    /// Sequence number of the most recent verified PQC seal, if any.
    pub last_sealed_seq_no: Option<u64>,
    /// UTC RFC 3339 timestamp when verification completed.
    pub verified_at: String,
}

/// Typed internal event emitted upon durable `Ledger Segment` ingestion for future SIEM exporters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerIngestionEvent {
    /// Unique ingested segment identifier.
    pub segment_id: String,
    /// Originating Edge node identifier.
    pub edge_node_id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Owning site identifier.
    pub site_id: String,
    /// Optional owning production line identifier.
    pub line_id: Option<String>,
    /// First sequence number in the ingested segment.
    pub first_seq_no: u64,
    /// Last sequence number in the ingested segment.
    pub last_seq_no: u64,
    /// Total entries persisted in this segment.
    pub entry_count: u64,
    /// Total verified PQC seals in this segment.
    pub sealed_count: u64,
    /// S3 WORM object key queued for archival.
    pub s3_object_key: String,
    /// Lowercase hex `SHA-256` digest of the compressed Zstd segment.
    pub segment_sha256_hex: String,
    /// UTC RFC 3339 ingestion timestamp.
    pub ingested_at: String,
}

/// Internal extension hook receiving typed [`LedgerIngestionEvent`]s for future SIEM forwarders.
pub trait LedgerIngestionHook: Send + Sync {
    /// Invoked after a verified `Ledger Segment` is durably committed to PostgreSQL 17+.
    fn on_segment_ingested(&self, event: &LedgerIngestionEvent);
}

/// Compresses `raw_bytes` into a Zstandard frame with pure-Rust `ruzstd`.
///
/// # Errors
///
/// Returns [`HubError::InvalidInput`] if `raw_bytes` is empty or exceeds
/// [`MAX_LEDGER_SEGMENT_DECOMPRESSED_BYTES`].
pub fn compress_ledger_segment_zstd(raw_bytes: &[u8]) -> Result<Vec<u8>, HubError> {
    if raw_bytes.is_empty() {
        return Err(HubError::InvalidInput(
            "ledger segment payload must not be empty".to_owned(),
        ));
    }
    if raw_bytes.len() > MAX_LEDGER_SEGMENT_DECOMPRESSED_BYTES {
        return Err(HubError::InvalidInput(format!(
            "ledger segment payload exceeds maximum size of {MAX_LEDGER_SEGMENT_DECOMPRESSED_BYTES} bytes"
        )));
    }
    Ok(compress_to_vec(raw_bytes, CompressionLevel::Fastest))
}

/// Decompresses a Zstandard frame while strictly enforcing `max_decompressed_bytes`.
///
/// Inspects the frame header content size before allocating and bounds streaming reads
/// so inputs exceeding `max_decompressed_bytes` by even 1 byte are rejected before full allocation.
///
/// # Errors
///
/// Returns [`HubError::InvalidInput`] if `compressed` is empty, malformed Zstd, or expands
/// beyond `max_decompressed_bytes`.
pub fn decompress_zstd_bounded(
    compressed: &[u8],
    max_decompressed_bytes: usize,
) -> Result<Vec<u8>, HubError> {
    if compressed.is_empty() {
        return Err(HubError::InvalidInput(
            "compressed Zstd ledger segment must not be empty".to_owned(),
        ));
    }

    // Check Zstd frame header content size before allocating any output buffer.
    let mut header_cursor = Cursor::new(compressed);
    let mut frame_decoder = FrameDecoder::new();
    frame_decoder
        .reset(&mut header_cursor)
        .map_err(|err| HubError::InvalidInput(format!("invalid Zstd frame header: {err}")))?;
    let declared_size = frame_decoder.content_size();
    let cap_u64 = u64::try_from(max_decompressed_bytes).unwrap_or(u64::MAX);
    if declared_size > cap_u64 {
        return Err(HubError::InvalidInput(format!(
            "Zstd ledger segment declared size {declared_size} exceeds maximum {max_decompressed_bytes} bytes"
        )));
    }

    // Stream-decode with a hard read cap of `max_decompressed_bytes + 1` bytes.
    let decoder = StreamingDecoder::new(Cursor::new(compressed))
        .map_err(|err| HubError::InvalidInput(format!("invalid Zstd stream: {err}")))?;
    let limit_u64 = u64::try_from(max_decompressed_bytes)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let mut limited = decoder.take(limit_u64);
    let mut out = Vec::new();
    let mut chunk = [0_u8; 8_192];

    loop {
        let read_n = limited
            .read(&mut chunk)
            .map_err(|err| HubError::InvalidInput(format!("Zstd decompression failed: {err}")))?;
        if read_n == 0 {
            break;
        }
        if out.len().saturating_add(read_n) > max_decompressed_bytes {
            return Err(HubError::InvalidInput(format!(
                "decompressed Zstd ledger segment exceeds maximum {max_decompressed_bytes} bytes"
            )));
        }
        out.extend_from_slice(&chunk[..read_n]);
    }

    Ok(out)
}

/// Builds the canonical 72-byte seal message `seq_no (u64 BE) || entry_hash (64B)`.
fn build_seal_message(seq_no: u64, entry_hash: &AuditHash) -> [u8; 8 + AUDIT_HASH_LEN] {
    let mut msg = [0_u8; 8 + AUDIT_HASH_LEN];
    msg[..8].copy_from_slice(&seq_no.to_be_bytes());
    msg[8..].copy_from_slice(entry_hash.as_bytes());
    msg
}

struct ParsedLedgerEntry {
    seq_no: u64,
    event_id: String,
    event_type: String,
    occurred_at: String,
    job_id: Option<String>,
    actor_id: String,
    payload_cbor: Vec<u8>,
    prev_entry_hash: AuditHash,
    entry_hash: AuditHash,
    seal: Option<ParsedLedgerSeal>,
}

struct ParsedLedgerSeal {
    suite_id: SuiteId,
    signature: CompositeSignature,
    verifying_key: CompositeVerifyingKey,
    signature_bytes: Vec<u8>,
    verifying_key_bytes: Vec<u8>,
}

fn parse_entry_dto(dto: EdgeLedgerEntryDto) -> Result<ParsedLedgerEntry, HubError> {
    if dto.seq_no == 0 {
        return Err(HubError::InvalidInput(
            "ledger entry seq_no must be >= 1".to_owned(),
        ));
    }
    if dto.event_id.trim().is_empty() || dto.event_type.trim().is_empty() {
        return Err(HubError::InvalidInput(
            "ledger entry event_id and event_type must not be empty".to_owned(),
        ));
    }

    let payload_cbor = BASE64_STANDARD
        .decode(dto.payload_cbor_b64.as_bytes())
        .map_err(|err| {
            HubError::InvalidInput(format!(
                "invalid base64 payload_cbor at seq_no {}: {err}",
                dto.seq_no
            ))
        })?;
    let prev_entry_hash =
        parse_hex_audit_hash(&dto.prev_entry_hash_hex, dto.seq_no, "prev_entry_hash")?;
    let entry_hash = parse_hex_audit_hash(&dto.entry_hash_hex, dto.seq_no, "entry_hash")?;

    let seal = if let Some(s) = dto.seal {
        let suite_id = SuiteId::from_byte(s.suite_id).map_err(|_| {
            HubError::InvalidInput(format!(
                "unknown seal suite_id 0x{:02x} at seq_no {}",
                s.suite_id, dto.seq_no
            ))
        })?;
        if suite_id != SuiteId::Ed25519MlDsa65 {
            return Err(HubError::InvalidInput(format!(
                "unsupported seal suite {suite_id} at seq_no {}; expected Ed25519+ML-DSA-65",
                dto.seq_no
            )));
        }
        let signature_bytes = decode_hex(&s.signature_hex).ok_or_else(|| {
            HubError::InvalidInput(format!(
                "invalid hex seal_signature at seq_no {}",
                dto.seq_no
            ))
        })?;
        let verifying_key_bytes = decode_hex(&s.verifying_key_hex).ok_or_else(|| {
            HubError::InvalidInput(format!(
                "invalid hex seal_verifying_key at seq_no {}",
                dto.seq_no
            ))
        })?;
        let signature = CompositeSignature::from_bytes(&signature_bytes).map_err(|err| {
            HubError::InvalidInput(format!(
                "malformed composite seal_signature at seq_no {}: {err}",
                dto.seq_no
            ))
        })?;
        let verifying_key =
            CompositeVerifyingKey::from_bytes(&verifying_key_bytes).map_err(|err| {
                HubError::InvalidInput(format!(
                    "malformed composite seal_verifying_key at seq_no {}: {err}",
                    dto.seq_no
                ))
            })?;
        Some(ParsedLedgerSeal {
            suite_id,
            signature,
            verifying_key,
            signature_bytes,
            verifying_key_bytes,
        })
    } else {
        None
    };

    Ok(ParsedLedgerEntry {
        seq_no: dto.seq_no,
        event_id: dto.event_id,
        event_type: dto.event_type,
        occurred_at: dto.occurred_at,
        job_id: dto.job_id,
        actor_id: dto.actor_id,
        payload_cbor,
        prev_entry_hash,
        entry_hash,
        seal,
    })
}

fn verify_parsed_seals(entries: &[ParsedLedgerEntry]) -> Result<(u64, Option<u64>), HubError> {
    let mut sealed_count = 0_u64;
    let mut last_sealed_seq = None;

    for entry in entries {
        if let Some(seal) = &entry.seal {
            let seal_msg = build_seal_message(entry.seq_no, &entry.entry_hash);
            seal.verifying_key
                .verify(Domain::AuditSeal, seal_msg, &seal.signature)
                .map_err(|_| {
                    HubError::InvalidInput(format!(
                        "composite Ed25519+ML-DSA-65 seal verification failed at seq_no {}",
                        entry.seq_no
                    ))
                })?;
            sealed_count = sealed_count.saturating_add(1);
            last_sealed_seq = Some(entry.seq_no);
        }
    }

    Ok((sealed_count, last_sealed_seq))
}

impl HubStore {
    /// Registers a typed [`LedgerIngestionHook`] invoked after each committed `Ledger Segment`.
    #[must_use]
    pub fn with_ledger_ingestion_hook(&self, hook: Arc<dyn LedgerIngestionHook>) -> Self {
        let mut cloned = self.clone();
        cloned.set_ledger_hook(Some(hook));
        cloned
    }

    /// Verifies and ingests a Zstd-compressed sealed `Ledger Segment` idempotently into PostgreSQL.
    ///
    /// Decompresses under [`MAX_LEDGER_SEGMENT_DECOMPRESSED_BYTES`], verifies `SHA-512` chain
    /// continuity and composite `Ed25519 + ML-DSA-65` seals via `zetik-crypto`, persists rows
    /// atomically alongside an `s3_archive_outbox` entry, and notifies any registered SIEM hook.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] on oversized Zstd frames, malformed payloads, chain
    /// tampering/gaps, or invalid PQC seals; [`HubError::NotFound`] if `edge_node_id` is unknown;
    /// [`HubError::Conflict`] on conflicting duplicate sequence ranges; or [`HubError::Database`].
    #[expect(
        clippy::too_many_lines,
        reason = "atomic verification, persistence, outbox enqueue, and hook dispatch stay cohesive"
    )]
    pub async fn ingest_ledger_segment(
        &self,
        edge_node_id: &str,
        compressed_zstd: &[u8],
    ) -> Result<IngestLedgerSegmentResult, HubError> {
        if compressed_zstd.is_empty() {
            return Err(HubError::InvalidInput(
                "compressed ledger segment must not be empty".to_owned(),
            ));
        }
        if compressed_zstd.len() > MAX_LEDGER_SEGMENT_COMPRESSED_BYTES {
            return Err(HubError::InvalidInput(format!(
                "compressed ledger segment exceeds maximum {MAX_LEDGER_SEGMENT_COMPRESSED_BYTES} bytes"
            )));
        }

        let compressed_owned = compressed_zstd.to_vec();
        let decompressed = tokio::task::spawn_blocking(move || {
            decompress_zstd_bounded(&compressed_owned, MAX_LEDGER_SEGMENT_DECOMPRESSED_BYTES)
        })
        .await
        .map_err(|err| HubError::Internal(format!("zstd decompression task failed: {err}")))??;
        let segment: LedgerSegmentPayload =
            serde_json::from_slice(&decompressed).map_err(|err| {
                HubError::InvalidInput(format!("invalid ledger segment JSON payload: {err}"))
            })?;

        if segment.edge_node_id != edge_node_id {
            return Err(HubError::InvalidInput(format!(
                "segment edge_node_id '{}' does not match target '{edge_node_id}'",
                segment.edge_node_id
            )));
        }
        if segment.entries.is_empty() {
            return Err(HubError::InvalidInput(
                "ledger segment must contain at least one entry".to_owned(),
            ));
        }

        let mut parsed = Vec::with_capacity(segment.entries.len());
        for dto in segment.entries {
            parsed.push(parse_entry_dto(dto)?);
        }

        let first_seq_no = parsed[0].seq_no;
        let last_seq_no = parsed[parsed.len() - 1].seq_no;
        let entry_count = u64::try_from(parsed.len()).unwrap_or(u64::MAX);

        // Verify all composite Ed25519 + ML-DSA-65 seals before acquiring DB locks.
        let (sealed_count, last_sealed_seq) = verify_parsed_seals(&parsed)?;
        if sealed_count == 0 || last_sealed_seq != Some(last_seq_no) {
            return Err(HubError::InvalidInput(
                "ledger segment must be anchored by a valid Ed25519+ML-DSA-65 seal on its final entry"
                    .to_owned(),
            ));
        }

        let segment_sha256 = compute_sha256(compressed_zstd);
        let segment_sha256_hex = encode_hex(&segment_sha256);

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin ledger segment tx: {err}")))?;

        tx.execute(
            "SELECT pg_advisory_xact_lock($1)",
            &[&EDGE_LEDGER_ADVISORY_LOCK_KEY],
        )
        .await
        .map_err(map_pg_err)?;

        let node_row = tx
            .query_opt(
                "SELECT tenant_id, site_id, line_id FROM edge_nodes WHERE id = $1",
                &[&edge_node_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("edge node not found: {edge_node_id}")))?;
        let tenant_id: String = node_row.get(0);
        let site_id: String = node_row.get(1);
        let line_id: Option<String> = node_row.get(2);

        let first_seq_i64 = i64::try_from(first_seq_no)
            .map_err(|_| HubError::InvalidInput("first_seq_no exceeds i64".to_owned()))?;
        let last_seq_i64 = i64::try_from(last_seq_no)
            .map_err(|_| HubError::InvalidInput("last_seq_no exceeds i64".to_owned()))?;

        // Idempotent replay detection on (edge_node_id, first_seq_no, last_seq_no).
        let existing_seg = tx
            .query_opt(
                "SELECT id, segment_sha256, entry_count, sealed_count, s3_object_key
                 FROM edge_ledger_segments
                 WHERE edge_node_id = $1 AND first_seq_no = $2 AND last_seq_no = $3",
                &[&edge_node_id, &first_seq_i64, &last_seq_i64],
            )
            .await
            .map_err(map_pg_err)?;

        if let Some(row) = existing_seg {
            let existing_id: String = row.get(0);
            let existing_sha: Vec<u8> = row.get(1);
            let existing_entries: i64 = row.get(2);
            let existing_seals: i64 = row.get(3);
            let existing_key: String = row.get(4);
            if existing_sha.as_slice() == segment_sha256.as_slice() {
                tx.commit().await.map_err(|err| {
                    HubError::Database(format!("commit idempotent segment check: {err}"))
                })?;
                return Ok(IngestLedgerSegmentResult {
                    segment_id: existing_id,
                    edge_node_id: edge_node_id.to_owned(),
                    first_seq_no,
                    last_seq_no,
                    entry_count: u64::try_from(existing_entries).unwrap_or(0),
                    sealed_count: u64::try_from(existing_seals).unwrap_or(0),
                    s3_object_key: existing_key,
                    already_ingested: true,
                });
            }
            return Err(HubError::Conflict(format!(
                "conflicting ledger segment digest for edge '{edge_node_id}' seq {first_seq_no}..={last_seq_no}"
            )));
        }

        // Resolve existing chain tip for this Edge node and verify SHA-512 chain continuity.
        let tip_row = tx
            .query_opt(
                "SELECT seq_no, entry_hash
                 FROM edge_ledger_entries
                 WHERE edge_node_id = $1
                 ORDER BY seq_no DESC
                 LIMIT 1",
                &[&edge_node_id],
            )
            .await
            .map_err(map_pg_err)?;

        let (expected_start_seq, expected_prev_hash) = if let Some(row) = tip_row {
            let prev_seq_i64: i64 = row.get(0);
            let prev_seq = u64::try_from(prev_seq_i64).map_err(|_| {
                HubError::Internal("negative seq_no in edge_ledger_entries".to_owned())
            })?;
            let next_seq = prev_seq
                .checked_add(1)
                .ok_or_else(|| HubError::Internal("edge ledger seq_no overflow".to_owned()))?;
            let hash_vec: Vec<u8> = row.get(1);
            let hash_arr: [u8; AUDIT_HASH_LEN] = hash_vec.try_into().map_err(|_| {
                HubError::Internal("invalid entry_hash length in edge_ledger_entries".to_owned())
            })?;
            (next_seq, AuditHash::from_bytes(hash_arr))
        } else {
            (1_u64, AuditHash::GENESIS)
        };

        let chain_entries: Vec<AuditChainEntry<'_>> = parsed
            .iter()
            .map(|e| AuditChainEntry {
                seq_no: e.seq_no,
                prev_hash: e.prev_entry_hash,
                payload: &e.payload_cbor,
                entry_hash: e.entry_hash,
            })
            .collect();

        verify_audit_chain(&expected_prev_hash, expected_start_seq, &chain_entries).map_err(
            |err| {
                HubError::InvalidInput(format!(
                    "SHA-512 ledger chain verification failed for edge '{edge_node_id}': {err}"
                ))
            },
        )?;

        let segment_id = generate_id("lseg")?;
        let now = now_rfc3339();
        let s3_object_key = format!(
            "tenants/{tenant_id}/sites/{site_id}/edges/{edge_node_id}/ledger/{first_seq_no:020}-{last_seq_no:020}-{segment_sha256_hex}.zst"
        );
        let idempotency_key =
            format!("segment:{edge_node_id}:{first_seq_no}-{last_seq_no}:{segment_sha256_hex}");
        let entry_count_i64 = i64::try_from(entry_count).unwrap_or(i64::MAX);
        let sealed_count_i64 = i64::try_from(sealed_count).unwrap_or(i64::MAX);
        let compressed_len_i64 = i64::try_from(compressed_zstd.len()).unwrap_or(i64::MAX);
        let decompressed_len_i64 = i64::try_from(decompressed.len()).unwrap_or(i64::MAX);
        let sha_slice: &[u8] = &segment_sha256;

        tx.execute(
            "INSERT INTO edge_ledger_segments (
                id, edge_node_id, tenant_id, site_id, line_id, first_seq_no, last_seq_no,
                entry_count, sealed_count, segment_sha256, compressed_bytes_len,
                decompressed_bytes_len, s3_object_key, ingested_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
            &[
                &segment_id,
                &edge_node_id,
                &tenant_id,
                &site_id,
                &line_id,
                &first_seq_i64,
                &last_seq_i64,
                &entry_count_i64,
                &sealed_count_i64,
                &sha_slice,
                &compressed_len_i64,
                &decompressed_len_i64,
                &s3_object_key,
                &now,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        for entry in &parsed {
            let seq_i64 = i64::try_from(entry.seq_no)
                .map_err(|_| HubError::InvalidInput("seq_no exceeds i64".to_owned()))?;
            let prev_slice: &[u8] = entry.prev_entry_hash.as_bytes();
            let hash_slice: &[u8] = entry.entry_hash.as_bytes();
            let (suite_id_opt, sig_opt, vk_opt) = match &entry.seal {
                Some(s) => (
                    Some(i32::from(s.suite_id.as_byte())),
                    Some(s.signature_bytes.as_slice()),
                    Some(s.verifying_key_bytes.as_slice()),
                ),
                None => (None, None, None),
            };
            tx.execute(
                "INSERT INTO edge_ledger_entries (
                    edge_node_id, seq_no, tenant_id, site_id, line_id, segment_id,
                    event_id, event_type, occurred_at, job_id, actor_id, payload_cbor,
                    prev_entry_hash, entry_hash, seal_suite_id, seal_signature,
                    seal_verifying_key, ingested_at
                 ) VALUES (
                    $1, $2, $3, $4, $5, $6,
                    $7, $8, $9, $10, $11, $12,
                    $13, $14, $15, $16, $17, $18
                 )",
                &[
                    &edge_node_id,
                    &seq_i64,
                    &tenant_id,
                    &site_id,
                    &line_id,
                    &segment_id,
                    &entry.event_id,
                    &entry.event_type,
                    &entry.occurred_at,
                    &entry.job_id,
                    &entry.actor_id,
                    &entry.payload_cbor,
                    &prev_slice,
                    &hash_slice,
                    &suite_id_opt,
                    &sig_opt,
                    &vk_opt,
                    &now,
                ],
            )
            .await
            .map_err(map_pg_err)?;
            index_print_entry_in_tx(
                &tx,
                &IndexedLedgerEntry {
                    tenant_id: &tenant_id,
                    site_id: &site_id,
                    line_id: line_id.as_deref(),
                    edge_node_id,
                    seq_no: seq_i64,
                    segment_id: &segment_id,
                    event_id: &entry.event_id,
                    event_type: &entry.event_type,
                    occurred_at: &entry.occurred_at,
                    payload_cbor: &entry.payload_cbor,
                    indexed_at: &now,
                },
            )
            .await?;
        }

        let _ = enqueue_outbox_in_tx(
            &tx,
            &OutboxInsertParams {
                idempotency_key: &idempotency_key,
                artifact_kind: OutboxArtifactKind::LedgerSegment,
                tenant_id: &tenant_id,
                site_id: Some(&site_id),
                edge_node_id: Some(edge_node_id),
                reference_id: &segment_id,
                s3_object_key: &s3_object_key,
                content_type: "application/zstd",
                payload: compressed_zstd,
            },
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit ledger segment tx: {err}")))?;

        if let Some(hook) = self.ledger_hook() {
            hook.on_segment_ingested(&LedgerIngestionEvent {
                segment_id: segment_id.clone(),
                edge_node_id: edge_node_id.to_owned(),
                tenant_id,
                site_id,
                line_id,
                first_seq_no,
                last_seq_no,
                entry_count,
                sealed_count,
                s3_object_key: s3_object_key.clone(),
                segment_sha256_hex,
                ingested_at: now,
            });
        }

        Ok(IngestLedgerSegmentResult {
            segment_id,
            edge_node_id: edge_node_id.to_owned(),
            first_seq_no,
            last_seq_no,
            entry_count,
            sealed_count,
            s3_object_key,
            already_ingested: false,
        })
    }

    /// Lists consolidated Edge `print_ledger` entries for `edge_node_id` in ascending `seq_no` order.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_edge_ledger_entries(
        &self,
        edge_node_id: &str,
        from_seq: u64,
        limit: i64,
    ) -> Result<Vec<EdgeLedgerEntryRecord>, HubError> {
        let from_i64 = i64::try_from(from_seq.max(1)).unwrap_or(i64::MAX);
        let capped = limit.clamp(1, 1_000);
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT edge_node_id, seq_no, tenant_id, site_id, line_id, segment_id,
                        event_id, event_type, occurred_at, job_id, actor_id, payload_cbor,
                        prev_entry_hash, entry_hash, seal_suite_id, seal_signature IS NOT NULL,
                        ingested_at
                 FROM edge_ledger_entries
                 WHERE edge_node_id = $1 AND seq_no >= $2
                 ORDER BY seq_no ASC
                 LIMIT $3",
                &[&edge_node_id, &from_i64, &capped],
            )
            .await
            .map_err(map_pg_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let seq_i64: i64 = row.get(1);
            let payload_cbor: Vec<u8> = row.get(11);
            let prev_bytes: Vec<u8> = row.get(12);
            let hash_bytes: Vec<u8> = row.get(13);
            let suite_opt: Option<i32> = row.get(14);
            out.push(EdgeLedgerEntryRecord {
                edge_node_id: row.get(0),
                seq_no: u64::try_from(seq_i64).unwrap_or(0),
                tenant_id: row.get(2),
                site_id: row.get(3),
                line_id: row.get(4),
                segment_id: row.get(5),
                event_id: row.get(6),
                event_type: row.get(7),
                occurred_at: row.get(8),
                job_id: row.get(9),
                actor_id: row.get(10),
                payload_cbor_b64: BASE64_STANDARD.encode(&payload_cbor),
                prev_entry_hash_hex: encode_hex(&prev_bytes),
                entry_hash_hex: encode_hex(&hash_bytes),
                seal_suite_id: suite_opt.and_then(|v| u8::try_from(v).ok()),
                has_seal: row.get(15),
                ingested_at: row.get(16),
            });
        }
        Ok(out)
    }

    /// Lists ingested `Ledger Segments` and their S3 WORM archival status for `edge_node_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_edge_ledger_segments(
        &self,
        edge_node_id: &str,
        limit: i64,
    ) -> Result<Vec<EdgeLedgerSegmentRecord>, HubError> {
        let capped = limit.clamp(1, 500);
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT s.id, s.edge_node_id, s.tenant_id, s.site_id, s.line_id,
                        s.first_seq_no, s.last_seq_no, s.entry_count, s.sealed_count,
                        s.segment_sha256, s.compressed_bytes_len, s.decompressed_bytes_len,
                        s.s3_object_key, o.status, o.retention_mode, o.retain_until, s.ingested_at
                 FROM edge_ledger_segments s
                 LEFT JOIN s3_archive_outbox o ON o.s3_object_key = s.s3_object_key
                 WHERE s.edge_node_id = $1
                 ORDER BY s.first_seq_no ASC
                 LIMIT $2",
                &[&edge_node_id, &capped],
            )
            .await
            .map_err(map_pg_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let sha_bytes: Vec<u8> = row.get(9);
            out.push(EdgeLedgerSegmentRecord {
                id: row.get(0),
                edge_node_id: row.get(1),
                tenant_id: row.get(2),
                site_id: row.get(3),
                line_id: row.get(4),
                first_seq_no: u64::try_from(row.get::<_, i64>(5)).unwrap_or(0),
                last_seq_no: u64::try_from(row.get::<_, i64>(6)).unwrap_or(0),
                entry_count: u64::try_from(row.get::<_, i64>(7)).unwrap_or(0),
                sealed_count: u64::try_from(row.get::<_, i64>(8)).unwrap_or(0),
                segment_sha256_hex: encode_hex(&sha_bytes),
                compressed_bytes_len: u64::try_from(row.get::<_, i64>(10)).unwrap_or(0),
                decompressed_bytes_len: u64::try_from(row.get::<_, i64>(11)).unwrap_or(0),
                s3_object_key: row.get(12),
                outbox_status: row.get(13),
                retention_mode: row.get(14),
                retain_until: row.get(15),
                ingested_at: row.get(16),
            });
        }
        Ok(out)
    }

    /// Cryptographically re-verifies the stored `SHA-512` chain and PQC seals for `edge_node_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Internal`] if any stored row fails `SHA-512` chain continuity or
    /// composite `Ed25519 + ML-DSA-65` seal verification, or [`HubError::Database`] on PG error.
    pub async fn verify_edge_ledger_chain(
        &self,
        edge_node_id: &str,
    ) -> Result<EdgeLedgerVerificationReport, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT seq_no, payload_cbor, prev_entry_hash, entry_hash,
                        seal_suite_id, seal_signature, seal_verifying_key
                 FROM edge_ledger_entries
                 WHERE edge_node_id = $1
                 ORDER BY seq_no ASC",
                &[&edge_node_id],
            )
            .await
            .map_err(map_pg_err)?;

        let verified_at = now_rfc3339();
        if rows.is_empty() {
            return Ok(EdgeLedgerVerificationReport {
                edge_node_id: edge_node_id.to_owned(),
                valid: true,
                total_entries: 0,
                sealed_entries: 0,
                last_seq_no: 0,
                last_entry_hash_hex: encode_hex(AuditHash::GENESIS.as_bytes()),
                last_sealed_seq_no: None,
                verified_at,
            });
        }

        let mut parsed_rows = Vec::with_capacity(rows.len());
        for row in rows {
            parsed_rows.push(parse_stored_ledger_row(&row)?);
        }

        let chain_entries: Vec<AuditChainEntry<'_>> = parsed_rows
            .iter()
            .map(|e| AuditChainEntry {
                seq_no: e.seq_no,
                prev_hash: e.prev_entry_hash,
                payload: &e.payload_cbor,
                entry_hash: e.entry_hash,
            })
            .collect();

        verify_audit_chain(&AuditHash::GENESIS, 1, &chain_entries).map_err(|err| {
            HubError::Internal(format!(
                "stored SHA-512 ledger chain integrity failure for edge '{edge_node_id}': {err}"
            ))
        })?;

        let (sealed_entries, last_sealed_seq_no) = verify_parsed_seals(&parsed_rows)
            .map_err(|err| HubError::Internal(format!("stored PQC seal failure: {err}")))?;

        let last = &parsed_rows[parsed_rows.len() - 1];
        Ok(EdgeLedgerVerificationReport {
            edge_node_id: edge_node_id.to_owned(),
            valid: true,
            total_entries: u64::try_from(parsed_rows.len()).unwrap_or(u64::MAX),
            sealed_entries,
            last_seq_no: last.seq_no,
            last_entry_hash_hex: encode_hex(last.entry_hash.as_bytes()),
            last_sealed_seq_no,
            verified_at,
        })
    }
}

fn parse_stored_ledger_row(row: &tokio_postgres::Row) -> Result<ParsedLedgerEntry, HubError> {
    let seq_i64: i64 = row.get(0);
    let seq_no = u64::try_from(seq_i64)
        .map_err(|_| HubError::Internal("negative seq_no in edge_ledger_entries".to_owned()))?;
    let payload_cbor: Vec<u8> = row.get(1);
    let prev_vec: Vec<u8> = row.get(2);
    let hash_vec: Vec<u8> = row.get(3);
    let prev_arr: [u8; AUDIT_HASH_LEN] = prev_vec
        .try_into()
        .map_err(|_| HubError::Internal("invalid prev_entry_hash length".to_owned()))?;
    let hash_arr: [u8; AUDIT_HASH_LEN] = hash_vec
        .try_into()
        .map_err(|_| HubError::Internal("invalid entry_hash length".to_owned()))?;
    let suite_opt: Option<i32> = row.get(4);
    let sig_opt: Option<Vec<u8>> = row.get(5);
    let vk_opt: Option<Vec<u8>> = row.get(6);

    let seal = match (suite_opt, sig_opt, vk_opt) {
        (None, None, None) => None,
        (Some(suite_i32), Some(sig_bytes), Some(vk_bytes)) => {
            let suite_byte = u8::try_from(suite_i32)
                .map_err(|_| HubError::Internal("invalid seal_suite_id".to_owned()))?;
            let suite_id = SuiteId::from_byte(suite_byte)
                .map_err(|_| HubError::Internal("unknown seal_suite_id".to_owned()))?;
            let signature = CompositeSignature::from_bytes(&sig_bytes).map_err(|err| {
                HubError::Internal(format!("stored seal_signature malformed: {err}"))
            })?;
            let verifying_key = CompositeVerifyingKey::from_bytes(&vk_bytes).map_err(|err| {
                HubError::Internal(format!("stored seal_verifying_key malformed: {err}"))
            })?;
            Some(ParsedLedgerSeal {
                suite_id,
                signature,
                verifying_key,
                signature_bytes: sig_bytes,
                verifying_key_bytes: vk_bytes,
            })
        }
        _ => {
            return Err(HubError::Internal(format!(
                "partially populated seal columns at seq_no {seq_no}"
            )));
        }
    };

    Ok(ParsedLedgerEntry {
        seq_no,
        event_id: String::new(),
        event_type: String::new(),
        occurred_at: String::new(),
        job_id: None,
        actor_id: String::new(),
        payload_cbor,
        prev_entry_hash: AuditHash::from_bytes(prev_arr),
        entry_hash: AuditHash::from_bytes(hash_arr),
        seal,
    })
}

fn parse_hex_audit_hash(hex: &str, seq_no: u64, field: &str) -> Result<AuditHash, HubError> {
    let bytes = decode_hex(hex)
        .ok_or_else(|| HubError::InvalidInput(format!("invalid hex {field} at seq_no {seq_no}")))?;
    let arr: [u8; AUDIT_HASH_LEN] = bytes.try_into().map_err(|_| {
        HubError::InvalidInput(format!(
            "invalid {field} length at seq_no {seq_no}: expected {AUDIT_HASH_LEN} bytes"
        ))
    })?;
    Ok(AuditHash::from_bytes(arr))
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Some(out)
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
