//! Axum REST handlers for Zetik Station kiosk runtime and catalog CRUD.

// Rust guideline compliant 2026-12-09

use std::fmt::{Debug, Formatter};

use axum::extract::{Path, State};
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE, COOKIE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use zetik_ir::ValidationProfile;

use crate::auth::{
    ApiKeyScope, DEFAULT_STATION_SESSION_TTL_MS, extract_station_session_cookie,
    format_station_session_clear_cookie, format_station_session_set_cookie, generate_id,
};
use crate::auto_print::{AutoPrintConfig, inject_scale_weight_variables};
use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::events::EdgeEvent;
use crate::match_verify::{MatchVerifyConfig, PostPrintExpected};
use crate::match_verify_routes::with_match_verify_routes;
use crate::render_pipeline::{PreviewResponse, decode_label_document, render_preview};
use crate::rfid_decision_routes::with_rfid_decision_routes;
use crate::scale::{ScaleCommand, ScaleStatus, ScaleWeightSnapshot};
use crate::server::{
    ApiResult, EdgeServer, PrintJobResponse, ScaleLedgerMetadata, StationDispatchParams,
};
use crate::station::{
    CreateStationOperatorInput, StationKioskSummary, StationOperatorRecord, StationOperatorRole,
    StationProductRecord, StationProfileRecord, StationStateSnapshot, StationWorkOrderView,
    UpdateStationOperatorInput, UpsertStationProductInput, UpsertStationProfileInput,
    UpsertStationWorkOrderInput,
};
use crate::station_reprint::{RecordStationPrintJobInput, with_station_reprint_routes};
use crate::ui_assets::{serve_station_redirect, serve_station_spa};

/// Operator sign-in payload accepting either a scanned badge or a gloved keypad PIN.
#[derive(Clone, Deserialize)]
pub(crate) struct StationLoginRequest {
    #[serde(default)]
    badge: Option<String>,
    #[serde(default)]
    pin: Option<String>,
    #[serde(default)]
    operator_id: Option<String>,
}

impl Debug for StationLoginRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StationLoginRequest")
            .field("badge", &self.badge.as_ref().map(|_| "[REDACTED]"))
            .field("pin", &self.pin.as_ref().map(|_| "[REDACTED]"))
            .field("operator_id", &self.operator_id)
            .finish()
    }
}

/// Request payload for selecting the active Work Order by ID, OF barcode, or product ID.
#[derive(Debug, Deserialize)]
pub(crate) struct SelectWorkOrderRequest {
    #[serde(default)]
    work_order_id: Option<String>,
    #[serde(default)]
    of_number: Option<String>,
    #[serde(default)]
    product_id: Option<String>,
}

/// Request payload for rendering a live monochrome thermal preview on a station.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct StationPreviewRequest {
    #[serde(default)]
    variables: Option<serde_json::Value>,
    #[serde(default)]
    dpi: Option<u32>,
}

/// Request payload for triggering a manual print from a Zetik Station kiosk.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct StationPrintRequest {
    #[serde(default = "default_station_print_quantity")]
    quantity: u32,
    #[serde(default)]
    variables: Option<serde_json::Value>,
    #[serde(default)]
    idempotency_key: Option<String>,
}

const fn default_station_print_quantity() -> u32 {
    1
}

/// Authenticates a supervisor badge or keypad PIN and enforces the `SUPERVISOR` role.
///
/// Shared by Match & Verify supervisor unlock and Controlled Reprint inline overrides.
pub(crate) fn authenticate_supervisor_override(
    server: &EdgeServer,
    badge: Option<&str>,
    pin: Option<&str>,
    operator_id: Option<&str>,
    missing_credentials_err: EdgeError,
    non_supervisor_message: impl FnOnce(&StationOperatorRecord) -> String,
) -> Result<StationOperatorRecord, EdgeError> {
    let candidate = if let Some(badge) = badge
        && !badge.trim().is_empty()
    {
        server
            .store()
            .authenticate_station_operator_by_badge(badge)?
    } else if let Some(pin) = pin
        && !pin.trim().is_empty()
    {
        server
            .store()
            .authenticate_station_operator_by_pin(pin, operator_id)?
    } else {
        return Err(missing_credentials_err);
    };

    let Some(supervisor) = candidate else {
        return Err(EdgeError::Unauthorized(
            "invalid supervisor badge or PIN".to_owned(),
        ));
    };

    if supervisor.role != StationOperatorRole::Supervisor {
        return Err(EdgeError::Forbidden(non_supervisor_message(&supervisor)));
    }

    Ok(supervisor)
}

