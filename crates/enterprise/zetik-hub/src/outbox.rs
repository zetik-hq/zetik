//! Idempotent PostgreSQL-to-S3 Object Lock WORM archive outbox and retry dispatcher.

// Rust guideline compliant 2026-10-09

use std::fmt::{Display, Formatter};

use serde::{Deserialize, Serialize};
use tokio_postgres::Transaction;
use zetik_crypto::{SHA256_LEN, compute_sha256};

use crate::error::HubError;
use crate::migrations::now_rfc3339;
use crate::s3_worm::{ObjectLockMode, S3WormClient};
use crate::store::{HubStore, encode_hex, generate_id, map_pg_err};

/// Maximum payload size accepted for a single S3 WORM outbox artifact (16 MiB).
pub const MAX_OUTBOX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;

/// Kind of immutable compliance artifact archived through `s3_archive_outbox`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OutboxArtifactKind {
    /// Zstd-compressed, PQC-sealed `Ledger Segment` uploaded by an Edge node.
    LedgerSegment,
    /// Immutable rendered label preview blob referenced by `rendered_preview_ref`.
    RenderedPreview,
    /// Immutable canonical template commit snapshot (`ir_payload`).
    TemplateCommitSnapshot,
    /// PQC-signed Four-Eyes `ApprovalManifest` envelope sealing one governed transition.
    ComplianceReport,
}

impl OutboxArtifactKind {
    /// Returns the canonical database and API string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LedgerSegment => "LEDGER_SEGMENT",
            Self::RenderedPreview => "RENDERED_PREVIEW",
            Self::TemplateCommitSnapshot => "TEMPLATE_COMMIT_SNAPSHOT",
            Self::ComplianceReport => "COMPLIANCE_REPORT",
        }
    }

    /// Parses a canonical outbox artifact kind string.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `value` is not a recognized artifact kind.
    pub fn parse(value: &str) -> Result<Self, HubError> {
        match value {
            "LEDGER_SEGMENT" => Ok(Self::LedgerSegment),
            "RENDERED_PREVIEW" => Ok(Self::RenderedPreview),
            "TEMPLATE_COMMIT_SNAPSHOT" => Ok(Self::TemplateCommitSnapshot),
            "COMPLIANCE_REPORT" => Ok(Self::ComplianceReport),
            other => Err(HubError::InvalidInput(format!(
                "unknown outbox artifact_kind: {other}"
            ))),
        }
    }
}

impl Display for OutboxArtifactKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle state of an entry in `s3_archive_outbox`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OutboxStatus {
    /// Queued in PostgreSQL and awaiting S3 Object Lock upload (or retry).
    Pending,
    /// Durably archived to S3 Object Lock WORM storage.
    Archived,
    /// Permanently failed after non-retryable validation failure.
    Failed,
}

impl OutboxStatus {
    /// Returns the canonical database and API string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Archived => "ARCHIVED",
            Self::Failed => "FAILED",
        }
    }

    /// Parses a canonical outbox status string.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `value` is not a valid status.
    pub fn parse(value: &str) -> Result<Self, HubError> {
        match value {
            "PENDING" => Ok(Self::Pending),
            "ARCHIVED" => Ok(Self::Archived),
            "FAILED" => Ok(Self::Failed),
            other => Err(HubError::InvalidInput(format!(
                "unknown outbox status: {other}"
            ))),
        }
    }
}

impl Display for OutboxStatus {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Metadata record describing one item in `s3_archive_outbox`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct S3ArchiveOutboxRecord {
    /// Unique outbox row identifier.
    pub id: String,
    /// Deterministic idempotency key preventing duplicate uploads.
    pub idempotency_key: String,
    /// Kind of compliance artifact archived by this row.
    pub artifact_kind: OutboxArtifactKind,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Optional owning site identifier.
    pub site_id: Option<String>,
    /// Optional originating Edge node identifier.
    pub edge_node_id: Option<String>,
    /// Domain identifier of the archived artifact (segment ID, preview ref, or commit ID).
    pub reference_id: String,
    /// Destination S3 object key inside the WORM bucket.
    pub s3_object_key: String,
    /// MIME content type sent to S3.
    pub content_type: String,
    /// Lowercase hex `SHA-256` digest of the archived bytes.
    pub content_sha256_hex: String,
    /// Current outbox dispatch status.
    pub status: OutboxStatus,
    /// Number of S3 upload attempts performed so far.
    pub attempt_count: i32,
    /// Most recent transient error message, if any.
    pub last_error: Option<String>,
    /// Active S3 Object Lock mode recorded upon archival.
    pub retention_mode: Option<String>,
    /// RFC 3339 retention expiry timestamp recorded upon archival.
    pub retain_until: Option<String>,
    /// S3 entity tag recorded upon archival.
    pub etag: Option<String>,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
    /// RFC 3339 timestamp when S3 archival succeeded.
    pub archived_at: Option<String>,
}

/// Request payload to enqueue an immutable `rendered_preview_ref` blob for WORM archiving.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnqueueRenderedPreviewRequest {
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Optional owning site identifier.
    pub site_id: Option<String>,
    /// Optional originating Edge node identifier.
    pub edge_node_id: Option<String>,
    /// Stable external reference identifier (`rendered_preview_ref`).
    pub preview_ref: String,
    /// MIME content type (e.g. `image/png` or `application/pdf`).
    pub content_type: String,
    /// Raw immutable preview bytes.
    pub payload: Vec<u8>,
}

