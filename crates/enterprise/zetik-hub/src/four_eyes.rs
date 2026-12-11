//! Four-Eyes governed lifecycle transitions and step-up re-authentication tokens.
//!
//! A governed transition (`QA_REVIEW -> APPROVED_PROD`, `QA_REVIEW -> DRAFT`,
//! `APPROVED_PROD -> RETIRED`) on a template or fragment commit requires a second person,
//! an enumerated signature meaning, a regulatory reason, and a fresh single-use
//! re-authentication token. It records a PQC-signed `ApprovalManifest`, a ledger entry,
//! and an immutable WORM outbox snapshot in one transaction.

// Rust guideline compliant 2026-12-10

use std::fmt::{Debug, Formatter};

use serde::{Deserialize, Serialize};
use tokio_postgres::Transaction;
use zetik_compliance::{
    APPROVAL_MANIFEST_VERSION, ApprovalDecision, ApprovalManifest, ApprovalTargetKind,
    MIN_REGULATORY_REASON_CHARS, ReauthMethod, SignatureMeaning,
};
use zetik_crypto::{compute_content_hash, compute_sha256};

use crate::error::HubError;
use crate::migrations::{format_unix_secs_rfc3339, now_rfc3339};
use crate::models::{FragmentCommitRecord, LifecycleState, TransitionTemplateCommitRequest};
use crate::outbox::{OutboxArtifactKind, OutboxInsertParams, enqueue_outbox_in_tx};
use crate::rbac::{RbacAction, ScopeTarget, is_authorized, scope_covers};
use crate::sso::SsoAuthenticatedIdentity;
use crate::store::{
    AuthenticatedPrincipal, HubStore, append_audit_in_tx, encode_hex, generate_id,
    generate_random_bytes, hash_password_blocking, map_pg_err, verify_password_blocking,
};

/// Lifetime of a step-up re-authentication token, in seconds.
pub const REAUTH_TOKEN_TTL_SECS: u64 = 300;

/// Minimum length of a local compliance PIN.
pub const MIN_COMPLIANCE_PIN_LEN: usize = 8;

/// Failed step-up attempts within [`REAUTH_FAILURE_WINDOW_SECS`] that lock a user out.
pub const MAX_REAUTH_FAILURES: i32 = 5;

/// Sliding window, in seconds, over which failed step-up attempts are counted.
pub const REAUTH_FAILURE_WINDOW_SECS: u64 = 900;

/// Duration, in seconds, of a step-up lockout after [`MAX_REAUTH_FAILURES`] failures.
pub const REAUTH_LOCKOUT_SECS: u64 = 900;

/// Maximum length of a local compliance password or PIN accepted for hashing.
const MAX_COMPLIANCE_SECRET_LEN: usize = 256;

const REAUTH_TOKEN_PREFIX: &str = "zreauth_";

/// Lifetime of a pending `IdP` step-up challenge, in seconds.
const REAUTH_CHALLENGE_TTL_SECS: u64 = 300;

/// Commit and target state a step-up re-authentication token is bound to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReauthTarget {
    /// Template or fragment commit identifier.
    pub commit_id: String,
    /// Kind of commit the token authorizes.
    pub target_kind: ApprovalTargetKind,
    /// Governed target lifecycle state (`APPROVED_PROD`, `DRAFT`, or `RETIRED`).
    pub target_state: LifecycleState,
}

/// Request payload for a local compliance password or PIN step-up.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalReauthRequest {
    /// Commit and target state the token is bound to.
    #[serde(flatten)]
    pub target: ReauthTarget,
    /// Break-glass password or compliance PIN (redacted in `Debug` output).
    pub password: String,
}

impl Debug for LocalReauthRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalReauthRequest")
            .field("target", &self.target)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// Issued single-use step-up re-authentication token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReauthTokenResponse {
    /// Opaque single-use token (redacted in `Debug` output).
    pub reauth_token: String,
    /// Step-up flow that produced this token.
    pub reauth_method: ReauthMethod,
    /// Expiry instant in Unix seconds on the Hub clock.
    pub expires_at_unix: u64,
}

impl Debug for ReauthTokenResponse {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReauthTokenResponse")
            .field("reauth_token", &"[REDACTED]")
            .field("reauth_method", &self.reauth_method)
            .field("expires_at_unix", &self.expires_at_unix)
            .finish()
    }
}

/// Request payload to set a user's local compliance PIN.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetCompliancePinRequest {
    /// New compliance PIN (redacted in `Debug` output).
    pub pin: String,
}

impl Debug for SetCompliancePinRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetCompliancePinRequest")
            .field("pin", &"[REDACTED]")
            .finish()
    }
}

/// Returns whether `from -> to` is a Four-Eyes governed transition.
pub(crate) const fn is_governed_transition(from: LifecycleState, to: LifecycleState) -> bool {
    matches!(
        (from, to),
        (
            LifecycleState::QaReview,
            LifecycleState::ApprovedProd | LifecycleState::Draft
        ) | (LifecycleState::ApprovedProd, LifecycleState::Retired)
    )
}

