//! RFID EPC preview and decode entrypoints for Studio and the GS1 Checker.
//!
//! Both entrypoints return a JSON outcome rather than an error for invalid RFID
//! input, so the browser can show the stable error `code` inline next to the field.

// Rust guideline compliant 2026-10-09

use serde::Serialize;
use zetik_gs1::{DecodedEpc, Epc96, RawEpc, decode_epc96};
use zetik_ir::{LabelDocument, RfidScheme};
use zetik_render::{ResolvedEpc, resolve_rfid_epc};

use crate::error::WasmError;
use crate::options::parse_eval_context;

/// JSON outcome of an EPC preview or decode, tagged by `status`.
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum EpcOutcome {
    /// The EPC is valid; carries its hex and identity URIs.
    Ok {
        scheme: RfidScheme,
        epc_hex: String,
        pure_identity_uri: Option<String>,
        tag_uri: Option<String>,
    },
    /// The RFID input is invalid; carries a stable machine code.
    Invalid { code: &'static str, message: String },
}

impl From<ResolvedEpc> for EpcOutcome {
    fn from(epc: ResolvedEpc) -> Self {
        Self::Ok {
            scheme: epc.scheme(),
            epc_hex: epc.epc_hex().to_owned(),
            pure_identity_uri: epc.pure_identity_uri().map(str::to_owned),
            tag_uri: epc.tag_uri().map(str::to_owned),
        }
    }
}

fn to_json(outcome: &EpcOutcome) -> Result<String, WasmError> {
    serde_json::to_string(outcome).map_err(|err| WasmError::Serialization {
        reason: err.to_string(),
    })
}

/// Resolves the EPC a label's RFID block would encode for the given data.
///
/// Returns a JSON object tagged by `status`. A valid EPC yields `"ok"` with
/// `scheme`, `epc_hex`, `pure_identity_uri` and `tag_uri`. Invalid RFID input
/// yields `"invalid"` with a stable `code` and a human-readable `message`.
///
/// # Errors
///
/// Returns [`WasmError`] if `doc_json` or `data_json` is malformed.
pub fn preview_rfid_epc_inner(doc_json: &str, data_json: &str) -> Result<String, WasmError> {
    let doc = LabelDocument::from_json(doc_json).map_err(|err| WasmError::InvalidDocumentJson {
        reason: err.to_string(),
    })?;
    let ctx = parse_eval_context(data_json, None, None)?;
    let outcome = match resolve_rfid_epc(&doc, &ctx) {
        Ok(epc) => EpcOutcome::from(epc),
        Err(err) => EpcOutcome::Invalid {
            code: err.code(),
            message: err.to_string(),
        },
    };
    to_json(&outcome)
}

/// Decodes an EPC bank hex value into its GS1 identity or raw EPC URI.
///
/// A 96-bit SSCC-96 or SGTIN-96 value decodes to its pure identity and tag
/// URIs. Any other whole number of 16-bit words decodes as a raw EPC. Hex that
/// is not a valid EPC yields `"invalid"` with code `invalid_epc`.
///
/// # Errors
///
/// Returns [`WasmError::Serialization`] if the outcome cannot be serialized.
pub fn decode_epc_inner(hex: &str) -> Result<String, WasmError> {
    let hex = hex.trim();
    let gs1 = hex
        .parse::<Epc96>()
        .ok()
        .and_then(|epc| decode_epc96(epc).ok().map(|decoded| (epc, decoded)));
    let outcome = match gs1 {
        Some((epc, DecodedEpc::Sscc96(sscc))) => EpcOutcome::Ok {
            scheme: RfidScheme::Sscc96,
            epc_hex: epc.to_hex(),
            pure_identity_uri: Some(sscc.pure_identity_uri()),
            tag_uri: Some(sscc.tag_uri()),
        },
        Some((epc, DecodedEpc::Sgtin96(sgtin))) => EpcOutcome::Ok {
            scheme: RfidScheme::Sgtin96,
            epc_hex: epc.to_hex(),
            pure_identity_uri: Some(sgtin.pure_identity_uri()),
            tag_uri: Some(sgtin.tag_uri()),
        },
        _ => decode_raw(hex),
    };
    to_json(&outcome)
}

fn decode_raw(hex: &str) -> EpcOutcome {
    match hex.parse::<RawEpc>() {
        Ok(raw) => EpcOutcome::Ok {
            scheme: RfidScheme::RawHex,
            epc_hex: raw.to_hex(),
            pure_identity_uri: None,
            tag_uri: Some(raw.raw_uri()),
        },
        Err(err) => EpcOutcome::Invalid {
            code: "invalid_epc",
            message: err.to_string(),
        },
    }
}
