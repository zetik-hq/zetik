//! The GHS / CLP engine: classification, phrase resolution, and label materialization.

// Rust guideline compliant 2026-12-10

use std::collections::BTreeSet;

use serde::Serialize;
use zetik_ir::LabelDocument;

use super::diagnostic::GhsDiagnostic;
use super::grid::{GhsPictogramGrid, GhsPlacement};
use super::hazard::{self, HazardEffect, HazardLookupError, SignalWord};
use super::phrases::{PhraseLibrary, PhrasePack, is_statement_code};
use super::pictogram::GhsPictogram;
use super::sds::{MAX_CONTAINER_VOLUME_ML, SdsInput};
use super::ufi::validate_ufi;
use crate::ComplianceError;

/// A statement code with its text in the label language.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct ResolvedPhrase {
    /// Statement code, such as `"H225"` or `"P305+P351+P338"`.
    pub code: String,
    /// Statement text in the label language.
    pub text: String,
}

/// CLP label elements derived from an [`SdsInput`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct GhsClassification {
    /// Pictograms left after the CLP Article 26 precedence rules, in `GHS01..GHS09` order.
    pub pictograms: Vec<GhsPictogram>,
    /// Signal word; `Danger` wins over `Warning` (CLP Article 20).
    pub signal_word: Option<SignalWord>,
    /// Signal word in the label language.
    pub signal_word_text: Option<String>,
    /// Hazard statements, sorted by code and deduplicated.
    pub hazard_phrases: Vec<ResolvedPhrase>,
    /// Precautionary statements, in input order and deduplicated.
    pub precautionary_phrases: Vec<ResolvedPhrase>,
    /// Supplemental `EUH` statements, in input order and deduplicated.
    pub supplemental_phrases: Vec<ResolvedPhrase>,
    /// Validated Unique Formula Identifier.
    pub ufi: Option<String>,
}

/// Result of [`GhsEngine::materialize`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct MaterializedGhsLabel {
    /// Label elements written to the document.
    pub classification: GhsClassification,
    /// Diamond boxes of the active pictograms; usable as `PreprintedSlot` geometry.
    pub placements: Vec<GhsPlacement>,
}

/// Minimum pictogram side for a container volume, in micrometers.
///
/// The side is that of the square set on a point, per CLP Annex I table 1.3: 10 mm up to
/// 3 L, 23 mm up to 50 L, 32 mm up to 500 L, and 46 mm above.
#[must_use]
pub const fn minimum_pictogram_side_um(container_volume_ml: u64) -> i64 {
    match container_volume_ml {
        0..=3_000 => 10_000,
        3_001..=50_000 => 23_000,
        50_001..=500_000 => 32_000,
        _ => 46_000,
    }
}

/// Side of the square set on a point whose bounding box is `box_um` wide, rounded down.
fn diamond_side_um(box_um: i64) -> i64 {
    let squared = i128::from(box_um.max(0)) * i128::from(box_um.max(0)) / 2;
    u128::try_from(squared)
        .ok()
        .and_then(|s| i64::try_from(s.isqrt()).ok())
        .unwrap_or(0)
}

/// Whether a diamond with a `box_um` bounding box meets `minimum_side_um`.
fn meets_minimum(box_um: i64, minimum_side_um: i64) -> bool {
    let minimum = i128::from(minimum_side_um);
    i128::from(box_um) * i128::from(box_um) >= 2 * minimum * minimum
}

/// Offline GHS / CLP rules engine with localized phrase packs.
///
/// H / P / EUH packs for `de`, `en`, `es`, `fr`, `it` and `nl` are embedded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhsEngine {
    library: PhraseLibrary,
}

impl Default for GhsEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl GhsEngine {
    /// Engine with the six embedded official language packs.
    #[must_use]
    pub fn new() -> Self {
        Self {
            library: PhraseLibrary::embedded(),
        }
    }

