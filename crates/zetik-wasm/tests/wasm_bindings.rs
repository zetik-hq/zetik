//! Integration tests for `zetik-wasm` native-testable inner entrypoints and contracts.

use serde_json::Value as JsonValue;
use zetik_wasm::{
    audit_gs1_and_dpi_inner, audit_gs1_string_inner, compile_to_printer_lang_inner,
    render_preview_rgba_inner,
};

fn sample_gs1_label_json() -> String {
    r#"{
        "ir_version": "1.0",
        "id": "0195f2c0-7a1b-7000-8000-000000000031",
        "canvas": {
            "width_um": 100000,
            "height_um": 60000,
            "corner_radius_um": 2000,
            "gap_um": 3000,
            "media_type": "direct_thermal",
            "orientation": 0
        },
        "variables": {
            "gtin": { "type": "gs1_gtin14" },
            "lot": { "type": "string", "max_length": 20 },
            "ingredients": { "type": "string", "max_length": 400 }
        },
        "computed": {},
        "fragments": [],
        "translations": {},
        "layers": [
            {
                "type": "shape_box",
                "layer_id": "border",
                "x_um": 2000,
                "y_um": 2000,
                "width_um": 96000,
                "height_um": 56000,
                "stroke_um": 400,
                "corner_radius_um": 0,
                "filled": false
            },
            {
                "type": "rich_text",
                "layer_id": "inco_text",
                "x_um": 5000,
                "y_um": 5000,
                "width_um": 90000,
                "height_um": 18000,
                "font_family": "Inter",
                "font_size_um": 2400,
                "auto_shrink_min_um": 1200,
                "text_expr": "ingredients",
                "align": "left",
                "inco_formatter": { "language": "fr", "emphasis": "bold" },
                "rotation": 0
            },
            {
                "type": "barcode_1d",
                "layer_id": "gs1_bar",
                "x_um": 5000,
                "y_um": 26000,
                "width_um": 90000,
                "height_um": 26000,
                "symbology": "gs1_128",
                "target_module_um": 250,
                "quiet_zone_modules": 10,
                "show_human_readable": true,
                "gs1_elements": [
                    { "ai": "01", "expr": "gtin" },
                    { "ai": "10", "expr": "lot" }
                ],
                "rotation": 0
            }
        ]
    }"#
    .to_owned()
}

fn sample_data_json() -> &'static str {
    r#"{
        "gtin": "03456789012340",
        "lot": "LOT2026A",
        "ingredients": "Farine de ble, lait entier, oeufs frais."
    }"#
}

