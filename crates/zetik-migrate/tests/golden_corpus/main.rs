//! Golden corpus: every committed legacy stream imported in strict mode and judged.
//!
//! [`golden_corpus_holds`] is the end-to-end run over `tests/corpus/cases`. It is ignored
//! by default so that only the `golden-corpus` CI job and `scripts/verify.sh` gate on it:
//!
//! ```text
//! cargo test -p zetik-migrate --test golden_corpus -- --ignored --nocapture
//! ```
//!
//! The other tests pin the rules of the runner itself on small in-memory cases: what a
//! record must contain, when a case passes, when the run fails, and what the summary says.
//! The expected figures come from the specification (23 of 25 torture cases, a locked
//! case never regresses), not from the runner.

// Rust guideline compliant 2026-10-09

#![expect(clippy::expect_used, reason = "integration test assertions")]

mod harness;

use std::path::{Path, PathBuf};

use harness::{
    Case, CaseRecord, CorpusReport, Origin, TORTURE_CASES, TortureShortfall, load_cases, run,
    run_with,
};
use zetik_migrate::Tolerances;

/// A frame, a text and a Code 128: imports completely and is equivalent.
const GOOD_ZPL: &str = "^XA^PW600^LL200\
^FO2,2^GB590,190,2^FS\
^FO10,10^A0N,30,30^FDHI^FS\
^BY2^FO60,60^BCN,40,N,N,N^FDAb12^FS\
^XZ";
/// `^XX` is outside the support matrix, so strict mode refuses the stream.
const UNKNOWN_ZPL: &str = "^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XX1^XZ";

/// A filled bar, a text and a Code 128 in TSPL: imports completely and is equivalent.
const GOOD_TSPL: &str = "SIZE 600 dot,200 dot\r\nCLS\r\nBAR 5,4,100,6\r\n\
TEXT 10,20,\"0\",0,12,12,\"HI\"\r\nBARCODE 60,80,\"128\",40,0,0,2,4,\"Ab12\"\r\nPRINT 1\r\n";

const HAND_WRITTEN: &str = r#"{
  "language": "zpl",
  "dpi": 203,
  "torture": false,
  "locked": false,
  "provenance": { "origin": "hand-written" }
}"#;

fn record(torture: bool, locked: bool) -> CaseRecord {
    let provenance = if torture {
        r#"{ "origin": "authoring-tool", "tool": "Example Designer", "version": "1.0", "driver": "Example 203 dpi driver" }"#
    } else {
        r#"{ "origin": "hand-written" }"#
    };
    CaseRecord::parse(&format!(
        r#"{{ "language": "zpl", "dpi": 203, "torture": {torture}, "locked": {locked}, "provenance": {provenance} }}"#
    ))
    .expect("record is valid")
}

fn case(name: &str, zpl: &str, torture: bool, locked: bool) -> Case {
    Case {
        name: name.to_owned(),
        extension: "zpl".to_owned(),
        stream: zpl.as_bytes().to_vec(),
        record: record(torture, locked),
    }
}

/// `passing` equivalent torture cases followed by `failing` strict-mode failures.
fn torture_run(passing: usize, failing: usize) -> CorpusReport {
    let cases: Vec<Case> = (0..passing)
        .map(|n| case(&format!("pass-{n}"), GOOD_ZPL, true, false))
        .chain((0..failing).map(|n| case(&format!("fail-{n}"), UNKNOWN_ZPL, true, false)))
        .collect();
    run(&cases)
}

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn fixture(name: &str) -> PathBuf {
    manifest_dir()
        .join("tests/golden_corpus/fixtures")
        .join(name)
}

fn corpus_dir() -> PathBuf {
    manifest_dir().join("tests/corpus")
}

#[test]
fn record_carries_language_dpi_provenance_torture_and_locked() {
    let record = CaseRecord::parse(HAND_WRITTEN).expect("record is valid");
    assert!(!record.torture);
    assert!(!record.locked);
    assert_eq!(record.dpi, 203);
}

