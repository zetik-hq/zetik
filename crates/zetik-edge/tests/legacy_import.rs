//! Legacy label import: `.zpl`, `.tspl` or `.prn` file in, IR document and import report out.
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
fn import_that_cannot_write_its_report_leaves_no_output_behind() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, BOX_AND_UNKNOWN).expect("write input");
    // The report directory does not exist, so the report cannot be written.
    let request = LegacyImportRequest::new(&input)
        .with_report_path(dir.path().join("missing").join("carton.report.json"));

    let err = import_legacy_file(&request).expect_err("the report cannot be written");

    assert!(matches!(err, EdgeError::Io(_)), "got {err:?}");
    let left: Vec<_> = fs::read_dir(dir.path())
        .expect("list dir")
        .map(|entry| entry.expect("dir entry").file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from("carton.zpl")]);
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
fn source_file_over_the_size_limit_is_refused_before_it_is_read() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("huge.zpl");
    // A sparse file: only its length matters, the import must not read it.
    fs::File::create(&input)
        .and_then(|file| file.set_len(4 * 1024 * 1024 + 1))
        .expect("create input");

    let err = import_legacy_file(&LegacyImportRequest::new(&input)).expect_err("file too large");

    assert!(
        matches!(&err, EdgeError::BadRequest(message) if message.contains("4194304 bytes")),
        "{err}"
    );
    assert!(!dir.path().join("huge.ir.json").exists());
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

const TSPL_BAR: &str = "SIZE 50 mm,30 mm\r\nCLS\r\nBAR 5,4,10,6\r\nPRINT 1\r\n";
const TSPL_BAR_AND_UNKNOWN: &str =
    "SIZE 50 mm,30 mm\r\nCLS\r\nBAR 5,4,10,6\r\nPDF417 10,10,200,60,0,\"demo\"\r\nPRINT 1\r\n";

#[test]
fn tspl_file_is_imported_into_an_ir_document_and_a_report() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.tspl");
    fs::write(&input, TSPL_BAR_AND_UNKNOWN).expect("write input");

    let outcome = import_legacy_file(&LegacyImportRequest::new(&input)).expect("import succeeds");

    assert_eq!(outcome.language.to_string(), "TSPL");
    assert!(outcome.incomplete);
    assert_eq!(outcome.native_elements, 1);
    let ir = read_json(&outcome.ir_path);
    assert_eq!(ir["canvas"]["width_um"], 50_000);
    assert_eq!(ir["canvas"]["height_um"], 30_000);
    assert_eq!(ir["layers"].as_array().map(Vec::len), Some(1));
    let report = read_json(&outcome.report_path);
    assert_eq!(report["skipped_commands"][0]["name"], "PDF417");
    assert_eq!(report["skipped_commands"][0]["reason"], "unknown_command");
    assert_eq!(report["skipped_commands"][0]["line"], 4);
}

#[test]
fn prn_file_is_read_as_the_language_its_content_shows() {
    let dir = tempfile::tempdir().expect("temp dir");
    let zpl = dir.path().join("zebra.prn");
    let tspl = dir.path().join("tsc.PRN");
    fs::write(&zpl, BOX_AND_UNKNOWN).expect("write input");
    fs::write(&tspl, TSPL_BAR_AND_UNKNOWN).expect("write input");

    let from_zpl = import_legacy_file(&LegacyImportRequest::new(&zpl)).expect("import succeeds");
    let from_tspl = import_legacy_file(&LegacyImportRequest::new(&tspl)).expect("import succeeds");

    assert_eq!(from_zpl.language.to_string(), "ZPL II");
    assert_eq!(from_tspl.language.to_string(), "TSPL");
    assert_eq!(
        read_json(&from_zpl.report_path)["skipped_commands"][0]["name"],
        "^XX"
    );
    assert_eq!(
        read_json(&from_tspl.report_path)["skipped_commands"][0]["name"],
        "PDF417"
    );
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
fn tspl_import_carries_the_verdict_in_the_outcome_and_the_report() {
    let dir = tempfile::tempdir().expect("temp dir");
    let complete = dir.path().join("complete.tspl");
    let partial = dir.path().join("partial.tspl");
    fs::write(&complete, TSPL_BAR).expect("write input");
    fs::write(&partial, TSPL_BAR_AND_UNKNOWN).expect("write input");

    let from_complete =
        import_legacy_file(&LegacyImportRequest::new(&complete)).expect("import succeeds");
    let from_partial =
        import_legacy_file(&LegacyImportRequest::new(&partial)).expect("import succeeds");

    assert_eq!(from_complete.verdict, Equivalence::Equivalent);
    let report = read_json(&from_complete.report_path);
    assert_eq!(report["verdict"]["outcome"], "equivalent");
    assert_eq!(report["verdict"]["layers"][0]["passed"], true);
    assert_eq!(from_partial.verdict, Equivalence::Incomplete);
    assert_eq!(
        read_json(&from_partial.report_path)["verdict"]["outcome"],
        "incomplete"
    );
}

#[test]
fn strict_tspl_import_fails_on_an_unknown_command_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.prn");
    fs::write(&input, TSPL_BAR_AND_UNKNOWN).expect("write input");

    let err = import_legacy_file(&LegacyImportRequest::new(&input).with_strict(true))
        .expect_err("strict mode refuses PDF417");

    assert!(matches!(err, EdgeError::BadRequest(_)), "{err}");
    assert!(err.to_string().contains("unknown command PDF417"), "{err}");
    assert!(!dir.path().join("carton.ir.json").exists());
    assert!(!dir.path().join("carton.report.json").exists());
}

