//! Read-only compliance views: commit IR payloads and fragment-resolved structural diffs.
//!
//! The QA reviewer of a Four-Eyes transition reads the exact IR that will be signed and a
//! fragment-resolved structural diff with integer micrometer bounding boxes.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zetik_compliance::{BoundingBoxUm, ComplianceChange, compliance_diff};
use zetik_ir::{
    DiffKind, DiffSection, FragmentDocument, FragmentRef, FragmentResolver, IrError, LabelDocument,
};

use crate::error::HubError;
use crate::models::{FragmentCommitRecord, TemplateCommitRecord};
use crate::rbac::ScopeTarget;
use crate::store::{HubStore, map_pg_err};

/// IR payload of a template commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateCommitPayloadResponse {
    /// Template commit metadata.
    pub commit: TemplateCommitRecord,
    /// Exact `LabelDocument` JSON payload stored for the commit.
    pub ir_payload: String,
}

/// IR payload of a Master Fragment commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FragmentCommitPayloadResponse {
    /// Fragment commit metadata.
    pub commit: FragmentCommitRecord,
    /// Exact `FragmentDocument` JSON payload stored for the commit.
    pub ir_payload: String,
}

/// Integer micrometer bounding box of a changed region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundingBoxView {
    /// Left edge in micrometers (`µm`).
    pub x_um: i64,
    /// Top edge in micrometers (`µm`).
    pub y_um: i64,
    /// Width in micrometers (`µm`).
    pub width_um: i64,
    /// Height in micrometers (`µm`).
    pub height_um: i64,
}

impl From<BoundingBoxUm> for BoundingBoxView {
    fn from(value: BoundingBoxUm) -> Self {
        Self {
            x_um: value.x_um,
            y_um: value.y_um,
            width_um: value.width_um,
            height_um: value.height_um,
        }
    }
}

/// One classified structural change between two commits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComplianceChangeView {
    /// Regulatory category label (for example `geometry`, `text`, `allergen_emphasis`).
    pub category: String,
    /// Document section the change belongs to.
    pub section: DiffSection,
    /// Whether the entry was added, removed, or changed.
    pub kind: DiffKind,
    /// Stable structural path of the changed value.
    pub path: String,
    /// Resolved layer identifier, when the change belongs to a layer.
    pub layer_id: Option<String>,
    /// Canonical value before the change.
    pub before: Option<String>,
    /// Canonical value after the change.
    pub after: Option<String>,
    /// Changed region in integer micrometers, when the change is spatial.
    pub bounding_box: Option<BoundingBoxView>,
}

impl From<&ComplianceChange> for ComplianceChangeView {
    fn from(value: &ComplianceChange) -> Self {
        Self {
            category: value.category.as_str().to_owned(),
            section: value.section,
            kind: value.kind,
            path: value.path.clone(),
            layer_id: value.layer_id.clone(),
            before: value.before.clone(),
            after: value.after.clone(),
            bounding_box: value.bounding_box.map(BoundingBoxView::from),
        }
    }
}

/// Fragment-resolved structural diff between two commits of one template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComplianceDiffResponse {
    /// Older template commit identifier.
    pub from_commit_id: String,
    /// Newer template commit identifier.
    pub to_commit_id: String,
    /// Ordered classified changes.
    pub changes: Vec<ComplianceChangeView>,
    /// Union of every spatial change, in integer micrometers.
    pub changed_region: Option<BoundingBoxView>,
}

/// Resolves pinned fragments by commit hash among the Hub's stored fragment commits.
///
/// A `SHA-512` commit identifier is unique, so the logical fragment identifier of a
/// reference does not need to match the Hub fragment identifier.
struct CommitIndexedResolver {
    by_commit: BTreeMap<[u8; 64], FragmentDocument>,
}

impl FragmentResolver for CommitIndexedResolver {
    fn resolve(&self, reference: &FragmentRef) -> Result<Option<FragmentDocument>, IrError> {
        Ok(self.by_commit.get(reference.commit().as_bytes()).cloned())
    }
}

fn payload_to_string(payload: Vec<u8>) -> Result<String, HubError> {
    String::from_utf8(payload)
        .map_err(|_| HubError::Internal("stored ir_payload is not valid UTF-8".to_owned()))
}

