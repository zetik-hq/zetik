//! Corpus runner: loads cases from a directory, judges each one and reports the figures.
//!
//! A case is a legacy stream (`<name>.zpl`, `<name>.tspl` or `<name>.prn`) and its record
//! (`<name>.json`) in the same directory. The format is documented in
//! `tests/corpus/README.md`. All file access of the corpus lives here; the engine itself
//! performs no I/O.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::fs;
use std::path::Path;

use serde::Deserialize;
use zetik_ir::DocumentId;
use zetik_migrate::{
    ElementKind, Equivalence, ImportOptions, LegacyLanguage, LegacyStream, Tolerances,
    detect_language, import, parse_legacy,
};
use zetik_render::ThermalHeadProfile;

/// Number of torture cases of the complete corpus. The threshold applies from this count.
pub const TORTURE_CASES: usize = 25;
/// Fewest passing torture cases the run accepts once [`TORTURE_CASES`] are present.
///
/// 23 of 25 is the published fidelity figure of the migration suite.
pub const TORTURE_THRESHOLD: usize = 23;
/// Whether a shortfall under [`TORTURE_THRESHOLD`] fails the run.
///
/// `true` since the support matrix reached 23 of 25 (issue #100), so a regression under
/// the threshold fails the run. With `false` the run reports the shortfall in its
/// summary without failing.
pub const TORTURE_THRESHOLD_ENFORCED: bool = true;

/// Torture cases under the threshold: how many pass, out of how many.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TortureShortfall {
    /// Torture cases that pass.
    pub passing: usize,
    /// Torture cases of the run.
    pub total: usize,
}

impl fmt::Display for TortureShortfall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} of {} torture cases pass; at least {TORTURE_THRESHOLD} must",
            self.passing, self.total
        )
    }
}

/// Document identifier given to every imported case. Its value does not affect a verdict.
const DOCUMENT_ID: DocumentId = DocumentId::from_bytes([0x96; 16]);

/// Legacy language of a case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// ZPL II.
    Zpl,
    /// TSPL.
    Tspl,
}

impl Language {
    const fn label(self) -> &'static str {
        match self {
            Self::Zpl => "zpl",
            Self::Tspl => "tspl",
        }
    }

    const fn engine(self) -> LegacyLanguage {
        match self {
            Self::Zpl => LegacyLanguage::Zpl,
            Self::Tspl => LegacyLanguage::Tspl,
        }
    }
}

/// Where the bytes of a case come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Origin {
    /// Written by hand by a maintainer.
    HandWritten,
    /// Printed to a file by a real authoring tool through a printer driver.
    AuthoringTool,
}

/// Provenance of a case: enough to produce the stream again.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    /// Where the bytes come from.
    pub origin: Origin,
    /// Authoring tool, such as the product name.
    pub tool: Option<String>,
    /// Version of the authoring tool.
    pub version: Option<String>,
    /// Printer driver and its version.
    pub driver: Option<String>,
    /// Free remark, such as why a torture case had to be written by hand.
    pub note: Option<String>,
}

/// Record of one corpus case.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaseRecord {
    /// Legacy language of the stream.
    pub language: Language,
    /// Resolution the stream was produced for: 203, 300 or 600.
    pub dpi: u16,
    /// `true` for one of the torture cases.
    pub torture: bool,
    /// `true` once the case has passed: from then on a failure fails the run.
    pub locked: bool,
    /// Where the stream comes from.
    pub provenance: Provenance,
}

impl CaseRecord {
    /// Parses and validates a record.
    ///
    /// # Errors
    ///
    /// Returns a message when the JSON is malformed, has an unknown or missing field, a
    /// dpi no print head has, or a provenance too thin to reproduce the stream.
    pub fn parse(json: &str) -> Result<Self, String> {
        let record: Self = serde_json::from_str(json).map_err(|error| error.to_string())?;
        if profile(record.dpi).is_none() {
            return Err(format!("dpi {} is not 203, 300 or 600", record.dpi));
        }
        let provenance = &record.provenance;
        if provenance.origin == Origin::AuthoringTool {
            for (field, value) in [
                ("tool", &provenance.tool),
                ("version", &provenance.version),
                ("driver", &provenance.driver),
            ] {
                if is_blank(value.as_ref()) {
                    return Err(format!("authoring-tool provenance needs `{field}`"));
                }
            }
        } else if record.torture && is_blank(provenance.note.as_ref()) {
            return Err(
                "a hand-written torture case needs a provenance `note` that says why".to_owned(),
            );
        }
        Ok(record)
    }
}

fn is_blank(value: Option<&String>) -> bool {
    value.is_none_or(|text| text.trim().is_empty())
}

