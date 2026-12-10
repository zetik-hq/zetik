//! Unified GS1 string and label thermal/DPI audit entrypoints for `zetik-wasm`.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zetik_gs1::{Gs1AuditOptions, Gs1AuditReport, Gs1InputFormat, audit_gs1_with_options};
use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, LabelDocument, Layer, ValidationReport};
use zetik_render::{
    BuiltinAssetResolver, NM_PER_UM, QuantizedLayer, RenderDiagnostic, RenderDiagnosticCode,
    RenderDiagnosticSeverity, ThermalHeadProfile, prepare_label,
};

use crate::error::WasmError;
use crate::options::{
    AuditLabelOptions, AuditStringOptions, parse_eval_context, parse_gs1_format,
    parse_options_json, parse_regulatory_profile, parse_thermal_profile, parse_validation_profile,
};

/// Simulated ISO/IEC 15415 / 15416 optical readability grade for a barcode or label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum IsoOpticalGrade {
    /// Optimal Grade A readability with zero blocking errors or warnings.
    A,
    /// Grade B readability with smart Dot-Snapping promotion or `auto_shrink`.
    B,
    /// Grade C readability with non-blocking IR or GS1 optimization warnings.
    C,
    /// Marginal Grade D readability (for example, non-barcode canvas clipping).
    D,
    /// Failing Grade F due to blocking GS1, IR, Quiet Zone, or legal-floor errors.
    F,
}

impl IsoOpticalGrade {
    /// Returns the worse (lower-quality) grade between `self` and `other`.
    #[must_use]
    pub const fn worst(self, other: Self) -> Self {
        if self.rank() >= other.rank() {
            self
        } else {
            other
        }
    }

    const fn rank(self) -> u8 {
        match self {
            Self::A => 0,
            Self::B => 1,
            Self::C => 2,
            Self::D => 3,
            Self::F => 4,
        }
    }
}

/// Per-barcode thermal Dot-Snapping, jitter, Quiet Zone, and GS1 audit summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarcodeAuditEntry {
    /// Source IR `layer_id` of the audited barcode layer.
    pub layer_id: String,
    /// Canonical snake-case symbology identifier.
    pub symbology: String,
    /// Snapped X-dimension module width in integer thermal dots.
    pub module_dots: i64,
    /// Physical printed module width in integer nanometers (`module_dots * dot_pitch_nm`).
    pub actual_module_nm: i64,
    /// Requested target module width in integer micrometers from the IR layer.
    pub target_module_um: i64,
    /// Signed nanometer deviation (`actual_module_nm - target_module_um * 1000`).
    pub jitter_nm: i64,
    /// Whether smart Dot-Snapping promoted the module width from `floor` to `ceil`.
    pub promoted_to_ceil: bool,
    /// Whether mandatory Quiet Zone clearances are satisfied on the target dot grid.
    pub quiet_zone_valid: bool,
    /// Embedded `zetik-gs1` audit report when the barcode carries a GS1 payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gs1_report: Option<Gs1AuditReport>,
    /// Simulated ISO/IEC 15415/15416 optical readability grade for this barcode.
    pub iso_grade: IsoOpticalGrade,
}

/// Unified label audit combining IR validation, GS1 compliance, and thermal Dot-Snapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelAuditReport {
    /// Target thermal head resolution in dots per inch (`203`, `300`, or `600`).
    pub dpi: u16,
    /// Physical dot pitch in integer nanometers for the audited thermal head.
    pub dot_pitch_nm: i64,
    /// Number of quantized pages produced (`0` when quantification fails).
    pub page_count: u32,
    /// Overall compliance flag (`true` when `iso_grade != IsoOpticalGrade::F`).
    pub is_valid: bool,
    /// Overall simulated ISO optical grade (`A`..`F`) across all layers and checks.
    pub iso_grade: IsoOpticalGrade,
    /// Geometric and regulatory IR validation report from `zetik-ir`.
    pub ir_validation: ValidationReport,
    /// Blocking thermal quantification error message when `prepare_label` failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_error: Option<String>,
    /// Non-blocking thermal diagnostics (`ModulePromotedToCeil`, `TextAutoShrunk`, `ClippedToCanvas`).
    pub render_diagnostics: Vec<RenderDiagnostic>,
    /// Per-barcode thermal Dot-Snapping and GS1 audit entries.
    pub barcodes: Vec<BarcodeAuditEntry>,
}

