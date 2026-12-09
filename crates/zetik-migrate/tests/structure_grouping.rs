//! Structure grouping: parsed streams in, groups by label structure and variables out.
//!
//! The streams are small enough to check by hand. Two streams share a label structure
//! when they hold the same commands with the same parameters and differ only by field
//! data.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_ir::{DocumentId, VariableSpec};
use zetik_migrate::{
    Equivalence, FieldRole, ImportOptions, LegacyStream, VariableKind, group_by_structure,
    import_batch, parse_tspl, parse_zpl,
};

/// A title that never changes, a name and a barcode.
fn carton(name: &str, code: &str) -> LegacyStream {
    let zpl = format!(
        "^XA^PW600^LL200\
^FO10,10^A0N,30,30^FDCARTON^FS\
^FO10,50^A0N,30,30^FD{name}^FS\
^BY2^FO60,100^BCN,40,N,N,N^FD{code}^FS\
^XZ"
    );
    parse_zpl(zpl.as_bytes())
}

fn options() -> ImportOptions {
    ImportOptions::new(DocumentId::from_bytes([9; 16]))
}

/// Document identifiers `[1; 16]`, `[2; 16]`, and so on, in the order they are asked for.
fn ids() -> impl FnMut() -> DocumentId {
    let mut next = 0_u8;
    move || {
        next += 1;
        DocumentId::from_bytes([next; 16])
    }
}

#[test]
fn same_structure_with_different_data_is_one_group_with_the_changing_fields_marked() {
    let streams = [carton("John", "Ab12"), carton("Mary", "Ab12")];

    let groups = group_by_structure(&streams);

    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].streams, [0, 1]);
    let fields: Vec<(u32, &str, bool, &str)> = groups[0]
        .fields
        .iter()
        .map(|f| (f.index, f.command.as_str(), f.varying, f.sample.as_str()))
        .collect();
    assert_eq!(
        fields,
        [
            (1, "^FD", false, "CARTON"),
            (2, "^FD", true, "John"),
            (3, "^FD", false, "Ab12"),
        ]
    );
}

#[test]
fn a_different_command_parameter_gives_two_groups() {
    // The second stream moves the name field by one dot.
    let moved = parse_zpl(
        b"^XA^PW600^LL200\
^FO10,10^A0N,30,30^FDCARTON^FS\
^FO11,50^A0N,30,30^FDJohn^FS\
^BY2^FO60,100^BCN,40,N,N,N^FDAb12^FS\
^XZ",
    );
    let streams = [carton("John", "Ab12"), moved, carton("Mary", "Ab12")];

    let groups = group_by_structure(&streams);

    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].streams, [0, 2]);
    assert_eq!(groups[1].streams, [1]);
    assert!(groups[1].fields.iter().all(|field| !field.varying));
}

#[test]
fn tspl_streams_group_on_everything_but_the_quoted_content() {
    let label = |text: &str, x: u32| {
        parse_tspl(
            format!(
                "SIZE 50 mm,30 mm\nCLS\nTEXT {x},10,\"0\",0,10,10,\"{text}\"\n\
BARCODE 20,60,\"128\",40,0,0,2,2,\"Ab12\"\nPRINT 1\n"
            )
            .as_bytes(),
        )
    };
    let streams = [label("John", 20), label("Mary", 20), label("John", 21)];

    let groups = group_by_structure(&streams);

    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].streams, [0, 1]);
    assert_eq!(groups[1].streams, [2]);
    let fields: Vec<(&str, bool, &str)> = groups[0]
        .fields
        .iter()
        .map(|f| (f.command.as_str(), f.varying, f.sample.as_str()))
        .collect();
    assert_eq!(fields, [("TEXT", true, "John"), ("BARCODE", false, "Ab12")]);
}

#[test]
fn a_zpl_stream_and_a_tspl_stream_never_share_a_group() {
    let streams = [
        parse_zpl(b"^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ"),
        parse_tspl(b"SIZE 50 mm,30 mm\nCLS\nBAR 5,4,10,6\nPRINT 1\n"),
    ];

    assert_eq!(group_by_structure(&streams).len(), 2);
}

