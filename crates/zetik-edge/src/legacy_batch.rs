//! Batch import of legacy streams: one template per label structure.
//!
//! The streams of a batch that share a label structure become one template whose
//! changing fields are string variables. The grouping itself lives in `zetik-migrate`;
//! this module reads the streams of a folder, checks the edition, and writes the
//! templates and the reports.
//!
//! Batch import needs [`EdgeCapability::BatchImport`], which the Pro edition enables.
//! The import of a single stream needs no capability.

// Rust guideline compliant 2026-10-09

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use zetik_migrate::{
    BatchImport, GroupImport, GroupReport, ImportOptions, LegacyLanguage, StreamFailure,
    import_batch, parse_legacy,
};

use crate::entitlement::{EdgeCapability, EntitlementProvider, require_capability};
use crate::error::EdgeError;
use crate::legacy_import::{
    MAX_LEGACY_FILE_BYTES, asset_file, language_of, new_document_id, profile_for, read_bounded,
};

/// Print density assumed when the caller gives none, in dots per inch.
const DEFAULT_DPI: u16 = 203;

/// Largest number of legacy streams read from one folder.
const MAX_FOLDER_STREAMS: usize = 1000;

/// Largest legacy stream file read from a folder, in bytes.
const MAX_FOLDER_STREAM_BYTES: u64 = MAX_LEGACY_FILE_BYTES;

/// Most bytes the legacy stream files of one folder hold together.
///
/// A file over [`MAX_FOLDER_STREAM_BYTES`] is never read and does not count.
const MAX_FOLDER_TOTAL_BYTES: u64 = 64 * 1024 * 1024;

/// Name of the feature in the refusal message of a lower edition.
pub(crate) const BATCH_FEATURE: &str = "batch imports";

/// One legacy stream of a batch, before it is parsed.
pub(crate) struct BatchSource {
    /// Display name of the stream. It is only reported, never used as a path.
    pub(crate) name: String,
    /// Raw bytes of the stream.
    pub(crate) bytes: Vec<u8>,
    /// Language of the stream, or why the stream cannot take part in the batch.
    pub(crate) language: Result<LegacyLanguage, String>,
}

/// Groups and imports the streams of a batch.
///
/// The stream indexes of the result are indexes into `sources`. A source without a
/// language is listed in the failures with its reason.
pub(crate) fn run_batch(
    sources: &[BatchSource],
    dpi: u16,
    strict: bool,
) -> Result<BatchImport, EdgeError> {
    let profile = profile_for(dpi)?;
    let mut parsed = Vec::new();
    let mut origin = Vec::new();
    let mut failures = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        match &source.language {
            Ok(language) => {
                parsed.push(parse_legacy(&source.bytes, *language));
                origin.push(index);
            }
            Err(reason) => failures.push(StreamFailure {
                stream: index,
                error: reason.clone(),
            }),
        }
    }

    // One identifier per stream is enough: a batch never has more groups than streams.
    let mut ids = parsed
        .iter()
        .map(|_| new_document_id())
        .collect::<Result<Vec<_>, _>>()?
        .into_iter();
    let first = new_document_id()?;
    let options = ImportOptions::new(first)
        .with_profile(profile)
        .with_strict(strict);
    let mut batch = import_batch(&parsed, &options, || ids.next().unwrap_or(first));

    let input_index = |index: usize| origin.get(index).copied().unwrap_or(index);
    for group in &mut batch.groups {
        for stream in &mut group.report.streams {
            stream.stream = input_index(stream.stream);
        }
    }
    for failure in &mut batch.failures {
        failure.stream = input_index(failure.stream);
    }
    batch.failures.append(&mut failures);
    batch.failures.sort_by_key(|failure| failure.stream);
    Ok(batch)
}

/// Describes a folder of legacy streams to import in one batch.
///
/// # Examples
///
/// ```
/// use zetik_edge::LegacyBatchImportRequest;
///
/// let request = LegacyBatchImportRequest::new("legacy-labels").with_dpi(300);
/// assert_eq!(request.dpi(), 300);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyBatchImportRequest {
    input_dir: PathBuf,
    output_dir: Option<PathBuf>,
    dpi: u16,
    strict: bool,
}

