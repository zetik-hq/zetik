//! Integration tests for the spot-red ink plane split and the `Polygon` primitive.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use std::collections::BTreeMap;

use zetik_expr::EvalContext;
use zetik_ir::{
    Canvas, DocumentId, InkChannel, IrVersion, LabelDocument, Layer, MediaType, Orientation,
    PolygonLayer, ShapeBoxLayer,
};
use zetik_render::{
    Bitmap1Bit, DEFAULT_INK_RGBA, DEFAULT_MEDIA_RGBA, EmptyAssetResolver, InkPlanes, OverlayKind,
    QuantizedLayer, QuantizedPolygon, SPOT_RED_RGBA, ThermalHeadProfile, prepare_label, rasterize,
    rasterize_planes,
};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = assert_send_sync::<InkPlanes>();
const _: () = assert_send_sync::<QuantizedPolygon>();

/// 50 x 50 mm label: a black frame and a red GHS-style diamond.
fn ghs_document(orientation: Orientation, diamond_ink: InkChannel) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_1,
        id: DocumentId::from_bytes([7u8; 16]),
        canvas: Canvas {
            width_um: 50_000,
            height_um: 50_000,
            corner_radius_um: 0,
            gap_um: 2_000,
            media_type: MediaType::DirectThermal,
            orientation,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: vec![
            Layer::ShapeBox(ShapeBoxLayer {
                layer_id: "frame".to_owned(),
                x_um: 1_000,
                y_um: 1_000,
                width_um: 48_000,
                height_um: 48_000,
                stroke_um: 500,
                corner_radius_um: 0,
                filled: false,
                ink_channel: InkChannel::Black,
            }),
            Layer::Polygon(PolygonLayer::diamond(
                "ghs_diamond",
                10_000,
                10_000,
                30_000,
                30_000,
                1_000,
                diamond_ink,
            )),
        ],
    }
}

fn prepare(doc: &LabelDocument, profile: ThermalHeadProfile) -> zetik_render::QuantizedLabel {
    let mut pages = prepare_label(doc, &EvalContext::new(), profile, &EmptyAssetResolver)
        .expect("prepare_label succeeds");
    assert_eq!(pages.len(), 1);
    pages.remove(0)
}

