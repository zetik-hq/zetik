//! Integration tests for the native Honeywell / Datamax DPL thermal printer transpiler.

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
    Canvas, DitherMode, DocumentId, DynamicTableLayer, Gs1Element, IncoFormatterConfig, IrVersion,
    LabelDocument, Layer, LineLayer, MediaType, MonochromeGraphicLayer, Orientation, RichTextLayer,
    ShapeBoxLayer, TableColumn, TextAlign,
};
use zetik_render::{
    BUILTIN_B3_STENCIL_URI, BuiltinAssetResolver, EmptyAssetResolver, ThermalHeadProfile,
    prepare_label,
};

fn empty_document(width_um: i64, height_um: i64, orientation: Orientation) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::default(),
        id: DocumentId::from_bytes([4u8; 16]),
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
fn dpl_emits_stx_l_to_e_framing_and_print_job_config_headers() {
    let doc = empty_document(100_000, 50_000, Orientation::Deg0);
    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let config = PrintJobConfig {
        copies: 6,
        speed: Some(4),
        darkness: Some(0),  // maps to H15
        offset_x_um: 2_000, // +16 dots
        offset_y_um: 1_000, // +8 dots
        force_full_raster: false,
        sheet_layout: None,
    };

    let bytes = compile(&labels, BackendTarget::Dpl, &config).expect("compile DPL");
    let text = String::from_utf8(bytes).expect("DPL output is pure ASCII");

    assert!(
        text.starts_with("\x02L\r"),
        "DPL must start with <STX>L\\r: {text}"
    );
    assert!(text.contains("D11\r"), "expected D11 dot size: {text}");
    assert!(
        text.contains("PG\r"),
        "expected print speed code PG (4 ips): {text}"
    );
    assert!(text.contains("H15\r"), "expected midpoint heat H15: {text}");
    assert!(
        text.contains("R0008\r"),
        "expected row offset R0008: {text}"
    );
    assert!(
        text.contains("C0016\r"),
        "expected col offset C0016: {text}"
    );
    assert!(
        text.contains("Q0006\r"),
        "expected copy count Q0006: {text}"
    );
    assert!(text.ends_with("E\r"), "DPL must end with E\\r: {text}");
}

#[test]
fn dpl_hybrid_emits_native_boxes_lines_and_hex_image_blocks() {
    let mut doc = empty_document(100_000, 60_000, Orientation::Deg0);
    doc.layers = vec![
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "border".to_owned(),
            x_um: 2_000,
            y_um: 2_000,
            width_um: 96_000,
            height_um: 56_000,
            stroke_um: 500,
            corner_radius_um: 0,
            filled: false,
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
        }),
        Layer::Line(LineLayer {
            layer_id: "h_rule".to_owned(),
            x1_um: 4_000,
            y1_um: 12_000,
            x2_um: 96_000,
            y2_um: 12_000,
            stroke_um: 375,
        }),
        Layer::Line(LineLayer {
            layer_id: "diag_rule".to_owned(),
            x1_um: 4_000,
            y1_um: 14_000,
            x2_um: 14_000,
            y2_um: 24_000,
            stroke_um: 250,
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
        compile(&labels, BackendTarget::Dpl, &PrintJobConfig::default()).expect("compile DPL");
    let text = String::from_utf8(bytes).expect("pure ASCII DPL");

    assert!(
        text.contains("1X11000"),
        "expected native 1X11 box/line records"
    );
    // RichText + MonochromeGraphic + diagonal line = 3 downloaded & recalled images.
    assert_eq!(
        text.matches("\x02IAD").count(),
        3,
        "expected 3 <STX>IAD image downloads"
    );
    assert_eq!(
        text.matches("1Y11000").count(),
        3,
        "expected 3 1Y11000 image recall records"
    );
}

#[test]
fn dpl_emits_all_seven_barcode_symbologies() {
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
            data_expr: Some("\"RAW-DPL\"".to_owned()),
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
            quiet_zone_modules: 11,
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
            show_human_readable: false,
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
            data_expr: Some("\"HELLO-DPL\"".to_owned()),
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

    let text = String::from_utf8(
        compile(&labels, BackendTarget::Dpl, &PrintJobConfig::default()).expect("compile DPL"),
    )
    .expect("pure ASCII DPL");

    assert!(
        text.contains("&G0103760123456784"),
        "expected GS1-128 &G FNC1: {text}"
    );
    assert!(text.contains("RAW-DPL"), "expected raw Code 128: {text}");
    assert!(text.contains("3760123456784"), "expected EAN-13: {text}");
    assert!(text.contains("13760123456781"), "expected ITF-14: {text}");
    assert!(text.contains("W1c"), "expected DataMatrix W1c: {text}");
    assert!(
        text.contains("W1d") && text.contains("https://id.example.com/01/03760123456784"),
        "expected GS1 Digital Link QR W1d: {text}"
    );
    assert!(text.contains("HELLO-DPL"), "expected raw QR: {text}");
}

#[test]
fn dpl_force_full_raster_emits_single_image_without_native_primitives() {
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
    .expect("prepare");
    let config = PrintJobConfig {
        force_full_raster: true,
        ..PrintJobConfig::default()
    };

    let text = String::from_utf8(
        compile(&labels, BackendTarget::Dpl, &config).expect("compile full raster"),
    )
    .expect("pure ASCII DPL");

    assert!(
        !text.contains("1X11000"),
        "full raster must not emit 1X11 box"
    );
    assert!(
        !text.contains("RASTER"),
        "full raster must not emit native barcode"
    );
    assert_eq!(
        text.matches("\x02IAD").count(),
        1,
        "expected 1 image download"
    );
    assert_eq!(
        text.matches("1Y11000").count(),
        1,
        "expected 1 image recall"
    );
}

#[test]
fn dpl_sanitizes_stx_cr_lf_against_command_injection() {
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
        data_expr: Some("untrusted".to_owned()),
        gs1_elements: Vec::new(),
        rotation: Orientation::Deg0,
    })];

    let ctx = EvalContext::new().with_var("untrusted", "SAFE\r\nQ0099\rE\r\x02L\r");
    let labels = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("prepare");
    let text = String::from_utf8(
        compile(&labels, BackendTarget::Dpl, &PrintJobConfig::default()).expect("compile DPL"),
    )
    .expect("pure ASCII DPL");

    assert!(
        !text.contains("\rQ0099\r"),
        "injected Q0099 record must be neutralized: {text}"
    );
    assert_eq!(
        text.matches("\x02L\r").count(),
        1,
        "only the legitimate leading <STX>L may appear: {text}"
    );
    assert_eq!(
        text.split('\r').filter(|&line| line == "E").count(),
        1,
        "only the legitimate trailing E terminator may appear: {text}"
    );
}

#[test]
fn dpl_handles_multi_page_dynamic_table_labels() {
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
        .expect("prepare multi-page");
    assert!(labels.len() >= 2);

    let text = String::from_utf8(
        compile(&labels, BackendTarget::Dpl, &PrintJobConfig::default())
            .expect("compile multi-page DPL"),
    )
    .expect("pure ASCII DPL");
    assert_eq!(text.matches("\x02L\r").count(), labels.len());
    assert_eq!(text.split('\r').filter(|&l| l == "E").count(), labels.len());
}

#[test]
fn dpl_is_deterministic_across_all_dpis_and_rotations() {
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
                let first = compile(&labels, BackendTarget::Dpl, &config).expect("first");
                let second = compile(&labels, BackendTarget::Dpl, &config).expect("second");
                assert_eq!(first, second, "DPL output must be deterministic");
            }
        }
    }
}
