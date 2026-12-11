//! Sanitary Inspection / EBR index: print identifiers extracted at ledger ingestion, lot and
//! SSCC search with the exact label duplicate and the verified approval chain, and the sealed
//! `PDF/A-2b` audit dossier.
//!
//! Every answer comes from Hub-side state only (index, ledger copy, WORM outbox, commit IR,
//! signed approvals), so an inspection never waits on an offline or revoked Edge node.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::{Deserialize, Serialize};
use tokio_postgres::{GenericClient, Row, Transaction};
use zetik_compliance::{
    ComplianceReport, ReportSection, SealedComplianceReport, SignedApprovalManifest,
};
use zetik_crypto::cbor::{CborValue, DecodeLimits};
use zetik_crypto::{CompositeSignature, CompositeVerifyingKey, compute_sha256};

use crate::error::HubError;
use crate::rbac::{RbacAction, ScopeTarget, ScopeType, is_authorized};
use crate::store::{AuthenticatedPrincipal, HubStore, encode_hex, generate_id, map_pg_err};

/// Maximum number of print records a single inspection search returns.
pub const MAX_INSPECTION_RESULTS: usize = 500;

/// Longest identifier (lot, SSCC, GTIN) accepted into the index and in a search.
const MAX_IDENTIFIER_CHARS: usize = 128;

/// Characters per group when long hex strings are printed in the dossier, so lines wrap.
const HEX_GROUP_CHARS: usize = 32;

/// Duplicate taken from the archived `RENDERED_PREVIEW` the Edge uploaded at print time.
pub const DUPLICATE_SOURCE_RENDERED_PREVIEW: &str = "RENDERED_PREVIEW";

/// Duplicate rebuilt from the immutable template commit IR plus the recorded variables.
pub const DUPLICATE_SOURCE_COMMIT_IR: &str = "COMMIT_IR";

/// Sanitary Inspection search key; set exactly one of `lot` or `sscc`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct InspectionSearchQuery {
    /// Tenant whose print index is searched.
    pub tenant_id: Option<String>,
    /// GS1 AI (10) batch or lot number.
    pub lot: Option<String>,
    /// GS1 AI (00) Serial Shipping Container Code.
    pub sscc: Option<String>,
    /// `next_cursor` of the previous page; omit for the first page.
    pub cursor: Option<String>,
}

/// Exact duplicate of a printed label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelDuplicate {
    /// [`DUPLICATE_SOURCE_RENDERED_PREVIEW`] or [`DUPLICATE_SOURCE_COMMIT_IR`].
    pub source: String,
    /// MIME type of `content_b64`.
    pub content_type: String,
    /// WORM object key of the archived preview, when the source is the preview.
    pub s3_object_key: Option<String>,
    /// WORM outbox status (`PENDING`, `ARCHIVED`, `FAILED`) of the archived preview.
    pub archive_status: Option<String>,
    /// Hex SHA-256 of the decoded content.
    pub sha256_hex: String,
    /// Base64 duplicate bytes: the preview image, or the commit IR for a deterministic replay.
    pub content_b64: String,
    /// Print-time variables recorded in the ledger entry, for a deterministic replay.
    pub variables: BTreeMap<String, String>,
}

/// Position of a print record in the Edge `print_ledger` hash chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerAnchor {
    /// Ingested `Ledger Segment` holding the entry.
    pub segment_id: String,
    /// WORM object key of that segment.
    pub segment_s3_object_key: String,
    /// Hex SHA-512 hash of the previous ledger entry.
    pub prev_entry_hash_hex: String,
    /// Hex SHA-512 hash of this ledger entry.
    pub entry_hash_hex: String,
    /// Sequence number of the first PQC-sealed entry at or after this one.
    pub seal_seq_no: Option<u64>,
    /// Hex SHA-512 hash of that sealed entry.
    pub seal_entry_hash_hex: Option<String>,
}

/// One signed approval of the template commit or of a fragment it includes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifiedApproval {
    /// Approval record identifier.
    pub approval_id: String,
    /// `TEMPLATE_COMMIT` or `FRAGMENT_COMMIT`.
    pub target_kind: String,
    /// Approved template or fragment commit.
    pub commit_id: String,
    /// `APPROVED`, `REJECTED`, or `REVOKED`.
    pub decision: String,
    /// 21 CFR Part 11 signature meaning.
    pub signature_meaning: Option<String>,
    /// Approving user.
    pub approver_id: String,
    /// Role the approver acted under.
    pub approver_role: String,
    /// RFC 3339 UTC signing instant.
    pub signed_at: String,
    /// Compliance PQC Authority Key that signed the manifest.
    pub key_id: Option<String>,
    /// Base64 canonical `ApprovalManifest` bytes.
    pub manifest_b64: String,
    /// Base64 composite `Ed25519 + ML-DSA` manifest signature.
    pub manifest_signature_b64: String,
    /// Whether the manifest signature verified and the manifest names this commit.
    pub verified: bool,
}

