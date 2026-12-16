//! Axum REST handlers for the Station prompt on paused RFID labels.

// Rust guideline compliant 2026-12-09

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::auth::ApiKeyScope;
use crate::rfid::PausedRfidJobSummary;
use crate::rfid_reconcile::{RfidDecision, RfidOperatorDecision, RfidPendingDecision};
use crate::server::{ApiResult, EdgeServer, PrintJobResponse, resume_paused_rfid_job_impl};

/// Optional pool filter for `GET /api/v1/rfid/paused-jobs`.
#[derive(Debug, Default, Deserialize)]
struct PausedJobsQuery {
    pool_id: Option<String>,
}

/// Operator answer posted to `POST /api/v1/rfid/decisions/{decision_id}`.
#[derive(Debug, Clone, Copy, Deserialize)]
struct RfidDecisionRequest {
    decision: RfidDecision,
}

/// Acknowledgement returned once the paused job received the answer.
#[derive(Debug, Clone, Serialize)]
struct RfidDecisionResponse {
    decision_id: String,
    decision: RfidDecision,
    actor_id: String,
}

/// Attaches the RFID decision and paused-job resume routes.
pub(crate) fn with_rfid_decision_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router
        .route("/api/v1/rfid/decisions", get(list_rfid_decisions_handler))
        .route(
            "/api/v1/rfid/decisions/{decision_id}",
            post(resolve_rfid_decision_handler),
        )
        .route(
            "/api/v1/rfid/paused-jobs",
            get(list_paused_rfid_jobs_handler),
        )
        .route(
            "/api/v1/jobs/{job_id}/resume",
            post(resume_paused_rfid_job_handler),
        )
}

const DECISION_SCOPES: [ApiKeyScope; 3] = [
    ApiKeyScope::Station,
    ApiKeyScope::Supervise,
    ApiKeyScope::Admin,
];

async fn list_rfid_decisions_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<RfidPendingDecision>>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&DECISION_SCOPES)?;
    Ok(Json(server.rfid_reconciler().pending()))
}

async fn resolve_rfid_decision_handler(
    State(server): State<EdgeServer>,
    Path(decision_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<RfidDecisionRequest>,
) -> ApiResult<Json<RfidDecisionResponse>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&DECISION_SCOPES)?;
    server
        .resolve_rfid_decision(
            &decision_id,
            RfidOperatorDecision {
                decision: req.decision,
                actor_id: principal.actor_id.clone(),
            },
        )
        .await?;
    Ok(Json(RfidDecisionResponse {
        decision_id,
        decision: req.decision,
        actor_id: principal.actor_id,
    }))
}

async fn list_paused_rfid_jobs_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Query(query): Query<PausedJobsQuery>,
) -> ApiResult<Json<Vec<PausedRfidJobSummary>>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&DECISION_SCOPES)?;
    let pool_id = query.pool_id.as_deref().filter(|s| !s.trim().is_empty());
    let paused = server.store().list_paused_rfid_jobs(pool_id)?;
    Ok(Json(paused))
}

async fn resume_paused_rfid_job_handler(
    State(server): State<EdgeServer>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<PrintJobResponse>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&DECISION_SCOPES)?;
    let resp = resume_paused_rfid_job_impl(&server, &job_id, &principal.actor_id).await?;
    Ok(Json(resp))
}
