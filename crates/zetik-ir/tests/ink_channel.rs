//! Integration tests for the `ink_channel` field and the polygon primitive (`ir_version` 1.1).

// Rust guideline compliant 2026-12-10

use zetik_ir::{
    InkChannel, IrError, LabelDocument, Layer, PointUm, PolygonLayer, ValidationCode,
    ValidationProfile,
};

const CANVAS: &str = r#""canvas":{"width_um":100000,"height_um":150000,"corner_radius_um":0,"gap_um":3000,"media_type":"die_cut_bicolor_ghs","orientation":0}"#;
const ID: &str = r#""id":"0194f1a2-7b3c-7def-8012-3456789abcde""#;

fn doc_json(version: &str, layers: &str) -> String {
    format!(r#"{{"ir_version":"{version}",{ID},{CANVAS},"layers":[{layers}]}}"#)
}

const RED_BOX: &str = r#"{"type":"shape_box","layer_id":"frame","x_um":1000,"y_um":1000,"width_um":20000,"height_um":20000,"stroke_um":1000,"ink_channel":"spot_red"}"#;
const BLACK_BOX: &str = r#"{"type":"shape_box","layer_id":"frame","x_um":1000,"y_um":1000,"width_um":20000,"height_um":20000,"stroke_um":1000}"#;
const RED_DIAMOND: &str = r#"{"type":"polygon","layer_id":"ghs01","points":[{"x_um":15000,"y_um":5000},{"x_um":25000,"y_um":15000},{"x_um":15000,"y_um":25000},{"x_um":5000,"y_um":15000}],"stroke_um":1500,"ink_channel":"spot_red"}"#;

#[test]
fn v1_1_accepts_spot_red_ink_channel_on_a_shape_box() {
    let doc = LabelDocument::from_json(doc_json("1.1", RED_BOX)).expect("1.1 accepts spot_red");
    let Layer::ShapeBox(shape) = &doc.layers[0] else {
        panic!("expected a shape_box layer");
    };
    assert_eq!(shape.ink_channel, InkChannel::SpotRed);
    let canonical = doc.to_canonical_json().expect("canonical JSON");
    assert!(canonical.contains(r#""ink_channel":"spot_red""#));
}

#[test]
fn v1_0_rejects_spot_red_ink_channel() {
    let err = LabelDocument::from_json(doc_json("1.0", RED_BOX)).expect_err("1.0 must reject");
    let IrError::JsonDeserialization { message } = err else {
        panic!("expected JsonDeserialization, got {err:?}");
    };
    assert!(message.contains("ink_channel"), "{message}");
    assert!(
        message.contains(r#"requires ir_version "1.1""#),
        "{message}"
    );
}

#[test]
fn explicit_black_ink_channel_is_omitted_from_canonical_json() {
    let explicit = BLACK_BOX.replace(
        r#""stroke_um":1000"#,
        r#""stroke_um":1000,"ink_channel":"black""#,
    );
    let doc_explicit = LabelDocument::from_json(doc_json("1.0", &explicit))
        .expect("explicit black parses under 1.0");
    let doc_implicit = LabelDocument::from_json(doc_json("1.0", BLACK_BOX)).expect("1.0 parses");

    let canonical = doc_implicit.to_canonical_json().expect("canonical JSON");
    assert!(!canonical.contains("ink_channel"));
    assert_eq!(
        doc_explicit.to_canonical_json().expect("canonical"),
        canonical
    );
    assert_eq!(
        doc_explicit.commit_id().expect("commit"),
        doc_implicit.commit_id().expect("commit")
    );
}

#[test]
fn v1_1_accepts_a_spot_red_diamond_polygon() {
    let doc = LabelDocument::from_json(doc_json("1.1", RED_DIAMOND)).expect("1.1 accepts polygons");
    let Layer::Polygon(polygon) = &doc.layers[0] else {
        panic!("expected a polygon layer");
    };
    let expected = PolygonLayer::diamond(
        "ghs01",
        5_000,
        5_000,
        20_000,
        20_000,
        1_500,
        InkChannel::SpotRed,
    );
    assert_eq!(polygon, &expected);
    assert_eq!(
        polygon.points[0],
        PointUm {
            x_um: 15_000,
            y_um: 5_000
        }
    );
    let report = doc.validate(ValidationProfile::Standard);
    assert!(report.diagnostics.is_empty(), "{report:?}");

    let reparsed = LabelDocument::from_json(doc.to_canonical_json().expect("canonical"))
        .expect("canonical JSON round-trips");
    assert_eq!(reparsed, doc);
}

#[test]
fn v1_0_rejects_polygon_layers_even_in_black() {
    let black_diamond = RED_DIAMOND.replace(r#","ink_channel":"spot_red""#, "");
    let err =
        LabelDocument::from_json(doc_json("1.0", &black_diamond)).expect_err("1.0 must reject");
    let IrError::JsonDeserialization { message } = err else {
        panic!("expected JsonDeserialization, got {err:?}");
    };
    assert!(message.contains("polygon"), "{message}");
    assert!(
        message.contains(r#"requires ir_version "1.1""#),
        "{message}"
    );
}

#[test]
fn polygon_with_fewer_than_three_points_fails_validation() {
    let line_like = r#"{"type":"polygon","layer_id":"p","points":[{"x_um":0,"y_um":0},{"x_um":1000,"y_um":0}],"stroke_um":500}"#;
    let doc = LabelDocument::from_json(doc_json("1.1", line_like)).expect("parses");
    let report = doc.validate(ValidationProfile::Standard);
    assert!(
        report
            .errors()
            .any(|diag| diag.code == ValidationCode::InvalidPolygon),
        "{report:?}"
    );
}

#[test]
fn polygon_outside_the_canvas_fails_validation() {
    let outside = RED_DIAMOND.replace(
        r#"{"x_um":25000,"y_um":15000}"#,
        r#"{"x_um":250000,"y_um":15000}"#,
    );
    let doc = LabelDocument::from_json(doc_json("1.1", &outside)).expect("parses");
    let report = doc.validate(ValidationProfile::Standard);
    assert!(
        report
            .errors()
            .any(|diag| diag.code == ValidationCode::OutOfBounds),
        "{report:?}"
    );
}

#[test]
fn new_ir_types_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<InkChannel>();
    assert_send_sync::<PointUm>();
    assert_send_sync::<PolygonLayer>();
}
