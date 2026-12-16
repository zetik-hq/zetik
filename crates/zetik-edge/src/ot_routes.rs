//! Axum REST and SSE handlers for the OT Bridge.
//!
//! Every route needs the Admin scope and an Enterprise capability: PLC profiles
//! and telemetry need [`EdgeCapability::OtPlcConnectors`], cameras and escalation
//! policies need [`EdgeCapability::VisionClosedLoop`], coders need
//! [`EdgeCapability::InlineCoders`]. Bodies are parsed after authorization, so a
//! Community edge answers 403 before it looks at the payload.

// Rust guideline compliant 2026-12-14

use std::convert::Infallible;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{delete, get};
use axum::{Json, Router};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::BroadcastStream;

use crate::auth::ApiKeyScope;
use crate::entitlement::EdgeCapability;
use crate::error::EdgeError;
use crate::events::EdgeEvent;
use crate::models::{CreatePrinterEndpointInput, PrinterEndpointRecord};
use crate::ot::{
    CreateOtVisionCameraInput, OtBridgeStatus, OtEscalationPolicyRecord, OtPlcProfileInput,
    OtPlcProfileRecord, OtVisionCameraRecord, VisionEscalationPolicy,
};
use crate::server::{ApiResult, EdgeServer, encode_sse_event};
use crate::store::EdgeStore;

/// Largest accepted OT request body, in bytes.
const MAX_OT_BODY_BYTES: usize = 64 * 1024;

/// Attaches the OT Bridge routes.
pub(crate) fn with_ot_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router
        .route("/api/v1/ot/status", get(ot_status_handler))
        .route(
            "/api/v1/ot/profiles",
            get(list_profiles_handler).post(create_profile_handler),
        )
        .route(
            "/api/v1/ot/profiles/{line_id}",
            get(get_profile_handler)
                .put(update_profile_handler)
                .delete(delete_profile_handler),
        )
        .route(
            "/api/v1/ot/cameras",
            get(list_cameras_handler).post(create_camera_handler),
        )
        .route(
            "/api/v1/ot/cameras/{camera_id}",
            delete(delete_camera_handler),
        )
        .route(
            "/api/v1/ot/escalation-policies/{line_id}",
            get(get_policy_handler).put(put_policy_handler),
        )
        .route(
            "/api/v1/ot/coders",
            get(list_coders_handler).post(create_coder_handler),
        )
        .route(
            "/api/v1/ot/coders/{endpoint_id}",
            delete(delete_coder_handler),
        )
        .route("/api/v1/ot/events", get(ot_events_handler))
}

impl EdgeServer {
    /// Authenticates an administrator and checks an OT capability.
    fn authorize_ot(
        &self,
        headers: &HeaderMap,
        capability: EdgeCapability,
        feature: &str,
    ) -> Result<(), EdgeError> {
        let principal = self.authenticate_request(headers)?;
        principal.require_scope(ApiKeyScope::Admin)?;
        self.require_capability(capability, feature)
    }

    /// Authenticates an administrator and checks the OT PLC connector capability.
    fn authorize_ot_request(&self, headers: &HeaderMap) -> Result<(), EdgeError> {
        self.authorize_ot(
            headers,
            EdgeCapability::OtPlcConnectors,
            "OT Bridge connectors",
        )
    }

    /// Authenticates an administrator and checks the vision closed-loop capability.
    fn authorize_vision_request(&self, headers: &HeaderMap) -> Result<(), EdgeError> {
        self.authorize_ot(
            headers,
            EdgeCapability::VisionClosedLoop,
            "Vision closed loop",
        )
    }

    /// Authenticates an administrator and checks the inline coder capability.
    fn authorize_coder_request(&self, headers: &HeaderMap) -> Result<(), EdgeError> {
        self.authorize_ot(headers, EdgeCapability::InlineCoders, "Inline coders")
    }

    /// Runs a store call off the async runtime.
    async fn with_store<T, F>(&self, call: F) -> Result<T, EdgeError>
    where
        T: Send + 'static,
        F: FnOnce(&EdgeStore) -> Result<T, EdgeError> + Send + 'static,
    {
        let store = self.store();
        tokio::task::spawn_blocking(move || call(&store))
            .await
            .map_err(|err| EdgeError::Internal(format!("OT store task failed: {err}")))?
    }
}

/// Parses a bounded JSON body, mapping every decode failure to 400.
fn parse_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, EdgeError> {
    if body.len() > MAX_OT_BODY_BYTES {
        return Err(EdgeError::BadRequest(format!(
            "request body exceeds {MAX_OT_BODY_BYTES} bytes"
        )));
    }
    serde_json::from_slice(body)
        .map_err(|err| EdgeError::BadRequest(format!("invalid body: {err}")))
}

async fn ot_status_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<OtBridgeStatus>> {
    server.authorize_ot_request(&headers)?;
    Ok(Json(server.ot_bridge().status()))
}

async fn list_profiles_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<OtPlcProfileRecord>>> {
    server.authorize_ot_request(&headers)?;
    Ok(Json(
        server.with_store(EdgeStore::list_ot_plc_profiles).await?,
    ))
}

