//! Integration tests for the public `prepare_label()` and `rasterize()` pipeline seam.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::str::FromStr;

use zetik_expr::EvalContext;
use zetik_ir::{
    Canvas, DocumentId, InkChannel, IrVersion, LabelDocument, Layer, LineLayer, MediaType,
    Orientation, ShapeBoxLayer,
};
use zetik_render::{
    DotRect, EmptyAssetResolver, OverlayKind, QuantizedLayer, RenderError, ThermalHeadProfile,
    evaluate_document_context, prepare_label, rasterize,
};

fn sample_geometry_document(orientation: Orientation) -> LabelDocument {
    let mut computed = BTreeMap::new();
    computed.insert("lot_code".to_owned(), "upper(raw_lot)".to_owned());
    computed.insert(
        "full_code".to_owned(),
        r#"concat("LOT-", lot_code)"#.to_owned(),
    );

    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_str("0194f1a2-7b3c-7def-8012-3456789abc01").expect("valid UUIDv7"),
        canvas: Canvas {
            width_um: 50_000,  // 50 mm -> 400 dots @ 203 dpi
            height_um: 30_000, // 30 mm -> 240 dots @ 203 dpi
            corner_radius_um: 0,
            gap_um: 3_000,
            media_type: MediaType::DirectThermal,
            orientation,
        },
        variables: BTreeMap::new(),
        computed,
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: vec![
            Layer::ShapeBox(ShapeBoxLayer {
                layer_id: "outer_border".to_owned(),
                x_um: 2_000,
                y_um: 2_000,
                width_um: 46_000,
                height_um: 26_000,
                stroke_um: 250, // 2 dots @ 203 dpi
                corner_radius_um: 1_000,
                filled: false,
                ink_channel: InkChannel::Black,
            }),
            Layer::ShapeBox(ShapeBoxLayer {
                layer_id: "badge_fill".to_owned(),
                x_um: 5_000,
                y_um: 5_000,
                width_um: 10_000,
                height_um: 6_000,
                stroke_um: 0,
                corner_radius_um: 500,
                filled: true,
                ink_channel: InkChannel::Black,
            }),
            Layer::Line(LineLayer {
                layer_id: "divider".to_owned(),
                x1_um: 4_000,
                y1_um: 15_000,
                x2_um: 44_000,
                y2_um: 15_000,
                stroke_um: 375, // 3 dots @ 203 dpi (odd -> symmetric under all rotations)
                ink_channel: InkChannel::Black,
            }),
        ],
    }
}

#[test]
fn prepare_label_and_rasterize_quantize_across_203_300_600_dpi_deterministically() {
    let doc = sample_geometry_document(Orientation::Deg0);
    let data = EvalContext::new().with_var("raw_lot", "ab42");
    let assets = EmptyAssetResolver;

    let expected_dims = [
        (ThermalHeadProfile::Dpi203, 400u32, 240u32),
        (ThermalHeadProfile::Dpi300, 591u32, 354u32),
        (ThermalHeadProfile::Dpi600, 1181u32, 709u32),
    ];

    for (profile, exp_w, exp_h) in expected_dims {
        let pages_a = prepare_label(&doc, &data, profile, &assets).expect("prepare_label succeeds");
        let pages_b = prepare_label(&doc, &data, profile, &assets).expect("repeat prepare_label");
        assert_eq!(pages_a, pages_b);
        assert_eq!(pages_a.len(), 1);

        let label = &pages_a[0];
        assert_eq!(label.page_index, 0);
        assert_eq!(label.total_pages, 1);
        assert_eq!(label.width_dots, exp_w);
        assert_eq!(label.height_dots, exp_h);
        assert_eq!(label.layers.len(), 3);
        assert_eq!(label.overlays.len(), 3);

        let bmp_a = rasterize(label).expect("rasterize succeeds");
        let bmp_b = rasterize(label).expect("repeat rasterize");
        assert_eq!(bmp_a, bmp_b);
        assert_eq!(bmp_a.width_dots(), exp_w);
        assert_eq!(bmp_a.height_dots(), exp_h);
        assert!(bmp_a.black_dot_count() > 0);
        assert_eq!(bmp_a.to_rgba(), bmp_b.to_rgba());
    }
}