#[test]
fn record_with_an_unknown_field_is_refused() {
    let json = HAND_WRITTEN.replace("\"dpi\": 203,", "\"dpi\": 203, \"lcoked\": true,");
    let error = CaseRecord::parse(&json).expect_err("typo must not be ignored");
    assert!(error.contains("lcoked"), "{error}");
}

#[test]
fn record_with_a_dpi_no_print_head_has_is_refused() {
    let json = HAND_WRITTEN.replace("203", "204");
    let error = CaseRecord::parse(&json).expect_err("204 dpi is not a print head");
    assert!(error.contains("204"), "{error}");
}

#[test]
fn authoring_tool_provenance_needs_tool_version_and_driver() {
    let json = HAND_WRITTEN.replace(
        r#"{ "origin": "hand-written" }"#,
        r#"{ "origin": "authoring-tool", "tool": "Example Designer", "version": "1.0" }"#,
    );
    let error = CaseRecord::parse(&json).expect_err("driver is missing");
    assert!(error.contains("driver"), "{error}");
}

#[test]
fn hand_written_torture_case_must_say_why_in_a_note() {
    let json = HAND_WRITTEN.replace("\"torture\": false", "\"torture\": true");
    let error = CaseRecord::parse(&json).expect_err("a torture case comes from a real tool");
    assert!(error.contains("note"), "{error}");
}

#[test]
fn readme_example_record_is_a_valid_record() {
    let readme =
        std::fs::read_to_string(corpus_dir().join("README.md")).expect("corpus README exists");
    let start = readme.find("```json").expect("README shows a record") + "```json".len();
    let end = start + readme[start..].find("```").expect("record block is closed");
    let record = CaseRecord::parse(&readme[start..end]).expect("documented record is valid");
    assert!(record.torture, "the README documents the fullest record");
}

#[test]
fn stream_imported_completely_passes_and_counts_its_layers() {
    let report = run(&[case("good", GOOD_ZPL, false, false)]);
    assert_eq!((report.passing(), report.total()), (1, 1));
    // One frame, one text, one barcode: three layers judged, three passing.
    assert_eq!(report.layer_rate(), (3, 3));
    assert_eq!(report.layer_rate_of("Barcode"), Some((1, 1)));
    assert_eq!(report.failures(), Vec::<String>::new());
}

#[test]
fn stream_with_an_unknown_command_fails_because_import_is_strict() {
    let report = run(&[case("unknown", UNKNOWN_ZPL, false, false)]);
    assert_eq!((report.passing(), report.total()), (0, 1));
    let reason = &report.outcomes()[0].reason;
    assert!(reason.contains("^XX"), "{reason}");
}

#[test]
fn stream_whose_extension_contradicts_its_record_fails() {
    let mut mislabeled = case("mislabeled", GOOD_ZPL, false, false);
    mislabeled.extension = "tspl".to_owned();
    let report = run(&[mislabeled]);
    assert_eq!(report.passing(), 0);
    let reason = &report.outcomes()[0].reason;
    assert!(reason.contains("extension"), "{reason}");
}

/// A Code 128 with a 1-dot module is below the native minimum: it is imported as an image
/// with the same dots, so the verdict is equivalent.
const BARCODE_FALLBACK_ZPL: &str =
    "^XA^PW200^LL60^FO2,2^GB10,6,3^FS^BY1^FO40,10^BCN,40,N,N,N^FDAb^FS^XZ";
/// A box past the right edge of the label is imported as an image.
const SHAPE_FALLBACK_ZPL: &str = "^XA^PW40^LL30^FO35,4^GB10,6,3^FS^XZ";
/// A `^GFA` graphic already is an image in the stream.
const GRAPHIC_ZPL: &str = "^XA^PW40^LL30^FO8,4^GFA,6,6,2,FF00FF000FF0^FS^XZ";