async fn get_profile_handler(
    State(server): State<EdgeServer>,
    Path(line_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<OtPlcProfileRecord>> {
    server.authorize_ot_request(&headers)?;
    let line = line_id.clone();
    let record = server
        .with_store(move |store| store.get_ot_plc_profile(&line))
        .await?
        .ok_or_else(|| {
            EdgeError::NotFound(format!("OT line `{line_id}` has no handshake profile"))
        })?;
    Ok(Json(record))
}

async fn create_profile_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<OtPlcProfileRecord>)> {
    server.authorize_ot_request(&headers)?;
    let input: OtPlcProfileInput = parse_body(&body)?;
    let record = server
        .with_store(move |store| store.create_ot_plc_profile(input))
        .await?;
    server.ot_bridge().reload();
    Ok((StatusCode::CREATED, Json(record)))
}

async fn update_profile_handler(
    State(server): State<EdgeServer>,
    Path(line_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<OtPlcProfileRecord>> {
    server.authorize_ot_request(&headers)?;
    let input: OtPlcProfileInput = parse_body(&body)?;
    let record = server
        .with_store(move |store| store.update_ot_plc_profile(&line_id, input))
        .await?;
    server.ot_bridge().reload();
    Ok(Json(record))
}

async fn delete_profile_handler(
    State(server): State<EdgeServer>,
    Path(line_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    server.authorize_ot_request(&headers)?;
    server
        .with_store(move |store| store.delete_ot_plc_profile(&line_id))
        .await?;
    server.ot_bridge().reload();
    Ok(StatusCode::NO_CONTENT)
}

/// Optional line filter of the camera list.
#[derive(Debug, Deserialize)]
struct CameraFilter {
    line_id: Option<String>,
}

async fn list_cameras_handler(
    State(server): State<EdgeServer>,
    Query(filter): Query<CameraFilter>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<OtVisionCameraRecord>>> {
    server.authorize_vision_request(&headers)?;
    let cameras = server
        .with_store(move |store| store.list_ot_vision_cameras(filter.line_id.as_deref()))
        .await?;
    Ok(Json(cameras))
}

async fn create_camera_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<OtVisionCameraRecord>)> {
    server.authorize_vision_request(&headers)?;
    let input: CreateOtVisionCameraInput = parse_body(&body)?;
    let record = server
        .with_store(move |store| store.create_ot_vision_camera(input))
        .await?;
    server.ot_bridge().reload();
    Ok((StatusCode::CREATED, Json(record)))
}

async fn delete_camera_handler(
    State(server): State<EdgeServer>,
    Path(camera_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    server.authorize_vision_request(&headers)?;
    server
        .with_store(move |store| store.delete_ot_vision_camera(&camera_id))
        .await?;
    server.ot_bridge().reload();
    Ok(StatusCode::NO_CONTENT)
}

async fn get_policy_handler(
    State(server): State<EdgeServer>,
    Path(line_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<OtEscalationPolicyRecord>> {
    server.authorize_vision_request(&headers)?;
    let record = server
        .with_store(move |store| store.get_ot_escalation_policy(&line_id))
        .await?;
    Ok(Json(record))
}

async fn put_policy_handler(
    State(server): State<EdgeServer>,
    Path(line_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<OtEscalationPolicyRecord>> {
    server.authorize_vision_request(&headers)?;
    let policy: VisionEscalationPolicy = parse_body(&body)?;
    let record = server
        .with_store(move |store| store.put_ot_escalation_policy(&line_id, policy))
        .await?;
    server.ot_bridge().reload();
    Ok(Json(record))
}

async fn list_coders_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<PrinterEndpointRecord>>> {
    server.authorize_coder_request(&headers)?;
    Ok(Json(
        server.with_store(EdgeStore::list_coder_endpoints).await?,
    ))
}

async fn create_coder_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<PrinterEndpointRecord>)> {
    server.authorize_coder_request(&headers)?;
    let input: CreatePrinterEndpointInput = parse_body(&body)?;
    let record = server
        .with_store(move |store| store.create_coder_endpoint(input))
        .await?;
    server.ot_bridge().reload();
    Ok((StatusCode::CREATED, Json(record)))
}

async fn delete_coder_handler(
    State(server): State<EdgeServer>,
    Path(endpoint_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    server.authorize_coder_request(&headers)?;
    server
        .with_store(move |store| store.delete_coder_endpoint(&endpoint_id))
        .await?;
    server.ot_bridge().reload();
    Ok(StatusCode::NO_CONTENT)
}

/// Streams live PLC handshake telemetry as `ot_handshake` SSE events.
async fn ot_events_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>>> {
    server.authorize_ot_request(&headers)?;
    let live = BroadcastStream::new(server.event_receiver()).filter_map(|msg| match msg {
        Ok(event @ EdgeEvent::OtHandshake(_)) => Some(Ok(encode_sse_event(&event))),
        _ => None,
    });
    Ok(Sse::new(live).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    ))
}
