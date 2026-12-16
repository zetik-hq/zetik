//! Raster fallbacks, stream-embedded images and variable fields of a legacy import.
//!
//! Expected values are worked by hand: at 203 dpi one dot is exactly 125 µm. Each
//! round-trip test also pins hand-counted dots, so the reference raster and the rendered
//! document cannot agree on a shared mistake.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_expr::EvalContext;
use zetik_ir::{DocumentId, Layer, ValidationProfile, VariableSpec};
use zetik_migrate::{
    ElementKind, Import, ImportOptions, LegacyCounter, SkipReason, VariableKind, decompile,
    interpret, parse_zpl,
};
use zetik_render::{
    Bitmap1Bit, DotRect, ResolvedAsset, ThermalHeadProfile, prepare_label, rasterize,
};

const PROFILE: ThermalHeadProfile = ThermalHeadProfile::Dpi203;

fn import(zpl: &str) -> Import {
    let options = ImportOptions::new(DocumentId::from_bytes([9; 16]));
    let out = decompile(&parse_zpl(zpl.as_bytes()), &options).expect("stream decompiles");
    let validation = out.document.validate(ValidationProfile::Standard);
    assert!(validation.is_valid(), "{:?}", validation.diagnostics);
    out
}

fn bitmap<'a>(out: &'a Import, asset_ref: &str) -> &'a Bitmap1Bit {
    match out.assets.get(asset_ref) {
        Some(ResolvedAsset::Bitmap1Bit(bitmap)) => bitmap,
        other => panic!("expected a 1-bit asset at {asset_ref}, got {other:?}"),
    }
}

/// Renders the imported document with the import's own assets.
fn render(out: &Import, context: &EvalContext) -> Bitmap1Bit {
    let pages = prepare_label(&out.document, context, PROFILE, &out.assets)
        .expect("imported document quantizes");
    assert_eq!(pages.len(), 1);
    rasterize(&pages[0]).expect("imported document rasterizes")
}

/// Imports `zpl`, checks the rendered document equals the reference raster, returns both.
fn assert_dot_exact(zpl: &str) -> (Import, Bitmap1Bit) {
    let reference = interpret(&parse_zpl(zpl.as_bytes()), PROFILE).expect("stream interprets");
    let out = import(zpl);
    let zetik = render(&out, &EvalContext::new());
    assert!(zetik == reference.raster, "rasters differ for {zpl}");
    (out, zetik)
}

fn ink_bounds(raster: &Bitmap1Bit) -> DotRect {
    let (mut left, mut top, mut right, mut bottom) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for y in 0..i64::from(raster.height_dots()) {
        for x in 0..i64::from(raster.width_dots()) {
            if raster.get_dot(x, y) {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x);
                bottom = bottom.max(y);
            }
        }
    }
    assert!(left <= right, "raster has no black dot");
    DotRect::new(left, top, right - left + 1, bottom - top + 1)
}

// Three rows of two bytes: FF00, FF00, 0FF0.
const GRAPHIC: &str = "^XA^PW40^LL30^FO8,4^GFA,6,6,2,FF00FF000FF0^FS^XZ";

#[test]
fn embedded_graphic_becomes_a_graphic_layer_with_its_own_asset() {
    let out = import(GRAPHIC);

    assert_eq!(out.document.layers.len(), 1);
    let Layer::MonochromeGraphic(layer) = &out.document.layers[0] else {
        panic!("expected a graphic layer, got {:?}", out.document.layers);
    };
    assert_eq!(layer.layer_id, "graphic_1");
    assert_eq!(layer.asset_ref, "legacy/graphic_1");
    assert_eq!((layer.x_um, layer.y_um), (1_000, 500));
    assert_eq!((layer.width_um, layer.height_um), (2_000, 375));

    let asset = bitmap(&out, "legacy/graphic_1");
    assert_eq!((asset.width_dots(), asset.height_dots()), (16, 3));
    assert_eq!(asset.black_dot_count(), 24);
    assert!(asset.get_dot(0, 0) && asset.get_dot(7, 1) && !asset.get_dot(8, 0));
    assert!(!asset.get_dot(3, 2) && asset.get_dot(4, 2) && asset.get_dot(11, 2));
    assert!(!asset.get_dot(12, 2));
}

