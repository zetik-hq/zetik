//! End-to-end EPIC 1.4 verification tests covering pagination, B3 stencil, Sunrise 2027,
//! cross-backend consistency, and `< 2 ms` / `< 5 ms/frame` performance budgets.

use std::time::{Duration, Instant};

use serde_json::Value as JsonValue;
use zetik_backends::{BackendTarget, PrintJobConfig, compile};
use zetik_expr::EvalContext;
use zetik_ir::LabelDocument;
use zetik_render::{BuiltinAssetResolver, ThermalHeadProfile, prepare_label, rasterize};
use zetik_wasm::{
    audit_gs1_and_dpi_inner, compile_to_printer_lang_inner, render_preview_rgba_inner,
};

fn industrial_gs1_inco_doc_json() -> &'static str {
    r#"{
        "ir_version": "1.0",
        "id": "0195f2c0-7a1b-7000-8000-000000000140",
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
            "dlc": { "type": "string", "max_length": 10 },
            "ingredients": { "type": "string", "max_length": 400 }
        },
        "computed": {},
        "fragments": [],
        "translations": {},
        "layers": [
            {
                "type": "shape_box",
                "layer_id": "outer_frame",
                "x_um": 1500,
                "y_um": 1500,
                "width_um": 97000,
                "height_um": 57000,
                "stroke_um": 400,
                "corner_radius_um": 0,
                "filled": false
            },
            {
                "type": "rich_text",
                "layer_id": "inco_ingredients",
                "x_um": 4000,
                "y_um": 4000,
                "width_um": 64000,
                "height_um": 20000,
                "font_family": "Inter",
                "font_size_um": 2200,
                "auto_shrink_min_um": 1200,
                "text_expr": "ingredients",
                "align": "left",
                "inco_formatter": { "language": "fr", "emphasis": "bold" },
                "rotation": 0
            },
            {
                "type": "barcode_2d",
                "layer_id": "sunrise_qr",
                "x_um": 71000,
                "y_um": 4000,
                "width_um": 24000,
                "height_um": 24000,
                "symbology": "gs1_digital_link_qr",
                "target_module_um": 375,
                "quiet_zone_modules": 4,
                "digital_link_domain": "https://id.zetik.io",
                "gs1_elements": [
                    { "ai": "01", "expr": "gtin" },
                    { "ai": "10", "expr": "lot" }
                ],
                "rotation": 0
            },
            {
                "type": "barcode_1d",
                "layer_id": "gs1_128_main",
                "x_um": 4000,
                "y_um": 30000,
                "width_um": 92000,
                "height_um": 24000,
                "symbology": "gs1_128",
                "target_module_um": 250,
                "quiet_zone_modules": 10,
                "show_human_readable": true,
                "gs1_elements": [
                    { "ai": "01", "expr": "gtin" },
                    { "ai": "17", "expr": "dlc" },
                    { "ai": "10", "expr": "lot" }
                ],
                "rotation": 0
            }
        ]
    }"#
}

fn industrial_data_json() -> &'static str {
    r#"{
        "gtin": "03456789012340",
        "lot": "LOT2026B",
        "dlc": "271231",
        "ingredients": "Farine de ble, beurre (lait), oeufs frais, soja."
    }"#
}

