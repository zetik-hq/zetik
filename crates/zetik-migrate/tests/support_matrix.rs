//! Support matrix: the published document against the table the parser tags commands from.
//!
//! Run with `ZETIK_UPDATE_SUPPORT_MATRIX=1` to rewrite `docs/migrate/support-matrix.md`
//! after a change to the matrix.

use std::path::Path;

use zetik_ir::DocumentId;
use zetik_migrate::{
    ImportOptions, SUPPORT_MATRIX_VERSION, SupportLevel, decompile, parse_tspl, parse_zpl,
    support_level, support_matrix, support_matrix_markdown, tspl_support_level,
};

const PUBLISHED: &str = "../../docs/migrate/support-matrix.md";

#[test]
fn published_document_matches_the_parser_table() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(PUBLISHED);
    let generated = support_matrix_markdown();
    if std::env::var_os("ZETIK_UPDATE_SUPPORT_MATRIX").is_some() {
        std::fs::write(&path, &generated).expect("support matrix document is writable");
    }
    let published = std::fs::read_to_string(&path).expect("support matrix document exists");

    assert!(
        published == generated,
        "docs/migrate/support-matrix.md is stale: rerun with ZETIK_UPDATE_SUPPORT_MATRIX=1"
    );
}

#[test]
fn published_document_carries_the_matrix_version_and_every_command() {
    let document = support_matrix_markdown();

    assert_eq!(SUPPORT_MATRIX_VERSION, "1.12.0");
    assert!(document.contains("Version 1.12.0."));
    assert!(document.contains("| ZPL | `^GF` | native |"));
    assert!(document.contains("| ZPL | `^PQ` | ignored |"));
    assert!(document.contains("| TSPL | `BITMAP` | native |"));
    assert!(document.contains("| TSPL | `GAP` | ignored |"));
    // One header row, one separator row, one row per command.
    let rows = document
        .lines()
        .filter(|line| line.starts_with('|'))
        .count();
    assert_eq!(rows, support_matrix().len() + 2);
}

#[test]
fn parser_tags_every_command_as_the_matrix_says() {
    for entry in support_matrix() {
        assert_ne!(entry.level, SupportLevel::Unsupported, "{}", entry.command);
        let stream = match entry.language {
            "ZPL" => parse_zpl(format!("{}1", entry.command).as_bytes()),
            "TSPL" => parse_tspl(format!("{} 1\n", entry.command).as_bytes()),
            other => panic!("no parser for the language {other}"),
        };
        assert_eq!(stream.commands[0].name, entry.command);
        assert_eq!(
            stream.commands[0].support, entry.level,
            "{} {}",
            entry.language, entry.command
        );
    }
    assert_eq!(support_level("^GE"), SupportLevel::Unsupported);
    assert_eq!(
        parse_zpl(b"^GE4,4,1").commands[0].support,
        SupportLevel::Unsupported
    );
    assert_eq!(tspl_support_level("PDF417"), SupportLevel::Unsupported);
    assert_eq!(
        parse_tspl(b"PDF417 10,10,M,4,A,0,\"demo\"\n").commands[0].support,
        SupportLevel::Unsupported
    );
}

#[test]
fn lookup_keeps_the_rows_of_each_language_apart() {
    // `BAR` is a TSPL command word and `^GB` a ZPL command: neither exists in the other
    // language, whatever the other table says.
    assert_eq!(tspl_support_level("BAR"), SupportLevel::Native);
    assert_eq!(support_level("BAR"), SupportLevel::Unsupported);
    assert_eq!(support_level("^GB"), SupportLevel::Native);
    assert_eq!(tspl_support_level("^GB"), SupportLevel::Unsupported);
}

#[test]
fn matrix_lists_each_command_once_per_language() {
    let mut names: Vec<(&str, &str)> = support_matrix()
        .iter()
        .map(|entry| (entry.language, entry.command))
        .collect();
    let total = names.len();
    names.sort_unstable();
    names.dedup();

    assert_eq!(names.len(), total);
    let tspl = names.iter().filter(|(language, _)| *language == "TSPL");
    assert_eq!(tspl.count(), 23);
    assert_eq!(total, 62);
}

#[test]
fn import_report_names_the_matrix_version() {
    let options = ImportOptions::new(DocumentId::from_bytes([5; 16]));
    let out = decompile(&parse_zpl(b"^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ"), &options)
        .expect("stream decompiles");

    assert_eq!(out.report.support_matrix_version, "1.12.0");
}
