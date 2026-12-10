//! Integration tests for the native TSPL2 thermal printer transpiler.

#![expect(
    clippy::too_many_lines,
    reason = "integration tests construct representative multi-layer LabelDocuments inline"
)]

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use zetik_backends::{BackendTarget, PrintJobConfig, compile};
use zetik_expr::EvalContext;
use zetik_ir::{
    AllergenEmphasis, Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology,
    Canvas, DitherMode, DocumentId, DynamicTableLayer, Gs1Element, IncoFormatterConfig, InkChannel,
    IrVersion, LabelDocument, Layer, LineLayer, MediaType, MonochromeGraphicLayer, Orientation,
    RichTextLayer, ShapeBoxLayer, TableColumn, TextAlign,
};
use zetik_render::{
    BUILTIN_B3_STENCIL_URI, BuiltinAssetResolver, EmptyAssetResolver, ThermalHeadProfile,
    prepare_label, rasterize,
};

fn empty_document(width_um: i64, height_um: i64, orientation: Orientation) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::default(),
        id: DocumentId::from_bytes([2u8; 16]),
        canvas: Canvas {
            width_um,
            height_um,
            corner_radius_um: 0,
            gap_um: 3_000,
            media_type: MediaType::DirectThermal,
            orientation,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: Vec::new(),
    }
}

/// Converts a TSPL2 byte stream (which may include raw binary `BITMAP` payloads) into
/// a lossy ASCII string for header/command assertions.
fn lossy_ascii(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn tspl2_emits_media_and_job_headers_from_print_job_config() {
    let doc = empty_document(100_000, 50_000, Orientation::Deg0);
    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let config = PrintJobConfig {
        copies: 3,
        speed: Some(8),
        darkness: Some(10),
        offset_x_um: 2_000,  // 16 dots at 203 dpi
        offset_y_um: -1_000, // -8 dots at 203 dpi
        force_full_raster: false,
        sheet_layout: None,
        rfid: None,
        ..PrintJobConfig::default()
    };

    let bytes = compile(&labels, BackendTarget::Tspl2, &config).expect("compile TSPL2");
    let text = lossy_ascii(&bytes);

    assert!(
        text.contains("SIZE 100 mm,50 mm\r\n"),
        "expected SIZE: {text}"
    );
    assert!(text.contains("GAP 3 mm,0 mm\r\n"), "expected GAP: {text}");
    assert!(
        text.contains("DIRECTION 1,0\r\n"),
        "expected DIRECTION: {text}"
    );
    assert!(text.contains("SPEED 8\r\n"), "expected SPEED: {text}");
    assert!(text.contains("DENSITY 10\r\n"), "expected DENSITY: {text}");
    assert!(
        text.contains("SHIFT -8,16\r\n"),
        "expected SHIFT vert,horiz: {text}"
    );
    assert!(text.contains("CLS\r\n"), "expected CLS: {text}");
    assert!(text.ends_with("PRINT 3,1\r\n"), "expected PRINT: {text}");
}

#[test]
fn tspl2_hybrid_emits_native_boxes_bars_diagonals_and_inverted_bitmaps() {
    let mut doc = empty_document(100_000, 60_000, Orientation::Deg0);
    doc.layers = vec![
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "border".to_owned(),
            x_um: 2_000,
            y_um: 2_000,
            width_um: 96_000,
            height_um: 56_000,
            stroke_um: 500,
            corner_radius_um: 1_000,
            filled: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "badge".to_owned(),
            x_um: 4_000,
            y_um: 4_000,
            width_um: 10_000,
            height_um: 5_000,
            stroke_um: 0,
            corner_radius_um: 0,
            filled: true,
            ink_channel: InkChannel::Black,
        }),
        Layer::Line(LineLayer {
            layer_id: "h_rule".to_owned(),
            x1_um: 4_000,
            y1_um: 12_000,
            x2_um: 96_000,
            y2_um: 12_000,
            stroke_um: 375,
            ink_channel: InkChannel::Black,
        }),
        Layer::Line(LineLayer {
            layer_id: "diag_rule".to_owned(),
            x1_um: 4_000,
            y1_um: 14_000,
            x2_um: 14_000,
            y2_um: 24_000,
            stroke_um: 250,
            ink_channel: InkChannel::Black,
        }),
        Layer::RichText(RichTextLayer {
            layer_id: "ingredients".to_owned(),
            x_um: 4_000,
            y_um: 26_000,
            width_um: 60_000,
            height_um: 20_000,
            font_family: "Inter".to_owned(),
            font_size_um: 2_500,
            auto_shrink_min_um: Some(1_200),
            text_expr: "\"Ingredients: Milk, Wheat flour\"".to_owned(),
            align: TextAlign::Left,
            inco_formatter: Some(IncoFormatterConfig {
                language: "en".to_owned(),
                emphasis: AllergenEmphasis::Bold,
            }),
            rotation: Orientation::Deg0,
            reverse: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::MonochromeGraphic(MonochromeGraphicLayer {
            layer_id: "stencil".to_owned(),
            x_um: 68_000,
            y_um: 16_000,
            width_um: 24_000,
            height_um: 24_000,
            asset_ref: BUILTIN_B3_STENCIL_URI.to_owned(),
            dither_mode: DitherMode::Threshold,
            rotation: Orientation::Deg0,
            ink_channel: InkChannel::Black,
        }),
    ];

    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &BuiltinAssetResolver::new(ThermalHeadProfile::Dpi203),
    )
    .expect("prepare hybrid label");

    let bytes =
        compile(&labels, BackendTarget::Tspl2, &PrintJobConfig::default()).expect("compile TSPL2");
    let text = lossy_ascii(&bytes);

    assert!(text.contains("BOX "), "expected BOX for border: {text}");
    assert!(text.contains("BAR "), "expected BAR for badge/rule: {text}");
    assert!(
        text.contains("DIAGONAL "),
        "expected DIAGONAL for diagonal line: {text}"
    );
    assert_eq!(
        text.matches("BITMAP ").count(),
        2,
        "expected 2 BITMAP blocks (RichText + MonochromeGraphic)"
    );
}