/// RBAC action required to move a commit from `from` to `to`.
pub(crate) const fn required_transition_action(
    from: LifecycleState,
    to: LifecycleState,
) -> RbacAction {
    match (from, to) {
        (_, LifecycleState::ApprovedProd) | (LifecycleState::QaReview, LifecycleState::Draft) => {
            RbacAction::ApproveTemplate
        }
        (_, LifecycleState::Retired) => RbacAction::RetireTemplate,
        _ => RbacAction::ManageTemplates,
    }
}

const fn expected_signature_meaning(to: LifecycleState) -> Option<SignatureMeaning> {
    match to {
        LifecycleState::ApprovedProd => Some(SignatureMeaning::ApprovedForProduction),
        LifecycleState::Draft => Some(SignatureMeaning::RejectedQa),
        LifecycleState::Retired => Some(SignatureMeaning::RetiredObsolete),
        LifecycleState::QaReview => None,
    }
}

const fn decision_for(to: LifecycleState) -> ApprovalDecision {
    match to {
        LifecycleState::ApprovedProd => ApprovalDecision::Approved,
        LifecycleState::Retired => ApprovalDecision::Revoked,
        LifecycleState::Draft | LifecycleState::QaReview => ApprovalDecision::Rejected,
    }
}

fn parse_reauth_method(value: &str) -> Result<ReauthMethod, HubError> {
    match value {
        "OIDC" => Ok(ReauthMethod::Oidc),
        "SAML" => Ok(ReauthMethod::Saml),
        "LDAP" => Ok(ReauthMethod::Ldap),
        "LOCAL_COMPLIANCE" => Ok(ReauthMethod::LocalCompliance),
        other => Err(HubError::Internal(format!(
            "unknown stored reauth_method: {other}"
        ))),
    }
}

fn actor_kind(actor: &AuthenticatedPrincipal) -> &'static str {
    if actor.is_break_glass {
        "BREAK_GLASS"
    } else {
        "USER"
    }
}

fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Validated inputs of a governed transition, ready to be consumed inside the transaction.
#[derive(Clone)]
pub(crate) struct GovernedRequest {
    pub(crate) signature_meaning: SignatureMeaning,
    pub(crate) reason: String,
    pub(crate) reauth_token: String,
    pub(crate) approver_role: String,
}

/// Commit facts shared by template and fragment governed transitions.
pub(crate) struct GovernedCommit<'a> {
    pub(crate) kind: ApprovalTargetKind,
    pub(crate) target_id: &'a str,
    pub(crate) commit_id: &'a str,
    pub(crate) tenant_id: &'a str,
    pub(crate) site_id: Option<&'a str>,
    pub(crate) ir_payload: &'a [u8],
    pub(crate) target_state: LifecycleState,
}

/// Approval row written by a governed transition.
pub(crate) struct RecordedApproval {
    pub(crate) approval_id: String,
    pub(crate) key_id: String,
    pub(crate) reauth_method: ReauthMethod,
}

/// Validates the actor, role, and request of a lifecycle transition before any write.
///
/// Returns `Some` with the validated governed inputs when the transition is governed.
///
/// # Errors
///
/// Returns [`HubError::Forbidden`] for a missing role or self-approval,
/// [`HubError::Conflict`] for an invalid state transition, [`HubError::InvalidInput`] for a
/// missing or mismatched signature meaning or a short reason, and
/// [`HubError::Unauthorized`] for a missing re-authentication token.
pub(crate) fn authorize_transition(
    actor: &AuthenticatedPrincipal,
    from: LifecycleState,
    req: &TransitionTemplateCommitRequest,
    author_id: &str,
    scope: &ScopeTarget,
) -> Result<Option<GovernedRequest>, HubError> {
    let to = req.target_state;
    let action = required_transition_action(from, to);
    if !is_authorized(&actor.assignments, action, scope) {
        return Err(HubError::Forbidden(format!(
            "principal `{}` lacks permission `{action:?}` on requested scope",
            actor.username
        )));
    }
    if !from.can_transition_to(to) {
        return Err(HubError::Conflict(format!(
            "invalid lifecycle transition from {from} to {to}"
        )));
    }
    let governed = is_governed_transition(from, to);
    if governed && actor.user_id == author_id {
        return Err(HubError::Forbidden(
            "Four-Eyes violation: the commit author cannot sign its own transition".to_owned(),
        ));
    }
    if !governed {
        return Ok(None);
    }

    let expected = expected_signature_meaning(to)
        .ok_or_else(|| HubError::Internal("governed target without meaning".to_owned()))?;
    match req.signature_meaning {
        Some(meaning) if meaning == expected => {}
        Some(meaning) => {
            return Err(HubError::InvalidInput(format!(
                "signature_meaning {} does not match target state {to}; expected {}",
                meaning.as_str(),
                expected.as_str()
            )));
        }
        None => {
            return Err(HubError::InvalidInput(format!(
                "signature_meaning is required; expected {}",
                expected.as_str()
            )));
        }
    }
    let reason = req.reason.as_deref().unwrap_or("").trim();
    if reason.chars().count() < MIN_REGULATORY_REASON_CHARS {
        return Err(HubError::InvalidInput(format!(
            "reason must contain at least {MIN_REGULATORY_REASON_CHARS} non-blank characters"
        )));
    }
    let token = req
        .reauth_token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            HubError::Unauthorized(
                "reauth_token is required: complete a step-up re-authentication first".to_owned(),
            )
        })?;
    let approver_role = actor
        .assignments
        .iter()
        .find(|(role, scope_type, scope_id)| {
            role.permits(action) && scope_covers(*scope_type, scope_id, scope)
        })
        .map(|(role, _, _)| role.as_str().to_owned())
        .unwrap_or_default();

    Ok(Some(GovernedRequest {
        signature_meaning: expected,
        reason: reason.to_owned(),
        reauth_token: token.to_owned(),
        approver_role,
    }))
}