/// Attaches all Zetik Station REST routes to the `zetik-edge` Axum router.
pub(crate) fn with_station_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    let router = with_match_verify_routes(router)
        .route("/api/v1/stations/kiosk", get(list_station_kiosks_handler))
        .route(
            "/api/v1/stations/assets/{product_id}",
            get(get_station_asset_handler),
        )
        .route(
            "/api/v1/stations",
            get(list_station_profiles_handler).post(create_station_profile_handler),
        )
        .route(
            "/api/v1/stations/{station_id}",
            get(get_station_profile_handler)
                .put(update_station_profile_handler)
                .delete(delete_station_profile_handler),
        )
        .route(
            "/api/v1/stations/{station_id}/state",
            get(get_station_state_handler),
        )
        .route(
            "/api/v1/stations/{station_id}/auth/login",
            post(station_login_handler),
        )
        .route(
            "/api/v1/stations/{station_id}/auth/logout",
            post(station_logout_handler),
        )
        .route(
            "/api/v1/stations/{station_id}/select-work-order",
            post(select_station_work_order_handler),
        )
        .route(
            "/api/v1/stations/{station_id}/preview",
            post(station_preview_handler),
        )
        .route(
            "/api/v1/stations/{station_id}/print",
            post(station_print_handler),
        )
        .route(
            "/api/v1/stations/{station_id}/auto-print",
            post(station_set_auto_print_handler),
        )
        .route(
            "/api/v1/stations/{station_id}/scale/tare",
            post(station_scale_tare_handler),
        )
        .route(
            "/api/v1/stations/{station_id}/scale/zero",
            post(station_scale_zero_handler),
        )
        .route(
            "/api/v1/station-operators",
            get(list_station_operators_handler).post(create_station_operator_handler),
        )
        .route(
            "/api/v1/station-operators/{operator_id}",
            put(update_station_operator_handler).delete(delete_station_operator_handler),
        )
        .route(
            "/api/v1/station-products",
            get(list_station_products_handler).post(create_station_product_handler),
        )
        .route(
            "/api/v1/station-products/{product_id}",
            put(update_station_product_handler).delete(delete_station_product_handler),
        )
        .route(
            "/api/v1/station-work-orders",
            get(list_station_work_orders_handler).post(create_station_work_order_handler),
        )
        .route(
            "/api/v1/station-work-orders/{work_order_id}",
            put(update_station_work_order_handler).delete(delete_station_work_order_handler),
        )
        .route("/station", get(serve_station_redirect))
        .route("/station/", get(serve_station_spa))
        .route("/station/{*path}", get(serve_station_spa));
    with_rfid_decision_routes(with_station_reprint_routes(router))
}

/// Public minimal kiosk listing for the pre-login station selector.
pub(crate) async fn list_station_kiosks_handler(
    State(server): State<EdgeServer>,
) -> ApiResult<Json<Vec<StationKioskSummary>>> {
    let items = server.store().list_station_kiosk_summaries()?;
    Ok(Json(items))
}

/// Serves a local Air-Gap product reference photo (`image/webp` or `image/png`, `<= 512 KiB`).
pub(crate) async fn get_station_asset_handler(
    State(server): State<EdgeServer>,
    Path(product_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Station,
        ApiKeyScope::Supervise,
        ApiKeyScope::Admin,
    ])?;

    let Some(asset) = server.store().get_station_product_photo(&product_id)? else {
        return Err(EdgeError::NotFound(format!(
            "reference photo for product `{product_id}` not found"
        ))
        .into());
    };
    let content_type = HeaderValue::from_str(&asset.mime)
        .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"));
    Ok((
        StatusCode::OK,
        [
            (CONTENT_TYPE, content_type),
            (
                CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=300"),
            ),
        ],
        asset.bytes,
    )
        .into_response())
}