/// Summary returned after one [`HubStore::drain_s3_outbox`] dispatch pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OutboxDispatchReport {
    /// Total pending outbox rows examined in this pass.
    pub attempted: usize,
    /// Number of rows newly archived to S3 Object Lock.
    pub archived: usize,
    /// Number of rows that encountered a transient S3 error and remain `PENDING`.
    pub failed: usize,
    /// Number of rows reconciled as already archived in S3 with matching `SHA-256`.
    pub reconciled_existing: usize,
}

/// Internal parameters for inserting one idempotent outbox row inside an active transaction.
pub(crate) struct OutboxInsertParams<'a> {
    pub(crate) idempotency_key: &'a str,
    pub(crate) artifact_kind: OutboxArtifactKind,
    pub(crate) tenant_id: &'a str,
    pub(crate) site_id: Option<&'a str>,
    pub(crate) edge_node_id: Option<&'a str>,
    pub(crate) reference_id: &'a str,
    pub(crate) s3_object_key: &'a str,
    pub(crate) content_type: &'a str,
    pub(crate) payload: &'a [u8],
}

/// Inserts an idempotent `s3_archive_outbox` row inside `tx` and returns the canonical record.
pub(crate) async fn enqueue_outbox_in_tx(
    tx: &Transaction<'_>,
    params: &OutboxInsertParams<'_>,
) -> Result<S3ArchiveOutboxRecord, HubError> {
    if params.payload.is_empty() {
        return Err(HubError::InvalidInput(
            "WORM outbox payload must not be empty".to_owned(),
        ));
    }
    if params.payload.len() > MAX_OUTBOX_PAYLOAD_BYTES {
        return Err(HubError::InvalidInput(format!(
            "WORM outbox payload exceeds maximum size of {MAX_OUTBOX_PAYLOAD_BYTES} bytes"
        )));
    }

    let sha256 = compute_sha256(params.payload);
    let sha256_slice: &[u8] = &sha256;
    let id = generate_id("outbox")?;
    let now = now_rfc3339();
    let kind_str = params.artifact_kind.as_str();

    tx.execute(
        "INSERT INTO s3_archive_outbox (
            id, idempotency_key, artifact_kind, tenant_id, site_id, edge_node_id,
            reference_id, s3_object_key, content_type, content_sha256, payload,
            status, attempt_count, created_at, updated_at
         ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, 'PENDING', 0, $12, $12)
         ON CONFLICT (idempotency_key) DO NOTHING",
        &[
            &id,
            &params.idempotency_key,
            &kind_str,
            &params.tenant_id,
            &params.site_id,
            &params.edge_node_id,
            &params.reference_id,
            &params.s3_object_key,
            &params.content_type,
            &sha256_slice,
            &params.payload,
            &now,
        ],
    )
    .await
    .map_err(map_pg_err)?;

    let row = tx
        .query_one(
            "SELECT id, idempotency_key, artifact_kind, tenant_id, site_id, edge_node_id,
                    reference_id, s3_object_key, content_type, content_sha256, status,
                    attempt_count, last_error, retention_mode, retain_until, etag,
                    created_at, updated_at, archived_at
             FROM s3_archive_outbox
             WHERE idempotency_key = $1",
            &[&params.idempotency_key],
        )
        .await
        .map_err(map_pg_err)?;

    row_to_outbox_record(&row)
}