/// Atomically consumes a matching unexpired re-authentication token.
async fn consume_reauth_token_in_tx(
    tx: &Transaction<'_>,
    token: &str,
    user_id: &str,
    commit: &GovernedCommit<'_>,
    now_unix: i64,
) -> Result<(ReauthMethod, [u8; 32]), HubError> {
    let token_hash = compute_sha256(token.as_bytes());
    let hash_slice: &[u8] = &token_hash;
    let row = tx
        .query_opt(
            "UPDATE reauth_tokens SET consumed_at_unix = $6
             WHERE token_hash = $1 AND user_id = $2 AND commit_id = $3
               AND target_kind = $4 AND target_state = $5
               AND consumed_at_unix IS NULL AND expires_at_unix > $6
             RETURNING reauth_method",
            &[
                &hash_slice,
                &user_id,
                &commit.commit_id,
                &commit.kind.as_str(),
                &commit.target_state.as_str(),
                &now_unix,
            ],
        )
        .await
        .map_err(map_pg_err)?;
    let Some(row) = row else {
        return Err(HubError::Unauthorized(
            "reauth_token is invalid, expired, already used, or bound to another transition"
                .to_owned(),
        ));
    };
    let method = parse_reauth_method(row.get::<_, &str>(0))?;
    Ok((method, token_hash))
}

/// Returns the first transitive fragment commit reachable from `root` that is not approved.
///
/// `root_is_template` selects whether `root` is a template commit or a fragment commit.
/// Runs inside the transition transaction and locks every dependency commit row
/// `FOR SHARE`, so no dependency can leave `APPROVED_PROD` before the approval commits.
pub(crate) async fn first_unapproved_dependency_in_tx(
    tx: &Transaction<'_>,
    root: &str,
    root_is_template: bool,
) -> Result<Option<String>, HubError> {
    let seed = if root_is_template {
        "SELECT fragment_commit_id FROM fragment_dependencies WHERE template_commit_id = $1"
    } else {
        "SELECT child_fragment_commit_id FROM fragment_fragment_dependencies
         WHERE parent_fragment_commit_id = $1"
    };
    let sql = format!(
        "WITH RECURSIVE deps(fcm) AS (
             {seed}
             UNION
             SELECT d.child_fragment_commit_id
             FROM fragment_fragment_dependencies d
             JOIN deps ON d.parent_fragment_commit_id = deps.fcm
         )
         SELECT c.id, c.lifecycle_state FROM fragment_commits c
         WHERE c.id IN (SELECT fcm FROM deps)
         ORDER BY c.id ASC
         FOR SHARE OF c"
    );
    let rows = tx.query(sql.as_str(), &[&root]).await.map_err(map_pg_err)?;
    Ok(rows
        .iter()
        .find(|r| r.get::<_, &str>(1) != LifecycleState::ApprovedProd.as_str())
        .map(|r| r.get(0)))
}

/// Moves the fragment to `to` after its commit `commit_id` transitioned.
///
/// Approval activates the commit. Any other state reaches the fragment only from its active
/// commit, or from any commit before the first approval: rejecting a newer draft must not
/// demote the released commit.
async fn update_fragment_state_in_tx(
    tx: &Transaction<'_>,
    fragment_id: &str,
    commit_id: &str,
    to: LifecycleState,
) -> Result<(), HubError> {
    let now = now_rfc3339();
    if to == LifecycleState::ApprovedProd {
        tx.execute(
            "UPDATE fragments
             SET active_commit_id = $2, lifecycle_state = 'APPROVED_PROD', updated_at = $3
             WHERE id = $1",
            &[&fragment_id, &commit_id, &now],
        )
        .await
        .map_err(map_pg_err)?;
    } else {
        tx.execute(
            "UPDATE fragments SET lifecycle_state = $2, updated_at = $3
             WHERE id = $1 AND (active_commit_id IS NULL OR active_commit_id = $4)",
            &[&fragment_id, &to.as_str(), &now, &commit_id],
        )
        .await
        .map_err(map_pg_err)?;
    }
    Ok(())
}

/// Fails with [`HubError::TooManyAttempts`] while `locked_until_unix` is in the future.
fn ensure_not_locked(locked_until_unix: Option<i64>, now_unix: u64) -> Result<(), HubError> {
    match locked_until_unix {
        Some(until) if until > to_i64(now_unix) => Err(HubError::TooManyAttempts(format!(
            "step-up re-authentication is locked until unix time {until}"
        ))),
        _ => Ok(()),
    }
}

