//! Axum handlers serving license status and the `.zlic` administration routes.
//!
//! `GET /api/v1/license` reports the [`LicenseDetails`] of the node to any
//! authenticated caller. The mutating routes need the Admin scope:
//!
//! - `POST /api/v1/license/zlic`: raw `.zlic` file body.
//! - `POST /api/v1/license/fountain/frames`: one scanned Fountain Code frame as text.
//!   The license is installed as soon as the frames rebuild a complete `.zlic`.
//! - `DELETE /api/v1/license/fountain`: discards an in-flight Fountain Code reception.
//! - `POST /api/v1/license/delegations`: raw License Delegation Certificate body.
//! - `POST /api/v1/license/rebind`: re-binds the Hardware Fingerprint to this host.
//!
//! The verification itself lives behind [`crate::LicensePort`]; Community builds answer
//! 403 on every mutating route. Every license event the port queues is appended to
//! `print_ledger` as a [`LICENSE_EVENT_TYPE`] row after each administrative call.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Serialize;

use crate::auth::{ApiKeyScope, AuthPrincipal, generate_id};
use crate::cbor::CborValue;
use crate::error::EdgeError;
use crate::ledger::{LICENSE_EVENT_TYPE, LedgerEventInput};
use crate::license::{
    FountainIngest, FountainReception, GraceReason, LicenseAdminError, LicenseDetails, LicensePort,
    LicenseStatus,
};
use crate::server::{ApiResult, EdgeServer};

/// Largest accepted `.zlic` body (the `zetik-license` format cap, 16 KiB).
const ZLIC_BODY_LIMIT: usize = 16 * 1024;

/// Largest accepted License Delegation Certificate body (64 KiB).
const DELEGATION_BODY_LIMIT: usize = 64 * 1024;

/// Largest accepted Fountain Code frame body: a QR version 40-L alphanumeric payload
/// (4,296 characters) plus a trailing newline from a scanner.
const FOUNTAIN_FRAME_BODY_LIMIT: usize = 4_296 + 2;

/// Attaches the license status and administration routes.
pub(crate) fn with_license_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router
        .route("/api/v1/license", get(status_handler))
        .route(
            "/api/v1/license/zlic",
            post(install_handler).layer(DefaultBodyLimit::max(ZLIC_BODY_LIMIT)),
        )
        .route(
            "/api/v1/license/fountain/frames",
            post(fountain_frame_handler).layer(DefaultBodyLimit::max(FOUNTAIN_FRAME_BODY_LIMIT)),
        )
        .route("/api/v1/license/fountain", delete(fountain_reset_handler))
        .route(
            "/api/v1/license/delegations",
            post(delegation_handler).layer(DefaultBodyLimit::max(DELEGATION_BODY_LIMIT)),
        )
        .route("/api/v1/license/rebind", post(rebind_handler))
}

impl From<LicenseAdminError> for EdgeError {
    fn from(err: LicenseAdminError) -> Self {
        match err {
            LicenseAdminError::Unsupported => Self::Forbidden(
                "license management requires the Enterprise edition (active edition: community)"
                    .to_owned(),
            ),
            LicenseAdminError::Rejected(message) => Self::BadRequest(message),
            LicenseAdminError::Conflict(message) => Self::Conflict(message),
            LicenseAdminError::Unavailable(message) => Self::ServiceUnavailable(message),
            LicenseAdminError::Internal(message) => Self::Internal(message),
        }
    }
}

/// Fountain Code reception progress in API responses.
#[derive(Debug, Serialize)]
struct FountainProgressView {
    recovered: usize,
    needed: usize,
}

impl From<FountainReception> for FountainProgressView {
    fn from(reception: FountainReception) -> Self {
        Self {
            recovered: reception.recovered,
            needed: reception.needed,
        }
    }
}

/// `GET /api/v1/license` response body.
#[derive(Debug, Serialize)]
struct LicenseView {
    status: &'static str,
    enterprise_features_locked: bool,
    edition: String,
    license_id: Option<String>,
    tenant_id: Option<String>,
    max_sites: Option<u32>,
    hardware_fingerprint: Option<String>,
    /// Offline-rendered QR Code (SVG) of the Hardware Fingerprint, for optical transfer.
    hardware_fingerprint_qr_svg: Option<String>,
    expires_at_unix_ms: Option<i64>,
    grace_ends_at_unix_ms: Option<i64>,
    grace_reason: Option<&'static str>,
    expired_at_unix_ms: Option<i64>,
    fountain: Option<FountainProgressView>,
}

