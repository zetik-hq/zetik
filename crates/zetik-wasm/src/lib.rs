//! Isomorphic browser WebAssembly bindings for Zetik Studio and GS1 Checker.
//!
//! Exposes thin `#[wasm_bindgen]` entrypoints backed by pure-Rust, native-testable inner
//! functions so every JSON and binary contract is verified natively and on `wasm32-unknown-unknown`.

// Rust guideline compliant 2026-10-09

#![forbid(unsafe_code)]

mod approval;
mod audit;
mod compile;
mod diff;
mod error;
mod migrate;
mod ndef;
mod options;
mod preview;
mod rfid;

use wasm_bindgen::prelude::{JsError, wasm_bindgen};

#[doc(inline)]
pub use approval::{
    DemoApprovalPayload, DemoApprovalRequest, DemoApprovalSeal, DemoApprovalVerification,
    DemoApprovalVerifyRequest, DemoSignatureMeaning, sign_demo_approval_inner,
    verify_demo_approval_inner,
};
#[doc(inline)]
pub use audit::{
    BarcodeAuditEntry, IsoOpticalGrade, LabelAuditReport, audit_gs1_and_dpi_inner,
    audit_gs1_string_inner,
};
#[doc(inline)]
pub use compile::compile_to_printer_lang_inner;
#[doc(inline)]
pub use diff::structural_diff_json_inner;
#[doc(inline)]
pub use error::WasmError;
#[doc(inline)]
pub use migrate::{
    MAX_LEGACY_STREAM_BYTES, MigrateStreamOptions, MigrationFrame, MigrationReport,
    migrate_legacy_stream_inner,
};
#[doc(inline)]
pub use ndef::preview_ndef_uri_inner;
#[doc(inline)]
pub use options::{
    AuditLabelOptions, AuditStringOptions, CompileOptions, DEFAULT_DPI, PreviewOptions,
};
#[doc(inline)]
pub use preview::{PreviewFrame, render_preview_rgba_inner};
#[doc(inline)]
pub use rfid::{decode_epc_inner, preview_rfid_epc_inner};

/// Audits a label document for GS1 compliance, Dot-Snapping, and ISO grade.
///
/// # Errors
/// Returns a JavaScript `Error` if input JSON strings or options are malformed.
#[wasm_bindgen]
pub fn audit_gs1_and_dpi(
    doc_json: &str,
    data_json: &str,
    options_json: &str,
) -> Result<String, JsError> {
    audit_gs1_and_dpi_inner(doc_json, data_json, options_json)
        .map_err(|err| JsError::new(&err.to_string()))
}

/// Compiles a label document into raw printer stream bytes (`Uint8Array`).
///
/// # Errors
/// Returns a JavaScript `Error` if inputs are malformed, the target is unsupported,
/// or compilation fails.
#[wasm_bindgen]
pub fn compile_to_printer_lang(
    doc_json: &str,
    data_json: &str,
    options_json: &str,
) -> Result<Vec<u8>, JsError> {
    compile_to_printer_lang_inner(doc_json, data_json, options_json)
        .map_err(|err| JsError::new(&err.to_string()))
}

/// Renders a thermal preview frame with raw RGBA pixels and overlay boxes.
///
/// # Errors
/// Returns a JavaScript `Error` if inputs are malformed, `page_index` is out of range,
/// or thermal quantification fails.
#[wasm_bindgen]
pub fn render_preview_rgba(
    doc_json: &str,
    data_json: &str,
    options_json: &str,
) -> Result<PreviewFrame, JsError> {
    render_preview_rgba_inner(doc_json, data_json, options_json)
        .map_err(|err| JsError::new(&err.to_string()))
}

/// Audits a raw GS1 string, HRI, or Digital Link URI for browser callers.
///
/// # Errors
/// Returns a JavaScript `Error` if `options_json` is malformed or invalid.
#[wasm_bindgen]
pub fn audit_gs1_string(raw_input: &str, options_json: &str) -> Result<String, JsError> {
    audit_gs1_string_inner(raw_input, options_json).map_err(|err| JsError::new(&err.to_string()))
}

/// Previews the EPC a label's RFID block encodes, as a JSON outcome.
///
/// Invalid RFID input yields `{"status":"invalid","code",...}`, not an error.
///
/// # Errors
/// Returns a JavaScript `Error` if `doc_json` or `data_json` is malformed.
#[wasm_bindgen]
pub fn preview_rfid_epc(doc_json: &str, data_json: &str) -> Result<String, JsError> {
    preview_rfid_epc_inner(doc_json, data_json).map_err(|err| JsError::new(&err.to_string()))
}

/// Decodes EPC bank hex into its GS1 identity or raw EPC URI, as JSON.
///
/// # Errors
/// Returns a JavaScript `Error` if the outcome cannot be serialized.
#[wasm_bindgen]
pub fn decode_epc(hex: &str) -> Result<String, JsError> {
    decode_epc_inner(hex).map_err(|err| JsError::new(&err.to_string()))
}

/// Diffs two label documents and returns the structural entries as a JSON array.
///
/// # Errors
/// Returns a JavaScript `Error` if either document JSON is malformed.
#[wasm_bindgen]
pub fn structural_diff_json(old_json: &str, new_json: &str) -> Result<String, JsError> {
    structural_diff_json_inner(old_json, new_json).map_err(|err| JsError::new(&err.to_string()))
}

/// Previews the NFC NDEF URI record carrying a GS1 Digital Link, as JSON.
///
/// An invalid link yields `{"status":"invalid","code",...}`, not an error.
///
/// # Errors
/// Returns a JavaScript `Error` if the outcome cannot be serialized.
#[wasm_bindgen]
pub fn preview_ndef_uri(digital_link: &str) -> Result<String, JsError> {
    preview_ndef_uri_inner(digital_link).map_err(|err| JsError::new(&err.to_string()))
}

/// Decompiles a legacy ZPL/TSPL stream into Zetik IR with optical RGBA frames.
///
/// # Errors
/// Returns a JavaScript `Error` if the stream exceeds 512 KiB, options are invalid,
/// or decompilation fails.
#[wasm_bindgen]
pub fn migrate_legacy_stream(
    stream_bytes: &[u8],
    options_json: &str,
) -> Result<MigrationFrame, JsError> {
    migrate_legacy_stream_inner(stream_bytes, options_json)
        .map_err(|err| JsError::new(&err.to_string()))
}

/// Signs an ephemeral 21 CFR Part 11 demo approval with `Ed25519 + ML-DSA-65`.
///
/// # Errors
/// Returns a JavaScript `Error` if `request_json` is malformed or signing fails.
#[wasm_bindgen]
pub fn sign_demo_approval(request_json: &str) -> Result<String, JsError> {
    sign_demo_approval_inner(request_json).map_err(|err| JsError::new(&err.to_string()))
}

/// Verifies an `Ed25519 + ML-DSA-65` demo approval seal under `TemplateApproval`.
///
/// # Errors
/// Returns a JavaScript `Error` if `request_json` is malformed JSON.
#[wasm_bindgen]
pub fn verify_demo_approval(request_json: &str) -> Result<String, JsError> {
    verify_demo_approval_inner(request_json).map_err(|err| JsError::new(&err.to_string()))
}