#[test]
fn report_tells_embedded_images_apart_from_raster_fallbacks() {
    let out = import(GRAPHIC);

    assert!(!out.report.incomplete);
    assert_eq!(out.report.raster_fallbacks, []);
    assert_eq!(out.report.embedded_images.len(), 1);
    let image = &out.report.embedded_images[0];
    assert_eq!(image.command, "^GF");
    assert_eq!(image.layer_id, "graphic_1");
    assert_eq!(image.asset_ref, "legacy/graphic_1");
    assert_eq!(image.bounds, DotRect::new(8, 4, 16, 3));
    assert_eq!(image.offset, 19);
    assert_eq!(out.report.native_elements[0].kind, ElementKind::Graphic);

    let json = serde_json::to_value(&out.report).expect("report serializes");
    assert_eq!(json["embedded_images"][0]["command"], "^GF");
    assert_eq!(json["raster_fallbacks"], serde_json::json!([]));
}

#[test]
fn embedded_graphic_round_trips_dot_exact() {
    let (_, zetik) = assert_dot_exact(GRAPHIC);

    assert_eq!(zetik.black_dot_count(), 24);
    assert_eq!(ink_bounds(&zetik), DotRect::new(8, 4, 12, 3));
    assert!(zetik.get_dot(12, 6) && !zetik.get_dot(11, 6));
}

#[test]
fn downloaded_graphic_is_recalled_as_an_embedded_image() {
    let zpl = "~DGR:LOGO.GRF,6,2,FF00FF000FF0^XA^PW40^LL30^FO8,4^XGR:LOGO.GRF,1,1^FS^XZ";
    let (out, zetik) = assert_dot_exact(zpl);

    assert!(!out.report.incomplete);
    assert_eq!(out.report.embedded_images.len(), 1);
    assert_eq!(out.report.embedded_images[0].command, "^XG");
    assert_eq!(
        out.report.embedded_images[0].bounds,
        DotRect::new(8, 4, 16, 3)
    );
    assert_eq!(zetik.black_dot_count(), 24);
}

#[test]
fn graphic_that_cannot_be_decoded_is_skipped_and_reported() {
    let compressed = import("^XA^PW40^LL30^FO8,4^GFB,6,6,2,FF00FF000FF0^FS^XZ");
    assert!(compressed.report.incomplete);
    assert_eq!(compressed.document.layers.len(), 0);
    assert_eq!(compressed.report.skipped_commands[0].name, "^GF");
    assert_eq!(
        compressed.report.skipped_commands[0].reason,
        SkipReason::UnsupportedParameters
    );

    let missing = import("^XA^PW40^LL30^FO8,4^XGR:LOGO.GRF,1,1^FS^XZ");
    assert!(missing.report.incomplete);
    assert_eq!(missing.report.skipped_commands[0].name, "^XG");
}

#[test]
fn box_past_the_label_edge_falls_back_to_a_raster_of_its_visible_part() {
    let (out, zetik) = assert_dot_exact("^XA^PW40^LL30^FO35,4^GB10,6,3^FS^XZ");

    assert!(!out.report.incomplete);
    assert_eq!(out.report.skipped_commands, []);
    assert_eq!(out.report.native_elements, []);
    assert_eq!(out.report.embedded_images, []);
    assert_eq!(out.report.raster_fallbacks.len(), 1);
    let fallback = &out.report.raster_fallbacks[0];
    assert_eq!(fallback.kind, ElementKind::Box);
    assert_eq!(fallback.command, "^GB");
    assert_eq!(fallback.reason, "the box extends past the label edge");
    assert_eq!(fallback.layer_id, "fallback_1");
    assert_eq!(fallback.asset_ref, "legacy/fallback_1");
    assert_eq!(fallback.bounds, DotRect::new(35, 4, 5, 6));
    assert_eq!(fallback.offset, 20);

    assert_eq!(out.document.layers.len(), 1);
    let Layer::MonochromeGraphic(layer) = &out.document.layers[0] else {
        panic!("expected a graphic layer, got {:?}", out.document.layers);
    };
    assert_eq!(layer.layer_id, "fallback_1");
    assert_eq!((layer.x_um, layer.y_um), (4_375, 500));
    assert_eq!((layer.width_um, layer.height_um), (625, 750));
    let asset = bitmap(&out, "legacy/fallback_1");
    assert_eq!((asset.width_dots(), asset.height_dots()), (5, 6));
    assert_eq!(asset.black_dot_count(), 30);
    assert_eq!(zetik.black_dot_count(), 30);
}