/// One printed label found by a Sanitary Inspection search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectionRecord {
    /// Index row identifier; the key of the dossier export.
    pub entry_id: String,
    /// Owning tenant.
    pub tenant_id: String,
    /// Printing site.
    pub site_id: String,
    /// Printing line, if the Edge node is bound to one.
    pub line_id: Option<String>,
    /// Printing Edge node.
    pub edge_node_id: String,
    /// Ledger sequence number of the print event.
    pub seq_no: u64,
    /// Position of this label within the print event.
    pub label_index: u32,
    /// Ledger event identifier.
    pub event_id: String,
    /// Ledger event type, such as `PRINT_COMPLETED`.
    pub event_type: String,
    /// Edge print timestamp.
    pub occurred_at: String,
    /// GS1 AI (10) lot.
    pub lot_number: Option<String>,
    /// GS1 AI (00) SSCC.
    pub sscc: Option<String>,
    /// GS1 AI (01) GTIN.
    pub gtin: Option<String>,
    /// Immutable template commit that was printed.
    pub template_commit_id: Option<String>,
    /// WORM key of the rendered preview the Edge reported.
    pub rendered_preview_s3_key: Option<String>,
    /// Exact label duplicate, when the preview or the commit IR is on the Hub.
    pub label_duplicate: Option<LabelDuplicate>,
    /// Ledger hash chain anchor.
    pub ledger_anchor: LedgerAnchor,
    /// Approvals signed at or before the print time, oldest first.
    pub approval_chain: Vec<VerifiedApproval>,
}

/// Result of `GET /api/v1/compliance/inspection/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectionSearchResponse {
    /// Matching labels in the caller's scope, oldest print first, at most
    /// [`MAX_INSPECTION_RESULTS`] per page.
    pub records: Vec<InspectionRecord>,
    /// Cursor of the next page, or `None` on the last page.
    pub next_cursor: Option<String>,
}

/// Sealed `PDF/A-2b` audit dossier of one print record.
#[derive(Debug, Clone)]
pub struct InspectionDossier {
    /// The record the dossier documents.
    pub record: InspectionRecord,
    /// `PDF/A-2b` bytes sealed under `Domain::ComplianceReport`.
    pub sealed: SealedComplianceReport,
    /// Compliance PQC Authority Key that sealed the dossier.
    pub key_id: String,
}

/// Identifiers of one printed label.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct LabelIds {
    lot: Option<String>,
    sscc: Option<String>,
    gtin: Option<String>,
}

impl LabelIds {
    fn is_empty(&self) -> bool {
        self.lot.is_none() && self.sscc.is_none() && self.gtin.is_none()
    }

    fn or(self, base: &Self) -> Self {
        Self {
            lot: self.lot.or_else(|| base.lot.clone()),
            sscc: self.sscc.or_else(|| base.sscc.clone()),
            gtin: self.gtin.or_else(|| base.gtin.clone()),
        }
    }
}

/// Identifiers extracted from one print ledger payload.
#[derive(Debug, Default, PartialEq, Eq)]
struct PrintIdentifiers {
    template_commit_id: Option<String>,
    rendered_preview_s3_key: Option<String>,
    labels: Vec<LabelIds>,
}

/// Decodes a ledger payload with the shared bounded codec; malformed input yields `None`.
fn decode_payload(payload: &[u8]) -> Option<CborValue> {
    zetik_crypto::cbor::decode(payload, &DecodeLimits::DEFAULT).ok()
}