#[test]
fn tspl2_emits_all_seven_barcode_symbologies() {
    let mut doc = empty_document(120_000, 140_000, Orientation::Deg0);
    doc.layers = vec![
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "gs1_128".to_owned(),
            x_um: 4_000,
            y_um: 4_000,
            width_um: 110_000,
            height_um: 18_000,
            symbology: Barcode1dSymbology::Gs1128,
            target_module_um: 250,
            quiet_zone_modules: 10,
            show_human_readable: true,
            data_expr: None,
            gs1_elements: vec![
                Gs1Element {
                    ai: "01".to_owned(),
                    expr: "\"03760123456784\"".to_owned(),
                },
                Gs1Element {
                    ai: "10".to_owned(),
                    expr: "\"LOT2026\"".to_owned(),
                },
                Gs1Element {
                    ai: "17".to_owned(),
                    expr: "\"270630\"".to_owned(),
                },
            ],
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "code128".to_owned(),
            x_um: 4_000,
            y_um: 24_000,
            width_um: 80_000,
            height_um: 16_000,
            symbology: Barcode1dSymbology::Code128Raw,
            target_module_um: 250,
            quiet_zone_modules: 10,
            show_human_readable: false,
            data_expr: Some("\"RAW-128\"".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "ean13".to_owned(),
            x_um: 4_000,
            y_um: 44_000,
            width_um: 60_000,
            height_um: 18_000,
            symbology: Barcode1dSymbology::Ean13,
            target_module_um: 375,
            quiet_zone_modules: 12,
            show_human_readable: true,
            data_expr: Some("\"3760123456784\"".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "itf14".to_owned(),
            x_um: 4_000,
            y_um: 66_000,
            width_um: 110_000,
            height_um: 18_000,
            symbology: Barcode1dSymbology::Itf14,
            target_module_um: 500,
            quiet_zone_modules: 10,
            show_human_readable: true,
            data_expr: Some("\"13760123456781\"".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "gs1_dm".to_owned(),
            x_um: 4_000,
            y_um: 90_000,
            width_um: 30_000,
            height_um: 30_000,
            symbology: Barcode2dSymbology::Gs1DataMatrix,
            target_module_um: 400,
            quiet_zone_modules: 2,
            digital_link_domain: None,
            data_expr: None,
            gs1_elements: vec![
                Gs1Element {
                    ai: "01".to_owned(),
                    expr: "\"03760123456784\"".to_owned(),
                },
                Gs1Element {
                    ai: "10".to_owned(),
                    expr: "\"BATCH1\"".to_owned(),
                },
            ],
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "gs1_qr".to_owned(),
            x_um: 40_000,
            y_um: 90_000,
            width_um: 35_000,
            height_um: 35_000,
            symbology: Barcode2dSymbology::Gs1DigitalLinkQr,
            target_module_um: 400,
            quiet_zone_modules: 4,
            digital_link_domain: Some("https://id.example.com".to_owned()),
            data_expr: None,
            gs1_elements: vec![Gs1Element {
                ai: "01".to_owned(),
                expr: "\"03760123456784\"".to_owned(),
            }],
            rotation: Orientation::Deg90,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "qr_raw".to_owned(),
            x_um: 80_000,
            y_um: 90_000,
            width_um: 35_000,
            height_um: 35_000,
            symbology: Barcode2dSymbology::QrRaw,
            target_module_um: 400,
            quiet_zone_modules: 4,
            digital_link_domain: None,
            data_expr: Some("\"HELLO-TSPL\"".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg180,
        }),
    ];

    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare 7 barcodes");

    let bytes =
        compile(&labels, BackendTarget::Tspl2, &PrintJobConfig::default()).expect("compile TSPL2");
    let text = lossy_ascii(&bytes);

    assert!(text.contains("\"EAN128\""), "expected EAN128: {text}");
    assert!(text.contains("\"128\""), "expected 128: {text}");
    assert!(text.contains("\"EAN13\""), "expected EAN13: {text}");
    assert!(text.contains("\"25\""), "expected ITF-14 (25): {text}");
    assert!(text.contains("DMATRIX "), "expected DMATRIX: {text}");
    assert!(
        text.contains("QRCODE ") && text.contains("https://id.example.com/01/03760123456784"),
        "expected GS1 Digital Link QR: {text}"
    );
    assert!(text.contains("HELLO-TSPL"), "expected raw QR: {text}");
}

#[test]
fn tspl2_force_full_raster_emits_single_bitmap_without_native_primitives() {
    let mut doc = empty_document(100_000, 50_000, Orientation::Deg0);
    doc.layers = vec![
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "border".to_owned(),
            x_um: 2_000,
            y_um: 2_000,
            width_um: 96_000,
            height_um: 46_000,
            stroke_um: 500,
            corner_radius_um: 0,
            filled: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "code".to_owned(),
            x_um: 10_000,
            y_um: 10_000,
            width_um: 80_000,
            height_um: 20_000,
            symbology: Barcode1dSymbology::Code128Raw,
            target_module_um: 250,
            quiet_zone_modules: 10,
            show_human_readable: false,
            data_expr: Some("\"RASTER\"".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
    ];

    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");
    let config = PrintJobConfig {
        force_full_raster: true,
        ..PrintJobConfig::default()
    };

    let bytes = compile(&labels, BackendTarget::Tspl2, &config).expect("compile full raster");
    let text = lossy_ascii(&bytes);

    assert!(!text.contains("BOX "), "full raster must not emit BOX");
    assert!(
        !text.contains("BARCODE "),
        "full raster must not emit BARCODE"
    );
    assert_eq!(
        text.matches("BITMAP 0,0,").count(),
        1,
        "full raster must emit exactly one BITMAP 0,0 block"
    );

    // Verify exact inverted bitmap payload matches rasterize(label).
    let expected_bmp = rasterize(&labels[0]).expect("rasterize");
    let expected_header = format!(
        "BITMAP 0,0,{},{},0,",
        expected_bmp.row_stride_bytes(),
        expected_bmp.height_dots()
    );
    let header_pos = bytes
        .windows(expected_header.len())
        .position(|w| w == expected_header.as_bytes())
        .expect("BITMAP header present");
    let payload_start = header_pos + expected_header.len();
    let payload_len = expected_bmp.as_bytes().len();
    let emitted = &bytes[payload_start..payload_start + payload_len];
    let expected_inverted: Vec<u8> = expected_bmp.as_bytes().iter().map(|&b| !b).collect();
    assert_eq!(emitted, expected_inverted.as_slice());
}

#[test]
fn tspl2_sanitizes_untrusted_payloads_against_command_injection() {
    let mut doc = empty_document(100_000, 50_000, Orientation::Deg0);
    doc.layers = vec![Layer::Barcode2d(Barcode2dLayer {
        layer_id: "qr".to_owned(),
        x_um: 5_000,
        y_um: 5_000,
        width_um: 40_000,
        height_um: 40_000,
        symbology: Barcode2dSymbology::QrRaw,
        target_module_um: 375,
        quiet_zone_modules: 4,
        digital_link_domain: None,
        data_expr: Some("\"SAFE\\\"\\r\\nPRINT 99,1\\r\\n\"".to_owned()),
        gs1_elements: Vec::new(),
        rotation: Orientation::Deg0,
    })];

    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");
    let bytes =
        compile(&labels, BackendTarget::Tspl2, &PrintJobConfig::default()).expect("compile TSPL2");
    let text = lossy_ascii(&bytes);

    assert!(
        !text.contains("\r\nPRINT 99,1\r\n"),
        "untrusted payload must not inject PRINT command: {text}"
    );
    assert!(
        text.contains("\\[\"]"),
        "embedded quote must be escaped as TSPL2 \\[\"]: {text}"
    );
    assert_eq!(
        text.lines().filter(|l| l.starts_with("PRINT ")).count(),
        1,
        "only the legitimate trailing PRINT command may appear as a command line: {text}"
    );
}

#[test]
fn tspl2_handles_multi_page_dynamic_table_labels() {
    let mut doc = empty_document(100_000, 40_000, Orientation::Deg0);
    doc.layers = vec![Layer::DynamicTable(DynamicTableLayer {
        layer_id: "items".to_owned(),
        x_um: 4_000,
        y_um: 4_000,
        width_um: 92_000,
        height_um: 20_000,
        source_var: "rows".to_owned(),
        row_height_um: 6_000,
        header_height_um: 6_000,
        stroke_um: 250,
        columns: vec![
            TableColumn {
                header: "Code".to_owned(),
                field: "code".to_owned(),
                width_um: 40_000,
                align: TextAlign::Left,
            },
            TableColumn {
                header: "Qty".to_owned(),
                field: "qty".to_owned(),
                width_um: 52_000,
                align: TextAlign::Right,
            },
        ],
    })];

    let rows_json = r#"[{"code":"A1","qty":"10"},{"code":"B2","qty":"20"},{"code":"C3","qty":"30"},{"code":"D4","qty":"40"}]"#;
    let ctx = EvalContext::new().with_var("rows", rows_json);
    let labels = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("prepare multi-page table");
    assert!(labels.len() >= 2, "expected paginated label batch");

    let bytes = compile(&labels, BackendTarget::Tspl2, &PrintJobConfig::default())
        .expect("compile multi-page TSPL2");
    let text = lossy_ascii(&bytes);
    assert_eq!(text.matches("CLS\r\n").count(), labels.len());
    assert_eq!(text.matches("PRINT 1,1\r\n").count(), labels.len());
}

#[test]
fn tspl2_is_deterministic_across_all_dpis_and_rotations() {
    let profiles = [
        ThermalHeadProfile::Dpi203,
        ThermalHeadProfile::Dpi300,
        ThermalHeadProfile::Dpi600,
    ];
    let rotations = [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ];

    for profile in profiles {
        for orientation in rotations {
            let mut doc = empty_document(100_000, 60_000, orientation);
            doc.layers = vec![Layer::Barcode1d(Barcode1dLayer {
                layer_id: "gs1".to_owned(),
                x_um: 5_000,
                y_um: 8_000,
                width_um: 90_000,
                height_um: 20_000,
                symbology: Barcode1dSymbology::Gs1128,
                target_module_um: 250,
                quiet_zone_modules: 10,
                show_human_readable: true,
                data_expr: None,
                gs1_elements: vec![Gs1Element {
                    ai: "01".to_owned(),
                    expr: "\"03760123456784\"".to_owned(),
                }],
                rotation: Orientation::Deg0,
            })];
            let labels = prepare_label(&doc, &EvalContext::new(), profile, &EmptyAssetResolver)
                .expect("prepare");
            for force_full_raster in [false, true] {
                let config = PrintJobConfig {
                    force_full_raster,
                    ..PrintJobConfig::default()
                };
                let first = compile(&labels, BackendTarget::Tspl2, &config).expect("first");
                let second = compile(&labels, BackendTarget::Tspl2, &config).expect("second");
                assert_eq!(first, second, "TSPL2 output must be deterministic");
            }
        }
    }
}

// Wall-clock budgets fail on a loaded machine regardless of code quality, so the
// default gate skips this test. Measure it on an idle machine in release mode:
// `cargo test --release -p zetik-backends --test tspl_backend -- --ignored budget`
#[test]
#[ignore = "wall-clock budget; run with `cargo test --release -p zetik-backends -- --ignored budget`"]
fn tspl2_representative_gs1_inco_label_compiles_under_2ms_budget() {
    use std::time::Instant;

    let mut doc = empty_document(100_000, 60_000, Orientation::Deg0);
    doc.layers = vec![
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "border".to_owned(),
            x_um: 2_000,
            y_um: 2_000,
            width_um: 96_000,
            height_um: 56_000,
            stroke_um: 500,
            corner_radius_um: 500,
            filled: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::RichText(RichTextLayer {
            layer_id: "inco".to_owned(),
            x_um: 5_000,
            y_um: 5_000,
            width_um: 65_000,
            height_um: 18_000,
            font_family: "Inter".to_owned(),
            font_size_um: 2_000,
            auto_shrink_min_um: Some(1_200),
            text_expr: "\"Ingredients: Milk, Wheat flour, Hazelnuts, Salt\"".to_owned(),
            align: TextAlign::Left,
            inco_formatter: Some(IncoFormatterConfig {
                language: "en".to_owned(),
                emphasis: AllergenEmphasis::Bold,
            }),
            rotation: Orientation::Deg0,
            reverse: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "dm".to_owned(),
            x_um: 74_000,
            y_um: 5_000,
            width_um: 20_000,
            height_um: 20_000,
            symbology: Barcode2dSymbology::Gs1DataMatrix,
            target_module_um: 400,
            quiet_zone_modules: 2,
            digital_link_domain: None,
            data_expr: None,
            gs1_elements: vec![
                Gs1Element {
                    ai: "01".to_owned(),
                    expr: "\"03760123456784\"".to_owned(),
                },
                Gs1Element {
                    ai: "10".to_owned(),
                    expr: "\"LOT2026\"".to_owned(),
                },
            ],
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "gs1_128".to_owned(),
            x_um: 5_000,
            y_um: 32_000,
            width_um: 90_000,
            height_um: 20_000,
            symbology: Barcode1dSymbology::Gs1128,
            target_module_um: 250,
            quiet_zone_modules: 10,
            show_human_readable: true,
            data_expr: None,
            gs1_elements: vec![
                Gs1Element {
                    ai: "01".to_owned(),
                    expr: "\"03760123456784\"".to_owned(),
                },
                Gs1Element {
                    ai: "17".to_owned(),
                    expr: "\"270630\"".to_owned(),
                },
                Gs1Element {
                    ai: "10".to_owned(),
                    expr: "\"LOT2026\"".to_owned(),
                },
            ],
            rotation: Orientation::Deg0,
        }),
    ];

    let ctx = EvalContext::new();
    let config = PrintJobConfig::default();

    let warmup =
        prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver).expect("warmup");
    let _ = compile(&warmup, BackendTarget::Tspl2, &config).expect("warmup compile");

    let iterations: u32 = 20;
    let start = Instant::now();
    for _ in 0..iterations {
        let labels = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
            .expect("prepare");
        let tspl = compile(&labels, BackendTarget::Tspl2, &config).expect("compile");
        assert!(tspl.len() > 20);
    }
    let elapsed_us = start.elapsed().as_micros() / u128::from(iterations);

    #[cfg(not(debug_assertions))]
    assert!(
        elapsed_us < 2_000,
        "TSPL2 compile took {elapsed_us} us (budget: < 2000 us)"
    );
    #[cfg(debug_assertions)]
    assert!(
        elapsed_us < 50_000,
        "debug-mode TSPL2 compile took {elapsed_us} us"
    );
}

#[test]
fn tspl2_dmatrix_and_1d_barcodes_emit_exact_rotation_params_and_rotated_anchors() {
    use zetik_render::QuantizedLayer;

    for rotation in [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ] {
        let (w_1d, h_1d) = match rotation {
            Orientation::Deg0 | Orientation::Deg180 => (60_000, 15_000),
            Orientation::Deg90 | Orientation::Deg270 => (15_000, 60_000),
        };
        let mut doc = empty_document(100_000, 100_000, Orientation::Deg0);
        doc.layers = vec![
            Layer::Barcode1d(Barcode1dLayer {
                layer_id: "b1d".to_owned(),
                x_um: 5_000,
                y_um: 5_000,
                width_um: w_1d,
                height_um: h_1d,
                symbology: Barcode1dSymbology::Code128Raw,
                target_module_um: 250,
                quiet_zone_modules: 10,
                show_human_readable: false,
                data_expr: Some("\"ROT128\"".to_owned()),
                gs1_elements: Vec::new(),
                rotation,
            }),
            Layer::Barcode2d(Barcode2dLayer {
                layer_id: "dm2d".to_owned(),
                x_um: 70_000,
                y_um: 10_000,
                width_um: 20_000,
                height_um: 20_000,
                symbology: Barcode2dSymbology::Gs1DataMatrix,
                target_module_um: 400,
                quiet_zone_modules: 2,
                digital_link_domain: None,
                data_expr: None,
                gs1_elements: vec![Gs1Element {
                    ai: "01".to_owned(),
                    expr: "\"03760123456784\"".to_owned(),
                }],
                rotation,
            }),
        ];

        let labels = prepare_label(
            &doc,
            &EvalContext::new(),
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("prepare rotated barcodes");
        let bytes = compile(&labels, BackendTarget::Tspl2, &PrintJobConfig::default())
            .expect("compile TSPL2");
        let text = lossy_ascii(&bytes);

        let b1d = match &labels[0].layers[0] {
            QuantizedLayer::Barcode1d(b) => b,
            other => panic!("expected Barcode1d, got {other:?}"),
        };
        let dm = match &labels[0].layers[1] {
            QuantizedLayer::Barcode2d(b) => b,
            other => panic!("expected Barcode2d, got {other:?}"),
        };

        let expected_anchor = |r: zetik_render::DotRect| match rotation {
            Orientation::Deg0 => (r.x, r.y),
            Orientation::Deg90 => (r.right(), r.y),
            Orientation::Deg180 => (r.right(), r.bottom()),
            Orientation::Deg270 => (r.x, r.bottom()),
        };

        let (bx, by) = expected_anchor(b1d.symbol_bounds);
        let expected_1d_prefix = format!("BARCODE {bx},{by},\"128\",");
        assert!(
            text.contains(&expected_1d_prefix),
            "expected rotated 1D anchor `{expected_1d_prefix}` for {rotation:?}, got:\n{text}"
        );

        let (dx, dy) = expected_anchor(dm.symbol_bounds);
        let rot_deg = rotation.degrees();
        let expected_dm = format!(
            "DMATRIX {dx},{dy},{},{},x{},r{rot_deg},row{},col{},\"~10103760123456784\"\r\n",
            dm.symbol_bounds.width, dm.symbol_bounds.height, dm.module_dots, dm.rows, dm.cols
        );
        assert!(
            text.contains(&expected_dm),
            "expected exact DMATRIX `{expected_dm}` for {rotation:?}, got:\n{text}"
        );
        assert!(
            !text.contains(&format!(",a{rot_deg},")),
            "DMATRIX must not emit invalid a{{rot}} parameter: {text}"
        );
    }
}

fn code128_b_document(data_expr: &str) -> LabelDocument {
    let mut doc = empty_document(100_000, 40_000, Orientation::Deg0);
    doc.layers = vec![Layer::Barcode1d(Barcode1dLayer {
        layer_id: "serial".to_owned(),
        x_um: 4_000,
        y_um: 4_000,
        width_um: 92_000,
        height_um: 18_000,
        symbology: Barcode1dSymbology::Code128B,
        target_module_um: 250,
        quiet_zone_modules: 10,
        show_human_readable: false,
        data_expr: Some(data_expr.to_owned()),
        gs1_elements: Vec::new(),
        rotation: Orientation::Deg0,
    })];
    doc
}

#[test]
fn code128_b_is_emitted_as_128m_with_an_explicit_start_b() {
    let labels = prepare_label(
        &code128_b_document("\"SN000501\""),
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let tspl = String::from_utf8(
        compile(&labels, BackendTarget::Tspl2, &PrintJobConfig::default()).expect("compile"),
    )
    .expect("utf8");

    assert!(tspl.contains(",\"128M\","), "{tspl}");
    assert!(tspl.contains(",\"!104SN000501\"\r\n"), "{tspl}");
}

#[test]
fn code128_b_data_holding_a_128m_code_marker_is_refused() {
    // In a "128M" symbol `!105` would switch the printer to subset C.
    let labels = prepare_label(
        &code128_b_document("\"AB!10512\""),
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let error = compile(&labels, BackendTarget::Tspl2, &PrintJobConfig::default())
        .expect_err("a literal `!` has no verified 128M form");
    assert!(error.to_string().contains("serial"), "{error}");
}

fn raw_datamatrix_document(data_expr: &str) -> LabelDocument {
    let mut doc = empty_document(100_000, 40_000, Orientation::Deg0);
    doc.layers = vec![Layer::Barcode2d(Barcode2dLayer {
        layer_id: "lot".to_owned(),
        x_um: 4_000,
        y_um: 4_000,
        width_um: 20_000,
        height_um: 20_000,
        symbology: Barcode2dSymbology::DataMatrixRaw,
        target_module_um: 750,
        quiet_zone_modules: 1,
        digital_link_domain: None,
        data_expr: Some(data_expr.to_owned()),
        gs1_elements: Vec::new(),
        rotation: Orientation::Deg0,
    })];
    doc
}

#[test]
fn raw_datamatrix_is_emitted_without_fnc1_and_with_tildes_sent_by_code() {
    let labels = prepare_label(
        &raw_datamatrix_document("\"KP~7741\""),
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let tspl = String::from_utf8(
        compile(&labels, BackendTarget::Tspl2, &PrintJobConfig::default()).expect("compile"),
    )
    .expect("utf8");

    assert!(tspl.contains("DMATRIX "), "{tspl}");
    assert!(tspl.contains(",x6,r0,"), "{tspl}");
    assert!(tspl.contains(",\"KP~d1267741\"\r\n"), "{tspl}");
}

fn reverse_text_document() -> LabelDocument {
    let mut doc = empty_document(60_000, 30_000, Orientation::Deg0);
    doc.layers = vec![
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "plate".to_owned(),
            x_um: 2_000,
            y_um: 2_000,
            width_um: 40_000,
            height_um: 12_000,
            stroke_um: 0,
            corner_radius_um: 0,
            filled: true,
            ink_channel: InkChannel::Black,
        }),
        Layer::RichText(RichTextLayer {
            layer_id: "caption".to_owned(),
            x_um: 4_000,
            y_um: 4_000,
            width_um: 36_000,
            height_um: 8_000,
            font_family: "Inter".to_owned(),
            font_size_um: 4_000,
            auto_shrink_min_um: None,
            text_expr: "\"FRAGILE\"".to_owned(),
            align: TextAlign::Left,
            inco_formatter: None,
            rotation: Orientation::Deg0,
            reverse: true,
            ink_channel: InkChannel::Black,
        }),
    ];
    doc
}

#[test]
fn reverse_text_sends_the_label_as_one_full_raster() {
    let labels = prepare_label(
        &reverse_text_document(),
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let tspl = lossy_ascii(
        &compile(&labels, BackendTarget::Tspl2, &PrintJobConfig::default()).expect("compile"),
    );

    // 60 mm x 30 mm at 8 dots/mm: 480 dots is 60 bytes per row, 240 rows, overwrite mode.
    assert_eq!(tspl.matches("BITMAP ").count(), 1, "{tspl}");
    assert!(tspl.contains("BITMAP 0,0,60,240,0,"), "{tspl}");
    assert!(!tspl.contains("\nBAR "), "{tspl}");
}