/// Resolves every RBAC assignment of `user_id` to the full scope target it covers.
///
/// Site and line scopes resolve their owning tenant (and site), so a tenant-scoped
/// administrator covers them; an unknown site or line resolves to an unmatched target.
async fn target_user_scopes_in_tx(
    tx: &Transaction<'_>,
    user_id: &str,
) -> Result<Vec<ScopeTarget>, HubError> {
    let rows = tx
        .query(
            "SELECT a.scope_type, a.scope_id,
                    COALESCE(s.tenant_id, l.tenant_id), COALESCE(s.id, l.site_id), l.id
             FROM rbac_assignments a
             LEFT JOIN sites s ON a.scope_type = 'SITE' AND s.id = a.scope_id
             LEFT JOIN lines l ON a.scope_type = 'LINE' AND l.id = a.scope_id
             WHERE a.user_id = $1",
            &[&user_id],
        )
        .await
        .map_err(map_pg_err)?;
    let unresolved = || ScopeTarget::tenant(String::new());
    Ok(rows
        .iter()
        .map(|r| {
            let scope_id: String = r.get(1);
            let tenant: Option<String> = r.get(2);
            let site: Option<String> = r.get(3);
            let line: Option<String> = r.get(4);
            match r.get::<_, &str>(0) {
                "GLOBAL" => ScopeTarget::global(),
                "TENANT" => ScopeTarget::tenant(scope_id),
                "SITE" => match (tenant, site) {
                    (Some(t), Some(s)) => ScopeTarget::site(t, s),
                    _ => unresolved(),
                },
                "LINE" => match (tenant, site, line) {
                    (Some(t), Some(s), Some(l)) => ScopeTarget::line(t, s, l),
                    _ => unresolved(),
                },
                _ => unresolved(),
            }
        })
        .collect())
}