/// Renders a scalar as text: strings as-is, integers and booleans in decimal form.
fn scalar_text(value: &CborValue) -> Option<String> {
    match value {
        CborValue::Text(text) => Some(text.clone()),
        CborValue::Unsigned(n) => Some(n.to_string()),
        CborValue::Integer(n) => Some(n.to_string()),
        CborValue::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn identifier(value: Option<&CborValue>) -> Option<String> {
    let text = scalar_text(value?)?;
    let trimmed = text.trim();
    let valid = !trimmed.is_empty()
        && trimmed.chars().count() <= MAX_IDENTIFIER_CHARS
        && !trimmed.chars().any(char::is_control);
    valid.then(|| trimmed.to_owned())
}

fn first_identifier(maps: &[Option<&CborValue>], keys: &[&str]) -> Option<String> {
    maps.iter()
        .flatten()
        .flat_map(|map| keys.iter().map(|key| map.get(key)))
        .find_map(identifier)
}

fn gs1_label(gs1: &CborValue) -> LabelIds {
    LabelIds {
        lot: identifier(gs1.get("10")),
        sscc: identifier(gs1.get("00")),
        gtin: identifier(gs1.get("01")),
    }
}

/// Extracts the GS1 identifiers, commit, and preview key of a print payload.
///
/// `gs1` holds AI-keyed maps (`"00"`, `"01"`, `"10"`), one per label, or a single map.
/// Top-level and `variables` keys (`lot`, `lot_number`, `sscc`, `gtin`) fill gaps, and
/// each `rfid[].sscc` tag not already covered adds a label. Non-CBOR payloads yield nothing.
fn extract_print_identifiers(payload: &[u8]) -> PrintIdentifiers {
    let Some(root @ CborValue::Map(_)) = decode_payload(payload) else {
        return PrintIdentifiers::default();
    };
    let scopes = [Some(&root), root.get("variables")];
    let base = LabelIds {
        lot: first_identifier(&scopes, &["lot", "lot_number"]),
        sscc: first_identifier(&scopes, &["sscc"]),
        gtin: first_identifier(&scopes, &["gtin"]),
    };

    let mut labels: Vec<LabelIds> = match root.get("gs1") {
        Some(map @ CborValue::Map(_)) => vec![gs1_label(map).or(&base)],
        Some(CborValue::Array(items)) => items.iter().map(|g| gs1_label(g).or(&base)).collect(),
        _ => vec![base.clone()],
    };
    if let Some(CborValue::Array(tags)) = root.get("rfid") {
        for sscc in tags.iter().filter_map(|tag| identifier(tag.get("sscc"))) {
            if labels
                .iter()
                .any(|l| l.sscc.as_deref() == Some(sscc.as_str()))
            {
                continue;
            }
            if let Some(slot) = labels.iter_mut().find(|l| l.sscc.is_none()) {
                slot.sscc = Some(sscc);
            } else {
                labels.push(LabelIds {
                    sscc: Some(sscc),
                    ..base.clone()
                });
            }
        }
    }
    labels.retain(|l| !l.is_empty());

    PrintIdentifiers {
        template_commit_id: first_identifier(&[Some(&root)], &["template_commit_id", "commit_id"]),
        rendered_preview_s3_key: root
            .get("rendered_preview_s3_key")
            .and_then(scalar_text)
            .filter(|key| !key.is_empty() && !key.chars().any(char::is_control)),
        labels,
    }
}

/// Text-valued print variables recorded in the payload's `variables` map.
fn recorded_variables(payload: &[u8]) -> BTreeMap<String, String> {
    match decode_payload(payload)
        .as_ref()
        .and_then(|root| root.get("variables"))
    {
        Some(CborValue::Map(map)) => map
            .iter()
            .filter_map(|(k, v)| scalar_text(v).map(|text| (k.clone(), text)))
            .collect(),
        _ => BTreeMap::new(),
    }
}

/// Ledger entry columns the inspection index copies.
pub(crate) struct IndexedLedgerEntry<'a> {
    pub(crate) tenant_id: &'a str,
    pub(crate) site_id: &'a str,
    pub(crate) line_id: Option<&'a str>,
    pub(crate) edge_node_id: &'a str,
    pub(crate) seq_no: i64,
    pub(crate) segment_id: &'a str,
    pub(crate) event_id: &'a str,
    pub(crate) event_type: &'a str,
    pub(crate) occurred_at: &'a str,
    pub(crate) payload_cbor: &'a [u8],
    pub(crate) indexed_at: &'a str,
}

/// Edge ledger event types that record labels physically produced, and so are indexed.
///
/// - `PRINT_COMPLETED`: a finished print burst.
/// - `LABEL_REPRINTED`: a controlled reprint. It is a second physical label carrying the same
///   identifiers, so an inspector must see it next to the original print.
/// - `PRINT_PAUSED`: a burst stopped early. The Edge still seals the labels it verified before the
///   pause, and no later completion event repeats them.
///
/// `PRINT_DISPATCHED` only records intent (its completion follows), and dispatch errors, defects,
/// and printhead alerts produce no label, so none of them is indexed.
pub const INDEXED_PRINT_EVENT_TYPES: [&str; 3] =
    ["PRINT_COMPLETED", "LABEL_REPRINTED", "PRINT_PAUSED"];

/// Indexes the labels of one print ledger entry inside the ingestion transaction.
///
/// Entries whose type is not in [`INDEXED_PRINT_EVENT_TYPES`], or whose payload carries no GS1
/// identifier, add no row.
pub(crate) async fn index_print_entry_in_tx(
    tx: &Transaction<'_>,
    entry: &IndexedLedgerEntry<'_>,
) -> Result<(), HubError> {
    if !INDEXED_PRINT_EVENT_TYPES.contains(&entry.event_type) {
        return Ok(());
    }
    let ids = extract_print_identifiers(entry.payload_cbor);
    for (position, label) in ids.labels.iter().enumerate() {
        let label_index = i32::try_from(position)
            .map_err(|_| HubError::InvalidInput("too many labels in one print event".to_owned()))?;
        let id = generate_id("pii")?;
        tx.execute(
            "INSERT INTO print_inspection_index (
                id, tenant_id, site_id, line_id, edge_node_id, seq_no, label_index, segment_id,
                event_id, event_type, occurred_at, lot_number, sscc, gtin, template_commit_id,
                rendered_preview_s3_key, indexed_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17)",
            &[
                &id,
                &entry.tenant_id,
                &entry.site_id,
                &entry.line_id,
                &entry.edge_node_id,
                &entry.seq_no,
                &label_index,
                &entry.segment_id,
                &entry.event_id,
                &entry.event_type,
                &entry.occurred_at,
                &label.lot,
                &label.sscc,
                &label.gtin,
                &ids.template_commit_id,
                &ids.rendered_preview_s3_key,
                &entry.indexed_at,
            ],
        )
        .await
        .map_err(map_pg_err)?;
    }
    Ok(())
}