#[test]
fn fallback_covers_only_its_element_and_leaves_the_others_native() {
    let zpl = "^XA^PW200^LL60^FO2,2^GB10,6,3^FS^BY1^FO40,10^BCN,40,N,N,N^FDAb^FS^XZ";
    let (out, zetik) = assert_dot_exact(zpl);

    assert_eq!(out.document.layers.len(), 2);
    assert!(matches!(out.document.layers[0], Layer::ShapeBox(_)));
    assert_eq!(out.report.native_elements.len(), 1);
    assert_eq!(out.report.raster_fallbacks.len(), 1);
    let fallback = &out.report.raster_fallbacks[0];
    assert_eq!(fallback.kind, ElementKind::Barcode);
    assert_eq!(fallback.command, "^BC");
    // Start, two data characters and the check character are 11 modules each; stop is 13.
    assert_eq!(fallback.bounds, DotRect::new(40, 10, 57, 40));
    let asset = bitmap(&out, &fallback.asset_ref);
    assert_eq!((asset.width_dots(), asset.height_dots()), (57, 40));
    // A Code 128 symbol starts and ends with a bar.
    assert!(asset.get_dot(0, 0) && asset.get_dot(56, 39));
    assert_eq!(ink_bounds(&zetik), DotRect::new(2, 2, 95, 48));
}

#[test]
fn reverse_field_over_overlapping_texts_falls_back_and_takes_the_texts_with_it() {
    // Two texts that overlap: a reverse text layer could not invert both the same way.
    let zpl = "^XA^PW200^LL100^FO10,5^A0N,30,30^FDHI^FS^FO12,7^A0N,30,30^FDHI^FS\
               ^FO0,0^FR^GB200,100,100^FS^XZ";
    let (out, zetik) = assert_dot_exact(zpl);

    assert!(!out.report.incomplete);
    assert_eq!(out.report.native_elements, []);
    let commands: Vec<&str> = out
        .report
        .raster_fallbacks
        .iter()
        .map(|f| f.command.as_str())
        .collect();
    assert_eq!(commands, ["^FD", "^FD", "^GB"]);
    assert_eq!(out.report.raster_fallbacks[0].kind, ElementKind::Text);
    assert_eq!(
        out.report.raster_fallbacks[2].bounds,
        DotRect::new(0, 0, 200, 100)
    );
    // The label is black except for the glyphs, which fit 30-dot cells from (10, 5).
    assert!(zetik.get_dot(0, 0) && zetik.get_dot(199, 99) && zetik.get_dot(5, 20));
    let white = 20_000 - zetik.black_dot_count();
    assert!(white > 50 && white < 30 * 40, "white dots: {white}");
}

#[test]
fn box_under_a_reverse_fallback_keeps_only_its_part_outside_the_fallback() {
    // The text reaches past the right edge of the reverse box, which only inverts part of it.
    let zpl =
        "^XA^PW100^LL40^FO0,0^GB20,40,20^FS^FO55,0^A0N,30,30^FDHI^FS^FO10,0^FR^GB60,40,40^FS^XZ";
    let (out, zetik) = assert_dot_exact(zpl);

    let Layer::ShapeBox(shape) = &out.document.layers[0] else {
        panic!("expected a shape box, got {:?}", out.document.layers[0]);
    };
    assert_eq!(
        (shape.x_um, shape.width_um, shape.height_um),
        (0, 1_250, 5_000)
    );
    assert_eq!(out.report.raster_fallbacks.len(), 2);
    assert_eq!(
        out.report.raster_fallbacks[1].bounds,
        DotRect::new(10, 0, 60, 40)
    );
    // Box alone, box inverted by the reverse field, reverse field alone, blank media.
    assert!(zetik.get_dot(5, 5) && !zetik.get_dot(15, 5));
    assert!(zetik.get_dot(25, 5) && !zetik.get_dot(80, 5));
}

