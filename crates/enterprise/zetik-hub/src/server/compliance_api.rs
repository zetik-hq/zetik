//! Four-Eyes compliance REST routes: commit payloads, structural diffs, fragment
//! lifecycle transitions, and step-up re-authentication.

// Rust guideline compliant 2026-12-11

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;

use super::{ApiError, HubAppState, authenticate, require_rbac};
use crate::four_eyes::{LocalReauthRequest, ReauthTarget, SetCompliancePinRequest};
use crate::models::TransitionTemplateCommitRequest;
use crate::rbac::{RbacAction, ScopeTarget};
use crate::sso_ldap::LdapLoginRequest;
use crate::sso_oidc::OidcCallbackRequest;
use crate::sso_saml::SamlAcsRequest;

pub(super) fn routes() -> Router<HubAppState> {
    Router::new()
        .route(
            "/api/v1/template-commits/{commit_id}",
            get(handle_get_template_commit_payload),
        )
        .route(
            "/api/v1/templates/{template_id}/diff",
            get(handle_template_diff),
        )
        .route(
            "/api/v1/fragment-commits/{commit_id}",
            get(handle_get_fragment_commit_payload),
        )
        .route(
            "/api/v1/fragment-commits/{commit_id}/transition",
            post(handle_transition_fragment_commit),
        )
        .route("/api/v1/reauth/local", post(handle_reauth_local))
        .route(
            "/api/v1/reauth/oidc/{provider_id}/begin",
            post(handle_reauth_oidc_begin),
        )
        .route(
            "/api/v1/reauth/oidc/{provider_id}/complete",
            post(handle_reauth_oidc_complete),
        )
        .route(
            "/api/v1/reauth/saml/{provider_id}/begin",
            post(handle_reauth_saml_begin),
        )
        .route(
            "/api/v1/reauth/saml/{provider_id}/complete",
            post(handle_reauth_saml_complete),
        )
        .route(
            "/api/v1/reauth/ldap/{provider_id}",
            post(handle_reauth_ldap),
        )
        .route(
            "/api/v1/users/{user_id}/compliance-pin",
            put(handle_set_compliance_pin),
        )
}

async fn handle_get_template_commit_payload(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(commit_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let (payload, scope) = state.store.get_template_commit_payload(&commit_id).await?;
    require_rbac(&principal, RbacAction::ReadTemplates, &scope)?;
    Ok(Json(payload))
}

#[derive(Deserialize)]
struct DiffQuery {
    from: String,
    to: String,
}

async fn handle_template_diff(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(template_id): Path<String>,
    Query(query): Query<DiffQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let tpl = state.store.get_template(&template_id).await?;
    let target = ScopeTarget {
        tenant_id: Some(tpl.tenant_id.clone()),
        site_id: tpl.site_id.clone(),
        line_id: tpl.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ReadTemplates, &target)?;
    let diff = state
        .store
        .template_compliance_diff(&template_id, &query.from, &query.to)
        .await?;
    Ok(Json(diff))
}

async fn handle_get_fragment_commit_payload(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(commit_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let (payload, scope) = state.store.get_fragment_commit_payload(&commit_id).await?;
    require_rbac(&principal, RbacAction::ReadTemplates, &scope)?;
    Ok(Json(payload))
}

async fn handle_transition_fragment_commit(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(commit_id): Path<String>,
    Json(req): Json<TransitionTemplateCommitRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    // The store enforces RBAC, Four-Eyes separation, and step-up re-authentication.
    let updated = state
        .store
        .transition_fragment_commit(&principal, &commit_id, &req)
        .await?;
    Ok(Json(updated))
}

async fn handle_reauth_local(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Json(req): Json<LocalReauthRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let token = state.store.reauth_local(&principal, &req).await?;
    Ok(Json(token))
}

async fn handle_reauth_oidc_begin(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Json(target): Json<ReauthTarget>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let resp = state
        .store
        .begin_oidc_reauth(&principal, &provider_id, &target)
        .await?;
    Ok(Json(resp))
}

async fn handle_reauth_oidc_complete(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Json(req): Json<OidcCallbackRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let token = state
        .store
        .complete_oidc_reauth(&principal, &provider_id, &req)
        .await?;
    Ok(Json(token))
}

async fn handle_reauth_saml_begin(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Json(target): Json<ReauthTarget>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let resp = state
        .store
        .begin_saml_reauth(&principal, &provider_id, &target)
        .await?;
    Ok(Json(resp))
}

async fn handle_reauth_saml_complete(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Json(req): Json<SamlAcsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let token = state
        .store
        .complete_saml_reauth(&principal, &provider_id, &req)
        .await?;
    Ok(Json(token))
}

/// LDAP step-up body: the bound target plus directory credentials.
#[derive(Deserialize)]
struct LdapReauthHttpRequest {
    #[serde(flatten)]
    target: ReauthTarget,
    #[serde(flatten)]
    credentials: LdapLoginRequest,
}

async fn handle_reauth_ldap(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Json(req): Json<LdapReauthHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let token = state
        .store
        .reauth_ldap(&principal, &provider_id, &req.target, &req.credentials)
        .await?;
    Ok(Json(token))
}

async fn handle_set_compliance_pin(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(req): Json<SetCompliancePinRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    state
        .store
        .set_compliance_pin(&principal, &user_id, &req)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