// --- Station Profiles CRUD ---

pub(crate) async fn list_station_profiles_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<StationProfileRecord>>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Station,
        ApiKeyScope::Supervise,
        ApiKeyScope::Admin,
    ])?;
    let profiles = server.store().list_station_profiles()?;
    Ok(Json(profiles))
}

pub(crate) async fn create_station_profile_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(input): Json<UpsertStationProfileInput>,
) -> ApiResult<(StatusCode, Json<StationProfileRecord>)> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let profile = server.store().create_station_profile(input)?;
    Ok((StatusCode::CREATED, Json(profile)))
}

pub(crate) async fn get_station_profile_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<StationProfileRecord>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Station,
        ApiKeyScope::Supervise,
        ApiKeyScope::Admin,
    ])?;
    let Some(profile) = server.store().get_station_profile(&station_id)? else {
        return Err(EdgeError::NotFound(format!("station `{station_id}` not found")).into());
    };
    Ok(Json(profile))
}

pub(crate) async fn update_station_profile_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<UpsertStationProfileInput>,
) -> ApiResult<Json<StationProfileRecord>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let profile = server.store().update_station_profile(&station_id, input)?;
    Ok(Json(profile))
}

pub(crate) async fn delete_station_profile_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    server.store().delete_station_profile(&station_id)?;
    Ok(StatusCode::NO_CONTENT)
}

// --- Station Runtime (Auth, State, Work Order Selection, Preview, Print) ---

pub(crate) async fn get_station_state_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<StationStateSnapshot>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Station,
        ApiKeyScope::Supervise,
        ApiKeyScope::Admin,
    ])?;
    let snapshot = server.build_station_state_snapshot(&station_id)?;
    Ok(Json(snapshot))
}

pub(crate) async fn station_login_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    Json(req): Json<StationLoginRequest>,
) -> ApiResult<Response> {
    if server.store().get_station_profile(&station_id)?.is_none() {
        return Err(EdgeError::NotFound(format!("station `{station_id}` not found")).into());
    }

    let operator = if let Some(ref badge) = req.badge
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
        return Err(
            EdgeError::BadRequest("provide either `badge` or `pin` to sign in".to_owned()).into(),
        );
    };

    let Some(operator) = operator else {
        return Err(EdgeError::Unauthorized("invalid badge or PIN".to_owned()).into());
    };

    let now_ms = server.now_unix_ms();
    let updated_at = format_unix_ms_rfc3339(now_ms);
    let (raw_token, _session) = server.station_manager().create_session(
        &station_id,
        operator.to_public(),
        now_ms,
        updated_at,
    )?;

    let snapshot = server.build_station_state_snapshot(&station_id)?;
    server.publish_event(EdgeEvent::StationState(Box::new(snapshot.clone())));

    let max_age_secs = DEFAULT_STATION_SESSION_TTL_MS / 1_000;
    let cookie =
        format_station_session_set_cookie(&raw_token, max_age_secs, server.cookie_secure());
    let mut resp_headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        resp_headers.insert(SET_COOKIE, val);
    }

    Ok((StatusCode::OK, resp_headers, Json(snapshot)).into_response())
}

pub(crate) async fn station_logout_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Station, ApiKeyScope::Admin])?;

    let raw_token = headers
        .get(COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(extract_station_session_cookie);
    let updated_at = format_unix_ms_rfc3339(server.now_unix_ms());
    server
        .station_manager()
        .logout_station(&station_id, raw_token, updated_at);

    let snapshot = server.build_station_state_snapshot(&station_id)?;
    server.publish_event(EdgeEvent::StationState(Box::new(snapshot.clone())));

    let mut resp_headers = HeaderMap::new();
    if let Ok(val) =
        HeaderValue::from_str(&format_station_session_clear_cookie(server.cookie_secure()))
    {
        resp_headers.insert(SET_COOKIE, val);
    }

    Ok((StatusCode::OK, resp_headers, Json(snapshot)).into_response())
}

