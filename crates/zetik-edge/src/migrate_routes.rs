//! Axum REST handlers for the import of legacy streams.
//!
//! `POST /api/v1/migrate/import` imports one legacy stream and works in every edition.
//! `POST /api/v1/migrate/import/batch` imports many streams, one template per label
//! structure, and needs [`EdgeCapability::BatchImport`], which the Pro edition enables.
//! Both routes need the Admin scope.
//!
//! The streams travel in the JSON body, so the routes read and write no file. The name
//! of a stream is only echoed in the response and never used as a path.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use zetik_ir::LabelDocument;
use zetik_migrate::{LegacyLanguage, detect_language};
use zetik_render::ResolvedAsset;

use crate::auth::ApiKeyScope;
use crate::entitlement::EdgeCapability;
use crate::error::EdgeError;
use crate::legacy_batch::{BATCH_FEATURE, BatchSource, run_batch};
use crate::legacy_import::{asset_pbm, import_stream, profile_for};
use crate::pairing::{decode_base64url_nopad, encode_base64url_nopad};
use crate::server::{ApiResult, EdgeServer};

/// Print density assumed when the request gives none, in dots per inch.
const DEFAULT_DPI: u16 = 203;

/// Largest legacy stream accepted in a request, in bytes.
const MAX_STREAM_BYTES: usize = 1024 * 1024;

/// Largest number of streams in one batch request.
const MAX_BATCH_STREAMS: usize = 256;

/// Largest sum of the stream sizes of one batch request, in bytes.
const MAX_BATCH_BYTES: usize = 16 * 1024 * 1024;

/// Largest body of a single import request: one stream in Base64 and its envelope.
const SINGLE_BODY_LIMIT: usize = 2 * 1024 * 1024;

/// Largest body of a batch import request: the streams in Base64 and their envelope.
const BATCH_BODY_LIMIT: usize = 24 * 1024 * 1024;

/// Longest stream name, in characters.
const MAX_NAME_CHARS: usize = 255;

/// Attaches the legacy import routes.
pub(crate) fn with_migrate_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router
        .route(
            "/api/v1/migrate/import",
            post(import_handler).layer(DefaultBodyLimit::max(SINGLE_BODY_LIMIT)),
        )
        .route(
            "/api/v1/migrate/import/batch",
            post(import_batch_handler).layer(DefaultBodyLimit::max(BATCH_BODY_LIMIT)),
        )
}

/// One legacy stream of a request.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StreamInput {
    /// Display name of the stream, echoed in the response.
    name: Option<String>,
    /// Language of the stream; detected from the content when absent.
    language: Option<LegacyLanguage>,
    /// Stream as text, for a stream without binary data.
    text: Option<String>,
    /// Stream as Base64url (RFC 4648 Section 5), padding optional.
    base64url: Option<String>,
}

/// Body of `POST /api/v1/migrate/import`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportInput {
    stream: StreamInput,
    dpi: Option<u16>,
    strict: Option<bool>,
}

/// Body of `POST /api/v1/migrate/import/batch`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchImportInput {
    streams: Vec<StreamInput>,
    dpi: Option<u16>,
    strict: Option<bool>,
}

impl StreamInput {
    /// Checks the stream and decodes its bytes; `position` is its one-based rank.
    fn into_source(self, position: usize) -> Result<BatchSource, EdgeError> {
        let name = match self.name {
            Some(name) => {
                let plain = !name.is_empty()
                    && name.chars().count() <= MAX_NAME_CHARS
                    && !name.chars().any(char::is_control);
                if !plain {
                    return Err(EdgeError::BadRequest(format!(
                        "stream {position}: the name must hold 1 to {MAX_NAME_CHARS} characters \
                         and no control character"
                    )));
                }
                name
            }
            None => format!("stream-{position}"),
        };
        let bytes = match (self.text, self.base64url) {
            (Some(text), None) => text.into_bytes(),
            (None, Some(encoded)) => {
                // Four Base64 characters carry three bytes: refuse before decoding.
                if encoded.len() / 4 * 3 > MAX_STREAM_BYTES + 3 {
                    return Err(too_large(position));
                }
                decode_base64url_nopad(&encoded).map_err(|_| {
                    EdgeError::BadRequest(format!(
                        "stream {position}: 'base64url' is not valid Base64url"
                    ))
                })?
            }
            _ => {
                return Err(EdgeError::BadRequest(format!(
                    "stream {position}: give the stream as 'text' or as 'base64url', not both"
                )));
            }
        };
        if bytes.is_empty() {
            return Err(EdgeError::BadRequest(format!(
                "stream {position}: the stream is empty"
            )));
        }
        if bytes.len() > MAX_STREAM_BYTES {
            return Err(too_large(position));
        }
        let language = self
            .language
            .or_else(|| detect_language(&bytes))
            .ok_or_else(|| {
                "cannot tell the label language: the content is neither ZPL II (no ^XA) nor \
                 TSPL (no known command line); set 'language' to 'zpl' or 'tspl'"
                    .to_owned()
            });
        Ok(BatchSource {
            name,
            bytes,
            language,
        })
    }
}

