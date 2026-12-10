//! Legacy TSPL parser and language detection: bytes in, positioned commands out.

// Rust guideline compliant 2026-10-09

use zetik_ir::DocumentId;
use zetik_migrate::{
    ImportOptions, LegacyLanguage, SupportLevel, decompile, detect_language, parse_legacy,
    parse_tspl, parse_zpl, tspl_support_level,
};

#[test]
fn commands_carry_name_parameters_and_byte_position() {
    let stream = parse_tspl(b"SIZE 50 mm,30 mm\r\nCLS\r\n  bar 5,4,10,6\nPRINT 1,1\r\n");

    assert_eq!(stream.language, LegacyLanguage::Tspl);
    let seen: Vec<(&str, &str, usize, u32)> = stream
        .commands
        .iter()
        .map(|c| (c.name.as_str(), c.params.as_str(), c.offset, c.line))
        .collect();
    assert_eq!(
        seen,
        vec![
            ("SIZE", "50 mm,30 mm", 0, 1),
            ("CLS", "", 18, 2),
            ("BAR", "5,4,10,6", 25, 3),
            ("PRINT", "1,1", 38, 4),
        ]
    );
}

#[test]
fn quoted_text_keeps_its_case_and_inner_spaces() {
    let stream = parse_tspl(b"TEXT 10,20,\"0\",0,12,12,\"Lot  42 / ok\"\n");

    assert_eq!(stream.commands[0].name, "TEXT");
    assert_eq!(
        stream.commands[0].params,
        "10,20,\"0\",0,12,12,\"Lot  42 / ok\""
    );
}

#[test]
fn download_payload_is_kept_as_hexadecimal_digits_and_never_read_as_commands() {
    // Twelve payload bytes that hold a line feed and the drawing command `BAR`.
    let mut bytes = b"DOWNLOAD F,\"LOGO.BMP\",12,".to_vec();
    bytes.extend_from_slice(b"\nBAR 1,1,9,9");
    bytes.extend_from_slice(b"\r\nCLS\nPRINT 1\n");

    let stream = parse_tspl(&bytes);

    let seen: Vec<(&str, &str, SupportLevel)> = stream
        .commands
        .iter()
        .map(|c| (c.name.as_str(), c.params.as_str(), c.support))
        .collect();
    assert_eq!(
        seen,
        vec![
            (
                "DOWNLOAD",
                "F,\"LOGO.BMP\",12,0A42415220312C312C392C39",
                SupportLevel::Native
            ),
            ("CLS", "", SupportLevel::Native),
            ("PRINT", "1", SupportLevel::Native),
        ]
    );
    assert_eq!(stream.commands[1].offset, 39);
    assert_eq!(stream.commands[1].line, 3);
}

#[test]
fn download_without_a_declared_size_is_one_line() {
    let stream = parse_tspl(b"DOWNLOAD \"AUTO.BAS\"\nCLS\n");

    let names: Vec<&str> = stream.commands.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["DOWNLOAD", "CLS"]);
    assert_eq!(stream.commands[0].params, "\"AUTO.BAS\"");
}

#[test]
fn bitmap_payload_is_skipped_even_when_it_looks_like_commands() {
    // Two rows of three bytes; the payload holds a line feed and the word `CLS`.
    let mut bytes = b"CLS\nBITMAP 8,16,3,2,0,".to_vec();
    bytes.extend_from_slice(b"\nCL\x00S\n");
    bytes.extend_from_slice(b"\r\nBAR 1,2,3,4\n");

    let stream = parse_tspl(&bytes);

    let names: Vec<&str> = stream.commands.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, vec!["CLS", "BITMAP", "BAR"]);
    // The payload follows the parameters as upper-case hexadecimal.
    assert_eq!(stream.commands[1].params, "8,16,3,2,0,0A434C00530A");
    assert_eq!(stream.commands[1].offset, 4);
    assert_eq!(stream.commands[2].offset, 30);
}

#[test]
fn bitmap_with_a_truncated_payload_ends_the_stream() {
    let stream = parse_tspl(b"BITMAP 0,0,4,4,0,\x01\x02\x03");

    assert_eq!(stream.commands.len(), 1);
    // The three bytes the stream still holds are kept; the decoder refuses the short
    // payload, so the command is reported instead of drawn.
    assert_eq!(stream.commands[0].params, "0,0,4,4,0,010203");
    let import = decompile(
        &parse_tspl(b"SIZE 40 dot,30 dot\nCLS\nBITMAP 0,0,4,4,0,\x01\x02\x03"),
        &ImportOptions::new(DocumentId::from_bytes([7; 16])),
    )
    .expect("stream decompiles");
    assert!(import.report.incomplete);
    assert_eq!(import.report.embedded_images.len(), 0);
    assert_eq!(import.report.skipped_commands[0].name, "BITMAP");
}