#[test]
fn field_number_becomes_a_string_variable() {
    let out = import("^XA^PW400^LL100^FO20,10^A0N,30,30^FN1^FDJohn^FS^XZ");

    assert!(!out.report.incomplete);
    let expected = VariableSpec::String {
        regex: None,
        max_length: None,
    };
    assert_eq!(out.document.variables.len(), 1);
    assert_eq!(out.document.variables.get("fn_1"), Some(&expected));
    let Layer::RichText(text) = &out.document.layers[0] else {
        panic!("expected a text layer, got {:?}", out.document.layers);
    };
    assert_eq!(text.text_expr, "fn_1");
    // The variable takes the rest of the line: 380 dots from x = 20.
    assert_eq!(
        (text.x_um, text.y_um, text.width_um),
        (2_500, 1_250, 47_500)
    );

    assert_eq!(out.report.variables.len(), 1);
    let variable = &out.report.variables[0];
    assert_eq!(variable.name, "fn_1");
    assert_eq!(variable.kind, VariableKind::String);
    assert_eq!(variable.command, "^FN");
    assert_eq!(variable.field_number, Some(1));
    assert_eq!(variable.sample.as_deref(), Some("John"));
    assert_eq!(variable.counter, None);
    assert_eq!(variable.layer_ids, ["text_1"]);
}

#[test]
fn field_number_without_data_is_still_a_variable() {
    let out = import("^XA^PW400^LL100^FO20,10^A0N,30,30^FN7\"Name\"^FS^XZ");

    assert!(!out.report.incomplete);
    assert!(out.document.variables.contains_key("fn_7"));
    assert_eq!(out.document.layers.len(), 1);
    assert_eq!(out.report.variables[0].sample, None);
    assert_eq!(out.report.variables[0].field_number, Some(7));
}

#[test]
fn fields_with_the_same_number_share_one_variable() {
    let out =
        import("^XA^PW400^LL100^FO20,10^A0N,30,30^FN3^FS^BY2^FO40,50^BCN,40,N,N,N^FN3^FDAb^FS^XZ");

    assert_eq!(out.document.variables.len(), 1);
    assert_eq!(out.report.variables.len(), 1);
    assert_eq!(out.report.variables[0].layer_ids, ["text_1", "barcode_1"]);
    assert_eq!(out.report.variables[0].sample.as_deref(), Some("Ab"));
    let Layer::Barcode1d(barcode) = &out.document.layers[1] else {
        panic!("expected a barcode layer, got {:?}", out.document.layers[1]);
    };
    assert_eq!(barcode.data_expr.as_deref(), Some("fn_3"));
}

#[test]
fn variable_text_renders_the_value_given_at_print_time() {
    let zpl = "^XA^PW400^LL100^FO20,10^A0N,30,30^FN1^FDJohn^FS^XZ";
    let reference = interpret(&parse_zpl(zpl.as_bytes()), PROFILE).expect("stream interprets");
    let out = import(zpl);

    let same = render(&out, &EvalContext::new().with_var("fn_1", "John"));
    let wider = render(&out, &EvalContext::new().with_var("fn_1", "John Smith"));

    let (expected, actual) = (ink_bounds(&reference.raster), ink_bounds(&same));
    assert!((expected.x - actual.x).abs() <= 2 && (expected.y - actual.y).abs() <= 2);
    assert!((expected.width - actual.width).abs() <= 2);
    assert!((expected.height - actual.height).abs() <= 2);
    assert!(ink_bounds(&wider).width > actual.width + 30);
}

