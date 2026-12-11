//! Sanitary Inspection REST routes: lot or SSCC search and the sealed `PDF/A-2b` dossier.

// Rust guideline compliant 2026-12-11

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};

use super::{ApiError, HubAppState, authenticate};
use crate::inspection::InspectionSearchQuery;
use crate::store::encode_hex;

/// Response header carrying the hex composite PQC seal of the dossier PDF.
const SIGNATURE_HEADER: &str = "x-zetik-compliance-signature";
/// Response header naming the Compliance PQC Authority Key that sealed the dossier.
const KEY_ID_HEADER: &str = "x-zetik-compliance-key-id";

pub(super) fn routes() -> Router<HubAppState> {
    Router::new()
        .route(
            "/api/v1/compliance/inspection/search",
            get(handle_inspection_search),
        )
        .route(
            "/api/v1/compliance/inspection/{entry_id}/dossier.pdf",
            get(handle_inspection_dossier),
        )
}

async fn handle_inspection_search(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Query(query): Query<InspectionSearchQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    // The store enforces RBAC per record scope.
    let response = state
        .store
        .search_print_inspection(&principal, &query)
        .await?;
    Ok(Json(response))
}

async fn handle_inspection_dossier(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(entry_id): Path<String>,
) -> Result<Response, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let dossier = state
        .store
        .inspection_dossier(&principal, &entry_id)
        .await?;
    let signature = encode_hex(&dossier.sealed.signature().to_bytes());
    let mut response = dossier.sealed.pdf_bytes().to_vec().into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/pdf"),
    );
    response_headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"dossier.pdf\""),
    );
    // Hex and key identifiers are visible ASCII; a failed conversion only drops the header.
    if let Ok(value) = HeaderValue::from_str(&signature) {
        response_headers.insert(SIGNATURE_HEADER, value);
    }
    if let Ok(value) = HeaderValue::from_str(&dossier.key_id) {
        response_headers.insert(KEY_ID_HEADER, value);
    }
    Ok(response)
}