impl From<LicenseDetails> for LicenseView {
    fn from(details: LicenseDetails) -> Self {
        let (expires, grace_ends, reason, expired_at) = status_times(&details.status);
        let qr = details.hardware_fingerprint.as_deref().and_then(qr_svg);
        Self {
            hardware_fingerprint_qr_svg: qr,
            status: details.status.as_str(),
            enterprise_features_locked: details.status.enterprise_features_locked(),
            edition: details.edition,
            license_id: details.license_id,
            tenant_id: details.tenant_id,
            max_sites: details.max_sites,
            hardware_fingerprint: details.hardware_fingerprint,
            expires_at_unix_ms: expires,
            grace_ends_at_unix_ms: grace_ends,
            grace_reason: reason.map(GraceReason::as_str),
            expired_at_unix_ms: expired_at,
            fountain: details.fountain.map(FountainProgressView::from),
        }
    }
}

/// Renders `text` as a QR Code SVG with a four-module quiet zone, or `None` when it
/// does not fit a QR Code.
fn qr_svg(text: &str) -> Option<String> {
    use std::fmt::Write as _;

    const BORDER: u32 = 4;
    let symbol = zetik_render::encode_qr_raw("hardware_fingerprint", text).ok()?;
    let dim = symbol.cols.checked_add(BORDER * 2)?;
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {dim} {dim}" shape-rendering="crispEdges" role="img"><rect width="{dim}" height="{dim}" fill="#FFFFFF"/><path fill="#000000" d=""##
    );
    let cols = usize::try_from(symbol.cols).ok()?;
    for (index, dark) in symbol.modules.iter().enumerate() {
        if *dark {
            let x = index % cols;
            let y = index / cols;
            // Writing to a String cannot fail.
            let _ = write!(
                svg,
                "M{},{}h1v1h-1z",
                x + BORDER as usize,
                y + BORDER as usize
            );
        }
    }
    svg.push_str(r#""/></svg>"#);
    Some(svg)
}

type StatusTimes = (Option<i64>, Option<i64>, Option<GraceReason>, Option<i64>);

fn status_times(status: &LicenseStatus) -> StatusTimes {
    match *status {
        LicenseStatus::Valid { expires_at_unix_ms } => (Some(expires_at_unix_ms), None, None, None),
        LicenseStatus::Grace {
            expires_at_unix_ms,
            grace_ends_at_unix_ms,
            reason,
        } => (
            Some(expires_at_unix_ms),
            Some(grace_ends_at_unix_ms),
            Some(reason),
            None,
        ),
        LicenseStatus::Expired { expired_at_unix_ms } => {
            (None, None, None, Some(expired_at_unix_ms))
        }
        LicenseStatus::Community => (None, None, None, None),
    }
}

/// `POST /api/v1/license/fountain/frames` response body.
#[derive(Debug, Serialize)]
struct FountainFrameView {
    complete: bool,
    recovered: Option<usize>,
    needed: Option<usize>,
    license: Option<LicenseView>,
}

/// `POST /api/v1/license/delegations` response body.
#[derive(Debug, Serialize)]
struct DelegationView {
    cert_id: String,
    license: LicenseView,
}

/// `POST /api/v1/license/rebind` response body.
#[derive(Debug, Serialize)]
struct RebindView {
    hardware_fingerprint: String,
    license: LicenseView,
}

async fn status_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<LicenseView>> {
    let _ = server.authenticate_request(&headers)?;
    let port = server.license_port();
    let details = run_blocking(move || Ok(port.details())).await?;
    Ok(Json(details.into()))
}

