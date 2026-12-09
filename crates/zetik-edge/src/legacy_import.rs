//! Legacy label file import into an IR document and an import report.

// Rust guideline compliant 2026-10-09

use std::fmt;
use std::fs;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use zetik_ir::{DocumentId, LabelDocument};
use zetik_migrate::{
    Equivalence, Import, ImportOptions, LegacyLanguage, detect_language, import, parse_legacy,
};
use zetik_render::{ResolvedAsset, ThermalHeadProfile};

use crate::error::EdgeError;
use crate::render_pipeline::thermal_profile_for_dpi;

/// Print density an import assumes when the caller gives none, in dots per inch.
pub(crate) const DEFAULT_DPI: u16 = 203;

/// Largest legacy stream file an import reads, in bytes.
pub(crate) const MAX_LEGACY_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Reads a file of at most `max_bytes` bytes.
///
/// Returns `None`, without reading the content, when the file is longer. The read
/// itself is bounded too, so a file that grows after the size check cannot use more
/// memory than the limit.
pub(crate) fn read_bounded(path: &Path, max_bytes: u64) -> std::io::Result<Option<Vec<u8>>> {
    let file = fs::File::open(path)?;
    if file.metadata()?.len() > max_bytes {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= max_bytes).then_some(bytes))
}

/// Describes one legacy label file to import and where to write the results.
///
/// # Examples
///
/// ```
/// use zetik_edge::LegacyImportRequest;
///
/// let request = LegacyImportRequest::new("carton.zpl").with_dpi(300);
/// assert_eq!(request.dpi(), 300);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyImportRequest {
    input: PathBuf,
    dpi: u16,
    ir_path: Option<PathBuf>,
    report_path: Option<PathBuf>,
    strict: bool,
}

impl LegacyImportRequest {
    /// Creates a request for `input` at 203 dpi with default output paths.
    ///
    /// The IR document goes to `<stem>.ir.json` and the report to
    /// `<stem>.report.json`, both next to `input`.
    #[must_use]
    pub fn new(input: impl AsRef<Path>) -> Self {
        Self {
            input: input.as_ref().to_path_buf(),
            dpi: DEFAULT_DPI,
            ir_path: None,
            report_path: None,
            strict: false,
        }
    }

    /// Sets the print density of the legacy printer, in dots per inch.
    #[must_use]
    pub const fn with_dpi(mut self, dpi: u16) -> Self {
        self.dpi = dpi;
        self
    }

    /// Sets the path the IR document is written to.
    #[must_use]
    pub fn with_ir_path(mut self, path: impl AsRef<Path>) -> Self {
        self.ir_path = Some(path.as_ref().to_path_buf());
        self
    }

    /// Sets the path the import report is written to.
    #[must_use]
    pub fn with_report_path(mut self, path: impl AsRef<Path>) -> Self {
        self.report_path = Some(path.as_ref().to_path_buf());
        self
    }

    /// Turns strict mode on or off.
    ///
    /// In strict mode the import fails on the first unknown command. In lenient mode, the
    /// default, the command is skipped and the label is reported incomplete.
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

    /// Returns the legacy label file to read.
    #[must_use]
    pub fn input(&self) -> &Path {
        &self.input
    }

    fn output_path(&self, chosen: Option<&PathBuf>, suffix: &str) -> PathBuf {
        chosen.cloned().unwrap_or_else(|| {
            let stem = self
                .input
                .file_stem()
                .map_or_else(|| "label".into(), |stem| stem.to_string_lossy());
            self.input.with_file_name(format!("{stem}.{suffix}.json"))
        })
    }
}

/// Summarizes one finished legacy label import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyImportOutcome {
    /// Legacy language the file was read as.
    pub language: LegacyLanguage,
    /// Path of the written IR document.
    pub ir_path: PathBuf,
    /// Path of the written import report.
    pub report_path: PathBuf,
    /// Directory the image assets were written to, when the document references any.
    ///
    /// The asset reference `legacy/<layer id>` of the IR document is the file
    /// `<assets_dir>/legacy/<layer id>.pbm`.
    pub assets_dir: Option<PathBuf>,
    /// Number of image asset files written under `assets_dir`.
    pub asset_files: usize,
    /// True when at least one command was skipped.
    pub incomplete: bool,
    /// Number of legacy elements imported as native IR layers.
    pub native_elements: usize,
    /// Number of legacy elements imported as a raster image instead of a native layer.
    pub raster_fallbacks: usize,
    /// Number of commands listed as skipped in the report.
    pub skipped_commands: usize,
    /// Equivalence verdict of the imported document against the legacy stream.
    pub verdict: Equivalence,
}