fn overlap_count(a: &Bitmap1Bit, b: &Bitmap1Bit) -> u64 {
    let mut count = 0;
    for y in 0..i64::from(a.height_dots()) {
        for x in 0..i64::from(a.width_dots()) {
            if a.get_dot(x, y) && b.get_dot(x, y) {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn rasterize_planes_splits_black_and_spot_red_at_203_300_600_dpi_deterministically() {
    let doc = ghs_document(Orientation::Deg0, InkChannel::SpotRed);
    for (profile, side) in [
        (ThermalHeadProfile::Dpi203, 400u32),
        (ThermalHeadProfile::Dpi300, 591u32),
        (ThermalHeadProfile::Dpi600, 1181u32),
    ] {
        let label = prepare(&doc, profile);
        assert_eq!((label.width_dots, label.height_dots), (side, side));
        assert!(label.has_spot_red());

        let planes_a = rasterize_planes(&label).expect("rasterize planes");
        let planes_b = rasterize_planes(&label).expect("repeat rasterize planes");
        assert_eq!(
            planes_a, planes_b,
            "planes must be deterministic at {profile:?}"
        );

        let red = planes_a.spot_red.as_ref().expect("spot red plane present");
        assert_eq!(red.width_dots(), side);
        assert_eq!(red.height_dots(), side);
        assert!(
            red.black_dot_count() > 0,
            "diamond must print on the red plane"
        );
        assert!(
            planes_a.black.black_dot_count() > 0,
            "frame prints on the black plane"
        );
        assert_eq!(
            overlap_count(&planes_a.black, red),
            0,
            "the frame and the diamond do not overlap, so the planes must be disjoint"
        );

        // The diamond apex sits at the top center of its box: (25 mm, 10 mm).
        let center = i64::from(side) / 2;
        let apex_y = i64::from(side) / 5;
        let near_apex = (apex_y - 2..=apex_y + 6).any(|y| red.get_dot(center, y));
        assert!(
            near_apex,
            "red plane must ink the diamond apex at {profile:?}"
        );
        assert!(
            !red.get_dot(center, center),
            "outline-only diamond leaves its center blank"
        );

        // The black plane equals the legacy single-plane raster.
        assert_eq!(planes_a.black, rasterize(&label).expect("rasterize"));
    }
}

#[test]
fn rasterize_planes_without_spot_red_layers_returns_no_red_plane() {
    let doc = ghs_document(Orientation::Deg0, InkChannel::Black);
    let label = prepare(&doc, ThermalHeadProfile::Dpi203);
    assert!(!label.has_spot_red());
    let planes = rasterize_planes(&label).expect("rasterize planes");
    assert!(planes.spot_red.is_none());
    assert_eq!(planes.black, rasterize(&label).expect("rasterize"));
}

#[test]
fn black_diamond_prints_on_the_black_plane_exactly_where_the_red_one_prints_on_red() {
    let red_label = prepare(
        &ghs_document(Orientation::Deg0, InkChannel::SpotRed),
        ThermalHeadProfile::Dpi300,
    );
    let black_label = prepare(
        &ghs_document(Orientation::Deg0, InkChannel::Black),
        ThermalHeadProfile::Dpi300,
    );
    let red_planes = rasterize_planes(&red_label).expect("red planes");
    let red = red_planes.spot_red.expect("red plane");
    let all_black = rasterize(&black_label).expect("black raster");

    let frame_only = red_planes.black;
    let combined = all_black.black_dot_count();
    assert_eq!(
        frame_only.black_dot_count() + red.black_dot_count(),
        combined,
        "moving the diamond to the red plane must keep every dot"
    );
}

#[test]
fn polygon_layer_quantizes_with_overlay_and_rotates_with_the_canvas() {
    let base = prepare(
        &ghs_document(Orientation::Deg0, InkChannel::SpotRed),
        ThermalHeadProfile::Dpi203,
    );
    let polygon = base
        .layers
        .iter()
        .find_map(|layer| match layer {
            QuantizedLayer::Polygon(polygon) => Some(polygon),
            _ => None,
        })
        .expect("polygon layer quantized");
    assert_eq!(polygon.ink_channel, InkChannel::SpotRed);
    assert!(
        base.overlays
            .iter()
            .any(|o| o.layer_id == "ghs_diamond" && o.kind == OverlayKind::Polygon)
    );

    let base_red = rasterize_planes(&base)
        .expect("planes")
        .spot_red
        .expect("red plane");
    for orientation in [Orientation::Deg90, Orientation::Deg180, Orientation::Deg270] {
        let label = prepare(
            &ghs_document(orientation, InkChannel::SpotRed),
            ThermalHeadProfile::Dpi203,
        );
        let red = rasterize_planes(&label)
            .expect("planes")
            .spot_red
            .expect("red plane");
        assert_eq!(
            red,
            base_red.rotated(orientation),
            "red plane diverged under {orientation:?}"
        );
    }
}

#[test]
fn ink_planes_rgba_preview_paints_spot_red_as_d62828() {
    let label = prepare(
        &ghs_document(Orientation::Deg0, InkChannel::SpotRed),
        ThermalHeadProfile::Dpi203,
    );
    let planes = rasterize_planes(&label).expect("planes");
    let rgba = planes.to_rgba_with_colors(DEFAULT_INK_RGBA, DEFAULT_MEDIA_RGBA);
    let width = usize::try_from(planes.black.width_dots()).expect("width fits");
    assert_eq!(rgba.len(), width * width * 4);
    assert_eq!(SPOT_RED_RGBA, [0xD6, 0x28, 0x28, 0xFF]);

    let red = planes.spot_red.as_ref().expect("red plane");
    let mut red_pixels = 0u64;
    for (index, pixel) in rgba.as_chunks::<4>().0.iter().enumerate() {
        let x = i64::try_from(index % width).expect("x fits");
        let y = i64::try_from(index / width).expect("y fits");
        if red.get_dot(x, y) {
            assert_eq!(*pixel, SPOT_RED_RGBA);
            red_pixels += 1;
        } else if planes.black.get_dot(x, y) {
            assert_eq!(*pixel, DEFAULT_INK_RGBA);
        } else {
            assert_eq!(*pixel, DEFAULT_MEDIA_RGBA);
        }
    }
    assert_eq!(red_pixels, red.black_dot_count());
}