#[test]
fn canvas_orientations_match_bit_for_dot_with_rotated_deg0_bitmap() {
    let data = EvalContext::new().with_var("raw_lot", "z99");
    let assets = EmptyAssetResolver;
    let profile = ThermalHeadProfile::Dpi203;

    let doc_deg0 = sample_geometry_document(Orientation::Deg0);
    let base_pages = prepare_label(&doc_deg0, &data, profile, &assets).expect("deg0 prepare");
    let base_bmp = rasterize(&base_pages[0]).expect("deg0 rasterize");

    for orient in [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ] {
        let doc = sample_geometry_document(orient);
        let pages = prepare_label(&doc, &data, profile, &assets).expect("oriented prepare");
        let bmp = rasterize(&pages[0]).expect("oriented rasterize");
        let expected = base_bmp.rotated(orient);
        assert_eq!(
            bmp, expected,
            "canvas orientation {orient:?} diverged from rotated Deg0 bitmap"
        );
    }
}

#[test]
fn overlays_expose_accurate_dot_bounds_and_serialize_to_json() {
    let doc = sample_geometry_document(Orientation::Deg0);
    let data = EvalContext::new().with_var("raw_lot", "ok");
    let pages = prepare_label(&doc, &data, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("prepare succeeds");
    let label = &pages[0];

    // outer_border: (2000, 2000, 46000, 26000) um @ 125_000 nm = (16, 16, 368, 208) dots
    let outer = &label.overlays[0];
    assert_eq!(outer.layer_id, "outer_border");
    assert_eq!(outer.kind, OverlayKind::ShapeBox);
    assert_eq!(outer.bounds, DotRect::new(16, 16, 368, 208));

    // Confirm quantized layer matches overlay
    match &label.layers[0] {
        QuantizedLayer::ShapeBox(sb) => {
            assert_eq!(sb.bounds, outer.bounds);
            assert_eq!(sb.stroke_dots, 2);
            assert_eq!(sb.corner_radius_dots, 8);
            assert!(!sb.filled);
        }
        other => panic!("expected ShapeBox, got {other:?}"),
    }

    let json = serde_json::to_string(&label.overlays).expect("overlays serialize");
    assert!(json.contains("\"outer_border\""));
    assert!(json.contains("\"divider\""));
}

#[test]
fn computed_expressions_resolve_dependencies_and_reject_cycles_or_errors() {
    let doc = sample_geometry_document(Orientation::Deg0);
    let data = EvalContext::new().with_var("raw_lot", "abc");
    let resolved = evaluate_document_context(&doc, &data).expect("computed evaluates");
    assert_eq!(
        resolved.get_var("full_code").and_then(|v| v.as_str()),
        Some("LOT-ABC")
    );

    // Cyclic computed expressions
    let mut cyclic = doc.clone();
    cyclic.computed.clear();
    cyclic
        .computed
        .insert("a".to_owned(), r#"concat(b, "1")"#.to_owned());
    cyclic
        .computed
        .insert("b".to_owned(), r#"concat(a, "2")"#.to_owned());
    assert!(matches!(
        prepare_label(
            &cyclic,
            &data,
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver
        ),
        Err(RenderError::ComputedCycle { .. })
    ));

    // Invalid expression syntax
    let mut broken = doc;
    broken.computed.clear();
    broken
        .computed
        .insert("bad".to_owned(), "1 + * 2".to_owned());
    assert!(matches!(
        prepare_label(
            &broken,
            &data,
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver
        ),
        Err(RenderError::ExpressionEvaluation { .. })
    ));
}

#[test]
fn invalid_canvas_dimensions_are_rejected() {
    let mut doc = sample_geometry_document(Orientation::Deg0);
    doc.canvas.width_um = 0;
    let data = EvalContext::new().with_var("raw_lot", "x");
    assert!(matches!(
        prepare_label(&doc, &data, ThermalHeadProfile::Dpi203, &EmptyAssetResolver),
        Err(RenderError::InvalidCanvasDimensions { .. })
    ));
}