/// Imports one legacy label file and writes its IR document and import report.
///
/// A `.zpl` file is read as ZPL II and a `.tspl` file as TSPL. Any other file, such as
/// a `.prn` printer capture, is read as the language its content shows. The report
/// carries the equivalence verdict and the result per layer. Nothing is
/// written unless the stream imports, and no output file is left behind when one of them
/// cannot be written.
///
/// An embedded graphic or a raster fallback is an image layer whose asset reference is
/// `legacy/<layer id>`. Each such image is written as a binary PBM (`P4`) file to
/// `<assets_dir>/legacy/<layer id>.pbm`, where `<assets_dir>` is the IR path with its
/// extension replaced by `assets`: `carton.ir.json` gives `carton.ir.assets`. No
/// directory is created for a document without images.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] when the print density is not 203, 300 or
/// 600 dpi, when the file is longer than 4 MiB, when the language of the file cannot be told from its extension or its
/// content, when the stream holds no importable label, or when strict mode meets an
/// unknown command. Returns
/// [`EdgeError::Io`] when the source cannot be read or an output cannot be written.
pub fn import_legacy_file(request: &LegacyImportRequest) -> Result<LegacyImportOutcome, EdgeError> {
    let profile = thermal_profile_for_dpi(u32::from(request.dpi))?;

    let Some(bytes) = read_bounded(&request.input, MAX_LEGACY_FILE_BYTES)? else {
        return Err(EdgeError::BadRequest(format!(
            "'{}' is too large; a legacy label file is at most {MAX_LEGACY_FILE_BYTES} bytes",
            request.input.display()
        )));
    };
    let language = file_language(&request.input, &bytes).ok_or_else(|| {
        EdgeError::BadRequest(format!(
            "'{}': {}",
            request.input.display(),
            StreamRejection::UNKNOWN_FILE_LANGUAGE
        ))
    })?;
    let import = import_stream(&bytes, language, profile, request.strict)?;
    let verdict = import
        .report
        .verdict
        .as_ref()
        .map_or(Equivalence::Incomplete, |verdict| verdict.outcome);

    let ir_json = document_json(&import.document)?;
    let report_json = report_json(&import.report)?;

    let ir_path = request.output_path(request.ir_path.as_ref(), "ir");
    let report_path = request.output_path(request.report_path.as_ref(), "report");
    let assets_dir = ir_path.with_extension("assets");
    let asset_files = import
        .assets
        .iter()
        .map(|(asset_ref, asset)| asset_file(&assets_dir, asset_ref, asset))
        .collect::<Result<Vec<_>, _>>()?;

    write_import_outputs(&ir_path, &ir_json, &report_path, &report_json, &asset_files)?;

    Ok(LegacyImportOutcome {
        language,
        ir_path,
        report_path,
        assets_dir: (!asset_files.is_empty()).then_some(assets_dir),
        asset_files: asset_files.len(),
        incomplete: import.report.incomplete,
        native_elements: import.report.native_elements.len(),
        raster_fallbacks: import.report.raster_fallbacks.len(),
        skipped_commands: import.report.skipped_commands.len(),
        verdict,
    })
}

/// Returns the canonical JSON of an imported document.
///
/// The edge built the document, so a failure is its own fault, not the caller's.
pub(crate) fn document_json(document: &LabelDocument) -> Result<String, EdgeError> {
    document
        .to_canonical_json()
        .map_err(|err| EdgeError::Internal(format!("imported document is not valid: {err}")))
}

/// Serializes an import report to indented JSON.
pub(crate) fn report_json(report: &impl Serialize) -> Result<String, EdgeError> {
    serde_json::to_string_pretty(report)
        .map_err(|err| EdgeError::Internal(format!("import report cannot be serialized: {err}")))
}

/// Suffix of a file that is written but not yet published under its final name.
const STAGED_SUFFIX: &str = ".zetik-tmp";
/// Outputs every import writes before its image files: the IR document and the report.
const FIXED_OUTPUTS: usize = 2;

/// Writes the IR document, the report and the image files of one import, all or none.
///
/// Every file is first written next to its final path under a temporary name, then
/// renamed. When a write or a rename fails, the temporary files and the files already
/// renamed are removed, and so is an assets directory this call left empty.
pub(crate) fn write_import_outputs(
    ir_path: &Path,
    ir_json: &str,
    report_path: &Path,
    report_json: &str,
    asset_files: &[(PathBuf, Vec<u8>)],
) -> std::io::Result<()> {
    let mut files: Vec<(&Path, &[u8])> = vec![
        (ir_path, ir_json.as_bytes()),
        (report_path, report_json.as_bytes()),
    ];
    files.extend(
        asset_files
            .iter()
            .map(|(path, bytes)| (path.as_path(), bytes.as_slice())),
    );

    let mut staged: Vec<PathBuf> = Vec::with_capacity(files.len());
    let mut published = 0_usize;
    let result = (|| {
        for (index, (path, bytes)) in files.iter().enumerate() {
            // Only the assets directory is created; the caller chose the other two paths.
            if index >= FIXED_OUTPUTS
                && let Some(parent) = path.parent()
            {
                fs::create_dir_all(parent)?;
            }
            let mut name = path.file_name().unwrap_or_default().to_os_string();
            name.push(STAGED_SUFFIX);
            let temp = path.with_file_name(name);
            // The path is recorded first so a partial write is removed too.
            staged.push(temp.clone());
            fs::write(&temp, bytes)?;
        }
        for ((path, _), temp) in files.iter().zip(&staged) {
            fs::rename(temp, path)?;
            published += 1;
        }
        Ok(())
    })();

    if result.is_err() {
        // Best effort: the first error is the one to report.
        for (index, temp) in staged.iter().enumerate() {
            let left = if index < published {
                files[index].0
            } else {
                temp.as_path()
            };
            let _ = fs::remove_file(left);
        }
        for (path, _) in asset_files {
            // `remove_dir` only removes an empty directory.
            for dir in path.ancestors().skip(1).take(2) {
                let _ = fs::remove_dir(dir);
            }
        }
    }
    result
}