impl HubStore {
    /// Loads a template commit, its hierarchy scope, and its exact IR payload.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the commit does not exist, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn get_template_commit_payload(
        &self,
        commit_id: &str,
    ) -> Result<(TemplateCommitPayloadResponse, ScopeTarget), HubError> {
        let (commit, scope) = self.get_template_commit_with_scope(commit_id).await?;
        let client = self.get_client().await?;
        let row = client
            .query_one(
                "SELECT ir_payload FROM template_commits WHERE id = $1",
                &[&commit_id],
            )
            .await
            .map_err(map_pg_err)?;
        let ir_payload = payload_to_string(row.get(0))?;
        Ok((TemplateCommitPayloadResponse { commit, ir_payload }, scope))
    }

    /// Loads a fragment commit, its tenant scope, and its exact IR payload.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the commit does not exist, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn get_fragment_commit_payload(
        &self,
        commit_id: &str,
    ) -> Result<(FragmentCommitPayloadResponse, ScopeTarget), HubError> {
        let (commit, scope, payload) = self.get_fragment_commit_with_scope(commit_id).await?;
        let ir_payload = payload_to_string(payload)?;
        Ok((FragmentCommitPayloadResponse { commit, ir_payload }, scope))
    }

    /// Computes the fragment-resolved structural diff between two commits of `template_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if either commit does not belong to the template,
    /// [`HubError::InvalidInput`] if a payload is not a valid `LabelDocument` or fragment
    /// resolution fails, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn template_compliance_diff(
        &self,
        template_id: &str,
        from_commit_id: &str,
        to_commit_id: &str,
    ) -> Result<ComplianceDiffResponse, HubError> {
        let client = self.get_client().await?;
        let mut documents = Vec::with_capacity(2);
        for commit_id in [from_commit_id, to_commit_id] {
            let row = client
                .query_opt(
                    "SELECT ir_payload FROM template_commits WHERE id = $1 AND template_id = $2",
                    &[&commit_id, &template_id],
                )
                .await
                .map_err(map_pg_err)?
                .ok_or_else(|| {
                    HubError::NotFound(format!(
                        "template commit {commit_id} not found on template {template_id}"
                    ))
                })?;
            let payload = payload_to_string(row.get(0))?;
            let document = LabelDocument::from_json(&payload).map_err(|err| {
                HubError::InvalidInput(format!("commit {commit_id} is not a LabelDocument: {err}"))
            })?;
            documents.push(document);
        }

        let rows = client
            .query(
                "WITH RECURSIVE deps(fcm) AS (
                     SELECT fragment_commit_id FROM fragment_dependencies
                     WHERE template_commit_id = $1 OR template_commit_id = $2
                     UNION
                     SELECT d.child_fragment_commit_id
                     FROM fragment_fragment_dependencies d
                     JOIN deps ON d.parent_fragment_commit_id = deps.fcm
                 )
                 SELECT c.content_hash, c.ir_payload
                 FROM deps JOIN fragment_commits c ON c.id = deps.fcm
                 ORDER BY c.id ASC",
                &[&from_commit_id, &to_commit_id],
            )
            .await
            .map_err(map_pg_err)?;
        let mut by_commit = BTreeMap::new();
        for row in rows {
            let Ok(payload) = String::from_utf8(row.get(1)) else {
                continue;
            };
            let Ok(fragment) = FragmentDocument::from_json(&payload) else {
                continue;
            };
            if let Ok(canonical) = fragment.commit_id() {
                by_commit.insert(canonical.into_bytes(), fragment.clone());
            }
            if let Ok(stored) = <[u8; 64]>::try_from(row.get::<_, Vec<u8>>(0)) {
                by_commit.insert(stored, fragment);
            }
        }
        let resolver = CommitIndexedResolver { by_commit };

        let [old, new] = <[LabelDocument; 2]>::try_from(documents)
            .map_err(|_| HubError::Internal("expected two documents".to_owned()))?;
        let diff = compliance_diff(&old, &new, &resolver)
            .map_err(|err| HubError::InvalidInput(format!("compliance diff failed: {err}")))?;
        Ok(ComplianceDiffResponse {
            from_commit_id: from_commit_id.to_owned(),
            to_commit_id: to_commit_id.to_owned(),
            changes: diff
                .changes()
                .iter()
                .map(ComplianceChangeView::from)
                .collect(),
            changed_region: diff.changed_region().map(BoundingBoxView::from),
        })
    }
}
