//! Embedded static asset server for the `hub-ui` Control Plane SPA.

// Rust guideline compliant 2026-10-09

use axum::Json;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderName, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;
use serde::Serialize;

/// Custom response header marking the dev/test HTML fallback when `hub-ui` is unbuilt.
const FALLBACK_HEADER_NAME: HeaderName = HeaderName::from_static("x-zetik-ui-fallback");

/// Minimal air-gapped HTML fallback returned when `apps/hub-ui/dist` is not yet built.
const DEV_FALLBACK_HTML: &str = concat!(
    "<!doctype html><html lang=\"en\"><head><meta charset=\"UTF-8\" />",
    "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />",
    "<title>Zetik Hub — Central Control Plane</title></head>",
    "<body><main><h1>Zetik Hub Central Control Plane</h1>",
    "<p>Frontend bundle not built. Run <code>pnpm --filter @zetik/hub-ui build</code> ",
    "and rebuild <code>zetik-hub</code> to embed static assets.</p>",
    "</main></body></html>"
);

#[derive(Embed)]
#[folder = "../../../apps/hub-ui/dist"]
#[allow_missing = true]
struct HubUiAssets;

#[derive(Debug, Serialize)]
struct NotFoundBody {
    error: &'static str,
    message: String,
}

/// Serves embedded `hub-ui` static assets and SPA routes while isolating `/api/*` 404s.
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
        && let Some(asset) = HubUiAssets::get(trimmed)
    {
        return build_asset_response(trimmed, asset.data.into_owned());
    }

    // Serve SPA entrypoint for `/` and client-side navigation routes.
    if let Some(index) = HubUiAssets::get("index.html") {
        return build_asset_response("index.html", index.data.into_owned());
    }

    // Dev/test fallback when `apps/hub-ui/dist` has not been built yet.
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
