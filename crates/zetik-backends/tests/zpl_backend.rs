//! Integration tests for `zetik-backends` public seam and ZPL II transpiler.

#![expect(clippy::expect_used, reason = "integration tests assert via expect")]
#![expect(
    clippy::too_many_lines,
    reason = "integration tests construct representative multi-layer LabelDocuments inline"
)]

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use zetik_backends::{
    BackendError, BackendTarget, PrintJobConfig, SheetLayout, compile, decode_zpl_gfa,
};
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
        id: DocumentId::from_bytes([1u8; 16]),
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

#[test]
fn compile_rejects_empty_batch_and_invalid_job_config() {
    let err = compile(&[], BackendTarget::Zpl2, &PrintJobConfig::default())
        .expect_err("empty slice must fail");
    assert!(matches!(err, BackendError::EmptyLabelBatch));

    let doc = empty_document(100_000, 50_000, Orientation::Deg0);
    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare empty label");

    let zero_copies = PrintJobConfig {
        copies: 0,
        ..PrintJobConfig::default()
    };
    let err =
        compile(&labels, BackendTarget::Zpl2, &zero_copies).expect_err("copies=0 must be rejected");
    assert!(matches!(err, BackendError::InvalidJobConfig { .. }));

    let invalid_darkness = PrintJobConfig {
        darkness: Some(31),
        ..PrintJobConfig::default()
    };
    let err = compile(&labels, BackendTarget::Zpl2, &invalid_darkness)
        .expect_err("darkness=31 must be rejected");
    assert!(matches!(err, BackendError::InvalidJobConfig { .. }));

    let invalid_speed = PrintJobConfig {
        speed: Some(0),
        ..PrintJobConfig::default()
    };
    let err = compile(&labels, BackendTarget::Zpl2, &invalid_speed)
        .expect_err("speed=0 must be rejected");
    assert!(matches!(err, BackendError::InvalidJobConfig { .. }));
}

#[test]
fn compile_emits_zpl_job_headers_from_print_job_config() {
    let doc = empty_document(100_000, 50_000, Orientation::Deg0);
    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let config = PrintJobConfig {
        copies: 4,
        speed: Some(6),
        darkness: Some(-5),
        offset_x_um: 2_000, // 16 dots at 203 dpi
        offset_y_um: 1_000, // 8 dots at 203 dpi
        force_full_raster: false,
        sheet_layout: Some(SheetLayout::default()),
        rfid: None,
        ..PrintJobConfig::default()
    };

    let bytes = compile(&labels, BackendTarget::Zpl2, &config).expect("compile ZPL");
    let zpl = String::from_utf8(bytes).expect("valid ASCII/UTF-8 ZPL");

    assert!(zpl.starts_with("^XA\n"), "ZPL must start with ^XA: {zpl}");
    assert!(zpl.contains("^PW800\n"), "expected ^PW800: {zpl}");
    assert!(zpl.contains("^LL400\n"), "expected ^LL400: {zpl}");
    assert!(zpl.contains("^LH16,8\n"), "expected ^LH16,8: {zpl}");
    assert!(zpl.contains("^PR6\n"), "expected ^PR6: {zpl}");
    assert!(zpl.contains("^MD-5\n"), "expected ^MD-5: {zpl}");
    assert!(zpl.contains("^PQ4\n"), "expected ^PQ4: {zpl}");
    assert!(zpl.ends_with("^XZ\n"), "ZPL must end with ^XZ: {zpl}");
}

#[test]
fn compile_handles_negative_offsets_with_label_shift_and_top() {
    let doc = empty_document(100_000, 50_000, Orientation::Deg0);
    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let config = PrintJobConfig {
        offset_x_um: -1_000, // -8 dots at 203 dpi
        offset_y_um: -500,   // -4 dots at 203 dpi
        ..PrintJobConfig::default()
    };

    let zpl = String::from_utf8(compile(&labels, BackendTarget::Zpl2, &config).expect("compile"))
        .expect("utf8");
    assert!(zpl.contains("^LH0,0\n"), "expected ^LH0,0: {zpl}");
    assert!(zpl.contains("^LS-8\n"), "expected ^LS-8: {zpl}");
    assert!(zpl.contains("^LT-4\n"), "expected ^LT-4: {zpl}");
}

