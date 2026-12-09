//! Integration tests for the shared RFID EPC resolver (`resolve_rfid_epc`).

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::str::FromStr;

use zetik_expr::EvalContext;
use zetik_ir::{
    Canvas, DocumentId, IrVersion, LabelDocument, MediaType, Orientation, RfidConfig, RfidScheme,
    VariableSpec,
};
use zetik_render::{ResolvedEpc, RfidEpcError, resolve_rfid_epc};

fn document(rfid: RfidConfig, gtin_vars: &[&str]) -> LabelDocument {
    let mut variables = BTreeMap::new();
    for name in gtin_vars {
        variables.insert((*name).to_owned(), VariableSpec::Gs1Gtin14 {});
    }
    LabelDocument {
        ir_version: IrVersion::V1_1,
        id: DocumentId::from_str("0194f1a2-7b3c-7def-8012-3456789abc01").expect("valid UUIDv7"),
        canvas: Canvas {
            width_um: 50_000,
            height_um: 30_000,
            corner_radius_um: 0,
            gap_um: 3_000,
            media_type: MediaType::DirectThermal,
            orientation: Orientation::Deg0,
        },
        variables,
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: Some(rfid),
        translations: BTreeMap::new(),
        layers: Vec::new(),
    }
}

fn config(scheme: RfidScheme, prefix: Option<&str>, serial_expr: &str, filter: u8) -> RfidConfig {
    RfidConfig {
        scheme,
        gs1_company_prefix: prefix.map(str::to_owned),
        serial_expr: serial_expr.to_owned(),
        verify_after_write: true,
        void_pattern_on_fail: false,
        filter_value: filter,
        lock_epc: false,
    }
}

fn sgtin_doc(serial_expr: &str) -> LabelDocument {
    document(
        config(RfidScheme::Sgtin96, Some("0614141"), serial_expr, 3),
        &["gtin"],
    )
}

fn sgtin_data(serial: &str) -> EvalContext {
    EvalContext::new()
        .with_var("gtin", "80614141123458")
        .with_var("serial", serial)
}

fn error_code(doc: &LabelDocument, data: &EvalContext) -> &'static str {
    resolve_rfid_epc(doc, data)
        .expect_err("resolution must fail")
        .code()
}

#[test]
fn sgtin96_resolves_the_tds_example_from_gtin_variable_and_serial_expression() {
    let resolved = resolve_rfid_epc(&sgtin_doc("serial"), &sgtin_data("6789")).expect("resolves");

    assert_eq!(resolved.scheme(), RfidScheme::Sgtin96);
    assert_eq!(resolved.epc_hex(), "3074257BF7194E4000001A85");
    assert_eq!(
        resolved.pure_identity_uri(),
        Some("urn:epc:id:sgtin:0614141.812345.6789")
    );
    assert_eq!(
        resolved.tag_uri(),
        Some("urn:epc:tag:sgtin-96:3.0614141.812345.6789")
    );
}

#[test]
fn serial_expression_is_evaluated_not_only_looked_up() {
    let resolved =
        resolve_rfid_epc(&sgtin_doc(r#"concat("67", "89")"#), &sgtin_data("1")).expect("resolves");

    assert_eq!(resolved.epc_hex(), "3074257BF7194E4000001A85");
}

#[test]
fn sgtin96_serial_violations_map_to_stable_codes() {
    let doc = sgtin_doc("serial");

    assert_eq!(error_code(&doc, &sgtin_data("0042")), "serial_leading_zero");
    assert_eq!(error_code(&doc, &sgtin_data("LOT1")), "serial_non_numeric");
    assert_eq!(
        error_code(&doc, &sgtin_data("274877906944")),
        "serial_too_large"
    );
}

#[test]
fn sgtin96_needs_exactly_one_gtin_variable() {
    let rfid = config(RfidScheme::Sgtin96, Some("0614141"), "serial", 3);
    let data = sgtin_data("6789");

    assert_eq!(
        error_code(&document(rfid.clone(), &[]), &data),
        "missing_gtin_variable"
    );
    assert_eq!(
        error_code(&document(rfid, &["gtin", "gtin_b"]), &data),
        "ambiguous_gtin_variable"
    );
}

#[test]
fn sgtin96_rejects_a_gtin_outside_the_company_prefix() {
    let data = EvalContext::new()
        .with_var("gtin", "80614142123457")
        .with_var("serial", "6789");

    assert_eq!(error_code(&sgtin_doc("serial"), &data), "invalid_gtin");
}

#[test]
fn missing_company_prefix_and_broken_expression_have_codes() {
    let no_prefix = document(config(RfidScheme::Sgtin96, None, "serial", 0), &["gtin"]);
    assert_eq!(
        error_code(&no_prefix, &sgtin_data("6789")),
        "missing_company_prefix"
    );

    assert_eq!(
        error_code(&sgtin_doc("unknown_var"), &sgtin_data("6789")),
        "serial_expression"
    );
}

#[test]
fn sscc96_resolves_from_an_sscc18_value() {
    let doc = document(config(RfidScheme::Sscc96, Some("0614141"), "sscc", 0), &[]);
    let data = EvalContext::new().with_var("sscc", "106141411234567897");

    let resolved = resolve_rfid_epc(&doc, &data).expect("resolves");

    assert_eq!(resolved.scheme(), RfidScheme::Sscc96);
    assert_eq!(
        resolved.pure_identity_uri(),
        Some("urn:epc:id:sscc:0614141.1123456789")
    );
}

#[test]
fn raw_hex_is_normalized_and_has_no_pure_identity() {
    let doc = document(config(RfidScheme::RawHex, None, "payload", 0), &[]);
    let data = EvalContext::new().with_var("payload", "e2801160");

    let resolved = resolve_rfid_epc(&doc, &data).expect("resolves");

    assert_eq!(resolved.epc_hex(), "E2801160");
    assert_eq!(resolved.pure_identity_uri(), None);
    assert_eq!(resolved.tag_uri(), Some("urn:epc:raw:32.xE2801160"));

    let bad = EvalContext::new().with_var("payload", "E28");
    assert_eq!(error_code(&doc, &bad), "invalid_epc");
}

#[test]
fn document_without_rfid_reports_missing_rfid() {
    let mut doc = sgtin_doc("serial");
    doc.rfid = None;

    assert_eq!(error_code(&doc, &sgtin_data("6789")), "missing_rfid");
}

#[test]
fn resolver_types_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ResolvedEpc>();
    assert_send_sync::<RfidEpcError>();
}