const RECORD_COLUMNS: &str = "
    i.id, i.tenant_id, i.site_id, i.line_id, i.edge_node_id, i.seq_no, i.label_index,
    i.event_id, i.event_type, i.occurred_at, i.lot_number, i.sscc, i.gtin,
    i.template_commit_id, i.rendered_preview_s3_key, i.segment_id, s.s3_object_key,
    e.prev_entry_hash, e.entry_hash, e.payload_cbor
  FROM print_inspection_index i
  JOIN edge_ledger_entries e ON e.edge_node_id = i.edge_node_id AND e.seq_no = i.seq_no
  JOIN edge_ledger_segments s ON s.id = i.segment_id";

const SEARCH_ORDER: &str = " ORDER BY i.occurred_at, i.edge_node_id, i.seq_no, i.label_index";

/// Index row plus the ledger columns needed to complete an [`InspectionRecord`].
struct IndexRow {
    record: InspectionRecord,
    payload_cbor: Vec<u8>,
}

impl IndexRow {
    fn from_row(row: &Row) -> Self {
        let seq_no: i64 = row.get(5);
        let label_index: i32 = row.get(6);
        let prev: Vec<u8> = row.get(17);
        let hash: Vec<u8> = row.get(18);
        Self {
            record: InspectionRecord {
                entry_id: row.get(0),
                tenant_id: row.get(1),
                site_id: row.get(2),
                line_id: row.get(3),
                edge_node_id: row.get(4),
                seq_no: u64::try_from(seq_no).unwrap_or_default(),
                label_index: u32::try_from(label_index).unwrap_or_default(),
                event_id: row.get(7),
                event_type: row.get(8),
                occurred_at: row.get(9),
                lot_number: row.get(10),
                sscc: row.get(11),
                gtin: row.get(12),
                template_commit_id: row.get(13),
                rendered_preview_s3_key: row.get(14),
                label_duplicate: None,
                ledger_anchor: LedgerAnchor {
                    segment_id: row.get(15),
                    segment_s3_object_key: row.get(16),
                    prev_entry_hash_hex: encode_hex(&prev),
                    entry_hash_hex: encode_hex(&hash),
                    seal_seq_no: None,
                    seal_entry_hash_hex: None,
                },
                approval_chain: Vec::new(),
            },
            payload_cbor: row.get(19),
        }
    }

    fn scope(&self) -> ScopeTarget {
        let r = &self.record;
        match &r.line_id {
            Some(line) => ScopeTarget::line(&r.tenant_id, &r.site_id, line),
            None => ScopeTarget::site(&r.tenant_id, &r.site_id),
        }
    }
}

fn require_inspection_role(principal: &AuthenticatedPrincipal) -> Result<(), HubError> {
    if principal
        .assignments
        .iter()
        .any(|(role, _, _)| role.permits(RbacAction::ReadAuditLedger))
    {
        Ok(())
    } else {
        Err(forbidden(principal))
    }
}

fn forbidden(principal: &AuthenticatedPrincipal) -> HubError {
    HubError::Forbidden(format!(
        "principal `{}` lacks permission `ReadAuditLedger` on the requested print records",
        principal.username
    ))
}

fn search_value(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|v| !v.is_empty())
}

fn optional_base64(bytes: Option<Vec<u8>>) -> String {
    bytes.map(|b| BASE64_STANDARD.encode(b)).unwrap_or_default()
}

fn verify_approval(
    commit_id: &str,
    manifest: Option<&[u8]>,
    signature: Option<&[u8]>,
    verifying_key: Option<&[u8]>,
) -> bool {
    let (Some(manifest), Some(signature), Some(key)) = (manifest, signature, verifying_key) else {
        return false;
    };
    let Ok(signature) = CompositeSignature::from_bytes(signature) else {
        return false;
    };
    let Ok(key) = CompositeVerifyingKey::from_bytes(key) else {
        return false;
    };
    SignedApprovalManifest::from_parts(manifest.to_vec(), signature)
        .verify(&key)
        .is_ok_and(|m| m.commit_id == commit_id)
}