pub(crate) async fn select_station_work_order_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<SelectWorkOrderRequest>,
) -> ApiResult<Json<StationStateSnapshot>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Station, ApiKeyScope::Admin])?;

    if server.store().get_station_profile(&station_id)?.is_none() {
        return Err(EdgeError::NotFound(format!("station `{station_id}` not found")).into());
    }

    let resolved = if let Some(ref wo_id) = req.work_order_id
        && !wo_id.trim().is_empty()
    {
        server.store().get_station_work_order(wo_id.trim())?
    } else if let Some(ref of_num) = req.of_number
        && !of_num.trim().is_empty()
    {
        server
            .store()
            .find_station_work_order_by_of(of_num.trim())?
    } else if let Some(ref prod_id) = req.product_id
        && !prod_id.trim().is_empty()
    {
        server
            .store()
            .find_station_work_order_by_product(prod_id.trim())?
    } else {
        return Err(EdgeError::BadRequest(
            "provide `work_order_id`, `of_number`, or `product_id`".to_owned(),
        )
        .into());
    };

    let Some(wo_view) = resolved else {
        return Err(EdgeError::NotFound("matching work order not found".to_owned()).into());
    };

    let updated_at = format_unix_ms_rfc3339(server.now_unix_ms());
    server.station_manager().set_active_work_order(
        &station_id,
        Some(wo_view.work_order.id),
        updated_at,
    );

    let snapshot = server.build_station_state_snapshot(&station_id)?;
    server.publish_event(EdgeEvent::StationState(Box::new(snapshot.clone())));
    Ok(Json(snapshot))
}

pub(crate) fn build_station_label_variables(
    snapshot: &StationStateSnapshot,
    overrides: Option<&serde_json::Value>,
) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert(
        "station_id".to_owned(),
        serde_json::Value::String(snapshot.station_id.clone()),
    );
    map.insert(
        "station_name".to_owned(),
        serde_json::Value::String(snapshot.station_name.clone()),
    );
    if let Some(ref op) = snapshot.active_operator {
        map.insert(
            "operator_id".to_owned(),
            serde_json::Value::String(op.id.clone()),
        );
        map.insert(
            "operator_name".to_owned(),
            serde_json::Value::String(op.display_name.clone()),
        );
    }
    if let Some(ref wo) = snapshot.active_work_order {
        map.insert(
            "of_number".to_owned(),
            serde_json::Value::String(wo.work_order.of_number.clone()),
        );
        map.insert(
            "lot".to_owned(),
            serde_json::Value::String(wo.work_order.locked_lot.clone()),
        );
        map.insert(
            "locked_lot".to_owned(),
            serde_json::Value::String(wo.work_order.locked_lot.clone()),
        );
        map.insert(
            "sku".to_owned(),
            serde_json::Value::String(wo.product.sku.clone()),
        );
        map.insert(
            "gtin".to_owned(),
            serde_json::Value::String(wo.product.gtin.clone()),
        );
        map.insert(
            "product_name".to_owned(),
            serde_json::Value::String(wo.product.name.clone()),
        );
        if let Some(prod_meta) = wo.product.metadata.as_object() {
            for (k, v) in prod_meta {
                map.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        if let Some(wo_meta) = wo.work_order.metadata.as_object() {
            for (k, v) in wo_meta {
                map.insert(k.clone(), v.clone());
            }
        }
    }
    if let Some(extra) = overrides.and_then(serde_json::Value::as_object) {
        for (k, v) in extra {
            map.insert(k.clone(), v.clone());
        }
    }
    serde_json::Value::Object(map)
}

async fn attach_live_scale_variables(
    server: &EdgeServer,
    station_id: &str,
    snapshot: &StationStateSnapshot,
    variables: &mut serde_json::Value,
) -> Option<ScaleLedgerMetadata> {
    let scale_id = snapshot.scale_id.as_ref()?;
    let weight_snap = server.latest_scale_snapshot(scale_id).await?;
    if weight_snap.status != ScaleStatus::Ok || weight_snap.net_mg < 0 {
        return None;
    }
    let profile = server.store().get_station_profile(station_id).ok()??;
    let cfg = AutoPrintConfig::from_json_value(&profile.auto_print_config);
    if let Some(map) = variables.as_object_mut() {
        let _ = inject_scale_weight_variables(map, &weight_snap, cfg.gs1_310n_decimals);
    }
    Some(ScaleLedgerMetadata {
        scale_id: scale_id.clone(),
        weight_mg: weight_snap.net_mg,
        tare_mg: weight_snap.tare_mg,
    })
}

pub(crate) async fn station_preview_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<StationPreviewRequest>,
) -> ApiResult<Json<PreviewResponse>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Station,
        ApiKeyScope::Supervise,
        ApiKeyScope::Admin,
    ])?;

    let snapshot = server.build_station_state_snapshot(&station_id)?;
    let Some(template) = server.store().get_template(&snapshot.template_id)? else {
        return Err(
            EdgeError::NotFound(format!("template `{}` not found", snapshot.template_id)).into(),
        );
    };
    let Some(commit_id) = template.active_commit_id else {
        return Err(EdgeError::BadRequest(format!(
            "template `{}` has no active commit",
            snapshot.template_id
        ))
        .into());
    };
    let Some(ir_bytes) = server.store().get_template_commit_ir(&commit_id)? else {
        return Err(EdgeError::NotFound(format!("template commit `{commit_id}` not found")).into());
    };

    let doc = decode_label_document(&ir_bytes)?;
    let mut variables = build_station_label_variables(&snapshot, req.variables.as_ref());
    let _ = attach_live_scale_variables(&server, &station_id, &snapshot, &mut variables).await;
    let dpi = req.dpi.unwrap_or(203);
    let resp = render_preview(
        &commit_id,
        &doc,
        &variables,
        dpi,
        ValidationProfile::Standard,
    )?;
    Ok(Json(resp))
}