/// Audits a raw GS1 string, HRI, or Digital Link URI and returns JSON.
///
/// Wraps [`zetik_gs1::audit_gs1_with_options`] with JSON option decoding so both native
/// tests and the browser GS1 Readiness Checker share identical semantics.
///
/// # Errors
/// Returns [`WasmError::InvalidOptionsJson`] if `options_json` is malformed or specifies an
/// unsupported format or regulatory profile, or [`WasmError::Serialization`] on JSON failure.
pub fn audit_gs1_string_inner(raw_input: &str, options_json: &str) -> Result<String, WasmError> {
    let opts: AuditStringOptions = parse_options_json(options_json)?;

    let mut gs1_opts = Gs1AuditOptions::new();
    if let Some(fmt) = parse_gs1_format(opts.format.as_deref())? {
        gs1_opts = gs1_opts.with_format(fmt);
    }
    if let Some(year) = opts.reference_year {
        gs1_opts = gs1_opts.with_reference_year(year);
    }
    if let Some(profile) = parse_regulatory_profile(opts.regulatory_profile.as_deref())? {
        gs1_opts = gs1_opts.with_profile(profile);
    }

    let report = audit_gs1_with_options(raw_input, &gs1_opts);
    serde_json::to_string(&report).map_err(|err| WasmError::Serialization {
        reason: err.to_string(),
    })
}

/// Audits a `LabelDocument` for GS1 compliance, IR rules, and thermal Dot-Snapping.
///
/// Evaluates expressions, runs `zetik-ir` geometric/INCO validation, executes `zetik-render`
/// quantification at the requested DPI, audits every GS1 barcode layer via `zetik-gs1`, and
/// computes a simulated ISO/IEC 15415/15416 optical grade (`A`..`F`).
///
/// # Errors
/// Returns [`WasmError`] only if the input JSON strings or options are malformed, or if
/// output serialization fails. Blocking thermal or GS1 violations are returned inside the
/// serialized [`LabelAuditReport`] with `iso_grade: "F"` and `is_valid: false`.
pub fn audit_gs1_and_dpi_inner(
    doc_json: &str,
    data_json: &str,
    options_json: &str,
) -> Result<String, WasmError> {
    let doc = LabelDocument::from_json(doc_json).map_err(|err| WasmError::InvalidDocumentJson {
        reason: err.to_string(),
    })?;
    let opts: AuditLabelOptions = parse_options_json(options_json)?;
    let profile = parse_thermal_profile(opts.dpi)?;
    let validation_profile = parse_validation_profile(opts.validation_profile.as_deref())?;
    let regulatory_profile = parse_regulatory_profile(opts.regulatory_profile.as_deref())?;
    let ctx = parse_eval_context(
        data_json,
        opts.reference_date.as_deref(),
        opts.holiday_country.as_deref(),
    )?;

    let ir_validation = doc.validate(validation_profile);
    let target_modules = collect_target_module_um(&doc);

    let mut base_gs1_opts = Gs1AuditOptions::new();
    if let Some(year) = opts.reference_year {
        base_gs1_opts = base_gs1_opts.with_reference_year(year);
    }
    let dl_gs1_opts = match regulatory_profile {
        Some(reg_profile) => base_gs1_opts.with_profile(reg_profile),
        None => base_gs1_opts,
    };

    let mut overall_grade = if ir_validation.has_errors() {
        IsoOpticalGrade::F
    } else if ir_validation.warnings().next().is_some() {
        IsoOpticalGrade::C
    } else {
        IsoOpticalGrade::A
    };

    let resolver = BuiltinAssetResolver::new(profile);
    let (page_count, render_error, render_diagnostics, barcodes) =
        match prepare_label(&doc, &ctx, profile, &resolver) {
            Ok(pages) => {
                let count = u32::try_from(pages.len()).unwrap_or(u32::MAX);
                let mut diagnostics = Vec::new();
                let mut barcode_entries = Vec::new();
                if let Some(first_page) = pages.first() {
                    diagnostics.clone_from(&first_page.diagnostics);
                    for diag in &diagnostics {
                        overall_grade = overall_grade.worst(grade_for_diagnostic(diag));
                    }
                    for layer in &first_page.layers {
                        if let Some(entry) = audit_quantized_barcode(
                            layer,
                            profile,
                            &target_modules,
                            &base_gs1_opts,
                            &dl_gs1_opts,
                        ) {
                            overall_grade = overall_grade.worst(entry.iso_grade);
                            barcode_entries.push(entry);
                        }
                    }
                }
                (count, None, diagnostics, barcode_entries)
            }
            Err(err) => {
                overall_grade = IsoOpticalGrade::F;
                (0, Some(err.to_string()), Vec::new(), Vec::new())
            }
        };

    let report = LabelAuditReport {
        dpi: profile.dpi(),
        dot_pitch_nm: profile.dot_pitch_nm(),
        page_count,
        is_valid: overall_grade != IsoOpticalGrade::F,
        iso_grade: overall_grade,
        ir_validation,
        render_error,
        render_diagnostics,
        barcodes,
    };

    serde_json::to_string(&report).map_err(|err| WasmError::Serialization {
        reason: err.to_string(),
    })
}