impl HubStore {
    /// Searches the Sanitary Inspection index by lot or SSCC within the caller's scope.
    ///
    /// Answers from Hub state only, so it does not depend on the printing Edge node. Returns
    /// at most [`MAX_INSPECTION_RESULTS`] in-scope records per page; pass the returned
    /// `next_cursor` as `cursor` to read the next page.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] unless `tenant_id` and exactly one of `lot` or
    /// `sscc` are set, or when `cursor` names no record of the tenant,
    /// [`HubError::Forbidden`] when the principal holds no role allowed to read the audit
    /// ledger, no grant inside the tenant, or no scope covering any match, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn search_print_inspection(
        &self,
        principal: &AuthenticatedPrincipal,
        query: &InspectionSearchQuery,
    ) -> Result<InspectionSearchResponse, HubError> {
        let SearchParams {
            tenant_id,
            column,
            value,
            cursor,
        } = SearchParams::parse(query)?;
        require_inspection_role(principal)?;
        let scopes = AuditScopes::of(principal);

        let client = self.get_client().await?;
        // Checked before any lookup, so the answer is the same whether or not the lot exists.
        if !scopes.reaches_tenant(&**client, tenant_id).await? {
            return Err(forbidden(principal));
        }
        if let Some(cursor) = cursor {
            let known = client
                .query_opt(
                    "SELECT 1 FROM print_inspection_index WHERE id = $1 AND tenant_id = $2",
                    &[&cursor, &tenant_id],
                )
                .await
                .map_err(map_pg_err)?;
            if known.is_none() {
                return Err(HubError::InvalidInput("unknown search cursor".to_owned()));
            }
        }

        // The scope filter runs in SQL before the LIMIT, so out-of-scope matches cannot fill
        // the page. One extra row tells whether another page follows.
        let sql = format!(
            "SELECT {RECORD_COLUMNS}
             WHERE i.tenant_id = $1 AND i.{column} = $2
               AND ($3 OR i.tenant_id = ANY($4) OR i.site_id = ANY($5) OR i.line_id = ANY($6))
               AND ($7::TEXT IS NULL
                    OR (i.occurred_at, i.edge_node_id, i.seq_no, i.label_index) >
                       (SELECT c.occurred_at, c.edge_node_id, c.seq_no, c.label_index
                        FROM print_inspection_index c WHERE c.id = $7))
             {SEARCH_ORDER} LIMIT {}",
            MAX_INSPECTION_RESULTS + 1
        );
        let mut rows = client
            .query(
                &sql,
                &[
                    &tenant_id,
                    &value,
                    &scopes.global,
                    &scopes.tenants,
                    &scopes.sites,
                    &scopes.lines,
                    &cursor,
                ],
            )
            .await
            .map_err(map_pg_err)?;
        let next_cursor = if rows.len() > MAX_INSPECTION_RESULTS {
            rows.truncate(MAX_INSPECTION_RESULTS);
            rows.last().map(|row| row.get::<_, String>(0))
        } else {
            None
        };
        // Defense in depth: the SQL filter above mirrors `scope_covers`.
        let visible: Vec<IndexRow> = rows
            .iter()
            .map(IndexRow::from_row)
            .filter(|r| {
                is_authorized(
                    &principal.assignments,
                    RbacAction::ReadAuditLedger,
                    &r.scope(),
                )
            })
            .collect();
        // Matches exist in the tenant but all lie outside the caller's sites and lines.
        if visible.is_empty() && cursor.is_none() {
            let any_match = client
                .query_one(
                    &format!(
                        "SELECT EXISTS (SELECT 1 FROM print_inspection_index i
                         WHERE i.tenant_id = $1 AND i.{column} = $2)"
                    ),
                    &[&tenant_id, &value],
                )
                .await
                .map_err(map_pg_err)?
                .get::<_, bool>(0);
            if any_match {
                return Err(forbidden(principal));
            }
        }

        let mut records = Vec::with_capacity(visible.len());
        for row in visible {
            records.push(self.complete_record(&**client, row).await?);
        }
        Ok(InspectionSearchResponse {
            records,
            next_cursor,
        })
    }

    /// Builds the sealed `PDF/A-2b` audit dossier of one indexed print record.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] for an unknown `entry_id`, [`HubError::Forbidden`]
    /// when the principal may not read the record's audit ledger, [`HubError::Internal`]
    /// when composing or sealing the report fails, or [`HubError::Database`] on
    /// PostgreSQL failure.
    pub async fn inspection_dossier(
        &self,
        principal: &AuthenticatedPrincipal,
        entry_id: &str,
    ) -> Result<InspectionDossier, HubError> {
        require_inspection_role(principal)?;
        let client = self.get_client().await?;
        let sql = format!("SELECT {RECORD_COLUMNS} WHERE i.id = $1");
        let row = client
            .query_opt(&sql, &[&entry_id])
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("print record `{entry_id}` not found")))?;
        let row = IndexRow::from_row(&row);
        if !is_authorized(
            &principal.assignments,
            RbacAction::ReadAuditLedger,
            &row.scope(),
        ) {
            return Err(forbidden(principal));
        }
        let record = self.complete_record(&**client, row).await?;
        let sealed = self
            .compliance_signer
            .seal_report(&dossier_report(&record))
            .map_err(|err| HubError::Internal(format!("seal inspection dossier: {err}")))?;
        Ok(InspectionDossier {
            record,
            sealed,
            key_id: self.compliance_signer.key_id().to_owned(),
        })
    }

    async fn complete_record<C: GenericClient + Sync>(
        &self,
        client: &C,
        row: IndexRow,
    ) -> Result<InspectionRecord, HubError> {
        let IndexRow {
            mut record,
            payload_cbor,
        } = row;
        let seq_i64 = i64::try_from(record.seq_no).unwrap_or(i64::MAX);
        if let Some(seal) = client
            .query_opt(
                "SELECT seq_no, entry_hash FROM edge_ledger_entries
                 WHERE edge_node_id = $1 AND seq_no >= $2 AND seal_signature IS NOT NULL
                 ORDER BY seq_no LIMIT 1",
                &[&record.edge_node_id, &seq_i64],
            )
            .await
            .map_err(map_pg_err)?
        {
            let seal_seq: i64 = seal.get(0);
            let seal_hash: Vec<u8> = seal.get(1);
            record.ledger_anchor.seal_seq_no = u64::try_from(seal_seq).ok();
            record.ledger_anchor.seal_entry_hash_hex = Some(encode_hex(&seal_hash));
        }

        let commit_ir = match &record.template_commit_id {
            Some(commit_id) => client
                .query_opt(
                    "SELECT c.ir_payload FROM template_commits c
                     JOIN templates t ON t.id = c.template_id
                     WHERE c.id = $1 AND t.tenant_id = $2",
                    &[commit_id, &record.tenant_id],
                )
                .await
                .map_err(map_pg_err)?
                .map(|r| r.get::<_, Vec<u8>>(0)),
            None => None,
        };

        record.label_duplicate = self
            .label_duplicate(client, &record, commit_ir.as_deref(), &payload_cbor)
            .await?;
        if commit_ir.is_some()
            && let Some(commit_id) = &record.template_commit_id
        {
            record.approval_chain = approval_chain(client, commit_id, &record.occurred_at).await?;
        }
        Ok(record)
    }

    async fn label_duplicate<C: GenericClient + Sync>(
        &self,
        client: &C,
        record: &InspectionRecord,
        commit_ir: Option<&[u8]>,
        payload_cbor: &[u8],
    ) -> Result<Option<LabelDuplicate>, HubError> {
        if let Some(key) = &record.rendered_preview_s3_key
            && let Some(preview) = client
                .query_opt(
                    "SELECT content_type, payload, status FROM s3_archive_outbox
                     WHERE s3_object_key = $1 AND tenant_id = $2
                       AND artifact_kind = 'RENDERED_PREVIEW'",
                    &[key, &record.tenant_id],
                )
                .await
                .map_err(map_pg_err)?
        {
            let payload: Vec<u8> = preview.get(1);
            return Ok(Some(LabelDuplicate {
                source: DUPLICATE_SOURCE_RENDERED_PREVIEW.to_owned(),
                content_type: preview.get(0),
                s3_object_key: Some(key.clone()),
                archive_status: Some(preview.get(2)),
                sha256_hex: encode_hex(&compute_sha256(&payload)),
                content_b64: BASE64_STANDARD.encode(&payload),
                variables: recorded_variables(payload_cbor),
            }));
        }
        Ok(commit_ir.map(|ir| LabelDuplicate {
            source: DUPLICATE_SOURCE_COMMIT_IR.to_owned(),
            content_type: "application/json".to_owned(),
            s3_object_key: None,
            archive_status: None,
            sha256_hex: encode_hex(&compute_sha256(ir)),
            content_b64: BASE64_STANDARD.encode(ir),
            variables: recorded_variables(payload_cbor),
        }))
    }
}

