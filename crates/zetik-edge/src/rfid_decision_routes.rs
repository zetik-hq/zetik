//! Axum REST handlers for the Station prompt on paused RFID labels.

// Rust guideline compliant 2026-12-09

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::auth::ApiKeyScope;
use crate::rfid_reconcile::{RfidDecision, RfidOperatorDecision, RfidPendingDecision};
use crate::server::{ApiResult, EdgeServer};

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

/// Attaches the RFID decision routes used by the Station prompt.
pub(crate) fn with_rfid_decision_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router
        .route("/api/v1/rfid/decisions", get(list_rfid_decisions_handler))
        .route(
            "/api/v1/rfid/decisions/{decision_id}",
            post(resolve_rfid_decision_handler),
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
    server.rfid_reconciler().resolve(
        &decision_id,
        RfidOperatorDecision {
            decision: req.decision,
            actor_id: principal.actor_id.clone(),
        },
    )?;
    Ok(Json(RfidDecisionResponse {
        decision_id,
        decision: req.decision,
        actor_id: principal.actor_id,
    }))
}
