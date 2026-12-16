//! Render parity: scrubbed variables print with the same geometry as the originals.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use zetik_assist::PiiScrubber;
use zetik_expr::EvalContext;
use zetik_ir::{
    Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology, Canvas, DocumentId,
    Gs1Element as IrGs1Element, InkChannel, IrVersion, LabelDocument, Layer, MediaType,
    Orientation, RichTextLayer, TextAlign,
};
use zetik_render::{
    EmptyAssetResolver, QuantizedLabel, QuantizedLayer, RenderDiagnosticCode, ThermalHeadProfile,
    prepare_label, rasterize,
};

fn gs1_elements(pairs: &[(&str, &str)]) -> Vec<IrGs1Element> {
    pairs
        .iter()
        .map(|(ai, expr)| IrGs1Element {
            ai: (*ai).to_owned(),
            expr: (*expr).to_owned(),
        })
        .collect()
}

fn barcode_1d(
    layer_id: &str,
    y_um: i64,
    symbology: Barcode1dSymbology,
    target_module_um: i64,
    data_expr: Option<&str>,
    elements: &[(&str, &str)],
) -> Layer {
    Layer::Barcode1d(Barcode1dLayer {
        layer_id: layer_id.to_owned(),
        x_um: 2_000,
        y_um,
        width_um: 96_000,
        height_um: 16_000,
        symbology,
        target_module_um,
        quiet_zone_modules: 12,
        show_human_readable: true,
        data_expr: data_expr.map(str::to_owned),
        gs1_elements: gs1_elements(elements),
        rotation: Orientation::Deg0,
    })
}

fn barcode_2d(
    layer_id: &str,
    x_um: i64,
    symbology: Barcode2dSymbology,
    digital_link_domain: Option<&str>,
) -> Layer {
    Layer::Barcode2d(Barcode2dLayer {
        layer_id: layer_id.to_owned(),
        x_um,
        y_um: 74_000,
        width_um: 30_000,
        height_um: 30_000,
        symbology,
        target_module_um: 375,
        quiet_zone_modules: 4,
        digital_link_domain: digital_link_domain.map(str::to_owned),
        data_expr: None,
        gs1_elements: gs1_elements(&[
            ("01", "gtin14"),
            ("17", "best_before"),
            ("10", "lot"),
            ("21", "serial"),
        ]),
        rotation: Orientation::Deg0,
    })
}

fn rich_text(layer_id: &str, x_um: i64, font_family: &str) -> Layer {
    Layer::RichText(RichTextLayer {
        layer_id: layer_id.to_owned(),
        x_um,
        y_um: 106_000,
        width_um: 40_000,
        height_um: 10_000,
        font_family: font_family.to_owned(),
        font_size_um: 5_000,
        auto_shrink_min_um: Some(1_500),
        text_expr: "ship_to".to_owned(),
        align: TextAlign::Left,
        inco_formatter: None,
        rotation: Orientation::Deg0,
        reverse: false,
        ink_channel: InkChannel::Black,
    })
}

fn erp_label() -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_bytes([9_u8; 16]),
        canvas: Canvas {
            width_um: 100_000,
            height_um: 120_000,
            corner_radius_um: 0,
            gap_um: 3_000,
            media_type: MediaType::DirectThermal,
            orientation: Orientation::Deg0,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: vec![
            barcode_1d(
                "gs1_128",
                2_000,
                Barcode1dSymbology::Gs1128,
                250,
                None,
                &[("01", "gtin14"), ("17", "best_before"), ("10", "lot")],
            ),
            barcode_1d(
                "itf14",
                20_000,
                Barcode1dSymbology::Itf14,
                500,
                Some("itf"),
                &[],
            ),
            barcode_1d(
                "ean13",
                38_000,
                Barcode1dSymbology::Ean13,
                264,
                Some("ean"),
                &[],
            ),
            barcode_1d(
                "code128",
                56_000,
                Barcode1dSymbology::Code128Raw,
                250,
                Some("order"),
                &[],
            ),
            barcode_2d("gs1_dm", 2_000, Barcode2dSymbology::Gs1DataMatrix, None),
            barcode_2d(
                "gs1_dl_qr",
                36_000,
                Barcode2dSymbology::Gs1DigitalLinkQr,
                Some("https://id.gs1.org"),
            ),
            rich_text("ship_to_mono", 2_000, "JetBrains Mono"),
            rich_text("ship_to_ocr", 50_000, "OCR-B"),
        ],
    }
}

const ORIGINAL_VARIABLES: &str = r#"{
    "gtin14": "09506000134352",
    "best_before": "270315",
    "lot": "L2407-Ab",
    "serial": "SN0042x",
    "itf": "10012345678902",
    "ean": "5901234123457",
    "order": "PO-2024/118 Mueller",
    "ship_to": "Müller GmbH Logistik, 8 Rue Émile Zola, 69003 Lyon Cedex"
}"#;

#[expect(
    clippy::expect_used,
    reason = "fixture helper fails the test on bad JSON"
)]
fn context_from_json(json: &str) -> EvalContext {
    let value: serde_json::Value = serde_json::from_str(json).expect("variables are JSON");
    let object = value.as_object().expect("variables are an object");
    let mut ctx = EvalContext::new();
    for (name, value) in object {
        ctx.set_var(name.clone(), value.as_str().expect("string variable"));
    }
    ctx
}

