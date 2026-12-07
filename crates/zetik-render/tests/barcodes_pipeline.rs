//! Integration tests for 1D/2D barcode quantification, smart Dot-Snapping, Quiet Zones, and rasterization.

#![expect(clippy::expect_used, reason = "integration test helper assertions")]

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::str::FromStr;

use zetik_expr::EvalContext;
use zetik_ir::{
    Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology, Canvas, DocumentId,
    Gs1Element as IrGs1Element, IrVersion, LabelDocument, Layer, MediaType, Orientation,
};
use zetik_render::{
    EmptyAssetResolver, OverlayKind, QuantizedLayer, RenderDiagnosticCode,
    RenderDiagnosticSeverity, RenderError, ThermalHeadProfile, prepare_label, rasterize,
};

fn doc_with_layers(
    width_um: i64,
    height_um: i64,
    orientation: Orientation,
    layers: Vec<Layer>,
) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_str("0194f1a2-7b3c-7def-8012-3456789abc02").expect("valid UUIDv7"),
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
        layers,
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "single integration fixture exercises all 7 barcode symbologies together"
)]
#[test]
fn all_seven_symbologies_encode_and_rasterize_deterministically_at_203_300_600_dpi() {
    let data = EvalContext::new()
        .with_var("gtin14", "09506000134352")
        .with_var("lot", "LOT42")
        .with_var("ean", "5901234123457")
        .with_var("itf", "10012345678902")
        .with_var("raw128", "ZETIK-128-99")
        .with_var("rawqr", "https://zetik.io/test");

    let layers = vec![
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "gs1_128".to_owned(),
            x_um: 2_000,
            y_um: 2_000,
            width_um: 96_000,
            height_um: 16_000,
            symbology: Barcode1dSymbology::Gs1128,
            target_module_um: 250,
            quiet_zone_modules: 10,
            show_human_readable: true,
            data_expr: None,
            gs1_elements: vec![
                IrGs1Element {
                    ai: "01".to_owned(),
                    expr: "gtin14".to_owned(),
                },
                IrGs1Element {
                    ai: "10".to_owned(),
                    expr: "lot".to_owned(),
                },
            ],
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "code128_raw".to_owned(),
            x_um: 2_000,
            y_um: 20_000,
            width_um: 96_000,
            height_um: 14_000,
            symbology: Barcode1dSymbology::Code128Raw,
            target_module_um: 250,
            quiet_zone_modules: 10,
            show_human_readable: false,
            data_expr: Some("raw128".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "itf14".to_owned(),
            x_um: 2_000,
            y_um: 36_000,
            width_um: 96_000,
            height_um: 16_000,
            symbology: Barcode1dSymbology::Itf14,
            target_module_um: 500,
            quiet_zone_modules: 10,
            show_human_readable: true,
            data_expr: Some("itf".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "ean13".to_owned(),
            x_um: 2_000,
            y_um: 54_000,
            width_um: 50_000,
            height_um: 16_000,
            symbology: Barcode1dSymbology::Ean13,
            target_module_um: 264,
            quiet_zone_modules: 11,
            show_human_readable: true,
            data_expr: Some("ean".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "gs1_dm".to_owned(),
            x_um: 2_000,
            y_um: 74_000,
            width_um: 25_000,
            height_um: 25_000,
            symbology: Barcode2dSymbology::Gs1DataMatrix,
            target_module_um: 375,
            quiet_zone_modules: 2,
            digital_link_domain: None,
            data_expr: None,
            gs1_elements: vec![
                IrGs1Element {
                    ai: "01".to_owned(),
                    expr: "gtin14".to_owned(),
                },
                IrGs1Element {
                    ai: "10".to_owned(),
                    expr: "lot".to_owned(),
                },
            ],
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "gs1_dl_qr".to_owned(),
            x_um: 32_000,
            y_um: 74_000,
            width_um: 30_000,
            height_um: 30_000,
            symbology: Barcode2dSymbology::Gs1DigitalLinkQr,
            target_module_um: 375,
            quiet_zone_modules: 4,
            digital_link_domain: Some("https://id.gs1.org".to_owned()),
            data_expr: None,
            gs1_elements: vec![
                IrGs1Element {
                    ai: "01".to_owned(),
                    expr: "gtin14".to_owned(),
                },
                IrGs1Element {
                    ai: "10".to_owned(),
                    expr: "lot".to_owned(),
                },
            ],
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "qr_raw".to_owned(),
            x_um: 66_000,
            y_um: 74_000,
            width_um: 30_000,
            height_um: 30_000,
            symbology: Barcode2dSymbology::QrRaw,
            target_module_um: 375,
            quiet_zone_modules: 4,
            digital_link_domain: None,
            data_expr: Some("rawqr".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
    ];

    let doc = doc_with_layers(100_000, 110_000, Orientation::Deg0, layers);

    for profile in [
        ThermalHeadProfile::Dpi203,
        ThermalHeadProfile::Dpi300,
        ThermalHeadProfile::Dpi600,
    ] {
        let pages_a = prepare_label(&doc, &data, profile, &EmptyAssetResolver)
            .expect("prepare_label succeeds");
        let pages_b =
            prepare_label(&doc, &data, profile, &EmptyAssetResolver).expect("repeat prepare_label");
        assert_eq!(pages_a, pages_b);

        let label = &pages_a[0];
        assert_eq!(label.layers.len(), 7);

        let bmp_a = rasterize(label).expect("rasterize succeeds");
        let bmp_b = rasterize(label).expect("repeat rasterize");
        assert_eq!(bmp_a, bmp_b);
        assert!(bmp_a.black_dot_count() > 0);
    }
}

#[test]
fn smart_dot_snapping_promotes_ean13_at_203_dpi_and_redistributes_quiet_zones() {
    let data = EvalContext::new().with_var("ean", "5901234123457");
    let layer = Layer::Barcode1d(Barcode1dLayer {
        layer_id: "ean_promo".to_owned(),
        x_um: 5_000,
        y_um: 5_000,
        width_um: 50_000, // 400 dots @ 203 dpi
        height_um: 20_000,
        symbology: Barcode1dSymbology::Ean13,
        target_module_um: 264, // floor @ 203 dpi = 2 dots (250 um < 264 um) -> promoted to 3 dots (375 um)
        quiet_zone_modules: 11,
        show_human_readable: true,
        data_expr: Some("ean".to_owned()),
        gs1_elements: Vec::new(),
        rotation: Orientation::Deg0,
    });
    let doc = doc_with_layers(60_000, 30_000, Orientation::Deg0, vec![layer]);

    let pages = prepare_label(&doc, &data, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("smart promotion fits inside 50 mm");
    let label = &pages[0];

    // Audit diagnostic must record ModulePromotedToCeil.
    assert!(
        label.diagnostics.iter().any(|d| {
            d.layer_id == "ean_promo"
                && d.severity == RenderDiagnosticSeverity::Info
                && d.code == RenderDiagnosticCode::ModulePromotedToCeil
        }),
        "expected ModulePromotedToCeil diagnostic, got {:?}",
        label.diagnostics
    );

    // Verify exact Quiet Zone remainder redistribution:
    // 95 modules * 3 dots = 285 dots; min QZ = 11 * 3 = 33 dots each; required = 351 dots.
    // Layer width = 400 dots -> slack = 49 dots -> left QZ = 33 + 24 = 57, right QZ = 33 + 25 = 58.
    match &label.layers[0] {
        QuantizedLayer::Barcode1d(b) => {
            assert_eq!(b.module_dots, 3);
            assert!(b.promoted_to_ceil);
            assert_eq!(b.quiet_zone_left_dots, 57);
            assert_eq!(b.quiet_zone_right_dots, 58);
            assert_eq!(b.symbol_bounds.width, 285);
            assert_eq!(b.bounds.width, 400);
            assert_eq!(b.symbol_bounds.x, b.bounds.x + 57);
            let hri_rect = b.hri_bounds.expect("HRI bounds reserved");
            assert!(hri_rect.y >= b.symbol_bounds.bottom());
            assert!(hri_rect.bottom() <= b.bounds.bottom());
        }
        other => panic!("expected Barcode1d, got {other:?}"),
    }

    // Verify QuietZone and BarcodeSymbol overlays are emitted.
    assert!(
        label
            .overlays
            .iter()
            .any(|o| o.layer_id == "ean_promo" && o.kind == OverlayKind::QuietZone)
    );
    assert!(
        label
            .overlays
            .iter()
            .any(|o| o.layer_id == "ean_promo" && o.kind == OverlayKind::BarcodeSymbol)
    );
}

#[test]
fn smart_dot_snapping_blocks_when_promoted_symbol_overflows_or_below_floor() {
    let data = EvalContext::new().with_var("ean", "5901234123457");

    // 38 mm = 304 dots @ 203 dpi: promoted EAN-13 needs 351 dots -> blocking BarcodeOverflow!
    let tight_layer = Layer::Barcode1d(Barcode1dLayer {
        layer_id: "ean_overflow".to_owned(),
        x_um: 2_000,
        y_um: 2_000,
        width_um: 38_000,
        height_um: 20_000,
        symbology: Barcode1dSymbology::Ean13,
        target_module_um: 264,
        quiet_zone_modules: 11,
        show_human_readable: false,
        data_expr: Some("ean".to_owned()),
        gs1_elements: Vec::new(),
        rotation: Orientation::Deg0,
    });
    let tight_doc = doc_with_layers(50_000, 30_000, Orientation::Deg0, vec![tight_layer]);
    assert!(matches!(
        prepare_label(
            &tight_doc,
            &data,
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver
        ),
        Err(RenderError::BarcodeOverflow {
            symbology: "ean13",
            ..
        })
    ));

    // target_module_um below normative minimum (200 um < 264 um) -> blocking ModuleBelowNormativeFloor!
    let subfloor_layer = Layer::Barcode1d(Barcode1dLayer {
        layer_id: "ean_subfloor".to_owned(),
        x_um: 2_000,
        y_um: 2_000,
        width_um: 50_000,
        height_um: 20_000,
        symbology: Barcode1dSymbology::Ean13,
        target_module_um: 200,
        quiet_zone_modules: 11,
        show_human_readable: false,
        data_expr: Some("ean".to_owned()),
        gs1_elements: Vec::new(),
        rotation: Orientation::Deg0,
    });
    let subfloor_doc = doc_with_layers(60_000, 30_000, Orientation::Deg0, vec![subfloor_layer]);
    assert!(matches!(
        prepare_label(
            &subfloor_doc,
            &data,
            ThermalHeadProfile::Dpi300,
            &EmptyAssetResolver
        ),
        Err(RenderError::ModuleBelowNormativeFloor {
            symbology: "ean13",
            ..
        })
    ));
}

#[test]
fn barcode_1d_and_2d_rasterization_is_bit_exact_across_all_four_orientations() {
    let data = EvalContext::new()
        .with_var("ean", "5901234123457")
        .with_var("rawqr", "ZETIK-ROTATION-CHECK");

    let make_doc = |orient: Orientation| {
        doc_with_layers(
            60_000,
            50_000,
            orient,
            vec![
                Layer::Barcode1d(Barcode1dLayer {
                    layer_id: "ean_rot".to_owned(),
                    x_um: 4_000,
                    y_um: 4_000,
                    width_um: 50_000,
                    height_um: 14_000,
                    symbology: Barcode1dSymbology::Ean13,
                    target_module_um: 264,
                    quiet_zone_modules: 11,
                    show_human_readable: false,
                    data_expr: Some("ean".to_owned()),
                    gs1_elements: Vec::new(),
                    rotation: Orientation::Deg0,
                }),
                Layer::Barcode2d(Barcode2dLayer {
                    layer_id: "qr_rot".to_owned(),
                    x_um: 4_000,
                    y_um: 22_000,
                    width_um: 22_000,
                    height_um: 22_000,
                    symbology: Barcode2dSymbology::QrRaw,
                    target_module_um: 375,
                    quiet_zone_modules: 4,
                    digital_link_domain: None,
                    data_expr: Some("rawqr".to_owned()),
                    gs1_elements: Vec::new(),
                    rotation: Orientation::Deg90,
                }),
            ],
        )
    };

    let base_pages = prepare_label(
        &make_doc(Orientation::Deg0),
        &data,
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("deg0 prepare");
    let base_bmp = rasterize(&base_pages[0]).expect("deg0 rasterize");

    for orient in [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ] {
        let pages = prepare_label(
            &make_doc(orient),
            &data,
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("oriented prepare");
        let bmp = rasterize(&pages[0]).expect("oriented rasterize");
        assert_eq!(
            bmp,
            base_bmp.rotated(orient),
            "barcode rasterization diverged at canvas orientation {orient:?}"
        );
    }
}

#[test]
fn barcode_1d_hri_is_rasterized_inside_hri_bounds_for_all_orientations() {
    let data = EvalContext::new().with_var("ean", "5901234123457");

    for rotation in [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ] {
        let (w_um, h_um) = match rotation {
            Orientation::Deg0 | Orientation::Deg180 => (50_000, 20_000),
            Orientation::Deg90 | Orientation::Deg270 => (20_000, 50_000),
        };
        let layer = Layer::Barcode1d(Barcode1dLayer {
            layer_id: "ean_hri".to_owned(),
            x_um: 5_000,
            y_um: 5_000,
            width_um: w_um,
            height_um: h_um,
            symbology: Barcode1dSymbology::Ean13,
            target_module_um: 330,
            quiet_zone_modules: 11,
            show_human_readable: true,
            data_expr: Some("ean".to_owned()),
            gs1_elements: Vec::new(),
            rotation,
        });
        let doc = doc_with_layers(60_000, 60_000, Orientation::Deg0, vec![layer]);
        let pages = prepare_label(&doc, &data, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
            .expect("prepare succeeds");
        let label = &pages[0];
        let hri_bounds = match &label.layers[0] {
            QuantizedLayer::Barcode1d(b) => b.hri_bounds.expect("HRI bounds must be present"),
            other => panic!("expected Barcode1d, got {other:?}"),
        };

        let bmp = rasterize(label).expect("rasterize succeeds");
        let mut hri_ink = 0usize;
        for y in hri_bounds.y..hri_bounds.bottom() {
            for x in hri_bounds.x..hri_bounds.right() {
                if bmp.get_dot(x, y) {
                    hri_ink += 1;
                }
            }
        }
        assert!(
            hri_ink > 20,
            "expected OCR-B HRI pixels inside hri_bounds ({hri_bounds:?}) for rotation {rotation:?}, found {hri_ink}"
        );
    }
}