pub(crate) async fn station_print_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<StationPrintRequest>,
) -> ApiResult<(StatusCode, Json<PrintJobResponse>)> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Station, ApiKeyScope::Admin])?;

    if req.quantity == 0 {
        return Err(EdgeError::BadRequest("quantity must be at least 1".to_owned()).into());
    }

    server.check_match_verify_print_gate(&station_id)?;
    let snapshot = server.build_station_state_snapshot(&station_id)?;

    let Some(template) = server.store().get_template(&snapshot.template_id)? else {
        return Err(
            EdgeError::NotFound(format!("template `{}` not found", snapshot.template_id)).into(),
        );
    };
    let Some(commit_id) = template.active_commit_id else {
        return Err(EdgeError::BadRequest(format!(
            "template `{}` has no active commit",
            snapshot.template_id
        ))
        .into());
    };

    let mut variables = build_station_label_variables(&snapshot, req.variables.as_ref());
    let scale_meta =
        attach_live_scale_variables(&server, &station_id, &snapshot, &mut variables).await;

    let idem_key = match req.idempotency_key {
        Some(ref key) if !key.trim().is_empty() => key.trim().to_owned(),
        _ => generate_id("stprint")?,
    };

    let (status, job_resp) = server
        .dispatch_station_print_with_scale(
            &principal.actor_id,
            StationDispatchParams {
                pool_id: snapshot.pool_id.clone(),
                template_commit_id: Some(commit_id.clone()),
                variables: variables.clone(),
                quantity: req.quantity,
                idempotency_key: idem_key,
            },
            scale_meta,
        )
        .await?;

    if !job_resp.deduplicated {
        server
            .store()
            .record_station_print_job(RecordStationPrintJobInput {
                job_id: job_resp.job_id.clone(),
                station_id: station_id.clone(),
                pool_id: snapshot.pool_id.clone(),
                template_commit_id: Some(commit_id),
                variables: variables.clone(),
                quantity: req.quantity,
                work_order_id: snapshot
                    .active_work_order
                    .as_ref()
                    .map(|wo| wo.work_order.id.clone()),
                of_number: snapshot
                    .active_work_order
                    .as_ref()
                    .map(|wo| wo.work_order.of_number.clone()),
                sku: snapshot
                    .active_work_order
                    .as_ref()
                    .map(|wo| wo.product.sku.clone()),
                locked_lot: snapshot
                    .active_work_order
                    .as_ref()
                    .map(|wo| wo.work_order.locked_lot.clone()),
                operator_id: snapshot.active_operator.as_ref().map(|op| op.id.clone()),
            })?;
        if let Some(ref wo) = snapshot.active_work_order {
            let delta = i64::from(req.quantity);
            server
                .store()
                .increment_work_order_printed_quantity(&wo.work_order.id, delta)?;
        }
        let updated_at = format_unix_ms_rfc3339(server.now_unix_ms());
        server.station_manager().record_last_job(
            &station_id,
            job_resp.job_id.clone(),
            updated_at.clone(),
        );
        arm_post_print_if_enabled(
            &server,
            &station_id,
            &snapshot,
            &variables,
            &job_resp.job_id,
            updated_at,
        )?;
        let updated_snapshot = server.build_station_state_snapshot(&station_id)?;
        server.publish_event(EdgeEvent::StationState(Box::new(updated_snapshot)));
    }

    Ok((status, Json(job_resp)))
}