#[test]
fn render_preview_rgba_returns_exact_dot_rgba_buffer_and_overlays() {
    let doc_json = sample_gs1_label_json();
    let frame_203 = render_preview_rgba_inner(&doc_json, sample_data_json(), r#"{"dpi":203}"#)
        .expect("203 dpi preview should succeed");

    // 100 mm at 203 dpi (125_000 nm pitch) = 800 dots; 60 mm = 480 dots.
    assert_eq!(frame_203.width_dots(), 800);
    assert_eq!(frame_203.height_dots(), 480);
    assert_eq!(frame_203.page_count(), 1);
    assert_eq!(frame_203.rgba_bytes().len(), 800 * 480 * 4);

    // Must contain both heated black dots and unheated white media.
    let (pixels, rem) = frame_203.rgba_bytes().as_chunks::<4>();
    assert_eq!(rem.len(), 0);
    let has_black = pixels.contains(&[0x00, 0x00, 0x00, 0xFF]);
    let has_white = pixels.contains(&[0xFF, 0xFF, 0xFF, 0xFF]);
    assert!(
        has_black && has_white,
        "preview must contain both ink and media pixels"
    );

    let overlays: Vec<JsonValue> =
        serde_json::from_str(frame_203.overlays_json_str()).expect("valid overlays JSON");
    assert!(
        overlays.iter().any(|o| o["kind"] == "quiet_zone"),
        "overlays must expose Quiet Zone boxes for Studio hatching"
    );

    // Out-of-range page index must return an error.
    let err = render_preview_rgba_inner(
        &doc_json,
        sample_data_json(),
        r#"{"dpi":203,"page_index":3}"#,
    );
    assert!(err.is_err(), "out-of-range page_index must fail");
}

#[test]
fn audit_gs1_string_validates_hri_and_digital_link_with_profiles() {
    let hri_json = audit_gs1_string_inner("(01)03456789012340(10)LOT2026A(17)271231", "{}")
        .expect("valid HRI should audit cleanly");
    let hri_val: JsonValue = serde_json::from_str(&hri_json).expect("valid audit JSON");
    assert_eq!(hri_val["format"], "Hri");
    assert_eq!(hri_val["syntax_errors"].as_array().map(Vec::len), Some(0));
    assert_eq!(hri_val["elements"].as_array().map(Vec::len), Some(3));

    let dl_json = audit_gs1_string_inner(
        "https://id.zetik.io/01/03456789012340/10/LOT2026A",
        r#"{"regulatory_profile":"sunrise_2027"}"#,
    )
    .expect("valid Digital Link should audit cleanly");
    let dl_val: JsonValue = serde_json::from_str(&dl_json).expect("valid audit JSON");
    assert_eq!(dl_val["format"], "DigitalLink");
    assert_eq!(dl_val["profile_result"]["compliant"], JsonValue::Bool(true));

    let bad_opts = audit_gs1_string_inner("(01)03456789012340", "{not-json");
    assert!(bad_opts.is_err(), "malformed options_json must return Err");
}

#[test]
fn compile_to_printer_lang_supports_all_five_targets_and_job_config() {
    let doc_json = sample_gs1_label_json();

    let zpl = compile_to_printer_lang_inner(
        &doc_json,
        sample_data_json(),
        r#"{"target":"zpl2","dpi":203,"copies":3,"speed":6,"darkness":10}"#,
    )
    .expect("zpl2 compile should succeed");
    let zpl_str = std::str::from_utf8(&zpl).expect("ZPL II output is UTF-8/ASCII");
    assert!(zpl_str.contains("^XA") && zpl_str.contains("^XZ"));
    assert!(zpl_str.contains("^PQ3"));
    assert!(zpl_str.contains("^PR6"));
    assert!(zpl_str.contains("^MD10"));

    let tspl = compile_to_printer_lang_inner(
        &doc_json,
        sample_data_json(),
        r#"{"target":"tspl2","dpi":203,"copies":2}"#,
    )
    .expect("tspl2 compile should succeed");
    let tspl_str = String::from_utf8_lossy(&tspl);
    assert!(tspl_str.contains("SIZE ") && tspl_str.contains("PRINT 2"));

    let sbpl = compile_to_printer_lang_inner(
        &doc_json,
        sample_data_json(),
        r#"{"target":"sbpl","dpi":300}"#,
    )
    .expect("sbpl compile should succeed");
    assert!(sbpl.windows(2).any(|w| w == [0x1B, b'A']));
    assert!(sbpl.windows(2).any(|w| w == [0x1B, b'Z']));

    let dpl = compile_to_printer_lang_inner(
        &doc_json,
        sample_data_json(),
        r#"{"target":"dpl","dpi":300,"force_full_raster":true}"#,
    )
    .expect("dpl full-raster compile should succeed");
    assert!(dpl.contains(&0x02), "DPL stream must contain STX (0x02)");

    let pdf = compile_to_printer_lang_inner(
        &doc_json,
        sample_data_json(),
        r#"{
            "target":"pdf_a2b",
            "dpi":300,
            "sheet_layout": {
                "page_width_um": 210000,
                "page_height_um": 297000,
                "columns": 2,
                "rows": 4,
                "margin_left_um": 5000,
                "margin_top_um": 8500,
                "pitch_x_um": 100000,
                "pitch_y_um": 70000
            }
        }"#,
    )
    .expect("pdf_a2b multi-up compile should succeed");
    assert!(pdf.starts_with(b"%PDF-1.7"));

    let bad_target = compile_to_printer_lang_inner(
        &doc_json,
        sample_data_json(),
        r#"{"target":"unknown_lang"}"#,
    );
    assert!(bad_target.is_err(), "unknown backend target must fail");
}