#[test]
fn a_batch_gives_one_template_per_structure_with_the_changing_fields_as_variables() {
    let other = parse_zpl(b"^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ");
    let streams = [carton("John", "Ab12"), other, carton("Mary", "Cd34")];

    let batch = import_batch(&streams, &options(), ids());

    assert!(batch.failures.is_empty());
    assert_eq!(batch.groups.len(), 2);
    let cartons = &batch.groups[0];
    assert_eq!(
        cartons.template.document.id,
        DocumentId::from_bytes([1; 16])
    );
    assert_eq!(
        batch.groups[1].template.document.id,
        DocumentId::from_bytes([2; 16])
    );
    let string = VariableSpec::String {
        regex: None,
        max_length: None,
    };
    let declared: Vec<(&str, &VariableSpec)> = cartons
        .template
        .document
        .variables
        .iter()
        .map(|(name, spec)| (name.as_str(), spec))
        .collect();
    assert_eq!(declared, [("field_2", &string), ("field_3", &string)]);
    let reported: Vec<(&str, VariableKind, &str, Option<&str>)> = cartons
        .template
        .report
        .variables
        .iter()
        .map(|v| {
            (
                v.name.as_str(),
                v.kind,
                v.command.as_str(),
                v.sample.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        reported,
        [
            ("field_2", VariableKind::String, "^FD", Some("John")),
            ("field_3", VariableKind::String, "^BC", Some("Ab12")),
        ]
    );
    assert!(batch.groups[1].template.document.variables.is_empty());
}

#[test]
fn the_group_report_names_static_fields_and_says_kinds_are_not_inferred() {
    let streams = [carton("John", "Ab12"), carton("Mary", "Ab12")];

    let batch = import_batch(&streams, &options(), ids());

    let report = &batch.groups[0].report;
    let roles: Vec<(u32, FieldRole, Option<&str>)> = report
        .fields
        .iter()
        .map(|f| (f.index, f.role, f.variable.as_deref()))
        .collect();
    assert_eq!(
        roles,
        [
            (1, FieldRole::Static, None),
            (2, FieldRole::Variable, Some("field_2")),
            (3, FieldRole::Static, None),
        ]
    );
    assert!(!report.variable_kinds_inferred);
    assert!(
        report
            .notes
            .iter()
            .any(|note| note.contains("Fields 1, 3 never changed") && note.contains("static")),
        "{:?}",
        report.notes
    );
    assert!(
        report
            .notes
            .iter()
            .any(|note| note.contains("kinds are not inferred")),
        "{:?}",
        report.notes
    );
    let json = serde_json::to_value(report).expect("report serializes");
    assert_eq!(json["variable_kinds_inferred"], false);
    assert_eq!(json["fields"][0]["role"], "static");
    assert_eq!(json["fields"][1]["role"], "variable");
}

#[test]
fn each_stream_of_a_group_gets_its_own_report_with_a_verdict_against_the_template() {
    let streams = [carton("John", "Ab12"), carton("Mary", "Cd34")];

    let batch = import_batch(&streams, &options(), ids());

    let reports = &batch.groups[0].report.streams;
    assert_eq!(reports.len(), 2);
    for (index, sample) in [(0, "John"), (1, "Mary")] {
        let stream = &reports[index];
        assert_eq!(stream.stream, index);
        assert!(stream.matches_template);
        assert_eq!(stream.report.variables[0].sample.as_deref(), Some(sample));
        assert_eq!(
            stream
                .report
                .verdict
                .as_ref()
                .map(|verdict| verdict.outcome),
            Some(Equivalence::Equivalent),
            "stream {index}"
        );
    }
}

#[test]
fn a_stream_that_cannot_be_imported_is_reported_without_stopping_the_batch() {
    let unknown = parse_zpl(b"^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XX1^XZ");
    let streams = [unknown, parse_zpl(b"^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ")];

    let batch = import_batch(&streams, &options().with_strict(true), ids());

    assert_eq!(batch.groups.len(), 1);
    assert_eq!(batch.groups[0].report.streams[0].stream, 1);
    assert_eq!(batch.failures.len(), 1);
    assert_eq!(batch.failures[0].stream, 0);
    assert!(
        batch.failures[0].error.contains("^XX"),
        "{}",
        batch.failures[0].error
    );
}

#[test]
fn an_explicit_field_number_keeps_its_own_variable() {
    let label = |name: &str| {
        parse_zpl(format!("^XA^PW400^LL100^FO20,10^A0N,30,30^FN1^FD{name}^FS^XZ").as_bytes())
    };
    let streams = [label("John"), label("Mary")];

    let batch = import_batch(&streams, &options(), ids());

    let group = &batch.groups[0];
    let names: Vec<&str> = group
        .template
        .document
        .variables
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(names, ["fn_1"]);
    assert_eq!(group.report.fields[0].role, FieldRole::Variable);
    assert_eq!(group.report.fields[0].variable.as_deref(), Some("fn_1"));
}