/// Everything that decides where dots land, with the encoded content left out.
#[derive(Debug, PartialEq, Eq)]
enum Geometry {
    Linear {
        bounds: String,
        symbol_bounds: String,
        hri_bounds: String,
        module_dots: i64,
        promoted_to_ceil: bool,
        quiet_zones: (i64, i64),
        module_count: usize,
        hri_chars: usize,
    },
    Matrix {
        bounds: String,
        symbol_bounds: String,
        module_dots: i64,
        quiet_zones: (i64, i64, i64, i64),
        size: (u32, u32),
    },
    Text {
        bounds: String,
        resolved_font_size_um: i64,
        raster: (u32, u32),
        span_chars: Vec<usize>,
    },
    Other,
}

fn geometry(layer: &QuantizedLayer) -> Geometry {
    match layer {
        QuantizedLayer::Barcode1d(b) => Geometry::Linear {
            bounds: format!("{:?}", b.bounds),
            symbol_bounds: format!("{:?}", b.symbol_bounds),
            hri_bounds: format!("{:?}", b.hri_bounds),
            module_dots: b.module_dots,
            promoted_to_ceil: b.promoted_to_ceil,
            quiet_zones: (b.quiet_zone_left_dots, b.quiet_zone_right_dots),
            module_count: b.modules.len(),
            hri_chars: b.hri.chars().count(),
        },
        QuantizedLayer::Barcode2d(b) => Geometry::Matrix {
            bounds: format!("{:?}", b.bounds),
            symbol_bounds: format!("{:?}", b.symbol_bounds),
            module_dots: b.module_dots,
            quiet_zones: (
                b.quiet_zone_left_dots,
                b.quiet_zone_right_dots,
                b.quiet_zone_top_dots,
                b.quiet_zone_bottom_dots,
            ),
            size: (b.cols, b.rows),
        },
        QuantizedLayer::RichText(t) => Geometry::Text {
            bounds: format!("{:?}", t.bounds),
            resolved_font_size_um: t.resolved_font_size_um,
            raster: (t.raster.width_dots(), t.raster.height_dots()),
            span_chars: t
                .spans
                .iter()
                .map(|span| span.text.chars().count())
                .collect(),
        },
        _ => Geometry::Other,
    }
}

fn label_geometry(label: &QuantizedLabel) -> Vec<(String, Geometry)> {
    label
        .layers
        .iter()
        .map(|layer| (layer.layer_id().to_owned(), geometry(layer)))
        .collect()
}

fn diagnostic_codes(label: &QuantizedLabel) -> Vec<(String, RenderDiagnosticCode)> {
    label
        .diagnostics
        .iter()
        .map(|d| (d.layer_id.clone(), d.code))
        .collect()
}

#[test]
fn scrubbed_variables_render_with_identical_geometry_at_every_resolution() {
    let doc = erp_label();
    let scrubbed_json = PiiScrubber::new()
        .scrub_variables_json(ORIGINAL_VARIABLES, Some(&doc))
        .expect("variables under the cap scrub");
    let original = context_from_json(ORIGINAL_VARIABLES);
    let scrubbed = context_from_json(&scrubbed_json);

    for profile in [
        ThermalHeadProfile::Dpi203,
        ThermalHeadProfile::Dpi300,
        ThermalHeadProfile::Dpi600,
    ] {
        let original_pages = prepare_label(&doc, &original, profile, &EmptyAssetResolver)
            .expect("original label renders");
        let scrubbed_pages = prepare_label(&doc, &scrubbed, profile, &EmptyAssetResolver)
            .expect("scrubbed label renders with valid GS1 data");
        assert_eq!(original_pages.len(), scrubbed_pages.len());

        for (before, after) in original_pages.iter().zip(&scrubbed_pages) {
            assert_eq!(label_geometry(before), label_geometry(after), "{profile:?}");
            assert_eq!(before.overlays, after.overlays, "{profile:?}");
            assert_eq!(
                diagnostic_codes(before),
                diagnostic_codes(after),
                "{profile:?}"
            );
            assert!(
                diagnostic_codes(before)
                    .iter()
                    .any(|(_, code)| *code == RenderDiagnosticCode::TextAutoShrunk),
                "the fixture must exercise auto_shrink"
            );

            let before_bitmap = rasterize(before).expect("original rasterizes");
            let after_bitmap = rasterize(after).expect("scrubbed rasterizes");
            assert_eq!(before_bitmap.width_dots(), after_bitmap.width_dots());
            assert_eq!(before_bitmap.height_dots(), after_bitmap.height_dots());
        }

        let payloads: Vec<String> = scrubbed_pages[0]
            .layers
            .iter()
            .filter_map(|layer| match layer {
                QuantizedLayer::Barcode1d(b) => Some(b.payload.clone()),
                QuantizedLayer::Barcode2d(b) => Some(b.payload.clone()),
                _ => None,
            })
            .collect();
        for leaked in [
            "09506000134352",
            "L2407",
            "SN0042",
            "5901234123457",
            "Mueller",
            "PO-2024",
        ] {
            assert!(
                payloads.iter().all(|payload| !payload.contains(leaked)),
                "{leaked} survived scrubbing"
            );
        }
    }
}