impl HubStore {
    /// Idempotently enqueues an immutable `rendered_preview_ref` blob into `s3_archive_outbox`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for empty fields or oversized payloads, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn enqueue_rendered_preview_archive(
        &self,
        req: &EnqueueRenderedPreviewRequest,
    ) -> Result<S3ArchiveOutboxRecord, HubError> {
        let preview_ref = req.preview_ref.trim();
        if preview_ref.is_empty() {
            return Err(HubError::InvalidInput(
                "preview_ref must not be empty".to_owned(),
            ));
        }
        let content_type = req.content_type.trim();
        if content_type.is_empty() {
            return Err(HubError::InvalidInput(
                "content_type must not be empty".to_owned(),
            ));
        }

        let sha_hex = encode_hex(&compute_sha256(&req.payload));
        let idempotency_key = format!("preview:{}:{preview_ref}:{sha_hex}", req.tenant_id);
        let s3_object_key = format!(
            "tenants/{}/previews/{preview_ref}-{sha_hex}.blob",
            req.tenant_id
        );

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin preview outbox tx: {err}")))?;

        let record = enqueue_outbox_in_tx(
            &tx,
            &OutboxInsertParams {
                idempotency_key: &idempotency_key,
                artifact_kind: OutboxArtifactKind::RenderedPreview,
                tenant_id: &req.tenant_id,
                site_id: req.site_id.as_deref(),
                edge_node_id: req.edge_node_id.as_deref(),
                reference_id: preview_ref,
                s3_object_key: &s3_object_key,
                content_type,
                payload: &req.payload,
            },
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit preview outbox tx: {err}")))?;
        Ok(record)
    }

    /// Idempotently enqueues a `template_commits` snapshot into `s3_archive_outbox`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if `commit_id` does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn enqueue_template_commit_snapshot_archive(
        &self,
        commit_id: &str,
    ) -> Result<S3ArchiveOutboxRecord, HubError> {
        let mut client = self.get_client().await?;
        let tx = client.transaction().await.map_err(|err| {
            HubError::Database(format!("begin template snapshot outbox tx: {err}"))
        })?;

        let row = tx
            .query_opt(
                "SELECT c.id, c.template_id, c.content_hash, c.ir_payload, t.tenant_id, t.site_id
                 FROM template_commits c
                 JOIN templates t ON t.id = c.template_id
                 WHERE c.id = $1",
                &[&commit_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("template commit not found: {commit_id}")))?;

        let template_id: String = row.get(1);
        let content_hash: Vec<u8> = row.get(2);
        let ir_payload: Vec<u8> = row.get(3);
        let tenant_id: String = row.get(4);
        let site_id: Option<String> = row.get(5);
        let hash_hex = encode_hex(&content_hash);

        let idempotency_key = format!("template-commit-snapshot:{commit_id}");
        let s3_object_key = format!(
            "tenants/{tenant_id}/templates/{template_id}/commits/{commit_id}-{hash_hex}.json"
        );

        let record = enqueue_outbox_in_tx(
            &tx,
            &OutboxInsertParams {
                idempotency_key: &idempotency_key,
                artifact_kind: OutboxArtifactKind::TemplateCommitSnapshot,
                tenant_id: &tenant_id,
                site_id: site_id.as_deref(),
                edge_node_id: None,
                reference_id: commit_id,
                s3_object_key: &s3_object_key,
                content_type: "application/octet-stream",
                payload: &ir_payload,
            },
        )
        .await?;

        tx.commit().await.map_err(|err| {
            HubError::Database(format!("commit template snapshot outbox tx: {err}"))
        })?;
        Ok(record)
    }

    /// Lists records in `s3_archive_outbox`, optionally filtered by status and tenant.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_s3_outbox(
        &self,
        status: Option<OutboxStatus>,
        tenant_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<S3ArchiveOutboxRecord>, HubError> {
        let capped = limit.clamp(1, 1_000);
        let status_str = status.map(|s| s.as_str().to_owned());
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, idempotency_key, artifact_kind, tenant_id, site_id, edge_node_id,
                        reference_id, s3_object_key, content_type, content_sha256, status,
                        attempt_count, last_error, retention_mode, retain_until, etag,
                        created_at, updated_at, archived_at
                 FROM s3_archive_outbox
                 WHERE ($1::TEXT IS NULL OR status = $1)
                   AND ($2::TEXT IS NULL OR tenant_id = $2)
                 ORDER BY created_at ASC, id ASC
                 LIMIT $3",
                &[&status_str, &tenant_id, &capped],
            )
            .await
            .map_err(map_pg_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(row_to_outbox_record(&row)?);
        }
        Ok(out)
    }

    /// Dispatches up to `batch_limit` pending `s3_archive_outbox` rows to S3 Object Lock.
    ///
    /// Transient S3 failures increment `attempt_count` and keep the row `PENDING` so subsequent
    /// passes recover without data loss or duplicate uploads.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] if querying or updating `s3_archive_outbox` fails.
    pub async fn drain_s3_outbox(
        &self,
        s3_client: &S3WormClient,
        batch_limit: usize,
    ) -> Result<OutboxDispatchReport, HubError> {
        let limit_i64 = i64::try_from(batch_limit.clamp(1, 500)).unwrap_or(500);
        let client = self.get_client().await?;

        let rows = client
            .query(
                "SELECT id, s3_object_key, content_type, content_sha256, payload
                 FROM s3_archive_outbox
                 WHERE status = 'PENDING'
                 ORDER BY created_at ASC, id ASC
                 LIMIT $1",
                &[&limit_i64],
            )
            .await
            .map_err(map_pg_err)?;

        let mut report = OutboxDispatchReport::default();

        for row in rows {
            report.attempted += 1;
            let id: String = row.get(0);
            let s3_object_key: String = row.get(1);
            let content_type: String = row.get(2);
            let expected_sha256: Vec<u8> = row.get(3);
            let payload: Vec<u8> = row.get(4);
            let now = now_rfc3339();

            match s3_client
                .put_object(&s3_object_key, &content_type, payload)
                .await
            {
                Ok(put_res) => {
                    let mode_str = put_res.retention_mode.as_str();
                    client
                        .execute(
                            "UPDATE s3_archive_outbox
                             SET status = 'ARCHIVED',
                                 attempt_count = attempt_count + 1,
                                 last_error = NULL,
                                 retention_mode = $2,
                                 retain_until = $3,
                                 etag = $4,
                                 updated_at = $5,
                                 archived_at = $5
                             WHERE id = $1 AND status = 'PENDING'",
                            &[&id, &mode_str, &put_res.retain_until, &put_res.etag, &now],
                        )
                        .await
                        .map_err(map_pg_err)?;
                    report.archived += 1;
                }
                Err(put_err) => {
                    // Crash-recovery reconciliation: if a prior upload already locked this key
                    // with identical SHA-256 bytes, mark the outbox row ARCHIVED idempotently.
                    if let Ok(existing) = s3_client.get_object(&s3_object_key).await
                        && existing_matches_sha256(&existing.body, &expected_sha256)
                    {
                        let mode_str = existing
                            .retention_mode
                            .unwrap_or(ObjectLockMode::Compliance)
                            .as_str();
                        let retain_until = existing.retain_until.unwrap_or_default();
                        let etag = existing.etag.unwrap_or_default();
                        client
                            .execute(
                                "UPDATE s3_archive_outbox
                                 SET status = 'ARCHIVED',
                                     attempt_count = attempt_count + 1,
                                     last_error = NULL,
                                     retention_mode = $2,
                                     retain_until = $3,
                                     etag = $4,
                                     updated_at = $5,
                                     archived_at = $5
                                 WHERE id = $1 AND status = 'PENDING'",
                                &[&id, &mode_str, &retain_until, &etag, &now],
                            )
                            .await
                            .map_err(map_pg_err)?;
                        report.reconciled_existing += 1;
                        continue;
                    }

                    let err_msg = put_err.to_string();
                    client
                        .execute(
                            "UPDATE s3_archive_outbox
                             SET attempt_count = attempt_count + 1,
                                 last_error = $2,
                                 updated_at = $3
                             WHERE id = $1 AND status = 'PENDING'",
                            &[&id, &err_msg, &now],
                        )
                        .await
                        .map_err(map_pg_err)?;
                    report.failed += 1;
                }
            }
        }

        Ok(report)
    }
}

fn existing_matches_sha256(body: &[u8], expected_sha256: &[u8]) -> bool {
    if expected_sha256.len() != SHA256_LEN {
        return false;
    }
    compute_sha256(body).as_slice() == expected_sha256
}

fn row_to_outbox_record(row: &tokio_postgres::Row) -> Result<S3ArchiveOutboxRecord, HubError> {
    let sha_bytes: Vec<u8> = row.get(9);
    Ok(S3ArchiveOutboxRecord {
        id: row.get(0),
        idempotency_key: row.get(1),
        artifact_kind: OutboxArtifactKind::parse(row.get::<_, &str>(2))?,
        tenant_id: row.get(3),
        site_id: row.get(4),
        edge_node_id: row.get(5),
        reference_id: row.get(6),
        s3_object_key: row.get(7),
        content_type: row.get(8),
        content_sha256_hex: encode_hex(&sha_bytes),
        status: OutboxStatus::parse(row.get::<_, &str>(10))?,
        attempt_count: row.get(11),
        last_error: row.get(12),
        retention_mode: row.get(13),
        retain_until: row.get(14),
        etag: row.get(15),
        created_at: row.get(16),
        updated_at: row.get(17),
        archived_at: row.get(18),
    })
}