impl HubStore {
    /// Consumes the re-authentication token, then signs and records a governed decision.
    ///
    /// Writes the PQC-signed `ApprovalManifest` into `compliance_approvals` and enqueues an
    /// immutable `COMPLIANCE_REPORT` WORM outbox snapshot of the signed manifest.
    #[expect(
        clippy::too_many_lines,
        reason = "token consumption, manifest signing, approval row, and outbox snapshot share one transaction"
    )]
    pub(crate) async fn record_governed_decision_in_tx(
        &self,
        tx: &Transaction<'_>,
        actor: &AuthenticatedPrincipal,
        commit: &GovernedCommit<'_>,
        governed: &GovernedRequest,
    ) -> Result<RecordedApproval, HubError> {
        let now_unix = to_i64(self.current_unix_secs());
        let (reauth_method, token_hash) = consume_reauth_token_in_tx(
            tx,
            &governed.reauth_token,
            &actor.user_id,
            commit,
            now_unix,
        )
        .await?;

        let user_row = tx
            .query_one(
                "SELECT username, display_name FROM hub_users WHERE id = $1",
                &[&actor.user_id],
            )
            .await
            .map_err(map_pg_err)?;
        let username: String = user_row.get(0);
        let display_name: String = user_row.get(1);

        let signed_at_utc = format_unix_secs_rfc3339(self.current_unix_secs());
        let key_id = self.compliance_signer.key_id().to_owned();
        let decision = decision_for(commit.target_state);
        let manifest = ApprovalManifest {
            manifest_version: APPROVAL_MANIFEST_VERSION,
            target_kind: commit.kind,
            target_id: commit.target_id.to_owned(),
            commit_id: commit.commit_id.to_owned(),
            content_hash: compute_content_hash(commit.ir_payload),
            approver_id: actor.user_id.clone(),
            approver_subject: username,
            approver_display_name: display_name,
            approver_role: governed.approver_role.clone(),
            decision,
            signature_meaning: governed.signature_meaning,
            regulatory_reason: governed.reason.clone(),
            reauth_method,
            reauth_proof_hash: compute_content_hash(token_hash),
            key_id: key_id.clone(),
            signed_at_utc: signed_at_utc.clone(),
        };
        let signed = self
            .compliance_signer
            .sign_manifest(&manifest)
            .map_err(|err| HubError::Internal(format!("sign approval manifest: {err}")))?;
        let manifest_bytes = signed.manifest_bytes().to_vec();
        let signature_bytes = signed.signature().to_bytes();

        let approval_id = generate_id("apr")?;
        let (template_commit_id, fragment_commit_id) = match commit.kind {
            ApprovalTargetKind::TemplateCommit => (Some(commit.commit_id), None),
            ApprovalTargetKind::FragmentCommit => (None, Some(commit.commit_id)),
        };
        tx.execute(
            "INSERT INTO compliance_approvals (
                id, template_commit_id, fragment_commit_id, target_kind, approver_id,
                approver_role, decision, reason, signed_at, signature_meaning, key_id,
                manifest_bytes, manifest_signature, reauth_method
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)",
            &[
                &approval_id,
                &template_commit_id,
                &fragment_commit_id,
                &commit.kind.as_str(),
                &actor.user_id,
                &governed.approver_role,
                &decision.as_str(),
                &governed.reason,
                &signed_at_utc,
                &governed.signature_meaning.as_str(),
                &key_id,
                &manifest_bytes,
                &signature_bytes,
                &reauth_method.as_str(),
            ],
        )
        .await
        .map_err(map_pg_err)?;

        let envelope = serde_json::json!({
            "approval_id": approval_id,
            "key_id": key_id,
            "target_kind": commit.kind.as_str(),
            "commit_id": commit.commit_id,
            "manifest_hex": encode_hex(&manifest_bytes),
            "signature_hex": encode_hex(&signature_bytes),
        })
        .to_string();
        let idempotency_key = format!("approval-manifest:{approval_id}");
        let s3_object_key = format!(
            "tenants/{}/compliance/approvals/{approval_id}.json",
            commit.tenant_id
        );
        enqueue_outbox_in_tx(
            tx,
            &OutboxInsertParams {
                idempotency_key: &idempotency_key,
                artifact_kind: OutboxArtifactKind::ComplianceReport,
                tenant_id: commit.tenant_id,
                site_id: commit.site_id,
                edge_node_id: None,
                reference_id: &approval_id,
                s3_object_key: &s3_object_key,
                content_type: "application/json",
                payload: envelope.as_bytes(),
            },
        )
        .await?;

        Ok(RecordedApproval {
            approval_id,
            key_id,
            reauth_method,
        })
    }

    /// Issues a single-use re-authentication token after a successful step-up.
    pub(crate) async fn issue_reauth_token(
        &self,
        actor: &AuthenticatedPrincipal,
        target: &ReauthTarget,
        method: ReauthMethod,
        auth_instant_unix: u64,
    ) -> Result<ReauthTokenResponse, HubError> {
        validate_reauth_target(target)?;
        let raw = generate_random_bytes::<32>()?;
        let token = format!("{REAUTH_TOKEN_PREFIX}{}", encode_hex(&raw));
        let token_hash = compute_sha256(token.as_bytes());
        let hash_slice: &[u8] = &token_hash;
        let now = self.current_unix_secs();
        let expires_at_unix = now.saturating_add(REAUTH_TOKEN_TTL_SECS);

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin reauth tx: {err}")))?;
        // A locked-out user gets no token from any method; a success clears the counter.
        let locked_until = tx
            .query_opt(
                "SELECT locked_until_unix FROM reauth_failures WHERE user_id = $1 FOR UPDATE",
                &[&actor.user_id],
            )
            .await
            .map_err(map_pg_err)?
            .and_then(|r| r.get::<_, Option<i64>>(0));
        ensure_not_locked(locked_until, now)?;
        tx.execute(
            "DELETE FROM reauth_failures WHERE user_id = $1",
            &[&actor.user_id],
        )
        .await
        .map_err(map_pg_err)?;
        tx.execute(
            "INSERT INTO reauth_tokens (
                token_hash, user_id, commit_id, target_kind, target_state, reauth_method,
                auth_instant_unix, created_at_unix, expires_at_unix, consumed_at_unix
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, NULL)",
            &[
                &hash_slice,
                &actor.user_id,
                &target.commit_id,
                &target.target_kind.as_str(),
                &target.target_state.as_str(),
                &method.as_str(),
                &to_i64(auth_instant_unix),
                &to_i64(now),
                &to_i64(expires_at_unix),
            ],
        )
        .await
        .map_err(map_pg_err)?;
        let payload = serde_json::json!({
            "commit_id": target.commit_id,
            "target_kind": target.target_kind.as_str(),
            "target_state": target.target_state.as_str(),
            "reauth_method": method.as_str(),
            "auth_instant_unix": auth_instant_unix,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "STEP_UP_REAUTH_SUCCEEDED",
            &actor.user_id,
            actor_kind(actor),
            &payload,
            None,
            None,
            None,
        )
        .await?;
        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit reauth tx: {err}")))?;

        Ok(ReauthTokenResponse {
            reauth_token: token,
            reauth_method: method,
            expires_at_unix,
        })
    }

    /// Refuses a step-up attempt while `actor` is locked out.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::TooManyAttempts`] during a lockout, or [`HubError::Database`].
    pub(crate) async fn ensure_reauth_not_locked(
        &self,
        actor: &AuthenticatedPrincipal,
    ) -> Result<(), HubError> {
        let client = self.get_client().await?;
        let locked_until = client
            .query_opt(
                "SELECT locked_until_unix FROM reauth_failures WHERE user_id = $1",
                &[&actor.user_id],
            )
            .await
            .map_err(map_pg_err)?
            .and_then(|r| r.get::<_, Option<i64>>(0));
        ensure_not_locked(locked_until, self.current_unix_secs())
    }

    /// Records a failed step-up attempt in the audit ledger and the lockout counter.
    ///
    /// The [`MAX_REAUTH_FAILURES`]th failure within [`REAUTH_FAILURE_WINDOW_SECS`] locks
    /// `actor` out of every step-up method for [`REAUTH_LOCKOUT_SECS`].
    pub(crate) async fn audit_reauth_failure(
        &self,
        actor: &AuthenticatedPrincipal,
        method: ReauthMethod,
        reason: &str,
    ) -> Result<(), HubError> {
        let now = to_i64(self.current_unix_secs());
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin reauth audit tx: {err}")))?;
        let failures: i32 = tx
            .query_one(
                "INSERT INTO reauth_failures AS f (
                    user_id, failure_count, window_started_at_unix, locked_until_unix
                 ) VALUES ($1, 1, $2, NULL)
                 ON CONFLICT (user_id) DO UPDATE SET
                    failure_count = CASE WHEN f.window_started_at_unix + $3 <= $2
                                         THEN 1 ELSE f.failure_count + 1 END,
                    window_started_at_unix = CASE WHEN f.window_started_at_unix + $3 <= $2
                                                  THEN $2 ELSE f.window_started_at_unix END
                 RETURNING failure_count",
                &[&actor.user_id, &now, &to_i64(REAUTH_FAILURE_WINDOW_SECS)],
            )
            .await
            .map_err(map_pg_err)?
            .get(0);
        let locked_until = (failures >= MAX_REAUTH_FAILURES)
            .then(|| now.saturating_add(to_i64(REAUTH_LOCKOUT_SECS)));
        if let Some(until) = locked_until {
            tx.execute(
                "UPDATE reauth_failures
                 SET failure_count = 0, window_started_at_unix = $2, locked_until_unix = $3
                 WHERE user_id = $1",
                &[&actor.user_id, &now, &until],
            )
            .await
            .map_err(map_pg_err)?;
        }
        let payload = serde_json::json!({
            "reauth_method": method.as_str(),
            "reason": reason,
            "failure_count": failures,
            "locked_until_unix": locked_until,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "STEP_UP_REAUTH_FAILED",
            &actor.user_id,
            actor_kind(actor),
            &payload,
            None,
            None,
            None,
        )
        .await?;
        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit reauth audit tx: {err}")))
    }

    /// Re-authenticates `actor` with a local compliance credential.
    ///
    /// Break-glass administrators prove their break-glass password; other users prove
    /// their compliance PIN. Intended for air-gapped sites without an identity provider.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for a non-governed target state,
    /// [`HubError::Unauthorized`] if the credential is wrong or missing,
    /// [`HubError::TooManyAttempts`] after [`MAX_REAUTH_FAILURES`] failures until
    /// [`REAUTH_LOCKOUT_SECS`] elapse, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn reauth_local(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &LocalReauthRequest,
    ) -> Result<ReauthTokenResponse, HubError> {
        validate_reauth_target(&req.target)?;
        if req.password.is_empty() || req.password.len() > MAX_COMPLIANCE_SECRET_LEN {
            return Err(HubError::InvalidInput(
                "password length is out of range".to_owned(),
            ));
        }
        self.ensure_reauth_not_locked(actor).await?;
        let sql = if actor.is_break_glass {
            "SELECT password_salt, password_hash FROM break_glass_credentials WHERE user_id = $1"
        } else {
            "SELECT pin_salt, pin_hash FROM hub_user_compliance_pins WHERE user_id = $1"
        };
        let row = {
            let client = self.get_client().await?;
            client
                .query_opt(sql, &[&actor.user_id])
                .await
                .map_err(map_pg_err)?
        };
        let verified = match row {
            Some(row) => {
                let salt: [u8; 16] = row
                    .get::<_, Vec<u8>>(0)
                    .try_into()
                    .map_err(|_| HubError::Internal("stored salt length invalid".to_owned()))?;
                let hash: [u8; 32] = row
                    .get::<_, Vec<u8>>(1)
                    .try_into()
                    .map_err(|_| HubError::Internal("stored hash length invalid".to_owned()))?;
                verify_password_blocking(req.password.clone(), salt, hash).await?
            }
            None => false,
        };
        if !verified {
            self.audit_reauth_failure(actor, ReauthMethod::LocalCompliance, "invalid_credential")
                .await?;
            return Err(HubError::Unauthorized(
                "invalid compliance credential".to_owned(),
            ));
        }
        let now = self.current_unix_secs();
        self.issue_reauth_token(actor, &req.target, ReauthMethod::LocalCompliance, now)
            .await
    }

    /// Sets or rotates the local compliance PIN of `user_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Forbidden`] unless `actor` holds `ManageRbac` over every scope
    /// the target user is assigned to,
    /// [`HubError::InvalidInput`] for a PIN shorter than [`MIN_COMPLIANCE_PIN_LEN`],
    /// [`HubError::NotFound`] for an unknown user, or [`HubError::Database`] on failure.
    pub async fn set_compliance_pin(
        &self,
        actor: &AuthenticatedPrincipal,
        user_id: &str,
        req: &SetCompliancePinRequest,
    ) -> Result<(), HubError> {
        if !actor
            .assignments
            .iter()
            .any(|(role, _, _)| role.permits(RbacAction::ManageRbac))
        {
            return Err(HubError::Forbidden(
                "ManageRbac role required to set compliance PINs".to_owned(),
            ));
        }
        let pin_len = req.pin.chars().count();
        if pin_len < MIN_COMPLIANCE_PIN_LEN || req.pin.len() > MAX_COMPLIANCE_SECRET_LEN {
            return Err(HubError::InvalidInput(format!(
                "compliance PIN must contain at least {MIN_COMPLIANCE_PIN_LEN} characters"
            )));
        }
        let salt = generate_random_bytes::<16>()?;
        let hash = hash_password_blocking(req.pin.clone(), salt).await?;
        let salt_slice: &[u8] = &salt;
        let hash_slice: &[u8] = &hash;
        let now = now_rfc3339();

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin set pin tx: {err}")))?;
        let exists = tx
            .query_opt(
                "SELECT 1 FROM hub_users WHERE id = $1 AND is_break_glass = FALSE",
                &[&user_id],
            )
            .await
            .map_err(map_pg_err)?;
        if exists.is_none() {
            return Err(HubError::NotFound(format!(
                "non-break-glass user not found: {user_id}"
            )));
        }
        for target in target_user_scopes_in_tx(&tx, user_id).await? {
            if !is_authorized(&actor.assignments, RbacAction::ManageRbac, &target) {
                return Err(HubError::Forbidden(
                    "ManageRbac over every scope of the target user is required".to_owned(),
                ));
            }
        }
        tx.execute(
            "INSERT INTO hub_user_compliance_pins (user_id, pin_salt, pin_hash, rotated_at)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (user_id) DO UPDATE
             SET pin_salt = EXCLUDED.pin_salt, pin_hash = EXCLUDED.pin_hash,
                 rotated_at = EXCLUDED.rotated_at",
            &[&user_id, &salt_slice, &hash_slice, &now],
        )
        .await
        .map_err(map_pg_err)?;
        let payload = serde_json::json!({ "user_id": user_id }).to_string();
        append_audit_in_tx(
            &tx,
            "COMPLIANCE_PIN_SET",
            &actor.user_id,
            actor_kind(actor),
            &payload,
            None,
            None,
            None,
        )
        .await?;
        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit set pin tx: {err}")))
    }

    /// Resolves a fragment commit with its tenant scope, IR payload, and parent fragment.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the commit does not exist, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn get_fragment_commit_with_scope(
        &self,
        commit_id: &str,
    ) -> Result<(FragmentCommitRecord, ScopeTarget, Vec<u8>), HubError> {
        let client = self.get_client().await?;
        let r = client
            .query_opt(
                "SELECT c.id, c.fragment_id, c.parent_commit_id, c.content_hash,
                        c.lifecycle_state, c.author_id, c.commit_message, c.created_at,
                        f.tenant_id, c.ir_payload
                 FROM fragment_commits c
                 JOIN fragments f ON f.id = c.fragment_id
                 WHERE c.id = $1",
                &[&commit_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("fragment commit not found: {commit_id}")))?;
        let hash: Vec<u8> = r.get(3);
        let record = FragmentCommitRecord {
            id: r.get(0),
            fragment_id: r.get(1),
            parent_commit_id: r.get(2),
            content_hash_hex: encode_hex(&hash),
            lifecycle_state: LifecycleState::parse(r.get::<_, &str>(4))?,
            author_id: r.get(5),
            commit_message: r.get(6),
            created_at: r.get(7),
        };
        let scope = ScopeTarget::tenant(r.get::<_, String>(8));
        Ok((record, scope, r.get(9)))
    }

    /// Transitions a Master Fragment commit across the 4-state lifecycle.
    ///
    /// Governed transitions follow the same Four-Eyes rules as template commits.
    /// Approval activates the commit on its fragment.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`], [`HubError::Conflict`] for an invalid transition or an
    /// unapproved transitive dependency, [`HubError::Forbidden`] for self-approval or a
    /// missing role, [`HubError::InvalidInput`] for an invalid governed request,
    /// [`HubError::Unauthorized`] for a missing, expired, or replayed re-authentication
    /// token, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn transition_fragment_commit(
        &self,
        actor: &AuthenticatedPrincipal,
        commit_id: &str,
        req: &TransitionTemplateCommitRequest,
    ) -> Result<FragmentCommitRecord, HubError> {
        let (current, scope, ir_payload) = self.get_fragment_commit_with_scope(commit_id).await?;
        let from = current.lifecycle_state;
        let governed = authorize_transition(actor, from, req, &current.author_id, &scope)?;
        let tenant_id = scope
            .tenant_id
            .clone()
            .ok_or_else(|| HubError::Internal("fragment missing tenant_id".to_owned()))?;

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin fragment transition tx: {err}")))?;
        if req.target_state == LifecycleState::ApprovedProd
            && let Some(blocking) = first_unapproved_dependency_in_tx(&tx, commit_id, false).await?
        {
            return Err(HubError::Conflict(format!(
                "transitive fragment commit {blocking} is not APPROVED_PROD"
            )));
        }
        let to = req.target_state;
        let updated = tx
            .execute(
                "UPDATE fragment_commits SET lifecycle_state = $2
                 WHERE id = $1 AND lifecycle_state = $3",
                &[&commit_id, &to.as_str(), &from.as_str()],
            )
            .await
            .map_err(map_pg_err)?;
        if updated != 1 {
            return Err(HubError::Conflict(
                "fragment commit changed state concurrently".to_owned(),
            ));
        }
        update_fragment_state_in_tx(&tx, &current.fragment_id, commit_id, to).await?;

        let recorded = match &governed {
            Some(g) => Some(
                self.record_governed_decision_in_tx(
                    &tx,
                    actor,
                    &GovernedCommit {
                        kind: ApprovalTargetKind::FragmentCommit,
                        target_id: &current.fragment_id,
                        commit_id,
                        tenant_id: &tenant_id,
                        site_id: None,
                        ir_payload: &ir_payload,
                        target_state: to,
                    },
                    g,
                )
                .await?,
            ),
            None => None,
        };

        let payload = transition_audit_payload(
            "fragment_id",
            &current.fragment_id,
            commit_id,
            from,
            req,
            governed.as_ref(),
            recorded.as_ref(),
        );
        append_audit_in_tx(
            &tx,
            "FRAGMENT_LIFECYCLE_TRANSITIONED",
            &actor.user_id,
            actor_kind(actor),
            &payload,
            Some(&tenant_id),
            None,
            None,
        )
        .await?;
        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit fragment transition tx: {err}")))?;

        Ok(FragmentCommitRecord {
            lifecycle_state: to,
            ..current
        })
    }
}