pub(crate) fn arm_post_print_if_enabled(
    server: &EdgeServer,
    station_id: &str,
    snapshot: &StationStateSnapshot,
    variables: &serde_json::Value,
    job_id: &str,
    updated_at: String,
) -> Result<(), EdgeError> {
    if let Some(profile) = server.store().get_station_profile(station_id)? {
        let mv_config = MatchVerifyConfig::from_profile_json(&profile.match_verify_config);
        if mv_config.post_print_enabled {
            let gtin = snapshot
                .active_work_order
                .as_ref()
                .map(|wo| wo.product.gtin.clone())
                .or_else(|| {
                    variables
                        .get("gtin")
                        .and_then(serde_json::Value::as_str)
                        .map(ToOwned::to_owned)
                })
                .unwrap_or_default();
            let lot = snapshot
                .active_work_order
                .as_ref()
                .map(|wo| wo.work_order.locked_lot.clone())
                .or_else(|| {
                    variables
                        .get("lot")
                        .and_then(serde_json::Value::as_str)
                        .map(ToOwned::to_owned)
                })
                .unwrap_or_default();
            let sscc = variables
                .get("sscc")
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned);
            server.station_manager().arm_post_print(
                station_id,
                PostPrintExpected {
                    job_id: job_id.to_owned(),
                    gtin,
                    lot,
                    sscc,
                },
                updated_at,
            );
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub(crate) struct SetAutoPrintRequest {
    enabled: bool,
}

pub(crate) async fn station_set_auto_print_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<SetAutoPrintRequest>,
) -> ApiResult<Json<StationStateSnapshot>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Station, ApiKeyScope::Admin])?;
    if server.store().get_station_profile(&station_id)?.is_none() {
        return Err(EdgeError::NotFound(format!("station `{station_id}` not found")).into());
    }
    let updated_at = format_unix_ms_rfc3339(server.now_unix_ms());
    server
        .station_manager()
        .set_auto_print_enabled(&station_id, req.enabled, updated_at);
    let snapshot = server.build_station_state_snapshot(&station_id)?;
    server.publish_event(EdgeEvent::StationState(Box::new(snapshot.clone())));
    Ok(Json(snapshot))
}

pub(crate) async fn station_scale_tare_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<ScaleWeightSnapshot>> {
    station_scale_command(server, &station_id, &headers, ScaleCommand::Tare).await
}

pub(crate) async fn station_scale_zero_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<ScaleWeightSnapshot>> {
    station_scale_command(server, &station_id, &headers, ScaleCommand::Zero).await
}

