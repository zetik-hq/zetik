//! Axum REST handlers for Match & Verify scan validation and supervisor unlock.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};

use crate::auth::{ApiKeyScope, AuthPrincipal, generate_id};
use crate::cbor::CborValue;
use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::events::EdgeEvent;
use crate::ledger::LedgerEventInput;
use crate::match_verify::{
    MATCH_VERIFY_FAILED_EVENT_TYPE, MATCH_VERIFY_UNLOCKED_EVENT_TYPE, MatchVerifyClearedEvent,
    MatchVerifyConfig, MatchVerifyLockInfo, MatchVerifyLockedEvent, MatchVerifyPhase,
    MatchVerifyScanRequest, MatchVerifyScanResponse, MatchVerifyUnlockRequest,
    MatchVerifyUnlockResponse, evaluate_match_verify_scan, format_expected_payload,
};
use crate::server::{ApiResult, EdgeServer};
use crate::station::{StationOperatorRole, StationRuntimeEntry, StationStateSnapshot};

/// Attaches Match & Verify REST routes to the station router.
pub(crate) fn with_match_verify_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router
        .route(
            "/api/v1/stations/{station_id}/match-verify/scan",
            post(match_verify_scan_handler),
        )
        .route(
            "/api/v1/stations/{station_id}/match-verify/unlock",
            post(match_verify_unlock_handler),
        )
}

struct ExpectedScanTarget {
    gtin: String,
    lot: String,
    sscc: Option<String>,
    job_id: Option<String>,
    work_order_id: Option<String>,
    of_number: Option<String>,
}

