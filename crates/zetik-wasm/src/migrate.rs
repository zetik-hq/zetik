//! Legacy ZPL/TSPL stream decompilation and optical equivalence rendering for `zetik-wasm`.

// Rust guideline compliant 2026-10-09

use std::str::FromStr;

use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::wasm_bindgen;
use zetik_crypto::compute_content_hash;
use zetik_ir::DocumentId;
use zetik_migrate::{
    EmbeddedImage, EquivalenceVerdict, ImportOptions, ImportedVariable, LegacyLanguage,
    NativeElement, RasterFallback, SkippedCommand, detect_language, import, interpret,
    parse_legacy, render_ir,
};
use zetik_render::{Bitmap1Bit, DEFAULT_INK_RGBA, DEFAULT_MEDIA_RGBA};

use crate::error::WasmError;
use crate::options::{parse_options_json, parse_thermal_profile};

/// Maximum legacy printer stream size accepted by [`migrate_legacy_stream_inner`] (512 KiB).
///
/// Checked before parsing or raster allocation to keep browser WebAssembly memory usage bounded.
pub const MAX_LEGACY_STREAM_BYTES: usize = 512 * 1024;

/// Default legacy print density (`203` dpi) matching common Zebra and TSC thermal heads.
const DEFAULT_MIGRATE_DPI: u16 = 203;

/// Basis-points denominator representing a 100.00% pixel match (`10_000` bps).
const BASIS_POINTS_SCALE: u64 = 10_000;

const fn default_migrate_dpi() -> u16 {
    DEFAULT_MIGRATE_DPI
}

/// Options accepted by [`migrate_legacy_stream_inner`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrateStreamOptions {
    /// Target thermal head resolution (`203`, `300`, or `600`; defaults to `203`).
    #[serde(default = "default_migrate_dpi")]
    pub dpi: u16,
    /// Optional explicit legacy language override (`zpl` or `tspl`); auto-detected when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Reject streams containing commands outside the support matrix when `true`.
    #[serde(default)]
    pub strict: bool,
    /// Optional UUID string assigned to the reconstructed `LabelDocument`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    /// Optional custom RGBA ink color for heated thermal dots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink_rgba: Option<[u8; 4]>,
    /// Optional custom RGBA media color for unheated thermal stock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_rgba: Option<[u8; 4]>,
}

impl Default for MigrateStreamOptions {
    fn default() -> Self {
        Self {
            dpi: DEFAULT_MIGRATE_DPI,
            language: None,
            strict: false,
            document_id: None,
            ink_rgba: None,
            media_rgba: None,
        }
    }
}

/// Structured migration summary serialized inside [`MigrationFrame::report_json`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationReport {
    /// Detected or overridden legacy printer language (`zpl` or `tspl`).
    pub detected_language: LegacyLanguage,
    /// Print density used for decompilation and optical comparison.
    pub dpi: u16,
    /// Reconstructed label width in integer dots.
    pub width_dots: i64,
    /// Reconstructed label height in integer dots.
    pub height_dots: i64,
    /// `true` when at least one legacy command was skipped.
    pub incomplete: bool,
    /// Canonical JSON representation of the reconstructed `LabelDocument`.
    pub document_json: String,
    /// Extracted dynamic variables and counters declared in the document.
    pub variables: Vec<ImportedVariable>,
    /// Legacy commands skipped during lenient import.
    pub skipped_commands: Vec<SkippedCommand>,
    /// Elements imported as raster fallbacks because the IR cannot express them natively.
    pub raster_fallbacks: Vec<RasterFallback>,
    /// Embedded monochrome graphics carried directly in the legacy stream.
    pub embedded_images: Vec<EmbeddedImage>,
    /// Native IR elements mapped from legacy drawing commands.
    pub native_elements: Vec<NativeElement>,
    /// Layer-by-layer optical equivalence verdict from `zetik-migrate`.
    pub verdict: Option<EquivalenceVerdict>,
    /// Number of verdict layers that passed their optical equivalence rule.
    pub matched_layers: u32,
    /// Total number of verdict layers evaluated.
    pub total_layers: u32,
    /// Pixel-level dot agreement in basis points (`0..=10_000`, where `10_000` is 100.00%).
    pub pixel_match_bps: u32,
    /// Version of the `zetik-migrate` support matrix used for this import.
    pub support_matrix_version: String,
}

