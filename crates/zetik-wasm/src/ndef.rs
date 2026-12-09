//! NFC NDEF URI payload preview entrypoint for Studio.
//!
//! Returns a JSON outcome rather than an error for an invalid Digital Link, so
//! the browser can show the stable error `code` inline next to the field.

// Rust guideline compliant 2026-10-09

use serde::Serialize;
use zetik_gs1::{AUTH_TAG_AI, DigitalLinkUri, NdefUriRecord};

use crate::error::WasmError;

/// JSON outcome of an NDEF preview, tagged by `status`.
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum NdefOutcome {
    /// The Digital Link is valid; carries the NDEF message and its URI.
    Ok {
        uri: String,
        ndef_hex: String,
        identifier_code: u8,
        short_record: bool,
        byte_length: usize,
        signed: bool,
    },
    /// The input is not a valid Digital Link; carries a stable machine code.
    Invalid { code: &'static str, message: String },
}

/// Builds the NFC NDEF URI record for a GS1 Digital Link.
///
/// Returns a JSON object tagged by `status`. A valid link yields `"ok"` with
/// the canonical `uri`, the NDEF message as `ndef_hex`, its `identifier_code`,
/// `short_record`, `byte_length`, and `signed` (an AI `91` KMAC tag is
/// present). An invalid link yields `"invalid"` with code
/// `invalid_digital_link`, or `invalid_ndef` if the record cannot be encoded.
///
/// # Errors
///
/// Returns [`WasmError::Serialization`] if the outcome cannot be serialized.
pub fn preview_ndef_uri_inner(digital_link: &str) -> Result<String, WasmError> {
    let outcome = match DigitalLinkUri::parse(digital_link.trim()) {
        Ok(link) => match NdefUriRecord::from_digital_link(&link) {
            Ok(record) => NdefOutcome::Ok {
                uri: record.uri().to_owned(),
                ndef_hex: record.to_hex(),
                identifier_code: record.identifier_code(),
                short_record: record.is_short_record(),
                byte_length: record.as_bytes().len(),
                signed: link.get(AUTH_TAG_AI).is_some(),
            },
            Err(err) => NdefOutcome::Invalid {
                code: "invalid_ndef",
                message: err.to_string(),
            },
        },
        Err(err) => NdefOutcome::Invalid {
            code: "invalid_digital_link",
            message: err.to_string(),
        },
    };
    serde_json::to_string(&outcome).map_err(|err| WasmError::Serialization {
        reason: err.to_string(),
    })
}
