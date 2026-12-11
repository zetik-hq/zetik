//! Structured GHS / CLP compliance diagnostics.

// Rust guideline compliant 2026-12-10

use serde::Serialize;

use super::pictogram::GhsPictogram;
use super::ufi::UfiDefect;

/// One reason a GHS / CLP label request is not compliant.
///
/// Diagnostics are collected, not short-circuited: a rejected request reports every
/// defect at once inside [`crate::ComplianceError::GhsNonCompliant`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum GhsDiagnostic {
    /// An input field is empty, too long, or out of range.
    FieldOutOfBounds {
        /// Name of the offending `SdsInput` field.
        field: &'static str,
        /// Human-readable bound that was violated.
        reason: String,
    },
    /// The code is not a known CLP statement of the expected kind (`H`, `P` or `EUH`).
    UnknownStatement {
        /// The offending code.
        code: String,
    },
    /// The hazard statement covers several categories with different label elements.
    MissingHazardCategory {
        /// The hazard statement code.
        code: String,
    },
    /// The category is not one the hazard statement covers.
    InvalidHazardCategory {
        /// The hazard statement code.
        code: String,
        /// The rejected category.
        category: String,
    },
    /// The statement has no phrase in the target language pack.
    UnresolvedPhrase {
        /// The statement code.
        code: String,
        /// The target language.
        language: String,
    },
    /// No language pack is loaded for the target language.
    UnsupportedLanguage {
        /// The requested language.
        language: String,
    },
    /// The Unique Formula Identifier is malformed or fails its checksum.
    InvalidUfi {
        /// The rejected UFI.
        ufi: String,
        /// Why it was rejected.
        defect: UfiDefect,
    },
    /// A pictogram is smaller than the CLP Annex I 1.2.1 minimum for the container volume.
    PictogramBelowMinimum {
        /// The undersized pictogram.
        pictogram: GhsPictogram,
        /// Side of its diamond in micrometers (`µm`), rounded down.
        side_um: i64,
        /// Minimum diamond side for the container volume in micrometers (`µm`).
        minimum_side_um: i64,
        /// Declared nominal container volume in milliliters.
        container_volume_ml: u64,
    },
    /// The pictogram region cannot hold every active pictogram.
    GridOverflow {
        /// Number of active pictograms.
        pictograms: usize,
        /// Number of diamonds the region holds.
        capacity: usize,
    },
    /// The pictogram region geometry is unusable.
    InvalidGrid {
        /// Human-readable reason.
        reason: String,
    },
}