    /// Adds a custom JSON language pack, or overlays it on an existing language.
    ///
    /// The pack format is
    /// `{"language": "pt", "signal_words": {"danger": "..", "warning": ".."}, "phrases": {"H225": ".."}}`;
    /// `signal_words` may be omitted only when extending a loaded language.
    ///
    /// # Errors
    ///
    /// Returns [`ComplianceError::InvalidLanguagePack`] for malformed JSON, unknown fields,
    /// malformed codes, out-of-bounds texts, or a new language without signal words.
    pub fn with_language_pack(mut self, json: &str) -> Result<Self, ComplianceError> {
        self.library.load(json)?;
        Ok(self)
    }

    /// Supported language codes, sorted.
    #[must_use]
    pub fn languages(&self) -> Vec<String> {
        self.library.languages().map(str::to_owned).collect()
    }

    /// Resolves a statement code in `language`.
    ///
    /// Combined codes such as `"P305+P351+P338"` fall back to their joined parts.
    #[must_use]
    pub fn resolve_phrase(&self, code: &str, language: &str) -> Option<String> {
        self.library.pack(language)?.resolve(code)
    }

    /// Derives the CLP label elements of `sds`.
    ///
    /// # Errors
    ///
    /// Returns [`ComplianceError::GhsNonCompliant`] with every defect found: out-of-bounds
    /// fields, unknown statements, missing or invalid categories, unresolved phrases, an
    /// unsupported language, or an invalid UFI.
    pub fn classify(&self, sds: &SdsInput) -> Result<GhsClassification, ComplianceError> {
        let (classification, diagnostics) = self.evaluate(sds);
        if diagnostics.is_empty() {
            Ok(classification)
        } else {
            Err(ComplianceError::GhsNonCompliant(diagnostics))
        }
    }