const fn profile(dpi: u16) -> Option<ThermalHeadProfile> {
    match dpi {
        203 => Some(ThermalHeadProfile::Dpi203),
        300 => Some(ThermalHeadProfile::Dpi300),
        600 => Some(ThermalHeadProfile::Dpi600),
        _ => None,
    }
}

/// One corpus case: a legacy stream and its record.
#[derive(Debug, Clone)]
pub struct Case {
    /// File name without extension.
    pub name: String,
    /// Extension of the stream file: `zpl`, `tspl` or `prn`.
    pub extension: String,
    /// Bytes of the legacy stream.
    pub stream: Vec<u8>,
    /// Record of the case.
    pub record: CaseRecord,
}

/// Result of one case.
#[derive(Debug, Clone)]
pub struct CaseOutcome {
    /// Name of the case.
    pub name: String,
    /// `true` for a torture case.
    pub torture: bool,
    /// `true` for a locked case.
    pub locked: bool,
    /// `true` when the case passed.
    pub passed: bool,
    /// Why the case failed; empty when it passed.
    pub reason: String,
    /// Kind and result of every judged layer.
    pub layers: Vec<(String, bool)>,
}

/// Loads every case of `dir`, in name order.
///
/// # Errors
///
/// Returns a message when the directory cannot be read, a stream has no record, a record
/// has no stream or is invalid, or two streams share one name.
pub fn load_cases(dir: &Path) -> Result<Vec<Case>, String> {
    let mut streams: BTreeMap<String, (String, Vec<u8>)> = BTreeMap::new();
    let mut records: BTreeMap<String, String> = BTreeMap::new();
    let entries = fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|error| error.to_string())?.path();
        let (Some(stem), Some(extension)) = (
            path.file_stem().and_then(|stem| stem.to_str()),
            path.extension().and_then(|extension| extension.to_str()),
        ) else {
            continue;
        };
        let read_error = |error: std::io::Error| format!("{}: {error}", path.display());
        match extension {
            "zpl" | "tspl" | "prn" => {
                let bytes = fs::read(&path).map_err(read_error)?;
                if let Some((other, _)) =
                    streams.insert(stem.to_owned(), (extension.to_owned(), bytes))
                {
                    return Err(format!(
                        "{stem}.{extension} and {stem}.{other} share one record"
                    ));
                }
            }
            "json" => {
                let json = fs::read_to_string(&path).map_err(read_error)?;
                records.insert(stem.to_owned(), json);
            }
            _ => {}
        }
    }

    let mut cases = Vec::with_capacity(streams.len());
    for (name, (extension, stream)) in streams {
        let json = records
            .remove(&name)
            .ok_or_else(|| format!("{name}.{extension} has no record {name}.json"))?;
        let record = CaseRecord::parse(&json).map_err(|error| format!("{name}.json: {error}"))?;
        cases.push(Case {
            name,
            extension,
            stream,
            record,
        });
    }
    if let Some(name) = records.keys().next() {
        return Err(format!("{name}.json has no legacy stream"));
    }
    Ok(cases)
}

/// Judges every case with the tolerances of the specification and collects the outcomes.
pub fn run(cases: &[Case]) -> CorpusReport {
    run_with(cases, Tolerances::default())
}

/// Judges every case with `tolerances` and collects the outcomes.
///
/// The corpus run uses [`run`]. This entry point serves the tolerance calibration, which
/// measures what other tolerances would let through.
pub fn run_with(cases: &[Case], tolerances: Tolerances) -> CorpusReport {
    CorpusReport {
        outcomes: cases.iter().map(|case| judge(case, tolerances)).collect(),
    }
}

