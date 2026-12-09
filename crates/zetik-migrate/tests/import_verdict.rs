//! Single import: the report carries the equivalence verdict; strict mode refuses unknowns.
//!
//! The streams are small enough to check by hand. The expected verdicts follow from the
//! specification: a stream imported completely is equivalent to itself, a stream with an
//! unknown command is incomplete, and two streams that differ by one barcode digit are
//! not equivalent.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_ir::DocumentId;
use zetik_migrate::{
    ElementKind, Equivalence, Import, ImportOptions, LayerRule, MigrateError, Tolerances, compare,
    decompile, import, interpret, parse_tspl, parse_zpl, render_ir,
};
use zetik_render::ThermalHeadProfile;

const DOC_ID: DocumentId = DocumentId::from_bytes([5; 16]);

const BOX: &str = "^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ";
/// A frame, a text, a barcode and a reverse field over part of a filled bar.
const FULL_LABEL: &str = "^XA^PW600^LL200\
^FO2,2^GB590,190,2^FS\
^FO10,10^A0N,30,30^FDHI^FS\
^BY2^FO60,60^BCN,40,N,N,N^FDAb12^FS\
^FO400,20^GB60,30,30^FS\
^FO430,10^FR^GB60,50,50^FS\
^XZ";
const BARCODE: &str = "^XA^PW600^LL60^BY2^FO60,10^BCN,40,N,N,N^FDAb12^FS^XZ";
const BARCODE_OTHER_DIGIT: &str = "^XA^PW600^LL60^BY2^FO60,10^BCN,40,N,N,N^FDAb13^FS^XZ";
/// `^XX` sits at byte 33 and `^YY` after it; neither is in the support matrix.
const TWO_UNKNOWN: &str = "^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XX1^YY2^XZ";
const TSPL_BAR: &str = "SIZE 50 mm,30 mm\nCLS\nBAR 5,4,10,6\nPRINT 1\n";
/// `QRCODE` is outside the TSPL support matrix.
const TSPL_BAR_AND_UNKNOWN: &str =
    "SIZE 50 mm,30 mm\nCLS\nBAR 5,4,10,6\nQRCODE 10,10,M,4,A,0,\"demo\"\nPRINT 1\n";

fn run(zpl: &str) -> Import {
    import(&parse_zpl(zpl.as_bytes()), &ImportOptions::new(DOC_ID)).expect("stream imports")
}

#[test]
fn report_of_a_fully_imported_box_carries_an_equivalent_verdict() {
    let report = run(BOX).report;
    let verdict = report.verdict.expect("import fills the verdict");
    assert_eq!(verdict.outcome, Equivalence::Equivalent);
    assert_eq!(verdict.tolerances, Tolerances::default());
    assert!(verdict.label_size_matches);
    assert_eq!(verdict.layers.len(), 1);
    let layer = &verdict.layers[0];
    assert_eq!(layer.kind, ElementKind::Box);
    assert_eq!(layer.rule, LayerRule::Dots);
    // `^GB` is the fourth command: "^XA" + "^PW40" + "^LL30" + "^FO5,4" = 19 bytes.
    assert_eq!(layer.offset, 19);
    assert_eq!(layer.layer_ids, report.native_elements[0].layer_ids);
    assert_eq!(layer.layer_ids.len(), 1);
    assert!(layer.passed);
}

#[test]
fn every_layer_of_a_mixed_label_is_judged_by_the_rule_of_its_kind() {
    let verdict = run(FULL_LABEL).report.verdict.expect("verdict");
    let judged: Vec<_> = verdict
        .layers
        .iter()
        .map(|layer| (layer.kind, layer.rule, layer.passed))
        .collect();
    assert_eq!(
        judged,
        [
            (ElementKind::Box, LayerRule::Dots, true),
            (ElementKind::Text, LayerRule::TextBox, true),
            (ElementKind::Barcode, LayerRule::BarcodeData, true),
            // A `^GB` as thick as it is high is a line.
            (ElementKind::Line, LayerRule::Dots, true),
            (ElementKind::ReverseArea, LayerRule::Dots, true),
        ],
        "{:#?}",
        verdict.layers
    );
    assert_eq!(verdict.outcome, Equivalence::Equivalent);
}

#[test]
fn label_with_an_unknown_command_is_incomplete_and_never_equivalent() {
    let report = run("^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XX1^XZ").report;
    let verdict = report.verdict.expect("verdict");
    assert_eq!(verdict.outcome, Equivalence::Incomplete);
    // The box itself is drawn identically on both sides: the outcome comes from the
    // unknown command alone.
    assert!(verdict.layers.iter().all(|layer| layer.passed));
    assert!(report.incomplete);
}

