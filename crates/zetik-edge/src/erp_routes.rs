//! Axum REST, SSE, and inbound ERP webhook/`IDoc` handlers for the ERP Bridge.
//!
//! Every admin route requires the Admin scope and [`EdgeCapability::EnterpriseErp`].
//! Every inbound ERP payload route requires [`EdgeCapability::EnterpriseErp`] before
//! reading or parsing the request body, so Community builds answer `403 Forbidden`
//! naming `"Enterprise"` immediately.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::BroadcastStream;

use crate::auth::ApiKeyScope;
use crate::entitlement::EdgeCapability;
use crate::erp::{
    ErpBridgeStatus, ErpConnectorProfileInput, ErpConnectorProfileRecord, ErpFieldMappingInput,
    ErpFieldMappingRecord, ErpInboundKind, ErpInboundRequest, ErpSubscriptionStateRecord,
    ErpTestConnectionResult, MAX_ERP_ADMIN_BODY_BYTES, MAX_ERP_INBOUND_BODY_BYTES,
};
use crate::error::EdgeError;
use crate::events::EdgeEvent;
use crate::server::{ApiResult, EdgeServer, encode_sse_event};
use crate::store::EdgeStore;

/// Attaches the ERP Bridge admin, SSE, and inbound receiver routes.
pub(crate) fn with_erp_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    let erp_router = Router::new()
        .route("/api/v1/erp/status", get(erp_status_handler))
        .route("/api/v1/erp/events", get(erp_events_handler))
        .route(
            "/api/v1/erp/profiles",
            get(list_profiles_handler).post(create_profile_handler),
        )
        .route(
            "/api/v1/erp/profiles/{profile_id}",
            get(get_profile_handler)
                .put(update_profile_handler)
                .delete(delete_profile_handler),
        )
        .route(
            "/api/v1/erp/profiles/{profile_id}/test-connection",
            post(test_connection_handler),
        )
        .route(
            "/api/v1/erp/mappings",
            get(list_mappings_handler).post(upsert_mapping_handler),
        )
        .route(
            "/api/v1/erp/mappings/{mapping_id}",
            delete(delete_mapping_handler),
        )
        .route("/api/v1/erp/subscriptions", get(list_subscriptions_handler))
        .route(
            "/api/v1/erp/inbound/sap/idoc/{profile_id}",
            post(inbound_sap_idoc_handler),
        )
        .route(
            "/api/v1/erp/inbound/dynamics/bc/webhook/{profile_id}",
            post(inbound_bc_webhook_handler),
        )
        .route(
            "/api/v1/erp/inbound/dynamics/fscm/events/{profile_id}",
            post(inbound_fscm_event_handler),
        )
        // Disable Axum's implicit 2 MiB limit on ERP routes so every handler enforces
        // its own capability gate first and explicit bounded body cap second.
        .layer(DefaultBodyLimit::disable());

    router.merge(erp_router)
}

impl EdgeServer {
    /// Authenticates an administrator and checks [`EdgeCapability::EnterpriseErp`].
    fn authorize_erp_admin(&self, headers: &HeaderMap) -> Result<(), EdgeError> {
        let principal = self.authenticate_request(headers)?;
        principal.require_scope(ApiKeyScope::Admin)?;
        self.require_capability(EdgeCapability::EnterpriseErp, "ERP Bridge")
    }

    /// Runs a blocking ERP store operation off the Tokio runtime.
    async fn with_erp_store<T, F>(&self, call: F) -> Result<T, EdgeError>
    where
        T: Send + 'static,
        F: FnOnce(&EdgeStore) -> Result<T, EdgeError> + Send + 'static,
    {
        let store = self.store();
        tokio::task::spawn_blocking(move || call(&store))
            .await
            .map_err(|err| EdgeError::Internal(format!("ERP store task failed: {err}")))?
    }
}

/// Reads a bounded HTTP body after authorization/capability checks have passed.
async fn read_bounded_request_body(body: Body, max_bytes: usize) -> Result<Vec<u8>, Response> {
    axum::body::to_bytes(body, max_bytes)
        .await
        .map(|bytes| bytes.to_vec())
        .map_err(|_| {
            let payload = serde_json::json!({
                "error": format!("request body exceeds {max_bytes} bytes")
            });
            (StatusCode::PAYLOAD_TOO_LARGE, Json(payload)).into_response()
        })
}