/// Imports one case in strict mode and decides whether it passes.
///
/// A case passes when its verdict is equivalent. Strict mode already refuses a stream with
/// a command outside the support matrix, and a skipped command leaves the verdict incomplete.
/// A torture case also fails when the report lists a raster fallback for an element that
/// was not already an image in the stream, whatever the verdict.
fn judge(case: &Case, tolerances: Tolerances) -> CaseOutcome {
    let mut outcome = CaseOutcome {
        name: case.name.clone(),
        torture: case.record.torture,
        locked: case.record.locked,
        passed: false,
        reason: String::new(),
        layers: Vec::new(),
    };
    let stream = match parse(case) {
        Ok(stream) => stream,
        Err(reason) => {
            outcome.reason = reason;
            return outcome;
        }
    };
    let Some(profile) = profile(case.record.dpi) else {
        outcome.reason = format!("dpi {} is not 203, 300 or 600", case.record.dpi);
        return outcome;
    };
    let options = ImportOptions::new(DOCUMENT_ID)
        .with_profile(profile)
        .with_tolerances(tolerances)
        .with_strict(true);
    let report = match import(&stream, &options) {
        Ok(import) => import.report,
        Err(error) => {
            outcome.reason = error.to_string();
            return outcome;
        }
    };
    let Some(verdict) = report.verdict else {
        "the import report carries no verdict".clone_into(&mut outcome.reason);
        return outcome;
    };
    outcome.layers = verdict
        .layers
        .iter()
        .map(|layer| (format!("{:?}", layer.kind), layer.passed))
        .collect();
    // A torture case keeps every element native unless the stream already carried it as
    // an image: a bitmap prints the same dots but can no longer be edited or bound to
    // data, so it must not count toward the fidelity threshold.
    let rasterized: Vec<String> = report
        .raster_fallbacks
        .iter()
        .filter(|fallback| case.record.torture && fallback.kind != ElementKind::Graphic)
        .map(|fallback| {
            format!(
                "{} at line {} became a raster fallback: {}",
                fallback.command, fallback.line, fallback.reason
            )
        })
        .collect();
    if !rasterized.is_empty() {
        outcome.reason = format!(
            "torture case with a native element as an image; {}",
            rasterized.join("; ")
        );
    } else if verdict.outcome == Equivalence::Equivalent {
        outcome.passed = true;
    } else {
        let failed: Vec<String> = verdict
            .layers
            .iter()
            .filter(|layer| !layer.passed)
            .map(|layer| format!("{:?} at line {}: {}", layer.kind, layer.line, layer.detail))
            .chain(report.skipped_commands.iter().map(|skipped| {
                format!(
                    "{} skipped at line {}: {}",
                    skipped.name, skipped.line, skipped.detail
                )
            }))
            .collect();
        outcome.reason = format!("verdict {:?}; {}", verdict.outcome, failed.join("; "));
    }
    outcome
}

/// Parses the stream of a case after checking its language against its record.
///
/// The extension gives the language of a `.zpl` or `.tspl` file. A `.prn` file is read by
/// content, as the engine does for driver output.
fn parse(case: &Case) -> Result<LegacyStream, String> {
    let language = case.record.language;
    let agrees = match case.extension.as_str() {
        "zpl" => language == Language::Zpl,
        "tspl" => language == Language::Tspl,
        "prn" => true,
        _ => false,
    };
    if !agrees {
        return Err(format!(
            "extension .{} contradicts the record language {}",
            case.extension,
            language.label()
        ));
    }
    if case.extension == "prn" {
        match detect_language(&case.stream) {
            Some(detected) if detected == language.engine() => {}
            Some(detected) => {
                return Err(format!(
                    "content is detected as {detected}, which contradicts the record language {}",
                    language.label()
                ));
            }
            None => return Err("content is neither ZPL II nor TSPL".to_owned()),
        }
    }
    Ok(parse_legacy(&case.stream, language.engine()))
}

/// Outcomes of a corpus run and the figures derived from them.
#[derive(Debug, Clone)]
pub struct CorpusReport {
    outcomes: Vec<CaseOutcome>,
}

impl CorpusReport {
    /// Outcomes in case order.
    pub fn outcomes(&self) -> &[CaseOutcome] {
        &self.outcomes
    }

    /// Number of cases.
    pub const fn total(&self) -> usize {
        self.outcomes.len()
    }

    /// Number of passing cases.
    pub fn passing(&self) -> usize {
        self.count(|outcome| outcome.passed)
    }

    /// Passing and judged layers over all cases.
    pub fn layer_rate(&self) -> (usize, usize) {
        self.layer_rates()
            .values()
            .fold((0, 0), |sum, rate| (sum.0 + rate.0, sum.1 + rate.1))
    }

    /// Passing and judged layers of one kind, or `None` when no layer has that kind.
    pub fn layer_rate_of(&self, kind: &str) -> Option<(usize, usize)> {
        self.layer_rates().get(kind).copied()
    }

    /// Reasons the run fails; empty when it holds.
    ///
    /// Applies the torture threshold as [`TORTURE_THRESHOLD_ENFORCED`] says; see
    /// [`failures_when`](Self::failures_when).
    pub fn failures(&self) -> Vec<String> {
        self.failures_when(TORTURE_THRESHOLD_ENFORCED)
    }

    /// Reasons the run fails, with the torture threshold enforced or not.
    ///
    /// The run fails when a locked case fails. With `threshold_enforced` it also fails on
    /// a [`torture_shortfall`](Self::torture_shortfall).
    pub fn failures_when(&self, threshold_enforced: bool) -> Vec<String> {
        let mut failures: Vec<String> = self
            .outcomes
            .iter()
            .filter(|outcome| outcome.locked && !outcome.passed)
            .map(|outcome| format!("locked case {} failed: {}", outcome.name, outcome.reason))
            .collect();
        if threshold_enforced {
            failures.extend(
                self.torture_shortfall()
                    .map(|shortfall| shortfall.to_string()),
            );
        }
        failures
    }

