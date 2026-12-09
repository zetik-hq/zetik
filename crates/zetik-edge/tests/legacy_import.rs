//! Legacy label import: `.zpl` file in, IR document and import report out.
//!
//! All public types of the import module are also checked for `Send + Sync`.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use std::fs;
use std::process::Command;

use serde_json::Value;
use zetik_edge::{EdgeError, LegacyImportOutcome, LegacyImportRequest, import_legacy_file};
use zetik_migrate::Equivalence;

const BOX_AND_UNKNOWN: &str = "^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XX1^XZ";

fn read_json(path: &std::path::Path) -> Value {
    let text = fs::read_to_string(path).expect("output file exists");
    serde_json::from_str(&text).expect("output file is JSON")
}

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_import_types_are_send_and_sync() {
    assert_send_sync::<LegacyImportRequest>();
    assert_send_sync::<LegacyImportOutcome>();
}

#[test]
fn import_writes_the_ir_document_and_the_report_next_to_the_source() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, BOX_AND_UNKNOWN).expect("write input");

    let outcome = import_legacy_file(&LegacyImportRequest::new(&input)).expect("import succeeds");

    assert_eq!(outcome.ir_path, dir.path().join("carton.ir.json"));
    assert_eq!(outcome.report_path, dir.path().join("carton.report.json"));
    assert!(outcome.incomplete);
    assert_eq!(outcome.native_elements, 1);
    assert_eq!(outcome.skipped_commands, 1);

    let ir = read_json(&outcome.ir_path);
    // 400 x 240 dots at the default 203 dpi: 125 µm per dot.
    assert_eq!(ir["canvas"]["width_um"], 50_000);
    assert_eq!(ir["canvas"]["height_um"], 30_000);
    assert_eq!(ir["layers"].as_array().map(Vec::len), Some(1));

    let report = read_json(&outcome.report_path);
    assert_eq!(report["dpi"], 203);
    assert_eq!(report["incomplete"], true);
    assert_eq!(report["skipped_commands"][0]["name"], "^XX");
    assert_eq!(report["skipped_commands"][0]["reason"], "unknown_command");
    assert_eq!(report["native_elements"][0]["kind"], "box");
}

#[test]
fn written_ir_document_loads_back_as_a_valid_label_document() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, "^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XZ").expect("write input");

    let outcome = import_legacy_file(&LegacyImportRequest::new(&input)).expect("import succeeds");
    assert!(!outcome.incomplete);

    let text = fs::read_to_string(&outcome.ir_path).expect("ir file exists");
    let document = zetik_ir::LabelDocument::from_json(&text).expect("ir file parses");
    assert!(
        document
            .validate(zetik_ir::ValidationProfile::Standard)
            .is_valid()
    );
    // A fresh identifier is minted per import: UUID version 7.
    assert_eq!(document.id.as_bytes()[6] >> 4, 7);
}

#[test]
fn print_density_and_output_paths_can_be_chosen() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, "^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XZ").expect("write input");
    let ir_path = dir.path().join("out").join("label.json");
    let report_path = dir.path().join("out").join("report.json");
    fs::create_dir(dir.path().join("out")).expect("create out dir");

    let request = LegacyImportRequest::new(&input)
        .with_dpi(300)
        .with_ir_path(&ir_path)
        .with_report_path(&report_path);
    let outcome = import_legacy_file(&request).expect("import succeeds");

    assert_eq!(outcome.ir_path, ir_path);
    assert_eq!(outcome.report_path, report_path);
    // 400 dots at 300 dpi: 84.667 µm per dot, rounded up to 33_867 µm.
    assert_eq!(read_json(&ir_path)["canvas"]["width_um"], 33_867);
    assert_eq!(read_json(&report_path)["dpi"], 300);
}

#[test]
fn unsupported_print_density_is_rejected_before_anything_is_written() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, "^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XZ").expect("write input");

    let err = import_legacy_file(&LegacyImportRequest::new(&input).with_dpi(152))
        .expect_err("152 dpi is not a supported head");

    assert!(matches!(err, EdgeError::BadRequest(_)), "{err}");
    assert!(!dir.path().join("carton.ir.json").exists());
    assert!(!dir.path().join("carton.report.json").exists());
}