fn extract_gfa_blocks(zpl: &str) -> Vec<(usize, usize, String)> {
    let mut blocks = Vec::new();
    for line in zpl.lines() {
        if let Some(idx) = line.find("^GFA,") {
            let after = &line[idx + 5..];
            let body = after.strip_suffix("^FS").unwrap_or(after);
            let mut parts = body.splitn(4, ',');
            let total_bytes: usize = parts
                .next()
                .and_then(|s| s.parse().ok())
                .expect("valid total_bytes");
            let _total_bytes_2: usize = parts
                .next()
                .and_then(|s| s.parse().ok())
                .expect("valid field_bytes");
            let bytes_per_row: usize = parts
                .next()
                .and_then(|s| s.parse().ok())
                .expect("valid bytes_per_row");
            let data = parts.next().expect("gfa data").to_owned();
            blocks.push((total_bytes, bytes_per_row, data));
        }
    }
    blocks
}

#[test]
fn hybrid_zpl_emits_native_boxes_lines_and_gfa_blocks_for_text_and_graphics() {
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

    let zpl = String::from_utf8(
        compile(&labels, BackendTarget::Zpl2, &PrintJobConfig::default()).expect("compile"),
    )
    .expect("utf8");

    assert!(
        zpl.contains("^GB"),
        "expected native ^GB for boxes/lines: {zpl}"
    );
    assert!(
        zpl.contains("^GD"),
        "expected native ^GD for diagonal line: {zpl}"
    );

    let gfa_blocks = extract_gfa_blocks(&zpl);
    assert_eq!(
        gfa_blocks.len(),
        2,
        "expected 2 ^GFA blocks (RichText + MonochromeGraphic), got {}",
        gfa_blocks.len()
    );

    for (total_bytes, bytes_per_row, data) in &gfa_blocks {
        let rows = total_bytes / bytes_per_row;
        let decoded = decode_zpl_gfa(data, *bytes_per_row, rows).expect("valid GFA round-trip");
        assert_eq!(decoded.len(), *total_bytes);
        assert!(
            decoded.iter().any(|&b| b != 0),
            "decoded ^GFA block should contain non-empty ink dots"
        );
    }
}

#[test]
fn hybrid_zpl_emits_native_1d_and_2d_barcodes_with_fnc1_and_rotations() {
    let mut doc = empty_document(120_000, 120_000, Orientation::Deg0);
    doc.layers = vec![
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "gs1_128".to_owned(),
            x_um: 4_000,
            y_um: 4_000,
            width_um: 110_000,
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
                    ai: "10".to_owned(),
                    expr: "\"LOT42\"".to_owned(),
                },
                Gs1Element {
                    ai: "17".to_owned(),
                    expr: "\"270630\"".to_owned(),
                },
            ],
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "ean13".to_owned(),
            x_um: 4_000,
            y_um: 28_000,
            width_um: 50_000,
            height_um: 18_000,
            symbology: Barcode1dSymbology::Ean13,
            target_module_um: 330,
            quiet_zone_modules: 12,
            show_human_readable: true,
            data_expr: Some("\"3760123456784\"".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg180,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "itf14".to_owned(),
            x_um: 4_000,
            y_um: 50_000,
            width_um: 90_000,
            height_um: 18_000,
            symbology: Barcode1dSymbology::Itf14,
            target_module_um: 500,
            quiet_zone_modules: 10,
            show_human_readable: false,
            data_expr: Some("\"13760123456781\"".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "gs1_dm".to_owned(),
            x_um: 4_000,
            y_um: 74_000,
            width_um: 28_000,
            height_um: 28_000,
            symbology: Barcode2dSymbology::Gs1DataMatrix,
            target_module_um: 500,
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
                    expr: "\"BATCH9\"".to_owned(),
                },
            ],
            rotation: Orientation::Deg90,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "gs1_qr".to_owned(),
            x_um: 40_000,
            y_um: 74_000,
            width_um: 35_000,
            height_um: 35_000,
            symbology: Barcode2dSymbology::Gs1DigitalLinkQr,
            target_module_um: 500,
            quiet_zone_modules: 4,
            digital_link_domain: Some("https://id.zetik.io".to_owned()),
            data_expr: None,
            gs1_elements: vec![Gs1Element {
                ai: "01".to_owned(),
                expr: "\"03760123456784\"".to_owned(),
            }],
            rotation: Orientation::Deg270,
        }),
    ];

    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare barcode label");

    let zpl = String::from_utf8(
        compile(&labels, BackendTarget::Zpl2, &PrintJobConfig::default()).expect("compile"),
    )
    .expect("utf8");

    assert!(zpl.contains("^BCN,"), "expected GS1-128 ^BCN: {zpl}");
    assert!(zpl.contains(">8"), "expected GS1-128 FNC1 '>8': {zpl}");
    assert!(
        zpl.contains("^BEI,"),
        "expected rotated 180 EAN-13 ^BEI: {zpl}"
    );
    assert!(zpl.contains("^B2N,"), "expected ITF-14 ^B2N: {zpl}");
    assert!(
        zpl.contains("^BXR,"),
        "expected rotated 90 DataMatrix ^BXR: {zpl}"
    );
    assert!(
        zpl.contains("_1"),
        "expected GS1 DataMatrix FNC1 '_1': {zpl}"
    );
    assert!(
        zpl.contains("^BQB,2,"),
        "expected rotated 270 QR ^BQB: {zpl}"
    );
    assert!(
        zpl.contains("^FDMA,https://id.zetik.io/01/03760123456784^FS"),
        "expected QR Digital Link payload: {zpl}"
    );
}

