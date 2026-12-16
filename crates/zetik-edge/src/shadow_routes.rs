//! Axum REST handlers for shadow campaigns, their sinks, and their captures.
//!
//! Every route needs the Admin scope and the [`EdgeCapability::ShadowCampaigns`]
//! capability, which only the Enterprise edition enables.

// Rust guideline compliant 2026-12-09

use axum::extract::{Path, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use tracing::{Level, event};
use zetik_migrate::Certificate;

use crate::auth::ApiKeyScope;
use crate::entitlement::EdgeCapability;
use crate::error::EdgeError;
use crate::server::{ApiResult, EdgeServer};
use crate::shadow::{
    CreateShadowCampaignInput, CreateShadowSinkInput, SetShadowWatchedFolderInput,
    ShadowCampaignRecord, ShadowCaptureRecord, ShadowComparisonSummary, ShadowSinkRecord,
};
use crate::shadow_certificate::ShadowSampleImage;

/// Attaches the shadow campaign, sink, and capture routes.
pub(crate) fn with_shadow_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router
        .route(
            "/api/v1/shadow/campaigns",
            post(create_campaign_handler).get(list_campaigns_handler),
        )
        .route(
            "/api/v1/shadow/campaigns/{campaign_id}",
            get(get_campaign_handler),
        )
        .route(
            "/api/v1/shadow/campaigns/{campaign_id}/close",
            post(close_campaign_handler),
        )
        .route(
            "/api/v1/shadow/campaigns/{campaign_id}/sinks",
            post(create_sink_handler).get(list_sinks_handler),
        )
        .route(
            "/api/v1/shadow/campaigns/{campaign_id}/captures",
            get(list_captures_handler),
        )
        .route(
            "/api/v1/shadow/campaigns/{campaign_id}/watched-folder",
            put(set_watched_folder_handler),
        )
        .route(
            "/api/v1/shadow/campaigns/{campaign_id}/compare",
            post(rerun_comparison_handler),
        )
        .route(
            "/api/v1/shadow/campaigns/{campaign_id}/certificate",
            post(issue_certificate_handler).get(get_certificate_handler),
        )
        .route(
            "/api/v1/shadow/campaigns/{campaign_id}/certificate.pdf",
            get(get_certificate_pdf_handler),
        )
        .route(
            "/api/v1/shadow/campaigns/{campaign_id}/certificate/samples/{structure}/{image}",
            get(get_certificate_sample_handler),
        )
}

impl EdgeServer {
    /// Authenticates an administrator and checks the shadow campaign capability.
    fn authorize_shadow_request(&self, headers: &HeaderMap) -> Result<(), EdgeError> {
        let principal = self.authenticate_request(headers)?;
        principal.require_scope(ApiKeyScope::Admin)?;
        self.require_capability(EdgeCapability::ShadowCampaigns, "shadow campaigns")
    }

    /// Starts the listeners of every open campaign, as after a restart.
    ///
    /// Does nothing when the license policy does not enable shadow campaigns.
    pub(crate) async fn reload_shadow_sinks(&self) {
        if !self.has_capability(EdgeCapability::ShadowCampaigns) {
            return;
        }
        let sinks = match self.store().list_open_shadow_sinks() {
            Ok(sinks) => sinks,
            Err(err) => {
                event!(Level::WARN, error = %err, "failed to load shadow sinks");
                return;
            }
        };
        for sink in sinks {
            let sink_id = sink.id.clone();
            if let Err(err) = self
                .shadow_sinks()
                .start(self, self.shadow_sink_bind_ip(), sink)
                .await
            {
                event!(Level::WARN, sink_id = %sink_id, error = %err, "failed to start shadow sink");
            }
        }
    }

    /// Stops every shadow sink listener.
    pub(crate) async fn shutdown_shadow_sinks(&self) {
        self.shadow_sinks().stop_all().await;
    }
}

async fn create_campaign_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(input): Json<CreateShadowCampaignInput>,
) -> ApiResult<Json<ShadowCampaignRecord>> {
    server.authorize_shadow_request(&headers)?;
    Ok(Json(server.store().create_shadow_campaign(&input)?))
}

async fn list_campaigns_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<ShadowCampaignRecord>>> {
    server.authorize_shadow_request(&headers)?;
    Ok(Json(server.store().list_shadow_campaigns()?))
}