#[test]
fn serial_number_field_becomes_a_counter_reference() {
    let out = import("^XA^PW400^LL100^FO20,10^A0N,30,30^SN0042,5,Y^FS^XZ");

    assert!(!out.report.incomplete);
    let expected = VariableSpec::CounterRef {
        pool_id: "legacy_counter_1".to_owned(),
    };
    assert_eq!(out.document.variables.get("counter_1"), Some(&expected));
    let Layer::RichText(text) = &out.document.layers[0] else {
        panic!("expected a text layer, got {:?}", out.document.layers);
    };
    assert_eq!(text.text_expr, "counter_1");

    let variable = &out.report.variables[0];
    assert_eq!(variable.kind, VariableKind::Counter);
    assert_eq!(variable.command, "^SN");
    assert_eq!(variable.field_number, None);
    assert_eq!(variable.sample.as_deref(), Some("0042"));
    let counter = LegacyCounter {
        start: "0042".to_owned(),
        increment: "5".to_owned(),
        mask: None,
        leading_zeros: true,
    };
    assert_eq!(variable.counter, Some(counter));
}

#[test]
fn serialized_field_data_becomes_a_counter_reference() {
    let out = import(
        "^XA^PW400^LL100^FO20,10^A0N,30,30^FDBL0000^SFAAdddd,1^FS\
         ^FO20,50^A0N,30,30^SN7^FS^XZ",
    );

    let names: Vec<&str> = out.document.variables.keys().map(String::as_str).collect();
    assert_eq!(names, ["counter_1", "counter_2"]);
    let first = &out.report.variables[0];
    assert_eq!(first.command, "^SF");
    assert_eq!(first.sample.as_deref(), Some("BL0000"));
    let counter = LegacyCounter {
        start: "BL0000".to_owned(),
        increment: "1".to_owned(),
        mask: Some("AAdddd".to_owned()),
        leading_zeros: false,
    };
    assert_eq!(first.counter, Some(counter));
    assert_eq!(out.report.variables[1].command, "^SN");

    let json = serde_json::to_value(&out.report).expect("report serializes");
    assert_eq!(json["variables"][0]["kind"], "counter");
}

#[test]
fn no_field_without_an_explicit_marker_becomes_a_variable() {
    let out = import(
        "^XA^PW400^LL200^FO20,10^A0N,30,30^FD00012345^FS^FO20,50^A0N,30,30^FD2026-12-09^FS\
         ^BY2^FO40,100^BCN,40,N,N,N^FDAb42^FS^FO300,10^GB10,6,3^FS\
         ^FO300,30^GFA,2,2,1,FFFF^FS^XZ",
    );

    assert!(
        out.report.skipped_commands.is_empty(),
        "{:?}",
        out.report.skipped_commands
    );
    assert!(!out.report.incomplete);
    assert!(out.document.variables.is_empty());
    assert_eq!(out.report.variables, []);
    assert_eq!(out.document.layers.len(), 5);
    let Layer::RichText(text) = &out.document.layers[0] else {
        panic!("expected a text layer, got {:?}", out.document.layers[0]);
    };
    assert_eq!(text.text_expr, "\"00012345\"");
    let Layer::Barcode1d(barcode) = &out.document.layers[2] else {
        panic!("expected a barcode layer, got {:?}", out.document.layers[2]);
    };
    assert_eq!(barcode.data_expr.as_deref(), Some("\"Ab42\""));
}

#[test]
fn variable_field_without_a_native_equivalent_is_skipped_not_rasterized() {
    let out = import("^XA^PW400^LL100^FO20,10^A0N,30,30^FN1^FD John^FS^XZ");

    assert!(out.report.incomplete);
    assert_eq!(out.document.layers, []);
    assert!(out.document.variables.is_empty());
    assert_eq!(out.report.raster_fallbacks, []);
    assert!(out.assets.is_empty());
    assert_eq!(out.report.skipped_commands[0].reason, SkipReason::NotNative);
}

#[test]
fn raster_fallback_never_freezes_variable_data() {
    // The reverse box inverts part of the variable text line: the box falls back, the
    // text is skipped, and the fallback raster is the box without the sample glyphs.
    let out = import("^XA^PW200^LL100^FO10,5^A0N,30,30^FN1^FDHI^FS^FO0,0^FR^GB100,100,100^FS^XZ");

    assert!(out.report.incomplete);
    assert_eq!(out.report.skipped_commands[0].name, "^FD");
    assert_eq!(out.report.raster_fallbacks.len(), 1);
    let asset = bitmap(&out, &out.report.raster_fallbacks[0].asset_ref);
    assert_eq!(asset.black_dot_count(), 10_000);
    assert!(out.document.variables.is_empty());
}
