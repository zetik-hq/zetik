//! A stream that prints several labels is split into one stream per printed label.
//!
//! The expected streams follow from the printer languages: ZPL II prints a label at each
//! `^XZ` and keeps `^PW`, `^LL`, `^LH`, `^CF`, `^BY` and downloaded graphics between
//! formats; TSPL prints the image buffer at each `PRINT` and keeps it until `CLS`.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_ir::DocumentId;
use zetik_migrate::{
    Equivalence, ImportOptions, LegacyStream, import, parse_tspl, parse_zpl, split_labels,
};

const DOC_ID: DocumentId = DocumentId::from_bytes([7; 16]);

fn names(stream: &LegacyStream) -> Vec<&str> {
    stream.commands.iter().map(|c| c.name.as_str()).collect()
}

fn outcome(stream: &LegacyStream) -> Equivalence {
    import(stream, &ImportOptions::new(DOC_ID))
        .expect("label imports")
        .report
        .verdict
        .expect("import fills the verdict")
        .outcome
}

#[test]
fn zpl_stream_with_two_formats_splits_into_two_labels_that_each_import() {
    let stream = parse_zpl(b"^XA^FO20,20^GB100,4,4^FS^XZ^XA^FO20,40^GB50,4,4^FS^XZ");
    let labels: Vec<LegacyStream> = split_labels(&stream).collect();

    assert_eq!(labels.len(), 2);
    assert_eq!(names(&labels[0]), ["^XA", "^FO", "^GB", "^FS", "^XZ"]);
    assert_eq!(names(&labels[1]), ["^XA", "^FO", "^GB", "^FS", "^XZ"]);
    // The second format starts at byte 27 of the source and keeps its offsets.
    assert_eq!(labels[1].commands[0].offset, 27);
    for label in &labels {
        let imported = import(label, &ImportOptions::new(DOC_ID)).expect("label imports");
        assert_eq!(imported.report.skipped_commands, []);
        assert_eq!(outcome(label), Equivalence::Equivalent);
    }
}

#[test]
fn zpl_printer_state_set_by_one_format_reaches_the_next_one() {
    let stream = parse_zpl(
        b"~DGR:LOGO.GRF,2,1,FFFF\
^XA^PW400^LL240^LH10,10^BY3,2,80^CF0,30^FO5,5^GB10,6,6^FS^XZ\
^XA^FO5,5^XGR:LOGO.GRF,1,1^FS^XZ",
    );
    let labels: Vec<LegacyStream> = split_labels(&stream).collect();

    assert_eq!(labels.len(), 2);
    assert_eq!(
        names(&labels[1]),
        [
            "~DG", "^PW", "^LL", "^LH", "^BY", "^CF", "^XA", "^FO", "^XG", "^FS", "^XZ"
        ],
        "state commands are carried in source order, ahead of the format"
    );
    let second = import(&labels[1], &ImportOptions::new(DOC_ID)).expect("label imports");
    assert_eq!(second.report.skipped_commands, []);
    assert_eq!(
        (second.report.width_dots, second.report.height_dots),
        (400, 240),
        "the label size of the first format still applies"
    );
}

#[test]
fn zpl_state_command_repeated_by_every_format_is_carried_once() {
    let stream = parse_zpl(
        b"^XA^PW400^FO5,5^GB10,6,6^FS^XZ^XA^PW400^FO5,5^GB10,6,6^FS^XZ^XA^FO5,5^GB10,6,6^FS^XZ",
    );
    let labels: Vec<LegacyStream> = split_labels(&stream).collect();

    assert_eq!(labels.len(), 3);
    assert_eq!(
        names(&labels[2]),
        ["^PW", "^XA", "^FO", "^GB", "^FS", "^XZ"]
    );
}

#[test]
fn zpl_stream_without_a_format_end_is_one_label() {
    let stream = parse_zpl(b"^XA^FO20,20^GB100,4,4^FS");
    let labels: Vec<LegacyStream> = split_labels(&stream).collect();

    assert_eq!(labels, [stream]);
}

#[test]
fn zpl_commands_left_after_the_last_format_are_a_label_of_their_own() {
    let stream = parse_zpl(b"^XA^FO20,20^GB100,4,4^FS^XZ^XA^ZZ1^FO20,20^GB100,4,4^FS");
    let labels: Vec<LegacyStream> = split_labels(&stream).collect();

    assert_eq!(labels.len(), 2);
    assert_eq!(names(&labels[1]), ["^XA", "^ZZ", "^FO", "^GB", "^FS"]);
    assert_eq!(outcome(&labels[1]), Equivalence::Incomplete);
}

#[test]
fn tspl_stream_with_two_prints_splits_into_two_labels_that_each_import() {
    let stream =
        parse_tspl(b"SIZE 50 mm,30 mm\nCLS\nBAR 5,4,10,6\nPRINT 1\nCLS\nBAR 20,4,10,6\nPRINT 1\n");
    let labels: Vec<LegacyStream> = split_labels(&stream).collect();

    assert_eq!(labels.len(), 2);
    assert_eq!(names(&labels[0]), ["SIZE", "CLS", "BAR", "PRINT"]);
    assert_eq!(
        names(&labels[1]),
        ["SIZE", "CLS", "BAR", "PRINT"],
        "the label size is carried; the buffer cleared by CLS is not"
    );
    assert!(labels[1].commands[2].params.starts_with("20,"));
    for label in &labels {
        let imported = import(label, &ImportOptions::new(DOC_ID)).expect("label imports");
        assert_eq!(imported.report.skipped_commands, []);
        assert_eq!(outcome(label), Equivalence::Equivalent);
    }
}

#[test]
fn tspl_image_buffer_is_kept_between_prints_until_it_is_cleared() {
    let stream =
        parse_tspl(b"SIZE 50 mm,30 mm\nCLS\nBAR 5,4,10,6\nPRINT 1\nBAR 20,4,10,6\nPRINT 1\n");
    let labels: Vec<LegacyStream> = split_labels(&stream).collect();

    assert_eq!(labels.len(), 2);
    assert_eq!(
        names(&labels[1]),
        ["SIZE", "CLS", "BAR", "BAR", "PRINT"],
        "without CLS the second label still shows the first bar"
    );
}

#[test]
fn stream_without_commands_has_no_label() {
    assert_eq!(split_labels(&parse_zpl(b"")).count(), 0);
    assert_eq!(split_labels(&parse_tspl(b"")).count(), 0);
}