fn collect_target_module_um(doc: &LabelDocument) -> BTreeMap<&str, i64> {
    let mut map = BTreeMap::new();
    for layer in &doc.layers {
        match layer {
            Layer::Barcode1d(b) => {
                map.insert(b.layer_id.as_str(), b.target_module_um);
            }
            Layer::Barcode2d(b) => {
                map.insert(b.layer_id.as_str(), b.target_module_um);
            }
            _ => {}
        }
    }
    map
}

const fn grade_for_diagnostic(diag: &RenderDiagnostic) -> IsoOpticalGrade {
    match diag.code {
        RenderDiagnosticCode::ModulePromotedToCeil | RenderDiagnosticCode::TextAutoShrunk => {
            IsoOpticalGrade::B
        }
        RenderDiagnosticCode::ClippedToCanvas => IsoOpticalGrade::D,
        _ => match diag.severity {
            RenderDiagnosticSeverity::Info => IsoOpticalGrade::B,
            RenderDiagnosticSeverity::Warning => IsoOpticalGrade::C,
        },
    }
}

fn audit_quantized_barcode(
    layer: &QuantizedLayer,
    profile: ThermalHeadProfile,
    target_modules: &BTreeMap<&str, i64>,
    base_gs1_opts: &Gs1AuditOptions<'_>,
    dl_gs1_opts: &Gs1AuditOptions<'_>,
) -> Option<BarcodeAuditEntry> {
    match layer {
        QuantizedLayer::Barcode1d(b) => {
            let target_um = target_modules
                .get(b.layer_id.as_str())
                .copied()
                .unwrap_or(0);
            let actual_nm = b.module_dots.saturating_mul(profile.dot_pitch_nm());
            let jitter_nm = actual_nm.saturating_sub(target_um.saturating_mul(NM_PER_UM));
            let min_qz =
                i64::from(b.symbology.min_quiet_zone_modules()).saturating_mul(b.module_dots);
            let quiet_zone_valid =
                b.quiet_zone_left_dots >= min_qz && b.quiet_zone_right_dots >= min_qz;

            let gs1_report = if b.symbology == Barcode1dSymbology::Gs1128 {
                let opts = base_gs1_opts.with_format(Gs1InputFormat::RawElementString);
                Some(audit_gs1_with_options(&b.payload, &opts))
            } else {
                None
            };

            let iso_grade =
                compute_barcode_grade(b.promoted_to_ceil, quiet_zone_valid, gs1_report.as_ref());

            Some(BarcodeAuditEntry {
                layer_id: b.layer_id.clone(),
                symbology: symbology_1d_name(b.symbology).to_owned(),
                module_dots: b.module_dots,
                actual_module_nm: actual_nm,
                target_module_um: target_um,
                jitter_nm,
                promoted_to_ceil: b.promoted_to_ceil,
                quiet_zone_valid,
                gs1_report,
                iso_grade,
            })
        }
        QuantizedLayer::Barcode2d(b) => {
            let target_um = target_modules
                .get(b.layer_id.as_str())
                .copied()
                .unwrap_or(0);
            let actual_nm = b.module_dots.saturating_mul(profile.dot_pitch_nm());
            let jitter_nm = actual_nm.saturating_sub(target_um.saturating_mul(NM_PER_UM));
            let min_qz =
                i64::from(b.symbology.min_quiet_zone_modules()).saturating_mul(b.module_dots);
            let quiet_zone_valid = b.quiet_zone_left_dots >= min_qz
                && b.quiet_zone_right_dots >= min_qz
                && b.quiet_zone_top_dots >= min_qz
                && b.quiet_zone_bottom_dots >= min_qz;

            let gs1_report = match b.symbology {
                Barcode2dSymbology::Gs1DataMatrix => {
                    let opts = base_gs1_opts.with_format(Gs1InputFormat::RawElementString);
                    Some(audit_gs1_with_options(&b.payload, &opts))
                }
                Barcode2dSymbology::Gs1DigitalLinkQr => {
                    let opts = dl_gs1_opts.with_format(Gs1InputFormat::DigitalLink);
                    Some(audit_gs1_with_options(&b.payload, &opts))
                }
                Barcode2dSymbology::QrRaw | Barcode2dSymbology::DataMatrixRaw => None,
            };

            let iso_grade =
                compute_barcode_grade(b.promoted_to_ceil, quiet_zone_valid, gs1_report.as_ref());

            Some(BarcodeAuditEntry {
                layer_id: b.layer_id.clone(),
                symbology: symbology_2d_name(b.symbology).to_owned(),
                module_dots: b.module_dots,
                actual_module_nm: actual_nm,
                target_module_um: target_um,
                jitter_nm,
                promoted_to_ceil: b.promoted_to_ceil,
                quiet_zone_valid,
                gs1_report,
                iso_grade,
            })
        }
        _ => None,
    }
}