fn too_large(position: usize) -> EdgeError {
    EdgeError::BadRequest(format!(
        "stream {position}: a legacy stream is at most {MAX_STREAM_BYTES} bytes"
    ))
}

/// Returns the template as a JSON value in its canonical form.
fn document_json(document: &LabelDocument) -> Result<Value, EdgeError> {
    let canonical = document
        .to_canonical_json()
        .map_err(|err| EdgeError::BadRequest(format!("imported document is not valid: {err}")))?;
    serde_json::from_str(&canonical)
        .map_err(|err| EdgeError::BadRequest(format!("imported document is not valid: {err}")))
}

/// Returns the images of a template as binary PBM (`P4`) files in Base64url.
fn assets_json(assets: &BTreeMap<String, ResolvedAsset>) -> Result<Value, EdgeError> {
    let files = assets
        .iter()
        .map(|(reference, asset)| {
            let pbm = asset_pbm(reference, asset)?;
            Ok(json!({
                "reference": reference,
                "format": "pbm",
                "base64url": encode_base64url_nopad(&pbm),
            }))
        })
        .collect::<Result<Vec<_>, EdgeError>>()?;
    Ok(Value::Array(files))
}

fn to_value(value: &impl serde::Serialize) -> Result<Value, EdgeError> {
    serde_json::to_value(value)
        .map_err(|err| EdgeError::BadRequest(format!("import report is not valid: {err}")))
}

/// Imports one stream and builds the response of the single import route.
fn import_one(input: ImportInput) -> Result<Value, EdgeError> {
    let profile = profile_for(input.dpi.unwrap_or(DEFAULT_DPI))?;
    let source = input.stream.into_source(1)?;
    let language = source.language.map_err(EdgeError::BadRequest)?;
    let import = import_stream(
        &source.bytes,
        language,
        profile,
        input.strict.unwrap_or(false),
    )?;
    Ok(json!({
        "name": source.name,
        "language": language,
        "document": document_json(&import.document)?,
        "assets": assets_json(&import.assets)?,
        "report": to_value(&import.report)?,
    }))
}

/// Imports a batch and builds the response of the batch import route.
fn import_many(input: BatchImportInput) -> Result<Value, EdgeError> {
    let dpi = input.dpi.unwrap_or(DEFAULT_DPI);
    profile_for(dpi)?;
    if input.streams.is_empty() || input.streams.len() > MAX_BATCH_STREAMS {
        return Err(EdgeError::BadRequest(format!(
            "a batch holds 1 to {MAX_BATCH_STREAMS} streams, this one holds {}",
            input.streams.len()
        )));
    }
    let sources = (1_usize..)
        .zip(input.streams)
        .map(|(position, stream)| stream.into_source(position))
        .collect::<Result<Vec<_>, _>>()?;
    let total: usize = sources.iter().map(|source| source.bytes.len()).sum();
    if total > MAX_BATCH_BYTES {
        return Err(EdgeError::BadRequest(format!(
            "the streams of a batch hold at most {MAX_BATCH_BYTES} bytes together, \
             these hold {total}"
        )));
    }

    let batch = run_batch(&sources, dpi, input.strict.unwrap_or(false))?;
    let name_of = |index: usize| sources.get(index).map(|source| source.name.as_str());

    let streams: Vec<Value> = sources
        .iter()
        .enumerate()
        .map(|(index, source)| {
            json!({
                "stream": index,
                "name": source.name,
                "language": source.language.as_ref().ok(),
            })
        })
        .collect();
    let groups = (1_usize..)
        .zip(&batch.groups)
        .map(|(structure, group)| {
            Ok(json!({
                "structure": structure,
                "document": document_json(&group.template.document)?,
                "assets": assets_json(&group.template.assets)?,
                "report": to_value(&group.report)?,
            }))
        })
        .collect::<Result<Vec<_>, EdgeError>>()?;
    let failures: Vec<Value> = batch
        .failures
        .iter()
        .map(|failure| {
            json!({
                "stream": failure.stream,
                "name": name_of(failure.stream),
                "error": failure.error,
            })
        })
        .collect();
    Ok(json!({
        "streams": streams,
        "groups": groups,
        "failures": failures,
    }))
}

async fn import_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(input): Json<ImportInput>,
) -> ApiResult<Json<Value>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let response = tokio::task::spawn_blocking(move || import_one(input))
        .await
        .map_err(|err| EdgeError::Storage(format!("legacy import task failed: {err}")))??;
    Ok(Json(response))
}

async fn import_batch_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(input): Json<BatchImportInput>,
) -> ApiResult<Json<Value>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    server.require_capability(EdgeCapability::BatchImport, BATCH_FEATURE)?;
    let response = tokio::task::spawn_blocking(move || import_many(input))
        .await
        .map_err(|err| EdgeError::Storage(format!("legacy import task failed: {err}")))??;
    Ok(Json(response))
}
