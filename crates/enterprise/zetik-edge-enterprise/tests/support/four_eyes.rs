//! Four-Eyes approval helpers shared by the Hub-backed end-to-end tests.
//!
//! Governed lifecycle transitions require a `QUALITY_APPROVER` who is not the commit
//! author and a fresh single-use step-up token. These helpers provision such an approver
//! with a local compliance PIN and drive templates and fragments to `APPROVED_PROD`.

use zetik_hub::{
    ApprovalTargetKind, AuthenticatedPrincipal, CreateRbacAssignmentRequest, CreateUserRequest,
    HubStore, LifecycleState, LocalReauthRequest, ReauthTarget, Role, ScopeType,
    SetCompliancePinRequest, SignatureMeaning, TransitionTemplateCommitRequest,
};

/// Test-only compliance PIN for the provisioned approver; not a real credential.
const APPROVER_PIN: &str = "e2e-approver-pin";

/// Returns a break-glass author principal holding a global `SUPER_ADMIN` grant.
pub fn author_principal(user_id: &str, username: &str) -> AuthenticatedPrincipal {
    AuthenticatedPrincipal {
        user_id: user_id.to_owned(),
        username: username.to_owned(),
        session_id: format!("ses_{user_id}"),
        is_break_glass: true,
        assignments: vec![(Role::SuperAdmin, ScopeType::Global, "*".to_owned())],
    }
}

/// Creates a global `QUALITY_APPROVER` user with a compliance PIN and returns its principal.
pub async fn provision_approver(
    store: &HubStore,
    admin: &AuthenticatedPrincipal,
    username: &str,
) -> AuthenticatedPrincipal {
    let user = store
        .create_user(
            admin,
            &CreateUserRequest {
                username: username.to_owned(),
                display_name: "E2E Quality Approver".to_owned(),
                email: None,
            },
        )
        .await
        .expect("create approver user");
    store
        .create_rbac_assignment(
            admin,
            &CreateRbacAssignmentRequest {
                user_id: user.id.clone(),
                role: Role::QualityApprover,
                scope_type: ScopeType::Global,
                scope_id: "*".to_owned(),
            },
        )
        .await
        .expect("grant QUALITY_APPROVER");
    store
        .set_compliance_pin(
            admin,
            &user.id,
            &SetCompliancePinRequest {
                pin: APPROVER_PIN.to_owned(),
            },
        )
        .await
        .expect("set approver compliance PIN");
    AuthenticatedPrincipal {
        user_id: user.id.clone(),
        username: username.to_owned(),
        session_id: format!("ses_{}", user.id),
        is_break_glass: false,
        assignments: vec![(Role::QualityApprover, ScopeType::Global, "*".to_owned())],
    }
}

/// Builds a governed `QA_REVIEW -> APPROVED_PROD` request with a fresh step-up token.
async fn approval_request(
    store: &HubStore,
    approver: &AuthenticatedPrincipal,
    commit_id: &str,
    target_kind: ApprovalTargetKind,
) -> TransitionTemplateCommitRequest {
    let token = store
        .reauth_local(
            approver,
            &LocalReauthRequest {
                target: ReauthTarget {
                    commit_id: commit_id.to_owned(),
                    target_kind,
                    target_state: LifecycleState::ApprovedProd,
                },
                password: APPROVER_PIN.to_owned(),
            },
        )
        .await
        .expect("local step-up re-authentication");
    TransitionTemplateCommitRequest {
        target_state: LifecycleState::ApprovedProd,
        reason: Some("E2E release validated".to_owned()),
        signature_meaning: Some(SignatureMeaning::ApprovedForProduction),
        reauth_token: Some(token.reauth_token),
    }
}

/// Returns a non-governed `DRAFT -> QA_REVIEW` submission request.
pub fn submit_request() -> TransitionTemplateCommitRequest {
    TransitionTemplateCommitRequest {
        target_state: LifecycleState::QaReview,
        reason: Some("ready for QA".to_owned()),
        signature_meaning: None,
        reauth_token: None,
    }
}

/// Submits a fragment commit to QA and approves it as `approver`.
pub async fn approve_fragment_commit(
    store: &HubStore,
    author: &AuthenticatedPrincipal,
    approver: &AuthenticatedPrincipal,
    commit_id: &str,
) {
    store
        .transition_fragment_commit(author, commit_id, &submit_request())
        .await
        .expect("submit fragment commit to QA_REVIEW");
    let req = approval_request(
        store,
        approver,
        commit_id,
        ApprovalTargetKind::FragmentCommit,
    )
    .await;
    store
        .transition_fragment_commit(approver, commit_id, &req)
        .await
        .expect("approve fragment commit");
}

/// Submits a template commit to QA as `author` and approves it as `approver`.
pub async fn release_template_commit(
    store: &HubStore,
    author: &AuthenticatedPrincipal,
    approver: &AuthenticatedPrincipal,
    commit_id: &str,
) {
    store
        .transition_template_commit(author, commit_id, &submit_request())
        .await
        .expect("submit template commit to QA_REVIEW");
    approve_template_commit(store, approver, commit_id).await;
}

/// Approves a template commit already in `QA_REVIEW` as `approver`.
pub async fn approve_template_commit(
    store: &HubStore,
    approver: &AuthenticatedPrincipal,
    commit_id: &str,
) {
    let req = approval_request(
        store,
        approver,
        commit_id,
        ApprovalTargetKind::TemplateCommit,
    )
    .await;
    store
        .transition_template_commit(approver, commit_id, &req)
        .await
        .expect("approve template commit");
}