#[test]
fn hybrid_zpl_sanitizes_untrusted_barcode_payloads_against_command_injection() {
    let mut doc = empty_document(100_000, 80_000, Orientation::Deg0);
    doc.layers = vec![
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "raw_c128".to_owned(),
            x_um: 4_000,
            y_um: 4_000,
            width_um: 92_000,
            height_um: 18_000,
            symbology: Barcode1dSymbology::Code128Raw,
            target_module_um: 250,
            quiet_zone_modules: 10,
            show_human_readable: false,
            data_expr: Some("payload".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "raw_qr".to_owned(),
            x_um: 4_000,
            y_um: 28_000,
            width_um: 40_000,
            height_um: 40_000,
            symbology: Barcode2dSymbology::QrRaw,
            target_module_um: 500,
            quiet_zone_modules: 4,
            digital_link_domain: None,
            data_expr: Some("payload".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
    ];

    let ctx = EvalContext::new().with_var("payload", "A^XZ~JA^XA\\>8");
    let labels = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("prepare injection test");

    let zpl = String::from_utf8(
        compile(&labels, BackendTarget::Zpl2, &PrintJobConfig::default()).expect("compile"),
    )
    .expect("utf8");

    assert_eq!(
        zpl.matches("^XA").count(),
        1,
        "must not allow injected ^XA: {zpl}"
    );
    assert_eq!(
        zpl.matches("^XZ").count(),
        1,
        "must not allow injected ^XZ: {zpl}"
    );
    assert!(
        !zpl.contains("~JA"),
        "must not allow raw ~JA command: {zpl}"
    );
    assert!(
        zpl.contains("^FH\\"),
        "must enable hex escaping with ^FH\\: {zpl}"
    );
    assert!(zpl.contains("\\5E"), "must hex-escape '^' as \\5E: {zpl}");
    assert!(zpl.contains("\\7E"), "must hex-escape '~' as \\7E: {zpl}");
    assert!(zpl.contains("\\5C"), "must hex-escape '\\' as \\5C: {zpl}");
    assert!(
        zpl.contains("\\3E"),
        "must hex-escape '>' in ^BC as \\3E: {zpl}"
    );
}

#[test]
fn force_full_raster_emits_single_gfa_matching_rasterize_bit_for_bit() {
    let mut doc = empty_document(100_000, 60_000, Orientation::Deg0);
    doc.layers = vec![
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "frame".to_owned(),
            x_um: 2_000,
            y_um: 2_000,
            width_um: 96_000,
            height_um: 56_000,
            stroke_um: 500,
            corner_radius_um: 0,
            filled: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "gs1".to_owned(),
            x_um: 6_000,
            y_um: 8_000,
            width_um: 88_000,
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
        }),
        Layer::RichText(RichTextLayer {
            layer_id: "inco".to_owned(),
            x_um: 6_000,
            y_um: 34_000,
            width_um: 88_000,
            height_um: 18_000,
            font_family: "Inter".to_owned(),
            font_size_um: 2_200,
            auto_shrink_min_um: Some(1_200),
            text_expr: "\"Allergens: Soy, Milk\"".to_owned(),
            align: TextAlign::Left,
            inco_formatter: Some(IncoFormatterConfig {
                language: "en".to_owned(),
                emphasis: AllergenEmphasis::BoldUnderline,
            }),
            rotation: Orientation::Deg0,
            reverse: false,
            ink_channel: InkChannel::Black,
        }),
    ];

    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");
    let expected_bitmap = rasterize(&labels[0]).expect("rasterize label");

    let config = PrintJobConfig {
        force_full_raster: true,
        copies: 2,
        ..PrintJobConfig::default()
    };
    let zpl = String::from_utf8(
        compile(&labels, BackendTarget::Zpl2, &config).expect("compile full raster"),
    )
    .expect("utf8");

    assert!(
        !zpl.contains("^BC"),
        "force_full_raster must not emit native ^BC: {zpl}"
    );
    assert!(
        !zpl.contains("^GB"),
        "force_full_raster must not emit native ^GB: {zpl}"
    );
    assert!(
        zpl.contains("^PQ2\n"),
        "force_full_raster must keep ^PQ2: {zpl}"
    );

    let gfa_blocks = extract_gfa_blocks(&zpl);
    assert_eq!(
        gfa_blocks.len(),
        1,
        "expected exactly 1 full-label ^GFA frame"
    );

    let (total_bytes, bytes_per_row, data) = &gfa_blocks[0];
    assert_eq!(*bytes_per_row, expected_bitmap.row_stride_bytes());
    assert_eq!(*total_bytes, expected_bitmap.as_bytes().len());
    let rows = usize::try_from(expected_bitmap.height_dots()).expect("height fits usize");
    let decoded = decode_zpl_gfa(data, *bytes_per_row, rows).expect("decode full-label GFA");
    assert_eq!(
        decoded,
        expected_bitmap.as_bytes(),
        "decoded full-raster ^GFA must match zetik_render::rasterize() bit-for-bit"
    );
}

