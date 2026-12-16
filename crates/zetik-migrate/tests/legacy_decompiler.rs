//! Decompiler tests: parsed commands in, IR document and import report out.
//!
//! Expected micrometer values are worked by hand: at 203 dpi one dot is exactly 125 µm,
//! at 300 dpi one dot is 84.667 µm and coordinates round up to the next micrometer.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_ir::{
    Barcode1dSymbology, Barcode2dSymbology, DocumentId, LabelDocument, Layer, MediaType,
    Orientation, TextAlign, ValidationProfile,
};
use zetik_migrate::{
    ElementKind, Import, ImportOptions, MigrateError, SkipReason, decompile, interpret, parse_zpl,
    render_ir,
};
use zetik_render::ThermalHeadProfile;

const DOC_ID: DocumentId = DocumentId::from_bytes([7; 16]);

fn import_at(zpl: &str, profile: ThermalHeadProfile) -> Import {
    let options = ImportOptions::new(DOC_ID).with_profile(profile);
    decompile(&parse_zpl(zpl.as_bytes()), &options).expect("stream decompiles")
}

fn import(zpl: &str) -> Import {
    decompile(&parse_zpl(zpl.as_bytes()), &ImportOptions::new(DOC_ID)).expect("stream decompiles")
}

fn only_layer(doc: &LabelDocument) -> &Layer {
    assert_eq!(doc.layers.len(), 1, "layers: {:?}", doc.layers);
    &doc.layers[0]
}

#[test]
fn declared_label_size_becomes_the_canvas() {
    let out = import("^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ");

    assert_eq!(out.document.id, DOC_ID);
    assert_eq!(out.document.canvas.width_um, 5_000);
    assert_eq!(out.document.canvas.height_um, 3_750);
    assert_eq!(out.document.canvas.media_type, MediaType::DirectThermal);
    assert_eq!(out.document.canvas.orientation, Orientation::Deg0);
    assert_eq!(out.report.dpi, 203);
    assert_eq!((out.report.width_dots, out.report.height_dots), (40, 30));
    assert!(!out.report.width_inferred);
    assert!(!out.report.height_inferred);
}

#[test]
fn filled_box_becomes_a_filled_shape_box_layer() {
    let out = import("^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ");

    let Layer::ShapeBox(shape) = only_layer(&out.document) else {
        panic!("expected a shape box, got {:?}", out.document.layers);
    };
    assert_eq!(shape.layer_id, "box_1");
    assert_eq!((shape.x_um, shape.y_um), (625, 500));
    assert_eq!((shape.width_um, shape.height_um), (1_250, 750));
    assert!(shape.filled);
    assert_eq!(shape.corner_radius_um, 0);

    assert!(!out.report.incomplete);
    assert_eq!(out.report.native_elements.len(), 1);
    let native = &out.report.native_elements[0];
    assert_eq!(native.kind, ElementKind::Box);
    assert_eq!(native.layer_ids, ["box_1"]);
    assert_eq!(native.offset, 19);
}

#[test]
fn outlined_box_keeps_its_border_thickness() {
    let out = import("^XA^PW40^LL30^FO5,4^GB20,10,2^FS^XZ");

    let Layer::ShapeBox(shape) = only_layer(&out.document) else {
        panic!("expected a shape box, got {:?}", out.document.layers);
    };
    assert!(!shape.filled);
    assert_eq!(shape.stroke_um, 250);
    assert_eq!((shape.width_um, shape.height_um), (2_500, 1_250));
}

#[test]
fn thin_box_becomes_a_line_layer_through_its_center() {
    let out = import("^XA^PW40^LL30^FO4,6^GB30,3,3^FS^XZ");

    let Layer::Line(line) = only_layer(&out.document) else {
        panic!("expected a line, got {:?}", out.document.layers);
    };
    assert_eq!(line.layer_id, "line_1");
    // Dots 4..=33 on rows 6..=8: the center row is 7.
    assert_eq!((line.x1_um, line.y1_um), (500, 875));
    assert_eq!((line.x2_um, line.y2_um), (4_125, 875));
    assert_eq!(line.stroke_um, 375);
    assert_eq!(out.report.native_elements[0].kind, ElementKind::Line);
}

