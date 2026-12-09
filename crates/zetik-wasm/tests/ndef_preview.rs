//! NFC NDEF payload preview exposed through the GS1 Wasm bundle (issue #86).

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on malformed fixtures"
)]

use serde_json::{Value as JsonValue, json};
use zetik_wasm::preview_ndef_uri_inner;

fn parse(json: &str) -> JsonValue {
    serde_json::from_str(json).expect("preview output is JSON")
}

#[test]
fn signed_digital_link_previews_as_an_ndef_uri_record() {
    let out = preview_ndef_uri_inner(
        "https://id.gs1.org/01/09506000134352/21/SER1?91=ABCD1234EFGH5678IJKL",
    )
    .expect("preview");

    assert_eq!(
        parse(&out),
        json!({
            "status": "ok",
            "uri": "https://id.gs1.org/01/09506000134352/21/SER1?91=ABCD1234EFGH5678IJKL",
            "ndef_hex": "D1013D5504\
                69642E6773312E6F72672F30312F30393530363030303133343335322F32312F\
                534552313F39313D41424344313233344546474835363738494A4B4C",
            "identifier_code": 4,
            "short_record": true,
            "byte_length": 65,
            "signed": true
        })
    );
}

#[test]
fn preview_canonicalizes_the_link_and_flags_a_missing_kmac_tag() {
    let out = preview_ndef_uri_inner("  HTTPS://ID.GS1.ORG/01/09506000134352  ").expect("preview");

    let value = parse(&out);
    assert_eq!(value["status"], "ok");
    assert_eq!(value["uri"], "https://id.gs1.org/01/09506000134352");
    assert_eq!(value["signed"], false);
}

#[test]
fn invalid_digital_link_is_reported_with_a_stable_code() {
    let out = preview_ndef_uri_inner("https://id.gs1.org/01/09506000134353").expect("preview");

    let value = parse(&out);
    assert_eq!(value["status"], "invalid");
    assert_eq!(value["code"], "invalid_digital_link");
    assert!(value["message"].as_str().is_some_and(|m| !m.is_empty()));
}
