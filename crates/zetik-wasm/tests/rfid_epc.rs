//! EPC preview and decode contracts exposed through the GS1 Wasm bundle (issue #79).

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on malformed fixtures"
)]

use serde_json::{Value as JsonValue, json};
use zetik_wasm::{decode_epc_inner, preview_rfid_epc_inner};

fn rfid_label(scheme: &str, serial_expr: &str) -> String {
    json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc79",
        "canvas": {
            "width_um": 100_000,
            "height_um": 60_000,
            "corner_radius_um": 0,
            "gap_um": 3000,
            "media_type": "direct_thermal",
            "orientation": 0
        },
        "variables": {
            "gtin": { "type": "gs1_gtin14" },
            "serial": { "type": "string", "max_length": 20 }
        },
        "computed": {},
        "fragments": [],
        "translations": {},
        "layers": [],
        "rfid": {
            "scheme": scheme,
            "gs1_company_prefix": "0614141",
            "serial_expr": serial_expr,
            "filter_value": 3
        }
    })
    .to_string()
}

fn data(serial: &str) -> String {
    json!({ "gtin": "80614141123458", "serial": serial }).to_string()
}

fn parse(json: &str) -> JsonValue {
    serde_json::from_str(json).expect("preview output is JSON")
}

#[test]
fn sgtin96_preview_returns_epc_hex_and_pure_identity_uri() {
    let out =
        preview_rfid_epc_inner(&rfid_label("sgtin_96", "serial"), &data("6789")).expect("preview");

    assert_eq!(
        parse(&out),
        json!({
            "status": "ok",
            "scheme": "sgtin_96",
            "epc_hex": "3074257BF7194E4000001A85",
            "pure_identity_uri": "urn:epc:id:sgtin:0614141.812345.6789",
            "tag_uri": "urn:epc:tag:sgtin-96:3.0614141.812345.6789"
        })
    );
}

#[test]
fn serial_expression_is_evaluated_against_runtime_data() {
    let out = preview_rfid_epc_inner(
        &rfid_label("sgtin_96", r#"concat(serial, "0")"#),
        &data("679"),
    )
    .expect("preview");

    assert_eq!(parse(&out)["epc_hex"], "3074257BF7194E4000001A86");
}

#[test]
fn invalid_serial_is_reported_with_a_stable_code() {
    let out =
        preview_rfid_epc_inner(&rfid_label("sgtin_96", "serial"), &data("06789")).expect("preview");

    let value = parse(&out);
    assert_eq!(value["status"], "invalid");
    assert_eq!(value["code"], "serial_leading_zero");
    assert!(value["message"].as_str().is_some_and(|m| !m.is_empty()));
}

#[test]
fn label_without_rfid_block_is_reported_as_missing_rfid() {
    let mut doc = parse(&rfid_label("sgtin_96", "serial"));
    doc.as_object_mut().expect("object").remove("rfid");

    let out = preview_rfid_epc_inner(&doc.to_string(), &data("6789")).expect("preview");

    assert_eq!(parse(&out)["code"], "missing_rfid");
}

#[test]
fn malformed_document_json_is_an_error() {
    assert!(preview_rfid_epc_inner("{", "{}").is_err());
}

#[test]
fn decode_epc_returns_the_gs1_identity_of_an_epc96() {
    let out = decode_epc_inner("3074257bf7194e4000001a85").expect("decode");

    assert_eq!(
        parse(&out),
        json!({
            "status": "ok",
            "scheme": "sgtin_96",
            "epc_hex": "3074257BF7194E4000001A85",
            "pure_identity_uri": "urn:epc:id:sgtin:0614141.812345.6789",
            "tag_uri": "urn:epc:tag:sgtin-96:3.0614141.812345.6789"
        })
    );
}

#[test]
fn decode_epc_falls_back_to_a_raw_epc_for_unknown_headers() {
    let out = decode_epc_inner("E2801160").expect("decode");

    assert_eq!(
        parse(&out),
        json!({
            "status": "ok",
            "scheme": "raw_hex",
            "epc_hex": "E2801160",
            "pure_identity_uri": null,
            "tag_uri": "urn:epc:raw:32.xE2801160"
        })
    );
}

#[test]
fn decode_epc_rejects_hex_that_is_not_whole_words() {
    let out = decode_epc_inner("E28").expect("decode");

    let value = parse(&out);
    assert_eq!(value["status"], "invalid");
    assert_eq!(value["code"], "invalid_epc");
}