/// A validated [`InspectionSearchQuery`].
struct SearchParams<'q> {
    tenant_id: &'q str,
    /// Indexed column searched: `lot_number` or `sscc`.
    column: &'static str,
    value: &'q str,
    cursor: Option<&'q str>,
}

impl<'q> SearchParams<'q> {
    fn parse(query: &'q InspectionSearchQuery) -> Result<Self, HubError> {
        let tenant_id = search_value(query.tenant_id.as_deref())
            .ok_or_else(|| HubError::InvalidInput("tenant_id is required".to_owned()))?;
        let (column, value) = match (
            search_value(query.lot.as_deref()),
            search_value(query.sscc.as_deref()),
        ) {
            (Some(lot), None) => ("lot_number", lot),
            (None, Some(sscc)) => ("sscc", sscc),
            _ => {
                return Err(HubError::InvalidInput(
                    "exactly one of `lot` or `sscc` is required".to_owned(),
                ));
            }
        };
        if value.chars().count() > MAX_IDENTIFIER_CHARS {
            return Err(HubError::InvalidInput(format!(
                "search value exceeds {MAX_IDENTIFIER_CHARS} characters"
            )));
        }
        let cursor = search_value(query.cursor.as_deref());
        if cursor.is_some_and(|c| c.chars().count() > MAX_IDENTIFIER_CHARS) {
            return Err(HubError::InvalidInput(format!(
                "cursor exceeds {MAX_IDENTIFIER_CHARS} characters"
            )));
        }
        Ok(Self {
            tenant_id,
            column,
            value,
            cursor,
        })
    }
}

/// The principal's `ReadAuditLedger` grants, split by scope level.
#[derive(Debug, Default)]
struct AuditScopes {
    global: bool,
    tenants: Vec<String>,
    sites: Vec<String>,
    lines: Vec<String>,
}

impl AuditScopes {
    fn of(principal: &AuthenticatedPrincipal) -> Self {
        let mut scopes = Self::default();
        for (role, scope_type, scope_id) in &principal.assignments {
            if !role.permits(RbacAction::ReadAuditLedger) {
                continue;
            }
            match scope_type {
                ScopeType::Global => scopes.global |= scope_id == "*",
                ScopeType::Tenant => scopes.tenants.push(scope_id.clone()),
                ScopeType::Site => scopes.sites.push(scope_id.clone()),
                ScopeType::Line => scopes.lines.push(scope_id.clone()),
            }
        }
        scopes
    }

