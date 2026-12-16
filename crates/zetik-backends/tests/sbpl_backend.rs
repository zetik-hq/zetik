//! Integration tests for the native Sato SBPL thermal printer transpiler.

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
        id: DocumentId::from_bytes([3u8; 16]),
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

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn count_bytes(haystack: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let mut count = 0;
    let mut idx = 0;
    while idx + needle.len() <= haystack.len() {
        if &haystack[idx..idx + needle.len()] == needle {
            count += 1;
            idx += needle.len();
        } else {
            idx += 1;
        }
    }
    count
}

#[test]
fn sbpl_emits_esc_a_to_esc_z_framing_and_print_job_config_headers() {
    let doc = empty_document(100_000, 50_000, Orientation::Deg0);
    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let config = PrintJobConfig {
        copies: 5,
        speed: Some(7),
        darkness: Some(0),
        offset_x_um: 2_000,  // +16 dots
        offset_y_um: -1_000, // -8 dots
        force_full_raster: false,
        sheet_layout: None,
        rfid: None,
        ..PrintJobConfig::default()
    };

    let bytes = compile(&labels, BackendTarget::Sbpl, &config).expect("compile SBPL");
    assert!(bytes.starts_with(b"\x1BA"), "SBPL must start with ESC A");
    assert!(bytes.ends_with(b"\x1BZ"), "SBPL must end with ESC Z");
    assert!(
        contains_bytes(&bytes, b"\x1BA104000800"),
        "expected ESC A104000800 (400h x 800w)"
    );
    assert!(
        contains_bytes(&bytes, b"\x1BA3V-0008H+0016"),
        "expected ESC A3 signed reference offset"
    );
    assert!(contains_bytes(&bytes, b"\x1BCS7"), "expected ESC CS7 speed");
    assert!(
        contains_bytes(&bytes, b"\x1B#E6"),
        "expected ESC #E6 midpoint darkness"
    );
    assert!(contains_bytes(&bytes, b"\x1BQ5"), "expected ESC Q5 copies");
}

#[test]
fn sbpl_hybrid_emits_native_frames_lines_and_binary_graphics() {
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
        compile(&labels, BackendTarget::Sbpl, &PrintJobConfig::default()).expect("compile SBPL");
    assert!(
        contains_bytes(&bytes, b"\x1BFW"),
        "expected native ESC FW for box/line"
    );
    // RichText + MonochromeGraphic + diagonal line fallback = 3 ESC GB blocks.
    assert!(
        count_bytes(&bytes, b"\x1BGB") >= 3,
        "expected ESC GB binary graphic blocks"
    );
}

#[test]
fn sbpl_emits_all_seven_barcode_symbologies() {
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
            data_expr: Some("\"RAW-SBPL\"".to_owned()),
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
            data_expr: Some("\"HELLO-SBPL\"".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg270,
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
        compile(&labels, BackendTarget::Sbpl, &PrintJobConfig::default()).expect("compile SBPL");
    assert!(contains_bytes(&bytes, b"\x1BBG"), "expected Code128 ESC BG");
    assert!(
        contains_bytes(&bytes, b">G>F"),
        "expected GS1-128 Start B + FNC1"
    );
    assert!(
        contains_bytes(&bytes, b"\x1BBD3"),
        "expected EAN-13 ESC BD3"
    );
    assert!(contains_bytes(&bytes, b"\x1BB2"), "expected ITF-14 ESC B2");
    assert!(
        contains_bytes(&bytes, b"\x1BBX0120"),
        "expected DataMatrix ESC BX0120"
    );
    assert!(
        contains_bytes(&bytes, b"\x1B2D30,M,"),
        "expected QR ESC 2D30,M,"
    );
    assert!(
        contains_bytes(&bytes, b"https://id.example.com/01/03760123456784"),
        "expected GS1 Digital Link payload"
    );
    assert!(contains_bytes(&bytes, b"HELLO-SBPL"), "expected raw QR");
}

#[test]
fn sbpl_force_full_raster_emits_single_graphic_block_without_native_primitives() {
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
    .expect("prepare");
    let config = PrintJobConfig {
        force_full_raster: true,
        ..PrintJobConfig::default()
    };

    let bytes = compile(&labels, BackendTarget::Sbpl, &config).expect("compile full raster");
    assert!(!contains_bytes(&bytes, b"\x1BFW"), "must not emit ESC FW");
    assert!(!contains_bytes(&bytes, b"\x1BBG"), "must not emit ESC BG");

    let expected_bmp = rasterize(&labels[0]).expect("rasterize");
    let w_bytes = expected_bmp.row_stride_bytes();
    let h_blocks = expected_bmp.height_dots().div_ceil(8);
    let expected_hdr = format!("\x1BGB{w_bytes:03}{h_blocks:03}");
    let pos = bytes
        .windows(expected_hdr.len())
        .position(|w| w == expected_hdr.as_bytes())
        .expect("ESC GB header present");
    let data_start = pos + expected_hdr.len();
    let raw = expected_bmp.as_bytes();
    assert_eq!(&bytes[data_start..data_start + raw.len()], raw);
}

#[test]
fn sbpl_sanitizes_esc_stx_etx_against_command_injection() {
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

    let ctx = EvalContext::new().with_var("untrusted", "SAFE\x1BQ99\x1BZ\x02\x03");
    let labels = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("prepare");
    let bytes =
        compile(&labels, BackendTarget::Sbpl, &PrintJobConfig::default()).expect("compile SBPL");

    assert!(
        !contains_bytes(&bytes, b"\x1BQ99"),
        "injected ESC Q99 must be stripped"
    );
    assert!(
        !bytes.contains(&0x02) && !bytes.contains(&0x03),
        "raw STX/ETX must never appear in SBPL payload"
    );
    assert_eq!(
        count_bytes(&bytes, b"\x1BZ"),
        1,
        "only the legitimate trailing ESC Z may appear"
    );
}

#[test]
fn sbpl_handles_multi_page_dynamic_table_labels() {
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

    let bytes = compile(&labels, BackendTarget::Sbpl, &PrintJobConfig::default())
        .expect("compile multi-page SBPL");
    assert_eq!(count_bytes(&bytes, b"\x1BA1"), labels.len());
    assert_eq!(count_bytes(&bytes, b"\x1BQ1\x1BZ"), labels.len());
}

#[test]
fn sbpl_is_deterministic_across_all_dpis_and_rotations() {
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
                let first = compile(&labels, BackendTarget::Sbpl, &config).expect("first");
                let second = compile(&labels, BackendTarget::Sbpl, &config).expect("second");
                assert_eq!(first, second, "SBPL output must be deterministic");
            }
        }
    }
}