/// Imports one legacy stream of a known language under a fresh document identifier.
pub(crate) fn import_stream(
    bytes: &[u8],
    language: LegacyLanguage,
    profile: ThermalHeadProfile,
    strict: bool,
) -> Result<Import, EdgeError> {
    let options = ImportOptions::new(new_document_id()?)
        .with_profile(profile)
        .with_strict(strict);
    import(&parse_legacy(bytes, language), &options)
        .map_err(|err| EdgeError::BadRequest(format!("legacy import failed: {err}")))
}

/// Returns the path and the binary PBM (`P4`) bytes of one imported asset.
///
/// The file of asset reference `legacy/graphic_1` is `<assets_dir>/legacy/graphic_1.pbm`.
pub(crate) fn asset_file(
    assets_dir: &Path,
    asset_ref: &str,
    asset: &ResolvedAsset,
) -> Result<(PathBuf, Vec<u8>), EdgeError> {
    let bytes = asset_pbm(asset_ref, asset)?;
    Ok((assets_dir.join(format!("{asset_ref}.pbm")), bytes))
}

/// Returns the binary PBM (`P4`) bytes of one imported asset.
///
/// The packed rows of a [`zetik_render::Bitmap1Bit`] are already in PBM order: most
/// significant bit first, rows padded to a byte, a set bit for a black dot.
pub(crate) fn asset_pbm(asset_ref: &str, asset: &ResolvedAsset) -> Result<Vec<u8>, EdgeError> {
    let relative = Path::new(asset_ref);
    let plain = relative
        .components()
        .all(|component| matches!(component, Component::Normal(_)));
    if asset_ref.is_empty() || !plain {
        return Err(EdgeError::BadRequest(format!(
            "asset reference '{asset_ref}' is not a plain relative path"
        )));
    }
    let ResolvedAsset::Bitmap1Bit(bitmap) = asset else {
        return Err(EdgeError::BadRequest(format!(
            "asset '{asset_ref}' is not a 1-bit bitmap"
        )));
    };
    let mut bytes = format!("P4\n{} {}\n", bitmap.width_dots(), bitmap.height_dots()).into_bytes();
    bytes.extend_from_slice(bitmap.as_bytes());
    Ok(bytes)
}

/// Why a legacy stream is refused before it is parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamRejection {
    /// The stream is longer than the import reads.
    TooLarge {
        /// Largest accepted length, in bytes.
        max_bytes: u64,
    },
    /// Neither the name nor the content of the stream tells its language.
    UnknownLanguage {
        /// What the sender can do to name the language.
        remedy: &'static str,
    },
}

impl StreamRejection {
    /// A file whose extension and content tell no language.
    pub(crate) const UNKNOWN_FILE_LANGUAGE: Self = Self::UnknownLanguage {
        remedy: "rename the file to .zpl or .tspl if you know its language",
    };
}

impl fmt::Display for StreamRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { max_bytes } => write!(
                f,
                "the stream is too large; a legacy stream is at most {max_bytes} bytes"
            ),
            Self::UnknownLanguage { remedy } => write!(
                f,
                "cannot tell the label language: the content is neither ZPL II (no ^XA) nor \
                 TSPL (no known command line); {remedy}"
            ),
        }
    }
}

/// Names the legacy language of a file from its extension, then from its content.
///
/// A `.zpl` or `.tspl` extension is the sender's own statement and wins. `None` means
/// the content holds no marker of either language.
pub(crate) fn file_language(path: &Path, bytes: &[u8]) -> Option<LegacyLanguage> {
    let extension = path
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
    match extension.as_deref() {
        Some("zpl") => Some(LegacyLanguage::Zpl),
        Some("tspl") => Some(LegacyLanguage::Tspl),
        _ => detect_language(bytes),
    }
}

/// Mints a `UUIDv7` document identifier from the wall clock and the system CSPRNG.
pub(crate) fn new_document_id() -> Result<DocumentId, EdgeError> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|err| EdgeError::ServiceUnavailable(format!("CSPRNG failure: {err}")))?;

    let unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    let unix_ms = u64::try_from(unix_ms).unwrap_or(u64::MAX);
    bytes[..6].copy_from_slice(&unix_ms.to_be_bytes()[2..]);
    bytes[6] = (bytes[6] & 0x0f) | 0x70;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(DocumentId::from_bytes(bytes))
}