/// Decompilation report and paired reference/reconstructed RGBA frames for browser callers.
#[wasm_bindgen]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationFrame {
    report_json: String,
    reference_width_dots: u32,
    reference_height_dots: u32,
    reference_rgba: Vec<u8>,
    reconstructed_width_dots: u32,
    reconstructed_height_dots: u32,
    reconstructed_rgba: Vec<u8>,
}

#[wasm_bindgen]
impl MigrationFrame {
    /// Returns the serialized JSON [`MigrationReport`].
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn report_json(&self) -> String {
        self.report_json.clone()
    }

    /// Returns the reference raster width in integer dots.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn reference_width_dots(&self) -> u32 {
        self.reference_width_dots
    }

    /// Returns the reference raster height in integer dots.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn reference_height_dots(&self) -> u32 {
        self.reference_height_dots
    }

    /// Returns a cloned RGBA8888 buffer of the legacy reference rendering.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn reference_rgba(&self) -> Vec<u8> {
        self.reference_rgba.clone()
    }

    /// Returns the reconstructed Zetik IR raster width in integer dots.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn reconstructed_width_dots(&self) -> u32 {
        self.reconstructed_width_dots
    }

    /// Returns the reconstructed Zetik IR raster height in integer dots.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn reconstructed_height_dots(&self) -> u32 {
        self.reconstructed_height_dots
    }

    /// Returns a cloned RGBA8888 buffer of the reconstructed Zetik IR rendering.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn reconstructed_rgba(&self) -> Vec<u8> {
        self.reconstructed_rgba.clone()
    }
}

impl MigrationFrame {
    /// Returns a zero-copy string slice of the serialized [`MigrationReport`] JSON.
    #[must_use]
    pub fn report_json_str(&self) -> &str {
        &self.report_json
    }

    /// Returns a zero-copy slice of the reference RGBA8888 pixel buffer.
    #[must_use]
    pub fn reference_rgba_bytes(&self) -> &[u8] {
        &self.reference_rgba
    }

    /// Returns a zero-copy slice of the reconstructed RGBA8888 pixel buffer.
    #[must_use]
    pub fn reconstructed_rgba_bytes(&self) -> &[u8] {
        &self.reconstructed_rgba
    }
}

/// Decompiles a legacy ZPL/TSPL byte stream and renders both reference and reconstructed frames.
///
/// Enforces [`MAX_LEGACY_STREAM_BYTES`] before parsing or raster allocation, auto-detects the
/// legacy language unless overridden in `options_json`, invokes `zetik-migrate::import` and
/// `zetik-migrate::render_ir`, and returns the report plus both RGBA8888 bitmaps.
///
/// # Errors
/// Returns [`WasmError::InputTooLarge`] if `stream_bytes` exceeds [`MAX_LEGACY_STREAM_BYTES`],
/// [`WasmError::InvalidOptionsJson`] if `options_json` is malformed, [`WasmError::Migration`]
/// if language detection, decompilation, or rendering fails, or [`WasmError::Serialization`]
/// if the report cannot be serialized.
pub fn migrate_legacy_stream_inner(
    stream_bytes: &[u8],
    options_json: &str,
) -> Result<MigrationFrame, WasmError> {
    if stream_bytes.len() > MAX_LEGACY_STREAM_BYTES {
        return Err(WasmError::InputTooLarge {
            max_bytes: MAX_LEGACY_STREAM_BYTES,
            actual_bytes: stream_bytes.len(),
        });
    }

    let opts: MigrateStreamOptions = parse_options_json(options_json)?;
    let profile = parse_thermal_profile(opts.dpi)?;
    let detected_language = resolve_language(stream_bytes, opts.language.as_deref())?;
    let document_id = resolve_document_id(stream_bytes, opts.document_id.as_deref())?;

    let stream = parse_legacy(stream_bytes, detected_language);
    let import_opts = ImportOptions::new(document_id)
        .with_profile(profile)
        .with_strict(opts.strict);

    let imported = import(&stream, &import_opts).map_err(|err| WasmError::Migration {
        reason: err.to_string(),
    })?;
    let reference = interpret(&stream, profile).map_err(|err| WasmError::Migration {
        reason: err.to_string(),
    })?;
    let reconstructed = render_ir(&imported, profile).map_err(|err| WasmError::Migration {
        reason: err.to_string(),
    })?;

    let document_json =
        serde_json::to_string(&imported.document).map_err(|err| WasmError::Serialization {
            reason: err.to_string(),
        })?;

    let (matched_layers, total_layers) = imported.report.verdict.as_ref().map_or((0, 0), |v| {
        let matched =
            u32::try_from(v.layers.iter().filter(|layer| layer.passed).count()).unwrap_or(u32::MAX);
        let total = u32::try_from(v.layers.len()).unwrap_or(u32::MAX);
        (matched, total)
    });
    let pixel_match_bps = compute_pixel_match_bps(&reference.raster, &reconstructed.raster);

    let report = MigrationReport {
        detected_language,
        dpi: imported.report.dpi,
        width_dots: imported.report.width_dots,
        height_dots: imported.report.height_dots,
        incomplete: imported.report.incomplete,
        document_json,
        variables: imported.report.variables,
        skipped_commands: imported.report.skipped_commands,
        raster_fallbacks: imported.report.raster_fallbacks,
        embedded_images: imported.report.embedded_images,
        native_elements: imported.report.native_elements,
        verdict: imported.report.verdict,
        matched_layers,
        total_layers,
        pixel_match_bps,
        support_matrix_version: imported.report.support_matrix_version,
    };

    let report_json = serde_json::to_string(&report).map_err(|err| WasmError::Serialization {
        reason: err.to_string(),
    })?;

    let ink = opts.ink_rgba.unwrap_or(DEFAULT_INK_RGBA);
    let media = opts.media_rgba.unwrap_or(DEFAULT_MEDIA_RGBA);
    let reference_rgba = reference.raster.to_rgba_with_colors(ink, media);
    let reconstructed_rgba = reconstructed.raster.to_rgba_with_colors(ink, media);

    Ok(MigrationFrame {
        report_json,
        reference_width_dots: reference.raster.width_dots(),
        reference_height_dots: reference.raster.height_dots(),
        reference_rgba,
        reconstructed_width_dots: reconstructed.raster.width_dots(),
        reconstructed_height_dots: reconstructed.raster.height_dots(),
        reconstructed_rgba,
    })
}