#[test]
fn stream_without_a_label_is_rejected_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("empty.zpl");
    fs::write(&input, "^XA^XZ").expect("write input");

    let err = import_legacy_file(&LegacyImportRequest::new(&input)).expect_err("nothing to import");

    assert!(matches!(err, EdgeError::BadRequest(_)), "{err}");
    assert!(!dir.path().join("empty.ir.json").exists());
}

#[test]
fn missing_source_file_is_an_io_error() {
    let dir = tempfile::tempdir().expect("temp dir");
    let err = import_legacy_file(&LegacyImportRequest::new(dir.path().join("absent.zpl")))
        .expect_err("file does not exist");
    assert!(matches!(err, EdgeError::Io(_)), "{err}");
}

#[test]
fn cli_import_writes_both_files_and_reports_an_incomplete_label() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, BOX_AND_UNKNOWN).expect("write input");

    let output = Command::new(env!("CARGO_BIN_EXE_zetik-edge"))
        .arg("import")
        .arg(&input)
        .args(["--dpi", "300"])
        .output()
        .expect("binary runs");

    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    assert!(stdout.contains("incomplete"), "{stdout}");
    assert_eq!(
        read_json(&dir.path().join("carton.report.json"))["dpi"],
        300
    );
    assert_eq!(
        read_json(&dir.path().join("carton.ir.json"))["canvas"]["width_um"],
        33_867
    );
}

#[test]
fn cli_import_rejects_an_unknown_print_density() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, BOX_AND_UNKNOWN).expect("write input");

    let output = Command::new(env!("CARGO_BIN_EXE_zetik-edge"))
        .arg("import")
        .arg(&input)
        .args(["--dpi", "abc"])
        .output()
        .expect("binary runs");

    assert_eq!(output.status.code(), Some(2));
    assert!(!dir.path().join("carton.ir.json").exists());
}

#[test]
fn report_file_carries_the_verdict_and_the_result_per_layer() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, "^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XZ").expect("write input");

    let outcome = import_legacy_file(&LegacyImportRequest::new(&input)).expect("import succeeds");

    assert_eq!(outcome.verdict, Equivalence::Equivalent);
    let report = read_json(&outcome.report_path);
    assert_eq!(report["verdict"]["outcome"], "equivalent");
    assert_eq!(report["verdict"]["tolerances"]["shape_dots"], 1);
    assert_eq!(report["verdict"]["tolerances"]["text_dots"], 2);
    assert_eq!(report["verdict"]["layers"][0]["kind"], "box");
    assert_eq!(report["verdict"]["layers"][0]["rule"], "dots");
    assert_eq!(report["verdict"]["layers"][0]["passed"], true);
}

#[test]
fn label_with_an_unknown_command_is_reported_incomplete() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, BOX_AND_UNKNOWN).expect("write input");

    let outcome = import_legacy_file(&LegacyImportRequest::new(&input)).expect("import succeeds");

    assert_eq!(outcome.verdict, Equivalence::Incomplete);
    assert_eq!(
        read_json(&outcome.report_path)["verdict"]["outcome"],
        "incomplete"
    );
}

#[test]
fn strict_import_fails_on_an_unknown_command_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, BOX_AND_UNKNOWN).expect("write input");

    let err = import_legacy_file(&LegacyImportRequest::new(&input).with_strict(true))
        .expect_err("strict mode refuses ^XX");

    assert!(matches!(err, EdgeError::BadRequest(_)), "{err}");
    assert!(err.to_string().contains("^XX"), "{err}");
    assert!(!dir.path().join("carton.ir.json").exists());
    assert!(!dir.path().join("carton.report.json").exists());
}

#[test]
fn cli_import_prints_the_verdict() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, "^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XZ").expect("write input");

    let output = Command::new(env!("CARGO_BIN_EXE_zetik-edge"))
        .arg("import")
        .arg(&input)
        .output()
        .expect("binary runs");

    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    assert!(stdout.contains("verdict: equivalent"), "{stdout}");
}

#[test]
fn cli_strict_import_fails_on_an_unknown_command() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, BOX_AND_UNKNOWN).expect("write input");

    let output = Command::new(env!("CARGO_BIN_EXE_zetik-edge"))
        .arg("import")
        .arg(&input)
        .arg("--strict")
        .output()
        .expect("binary runs");

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).expect("utf-8 stderr");
    assert!(stderr.contains("unknown command ^XX"), "{stderr}");
    assert!(!dir.path().join("carton.ir.json").exists());
}
