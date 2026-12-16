//! Axum handlers the Zetik OS boot assessor calls on the local edge.
//!
//! `GET /api/v1/system/self-test` answers `200` once every printer pool with endpoints
//! has a live spooler and SQLite passes `PRAGMA quick_check`, and `503` otherwise.
//! `POST /api/v1/system/update-events` appends a `SYSTEM_UPDATE_BLESSED` or
//! `SYSTEM_UPDATE_ROLLBACK` row to `print_ledger`. Both need the Admin scope.

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::auth::{ApiKeyScope, generate_id};
use crate::cbor::CborValue;
use crate::error::EdgeError;
use crate::ledger::{
    LedgerEventInput, SYSTEM_UPDATE_BLESSED_EVENT_TYPE, SYSTEM_UPDATE_ROLLBACK_EVENT_TYPE,
};
use crate::server::{ApiResult, EdgeServer};

/// Largest update-event body.
const UPDATE_EVENT_BODY_LIMIT: usize = 4 * 1024;

/// Longest free-text field accepted in an update event.
const MAX_FIELD_CHARS: usize = 512;

/// Attaches the system self-test and update-event routes.
pub(crate) fn with_system_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router
        .route("/api/v1/system/self-test", get(self_test_handler))
        .route(
            "/api/v1/system/update-events",
            post(update_event_handler).layer(DefaultBodyLimit::max(UPDATE_EVENT_BODY_LIMIT)),
        )
}

/// Body of a passing self-test.
#[derive(Debug, Serialize)]
struct SelfTestReport {
    status: &'static str,
    pools_checked: usize,
    sqlite: &'static str,
}

async fn self_test_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<SelfTestReport>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;

    let pools_checked = server.spooler_self_test().await?;
    let store = server.store();
    tokio::task::spawn_blocking(move || store.quick_check())
        .await
        .map_err(|err| EdgeError::ServiceUnavailable(format!("self-test task failed: {err}")))?
        .map_err(|err| EdgeError::ServiceUnavailable(err.to_string()))?;
    Ok(Json(SelfTestReport {
        status: "ok",
        pools_checked,
        sqlite: "ok",
    }))
}

/// Body of `POST /api/v1/system/update-events`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateEventInput {
    event_type: String,
    slot: String,
    version: String,
    #[serde(default)]
    previous_version: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    restored: Option<bool>,
    #[serde(default)]
    dropped_ledger_rows: Option<u64>,
    #[serde(default)]
    dropped_ledger_head: Option<String>,
}

/// Hex length of a `print_ledger` `entry_hash` (SHA-512).
const LEDGER_HASH_HEX_CHARS: usize = 128;

/// Ledger position of the appended event.
#[derive(Debug, Serialize)]
struct UpdateEventRecorded {
    seq_no: u64,
}

async fn update_event_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<UpdateEventRecorded>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;

    let input: UpdateEventInput = serde_json::from_slice(&body)
        .map_err(|err| EdgeError::BadRequest(format!("invalid update event: {err}")))?;
    let payload = update_event_payload(&input)?;
    let event_type = input.event_type;
    let store = server.store();
    let actor_id = principal.actor_id;
    let entry = tokio::task::spawn_blocking(move || {
        store.append_ledger_event(LedgerEventInput {
            event_id: generate_id("evt")?,
            event_type,
            job_id: None,
            actor_id,
            payload,
        })
    })
    .await
    .map_err(|err| EdgeError::Storage(format!("update event task failed: {err}")))??;
    Ok(Json(UpdateEventRecorded {
        seq_no: entry.seq_no,
    }))
}

fn update_event_payload(
    input: &UpdateEventInput,
) -> Result<BTreeMap<String, CborValue>, EdgeError> {
    if input.event_type != SYSTEM_UPDATE_BLESSED_EVENT_TYPE
        && input.event_type != SYSTEM_UPDATE_ROLLBACK_EVENT_TYPE
    {
        return Err(EdgeError::BadRequest(format!(
            "event_type must be {SYSTEM_UPDATE_BLESSED_EVENT_TYPE} or {SYSTEM_UPDATE_ROLLBACK_EVENT_TYPE}"
        )));
    }
    if input.slot != "a" && input.slot != "b" {
        return Err(EdgeError::BadRequest("slot must be `a` or `b`".to_owned()));
    }
    let mut payload = BTreeMap::new();
    payload.insert("slot".to_owned(), CborValue::Text(input.slot.clone()));
    payload.insert(
        "version".to_owned(),
        CborValue::Text(bounded("version", &input.version)?),
    );
    if let Some(previous) = &input.previous_version {
        payload.insert(
            "previous_version".to_owned(),
            CborValue::Text(bounded("previous_version", previous)?),
        );
    }
    if let Some(reason) = &input.reason {
        payload.insert(
            "reason".to_owned(),
            CborValue::Text(bounded("reason", reason)?),
        );
    }
    if let Some(restored) = input.restored {
        payload.insert("restored".to_owned(), CborValue::Bool(restored));
    }
    if let Some(rows) = input.dropped_ledger_rows {
        payload.insert("dropped_ledger_rows".to_owned(), CborValue::Unsigned(rows));
    }
    if let Some(head) = &input.dropped_ledger_head {
        if head.len() != LEDGER_HASH_HEX_CHARS
            || !head
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(EdgeError::BadRequest(format!(
                "dropped_ledger_head must be {LEDGER_HASH_HEX_CHARS} lowercase hex characters"
            )));
        }
        payload.insert(
            "dropped_ledger_head".to_owned(),
            CborValue::Text(head.clone()),
        );
    }
    Ok(payload)
}

fn bounded(field: &str, value: &str) -> Result<String, EdgeError> {
    if value.is_empty() || value.chars().count() > MAX_FIELD_CHARS {
        return Err(EdgeError::BadRequest(format!(
            "{field} must hold 1 to {MAX_FIELD_CHARS} characters"
        )));
    }
    Ok(value.to_owned())
}