/// Builds the JSON audit payload of a lifecycle transition.
pub(crate) fn transition_audit_payload(
    parent_key: &str,
    parent_id: &str,
    commit_id: &str,
    from: LifecycleState,
    req: &TransitionTemplateCommitRequest,
    governed: Option<&GovernedRequest>,
    recorded: Option<&RecordedApproval>,
) -> String {
    let mut payload = serde_json::json!({
        parent_key: parent_id,
        "commit_id": commit_id,
        "from_state": from.as_str(),
        "to_state": req.target_state.as_str(),
        "reason": req.reason,
    });
    if let (Some(g), Some(r), Some(obj)) = (governed, recorded, payload.as_object_mut()) {
        obj.insert("approval_id".to_owned(), r.approval_id.clone().into());
        obj.insert(
            "signature_meaning".to_owned(),
            g.signature_meaning.as_str().into(),
        );
        obj.insert("approver_role".to_owned(), g.approver_role.clone().into());
        obj.insert("reauth_method".to_owned(), r.reauth_method.as_str().into());
        obj.insert("key_id".to_owned(), r.key_id.clone().into());
    }
    payload.to_string()
}

fn parse_target_kind(value: &str) -> Result<ApprovalTargetKind, HubError> {
    match value {
        "TEMPLATE_COMMIT" => Ok(ApprovalTargetKind::TemplateCommit),
        "FRAGMENT_COMMIT" => Ok(ApprovalTargetKind::FragmentCommit),
        other => Err(HubError::Internal(format!(
            "unknown stored target_kind: {other}"
        ))),
    }
}

