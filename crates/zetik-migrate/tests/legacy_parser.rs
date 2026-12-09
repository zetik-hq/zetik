//! Legacy ZPL parser: bytes in, positioned commands and support levels out.

// Rust guideline compliant 2026-10-09

use zetik_migrate::{SupportLevel, parse_zpl, support_level};

#[test]
fn commands_carry_name_parameters_and_byte_position() {
    let stream = parse_zpl(b"^XA\r\n^FO50,60^GB100,20,20^FS\n^XZ");

    let seen: Vec<(&str, &str, usize, u32)> = stream
        .commands
        .iter()
        .map(|c| (c.name.as_str(), c.params.as_str(), c.offset, c.line))
        .collect();
    assert_eq!(
        seen,
        vec![
            ("^XA", "", 0, 1),
            ("^FO", "50,60", 5, 2),
            ("^GB", "100,20,20", 13, 2),
            ("^FS", "", 25, 2),
            ("^XZ", "", 29, 3),
        ]
    );
}

#[test]
fn font_command_keeps_its_designator_in_the_parameters() {
    let stream = parse_zpl(b"^A0N,30,30^FDHello, World^FS");

    assert_eq!(stream.commands[0].name, "^A");
    assert_eq!(stream.commands[0].params, "0N,30,30");
    assert_eq!(stream.commands[1].name, "^FD");
    assert_eq!(stream.commands[1].params, "Hello, World");
}

#[test]
fn field_data_keeps_inner_spaces_and_drops_line_breaks() {
    let stream = parse_zpl(b"^FD two  words \r\n^FS");

    assert_eq!(stream.commands[0].params, " two  words ");
}

#[test]
fn lower_case_and_tilde_commands_are_normalized() {
    let stream = parse_zpl(b"^xa~hs^xz");

    let names: Vec<&str> = stream.commands.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["^XA", "~HS", "^XZ"]);
}

#[test]
fn command_outside_the_support_matrix_is_marked_unsupported() {
    let stream = parse_zpl(b"^XA^FO10,10^BQN,2,4^FDQA,x^FS^XZ");

    let unsupported: Vec<(&str, usize)> = stream
        .unsupported()
        .map(|c| (c.name.as_str(), c.offset))
        .collect();
    assert_eq!(unsupported, vec![("^BQ", 11)]);
    let fo = stream.commands.get(1).expect("field origin command");
    assert_eq!(fo.support, SupportLevel::Native);
}

#[test]
fn support_matrix_separates_native_ignored_and_unknown_commands() {
    assert_eq!(support_level("^GB"), SupportLevel::Native);
    assert_eq!(support_level("^BC"), SupportLevel::Native);
    assert_eq!(support_level("^PQ"), SupportLevel::Ignored);
    assert_eq!(support_level("^GF"), SupportLevel::Unsupported);
    assert_eq!(support_level("~HS"), SupportLevel::Unsupported);
}

#[test]
fn bytes_without_any_command_yield_an_empty_stream() {
    assert_eq!(parse_zpl(b"plain text, no caret").commands.len(), 0);
    assert_eq!(parse_zpl(b"").commands.len(), 0);
}