fn resolve_expected_target(
    phase: MatchVerifyPhase,
    config: &MatchVerifyConfig,
    runtime: &StationRuntimeEntry,
    snapshot: &StationStateSnapshot,
) -> Result<ExpectedScanTarget, EdgeError> {
    match phase {
        MatchVerifyPhase::PrePrint => {
            if !config.pre_print_enabled {
                return Err(EdgeError::BadRequest(
                    "Pre-Print Match & Verify is not enabled on this station".to_owned(),
                ));
            }
            let Some(ref wo) = snapshot.active_work_order else {
                return Err(EdgeError::Conflict(
                    "select an active Work Order before Pre-Print Match & Verify".to_owned(),
                ));
            };
            Ok(ExpectedScanTarget {
                gtin: wo.product.gtin.clone(),
                lot: wo.work_order.locked_lot.clone(),
                sscc: None,
                job_id: None,
                work_order_id: Some(wo.work_order.id.clone()),
                of_number: Some(wo.work_order.of_number.clone()),
            })
        }
        MatchVerifyPhase::PostPrint => {
            if !config.post_print_enabled {
                return Err(EdgeError::BadRequest(
                    "Post-Print Match & Verify is not enabled on this station".to_owned(),
                ));
            }
            let Some(ref expected) = runtime.post_print_expected else {
                return Err(EdgeError::Conflict(
                    "no dispatched print job awaiting Post-Print verification".to_owned(),
                ));
            };
            Ok(ExpectedScanTarget {
                gtin: expected.gtin.clone(),
                lot: expected.lot.clone(),
                sscc: expected.sscc.clone(),
                job_id: Some(expected.job_id.clone()),
                work_order_id: snapshot
                    .active_work_order
                    .as_ref()
                    .map(|w| w.work_order.id.clone()),
                of_number: snapshot
                    .active_work_order
                    .as_ref()
                    .map(|w| w.work_order.of_number.clone()),
            })
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "Helper groups mismatch sealing and SSE broadcast parameters cleanly"
)]
fn record_mismatch_and_lock(
    server: &EdgeServer,
    principal: &AuthPrincipal,
    station_id: &str,
    snapshot: &StationStateSnapshot,
    phase: MatchVerifyPhase,
    target: ExpectedScanTarget,
    expected_display: String,
    scanned_trimmed: String,
    reason: String,
    now_str: String,
) -> Result<MatchVerifyScanResponse, EdgeError> {
    let operator_id = snapshot
        .active_operator
        .as_ref()
        .map(|op| op.id.clone())
        .or_else(|| Some(principal.actor_id.clone()));

    let mut cbor_payload = BTreeMap::new();
    cbor_payload.insert(
        "station_id".to_owned(),
        CborValue::Text(station_id.to_owned()),
    );
    cbor_payload.insert(
        "phase".to_owned(),
        CborValue::Text(phase.as_str().to_owned()),
    );
    cbor_payload.insert(
        "expected_payload".to_owned(),
        CborValue::Text(expected_display.clone()),
    );
    cbor_payload.insert(
        "scanned_payload".to_owned(),
        CborValue::Text(scanned_trimmed.clone()),
    );
    cbor_payload.insert("reason".to_owned(), CborValue::Text(reason.clone()));
    if let Some(ref op_id) = operator_id {
        cbor_payload.insert("operator_id".to_owned(), CborValue::Text(op_id.clone()));
    }
    if let Some(ref wo_id) = target.work_order_id {
        cbor_payload.insert("work_order_id".to_owned(), CborValue::Text(wo_id.clone()));
    }
    if let Some(ref of_num) = target.of_number {
        cbor_payload.insert("of_number".to_owned(), CborValue::Text(of_num.clone()));
    }

    let ledger_entry = server.store().append_ledger_event(LedgerEventInput {
        event_id: generate_id("mvfail")?,
        event_type: MATCH_VERIFY_FAILED_EVENT_TYPE.to_owned(),
        job_id: target.job_id,
        actor_id: operator_id
            .clone()
            .unwrap_or_else(|| principal.actor_id.clone()),
        payload: cbor_payload,
    })?;
    let ledger_ref = format!("seq:{}", ledger_entry.seq_no);

    let lock_info = MatchVerifyLockInfo {
        phase,
        expected: expected_display.clone(),
        scanned: scanned_trimmed.clone(),
        reason: reason.clone(),
        operator_id: operator_id.clone(),
        work_order_id: target.work_order_id.clone(),
        locked_at: now_str.clone(),
        ledger_ref: Some(ledger_ref.clone()),
    };
    server
        .station_manager()
        .lock_match_verify(station_id, lock_info, now_str.clone());

    let updated_snapshot = server.build_station_state_snapshot(station_id)?;
    server.publish_event(EdgeEvent::MatchVerifyLocked(MatchVerifyLockedEvent {
        station_id: station_id.to_owned(),
        phase,
        expected: expected_display.clone(),
        scanned: scanned_trimmed.clone(),
        reason: reason.clone(),
        operator_id,
        work_order_id: target.work_order_id,
        locked_at: now_str,
        ledger_ref: Some(ledger_ref.clone()),
    }));
    server.publish_event(EdgeEvent::StationState(Box::new(updated_snapshot.clone())));

    Ok(MatchVerifyScanResponse {
        matched: false,
        locked: true,
        phase,
        expected: expected_display,
        scanned: scanned_trimmed,
        message: reason,
        ledger_ref: Some(ledger_ref),
        station_state: updated_snapshot,
    })
}

pub(crate) async fn match_verify_scan_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<MatchVerifyScanRequest>,
) -> ApiResult<(StatusCode, Json<MatchVerifyScanResponse>)> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Station, ApiKeyScope::Admin])?;

    let Some(profile) = server.store().get_station_profile(&station_id)? else {
        return Err(EdgeError::NotFound(format!("station `{station_id}` not found")).into());
    };
    let config = MatchVerifyConfig::from_profile_json(&profile.match_verify_config);
    if !config.is_enabled() {
        return Err(EdgeError::BadRequest(
            "Match & Verify is not enabled on this station profile".to_owned(),
        )
        .into());
    }

    let runtime = server.station_manager().get_runtime(&station_id);
    if runtime.match_verify_locked {
        return Err(EdgeError::Conflict(
            "station is locked by Match & Verify until supervisor unlock".to_owned(),
        )
        .into());
    }

    let phase = match req.phase {
        Some(p) => p,
        None if config.post_print_enabled && runtime.post_print_pending => {
            MatchVerifyPhase::PostPrint
        }
        None if config.pre_print_enabled => MatchVerifyPhase::PrePrint,
        None => MatchVerifyPhase::PostPrint,
    };

    let snapshot = server.build_station_state_snapshot(&station_id)?;
    let target = resolve_expected_target(phase, &config, &runtime, &snapshot)?;
    let expected_display =
        format_expected_payload(&target.gtin, &target.lot, target.sscc.as_deref());
    let scanned_trimmed = req.payload.trim().to_owned();
    let now_str = format_unix_ms_rfc3339(server.now_unix_ms());

    match evaluate_match_verify_scan(
        &scanned_trimmed,
        &target.gtin,
        &target.lot,
        target.sscc.as_deref(),
        &config,
    ) {
        Ok(()) => {
            match phase {
                MatchVerifyPhase::PrePrint => {
                    server
                        .station_manager()
                        .mark_pre_print_verified(&station_id, now_str);
                }
                MatchVerifyPhase::PostPrint => {
                    server
                        .station_manager()
                        .clear_post_print_pending(&station_id, now_str);
                }
            }
            let updated_snapshot = server.build_station_state_snapshot(&station_id)?;
            server.publish_event(EdgeEvent::StationState(Box::new(updated_snapshot.clone())));
            Ok((
                StatusCode::OK,
                Json(MatchVerifyScanResponse {
                    matched: true,
                    locked: false,
                    phase,
                    expected: expected_display,
                    scanned: scanned_trimmed,
                    message: format!("{phase} verification passed"),
                    ledger_ref: None,
                    station_state: updated_snapshot,
                }),
            ))
        }
        Err(reason) => {
            let response = record_mismatch_and_lock(
                &server,
                &principal,
                &station_id,
                &snapshot,
                phase,
                target,
                expected_display,
                scanned_trimmed,
                reason,
                now_str,
            )?;
            Ok((StatusCode::OK, Json(response)))
        }
    }
}