impl HubStore {
    /// Stores a single-use `IdP` step-up challenge bound to `actor` and `target`.
    pub(crate) async fn create_reauth_challenge(
        &self,
        challenge_id: &str,
        provider_id: &str,
        actor: &AuthenticatedPrincipal,
        target: &ReauthTarget,
        method: ReauthMethod,
    ) -> Result<(), HubError> {
        let now = self.current_unix_secs();
        let client = self.get_client().await?;
        client
            .execute(
                "INSERT INTO reauth_challenges (
                    challenge_id, provider_id, user_id, commit_id, target_kind, target_state,
                    reauth_method, created_at_unix, expires_at_unix, consumed_at_unix
                 ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, NULL)",
                &[
                    &challenge_id,
                    &provider_id,
                    &actor.user_id,
                    &target.commit_id,
                    &target.target_kind.as_str(),
                    &target.target_state.as_str(),
                    &method.as_str(),
                    &to_i64(now),
                    &to_i64(now.saturating_add(REAUTH_CHALLENGE_TTL_SECS)),
                ],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(())
    }

    /// Atomically consumes an unexpired step-up challenge owned by `actor`.
    ///
    /// Returns the bound target and the challenge creation time in Unix seconds.
    pub(crate) async fn consume_reauth_challenge(
        &self,
        challenge_id: &str,
        provider_id: &str,
        actor: &AuthenticatedPrincipal,
        method: ReauthMethod,
    ) -> Result<(ReauthTarget, u64), HubError> {
        let now = to_i64(self.current_unix_secs());
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "UPDATE reauth_challenges
                 SET consumed_at_unix = $1
                 WHERE challenge_id = $2 AND provider_id = $3 AND user_id = $4
                   AND reauth_method = $5 AND consumed_at_unix IS NULL
                   AND expires_at_unix > $1
                 RETURNING commit_id, target_kind, target_state, created_at_unix",
                &[
                    &now,
                    &challenge_id,
                    &provider_id,
                    &actor.user_id,
                    &method.as_str(),
                ],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| {
                HubError::Unauthorized(
                    "invalid, expired, or already-used re-authentication challenge".to_owned(),
                )
            })?;
        let target = ReauthTarget {
            commit_id: row.get(0),
            target_kind: parse_target_kind(row.get::<_, &str>(1))?,
            target_state: LifecycleState::parse(row.get::<_, &str>(2))?,
        };
        let created = u64::try_from(row.get::<_, i64>(3)).unwrap_or(0);
        Ok((target, created))
    }

    /// Requires the `IdP` subject of a step-up login to be linked to `actor`.
    pub(crate) async fn require_sso_identity_binding(
        &self,
        actor: &AuthenticatedPrincipal,
        identity: &SsoAuthenticatedIdentity,
    ) -> Result<(), HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT user_id FROM sso_identities
                 WHERE provider_id = $1 AND external_subject = $2",
                &[&identity.provider_id, &identity.external_subject],
            )
            .await
            .map_err(map_pg_err)?;
        match row {
            Some(row) if row.get::<_, String>(0) == actor.user_id => Ok(()),
            _ => Err(HubError::Unauthorized(
                "step-up identity is not linked to the authenticated user".to_owned(),
            )),
        }
    }
}

pub(crate) fn validate_reauth_target(target: &ReauthTarget) -> Result<(), HubError> {
    if target.commit_id.trim().is_empty() {
        return Err(HubError::InvalidInput(
            "commit_id must not be empty".to_owned(),
        ));
    }
    if expected_signature_meaning(target.target_state).is_none() {
        return Err(HubError::InvalidInput(format!(
            "target_state {} is not a governed transition target",
            target.target_state
        )));
    }
    Ok(())
}