#[test]
fn torture_case_fails_when_a_barcode_became_a_raster_fallback() {
    let report = run(&[
        case("torture", BARCODE_FALLBACK_ZPL, true, false),
        case("ordinary", BARCODE_FALLBACK_ZPL, false, false),
    ]);
    let torture = &report.outcomes()[0];
    assert!(!torture.passed);
    assert!(torture.reason.contains("^BC"), "{}", torture.reason);
    assert!(
        torture.reason.contains("raster fallback"),
        "{}",
        torture.reason
    );
    // The same stream outside the torture set only needs an equivalent verdict.
    let ordinary = &report.outcomes()[1];
    assert!(ordinary.passed, "{}", ordinary.reason);
}

#[test]
fn torture_case_fails_when_a_shape_became_a_raster_fallback() {
    // The specification lets raster fallback cover only what the stream already carried
    // as an image: a box turned into a bitmap must not count toward the threshold.
    let report = run(&[
        case("torture", SHAPE_FALLBACK_ZPL, true, false),
        case("ordinary", SHAPE_FALLBACK_ZPL, false, false),
    ]);
    let torture = &report.outcomes()[0];
    assert!(!torture.passed);
    assert!(torture.reason.contains("^GB"), "{}", torture.reason);
    assert!(
        torture.reason.contains("raster fallback"),
        "{}",
        torture.reason
    );
    let ordinary = &report.outcomes()[1];
    assert!(ordinary.passed, "{}", ordinary.reason);
}

#[test]
fn torture_case_may_keep_stream_images_as_images() {
    let report = run(&[case("torture", GRAPHIC_ZPL, true, false)]);
    assert!(
        report.outcomes()[0].passed,
        "{}",
        report.outcomes()[0].reason
    );
}

fn tspl_case(name: &str, extension: &str, stream: &str) -> Case {
    let mut tspl = case(name, stream, false, false);
    extension.clone_into(&mut tspl.extension);
    tspl.record = CaseRecord::parse(&HAND_WRITTEN.replace("zpl", "tspl")).expect("record");
    tspl
}

#[test]
fn tspl_stream_is_imported_with_the_tspl_parser() {
    let report = run(&[tspl_case("tspl", "tspl", GOOD_TSPL)]);
    assert_eq!(report.passing(), 1, "{}", report.outcomes()[0].reason);
    assert_eq!(report.layer_rate(), (3, 3));
}

#[test]
fn prn_stream_is_read_by_content_and_must_match_its_record() {
    let report = run(&[
        tspl_case("driver-tspl", "prn", GOOD_TSPL),
        tspl_case("driver-zpl", "prn", GOOD_ZPL),
    ]);
    assert!(
        report.outcomes()[0].passed,
        "{}",
        report.outcomes()[0].reason
    );
    assert!(!report.outcomes()[1].passed);
    let reason = &report.outcomes()[1].reason;
    assert!(reason.contains("ZPL II"), "{reason}");
}

#[test]
fn failing_case_that_is_not_locked_does_not_fail_the_run() {
    let report = run(&[case("open", UNKNOWN_ZPL, false, false)]);
    assert!(report.failures().is_empty(), "{:?}", report.failures());
}

#[test]
fn failing_locked_case_fails_the_run_and_is_named() {
    let report = run(&[
        case("good", GOOD_ZPL, false, true),
        case("regressed", UNKNOWN_ZPL, false, true),
    ]);
    let failures = report.failures();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("regressed"), "{failures:?}");
}

#[test]
fn shortfall_under_23_passing_torture_cases_out_of_25() {
    assert_eq!(
        torture_run(22, 3).torture_shortfall(),
        Some(TortureShortfall {
            passing: 22,
            total: 25
        })
    );
}

#[test]
fn no_shortfall_at_23_passing_torture_cases_out_of_25() {
    assert_eq!(torture_run(23, 2).torture_shortfall(), None);
}

#[test]
fn torture_threshold_is_inert_below_25_torture_cases() {
    assert_eq!(torture_run(0, 24).torture_shortfall(), None);
}

#[test]
fn enforced_threshold_fails_the_run_under_23_of_25() {
    assert_eq!(
        torture_run(22, 3).failures_when(true),
        ["22 of 25 torture cases pass; at least 23 must"]
    );
}