impl LegacyBatchImportRequest {
    /// Creates a request for the streams of `input_dir` at 203 dpi.
    ///
    /// The results go to the `zetik-import` directory inside `input_dir`.
    #[must_use]
    pub fn new(input_dir: impl AsRef<Path>) -> Self {
        Self {
            input_dir: input_dir.as_ref().to_path_buf(),
            output_dir: None,
            dpi: DEFAULT_DPI,
            strict: false,
        }
    }

    /// Sets the directory the templates and the reports are written to.
    #[must_use]
    pub fn with_output_dir(mut self, path: impl AsRef<Path>) -> Self {
        self.output_dir = Some(path.as_ref().to_path_buf());
        self
    }

    /// Sets the print density of the legacy printer, in dots per inch.
    #[must_use]
    pub const fn with_dpi(mut self, dpi: u16) -> Self {
        self.dpi = dpi;
        self
    }

    /// Turns strict mode on or off.
    ///
    /// In strict mode a stream with an unknown command fails and is listed in the
    /// failures. The other streams of the batch are still imported.
    #[must_use]
    pub const fn with_strict(mut self, strict: bool) -> Self {
        self.strict = strict;
        self
    }

    /// Returns the print density of the request, in dots per inch.
    #[must_use]
    pub const fn dpi(&self) -> u16 {
        self.dpi
    }

    /// Returns the folder the legacy streams are read from.
    #[must_use]
    pub fn input_dir(&self) -> &Path {
        &self.input_dir
    }
}

/// Template and report files of one label structure of a batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyBatchGroupOutcome {
    /// Path of the written template, an IR document.
    pub ir_path: PathBuf,
    /// Path of the written group report.
    pub report_path: PathBuf,
    /// Directory the image assets were written to, when the template references any.
    pub assets_dir: Option<PathBuf>,
    /// Number of image asset files written under `assets_dir`.
    pub asset_files: usize,
    /// Legacy stream files the group holds, in the order of `report.streams`.
    pub files: Vec<PathBuf>,
    /// Fields, per-stream verdicts and review notes of the group.
    ///
    /// The stream indexes are indexes into [`LegacyBatchImportOutcome::sources`].
    pub report: GroupReport,
}

/// One legacy stream file a batch could not import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyBatchFailure {
    /// Path of the legacy stream file.
    pub file: PathBuf,
    /// Why the import failed.
    pub error: String,
}

/// Summarizes one finished batch import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyBatchImportOutcome {
    /// Directory the templates and the reports were written to.
    pub output_dir: PathBuf,
    /// Path of the batch report, `batch.report.json`.
    pub report_path: PathBuf,
    /// Legacy stream files of the batch, sorted by file name.
    pub sources: Vec<PathBuf>,
    /// One entry per label structure, in order of first appearance.
    pub groups: Vec<LegacyBatchGroupOutcome>,
    /// Legacy stream files that could not be imported.
    pub failures: Vec<LegacyBatchFailure>,
}

/// One source file of a report written to disk.
#[derive(Serialize)]
struct SourceEntry {
    stream: usize,
    file: String,
}

/// Group report written to `structure-<n>.report.json`.
#[derive(Serialize)]
struct GroupReportFile<'a> {
    ir_document: &'a str,
    sources: Vec<SourceEntry>,
    #[serde(flatten)]
    report: &'a GroupReport,
}

/// One group of the batch report.
#[derive(Serialize)]
struct BatchGroupEntry {
    structure: usize,
    ir_document: String,
    report: String,
    streams: Vec<usize>,
}

/// One failed stream of the batch report.
#[derive(Serialize)]
struct BatchFailureEntry<'a> {
    stream: usize,
    file: String,
    error: &'a str,
}

/// Batch report written to `batch.report.json`.
#[derive(Serialize)]
struct BatchReportFile<'a> {
    dpi: u16,
    strict: bool,
    variable_kinds_inferred: bool,
    sources: Vec<SourceEntry>,
    groups: Vec<BatchGroupEntry>,
    failures: Vec<BatchFailureEntry<'a>>,
}