    /// Classifies `sds` and writes its pictograms into `doc`.
    ///
    /// The pictograms are laid out in `grid` and checked against the container volume
    /// minimum. Every `ghs_` layer of `doc` is replaced and the document is upgraded to
    /// `ir_version` `"1.1"`.
    ///
    /// # Errors
    ///
    /// Returns [`ComplianceError::GhsNonCompliant`] with every classification defect plus
    /// grid overflow and undersized pictograms; `doc` is left unchanged on error.
    pub fn materialize(
        &self,
        sds: &SdsInput,
        grid: &GhsPictogramGrid,
        doc: &mut LabelDocument,
    ) -> Result<MaterializedGhsLabel, ComplianceError> {
        let (classification, mut diagnostics) = self.evaluate(sds);
        match grid.layout(&classification.pictograms) {
            Ok(placements) => diagnostics.extend(size_violations(&placements, sds)),
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
        if !diagnostics.is_empty() {
            return Err(ComplianceError::GhsNonCompliant(diagnostics));
        }
        let placements = grid
            .materialize(doc, &classification.pictograms)
            .map_err(|d| ComplianceError::GhsNonCompliant(vec![d]))?;
        Ok(MaterializedGhsLabel {
            classification,
            placements,
        })
    }

    /// Builds the classification and collects every diagnostic.
    fn evaluate(&self, sds: &SdsInput) -> (GhsClassification, Vec<GhsDiagnostic>) {
        let mut diagnostics = sds.bound_violations();
        let language_ok = !diagnostics.iter().any(|d| {
            matches!(
                d,
                GhsDiagnostic::FieldOutOfBounds {
                    field: "language",
                    ..
                }
            )
        });
        let pack = self.library.pack(&sds.language);
        if language_ok && pack.is_none() {
            diagnostics.push(GhsDiagnostic::UnsupportedLanguage {
                language: sds.language.clone(),
            });
        }
        let mut resolver = Resolver {
            pack,
            language: &sds.language,
            diagnostics: &mut diagnostics,
        };

        let mut effects: Vec<(&str, HazardEffect)> = Vec::new();
        let mut hazard_codes = BTreeSet::new();
        for hazard in &sds.hazards {
            match hazard::lookup(&hazard.code, hazard.category.as_deref()) {
                Ok(effect) => {
                    effects.push((hazard.code.as_str(), effect));
                    hazard_codes.insert(hazard.code.as_str());
                }
                Err(error) => resolver.diagnostics.push(lookup_diagnostic(error, hazard)),
            }
        }
        let hazard_phrases = hazard_codes
            .into_iter()
            .filter_map(|code| resolver.phrase(code))
            .collect();
        let precautionary_phrases =
            resolver.statements(&sds.precautionary_statements, |c| c.starts_with('P'));
        let supplemental_phrases =
            resolver.statements(&sds.supplemental_statements, |c| c.starts_with("EUH"));

        let signal_word = hazard::signal_word(effects.iter().map(|(_, e)| e));
        let signal_word_text = signal_word
            .and_then(|w| pack.and_then(|p| p.signal_word(w)))
            .map(str::to_owned);
        if let Some(ufi) = &sds.ufi
            && let Err(defect) = validate_ufi(ufi)
        {
            diagnostics.push(GhsDiagnostic::InvalidUfi {
                ufi: ufi.chars().take(64).collect(),
                defect,
            });
        }
        let classification = GhsClassification {
            pictograms: hazard::apply_precedence(&effects),
            signal_word,
            signal_word_text,
            hazard_phrases,
            precautionary_phrases,
            supplemental_phrases,
            ufi: sds.ufi.clone(),
        };
        (classification, diagnostics)
    }
}

fn lookup_diagnostic(
    error: HazardLookupError,
    hazard: &super::sds::ClassifiedHazard,
) -> GhsDiagnostic {
    match error {
        HazardLookupError::Unknown => GhsDiagnostic::UnknownStatement {
            code: hazard.code.clone(),
        },
        HazardLookupError::MissingCategory => GhsDiagnostic::MissingHazardCategory {
            code: hazard.code.clone(),
        },
        HazardLookupError::InvalidCategory => GhsDiagnostic::InvalidHazardCategory {
            code: hazard.code.clone(),
            category: hazard.category.clone().unwrap_or_default(),
        },
    }
}

/// Pictograms smaller than the CLP minimum for the container volume.
fn size_violations(placements: &[GhsPlacement], sds: &SdsInput) -> Vec<GhsDiagnostic> {
    if !(1..=MAX_CONTAINER_VOLUME_ML).contains(&sds.container_volume_ml) {
        return Vec::new();
    }
    let minimum_side_um = minimum_pictogram_side_um(sds.container_volume_ml);
    placements
        .iter()
        .filter(|p| !meets_minimum(p.size_um, minimum_side_um))
        .map(|p| GhsDiagnostic::PictogramBelowMinimum {
            pictogram: p.pictogram,
            side_um: diamond_side_um(p.size_um),
            minimum_side_um,
            container_volume_ml: sds.container_volume_ml,
        })
        .collect()
}

/// Resolves statement texts in one language and records failures.
struct Resolver<'a> {
    pack: Option<&'a PhrasePack>,
    language: &'a str,
    diagnostics: &'a mut Vec<GhsDiagnostic>,
}

impl Resolver<'_> {
    /// Resolves one code; `None` (with a diagnostic when a pack is loaded) on failure.
    fn phrase(&mut self, code: &str) -> Option<ResolvedPhrase> {
        let pack = self.pack?;
        if let Some(text) = pack.resolve(code) {
            return Some(ResolvedPhrase {
                code: code.to_owned(),
                text,
            });
        }
        self.diagnostics.push(GhsDiagnostic::UnresolvedPhrase {
            code: code.to_owned(),
            language: self.language.to_owned(),
        });
        None
    }

    /// Resolves a deduplicated statement list whose codes must satisfy `kind`.
    fn statements(&mut self, codes: &[String], kind: fn(&str) -> bool) -> Vec<ResolvedPhrase> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for code in codes {
            if !seen.insert(code.as_str()) {
                continue;
            }
            let well_formed = is_statement_code(code) && code.split('+').all(kind);
            if !well_formed {
                self.diagnostics
                    .push(GhsDiagnostic::UnknownStatement { code: code.clone() });
                continue;
            }
            out.extend(self.phrase(code));
        }
        out
    }
}