fn authorize_admin(server: &EdgeServer, headers: &HeaderMap) -> Result<AuthPrincipal, EdgeError> {
    let principal = server.authenticate_request(headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    Ok(principal)
}

/// Runs a blocking license operation, then appends queued audit events.
async fn admin_call<T, F>(server: &EdgeServer, op: F) -> Result<T, EdgeError>
where
    T: Send + 'static,
    F: FnOnce(&dyn LicensePort) -> Result<T, LicenseAdminError> + Send + 'static,
{
    let port = server.license_port();
    let result = run_blocking(move || op(port.as_ref()).map_err(EdgeError::from)).await;
    server.flush_license_audit_events().await?;
    result
}

async fn run_blocking<T, F>(op: F) -> Result<T, EdgeError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, EdgeError> + Send + 'static,
{
    tokio::task::spawn_blocking(op)
        .await
        .map_err(|err| EdgeError::Internal(format!("license task failed: {err}")))?
}

async fn current_view(server: &EdgeServer) -> Result<LicenseView, EdgeError> {
    let port = server.license_port();
    Ok(run_blocking(move || Ok(port.details())).await?.into())
}

async fn install_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<LicenseView>> {
    let principal = authorize_admin(&server, &headers)?;
    let actor = principal.actor_id;
    let _status = admin_call(&server, move |port| port.install_license(&body, &actor)).await?;
    Ok(Json(current_view(&server).await?))
}

async fn fountain_frame_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<FountainFrameView>> {
    let principal = authorize_admin(&server, &headers)?;
    let frame = std::str::from_utf8(&body)
        .map_err(|_| EdgeError::BadRequest("Fountain Code frame must be UTF-8 text".to_owned()))?
        // A Base45 payload may end with a significant space: drop line breaks only.
        .trim_end_matches(['\r', '\n'])
        .to_owned();
    let actor = principal.actor_id;
    let ingest = admin_call(&server, move |port| {
        port.push_fountain_frame(&frame, &actor)
    })
    .await?;
    let view = match ingest {
        FountainIngest::Pending(progress) => FountainFrameView {
            complete: false,
            recovered: Some(progress.recovered),
            needed: Some(progress.needed),
            license: None,
        },
        FountainIngest::Installed(_) => FountainFrameView {
            complete: true,
            recovered: None,
            needed: None,
            license: Some(current_view(&server).await?),
        },
    };
    Ok(Json(view))
}

async fn fountain_reset_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let _ = authorize_admin(&server, &headers)?;
    admin_call(&server, |port| port.reset_fountain()).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delegation_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<DelegationView>)> {
    let principal = authorize_admin(&server, &headers)?;
    let actor = principal.actor_id;
    let cert_id = admin_call(&server, move |port| port.import_delegation(&body, &actor)).await?;
    Ok((
        StatusCode::CREATED,
        Json(DelegationView {
            cert_id,
            license: current_view(&server).await?,
        }),
    ))
}

async fn rebind_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<RebindView>> {
    let principal = authorize_admin(&server, &headers)?;
    let actor = principal.actor_id;
    let fingerprint = admin_call(&server, move |port| port.rebind_fingerprint(&actor)).await?;
    Ok(Json(RebindView {
        hardware_fingerprint: fingerprint,
        license: current_view(&server).await?,
    }))
}

impl EdgeServer {
    /// Appends every queued license audit event to `print_ledger`.
    ///
    /// HA deployments route each append through the replicated write port. Returns the
    /// number of events written. Enterprise runtimes also call this periodically so
    /// clock and host events raised outside an HTTP call reach the ledger.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] when a ledger append fails; events not yet written are
    /// dropped from the queue, since the port already handed them over.
    pub async fn flush_license_audit_events(&self) -> Result<usize, EdgeError> {
        let port = self.license_port();
        let events = run_blocking(move || Ok(port.drain_audit_events())).await?;
        let count = events.len();
        for event in events {
            let mut payload = BTreeMap::new();
            payload.insert("action".to_owned(), CborValue::Text(event.action));
            for (key, value) in event.attributes {
                payload.insert(key, CborValue::Text(value));
            }
            let input = LedgerEventInput {
                event_id: generate_id("evt")?,
                event_type: LICENSE_EVENT_TYPE.to_owned(),
                job_id: None,
                actor_id: event.actor_id,
                payload,
            };
            if let Some(write_port) = self.replicated_write_port() {
                let _ = write_port.append_ledger_event(input, None).await?;
            } else {
                let store = self.store();
                let _ = run_blocking(move || store.append_ledger_event(input)).await?;
            }
        }
        Ok(count)
    }
}