/// Imports the legacy streams of a folder, one template per label structure.
///
/// The `.zpl`, `.tspl` and `.prn` files directly inside the input folder are read in
/// file name order; sub-folders are not visited. Streams that share a label structure
/// (the same commands and parameters, different field data) give one template. A field
/// whose data differs across the streams of a group is a string variable of the
/// template. A field that never changed stays static, and the group report says so.
/// The kind of a variable is never inferred from its data.
///
/// The output directory receives, for the n-th label structure:
///
/// - `structure-<n>.ir.json`, the template;
/// - `structure-<n>.report.json`, the group report with one verdict per stream;
/// - `structure-<n>.ir.assets/legacy/<layer id>.pbm`, one file per image of the template.
///
/// `batch.report.json` lists the source files, the groups and the failed streams. A
/// stream that cannot be imported is listed there and does not stop the batch.
///
/// # Errors
///
/// Returns [`EdgeError::Forbidden`] naming the required edition when `entitlement`
/// does not enable [`EdgeCapability::BatchImport`]. Returns [`EdgeError::BadRequest`]
/// when the print density is not 203, 300 or 600 dpi, when the folder holds no legacy
/// stream file, when it holds more than 1000 of them, or when they hold more than
/// 64 MiB together. Returns [`EdgeError::Io`] when
/// the folder cannot be read or an output cannot be written.
pub fn import_legacy_folder(
    request: &LegacyBatchImportRequest,
    entitlement: &dyn EntitlementProvider,
) -> Result<LegacyBatchImportOutcome, EdgeError> {
    require_capability(entitlement, EdgeCapability::BatchImport, BATCH_FEATURE)?;
    profile_for(request.dpi)?;

    let files = stream_files(&request.input_dir)?;
    check_folder_size(&request.input_dir, &files)?;
    let sources = files
        .iter()
        .map(|path| read_source(path))
        .collect::<Result<Vec<_>, _>>()?;
    let batch = run_batch(&sources, request.dpi, request.strict)?;

    let output_dir = request
        .output_dir
        .clone()
        .unwrap_or_else(|| request.input_dir.join("zetik-import"));
    fs::create_dir_all(&output_dir)?;

    let name_of = |index: usize| {
        sources
            .get(index)
            .map_or_else(String::new, |source| source.name.clone())
    };
    let path_of = |index: usize| files.get(index).cloned().unwrap_or_default();

    let mut groups = Vec::new();
    let mut entries = Vec::new();
    for (structure, group) in (1_usize..).zip(&batch.groups) {
        let (entry, outcome) = write_group(&output_dir, structure, group, &sources, &files)?;
        entries.push(entry);
        groups.push(outcome);
    }

    let report_path = output_dir.join("batch.report.json");
    let report_json = to_json(&BatchReportFile {
        dpi: request.dpi,
        strict: request.strict,
        variable_kinds_inferred: false,
        sources: (0..sources.len())
            .map(|stream| SourceEntry {
                stream,
                file: name_of(stream),
            })
            .collect(),
        groups: entries,
        failures: batch
            .failures
            .iter()
            .map(|failure| BatchFailureEntry {
                stream: failure.stream,
                file: name_of(failure.stream),
                error: &failure.error,
            })
            .collect(),
    })?;
    fs::write(&report_path, report_json)?;

    Ok(LegacyBatchImportOutcome {
        output_dir,
        report_path,
        groups,
        failures: batch
            .failures
            .iter()
            .map(|failure| LegacyBatchFailure {
                file: path_of(failure.stream),
                error: failure.error.clone(),
            })
            .collect(),
        sources: files,
    })
}

