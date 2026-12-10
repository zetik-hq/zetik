//! Safety Data Sheet input model with bounded validation.

// Rust guideline compliant 2026-12-10

use serde::{Deserialize, Serialize};

use super::diagnostic::GhsDiagnostic;
use super::phrases::{MAX_LANGUAGE_CHARS, MAX_STATEMENT_CODE_CHARS, is_language_code};

/// Maximum length of the substance or mixture name, in characters.
pub const MAX_SUBSTANCE_NAME_CHARS: usize = 200;
/// Maximum number of classified hazards.
pub const MAX_HAZARDS: usize = 64;
/// Maximum number of precautionary statements.
pub const MAX_PRECAUTIONARY_STATEMENTS: usize = 64;
/// Maximum number of supplemental (`EUH`) statements.
pub const MAX_SUPPLEMENTAL_STATEMENTS: usize = 32;
/// Maximum length of a hazard category, in characters.
pub const MAX_CATEGORY_CHARS: usize = 8;
/// Largest accepted nominal container volume, in milliliters (10 m³).
pub const MAX_CONTAINER_VOLUME_ML: u64 = 10_000_000;

/// One hazard statement from section 2 of a Safety Data Sheet.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassifiedHazard {
    /// Hazard statement code, such as `"H315"`.
    pub code: String,
    /// Hazard category, required only for statements that span categories with different
    /// signal words (`H207`, `H228`, `H242`, `H261`, `H272`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
}

impl ClassifiedHazard {
    /// A hazard statement without a category.
    #[must_use]
    pub fn code(code: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            category: None,
        }
    }

    /// A hazard statement with its category, such as `("H228", "1")`.
    #[must_use]
    pub fn with_category(code: impl Into<String>, category: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            category: Some(category.into()),
        }
    }
}

/// Label-relevant extract of a Safety Data Sheet.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SdsInput {
    /// Substance or mixture identity, 1 to 200 characters.
    pub substance_name: String,
    /// Hazard statements (at most 64).
    pub hazards: Vec<ClassifiedHazard>,
    /// Precautionary statement codes, combined codes allowed (at most 64).
    #[serde(default)]
    pub precautionary_statements: Vec<String>,
    /// Supplemental `EUH` statement codes (at most 32).
    #[serde(default)]
    pub supplemental_statements: Vec<String>,
    /// Unique Formula Identifier, `XXXX-XXXX-XXXX-XXXX`, when the mixture has one.
    #[serde(default)]
    pub ufi: Option<String>,
    /// Nominal container volume in milliliters, `1..=10_000_000`.
    pub container_volume_ml: u64,
    /// Label language code, such as `"fr"`.
    pub language: String,
}

fn out_of_bounds(field: &'static str, reason: impl Into<String>) -> GhsDiagnostic {
    GhsDiagnostic::FieldOutOfBounds {
        field,
        reason: reason.into(),
    }
}

fn check_count(field: &'static str, len: usize, max: usize, out: &mut Vec<GhsDiagnostic>) {
    if len > max {
        out.push(out_of_bounds(
            field,
            format!("{len} entries exceed the limit of {max}"),
        ));
    }
}

fn check_codes<'a>(
    field: &'static str,
    codes: impl IntoIterator<Item = &'a str>,
    out: &mut Vec<GhsDiagnostic>,
) {
    if codes
        .into_iter()
        .any(|c| c.is_empty() || c.chars().count() > MAX_STATEMENT_CODE_CHARS)
    {
        out.push(out_of_bounds(
            field,
            format!("each code must hold 1 to {MAX_STATEMENT_CODE_CHARS} characters"),
        ));
    }
}

impl SdsInput {
    /// Checks every field bound and returns the violations; empty when the input is valid.
    #[must_use]
    pub fn bound_violations(&self) -> Vec<GhsDiagnostic> {
        let mut out = Vec::new();
        let name_chars = self.substance_name.chars().count();
        if self.substance_name.trim().is_empty() || name_chars > MAX_SUBSTANCE_NAME_CHARS {
            out.push(out_of_bounds(
                "substance_name",
                format!("must hold 1 to {MAX_SUBSTANCE_NAME_CHARS} characters, got {name_chars}"),
            ));
        } else if self.substance_name.chars().any(char::is_control) {
            out.push(out_of_bounds(
                "substance_name",
                "contains control characters",
            ));
        }
        check_count("hazards", self.hazards.len(), MAX_HAZARDS, &mut out);
        check_count(
            "precautionary_statements",
            self.precautionary_statements.len(),
            MAX_PRECAUTIONARY_STATEMENTS,
            &mut out,
        );
        check_count(
            "supplemental_statements",
            self.supplemental_statements.len(),
            MAX_SUPPLEMENTAL_STATEMENTS,
            &mut out,
        );
        check_codes(
            "hazards",
            self.hazards.iter().map(|h| h.code.as_str()),
            &mut out,
        );
        if self.hazards.iter().any(|h| {
            h.category
                .as_ref()
                .is_some_and(|c| c.is_empty() || c.chars().count() > MAX_CATEGORY_CHARS)
        }) {
            out.push(out_of_bounds(
                "hazards",
                format!("each category must hold 1 to {MAX_CATEGORY_CHARS} characters"),
            ));
        }
        check_codes(
            "precautionary_statements",
            self.precautionary_statements.iter().map(String::as_str),
            &mut out,
        );
        check_codes(
            "supplemental_statements",
            self.supplemental_statements.iter().map(String::as_str),
            &mut out,
        );
        if !(1..=MAX_CONTAINER_VOLUME_ML).contains(&self.container_volume_ml) {
            out.push(out_of_bounds(
                "container_volume_ml",
                format!("must lie in 1..={MAX_CONTAINER_VOLUME_ML} mL"),
            ));
        }
        if !is_language_code(&self.language) {
            out.push(out_of_bounds(
                "language",
                format!("must be a language tag of 2 to {MAX_LANGUAGE_CHARS} characters"),
            ));
        }
        out
    }
}