#[test]
fn changed_barcode_digit_between_stream_and_ir_is_not_equivalent() {
    let profile = ThermalHeadProfile::Dpi203;
    let reference = interpret(&parse_zpl(BARCODE.as_bytes()), profile).expect("interprets");
    for (ir_source, expected) in [
        (BARCODE, Equivalence::Equivalent),
        (BARCODE_OTHER_DIGIT, Equivalence::NotEquivalent),
    ] {
        let imported = decompile(
            &parse_zpl(ir_source.as_bytes()),
            &ImportOptions::new(DOC_ID),
        )
        .expect("decompiles");
        let zetik = render_ir(&imported, profile).expect("IR renders");
        let verdict = compare(&reference.side(), &zetik.side(), &Tolerances::default());
        assert_eq!(verdict.outcome, expected);
        assert_eq!(verdict.layers.len(), 1);
        assert_eq!(verdict.layers[0].rule, LayerRule::BarcodeData);
    }
}

#[test]
fn strict_mode_fails_on_the_first_unknown_command() {
    let stream = parse_zpl(TWO_UNKNOWN.as_bytes());
    let strict = ImportOptions::new(DOC_ID).with_strict(true);
    let expected = MigrateError::UnknownCommand {
        name: "^XX".to_owned(),
        offset: 33,
        line: 1,
    };
    assert_eq!(import(&stream, &strict), Err(expected.clone()));
    assert_eq!(decompile(&stream, &strict), Err(expected));
}

#[test]
fn tspl_stream_gets_a_verdict_like_a_zpl_stream() {
    let options = ImportOptions::new(DOC_ID);
    let complete = import(&parse_tspl(TSPL_BAR.as_bytes()), &options).expect("stream imports");
    let verdict = complete.report.verdict.expect("import fills the verdict");
    assert_eq!(verdict.outcome, Equivalence::Equivalent);
    assert_eq!(verdict.layers.len(), 1);
    assert_eq!(verdict.layers[0].rule, LayerRule::Dots);
    assert!(verdict.layers[0].passed);

    let partial =
        import(&parse_tspl(TSPL_BAR_AND_UNKNOWN.as_bytes()), &options).expect("stream imports");
    assert_eq!(
        partial.report.verdict.expect("verdict").outcome,
        Equivalence::Incomplete
    );
}

#[test]
fn embedded_graphic_is_resolved_from_the_import_assets_and_judged_by_dots() {
    // 6 bytes, 2 per row: rows FF00, FF00, 0FF0 at (8,4).
    let report = run("^XA^PW40^LL30^FO8,4^GFA,6,6,2,FF00FF000FF0^FS^XZ").report;
    assert_eq!(report.embedded_images.len(), 1);
    let verdict = report.verdict.expect("verdict");
    assert_eq!(verdict.outcome, Equivalence::Equivalent, "{verdict:#?}");
    assert_eq!(verdict.layers.len(), 1);
    let layer = &verdict.layers[0];
    assert_eq!(
        (layer.kind, layer.rule, layer.passed),
        (ElementKind::Graphic, LayerRule::Dots, true)
    );
    assert_eq!(
        layer.layer_ids,
        [report.embedded_images[0].layer_id.clone()]
    );
}

#[test]
fn raster_fallback_of_a_shape_is_a_layer_judged_by_dots() {
    // The box runs past the right edge of the label, which no native layer expresses.
    let report = run("^XA^PW40^LL30^FO35,4^GB10,6,3^FS^XZ").report;
    assert_eq!(report.raster_fallbacks.len(), 1);
    assert_eq!(report.native_elements.len(), 0);
    let verdict = report.verdict.expect("verdict");
    assert_eq!(verdict.outcome, Equivalence::Equivalent, "{verdict:#?}");
    assert_eq!(verdict.layers.len(), 1);
    let layer = &verdict.layers[0];
    assert_eq!(
        (layer.kind, layer.rule, layer.passed),
        (ElementKind::Box, LayerRule::Dots, true)
    );
    assert_eq!(layer.offset, report.raster_fallbacks[0].offset);
    assert_eq!(
        layer.layer_ids,
        [report.raster_fallbacks[0].layer_id.clone()]
    );
}

#[test]
fn raster_fallback_of_a_barcode_is_judged_by_dots_next_to_a_native_box() {
    let report = run("^XA^PW200^LL60^FO2,2^GB10,6,3^FS^BY1^FO40,10^BCN,40,N,N,N^FDAb^FS^XZ").report;
    assert_eq!(report.native_elements.len(), 1);
    assert_eq!(report.raster_fallbacks.len(), 1);
    assert_eq!(report.raster_fallbacks[0].kind, ElementKind::Barcode);
    let verdict = report.verdict.expect("verdict");
    assert_eq!(verdict.outcome, Equivalence::Equivalent, "{verdict:#?}");
    let judged: Vec<_> = verdict
        .layers
        .iter()
        .map(|layer| (layer.kind, layer.rule, layer.passed))
        .collect();
    assert_eq!(
        judged,
        [
            (ElementKind::Box, LayerRule::Dots, true),
            (ElementKind::Barcode, LayerRule::Dots, true),
        ]
    );
}

#[test]
fn field_number_variable_is_rendered_with_the_data_of_the_stream() {
    let report = run("^XA^PW400^LL100^FO20,10^A0N,30,30^FN1^FDJohn^FS^XZ").report;
    assert_eq!(report.variables.len(), 1);
    let verdict = report.verdict.expect("verdict");
    assert_eq!(verdict.outcome, Equivalence::Equivalent, "{verdict:#?}");
    assert_eq!(verdict.layers.len(), 1);
    assert_eq!(verdict.layers[0].rule, LayerRule::TextBox);
}