pub(crate) async fn match_verify_unlock_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<MatchVerifyUnlockRequest>,
) -> ApiResult<Json<MatchVerifyUnlockResponse>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Station, ApiKeyScope::Admin])?;

    if server.store().get_station_profile(&station_id)?.is_none() {
        return Err(EdgeError::NotFound(format!("station `{station_id}` not found")).into());
    }

    let runtime = server.station_manager().get_runtime(&station_id);
    if !runtime.match_verify_locked {
        return Err(
            EdgeError::Conflict("station is not locked by Match & Verify".to_owned()).into(),
        );
    }

    let candidate = if let Some(ref badge) = req.badge
        && !badge.trim().is_empty()
    {
        server
            .store()
            .authenticate_station_operator_by_badge(badge)?
    } else if let Some(ref pin) = req.pin
        && !pin.trim().is_empty()
    {
        server
            .store()
            .authenticate_station_operator_by_pin(pin, req.operator_id.as_deref())?
    } else {
        return Err(EdgeError::BadRequest(
            "provide supervisor `badge` or `pin` to unlock Match & Verify".to_owned(),
        )
        .into());
    };

    let Some(supervisor) = candidate else {
        return Err(EdgeError::Unauthorized("invalid supervisor badge or PIN".to_owned()).into());
    };

    if supervisor.role != StationOperatorRole::Supervisor {
        return Err(EdgeError::Forbidden(format!(
            "operator `{}` ({}) lacks SUPERVISOR role required to unlock Match & Verify",
            supervisor.id, supervisor.role
        ))
        .into());
    }

    let now_str = format_unix_ms_rfc3339(server.now_unix_ms());
    let previous_lock = server
        .station_manager()
        .unlock_match_verify(&station_id, now_str.clone());

    let mut cbor_payload = BTreeMap::new();
    cbor_payload.insert("station_id".to_owned(), CborValue::Text(station_id.clone()));
    cbor_payload.insert(
        "supervisor_id".to_owned(),
        CborValue::Text(supervisor.id.clone()),
    );
    cbor_payload.insert(
        "supervisor_name".to_owned(),
        CborValue::Text(supervisor.display_name.clone()),
    );
    if let Some(ref prev) = previous_lock {
        cbor_payload.insert(
            "previous_phase".to_owned(),
            CborValue::Text(prev.phase.as_str().to_owned()),
        );
        cbor_payload.insert(
            "previous_expected".to_owned(),
            CborValue::Text(prev.expected.clone()),
        );
        cbor_payload.insert(
            "previous_scanned".to_owned(),
            CborValue::Text(prev.scanned.clone()),
        );
    }
    if let Some(ref note) = req.note
        && !note.trim().is_empty()
    {
        cbor_payload.insert("note".to_owned(), CborValue::Text(note.trim().to_owned()));
    }

    let ledger_entry = server.store().append_ledger_event(LedgerEventInput {
        event_id: generate_id("mvunlock")?,
        event_type: MATCH_VERIFY_UNLOCKED_EVENT_TYPE.to_owned(),
        job_id: None,
        actor_id: supervisor.id.clone(),
        payload: cbor_payload,
    })?;
    let ledger_ref = format!("seq:{}", ledger_entry.seq_no);

    let updated_snapshot = server.build_station_state_snapshot(&station_id)?;
    server.publish_event(EdgeEvent::MatchVerifyCleared(MatchVerifyClearedEvent {
        station_id,
        supervisor_id: supervisor.id.clone(),
        supervisor_name: supervisor.display_name.clone(),
        cleared_at: now_str,
        ledger_ref: ledger_ref.clone(),
    }));
    server.publish_event(EdgeEvent::StationState(Box::new(updated_snapshot.clone())));

    Ok(Json(MatchVerifyUnlockResponse {
        unlocked: true,
        supervisor: supervisor.to_public(),
        ledger_ref,
        station_state: updated_snapshot,
    }))
}