    /// Counts of the torture cases when they are under the threshold; `None` when they hold.
    ///
    /// There is a shortfall when fewer than [`TORTURE_THRESHOLD`] torture cases pass once
    /// [`TORTURE_CASES`] are present. Below that count the threshold does not apply.
    pub fn torture_shortfall(&self) -> Option<TortureShortfall> {
        let total = self.count(|outcome| outcome.torture);
        let passing = self.count(|outcome| outcome.torture && outcome.passed);
        (total >= TORTURE_CASES && passing < TORTURE_THRESHOLD)
            .then_some(TortureShortfall { passing, total })
    }

    /// Markdown summary: passing counts, per-layer rate, failing cases and run failures.
    pub fn summary(&self) -> String {
        let mut text = String::from("## Golden corpus\n\n| Figure | Count |\n| --- | --- |\n");
        let torture = self.count(|outcome| outcome.torture);
        let torture_passing = self.count(|outcome| outcome.torture && outcome.passed);
        let locked = self.count(|outcome| outcome.locked);
        let locked_passing = self.count(|outcome| outcome.locked && outcome.passed);
        // Writing to a `String` cannot fail.
        let _ = writeln!(
            text,
            "| Passing cases | {} / {} |",
            self.passing(),
            self.total()
        );
        let _ = writeln!(
            text,
            "| Passing torture cases | {torture_passing} / {torture} |"
        );
        let _ = writeln!(
            text,
            "| Passing locked cases | {locked_passing} / {locked} |"
        );
        if torture < TORTURE_CASES {
            let _ = writeln!(
                text,
                "\nThe threshold of {TORTURE_THRESHOLD} passing torture cases applies from \
                 {TORTURE_CASES} torture cases; the corpus has {torture}."
            );
        }
        if !TORTURE_THRESHOLD_ENFORCED && let Some(shortfall) = self.torture_shortfall() {
            let _ = writeln!(text, "\nTorture threshold not enforced yet: {shortfall}.");
        }

        text.push_str("\n| Layers | Passing | Rate |\n| --- | --- | --- |\n");
        let (passed, judged) = self.layer_rate();
        let _ = writeln!(
            text,
            "| All layers | {passed} / {judged} | {} |",
            percent(passed, judged)
        );
        for (kind, (passed, judged)) in self.layer_rates() {
            let _ = writeln!(
                text,
                "| {kind} | {passed} / {judged} | {} |",
                percent(passed, judged)
            );
        }

        let failing: Vec<&CaseOutcome> = self.outcomes.iter().filter(|o| !o.passed).collect();
        if !failing.is_empty() {
            text.push_str(
                "\n| Failing case | Torture | Locked | Reason |\n| --- | --- | --- | --- |\n",
            );
            for outcome in failing {
                let _ = writeln!(
                    text,
                    "| {} | {} | {} | {} |",
                    outcome.name,
                    yes_no(outcome.torture),
                    yes_no(outcome.locked),
                    outcome.reason.replace('|', "\\|").replace('\n', " ")
                );
            }
        }
        let unlocked: Vec<&str> = self
            .outcomes
            .iter()
            .filter(|outcome| outcome.passed && !outcome.locked)
            .map(|outcome| outcome.name.as_str())
            .collect();
        if !unlocked.is_empty() {
            let _ = writeln!(
                text,
                "\nPassing but not locked yet: {}.",
                unlocked.join(", ")
            );
        }
        let failures = self.failures();
        if failures.is_empty() {
            text.push_str("\nResult: the corpus holds.\n");
        } else {
            text.push_str("\nResult: the corpus fails.\n\n");
            for failure in failures {
                let _ = writeln!(text, "- {failure}");
            }
        }
        text
    }

    fn count(&self, keep: impl Fn(&CaseOutcome) -> bool) -> usize {
        self.outcomes.iter().filter(|outcome| keep(outcome)).count()
    }

    /// Passing and judged layers per element kind.
    fn layer_rates(&self) -> BTreeMap<String, (usize, usize)> {
        let mut rates: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for (kind, passed) in self.outcomes.iter().flat_map(|outcome| &outcome.layers) {
            let rate = rates.entry(kind.clone()).or_default();
            rate.0 += usize::from(*passed);
            rate.1 += 1;
        }
        rates
    }
}

/// Whole percentage of `passed` in `judged`, rounded down; a dash when nothing was judged.
fn percent(passed: usize, judged: usize) -> String {
    (passed * 100)
        .checked_div(judged)
        .map_or_else(|| "-".to_owned(), |rate| format!("{rate}%"))
}

const fn yes_no(flag: bool) -> &'static str {
    if flag { "yes" } else { "no" }
}