/// Writes the template, the group report and the assets of one label structure.
///
/// `structure` is the 1-based rank of the label structure in the batch. `sources` and
/// `files` are the streams of the batch and their paths, in the same order.
fn write_group(
    output_dir: &Path,
    structure: usize,
    group: &GroupImport,
    sources: &[BatchSource],
    files: &[PathBuf],
) -> Result<(BatchGroupEntry, LegacyBatchGroupOutcome), EdgeError> {
    let ir_name = format!("structure-{structure:03}.ir.json");
    let report_name = format!("structure-{structure:03}.report.json");
    let ir_path = output_dir.join(&ir_name);
    let report_path = output_dir.join(&report_name);
    let assets_dir = ir_path.with_extension("assets");
    let streams: Vec<usize> = group.report.streams.iter().map(|s| s.stream).collect();

    let ir_json =
        group.template.document.to_canonical_json().map_err(|err| {
            EdgeError::BadRequest(format!("imported document is not valid: {err}"))
        })?;
    let report_json = to_json(&GroupReportFile {
        ir_document: &ir_name,
        sources: streams
            .iter()
            .map(|&stream| SourceEntry {
                stream,
                file: sources
                    .get(stream)
                    .map_or_else(String::new, |source| source.name.clone()),
            })
            .collect(),
        report: &group.report,
    })?;
    let asset_files = group
        .template
        .assets
        .iter()
        .map(|(asset_ref, asset)| asset_file(&assets_dir, asset_ref, asset))
        .collect::<Result<Vec<_>, _>>()?;

    fs::write(&ir_path, ir_json)?;
    fs::write(&report_path, report_json)?;
    for (path, bytes) in &asset_files {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, bytes)?;
    }

    let entry = BatchGroupEntry {
        structure,
        ir_document: ir_name,
        report: report_name,
        streams: streams.clone(),
    };
    let outcome = LegacyBatchGroupOutcome {
        ir_path,
        report_path,
        assets_dir: (!asset_files.is_empty()).then_some(assets_dir),
        asset_files: asset_files.len(),
        files: streams
            .iter()
            .map(|&stream| files.get(stream).cloned().unwrap_or_default())
            .collect(),
        report: group.report.clone(),
    };
    Ok((entry, outcome))
}

/// Serializes a report to indented JSON.
fn to_json(value: &impl Serialize) -> Result<String, EdgeError> {
    serde_json::to_string_pretty(value)
        .map_err(|err| EdgeError::BadRequest(format!("import report is not valid: {err}")))
}

/// Lists the legacy stream files directly inside `dir`, sorted by file name.
fn stream_files(dir: &Path) -> Result<Vec<PathBuf>, EdgeError> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let known = path
            .extension()
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
            .is_some_and(|extension| matches!(extension.as_str(), "zpl" | "tspl" | "prn"));
        if known && entry.file_type()?.is_file() {
            files.push(path);
        }
    }
    if files.is_empty() {
        return Err(EdgeError::BadRequest(format!(
            "'{}' holds no legacy stream file (.zpl, .tspl or .prn)",
            dir.display()
        )));
    }
    if files.len() > MAX_FOLDER_STREAMS {
        return Err(EdgeError::BadRequest(format!(
            "'{}' holds {} legacy stream files; a batch takes at most {MAX_FOLDER_STREAMS}",
            dir.display(),
            files.len()
        )));
    }
    files.sort_by_key(|path| path.file_name().map(std::ffi::OsStr::to_os_string));
    Ok(files)
}

/// Refuses a folder whose readable stream files hold too many bytes together.
///
/// Only file sizes are read. A file over the per-file limit is skipped by the batch,
/// so it does not count toward the total.
fn check_folder_size(dir: &Path, files: &[PathBuf]) -> Result<(), EdgeError> {
    let mut total = 0_u64;
    for path in files {
        let size = fs::metadata(path)?.len();
        if size <= MAX_FOLDER_STREAM_BYTES {
            total = total.saturating_add(size);
        }
    }
    if total > MAX_FOLDER_TOTAL_BYTES {
        return Err(EdgeError::BadRequest(format!(
            "the legacy stream files of '{}' hold {total} bytes together; a batch takes at \
             most {MAX_FOLDER_TOTAL_BYTES} bytes",
            dir.display()
        )));
    }
    Ok(())
}

/// Reads one legacy stream file of a folder.
///
/// A file that is too large or whose language cannot be told is kept as a source
/// without a language, so the batch reports it and goes on.
fn read_source(path: &Path) -> Result<BatchSource, EdgeError> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Some(bytes) = read_bounded(path, MAX_FOLDER_STREAM_BYTES)? else {
        return Ok(BatchSource {
            name,
            bytes: Vec::new(),
            language: Err(format!(
                "the file is too large; a legacy stream of a batch is at most \
                 {MAX_FOLDER_STREAM_BYTES} bytes"
            )),
        });
    };
    let language = language_of(path, &bytes).map_err(|err| err.to_string());
    Ok(BatchSource {
        name,
        bytes,
        language,
    })
}