    /// Whether any grant lies inside `tenant_id`; site and line grants resolve to their tenant.
    async fn reaches_tenant<C: GenericClient + Sync>(
        &self,
        client: &C,
        tenant_id: &str,
    ) -> Result<bool, HubError> {
        if self.global || self.tenants.iter().any(|t| t == tenant_id) {
            return Ok(true);
        }
        if self.sites.is_empty() && self.lines.is_empty() {
            return Ok(false);
        }
        let row = client
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM sites WHERE tenant_id = $1 AND id = ANY($2))
                     OR EXISTS (SELECT 1 FROM lines WHERE tenant_id = $1 AND id = ANY($3))",
                &[&tenant_id, &self.sites, &self.lines],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(row.get(0))
    }
}

/// Whether `text` is an RFC 3339 date-time (`YYYY-MM-DDTHH:MM:SS[.f]` then `Z` or `±HH:MM`)
/// that PostgreSQL can cast to `TIMESTAMPTZ`.
///
/// Edge timestamps are signed but otherwise unchecked, so this guard keeps a malformed one
/// from failing the cast (and the whole search). PostgreSQL also accepts words such as `now`,
/// which must never stand for a print time.
fn is_rfc3339_timestamp(text: &str) -> bool {
    let b = text.as_bytes();
    if b.len() < 20 {
        return false;
    }
    let num = |range: std::ops::Range<usize>| -> Option<u32> {
        b.get(range)?.iter().try_fold(0_u32, |acc, d| {
            d.is_ascii_digit().then(|| acc * 10 + u32::from(d - b'0'))
        })
    };
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        num(0..4),
        num(5..7),
        num(8..10),
        num(11..13),
        num(14..16),
        num(17..19),
    ) else {
        return false;
    };
    let separators = b[4] == b'-'
        && b[7] == b'-'
        && matches!(b[10], b'T' | b't')
        && b[13] == b':'
        && b[16] == b':';
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    let in_range =
        year >= 1 && (1..=days_in_month).contains(&day) && hour < 24 && minute < 60 && second < 60;

    let mut zone = &b[19..];
    if let Some((b'.', fraction)) = zone.split_first() {
        let digits = fraction.iter().take_while(|d| d.is_ascii_digit()).count();
        if !(1..=9).contains(&digits) {
            return false;
        }
        zone = &fraction[digits..];
    }
    let zone_ok = match zone {
        [b'Z' | b'z'] => true,
        [b'+' | b'-', h1, h2, b':', m1, m2] => {
            let digits = [h1, h2, m1, m2].iter().all(|d| d.is_ascii_digit());
            let offset_hours =
                u32::from(h1.wrapping_sub(b'0')) * 10 + u32::from(h2.wrapping_sub(b'0'));
            let offset_minutes =
                u32::from(m1.wrapping_sub(b'0')) * 10 + u32::from(m2.wrapping_sub(b'0'));
            digits && offset_hours <= 15 && offset_minutes < 60
        }
        _ => false,
    };
    separators && in_range && zone_ok
}

/// Approvals of `commit_id` and of every fragment it includes, signed at or before `at`.
///
/// Instants are compared as `TIMESTAMPTZ`, not as text: `10:00:00.500Z` sorts before
/// `10:00:00Z` as a string, and offsets such as `+01:00` do not sort at all. A print time that
/// is not RFC 3339 proves no approval in effect, so the chain is empty.
async fn approval_chain<C: GenericClient + Sync>(
    client: &C,
    commit_id: &str,
    at: &str,
) -> Result<Vec<VerifiedApproval>, HubError> {
    if !is_rfc3339_timestamp(at) {
        return Ok(Vec::new());
    }
    let rows = client
        .query(
            "WITH RECURSIVE frags(fid) AS (
                 SELECT fragment_commit_id FROM fragment_dependencies WHERE template_commit_id = $1
                 UNION
                 SELECT d.child_fragment_commit_id
                 FROM fragment_fragment_dependencies d JOIN frags f ON d.parent_fragment_commit_id = f.fid
             )
             SELECT a.id, a.target_kind, COALESCE(a.template_commit_id, a.fragment_commit_id),
                    a.decision, a.signature_meaning, a.approver_id, a.approver_role, a.signed_at,
                    a.key_id, a.manifest_bytes, a.manifest_signature, k.verifying_key
             FROM compliance_approvals a
             LEFT JOIN hub_compliance_keys k ON k.key_id = a.key_id
             WHERE (a.template_commit_id = $1 OR a.fragment_commit_id IN (SELECT fid FROM frags))
               AND a.signed_at::TIMESTAMPTZ <= $2::TEXT::TIMESTAMPTZ
             ORDER BY a.signed_at::TIMESTAMPTZ, a.id",
            &[&commit_id, &at],
        )
        .await
        .map_err(map_pg_err)?;
    Ok(rows
        .iter()
        .map(|row| {
            let target_commit: String = row.get(2);
            let manifest: Option<Vec<u8>> = row.get(9);
            let signature: Option<Vec<u8>> = row.get(10);
            let key: Option<Vec<u8>> = row.get(11);
            let verified = verify_approval(
                &target_commit,
                manifest.as_deref(),
                signature.as_deref(),
                key.as_deref(),
            );
            VerifiedApproval {
                approval_id: row.get(0),
                target_kind: row.get(1),
                commit_id: target_commit,
                decision: row.get(3),
                signature_meaning: row.get(4),
                approver_id: row.get(5),
                approver_role: row.get(6),
                signed_at: row.get(7),
                key_id: row.get(8),
                manifest_b64: optional_base64(manifest),
                manifest_signature_b64: optional_base64(signature),
                verified,
            }
        })
        .collect())
}