#[test]
fn multi_page_dynamic_table_emits_one_zpl_frame_per_page() {
    let mut doc = empty_document(100_000, 40_000, Orientation::Deg0);
    doc.layers = vec![Layer::DynamicTable(DynamicTableLayer {
        layer_id: "items".to_owned(),
        x_um: 4_000,
        y_um: 4_000,
        width_um: 92_000,
        height_um: 32_000,
        source_var: "rows_json".to_owned(),
        row_height_um: 10_000,
        header_height_um: 10_000,
        stroke_um: 250,
        columns: vec![
            TableColumn {
                header: "SKU".to_owned(),
                field: "sku".to_owned(),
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

    let rows_json = r#"[{"sku":"A1","qty":"10"},{"sku":"B2","qty":"20"},{"sku":"C3","qty":"30"},{"sku":"D4","qty":"40"}]"#;
    let ctx = EvalContext::new().with_var("rows_json", rows_json);
    let labels = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("prepare paginated table");
    assert!(labels.len() >= 2, "expected paginated multi-page table");

    for force_full_raster in [false, true] {
        let config = PrintJobConfig {
            force_full_raster,
            ..PrintJobConfig::default()
        };
        let zpl = String::from_utf8(
            compile(&labels, BackendTarget::Zpl2, &config).expect("compile multipage"),
        )
        .expect("utf8");
        assert_eq!(zpl.matches("^XA\n").count(), labels.len());
        assert_eq!(zpl.matches("^XZ\n").count(), labels.len());
        assert_eq!(extract_gfa_blocks(&zpl).len(), labels.len());
    }
}

#[test]
fn compile_is_deterministic_across_all_dpis_and_rotations() {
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
            doc.layers = vec![
                Layer::ShapeBox(ShapeBoxLayer {
                    layer_id: "box".to_owned(),
                    x_um: 2_000,
                    y_um: 2_000,
                    width_um: 96_000,
                    height_um: 56_000,
                    stroke_um: 500,
                    corner_radius_um: 0,
                    filled: false,
                    ink_channel: InkChannel::Black,
                }),
                Layer::Barcode1d(Barcode1dLayer {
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
                }),
            ];

            let labels = prepare_label(&doc, &EvalContext::new(), profile, &EmptyAssetResolver)
                .expect("prepare");
            for force_full_raster in [false, true] {
                let config = PrintJobConfig {
                    force_full_raster,
                    ..PrintJobConfig::default()
                };
                let first = compile(&labels, BackendTarget::Zpl2, &config).expect("first compile");
                let second =
                    compile(&labels, BackendTarget::Zpl2, &config).expect("second compile");
                assert_eq!(first, second, "ZPL output must be deterministic");
            }
        }
    }
}

// Wall-clock budgets fail on a loaded machine regardless of code quality, so the
// default gate skips this test. Measure it on an idle machine in release mode:
// `cargo test --release -p zetik-backends --test zpl_backend -- --ignored budget`
#[test]
#[ignore = "wall-clock budget; run with `cargo test --release -p zetik-backends -- --ignored budget`"]
fn representative_gs1_inco_label_compiles_under_2ms_budget() {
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

    // Warm up once before timing.
    let warmup_labels = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("warmup prepare");
    let _ = compile(&warmup_labels, BackendTarget::Zpl2, &config).expect("warmup zpl");
    let _ = rasterize(&warmup_labels[0]).expect("warmup raster");

    let iterations: u32 = 20;
    let start = Instant::now();
    for _ in 0..iterations {
        let labels = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
            .expect("prepare");
        let zpl = compile(&labels, BackendTarget::Zpl2, &config).expect("compile zpl");
        let bmp = rasterize(&labels[0]).expect("rasterize");
        assert!(zpl.len() > 10);
        assert!(bmp.black_dot_count() > 0);
    }
    let elapsed_us = start.elapsed().as_micros() / u128::from(iterations);

    #[cfg(not(debug_assertions))]
    assert!(
        elapsed_us < 2_000,
        "representative GS1 + INCO compile + rasterize took {elapsed_us} us (budget: < 2000 us)"
    );
    #[cfg(debug_assertions)]
    assert!(
        elapsed_us < 50_000,
        "debug-mode compile + rasterize took {elapsed_us} us"
    );
}

fn code128_b_document() -> LabelDocument {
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
        data_expr: Some("\"SN000501\"".to_owned()),
        gs1_elements: Vec::new(),
        rotation: Orientation::Deg0,
    })];
    doc
}