#[test]
fn enforced_threshold_holds_at_23_of_25() {
    assert_eq!(torture_run(23, 2).failures_when(true), Vec::<String>::new());
}

#[test]
fn threshold_not_enforced_never_fails_the_run() {
    assert_eq!(
        torture_run(0, 25).failures_when(false),
        Vec::<String>::new()
    );
}

#[test]
fn summary_reports_a_shortfall_whether_enforced_or_not() {
    let summary = torture_run(22, 3).summary();
    assert!(
        summary.contains("22 of 25 torture cases pass; at least 23 must"),
        "{summary}"
    );
}

#[test]
fn summary_gives_passing_count_torture_count_and_layer_rate() {
    let report = run(&[
        case("good", GOOD_ZPL, true, true),
        case("unknown", UNKNOWN_ZPL, false, false),
    ]);
    let summary = report.summary();
    assert!(summary.contains("| Passing cases | 1 / 2 |"), "{summary}");
    assert!(
        summary.contains("| Passing torture cases | 1 / 1 |"),
        "{summary}"
    );
    assert!(
        summary.contains("| All layers | 3 / 3 | 100% |"),
        "{summary}"
    );
    assert!(summary.contains("| Text | 1 / 1 | 100% |"), "{summary}");
    assert!(
        summary.contains("unknown"),
        "failing cases are listed: {summary}"
    );
}

#[test]
fn cases_are_discovered_by_file_in_name_order() {
    let cases = load_cases(&fixture("two_cases")).expect("fixture corpus loads");
    let found: Vec<_> = cases
        .iter()
        .map(|case| {
            (
                case.name.as_str(),
                case.extension.as_str(),
                case.record.locked,
            )
        })
        .collect();
    assert_eq!(found, [("a-box", "zpl", true), ("b-unknown", "prn", false)]);
    let report = run(&cases);
    assert_eq!((report.passing(), report.total()), (1, 2));
}

#[test]
fn stream_without_a_record_is_refused() {
    let error = load_cases(&fixture("missing_record")).expect_err("record is mandatory");
    assert!(error.contains("orphan.zpl"), "{error}");
}

#[test]
fn record_without_a_stream_is_refused() {
    let error = load_cases(&fixture("missing_stream")).expect_err("stream is mandatory");
    assert!(error.contains("ghost.json"), "{error}");
}

/// Reads a document of the corpus directory.
fn corpus_doc(name: &str) -> String {
    std::fs::read_to_string(corpus_dir().join(name)).expect("corpus document is readable")
}

/// Case names in the first column of the tables of `TORTURE.md`, in name order.
fn torture_kit_names(kit: &str) -> Vec<String> {
    let mut names: Vec<String> = kit
        .lines()
        .filter_map(|line| line.strip_prefix("| `torture-"))
        .filter_map(|rest| rest.split_once('`'))
        .map(|(slug, _)| format!("torture-{slug}"))
        .collect();
    names.sort();
    names
}

#[test]
fn torture_kit_names_come_from_the_first_column_only() {
    let kit = "| Name | Content |\n\
               | `torture-zpl-002-b` | Same as `torture-zpl-001-a` |\n\
               | `torture-zpl-001-a` | Text |\n\
               | `hw-zpl-001-c` | Text |\n";
    assert_eq!(
        torture_kit_names(kit),
        ["torture-zpl-001-a", "torture-zpl-002-b"]
    );
}

#[test]
fn torture_kit_lists_exactly_the_committed_torture_cases() {
    let cases = load_cases(&corpus_dir().join("cases")).expect("corpus loads");
    let committed: Vec<&str> = cases
        .iter()
        .filter(|case| case.record.torture)
        .map(|case| case.name.as_str())
        .collect();
    assert_eq!(torture_kit_names(&corpus_doc("TORTURE.md")), committed);
}