/// Parses a bounded JSON admin payload, mapping oversize bodies to `413` and malformed JSON to `400`.
async fn read_and_parse_admin_json<T: DeserializeOwned>(body: Body) -> Result<T, Response> {
    let bytes = read_bounded_request_body(body, MAX_ERP_ADMIN_BODY_BYTES).await?;
    serde_json::from_slice(&bytes).map_err(|err| {
        let payload = serde_json::json!({
            "error": format!("invalid body: {err}")
        });
        (StatusCode::BAD_REQUEST, Json(payload)).into_response()
    })
}

async fn erp_status_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<ErpBridgeStatus>> {
    server.authorize_erp_admin(&headers)?;
    Ok(Json(server.erp_bridge().status()))
}

/// Streams live ERP connector health snapshots as `erp_status` SSE events.
async fn erp_events_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>>> {
    server.authorize_erp_admin(&headers)?;
    let initial_events: Vec<Result<Event, Infallible>> = server
        .erp_bridge()
        .status()
        .connectors
        .into_iter()
        .map(|connector| Ok(encode_sse_event(&EdgeEvent::ErpStatus(Box::new(connector)))))
        .collect();
    let initial = tokio_stream::iter(initial_events);
    let live = BroadcastStream::new(server.event_receiver()).filter_map(|msg| match msg {
        Ok(event @ EdgeEvent::ErpStatus(_)) => Some(Ok(encode_sse_event(&event))),
        _ => None,
    });
    Ok(Sse::new(initial.chain(live)).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    ))
}

async fn list_profiles_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<ErpConnectorProfileRecord>>> {
    server.authorize_erp_admin(&headers)?;
    Ok(Json(
        server
            .with_erp_store(EdgeStore::list_erp_connector_profiles)
            .await?,
    ))
}

