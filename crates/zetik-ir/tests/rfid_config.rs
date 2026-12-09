//! Integration tests for the IR 1.1 `RfidConfig` schema (`filter_value`).

// Rust guideline compliant 2026-10-09

use zetik_ir::{IrError, IrVersion, LabelDocument, RfidConfig, RfidScheme};

fn document_json(ir_version: &str, rfid: &str) -> String {
    format!(
        r#"{{
            "ir_version": "{ir_version}",
            "id": "0194f1a2-7b3c-7def-8012-3456789abcde",
            "canvas": {{"width_um": 100000, "height_um": 150000, "media_type": "thermal_transfer"}},
            "rfid": {rfid}
        }}"#
    )
}

#[test]
fn rfid_config_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<RfidConfig>();
}

#[test]
fn current_ir_version_is_1_1() {
    assert_eq!(IrVersion::default(), IrVersion::V1_1);
    assert_eq!(IrVersion::V1_1.to_string(), "1.1");
}

#[test]
fn v1_1_document_accepts_filter_value() {
    let json = document_json(
        "1.1",
        r#"{"scheme": "sscc_96", "gs1_company_prefix": "0614141", "serial_expr": "sscc", "filter_value": 3}"#,
    );

    let doc = LabelDocument::from_json(&json).expect("valid IR 1.1 document");

    assert_eq!(doc.ir_version, IrVersion::V1_1);
    let rfid = doc.rfid.expect("rfid config");
    assert_eq!(rfid.scheme, RfidScheme::Sscc96);
    assert_eq!(rfid.filter_value, 3);
}

#[test]
fn v1_0_document_without_filter_value_keeps_validating_and_hashing() {
    let json = document_json(
        "1.0",
        r#"{"scheme": "sscc_96", "gs1_company_prefix": "0614141", "serial_expr": "sscc"}"#,
    );

    let doc = LabelDocument::from_json(&json).expect("valid IR 1.0 document");

    assert_eq!(doc.ir_version, IrVersion::V1_0);
    assert_eq!(doc.rfid.as_ref().map(|rfid| rfid.filter_value), Some(0));
    // A default filter value is not serialized, so IR 1.0 commit ids stay stable.
    let canonical = doc.to_canonical_json().expect("canonical JSON");
    assert!(!canonical.contains("filter_value"));
}

#[test]
fn filter_value_above_seven_is_rejected() {
    let json = document_json(
        "1.1",
        r#"{"scheme": "sscc_96", "serial_expr": "sscc", "filter_value": 8}"#,
    );

    let err = LabelDocument::from_json(&json).expect_err("filter value 8 must fail");

    assert!(matches!(err, IrError::JsonDeserialization { .. }));
}

#[test]
fn v1_0_document_rejects_filter_value() {
    let json = document_json(
        "1.0",
        r#"{"scheme": "sscc_96", "serial_expr": "sscc", "filter_value": 1}"#,
    );

    let err = LabelDocument::from_json(&json).expect_err("IR 1.0 has no filter_value");

    assert!(matches!(err, IrError::JsonDeserialization { .. }));
}

#[test]
fn v1_1_document_accepts_lock_epc() {
    let json = document_json(
        "1.1",
        r#"{"scheme": "sscc_96", "gs1_company_prefix": "0614141", "serial_expr": "sscc", "lock_epc": true}"#,
    );

    let doc = LabelDocument::from_json(&json).expect("valid IR 1.1 document");

    assert_eq!(doc.rfid.map(|rfid| rfid.lock_epc), Some(true));
}

#[test]
fn unlocked_rfid_config_keeps_its_canonical_json_and_commit_id() {
    let json = document_json(
        "1.1",
        r#"{"scheme": "sscc_96", "gs1_company_prefix": "0614141", "serial_expr": "sscc"}"#,
    );
    let explicit_false = document_json(
        "1.1",
        r#"{"scheme": "sscc_96", "gs1_company_prefix": "0614141", "serial_expr": "sscc", "lock_epc": false}"#,
    );

    let doc = LabelDocument::from_json(&json).expect("valid document");
    let doc_false = LabelDocument::from_json(&explicit_false).expect("valid document");

    assert_eq!(doc.rfid.as_ref().map(|rfid| rfid.lock_epc), Some(false));
    let canonical = doc.to_canonical_json().expect("canonical JSON");
    assert!(!canonical.contains("lock_epc"));
    assert_eq!(
        canonical,
        doc_false.to_canonical_json().expect("canonical JSON")
    );
}

#[test]
fn v1_0_document_rejects_lock_epc() {
    let json = document_json(
        "1.0",
        r#"{"scheme": "sscc_96", "serial_expr": "sscc", "lock_epc": true}"#,
    );

    let err = LabelDocument::from_json(&json).expect_err("IR 1.0 has no lock_epc");

    assert!(matches!(err, IrError::JsonDeserialization { .. }));
}

#[test]
fn rfid_config_still_rejects_unknown_fields() {
    let json = document_json(
        "1.1",
        r#"{"scheme": "sscc_96", "serial_expr": "sscc", "write_power": 20}"#,
    );

    let err = LabelDocument::from_json(&json).expect_err("unknown field must fail");

    assert!(matches!(err, IrError::JsonDeserialization { .. }));
}