async fn get_campaign_handler(
    State(server): State<EdgeServer>,
    Path(campaign_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<ShadowCampaignRecord>> {
    server.authorize_shadow_request(&headers)?;
    Ok(Json(server.store().get_shadow_campaign(&campaign_id)?))
}

async fn close_campaign_handler(
    State(server): State<EdgeServer>,
    Path(campaign_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<ShadowCampaignRecord>> {
    server.authorize_shadow_request(&headers)?;
    // Stop the listeners first: their sessions record what they still hold while
    // the campaign accepts captures.
    server.shadow_sinks().stop_campaign(&campaign_id).await;
    // Closing issues the certificate: rendering its samples and PDF is CPU work.
    let campaign = tokio::task::spawn_blocking(move || server.close_shadow_campaign(&campaign_id))
        .await
        .map_err(|err| EdgeError::Storage(format!("shadow campaign close task failed: {err}")))??;
    Ok(Json(campaign))
}

async fn create_sink_handler(
    State(server): State<EdgeServer>,
    Path(campaign_id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<CreateShadowSinkInput>,
) -> ApiResult<Json<ShadowSinkRecord>> {
    server.authorize_shadow_request(&headers)?;
    let sink = server.store().create_shadow_sink(&campaign_id, &input)?;
    if let Err(err) = server
        .shadow_sinks()
        .start(&server, server.shadow_sink_bind_ip(), sink.clone())
        .await
    {
        // A declared sink must listen: drop the declaration when it cannot.
        if let Err(cleanup) = server.store().delete_shadow_sink(&sink.id) {
            event!(Level::WARN, sink_id = %sink.id, error = %cleanup, "failed to remove shadow sink");
        }
        return Err(err.into());
    }
    Ok(Json(sink))
}

async fn list_sinks_handler(
    State(server): State<EdgeServer>,
    Path(campaign_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<ShadowSinkRecord>>> {
    server.authorize_shadow_request(&headers)?;
    Ok(Json(server.store().list_shadow_sinks(&campaign_id)?))
}

async fn list_captures_handler(
    State(server): State<EdgeServer>,
    Path(campaign_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<ShadowCaptureRecord>>> {
    server.authorize_shadow_request(&headers)?;
    Ok(Json(server.store().list_shadow_captures(&campaign_id)?))
}

async fn set_watched_folder_handler(
    State(server): State<EdgeServer>,
    Path(campaign_id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<SetShadowWatchedFolderInput>,
) -> ApiResult<Json<ShadowCampaignRecord>> {
    server.authorize_shadow_request(&headers)?;
    // Resolving the folder reads the filesystem.
    let record = tokio::task::spawn_blocking(move || {
        server.set_shadow_watched_folder(&campaign_id, input.path.as_deref(), input.dpi)
    })
    .await
    .map_err(|err| EdgeError::Storage(format!("shadow watched folder task failed: {err}")))??;
    Ok(Json(record))
}

async fn rerun_comparison_handler(
    State(server): State<EdgeServer>,
    Path(campaign_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<ShadowComparisonSummary>> {
    server.authorize_shadow_request(&headers)?;
    // Rendering every stored stream is CPU work; keep it off the async workers.
    let summary = tokio::task::spawn_blocking(move || server.rerun_shadow_comparison(&campaign_id))
        .await
        .map_err(|err| EdgeError::Storage(format!("shadow comparison task failed: {err}")))??;
    Ok(Json(summary))
}

async fn issue_certificate_handler(
    State(server): State<EdgeServer>,
    Path(campaign_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<Certificate>> {
    server.authorize_shadow_request(&headers)?;
    // Rendering the sample rasters and the PDF is CPU work.
    let certificate =
        tokio::task::spawn_blocking(move || server.issue_shadow_certificate(&campaign_id))
            .await
            .map_err(|err| {
                EdgeError::Storage(format!("shadow certificate task failed: {err}"))
            })??;
    Ok(Json(certificate))
}

async fn get_certificate_handler(
    State(server): State<EdgeServer>,
    Path(campaign_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Json<Certificate>> {
    server.authorize_shadow_request(&headers)?;
    Ok(Json(server.shadow_certificate(&campaign_id)?))
}

async fn get_certificate_pdf_handler(
    State(server): State<EdgeServer>,
    Path(campaign_id): Path<String>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    server.authorize_shadow_request(&headers)?;
    let pdf = server.shadow_certificate_pdf(&campaign_id)?;
    Ok((
        [(CONTENT_TYPE, HeaderValue::from_static("application/pdf"))],
        pdf,
    )
        .into_response())
}

async fn get_certificate_sample_handler(
    State(server): State<EdgeServer>,
    Path((campaign_id, structure, image)): Path<(String, u32, String)>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    server.authorize_shadow_request(&headers)?;
    let image = ShadowSampleImage::parse(&image)?;
    let png = server.shadow_certificate_sample(&campaign_id, structure, image)?;
    Ok(([(CONTENT_TYPE, HeaderValue::from_static("image/png"))], png).into_response())
}