#[test]
fn vertical_line_runs_along_its_center_column() {
    let out = import("^XA^PW40^LL30^FO10,2^GB2,20,2^FS^XZ");

    let Layer::Line(line) = only_layer(&out.document) else {
        panic!("expected a line, got {:?}", out.document.layers);
    };
    // Columns 10..=11, rows 2..=21: the center column is 11.
    assert_eq!((line.x1_um, line.y1_um), (1_375, 250));
    assert_eq!((line.x2_um, line.y2_um), (1_375, 2_625));
    assert_eq!(line.stroke_um, 250);
}

#[test]
fn scalable_text_becomes_a_rich_text_layer_with_a_literal_expression() {
    let out = import("^XA^PW200^LL100^FO10,5^A0N,30,30^FDSay \"hi\" \\o/^FS^XZ");

    let Layer::RichText(text) = only_layer(&out.document) else {
        panic!("expected rich text, got {:?}", out.document.layers);
    };
    assert_eq!(text.layer_id, "text_1");
    assert_eq!((text.x_um, text.y_um), (1_250, 625));
    assert_eq!(text.font_family, "Liberation Sans Narrow");
    assert_eq!(text.font_size_um, 3_750);
    assert_eq!(text.text_expr, r#""Say \"hi\" \\o/""#);
    assert_eq!(text.align, TextAlign::Left);
    assert_eq!(text.auto_shrink_min_um, None);
    assert_eq!(out.report.native_elements[0].kind, ElementKind::Text);
}

#[test]
fn text_whose_first_glyph_hangs_one_dot_left_of_the_origin_stays_native() {
    let zpl = "^XA^PW300^LL80^FO40,10^A0N,34,34^FDjar^FS^XZ";
    let stream = parse_zpl(zpl.as_bytes());
    let reference = interpret(&stream, ThermalHeadProfile::Dpi203).expect("interprets");
    assert!(
        reference.elements[0].bounds.x < 40,
        "the fixture must overhang"
    );

    let out = import(zpl);

    assert!(matches!(only_layer(&out.document), Layer::RichText(_)));
    assert_eq!(out.report.raster_fallbacks.len(), 0);
    let zetik = render_ir(&out, ThermalHeadProfile::Dpi203).expect("renders");
    // The native layer clips the overhanging column; the left edge moves by that one dot.
    assert_eq!(reference.elements[0].bounds.x, 39);
    assert_eq!(zetik.elements[0].bounds.x, 40);
}

#[test]
fn field_block_becomes_one_rich_text_layer_per_line() {
    let out = import("^XA^PW400^LL200^FO20,10^A0N,40,40^FB60,3,6,L,0^FDHH HH^FS^XZ");

    let lines: Vec<(i64, i64)> = out
        .document
        .layers
        .iter()
        .map(|layer| match layer {
            Layer::RichText(text) => (text.x_um, text.y_um),
            other => panic!("expected text, got {other:?}"),
        })
        .collect();
    // 20 dots is 2.5 mm; the second line sits 46 dots (5.75 mm) below the first.
    assert_eq!(lines, [(2_500, 1_250), (2_500, 7_000)]);
    assert_eq!(out.report.raster_fallbacks.len(), 0);
}

#[test]
fn start_c_with_fnc1_becomes_a_gs1_128_layer() {
    let out = import("^XA^PW600^LL120^BY2^FO50,10^BCN,80,N,N,N,N^FD>;>800002012345000000018^FS^XZ");

    let Layer::Barcode1d(barcode) = only_layer(&out.document) else {
        panic!("expected a barcode, got {:?}", out.document.layers);
    };
    assert_eq!(barcode.symbology, Barcode1dSymbology::Gs1128);
    assert_eq!(barcode.data_expr, None);
    let elements: Vec<(&str, &str)> = barcode
        .gs1_elements
        .iter()
        .map(|element| (element.ai.as_str(), element.expr.as_str()))
        .collect();
    assert_eq!(elements, [("00", "\"002012345000000018\"")]);
    // 156 modules of 2 dots plus 10 modules of quiet zone on each side: 352 dots.
    assert_eq!((barcode.x_um, barcode.width_um), (3_750, 44_000));
    assert_eq!(out.report.native_elements[0].kind, ElementKind::Barcode);
}

#[test]
fn code128_becomes_a_barcode_layer_with_its_quiet_zones() {
    let out = import("^XA^PW200^LL60^BY2^FO40,10^BCN,40,N,N,N^FDAb^FS^XZ");

    let Layer::Barcode1d(barcode) = only_layer(&out.document) else {
        panic!("expected a barcode, got {:?}", out.document.layers);
    };
    assert_eq!(barcode.layer_id, "barcode_1");
    assert_eq!(barcode.symbology, Barcode1dSymbology::Code128Raw);
    assert_eq!(barcode.target_module_um, 250);
    assert_eq!(barcode.quiet_zone_modules, 10);
    assert!(!barcode.show_human_readable);
    assert_eq!(barcode.data_expr.as_deref(), Some("\"Ab\""));
    // Start + 2 data + check = 44 modules, stop = 13: 57 modules of 2 dots. The layer adds
    // 10 modules of quiet zone on each side: it starts 20 dots left of the first bar.
    assert_eq!((barcode.x_um, barcode.y_um), (2_500, 1_250));
    assert_eq!((barcode.width_um, barcode.height_um), (19_250, 5_000));
    assert_eq!(out.report.native_elements[0].kind, ElementKind::Barcode);
}

#[test]
fn unknown_command_is_skipped_listed_and_marks_the_label_incomplete() {
    let out = import("^XA^PW40^LL30^FO1,1^GE4,4,1^FS^FO5,4^GB10,6,3^FS^XZ");

    assert!(out.report.incomplete);
    assert_eq!(out.report.skipped_commands.len(), 1);
    let skipped = &out.report.skipped_commands[0];
    assert_eq!(skipped.name, "^GE");
    assert_eq!(skipped.reason, SkipReason::UnknownCommand);
    assert_eq!(skipped.offset, 19);
    assert_eq!(out.document.layers.len(), 1);
}

#[test]
fn print_density_scales_every_micrometer_value() {
    let out = import_at(
        "^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ",
        ThermalHeadProfile::Dpi300,
    );

    assert_eq!(out.report.dpi, 300);
    // 40 dots x 84.667 µm = 3386.68 µm; 5 dots = 423.335 µm; 10 dots = 846.67 µm.
    assert_eq!(out.document.canvas.width_um, 3_387);
    let Layer::ShapeBox(shape) = only_layer(&out.document) else {
        panic!("expected a shape box, got {:?}", out.document.layers);
    };
    assert_eq!(shape.x_um, 424);
    assert_eq!(shape.width_um, 847);
}

#[test]
fn reverse_field_over_blank_media_is_a_plain_black_box() {
    let out = import("^XA^PW40^LL30^FO5,4^FR^GB10,6,3^FS^XZ");

    let Layer::ShapeBox(shape) = only_layer(&out.document) else {
        panic!("expected a shape box, got {:?}", out.document.layers);
    };
    assert_eq!(shape.layer_id, "reverse_1");
    assert!(shape.filled);
    assert_eq!((shape.x_um, shape.width_um), (625, 1_250));
    assert_eq!(out.report.native_elements[0].kind, ElementKind::ReverseArea);
    assert!(!out.report.incomplete);
}

#[test]
fn reverse_field_over_a_box_keeps_only_the_dots_that_stay_black() {
    // Box on columns 0..=19, reverse box on columns 10..=29: columns 10..=19 turn white.
    let out = import("^XA^PW40^LL30^FO0,0^GB20,10,10^FS^FO10,0^FR^GB20,10,10^FS^XZ");

    assert_eq!(out.document.layers.len(), 2, "{:?}", out.document.layers);
    let Layer::ShapeBox(left) = &out.document.layers[0] else {
        panic!("expected a shape box, got {:?}", out.document.layers[0]);
    };
    let Layer::ShapeBox(right) = &out.document.layers[1] else {
        panic!("expected a shape box, got {:?}", out.document.layers[1]);
    };
    assert_eq!(
        (left.x_um, left.width_um, left.height_um),
        (0, 1_250, 1_250)
    );
    assert_eq!(
        (right.x_um, right.width_um, right.height_um),
        (2_500, 1_250, 1_250)
    );
    assert!(left.filled && right.filled);
    assert!(!out.report.incomplete);
}

#[test]
fn element_without_a_native_equivalent_is_a_raster_fallback_not_a_skipped_command() {
    // A reverse box over a barcode, a one-dot barcode module (125 µm, below the 190 µm Code 128
    // minimum), a barcode 5 dots from the edge (its quiet zone needs 20), a clipped box.
    for (zpl, command) in [
        (
            "^XA^PW200^LL100^BY2^FO40,10^BCN,40,N,N,N^FDAb^FS^FO0,0^FR^GB200,100,100^FS^XZ",
            "^GB",
        ),
        ("^XA^PW200^LL60^BY1^FO40,10^BCN,40,N,N,N^FDAb^FS^XZ", "^BC"),
        ("^XA^PW200^LL60^BY2^FO5,10^BCN,40,N,N,N^FDAb^FS^XZ", "^BC"),
        ("^XA^PW40^LL30^FO35,4^GB10,6,3^FS^XZ", "^GB"),
    ] {
        let out = import(zpl);

        assert!(!out.report.incomplete, "{zpl}");
        assert!(out.report.skipped_commands.is_empty(), "{zpl}");
        assert!(out.report.native_elements.is_empty(), "{zpl}");
        let last = out.report.raster_fallbacks.last().expect("one fallback");
        assert_eq!(last.command, command, "{zpl}");
        assert!(
            out.document
                .layers
                .iter()
                .all(|layer| matches!(layer, Layer::MonochromeGraphic(_))),
            "{zpl}"
        );
    }
}

#[test]
fn element_entirely_off_the_label_is_skipped_as_not_native() {
    let out = import("^XA^PW40^LL30^FO45,4^GB10,6,3^FS^XZ");

    assert_eq!(out.document.layers.len(), 0);
    assert!(out.report.incomplete);
    assert_eq!(out.report.raster_fallbacks, []);
    assert_eq!(out.report.skipped_commands[0].reason, SkipReason::NotNative);
}

#[test]
fn missing_label_size_is_inferred_and_flagged() {
    let out = import("^XA^FO5,4^GB10,6,3^FS^XZ");

    assert_eq!((out.report.width_dots, out.report.height_dots), (15, 10));
    assert!(out.report.width_inferred);
    assert!(out.report.height_inferred);
    assert_eq!(out.document.canvas.width_um, 1_875);
}

#[test]
fn layer_ids_count_up_per_kind() {
    let out = import("^XA^PW60^LL40^FO0,0^GB10,6,3^FS^FO20,0^GB10,6,3^FS^FO0,20^GB30,2,2^FS^XZ");

    let ids: Vec<&str> = out
        .report
        .native_elements
        .iter()
        .flat_map(|native| native.layer_ids.iter().map(String::as_str))
        .collect();
    assert_eq!(ids, ["box_1", "box_2", "line_1"]);
}

#[test]
fn imported_document_passes_standard_validation_and_serializes() {
    let out = import(
        "^XA^PW300^LL200^CF0,24^FO10,10^GB280,180,2^FS^FO20,20^FDLOT 42^FS\
         ^BY2^FO40,60^BCN,50,N,N,N^FDAb12^FS^FO10,150^GB280,2,2^FS^XZ",
    );

    assert_eq!(out.document.layers.len(), 4);
    let validation = out.document.validate(ValidationProfile::Standard);
    assert!(validation.is_valid(), "{:?}", validation.diagnostics);
    let json = out
        .document
        .to_canonical_json()
        .expect("document serializes");
    let reread = LabelDocument::from_json(&json).expect("document parses back");
    assert_eq!(reread, out.document);
}

#[test]
fn report_serializes_with_snake_case_reasons() {
    let out = import("^XA^PW40^LL30^FO1,1^GE4,4,1^FS^FO5,4^GB10,6,3^FS^XZ");

    let json = serde_json::to_value(&out.report).expect("report serializes");
    assert_eq!(json["dpi"], 203);
    assert_eq!(json["incomplete"], true);
    assert_eq!(json["skipped_commands"][0]["reason"], "unknown_command");
    assert_eq!(json["native_elements"][0]["kind"], "box");
}

#[test]
fn stream_without_size_or_elements_is_rejected() {
    let result = decompile(&parse_zpl(b"^XA^XZ"), &ImportOptions::new(DOC_ID));

    assert_eq!(result.err(), Some(MigrateError::EmptyLabel));
}

#[test]
fn bx_with_fnc1_becomes_a_gs1_datamatrix_layer() {
    let zpl = "^XA^PW400^LL300^FO40,40^BXN,8,200,,,,_,1^FD_101020123450000181727031410KP7741^FS^XZ";
    let out = import(zpl);

    let Layer::Barcode2d(barcode) = only_layer(&out.document) else {
        panic!("expected a matrix barcode, got {:?}", out.document.layers);
    };
    assert_eq!(barcode.symbology, Barcode2dSymbology::Gs1DataMatrix);
    let elements: Vec<(&str, &str)> = barcode
        .gs1_elements
        .iter()
        .map(|element| (element.ai.as_str(), element.expr.as_str()))
        .collect();
    assert_eq!(
        elements,
        [
            ("01", "\"02012345000018\""),
            ("17", "\"270314\""),
            ("10", "\"KP7741\"")
        ]
    );
    assert_eq!(barcode.target_module_um, 1_000);
    assert_eq!(barcode.quiet_zone_modules, 1);
    // 18 modules of 8 dots plus one module of quiet zone on each side: 160 dots.
    assert_eq!((barcode.x_um, barcode.y_um), (4_000, 4_000));
    assert_eq!((barcode.width_um, barcode.height_um), (20_000, 20_000));
    assert_eq!(out.report.native_elements[0].kind, ElementKind::Matrix);

    let profile = ThermalHeadProfile::Dpi203;
    let legacy = interpret(&parse_zpl(zpl.as_bytes()), profile).expect("interprets");
    let zetik = render_ir(&out, profile).expect("renders");
    assert_eq!(legacy.raster, zetik.raster);
}

#[test]
fn code128_mode_n_with_a_digit_run_becomes_a_subset_b_layer() {
    let zpl = "^XA^PW600^LL120^BY2^FO50,10^BCN,80,N,N,N,N^FDSN000501^FS^XZ";
    let out = import(zpl);

    let Layer::Barcode1d(barcode) = only_layer(&out.document) else {
        panic!("expected a barcode, got {:?}", out.document.layers);
    };
    assert_eq!(barcode.symbology, Barcode1dSymbology::Code128B);
    assert_eq!(barcode.data_expr.as_deref(), Some("\"SN000501\""));
    assert_eq!(out.report.raster_fallbacks.len(), 0);

    // Start B + 8 data + check = 110 modules, stop = 13: 123 modules of 2 dots.
    let reference =
        interpret(&parse_zpl(zpl.as_bytes()), ThermalHeadProfile::Dpi203).expect("interprets");
    assert_eq!(reference.elements[0].bounds.width, 246);
    let zetik = render_ir(&out, ThermalHeadProfile::Dpi203).expect("renders");
    assert!(zetik.raster == reference.raster, "rasters differ");
}

/// Layers of `zpl` as `(is reverse text, layer id)`, in drawing order.
fn text_reversal(zpl: &str) -> Vec<(bool, String)> {
    let out = import(zpl);
    assert!(!out.report.incomplete, "{zpl}");
    assert_eq!(out.report.raster_fallbacks.len(), 0, "{zpl}");
    out.document
        .layers
        .iter()
        .map(|layer| match layer {
            Layer::RichText(text) => (text.reverse, text.layer_id.clone()),
            Layer::ShapeBox(shape) => (false, shape.layer_id.clone()),
            Layer::Line(line) => (false, line.layer_id.clone()),
            other => panic!("unexpected layer {other:?}"),
        })
        .collect()
}

#[test]
fn reverse_text_over_a_box_becomes_a_reverse_text_layer() {
    let layers =
        text_reversal("^XA^PW200^LL100^FO0,0^GB200,60,60^FS^FO10,5^A0N,30,30^FR^FDHI^FS^XZ");

    assert_eq!(layers.len(), 2);
    assert!(!layers[0].0 && layers[1].0, "{layers:?}");
}

#[test]
fn reverse_text_over_blank_media_stays_a_plain_text_layer() {
    let layers = text_reversal("^XA^PW200^LL100^FO10,5^A0N,30,30^FR^FDHI^FS^XZ");

    assert_eq!(layers.len(), 1);
    assert!(!layers[0].0, "{layers:?}");
}

#[test]
fn reverse_box_over_a_lone_text_becomes_the_box_then_the_text_in_reverse() {
    let layers =
        text_reversal("^XA^PW200^LL100^FO10,5^A0N,30,30^FDHI^FS^FO0,0^FR^GB200,100,100^FS^XZ");

    // The box is listed first, so that the text inverts its black dots.
    assert_eq!(layers.len(), 2);
    assert!(!layers[0].0 && layers[1].0, "{layers:?}");
}