async fn get_profile_handler(
    State(server): State<EdgeServer>,
    Path(profile_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<ErpConnectorProfileRecord>> {
    server.authorize_erp_admin(&headers)?;
    let id = profile_id.clone();
    let record = server
        .with_erp_store(move |store| store.get_erp_connector_profile(&id))
        .await?
        .ok_or_else(|| {
            EdgeError::NotFound(format!("ERP connector profile `{profile_id}` not found"))
        })?;
    Ok(Json(record))
}

async fn create_profile_handler(State(server): State<EdgeServer>, request: Request) -> Response {
    if let Err(err) = server.authorize_erp_admin(request.headers()) {
        return crate::server::error_into_response(err);
    }
    let input: ErpConnectorProfileInput = match read_and_parse_admin_json(request.into_body()).await
    {
        Ok(parsed) => parsed,
        Err(resp) => return resp,
    };
    match server
        .with_erp_store(move |store| store.create_erp_connector_profile(input))
        .await
    {
        Ok(record) => {
            server.erp_bridge().reload();
            (StatusCode::CREATED, Json(record)).into_response()
        }
        Err(err) => crate::server::error_into_response(err),
    }
}

async fn update_profile_handler(
    State(server): State<EdgeServer>,
    Path(profile_id): Path<String>,
    request: Request,
) -> Response {
    if let Err(err) = server.authorize_erp_admin(request.headers()) {
        return crate::server::error_into_response(err);
    }
    let input: ErpConnectorProfileInput = match read_and_parse_admin_json(request.into_body()).await
    {
        Ok(parsed) => parsed,
        Err(resp) => return resp,
    };
    match server
        .with_erp_store(move |store| store.update_erp_connector_profile(&profile_id, input))
        .await
    {
        Ok(record) => {
            server.erp_bridge().reload();
            (StatusCode::OK, Json(record)).into_response()
        }
        Err(err) => crate::server::error_into_response(err),
    }
}

async fn delete_profile_handler(
    State(server): State<EdgeServer>,
    Path(profile_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    server.authorize_erp_admin(&headers)?;
    server
        .with_erp_store(move |store| store.delete_erp_connector_profile(&profile_id))
        .await?;
    server.erp_bridge().reload();
    Ok(StatusCode::NO_CONTENT)
}

async fn test_connection_handler(
    State(server): State<EdgeServer>,
    Path(profile_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<ErpTestConnectionResult>> {
    server.authorize_erp_admin(&headers)?;
    let result = server.erp_bridge().test_connection(&profile_id).await?;
    Ok(Json(result))
}

/// Optional profile filter for listing mappings or subscription states.
#[derive(Debug, Deserialize)]
struct ProfileFilter {
    profile_id: Option<String>,
}

async fn list_mappings_handler(
    State(server): State<EdgeServer>,
    Query(filter): Query<ProfileFilter>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<ErpFieldMappingRecord>>> {
    server.authorize_erp_admin(&headers)?;
    let records = server
        .with_erp_store(move |store| store.list_erp_field_mappings(filter.profile_id.as_deref()))
        .await?;
    Ok(Json(records))
}

async fn upsert_mapping_handler(State(server): State<EdgeServer>, request: Request) -> Response {
    if let Err(err) = server.authorize_erp_admin(request.headers()) {
        return crate::server::error_into_response(err);
    }
    let input: ErpFieldMappingInput = match read_and_parse_admin_json(request.into_body()).await {
        Ok(parsed) => parsed,
        Err(resp) => return resp,
    };
    match server
        .with_erp_store(move |store| store.upsert_erp_field_mapping(input))
        .await
    {
        Ok(record) => {
            server.erp_bridge().reload();
            (StatusCode::OK, Json(record)).into_response()
        }
        Err(err) => crate::server::error_into_response(err),
    }
}

async fn delete_mapping_handler(
    State(server): State<EdgeServer>,
    Path(mapping_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    server.authorize_erp_admin(&headers)?;
    server
        .with_erp_store(move |store| store.delete_erp_field_mapping(&mapping_id))
        .await?;
    server.erp_bridge().reload();
    Ok(StatusCode::NO_CONTENT)
}

async fn list_subscriptions_handler(
    State(server): State<EdgeServer>,
    Query(filter): Query<ProfileFilter>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<ErpSubscriptionStateRecord>>> {
    server.authorize_erp_admin(&headers)?;
    let records = server
        .with_erp_store(move |store| {
            store.list_erp_subscription_states(filter.profile_id.as_deref())
        })
        .await?;
    Ok(Json(records))
}

async fn inbound_sap_idoc_handler(
    State(server): State<EdgeServer>,
    Path(profile_id): Path<String>,
    request: Request,
) -> Response {
    handle_inbound_request(server, ErpInboundKind::SapIdoc, profile_id, request).await
}

async fn inbound_bc_webhook_handler(
    State(server): State<EdgeServer>,
    Path(profile_id): Path<String>,
    request: Request,
) -> Response {
    handle_inbound_request(
        server,
        ErpInboundKind::DynamicsBcWebhook,
        profile_id,
        request,
    )
    .await
}

async fn inbound_fscm_event_handler(
    State(server): State<EdgeServer>,
    Path(profile_id): Path<String>,
    request: Request,
) -> Response {
    handle_inbound_request(
        server,
        ErpInboundKind::DynamicsFscmEvent,
        profile_id,
        request,
    )
    .await
}

async fn handle_inbound_request(
    server: EdgeServer,
    kind: ErpInboundKind,
    profile_id: String,
    request: Request,
) -> Response {
    // Enforce Enterprise capability BEFORE reading or parsing any payload bytes.
    if let Err(err) = server.require_capability(EdgeCapability::EnterpriseErp, "ERP Bridge") {
        return crate::server::error_into_response(err);
    }
    let query = request.uri().query().map(str::to_owned);
    let mut headers = BTreeMap::new();
    for (name, value) in request.headers() {
        if let Ok(text) = value.to_str() {
            headers.insert(name.as_str().to_ascii_lowercase(), text.to_owned());
        }
    }
    let body =
        match read_bounded_request_body(request.into_body(), MAX_ERP_INBOUND_BODY_BYTES).await {
            Ok(bytes) => bytes,
            Err(resp) => return resp,
        };
    let inbound = ErpInboundRequest {
        kind,
        profile_id,
        query,
        headers,
        body,
    };
    match server.erp_bridge().handle_inbound(inbound).await {
        Ok(reply) => {
            let status = StatusCode::from_u16(reply.status_code)
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            Response::builder()
                .status(status)
                .header(CONTENT_TYPE, reply.content_type)
                .body(Body::from(reply.body))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Err(err) => crate::server::error_into_response(err),
    }
}