#[test]
fn prn_file_in_no_known_language_is_refused_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("mystery.prn");
    fs::write(&input, b"\x1b@\x1bE some other printer language\n").expect("write input");

    let err = import_legacy_file(&LegacyImportRequest::new(&input)).expect_err("refused");

    assert!(matches!(err, EdgeError::BadRequest(_)), "{err:?}");
    let message = err.to_string();
    assert!(message.contains("mystery.prn"), "{message}");
    assert!(
        message.contains("ZPL II") && message.contains("TSPL"),
        "{message}"
    );
    assert!(!dir.path().join("mystery.ir.json").exists());
    assert!(!dir.path().join("mystery.report.json").exists());
}

#[test]
fn cli_import_reads_a_prn_capture_and_names_its_language() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("capture.prn");
    fs::write(&input, TSPL_BAR_AND_UNKNOWN).expect("write input");

    let output = Command::new(env!("CARGO_BIN_EXE_zetik-edge"))
        .arg("import")
        .arg(&input)
        .output()
        .expect("binary runs");

    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("TSPL"), "{stdout}");
    assert!(stdout.contains("verdict: incomplete"), "{stdout}");
    assert!(dir.path().join("capture.ir.json").exists());
    assert!(dir.path().join("capture.report.json").exists());
}

#[test]
fn cli_import_refuses_an_undetectable_prn_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("mystery.prn");
    fs::write(&input, "not a label\n").expect("write input");

    let output = Command::new(env!("CARGO_BIN_EXE_zetik-edge"))
        .arg("import")
        .arg(&input)
        .output()
        .expect("binary runs");

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("cannot tell the label language"),
        "{stderr}"
    );
    assert!(!dir.path().join("mystery.ir.json").exists());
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

/// A native box, a `^GFA` graphic of rows FF00, FF00, 0FF0, and a box that runs past the
/// right edge of the label, which is imported as a raster fallback.
const GRAPHIC_AND_FALLBACK: &str = "^XA^PW40^LL30^FO2,20^GB10,6,3^FS\
^FO8,4^GFA,6,6,2,FF00FF000FF0^FS^FO35,4^GB10,6,3^FS^XZ";

#[test]
fn image_assets_are_written_next_to_the_ir_document_as_pbm_files() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, GRAPHIC_AND_FALLBACK).expect("write input");

    let outcome = import_legacy_file(&LegacyImportRequest::new(&input)).expect("import succeeds");

    assert_eq!(outcome.verdict, Equivalence::Equivalent);
    assert_eq!(outcome.raster_fallbacks, 1);
    let assets_dir = dir.path().join("carton.ir.assets");
    assert_eq!(outcome.assets_dir.as_deref(), Some(assets_dir.as_path()));
    assert_eq!(outcome.asset_files, 2);

    // Every asset the IR document references is a file under the assets directory.
    let report = read_json(&outcome.report_path);
    let graphic_ref = report["embedded_images"][0]["asset_ref"]
        .as_str()
        .expect("embedded image has an asset reference");
    let fallback_ref = report["raster_fallbacks"][0]["asset_ref"]
        .as_str()
        .expect("raster fallback has an asset reference");
    let ir_text = fs::read_to_string(&outcome.ir_path).expect("ir file exists");
    for asset_ref in [graphic_ref, fallback_ref] {
        assert!(asset_ref.starts_with("legacy/"), "{asset_ref}");
        assert!(ir_text.contains(asset_ref), "{asset_ref} not in the IR");
        assert!(assets_dir.join(format!("{asset_ref}.pbm")).is_file());
    }

    // Binary PBM: 16 x 3 dots, two bytes per row, a set bit for a black dot.
    let graphic = fs::read(assets_dir.join(format!("{graphic_ref}.pbm"))).expect("graphic file");
    assert_eq!(graphic, b"P4\n16 3\n\xFF\x00\xFF\x00\x0F\xF0");
}

#[test]
fn custom_ir_path_moves_the_assets_directory_with_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, GRAPHIC_AND_FALLBACK).expect("write input");
    let ir_path = dir.path().join("label.json");

    let outcome = import_legacy_file(&LegacyImportRequest::new(&input).with_ir_path(&ir_path))
        .expect("import succeeds");

    assert_eq!(
        outcome.assets_dir,
        Some(dir.path().join("label.assets")),
        "the assets directory is the IR path with its extension replaced"
    );
    assert!(!dir.path().join("carton.ir.assets").exists());
}

#[test]
fn document_without_images_gets_no_assets_directory() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, "^XA^PW400^LL240^FO5,4^GB10,6,3^FS^XZ").expect("write input");

    let outcome = import_legacy_file(&LegacyImportRequest::new(&input)).expect("import succeeds");

    assert_eq!((outcome.assets_dir, outcome.asset_files), (None, 0));
    assert!(!dir.path().join("carton.ir.assets").exists());
}

#[test]
fn cli_import_names_the_assets_directory_and_the_help_documents_it() {
    let dir = tempfile::tempdir().expect("temp dir");
    let input = dir.path().join("carton.zpl");
    fs::write(&input, GRAPHIC_AND_FALLBACK).expect("write input");

    let output = Command::new(env!("CARGO_BIN_EXE_zetik-edge"))
        .arg("import")
        .arg(&input)
        .output()
        .expect("binary runs");
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).expect("utf-8 stdout");
    assert!(stdout.contains("1 raster fallback(s)"), "{stdout}");
    assert!(stdout.contains("image assets: 2 file(s) in"), "{stdout}");
    assert!(stdout.contains("carton.ir.assets"), "{stdout}");

    let help = Command::new(env!("CARGO_BIN_EXE_zetik-edge"))
        .arg("--help")
        .output()
        .expect("binary runs");
    let help = String::from_utf8(help.stdout).expect("utf-8 stdout");
    assert!(help.contains("<stem>.ir.assets/legacy/<id>.pbm"), "{help}");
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
