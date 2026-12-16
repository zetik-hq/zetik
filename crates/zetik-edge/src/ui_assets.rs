//! Embedded static asset server for the `edge-ui` Fleet Supervision Cockpit SPA.

// Rust guideline compliant 2026-12-08

use axum::Json;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use rust_embed::Embed;
use serde::Serialize;

/// Custom response header marking the dev/test HTML fallback when an embedded UI is unbuilt.
const FALLBACK_HEADER_NAME: HeaderName = HeaderName::from_static("x-zetik-ui-fallback");

/// Minimal air-gapped HTML fallback returned when `apps/edge-ui/dist` is not yet built.
const DEV_FALLBACK_HTML: &str = concat!(
    "<!doctype html><html lang=\"en\"><head><meta charset=\"UTF-8\" />",
    "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />",
    "<title>Zetik Edge — Fleet Supervision Cockpit</title></head>",
    "<body><main><h1>Zetik Edge Fleet Supervision Cockpit</h1>",
    "<p>Frontend bundle not built. Run <code>pnpm --filter @zetik/edge-ui build</code> ",
    "and rebuild <code>zetik-edge</code> to embed static assets.</p>",
    "</main></body></html>"
);

/// Minimal air-gapped HTML fallback returned when `apps/station/dist` is not yet built.
const DEV_STATION_FALLBACK_HTML: &str = concat!(
    "<!doctype html><html lang=\"en\" class=\"dark\" data-theme=\"dark\"><head><meta charset=\"UTF-8\" />",
    "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />",
    "<title>Zetik Station — Shop-Floor Kiosk</title></head>",
    "<body><main><h1>Zetik Station</h1>",
    "<p>Station bundle not built. Run <code>pnpm --filter @zetik/station build</code> ",
    "and rebuild <code>zetik-edge</code> to embed static assets.</p>",
    "</main></body></html>"
);

#[derive(Embed)]
#[folder = "../../apps/edge-ui/dist"]
#[allow_missing = true]
struct EdgeUiAssets;

#[derive(Embed)]
#[folder = "../../apps/station/dist"]
#[allow_missing = true]
struct StationUiAssets;

/// Redirects `/station` to `/station/` so relative asset paths resolve cleanly.
pub(crate) async fn serve_station_redirect() -> Redirect {
    Redirect::permanent("/station/")
}

/// Serves embedded `apps/station` static assets and SPA routes under `/station/`.
pub(crate) async fn serve_station_spa(uri: Uri) -> Response {
    let raw_path = uri.path();
    let subpath = raw_path
        .strip_prefix("/station/")
        .unwrap_or("")
        .trim_start_matches('/');

    if !subpath.is_empty()
        && let Some(asset) = StationUiAssets::get(subpath)
    {
        return build_asset_response(subpath, asset.data.into_owned());
    }

    if let Some(index) = StationUiAssets::get("index.html") {
        return build_asset_response("index.html", index.data.into_owned());
    }

    (
        StatusCode::OK,
        [
            (
                CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            ),
            (CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            (FALLBACK_HEADER_NAME, HeaderValue::from_static("1")),
        ],
        DEV_STATION_FALLBACK_HTML,
    )
        .into_response()
}

#[derive(Debug, Serialize)]
struct NotFoundBody {
    error: &'static str,
    message: String,
}

/// Serves embedded `edge-ui` static assets and SPA routes while isolating `/api/*` 404s.
pub(crate) async fn serve_spa_fallback(uri: Uri) -> Response {
    let raw_path = uri.path();

    // Never return SPA HTML for unknown API endpoints.
    if raw_path == "/api" || raw_path.starts_with("/api/") {
        return (
            StatusCode::NOT_FOUND,
            Json(NotFoundBody {
                error: "not_found",
                message: format!("API route `{raw_path}` not found"),
            }),
        )
            .into_response();
    }

    let trimmed = raw_path.trim_start_matches('/');
    if !trimmed.is_empty()
        && let Some(asset) = EdgeUiAssets::get(trimmed)
    {
        return build_asset_response(trimmed, asset.data.into_owned());
    }

    // Serve SPA entrypoint for `/` and client-side navigation routes.
    if let Some(index) = EdgeUiAssets::get("index.html") {
        return build_asset_response("index.html", index.data.into_owned());
    }

    // Dev/test fallback when `apps/edge-ui/dist` has not been built yet.
    (
        StatusCode::OK,
        [
            (
                CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            ),
            (CACHE_CONTROL, HeaderValue::from_static("no-cache")),
            (FALLBACK_HEADER_NAME, HeaderValue::from_static("1")),
        ],
        DEV_FALLBACK_HTML,
    )
        .into_response()
}

fn build_asset_response(path: &str, bytes: Vec<u8>) -> Response {
    let mime = content_type_for_path(path);
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        StatusCode::OK,
        [
            (CONTENT_TYPE, HeaderValue::from_static(mime)),
            (CACHE_CONTROL, HeaderValue::from_static(cache)),
        ],
        bytes,
    )
        .into_response()
}

fn content_type_for_path(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("");
    match ext {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "png" => "image/png",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