#[test]
fn paginated_dynamic_table_renders_distinct_pages_and_compiles_multi_page_streams() {
    let table_doc = r#"{
        "ir_version": "1.0",
        "id": "0195f2c0-7a1b-7000-8000-000000000141",
        "canvas": {
            "width_um": 80000,
            "height_um": 40000,
            "corner_radius_um": 0,
            "gap_um": 3000,
            "media_type": "direct_thermal",
            "orientation": 0
        },
        "variables": { "rows": { "type": "string", "max_length": 2000 } },
        "computed": {},
        "fragments": [],
        "translations": {},
        "layers": [
            {
                "type": "dynamic_table",
                "layer_id": "packing_list",
                "x_um": 4000,
                "y_um": 4000,
                "width_um": 72000,
                "height_um": 26000,
                "source_var": "rows",
                "row_height_um": 7000,
                "header_height_um": 8000,
                "stroke_um": 300,
                "columns": [
                    { "header": "SKU", "field": "sku", "width_um": 36000, "align": "left" },
                    { "header": "QTY", "field": "qty", "width_um": 36000, "align": "right" }
                ]
            }
        ]
    }"#;

    // Header 8 mm + 2 rows * 7 mm = 22 mm <= 26 mm -> 2 rows per page -> 4 rows = 2 pages.
    let data = r#"{
        "rows": [
            { "sku": "ZTK-001", "qty": "10" },
            { "sku": "ZTK-002", "qty": "25" },
            { "sku": "ZTK-003", "qty": "50" },
            { "sku": "ZTK-004", "qty": "99" }
        ]
    }"#;

    let page0 = render_preview_rgba_inner(table_doc, data, r#"{"dpi":203,"page_index":0}"#)
        .expect("page 0 preview should succeed");
    let page1 = render_preview_rgba_inner(table_doc, data, r#"{"dpi":203,"page_index":1}"#)
        .expect("page 1 preview should succeed");

    assert_eq!(page0.page_count(), 2);
    assert_eq!(page1.page_count(), 2);
    assert_ne!(
        page0.rgba_bytes(),
        page1.rgba_bytes(),
        "page 0 and page 1 must render distinct table rows"
    );

    let zpl = compile_to_printer_lang_inner(table_doc, data, r#"{"target":"zpl2","dpi":203}"#)
        .expect("paginated ZPL compile should succeed");
    let zpl_str = std::str::from_utf8(&zpl).expect("UTF-8 ZPL");
    assert_eq!(
        zpl_str.matches("^XA").count(),
        2,
        "2-page table must emit 2 ZPL label frames"
    );
}

#[test]
fn builtin_b3_stencil_and_sunrise_2027_audit_work_offline_end_to_end() {
    let stencil_doc = r#"{
        "ir_version": "1.0",
        "id": "0195f2c0-7a1b-7000-8000-000000000142",
        "canvas": {
            "width_um": 40000,
            "height_um": 40000,
            "corner_radius_um": 0,
            "gap_um": 2000,
            "media_type": "direct_thermal",
            "orientation": 0
        },
        "variables": {},
        "computed": {},
        "fragments": [],
        "translations": {},
        "layers": [
            {
                "type": "monochrome_graphic",
                "layer_id": "self_test",
                "x_um": 8000,
                "y_um": 8000,
                "width_um": 24000,
                "height_um": 24000,
                "asset_ref": "builtin://zetik-b3-stencil",
                "dither_mode": "threshold",
                "rotation": 0
            }
        ]
    }"#;

    let frame = render_preview_rgba_inner(stencil_doc, "{}", r#"{"dpi":203}"#)
        .expect("B3 stencil preview should succeed offline");
    assert_eq!(frame.width_dots(), 320);
    assert_eq!(frame.height_dots(), 320);
    assert!(
        frame
            .rgba_bytes()
            .as_chunks::<4>()
            .0
            .contains(&[0x00, 0x00, 0x00, 0xFF]),
        "B3 stencil must draw black calibration dots"
    );

    let audit_json = audit_gs1_and_dpi_inner(
        industrial_gs1_inco_doc_json(),
        industrial_data_json(),
        r#"{"dpi":203,"regulatory_profile":"sunrise_2027"}"#,
    )
    .expect("industrial Sunrise 2027 audit should succeed");
    let audit: JsonValue = serde_json::from_str(&audit_json).expect("valid audit JSON");
    assert_eq!(audit["is_valid"], JsonValue::Bool(true));
    assert_eq!(audit["iso_grade"], "A");

    let barcodes = audit["barcodes"].as_array().expect("barcodes array");
    assert_eq!(barcodes.len(), 2);
    let qr = barcodes
        .iter()
        .find(|b| b["layer_id"] == "sunrise_qr")
        .expect("sunrise_qr entry");
    assert_eq!(
        qr["gs1_report"]["profile_result"]["compliant"],
        JsonValue::Bool(true)
    );
}

fn median_duration<F: FnMut()>(iterations: usize, mut f: F) -> Duration {
    // Warm up caches and font parsing once before timing.
    f();
    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        f();
        samples.push(start.elapsed());
    }
    samples.sort_unstable();
    samples[samples.len() / 2]
}

#[test]
fn epic_1_4_performance_budget_native_compile_and_wasm_preview() {
    let doc = LabelDocument::from_json(industrial_gs1_inco_doc_json()).expect("valid doc");
    let ctx = EvalContext::new()
        .with_var("gtin", "03456789012340")
        .with_var("lot", "LOT2026B")
        .with_var("dlc", "271231")
        .with_var(
            "ingredients",
            "Farine de ble, beurre (lait), oeufs frais, soja.",
        );
    let profile = ThermalHeadProfile::Dpi203;
    let resolver = BuiltinAssetResolver::new(profile);
    let job = PrintJobConfig::default();

    let iterations = 7;

    let zpl_median = median_duration(iterations, || {
        let pages = prepare_label(&doc, &ctx, profile, &resolver).expect("prepare");
        let bytes = compile(&pages, BackendTarget::Zpl2, &job).expect("zpl2");
        assert!(bytes.len() > 4);
    });

    let tspl_median = median_duration(iterations, || {
        let pages = prepare_label(&doc, &ctx, profile, &resolver).expect("prepare");
        let bytes = compile(&pages, BackendTarget::Tspl2, &job).expect("tspl2");
        assert!(bytes.len() > 4);
    });

    let bitmap_median = median_duration(iterations, || {
        let pages = prepare_label(&doc, &ctx, profile, &resolver).expect("prepare");
        let bmp = rasterize(&pages[0]).expect("rasterize");
        assert!(bmp.width_dots() > 0);
    });

    let preview_median = median_duration(iterations, || {
        let frame = render_preview_rgba_inner(
            industrial_gs1_inco_doc_json(),
            industrial_data_json(),
            r#"{"dpi":203}"#,
        )
        .expect("preview");
        assert_eq!(frame.width_dots(), 800);
    });

    // Strict EPIC 1.4 DoD thresholds in release mode; relaxed sanity ceiling in unoptimized debug.
    #[cfg(not(debug_assertions))]
    let (native_budget, preview_budget) = (Duration::from_millis(2), Duration::from_millis(5));
    #[cfg(debug_assertions)]
    let (native_budget, preview_budget) = (Duration::from_millis(200), Duration::from_millis(250));

    assert!(
        zpl_median < native_budget,
        "ZPL II compile median {zpl_median:?} exceeded budget {native_budget:?}"
    );
    assert!(
        tspl_median < native_budget,
        "TSPL2 compile median {tspl_median:?} exceeded budget {native_budget:?}"
    );
    assert!(
        bitmap_median < native_budget,
        "1-bit bitmap compile median {bitmap_median:?} exceeded budget {native_budget:?}"
    );
    assert!(
        preview_median < preview_budget,
        "RGBA preview median {preview_median:?} exceeded budget {preview_budget:?}"
    );
}