/// Replaces control characters so untrusted ledger text can be printed in the report.
fn printable(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

/// Splits long hex into space-separated groups so the report can wrap it.
fn grouped(hex: &str) -> String {
    hex.as_bytes()
        .chunks(HEX_GROUP_CHARS)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

fn field(label: &str, value: Option<&str>) -> String {
    format!("{label}: {}", printable(value.unwrap_or("-")))
}

/// Composes the text of the Sanitary Inspection dossier for one record.
fn dossier_report(record: &InspectionRecord) -> ComplianceReport {
    let title = match &record.lot_number {
        Some(lot) => format!("Sanitary Inspection Dossier - Lot {}", printable(lot)),
        None => "Sanitary Inspection Dossier".to_owned(),
    };
    let print = ReportSection {
        heading: "Print record".to_owned(),
        lines: vec![
            field("Record", Some(&record.entry_id)),
            field("Lot (AI 10)", record.lot_number.as_deref()),
            field("SSCC (AI 00)", record.sscc.as_deref()),
            field("GTIN (AI 01)", record.gtin.as_deref()),
            field("Printed at", Some(&record.occurred_at)),
            field(
                "Event",
                Some(&format!("{} {}", record.event_type, record.event_id)),
            ),
            field("Tenant", Some(&record.tenant_id)),
            field("Site", Some(&record.site_id)),
            field("Line", record.line_id.as_deref()),
            field("Edge node", Some(&record.edge_node_id)),
            field("Label", Some(&record.label_index.to_string())),
            field("Template commit", record.template_commit_id.as_deref()),
        ],
    };
    let duplicate = ReportSection {
        heading: "Label duplicate".to_owned(),
        lines: match &record.label_duplicate {
            Some(dup) => {
                let mut lines = vec![
                    field("Source", Some(&dup.source)),
                    field("Content type", Some(&dup.content_type)),
                    field("Object key", dup.s3_object_key.as_deref()),
                    field("WORM archive status", dup.archive_status.as_deref()),
                    format!("SHA-256: {}", grouped(&dup.sha256_hex)),
                ];
                lines.extend(
                    dup.variables
                        .iter()
                        .map(|(k, v)| format!("Variable {}: {}", printable(k), printable(v))),
                );
                lines
            }
            None => vec!["No preview or template commit IR is stored on the Hub.".to_owned()],
        },
    };
    let anchor = &record.ledger_anchor;
    let ledger = ReportSection {
        heading: "Ledger hash chain anchor".to_owned(),
        lines: vec![
            field("Segment", Some(&anchor.segment_id)),
            field("Segment object key", Some(&anchor.segment_s3_object_key)),
            format!("Sequence: {}", record.seq_no),
            format!(
                "Previous entry SHA-512: {}",
                grouped(&anchor.prev_entry_hash_hex)
            ),
            format!("Entry SHA-512: {}", grouped(&anchor.entry_hash_hex)),
            match (anchor.seal_seq_no, &anchor.seal_entry_hash_hex) {
                (Some(seq), Some(hash)) => {
                    format!(
                        "PQC seal at sequence {seq}, entry SHA-512: {}",
                        grouped(hash)
                    )
                }
                _ => "PQC seal: none ingested after this entry yet".to_owned(),
            },
        ],
    };
    ComplianceReport {
        title,
        banner: None,
        sections: vec![
            print,
            duplicate,
            ledger,
            approval_section(&record.approval_chain),
        ],
    }
}

/// Dossier section listing the approval chain in effect at print time.
fn approval_section(chain: &[VerifiedApproval]) -> ReportSection {
    let lines = if chain.is_empty() {
        vec!["No signed approval precedes this print.".to_owned()]
    } else {
        chain
            .iter()
            .map(|a| {
                format!(
                    "{} {} {} by {} ({}) at {}, meaning {}, key {}, signature {}",
                    printable(&a.decision),
                    printable(&a.target_kind),
                    printable(&a.commit_id),
                    printable(&a.approver_id),
                    printable(&a.approver_role),
                    printable(&a.signed_at),
                    printable(a.signature_meaning.as_deref().unwrap_or("-")),
                    printable(a.key_id.as_deref().unwrap_or("-")),
                    if a.verified {
                        "VERIFIED"
                    } else {
                        "NOT VERIFIED"
                    },
                )
            })
            .collect()
    };
    ReportSection {
        heading: "Approval chain in effect at print time".to_owned(),
        lines,
    }
}
