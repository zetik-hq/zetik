//! Master Fragment authoring REST routes: fragments, fragment commits, and template
//! commit dependencies on fragment commits.

// Rust guideline compliant 2026-12-11

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use super::{ApiError, HubAppState, authenticate, require_rbac};
use crate::error::HubError;
use crate::models::{CreateFragmentCommitRequest, CreateFragmentRequest, LifecycleState};
use crate::rbac::{RbacAction, ScopeTarget};

pub(super) fn routes() -> Router<HubAppState> {
    Router::new()
        .route(
            "/api/v1/tenants/{tenant_id}/fragments",
            get(handle_list_fragments).post(handle_create_fragment),
        )
        .route(
            "/api/v1/fragments/{fragment_id}/commits",
            get(handle_list_fragment_commits).post(handle_create_fragment_commit),
        )
        .route(
            "/api/v1/template-commits/{commit_id}/fragment-dependencies",
            post(handle_attach_template_fragment_dependency),
        )
}

async fn handle_list_fragments(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(tenant_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(
        &principal,
        RbacAction::ReadTemplates,
        &ScopeTarget::tenant(tenant_id.clone()),
    )?;
    Ok(Json(state.store.list_fragments(&tenant_id).await?))
}

async fn handle_create_fragment(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(tenant_id): Path<String>,
    Json(req): Json<CreateFragmentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(
        &principal,
        RbacAction::ManageTemplates,
        &ScopeTarget::tenant(tenant_id.clone()),
    )?;
    // Resolve the tenant first so an unknown tenant is a 404, not a foreign-key error.
    state.store.get_tenant(&tenant_id).await?;
    let fragment = state.store.create_fragment(&tenant_id, &req).await?;
    Ok((StatusCode::CREATED, Json(fragment)))
}

async fn handle_list_fragment_commits(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(fragment_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let fragment = state.store.get_fragment(&fragment_id).await?;
    require_rbac(
        &principal,
        RbacAction::ReadTemplates,
        &ScopeTarget::tenant(fragment.tenant_id),
    )?;
    Ok(Json(state.store.list_fragment_commits(&fragment_id).await?))
}

/// Body of `POST /api/v1/fragments/{fragment_id}/commits`.
#[derive(Deserialize)]
struct CreateFragmentCommitHttpRequest {
    parent_commit_id: Option<String>,
    ir_payload: String,
    commit_message: Option<String>,
}

async fn handle_create_fragment_commit(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(fragment_id): Path<String>,
    Json(req): Json<CreateFragmentCommitHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let fragment = state.store.get_fragment(&fragment_id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageTemplates,
        &ScopeTarget::tenant(fragment.tenant_id),
    )?;
    // Only a Four-Eyes approval activates a fragment commit; authoring never does.
    let commit = state
        .store
        .create_fragment_commit(
            &principal,
            &fragment_id,
            &CreateFragmentCommitRequest {
                parent_commit_id: req.parent_commit_id,
                ir_payload: req.ir_payload,
                commit_message: req.commit_message,
                activate: false,
            },
        )
        .await?;
    Ok((StatusCode::CREATED, Json(commit)))
}

/// Body of `POST /api/v1/template-commits/{commit_id}/fragment-dependencies`.
#[derive(Deserialize)]
struct AttachFragmentDependencyRequest {
    fragment_commit_id: String,
    alias: String,
}

async fn handle_attach_template_fragment_dependency(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(commit_id): Path<String>,
    Json(req): Json<AttachFragmentDependencyRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let (template_commit, template_scope) = state
        .store
        .get_template_commit_with_scope(&commit_id)
        .await?;
    require_rbac(&principal, RbacAction::ManageTemplates, &template_scope)?;
    if template_commit.lifecycle_state != LifecycleState::Draft {
        return Err(HubError::Conflict(format!(
            "template commit {commit_id} is {}; only DRAFT commits accept fragment dependencies",
            template_commit.lifecycle_state
        ))
        .into());
    }
    let (_, fragment_scope, _) = state
        .store
        .get_fragment_commit_with_scope(&req.fragment_commit_id)
        .await?;
    if fragment_scope.tenant_id != template_scope.tenant_id {
        return Err(HubError::Forbidden(
            "a template commit may only depend on fragments of its own tenant".to_owned(),
        )
        .into());
    }
    state
        .store
        .attach_template_fragment_dependency(&commit_id, &req.fragment_commit_id, &req.alias)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
