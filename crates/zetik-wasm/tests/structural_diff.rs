//! Structural diff export behind the Four-Eyes comparator (issue #135).

// Rust guideline compliant 2026-12-11

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on malformed fixtures"
)]

use serde_json::Value as JsonValue;
use zetik_wasm::{WasmError, structural_diff_json_inner};

fn doc(frame_x_um: i64) -> String {
    format!(
        r#"{{
            "ir_version": "1.0",
            "id": "0195f2c0-7a1b-7000-8000-000000000135",
            "canvas": {{
                "width_um": 50000, "height_um": 30000, "corner_radius_um": 0,
                "gap_um": 3000, "media_type": "direct_thermal", "orientation": 0
            }},
            "variables": {{}}, "computed": {{}}, "fragments": [], "translations": {{}},
            "layers": [{{
                "type": "shape_box", "layer_id": "frame",
                "x_um": {frame_x_um}, "y_um": 1000, "width_um": 10000, "height_um": 5000,
                "stroke_um": 400, "corner_radius_um": 0, "filled": false
            }}]
        }}"#
    )
}

#[test]
fn identical_documents_yield_an_empty_array() {
    let json = doc(1000);
    let out = structural_diff_json_inner(&json, &json).expect("diff");
    assert_eq!(out, "[]");
}

#[test]
fn a_100_um_shift_is_reported_with_before_and_after() {
    let out = structural_diff_json_inner(&doc(1000), &doc(1100)).expect("diff");
    let entries: JsonValue = serde_json::from_str(&out).expect("diff output is JSON");
    let entry = &entries[0];
    assert_eq!(entries.as_array().map(Vec::len), Some(1));
    assert_eq!(entry["section"], "layers");
    assert_eq!(entry["path"], "layers.frame.x_um");
    assert_eq!(entry["kind"], "modified");
    assert_eq!(entry["before"], "1000");
    assert_eq!(entry["after"], "1100");
}

#[test]
fn malformed_json_is_an_invalid_document_error() {
    let err = structural_diff_json_inner("{", &doc(1000)).expect_err("malformed JSON is rejected");
    assert!(matches!(err, WasmError::InvalidDocumentJson { .. }));
}
