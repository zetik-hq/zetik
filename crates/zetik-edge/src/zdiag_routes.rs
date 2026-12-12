//! Axum handler exporting the Flight Recorder as a sealed `.zdiag` bundle.
//!
//! `POST /api/v1/assist/zdiag/export` needs the Admin scope and
//! [`EdgeCapability::AirGapDiagnostics`], which the Enterprise edition enables. The
//! handler reads every stored frame, and [`seal_zdiag`] scrubs each one with the PII
//! Scrubber before sealing, so no unscrubbed frame leaves the edge. Every export appends
//! a `SUPPORT_ASSIST_ACTION` row to `print_ledger`.
//!
//! The optional JSON body `{"recipient": "support" | "operator"}` picks the key the
//! bundle is sealed to: Zetik Support's pinned key by default, or the key the operator
//! configured in [`crate::EdgeServerConfig::zdiag_operator_recipient`].

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::HeaderMap;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::{IntoResponse as _, Response};
use axum::routing::post;
use serde::Deserialize;
use zetik_assist::seal_zdiag;
use zetik_crypto::compute_content_hash;

use crate::auth::{ApiKeyScope, encode_hex, generate_id};
use crate::cbor::CborValue;
use crate::clock::format_unix_ms_rfc3339;
use crate::entitlement::EdgeCapability;
use crate::error::EdgeError;
use crate::ledger::{LedgerEventInput, SUPPORT_ASSIST_ACTION_EVENT_TYPE};
use crate::server::{ApiResult, EdgeServer};

/// Media type of a `.zdiag` bundle.
pub const ZDIAG_MEDIA_TYPE: &str = "application/vnd.zetik.zdiag";

/// Environment variable holding the operator `.zdiag` recipient spec.
pub const ZDIAG_OPERATOR_RECIPIENT_ENV: &str = "ZETIK_ZDIAG_OPERATOR_RECIPIENT";

/// Parses an operator `.zdiag` recipient spec `<key_id>=<hex encapsulation key>`.
///
/// The hex part is a suite `0x12` hybrid encapsulation key as produced by
/// `HybridEncapsulationKey::to_bytes`. The result goes into
/// [`crate::EdgeServerConfig::zdiag_operator_recipient`].
///
/// # Errors
///
/// Returns a message when the spec has no `=`, the hex is malformed, or the key is
/// not a valid suite `0x12` recipient.
pub fn parse_zdiag_recipient_spec(spec: &str) -> Result<zetik_assist::ZdiagRecipient, String> {
    let (key_id, hex) = spec
        .trim()
        .split_once('=')
        .ok_or_else(|| "zdiag recipient must be `<key_id>=<hex key>`".to_owned())?;
    let hex = hex.trim();
    if hex.is_empty() || !hex.len().is_multiple_of(2) {
        return Err("zdiag recipient key must be non-empty, even-length hex".to_owned());
    }
    let bytes = hex
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|digits| u8::from_str_radix(digits, 16).ok())
                .ok_or_else(|| "zdiag recipient key is not valid hex".to_owned())
        })
        .collect::<Result<Vec<u8>, String>>()?;
    let key = zetik_crypto::HybridEncapsulationKey::from_bytes(&bytes)
        .map_err(|err| format!("invalid zdiag recipient key: {err}"))?;
    zetik_assist::ZdiagRecipient::new(key_id.trim(), key)
        .map_err(|err| format!("invalid zdiag recipient: {err}"))
}

/// Feature name the license refusal quotes.
const ZDIAG_FEATURE: &str = "Air-Gap Diagnostics (.zdiag export)";

/// Largest request body: the recipient choice only.
const EXPORT_BODY_LIMIT: usize = 1024;

/// Attaches the `.zdiag` export route.
pub(crate) fn with_zdiag_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router.route(
        "/api/v1/assist/zdiag/export",
        post(export_handler).layer(DefaultBodyLimit::max(EXPORT_BODY_LIMIT)),
    )
}

/// Key a bundle is sealed to.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RecipientChoice {
    /// Zetik Support's pinned key.
    #[default]
    Support,
    /// The customer or integrator key the operator configured.
    Operator,
}

/// Body of `POST /api/v1/assist/zdiag/export`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportInput {
    #[serde(default)]
    recipient: RecipientChoice,
}

async fn export_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Response> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    server.require_capability(EdgeCapability::AirGapDiagnostics, ZDIAG_FEATURE)?;

    let input: ExportInput = if body.iter().all(u8::is_ascii_whitespace) {
        ExportInput::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|err| EdgeError::BadRequest(format!("invalid export request: {err}")))?
    };
    let recipient = match input.recipient {
        RecipientChoice::Support => server.zdiag_support_recipient().clone(),
        RecipientChoice::Operator => {
            server.zdiag_operator_recipient().cloned().ok_or_else(|| {
                EdgeError::BadRequest("no operator .zdiag recipient key is configured".to_owned())
            })?
        }
    };
    let created_at = format_unix_ms_rfc3339(server.now_unix_ms());
    let store = server.store();
    let actor_id = principal.actor_id;

    let bundle = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, EdgeError> {
        let frames = store.list_flight_frames()?;
        let bundle = seal_zdiag(&frames, &recipient, &created_at)
            .map_err(|err| EdgeError::Storage(format!(".zdiag export failed: {err}")))?;

        let mut payload = BTreeMap::new();
        payload.insert(
            "action".to_owned(),
            CborValue::Text("ZDIAG_EXPORT".to_owned()),
        );
        payload.insert(
            "frame_count".to_owned(),
            CborValue::Unsigned(u64::try_from(frames.len()).unwrap_or(u64::MAX)),
        );
        payload.insert(
            "recipient_key_id".to_owned(),
            CborValue::Text(recipient.key_id().to_owned()),
        );
        payload.insert(
            "bundle_sha512".to_owned(),
            CborValue::Text(encode_hex(compute_content_hash(&bundle).as_bytes())),
        );
        store.append_ledger_event(LedgerEventInput {
            event_id: generate_id("evt")?,
            event_type: SUPPORT_ASSIST_ACTION_EVENT_TYPE.to_owned(),
            job_id: None,
            actor_id,
            payload,
        })?;
        Ok(bundle)
    })
    .await
    .map_err(|err| EdgeError::Storage(format!(".zdiag export task failed: {err}")))??;

    Ok((
        [
            (CONTENT_TYPE, ZDIAG_MEDIA_TYPE),
            (
                CONTENT_DISPOSITION,
                "attachment; filename=\"flight-recorder.zdiag\"",
            ),
        ],
        bundle,
    )
        .into_response())
}