#[test]
fn audit_gs1_and_dpi_reports_grade_a_and_zero_jitter_on_exact_dot_grid() {
    let doc_json = sample_gs1_label_json();
    let report_json = audit_gs1_and_dpi_inner(&doc_json, sample_data_json(), r#"{"dpi":203}"#)
        .expect("audit_gs1_and_dpi should succeed");
    let report: JsonValue = serde_json::from_str(&report_json).expect("valid audit report JSON");

    assert_eq!(report["dpi"], 203);
    assert_eq!(report["dot_pitch_nm"], 125_000);
    assert_eq!(report["is_valid"], JsonValue::Bool(true));
    assert_eq!(report["iso_grade"], "A");
    assert!(report["render_error"].is_null());

    let barcodes = report["barcodes"].as_array().expect("barcodes array");
    assert_eq!(barcodes.len(), 1);
    assert_eq!(barcodes[0]["layer_id"], "gs1_bar");
    assert_eq!(barcodes[0]["symbology"], "gs1_128");
    assert_eq!(barcodes[0]["module_dots"], 2);
    assert_eq!(barcodes[0]["actual_module_nm"], 250_000);
    assert_eq!(barcodes[0]["jitter_nm"], 0);
    assert_eq!(barcodes[0]["promoted_to_ceil"], JsonValue::Bool(false));
    assert_eq!(barcodes[0]["quiet_zone_valid"], JsonValue::Bool(true));
    assert_eq!(
        barcodes[0]["gs1_report"]["syntax_errors"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
}

#[test]
fn audit_gs1_and_dpi_reports_grade_b_on_dot_snapping_promotion_and_grade_f_on_failure() {
    // EAN-13 at 264 um on 203 dpi (125_000 nm pitch): floor = 2 dots (250 um < 264 um),
    // so smart Dot-Snapping promotes to 3 dots (375_000 nm), jitter = +111_000 nm -> Grade B.
    let ean_doc = r#"{
        "ir_version": "1.0",
        "id": "0195f2c0-7a1b-7000-8000-000000000032",
        "canvas": {
            "width_um": 80000,
            "height_um": 40000,
            "corner_radius_um": 0,
            "gap_um": 3000,
            "media_type": "direct_thermal",
            "orientation": 0
        },
        "variables": { "ean": { "type": "string", "max_length": 13 } },
        "computed": {},
        "fragments": [],
        "translations": {},
        "layers": [
            {
                "type": "barcode_1d",
                "layer_id": "ean13_retail",
                "x_um": 5000,
                "y_um": 5000,
                "width_um": 70000,
                "height_um": 28000,
                "symbology": "ean13",
                "target_module_um": 264,
                "quiet_zone_modules": 11,
                "show_human_readable": true,
                "data_expr": "ean",
                "gs1_elements": [],
                "rotation": 0
            }
        ]
    }"#;
    let promoted_json =
        audit_gs1_and_dpi_inner(ean_doc, r#"{"ean":"3456789012340"}"#, r#"{"dpi":203}"#)
            .expect("promoted audit should succeed");
    let promoted: JsonValue = serde_json::from_str(&promoted_json).expect("valid audit JSON");
    assert_eq!(promoted["is_valid"], JsonValue::Bool(true));
    assert_eq!(promoted["iso_grade"], "B");
    assert_eq!(
        promoted["barcodes"][0]["promoted_to_ceil"],
        JsonValue::Bool(true)
    );
    assert_eq!(promoted["barcodes"][0]["module_dots"], 3);
    assert_eq!(promoted["barcodes"][0]["jitter_nm"], 111_000);

    // Bad GTIN check digit -> Grade F (structured audit report, not an Err panic).
    let bad_gtin_json = audit_gs1_and_dpi_inner(
        &sample_gs1_label_json(),
        r#"{
            "gtin": "03456789012349",
            "lot": "LOT2026A",
            "ingredients": "Eau, sel."
        }"#,
        r#"{"dpi":203}"#,
    )
    .expect("bad GTIN should return structured Grade F report");
    let bad_gtin: JsonValue = serde_json::from_str(&bad_gtin_json).expect("valid audit JSON");
    assert_eq!(bad_gtin["is_valid"], JsonValue::Bool(false));
    assert_eq!(bad_gtin["iso_grade"], "F");
    assert!(bad_gtin["render_error"].is_string());
}
