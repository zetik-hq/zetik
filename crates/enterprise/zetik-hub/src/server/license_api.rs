//! Hub `.zlic` license REST routes: status, upload, Fountain Code frames, delegations, re-bind.

// Rust guideline compliant 2026-12-11

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use zetik_license::{MAX_DELEGATION_CERT_BYTES, MAX_FOUNTAIN_FRAME_CHARS, MAX_ZLIC_BYTES};

use super::{ApiError, AuthenticatedPrincipal, HubAppState, authenticate, require_rbac};
use crate::error::HubError;
use crate::license::{HubLicense, HubLicenseView};
use crate::rbac::{RbacAction, ScopeTarget};

/// Largest accepted Fountain Code frame body: one QR payload plus a line ending.
const MAX_FOUNTAIN_FRAME_BYTES: usize = MAX_FOUNTAIN_FRAME_CHARS + 2;

pub(super) fn routes() -> Router<HubAppState> {
    Router::new()
        .route("/api/v1/license", get(handle_license_status))
        .route(
            "/api/v1/license/zlic",
            post(handle_upload_zlic).layer(DefaultBodyLimit::max(MAX_ZLIC_BYTES)),
        )
        .route(
            "/api/v1/license/fountain/frames",
            post(handle_fountain_frame).layer(DefaultBodyLimit::max(MAX_FOUNTAIN_FRAME_BYTES)),
        )
        .route("/api/v1/license/fountain", delete(handle_reset_fountain))
        .route(
            "/api/v1/license/delegations",
            post(handle_import_delegation).layer(DefaultBodyLimit::max(MAX_DELEGATION_CERT_BYTES)),
        )
        .route("/api/v1/license/rebind", post(handle_rebind))
}

/// Authenticates a `SuperAdmin` and returns the attached license runtime.
async fn license_admin(
    state: &HubAppState,
    headers: &HeaderMap,
) -> Result<(AuthenticatedPrincipal, Arc<HubLicense>), ApiError> {
    let principal = authenticate(state, headers).await?;
    require_rbac(
        &principal,
        RbacAction::ManageTenants,
        &ScopeTarget::global(),
    )?;
    let license = state.store.license().cloned().ok_or_else(|| {
        ApiError(HubError::Forbidden(
            "this Hub runs without a .zlic license runtime".to_owned(),
        ))
    })?;
    Ok((principal, license))
}

async fn handle_license_status(
    State(state): State<HubAppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let _principal = authenticate(&state, &headers).await?;
    let view = match state.store.license() {
        Some(license) => license.view().await?,
        None => HubLicenseView::unconfigured(),
    };
    Ok(Json(view))
}

async fn handle_upload_zlic(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let (principal, license) = license_admin(&state, &headers).await?;
    let view = license
        .install_license(body.to_vec(), &principal.user_id)
        .await?;
    Ok(Json(view))
}

async fn handle_fountain_frame(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let (principal, license) = license_admin(&state, &headers).await?;
    let frame = std::str::from_utf8(&body).map_err(|_| {
        ApiError(HubError::InvalidInput(
            "Fountain Code frame must be UTF-8 text".to_owned(),
        ))
    })?;
    // A Base45 payload may end with a significant space: drop line breaks only.
    let response = license
        .push_fountain_frame(frame.trim_end_matches(['\r', '\n']), &principal.user_id)
        .await?;
    Ok(Json(response))
}

async fn handle_reset_fountain(
    State(state): State<HubAppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let (_principal, license) = license_admin(&state, &headers).await?;
    license.reset_fountain();
    Ok(StatusCode::NO_CONTENT)
}

async fn handle_import_delegation(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let (principal, license) = license_admin(&state, &headers).await?;
    let response = license
        .import_delegation(body.to_vec(), &principal.user_id)
        .await?;
    Ok((StatusCode::CREATED, Json(response)))
}

async fn handle_rebind(
    State(state): State<HubAppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let (principal, license) = license_admin(&state, &headers).await?;
    let view = license.rebind_fingerprint(&principal.user_id).await?;
    Ok(Json(view))
}