async fn station_scale_command(
    server: EdgeServer,
    station_id: &str,
    headers: &HeaderMap,
    command: ScaleCommand,
) -> ApiResult<Json<ScaleWeightSnapshot>> {
    let principal = server.authenticate_request(headers)?;
    principal.require_any_scope(&[ApiKeyScope::Station, ApiKeyScope::Admin])?;
    let Some(profile) = server.store().get_station_profile(station_id)? else {
        return Err(EdgeError::NotFound(format!("station `{station_id}` not found")).into());
    };
    let Some(scale_id) = profile.scale_id else {
        return Err(
            EdgeError::BadRequest(format!("station `{station_id}` has no bound scale")).into(),
        );
    };
    server
        .send_scale_command(&scale_id, command, Some(profile.allow_remote_tare_zero))
        .await?;
    let now_ms = server.now_unix_ms();
    let snap = server
        .latest_scale_snapshot(&scale_id)
        .await
        .unwrap_or_else(|| ScaleWeightSnapshot::disconnected(&scale_id, now_ms));
    Ok(Json(snap))
}

// --- Operators CRUD ---

pub(crate) async fn list_station_operators_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<StationOperatorRecord>>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let operators = server.store().list_station_operators()?;
    Ok(Json(operators))
}

pub(crate) async fn create_station_operator_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(input): Json<CreateStationOperatorInput>,
) -> ApiResult<(StatusCode, Json<StationOperatorRecord>)> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let operator = server.store().create_station_operator(&input)?;
    Ok((StatusCode::CREATED, Json(operator)))
}

pub(crate) async fn update_station_operator_handler(
    State(server): State<EdgeServer>,
    Path(operator_id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<UpdateStationOperatorInput>,
) -> ApiResult<Json<StationOperatorRecord>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let operator = server
        .store()
        .update_station_operator(&operator_id, &input)?;
    Ok(Json(operator))
}

pub(crate) async fn delete_station_operator_handler(
    State(server): State<EdgeServer>,
    Path(operator_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    server.store().delete_station_operator(&operator_id)?;
    Ok(StatusCode::NO_CONTENT)
}

// --- Products CRUD ---

pub(crate) async fn list_station_products_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<StationProductRecord>>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Station,
        ApiKeyScope::Supervise,
        ApiKeyScope::Admin,
    ])?;
    let products = server.store().list_station_products()?;
    Ok(Json(products))
}

pub(crate) async fn create_station_product_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(input): Json<UpsertStationProductInput>,
) -> ApiResult<(StatusCode, Json<StationProductRecord>)> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let product = server.store().create_station_product(input)?;
    Ok((StatusCode::CREATED, Json(product)))
}

pub(crate) async fn update_station_product_handler(
    State(server): State<EdgeServer>,
    Path(product_id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<UpsertStationProductInput>,
) -> ApiResult<Json<StationProductRecord>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let product = server.store().update_station_product(&product_id, &input)?;
    Ok(Json(product))
}

pub(crate) async fn delete_station_product_handler(
    State(server): State<EdgeServer>,
    Path(product_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    server.store().delete_station_product(&product_id)?;
    Ok(StatusCode::NO_CONTENT)
}

// --- Work Orders CRUD ---

pub(crate) async fn list_station_work_orders_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<StationWorkOrderView>>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Station,
        ApiKeyScope::Supervise,
        ApiKeyScope::Admin,
    ])?;
    let orders = server.store().list_station_work_orders()?;
    Ok(Json(orders))
}

pub(crate) async fn create_station_work_order_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(input): Json<UpsertStationWorkOrderInput>,
) -> ApiResult<(StatusCode, Json<StationWorkOrderView>)> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let order = server.store().create_station_work_order(input)?;
    Ok((StatusCode::CREATED, Json(order)))
}

pub(crate) async fn update_station_work_order_handler(
    State(server): State<EdgeServer>,
    Path(work_order_id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<UpsertStationWorkOrderInput>,
) -> ApiResult<Json<StationWorkOrderView>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let order = server
        .store()
        .update_station_work_order(&work_order_id, &input)?;
    Ok(Json(order))
}

pub(crate) async fn delete_station_work_order_handler(
    State(server): State<EdgeServer>,
    Path(work_order_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    server.store().delete_station_work_order(&work_order_id)?;
    Ok(StatusCode::NO_CONTENT)
}