fn resolve_language(
    stream_bytes: &[u8],
    explicit: Option<&str>,
) -> Result<LegacyLanguage, WasmError> {
    if let Some(raw) = explicit {
        return match raw.trim().to_ascii_lowercase().as_str() {
            "zpl" | "zpl2" | "zpl_ii" => Ok(LegacyLanguage::Zpl),
            "tspl" | "tspl2" => Ok(LegacyLanguage::Tspl),
            other => Err(WasmError::InvalidOptionsJson {
                reason: format!("unsupported legacy language '{other}' (expected 'zpl' or 'tspl')"),
            }),
        };
    }

    detect_language(stream_bytes).ok_or_else(|| WasmError::Migration {
        reason: "could not detect legacy printer language (expected ZPL II or TSPL stream)"
            .to_owned(),
    })
}

fn resolve_document_id(
    stream_bytes: &[u8],
    explicit: Option<&str>,
) -> Result<DocumentId, WasmError> {
    if let Some(raw) = explicit {
        return DocumentId::from_str(raw.trim()).map_err(|err| WasmError::InvalidOptionsJson {
            reason: format!("invalid document_id '{raw}': {err}"),
        });
    }

    // Derive a deterministic UUIDv7-independent DocumentId from the SHA-512 content hash
    // so repeated migrations of identical bytes yield bit-identical IR JSON.
    let digest = compute_content_hash(stream_bytes);
    let mut id_bytes = [0_u8; 16];
    id_bytes.copy_from_slice(&digest.as_bytes()[..16]);
    Ok(DocumentId::from_bytes(id_bytes))
}

fn compute_pixel_match_bps(reference: &Bitmap1Bit, reconstructed: &Bitmap1Bit) -> u32 {
    let w = reference.width_dots();
    let h = reference.height_dots();
    if w == 0 || h == 0 || w != reconstructed.width_dots() || h != reconstructed.height_dots() {
        return 0;
    }

    let total_dots = u64::from(w).saturating_mul(u64::from(h));
    let diff_dots: u64 = reference
        .as_bytes()
        .iter()
        .zip(reconstructed.as_bytes().iter())
        .map(|(a, b)| u64::from((a ^ b).count_ones()))
        .sum();
    let matched_dots = total_dots.saturating_sub(diff_dots);
    let bps = matched_dots
        .saturating_mul(BASIS_POINTS_SCALE)
        .checked_div(total_dots)
        .unwrap_or(0);
    u32::try_from(bps).unwrap_or(0)
}