fn compute_barcode_grade(
    promoted_to_ceil: bool,
    quiet_zone_valid: bool,
    gs1_report: Option<&Gs1AuditReport>,
) -> IsoOpticalGrade {
    if !quiet_zone_valid {
        return IsoOpticalGrade::F;
    }
    let mut grade = if promoted_to_ceil {
        IsoOpticalGrade::B
    } else {
        IsoOpticalGrade::A
    };
    if let Some(report) = gs1_report {
        if !report.is_valid() {
            return IsoOpticalGrade::F;
        }
        if report.has_warnings() {
            grade = grade.worst(IsoOpticalGrade::C);
        }
    }
    grade
}

const fn symbology_1d_name(symbology: Barcode1dSymbology) -> &'static str {
    match symbology {
        Barcode1dSymbology::Gs1128 => "gs1_128",
        Barcode1dSymbology::Itf14 => "itf14",
        Barcode1dSymbology::Ean13 => "ean13",
        Barcode1dSymbology::Code128Raw => "code128_raw",
        Barcode1dSymbology::Code128B => "code128_b",
    }
}

const fn symbology_2d_name(symbology: Barcode2dSymbology) -> &'static str {
    match symbology {
        Barcode2dSymbology::Gs1DataMatrix => "gs1_datamatrix",
        Barcode2dSymbology::Gs1DigitalLinkQr => "gs1_digital_link_qr",
        Barcode2dSymbology::QrRaw => "qr_raw",
        Barcode2dSymbology::DataMatrixRaw => "datamatrix_raw",
    }
}