#[test]
fn counter_is_rendered_with_its_start_value() {
    let report = run("^XA^PW400^LL100^FO20,10^A0N,30,30^SN0042,5,Y^FS^XZ").report;
    assert_eq!(report.variables.len(), 1);
    let verdict = report.verdict.expect("verdict");
    assert_eq!(verdict.outcome, Equivalence::Equivalent, "{verdict:#?}");
    assert_eq!(verdict.layers.len(), 1);
    assert!(verdict.layers[0].passed);
}

#[test]
fn tspl_bitmap_is_imported_as_an_embedded_image_with_an_equivalent_verdict() {
    // One byte per row, two rows, a zero bit is a black dot: 0x7F and 0xFE leave one
    // black dot per row.
    let mut source = b"SIZE 50 mm,30 mm\nCLS\nBITMAP 8,4,1,2,0,".to_vec();
    source.extend_from_slice(&[0x7F, 0xFE]);
    source.extend_from_slice(b"\nPRINT 1\n");
    let imported =
        import(&parse_tspl(&source), &ImportOptions::new(DOC_ID)).expect("stream imports");
    let report = imported.report;
    assert!(!report.incomplete);
    assert_eq!(report.embedded_images.len(), 1);
    assert_eq!(report.embedded_images[0].command, "BITMAP");
    assert!(
        imported
            .assets
            .contains_key(&report.embedded_images[0].asset_ref)
    );
    let verdict = report.verdict.expect("verdict");
    assert_eq!(verdict.outcome, Equivalence::Equivalent, "{verdict:#?}");
    assert_eq!(verdict.layers.len(), 1);
    assert_eq!(
        (verdict.layers[0].kind, verdict.layers[0].rule),
        (ElementKind::Graphic, LayerRule::Dots)
    );
}

#[test]
fn strict_mode_fails_on_an_unknown_tspl_command() {
    let stream = parse_tspl(TSPL_BAR_AND_UNKNOWN.as_bytes());
    let strict = ImportOptions::new(DOC_ID).with_strict(true);
    // "SIZE 50 mm,30 mm\n" + "CLS\n" + "BAR 5,4,10,6\n" = 34 bytes before `QRCODE`.
    let expected = MigrateError::UnknownCommand {
        name: "QRCODE".to_owned(),
        offset: 34,
        line: 4,
    };
    assert_eq!(import(&stream, &strict), Err(expected));
}

#[test]
fn strict_mode_accepts_a_stream_without_unknown_commands() {
    let strict = ImportOptions::new(DOC_ID).with_strict(true);
    let imported = import(&parse_zpl(BOX.as_bytes()), &strict).expect("stream imports");
    assert_eq!(
        imported.report.verdict.expect("verdict").outcome,
        Equivalence::Equivalent
    );
}

#[test]
fn lenient_mode_is_the_default_and_reports_unknown_commands() {
    let report = run(TWO_UNKNOWN).report;
    let names: Vec<_> = report
        .skipped_commands
        .iter()
        .map(|skipped| skipped.name.as_str())
        .collect();
    assert_eq!(names, ["^XX", "^YY"]);
}

#[test]
fn tolerances_of_the_options_are_the_ones_the_verdict_was_judged_with() {
    let tolerances = Tolerances {
        shape_dots: 0,
        text_dots: 5,
    };
    let options = ImportOptions::new(DOC_ID).with_tolerances(tolerances);
    let imported = import(&parse_zpl(BOX.as_bytes()), &options).expect("stream imports");
    assert_eq!(
        imported.report.verdict.expect("verdict").tolerances,
        tolerances
    );
}

#[test]
fn decompile_alone_leaves_the_verdict_out() {
    let imported =
        decompile(&parse_zpl(BOX.as_bytes()), &ImportOptions::new(DOC_ID)).expect("decompiles");
    assert_eq!(imported.report.verdict, None);
}

#[test]
fn report_json_carries_the_verdict_and_the_result_per_layer() {
    let json = serde_json::to_value(run(BOX).report).expect("report serializes");
    assert_eq!(json["verdict"]["outcome"], "equivalent");
    assert_eq!(json["verdict"]["layers"][0]["kind"], "box");
    assert_eq!(json["verdict"]["layers"][0]["passed"], true);
    assert_eq!(json["verdict"]["layers"][0]["layer_ids"][0], "box_1");

    let json = serde_json::to_value(run(TWO_UNKNOWN).report).expect("report serializes");
    assert_eq!(json["verdict"]["outcome"], "incomplete");
}

#[test]
fn report_written_before_the_verdict_existed_still_reads() {
    let mut json = serde_json::to_value(run(BOX).report).expect("report serializes");
    json.as_object_mut().expect("object").remove("verdict");
    let report: zetik_migrate::ImportReport = serde_json::from_value(json).expect("report reads");
    assert_eq!(report.verdict, None);
}