#[test]
fn readme_counts_the_torture_cases_by_origin() {
    let cases = load_cases(&corpus_dir().join("cases")).expect("corpus loads");
    let torture: Vec<&Case> = cases.iter().filter(|case| case.record.torture).collect();
    let driver = torture
        .iter()
        .filter(|case| case.record.provenance.origin == Origin::AuthoringTool)
        .count();
    let by_hand = torture.len() - driver;
    let readme = corpus_doc("README.md");
    for sentence in [
        format!("{driver} are printer driver output"),
        format!("and {by_hand} are written by hand"),
    ] {
        assert!(readme.contains(&sentence), "README lacks `{sentence}`");
    }
}

fn write_summary(path: &Path, summary: &str) {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .expect("summary file opens");
    file.write_all(summary.as_bytes())
        .expect("summary is written");
}

/// The end-to-end corpus run. `GOLDEN_CORPUS_SUMMARY` names a file the summary is
/// appended to; the CI job points it at the job summary.
#[test]
#[ignore = "run by the golden-corpus CI job and scripts/verify.sh"]
fn golden_corpus_holds() {
    let cases = load_cases(&corpus_dir().join("cases")).expect("corpus loads");
    // A removed case must fail the run: under TORTURE_CASES torture cases the threshold
    // would stop applying.
    assert!(
        cases.len() >= CORPUS_CASES,
        "the corpus holds {} cases; it must keep at least {CORPUS_CASES}",
        cases.len()
    );
    let torture = cases.iter().filter(|case| case.record.torture).count();
    assert!(
        torture >= TORTURE_CASES,
        "the corpus holds {torture} torture cases; it must keep at least {TORTURE_CASES}"
    );
    let report = run(&cases);
    let summary = report.summary();
    println!("{summary}");
    if let Some(path) = std::env::var_os("GOLDEN_CORPUS_SUMMARY") {
        write_summary(Path::new(&path), &summary);
    }
    let failures = report.failures();
    assert!(
        failures.is_empty(),
        "golden corpus failed:\n{}",
        failures.join("\n")
    );
}

/// Fewest cases the committed corpus holds.
const CORPUS_CASES: usize = 100;

/// Tolerance pairs of the calibration, as (shapes, text) in dots, from strictest to loosest.
///
/// The pair of the specification is (1, 2). The others bracket it on both sides.
const CALIBRATION_GRID: [(u32, u32); 8] = [
    (0, 0),
    (0, 2),
    (1, 0),
    (1, 1),
    (1, 2),
    (2, 2),
    (2, 3),
    (3, 4),
];

/// Measures what each tolerance pair of [`CALIBRATION_GRID`] lets through on the corpus.
///
/// Prints one row per pair: passing cases, then passing and judged layers. The figures feed
/// the calibration section of `tests/corpus/README.md`. The run only fails when a looser
/// pair passes fewer cases than a stricter one, which no tolerance rule allows.
#[test]
#[ignore = "calibration run, started by hand when the tolerances are reviewed"]
fn tolerance_calibration() {
    let cases = load_cases(&corpus_dir().join("cases")).expect("corpus loads");
    println!("| Shapes | Text | Passing cases | Passing layers |");
    println!("| --- | --- | --- | --- |");
    let mut passing_by_pair = Vec::new();
    for (shape_dots, text_dots) in CALIBRATION_GRID {
        let report = run_with(
            &cases,
            Tolerances {
                shape_dots,
                text_dots,
            },
        );
        let (layers_passed, layers_judged) = report.layer_rate();
        println!(
            "| {shape_dots} | {text_dots} | {} / {} | {layers_passed} / {layers_judged} |",
            report.passing(),
            report.total()
        );
        passing_by_pair.push(((shape_dots, text_dots), report.passing()));
    }
    for (stricter, looser) in passing_by_pair
        .iter()
        .flat_map(|a| passing_by_pair.iter().map(move |b| (a, b)))
        .filter(|(a, b)| a.0.0 <= b.0.0 && a.0.1 <= b.0.1)
    {
        assert!(
            stricter.1 <= looser.1,
            "tolerances {:?} pass {} cases but the looser {:?} pass {}",
            stricter.0,
            stricter.1,
            looser.0,
            looser.1
        );
    }
}