#[test]
fn sbpl_gs1_128_encodes_alphanumeric_lot_with_start_b_and_rotated_anchors() {
    use zetik_render::QuantizedLayer;

    for rotation in [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ] {
        let (w_1d, h_1d) = match rotation {
            Orientation::Deg0 | Orientation::Deg180 => (85_000, 18_000),
            Orientation::Deg90 | Orientation::Deg270 => (18_000, 85_000),
        };
        let mut doc = empty_document(100_000, 100_000, Orientation::Deg0);
        doc.layers = vec![
            Layer::Barcode1d(Barcode1dLayer {
                layer_id: "gs1_alnum".to_owned(),
                x_um: 5_000,
                y_um: 5_000,
                width_um: w_1d,
                height_um: h_1d,
                symbology: Barcode1dSymbology::Gs1128,
                target_module_um: 250,
                quiet_zone_modules: 10,
                show_human_readable: false,
                data_expr: None,
                gs1_elements: vec![
                    Gs1Element {
                        ai: "01".to_owned(),
                        expr: "\"09506000134352\"".to_owned(),
                    },
                    Gs1Element {
                        ai: "10".to_owned(),
                        expr: "\"LOT-2026A\"".to_owned(),
                    },
                ],
                rotation,
            }),
            Layer::Barcode2d(Barcode2dLayer {
                layer_id: "qr_rot".to_owned(),
                x_um: 70_000,
                y_um: 70_000,
                width_um: 25_000,
                height_um: 25_000,
                symbology: Barcode2dSymbology::QrRaw,
                target_module_um: 400,
                quiet_zone_modules: 4,
                digital_link_domain: None,
                data_expr: Some("\"SATO-ROT\"".to_owned()),
                gs1_elements: Vec::new(),
                rotation,
            }),
        ];

        let labels = prepare_label(
            &doc,
            &EvalContext::new(),
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("prepare SBPL rotated barcodes");
        let bytes = compile(&labels, BackendTarget::Sbpl, &PrintJobConfig::default())
            .expect("compile SBPL");

        // GS1-128 must use Start B (>G) + FNC1 (>F), never forcing numeric-only Start C (>H).
        assert!(
            contains_bytes(&bytes, b">G>F010950600013435210LOT-2026A"),
            "expected Start B + FNC1 with alphanumeric AI 10 lot"
        );
        assert!(
            !contains_bytes(&bytes, b">H>F"),
            "must not force Start C (>H) for alphanumeric GS1-128"
        );

        let b1d = match &labels[0].layers[0] {
            QuantizedLayer::Barcode1d(b) => b,
            other => panic!("expected Barcode1d, got {other:?}"),
        };
        let b2d = match &labels[0].layers[1] {
            QuantizedLayer::Barcode2d(b) => b,
            other => panic!("expected Barcode2d, got {other:?}"),
        };

        let expected_anchor = |r: zetik_render::DotRect| match rotation {
            Orientation::Deg0 => (r.x, r.y),
            Orientation::Deg90 => (r.right(), r.y),
            Orientation::Deg180 => (r.right(), r.bottom()),
            Orientation::Deg270 => (r.x, r.bottom()),
        };
        let rot_code = match rotation {
            Orientation::Deg0 => '0',
            Orientation::Deg90 => '3',
            Orientation::Deg180 => '2',
            Orientation::Deg270 => '1',
        };

        let (x1, y1) = expected_anchor(b1d.symbol_bounds);
        let expected_1d_pos = format!("\x1BV{y1}\x1BH{x1}\x1B%{rot_code}");
        assert!(
            contains_bytes(&bytes, expected_1d_pos.as_bytes()),
            "expected rotated SBPL 1D anchor for {rotation:?}"
        );

        let (x2, y2) = expected_anchor(b2d.symbol_bounds);
        let expected_2d_pos = format!("\x1BV{y2}\x1BH{x2}\x1B%{rot_code}");
        assert!(
            contains_bytes(&bytes, expected_2d_pos.as_bytes()),
            "expected rotated SBPL 2D anchor for {rotation:?}"
        );
    }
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
fn raw_datamatrix_data_holding_a_tilde_is_refused() {
    // `~1` is FNC1 in this command: a raw payload starting with it would print a GS1 symbol.
    let compile_raw = |data_expr: &str| {
        let labels = prepare_label(
            &raw_datamatrix_document(data_expr),
            &EvalContext::new(),
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("prepare label");
        compile(&labels, BackendTarget::Sbpl, &PrintJobConfig::default())
    };

    let plain = compile_raw("\"KP7741\"").expect("compile");
    assert!(plain.windows(6).any(|bytes| bytes == b"KP7741"));
    let error = compile_raw("\"~1KP7741\"").expect_err("a literal `~` has no verified form");
    assert!(error.to_string().contains("lot"), "{error}");
}
