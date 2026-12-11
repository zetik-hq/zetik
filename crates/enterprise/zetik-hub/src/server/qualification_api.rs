//! IQ/OQ qualification and SBOM REST routes.
//!
//! Every route authenticates and checks RBAC before it parses the body. Hashing,
//! signing, and SBOM verification run on the blocking thread pool.

// Rust guideline compliant 2026-12-11

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use zetik_compliance::{EMBEDDED_SBOM, verify_sbom};
use zetik_crypto::compute_content_hash;

use super::{ApiError, HubAppState, authenticate, require_rbac};
use crate::error::HubError;
use crate::rbac::{RbacAction, ScopeTarget};

pub(super) fn routes() -> Router<HubAppState> {
    Router::new()
        .route("/api/v1/compliance/qualification/iq", post(handle_run_iq))
        .route("/api/v1/compliance/qualification/oq", post(handle_run_oq))
        .route("/api/v1/compliance/sbom", get(handle_export_sbom))
        .route("/api/v1/compliance/sbom/verify", post(handle_verify_sbom))
}

/// Tenant whose WORM archive receives the sealed qualification report.
#[derive(Deserialize)]
struct QualificationRequest {
    tenant_id: String,
}

/// Detached SBOM bundle submitted for verification.
#[derive(Deserialize)]
struct SbomVerifyRequest {
    sbom_base64: String,
    envelope_base64: String,
}

fn parse_json<T: DeserializeOwned>(body: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(body)
        .map_err(|err| ApiError(HubError::InvalidInput(format!("invalid JSON body: {err}"))))
}

fn decode_base64(field: &str, value: &str) -> Result<Vec<u8>, ApiError> {
    BASE64_STANDARD.decode(value.trim()).map_err(|err| {
        ApiError(HubError::InvalidInput(format!(
            "{field} is not base64: {err}"
        )))
    })
}

async fn authorize_run(
    state: &HubAppState,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<(crate::store::AuthenticatedPrincipal, String), ApiError> {
    let principal = authenticate(state, headers).await?;
    let req: QualificationRequest = parse_json(body)?;
    let tenant_id = req.tenant_id.trim().to_owned();
    if tenant_id.is_empty() {
        return Err(ApiError(HubError::InvalidInput(
            "tenant_id is required".to_owned(),
        )));
    }
    require_rbac(
        &principal,
        RbacAction::RunQualification,
        &ScopeTarget::tenant(tenant_id.clone()),
    )?;
    Ok((principal, tenant_id))
}

async fn handle_run_iq(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let (principal, tenant_id) = authorize_run(&state, &headers, &body).await?;
    let run = state
        .store
        .run_installation_qualification(&principal, &tenant_id)
        .await?;
    Ok(Json(run))
}

async fn handle_run_oq(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let (principal, tenant_id) = authorize_run(&state, &headers, &body).await?;
    let run = state
        .store
        .run_operational_qualification(&principal, &tenant_id)
        .await?;
    Ok(Json(run))
}

async fn handle_export_sbom(
    State(state): State<HubAppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(
        &principal,
        RbacAction::ReadAuditLedger,
        &ScopeTarget::global(),
    )?;
    let signer = std::sync::Arc::clone(&state.store.compliance_signer);
    let sbom = EMBEDDED_SBOM;
    let envelope = tokio::task::spawn_blocking(move || signer.sign_sbom(sbom))
        .await
        .map_err(|err| {
            ApiError(HubError::Internal(format!(
                "SBOM signing task failed: {err}"
            )))
        })?
        .map_err(|err| ApiError(HubError::Internal(format!("sign SBOM: {err}"))))?;
    let verifying_key = state.store.compliance_signer.sbom_verifying_key();
    Ok(Json(serde_json::json!({
        "format": "CycloneDX",
        "spec_version": "1.6",
        "sbom_sha512": compute_content_hash(sbom).to_string(),
        "sbom_base64": BASE64_STANDARD.encode(sbom),
        "envelope_base64": BASE64_STANDARD.encode(envelope.to_bytes()),
        "verifying_key_base64": BASE64_STANDARD.encode(verifying_key.to_bytes()),
    })))
}

async fn handle_verify_sbom(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(
        &principal,
        RbacAction::ReadAuditLedger,
        &ScopeTarget::global(),
    )?;
    let req: SbomVerifyRequest = parse_json(&body)?;
    let sbom = decode_base64("sbom_base64", &req.sbom_base64)?;
    let envelope = decode_base64("envelope_base64", &req.envelope_base64)?;
    let verifying_key = state.store.compliance_signer.sbom_verifying_key();
    let verdict =
        tokio::task::spawn_blocking(move || verify_sbom(&sbom, &envelope, &verifying_key))
            .await
            .map_err(|err| {
                ApiError(HubError::Internal(format!(
                    "SBOM verification task failed: {err}"
                )))
            })?;
    let status = if verdict.is_valid() {
        StatusCode::OK
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };
    Ok((status, Json(verdict)))
}
