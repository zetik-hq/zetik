//! Structural diff entrypoint for the Four-Eyes comparator.
//!
//! Wraps the neutral `zetik_ir::structural_diff` so the browser can list what
//! changed between two revisions without the enterprise compliance crate. The
//! caller classifies the entries and maps them to bounding boxes.

// Rust guideline compliant 2026-12-10

use zetik_ir::{LabelDocument, structural_diff};

use crate::error::WasmError;

/// Diffs two label documents and returns the structural entries as a JSON array.
///
/// Each entry is `{section, path, kind, before?, after?}`, in the order
/// `zetik_ir::structural_diff` produces. Two identical documents yield `[]`.
///
/// # Errors
///
/// Returns [`WasmError::InvalidDocumentJson`] if either document does not parse,
/// or [`WasmError::Serialization`] if the entries cannot be serialized.
pub fn structural_diff_json_inner(old_json: &str, new_json: &str) -> Result<String, WasmError> {
    let old = parse(old_json)?;
    let new = parse(new_json)?;
    let diff = structural_diff(&old, &new);
    serde_json::to_string(diff.entries()).map_err(|err| WasmError::Serialization {
        reason: err.to_string(),
    })
}

fn parse(json: &str) -> Result<LabelDocument, WasmError> {
    LabelDocument::from_json(json).map_err(|err| WasmError::InvalidDocumentJson {
        reason: err.to_string(),
    })
}