#[test]
fn code128_b_is_emitted_in_bc_mode_n_so_the_printer_stays_in_subset_b() {
    let labels = prepare_label(
        &code128_b_document(),
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let zpl = String::from_utf8(
        compile(&labels, BackendTarget::Zpl2, &PrintJobConfig::default()).expect("compile"),
    )
    .expect("utf8");

    assert!(zpl.contains(",N,N,N,N^FH\\^FDSN000501^FS"), "{zpl}");
}

#[test]
fn raw_datamatrix_is_emitted_as_bx_without_fnc1() {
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
        data_expr: Some("\"KP_7741\"".to_owned()),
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

    let zpl = String::from_utf8(
        compile(&labels, BackendTarget::Zpl2, &PrintJobConfig::default()).expect("compile"),
    )
    .expect("utf8");

    // `_` is the ^BX escape character: a literal one is doubled, and no `_1` (FNC1) leads.
    assert!(
        zpl.contains("^BXN,6,200,12,12,6,_^FH\\^FDKP__7741^FS"),
        "{zpl}"
    );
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
fn reverse_text_is_emitted_as_a_field_reverse_graphic() {
    let labels = prepare_label(
        &reverse_text_document(),
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let zpl = String::from_utf8(
        compile(&labels, BackendTarget::Zpl2, &PrintJobConfig::default()).expect("compile"),
    )
    .expect("utf8");

    // 4 mm at 8 dots/mm puts the text frame at dot (32, 32).
    assert!(zpl.contains("^FO32,32^FR^GFA,"), "{zpl}");
    assert_eq!(zpl.matches("^FR").count(), 1, "{zpl}");
}