#[test]
fn support_matrix_separates_native_ignored_and_unsupported_commands() {
    for name in [
        "SIZE",
        "REFERENCE",
        "DIRECTION",
        "CLS",
        "BAR",
        "BOX",
        "REVERSE",
        "TEXT",
        "BARCODE",
        "BITMAP",
        "CODEPAGE",
        "PRINT",
    ] {
        assert_eq!(tspl_support_level(name), SupportLevel::Native, "{name}");
    }
    for name in ["GAP", "SPEED", "DENSITY", "SET", "SHIFT"] {
        assert_eq!(tspl_support_level(name), SupportLevel::Ignored, "{name}");
    }
    for name in ["PDF417", "CIRCLE", "NOPE"] {
        assert_eq!(
            tspl_support_level(name),
            SupportLevel::Unsupported,
            "{name}"
        );
    }

    let stream = parse_tspl(b"CLS\nPDF417 10,10,M,4,A,0,M2,\"x\"\nGAP 2 mm,0 mm\n");
    let unsupported: Vec<&str> = stream.unsupported().map(|c| c.name.as_str()).collect();
    assert_eq!(unsupported, vec!["PDF417"]);
}

#[test]
fn zpl_streams_are_tagged_with_their_language() {
    assert_eq!(parse_zpl(b"^XA^XZ").language, LegacyLanguage::Zpl);
}

#[test]
fn parse_legacy_uses_the_parser_of_the_given_language() {
    let tspl = parse_legacy(b"CLS\n", LegacyLanguage::Tspl);
    assert_eq!(tspl.commands[0].name, "CLS");
    let zpl = parse_legacy(b"^XA", LegacyLanguage::Zpl);
    assert_eq!(zpl.commands[0].name, "^XA");
}

#[test]
fn zpl_content_is_detected_from_its_format_start() {
    assert_eq!(
        detect_language(b"\x10CT~~CD,~CC^~CT~\r\n^xa^FO1,1^GB3,3,3^FS^XZ"),
        Some(LegacyLanguage::Zpl)
    );
}

#[test]
fn tspl_content_is_detected_from_its_command_lines() {
    assert_eq!(
        detect_language(b"\r\n  size 4,2\r\nGAP 0,0\r\nCLS\r\nPRINT 1\r\n"),
        Some(LegacyLanguage::Tspl)
    );
}

#[test]
fn the_earliest_marker_decides_when_both_languages_appear() {
    // A caret sequence inside TSPL text does not make the stream ZPL.
    assert_eq!(
        detect_language(b"SIZE 4,2\nCLS\nTEXT 1,1,\"0\",0,9,9,\"^XA\"\nPRINT 1\n"),
        Some(LegacyLanguage::Tspl)
    );
    // Field data that starts a line with a TSPL word does not make the stream TSPL.
    assert_eq!(
        detect_language(b"^XA^FO1,1^A0N,20,20^FDnote\nSIZE 4 is fine^FS^XZ"),
        Some(LegacyLanguage::Zpl)
    );
}

#[test]
fn content_without_any_marker_is_not_detected() {
    assert_eq!(detect_language(b""), None);
    assert_eq!(detect_language(b"%PDF-1.7\n1 0 obj\n"), None);
    assert_eq!(detect_language(b"SIZEABLE note\nCLSX\n"), None);
}

#[test]
fn languages_print_their_customer_facing_name() {
    assert_eq!(LegacyLanguage::Zpl.to_string(), "ZPL II");
    assert_eq!(LegacyLanguage::Tspl.to_string(), "TSPL");
}

#[test]
fn bytes_after_codepage_1252_are_read_as_windows_1252() {
    // 0xE8 is "e grave", 0x80 the euro sign and 0x81 has no character in Windows-1252.
    let stream = parse_tspl(b"TEXT \"\xC3\xA8\"\nCODEPAGE 1252\nTEXT \"\xE8\x80\x81\"\n");
    assert_eq!(stream.commands[0].params, "\"\u{e8}\"");
    assert_eq!(stream.commands[2].params, "\"\u{e8}\u{20ac}\u{fffd}\"");
}

#[test]
fn bytes_after_codepage_utf8_are_read_as_utf8_again() {
    let stream = parse_tspl(b"CODEPAGE 1252\ncodepage utf-8\nTEXT \"\xC3\xA8\"\n");
    assert_eq!(stream.commands[2].params, "\"\u{e8}\"");
}

#[test]
fn bytes_outside_ascii_under_an_unknown_code_page_are_not_guessed() {
    let stream = parse_tspl(b"CODEPAGE 850\nTEXT \"a\xC3\xA8\"\n");
    assert_eq!(stream.commands[1].params, "\"a\u{fffd}\u{fffd}\"");
}
