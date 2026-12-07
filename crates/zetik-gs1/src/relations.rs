//! Normative GS1 Section 4.14 inter-AI relational validation rules.
//!
//! Validates duplicate Application Identifiers, mutually exclusive AI pairs
//! (GS1 General Specifications Section 4.14.1), and mandatory AI associations
//! (GS1 General Specifications Section 4.14.2). Diagnostics are returned as
//! structured [`RelationDiagnostic`] values so audit callers can separate
//! inter-AI relational compliance from per-field syntax errors.

// Rust guideline compliant 2026-10-09

use crate::element::Gs1Element;
use core::fmt;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Category of a GS1 Section 4.14 inter-AI relational rule violation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum RelationViolationKind {
    /// Same Application Identifier appears multiple times in one element string.
    DuplicateAi,
    /// Two present Application Identifiers are mutually exclusive per GS1 Section 4.14.1.
    MutuallyExclusive,
    /// Present Application Identifier lacks a required companion AI per GS1 Section 4.14.2.
    MissingMandatoryAssociation,
}

impl fmt::Display for RelationViolationKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateAi => f.write_str("duplicate AI"),
            Self::MutuallyExclusive => f.write_str("mutually exclusive AIs"),
            Self::MissingMandatoryAssociation => f.write_str("missing mandatory association"),
        }
    }
}

/// Structured diagnostic describing a single GS1 inter-AI relational violation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RelationDiagnostic {
    kind: RelationViolationKind,
    ai: String,
    related_ais: Vec<String>,
    message: String,
}

impl RelationDiagnostic {
    /// Creates a new [`RelationDiagnostic`].
    fn new(
        kind: RelationViolationKind,
        ai: impl Into<String>,
        related_ais: Vec<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            ai: ai.into(),
            related_ais,
            message: message.into(),
        }
    }

    /// Returns the relational violation category.
    #[must_use]
    pub const fn kind(&self) -> RelationViolationKind {
        self.kind
    }

    /// Returns the primary Application Identifier that triggered the violation.
    #[must_use]
    pub fn ai(&self) -> &str {
        &self.ai
    }

    /// Returns the conflicting or required companion Application Identifiers.
    #[must_use]
    pub fn related_ais(&self) -> &[String] {
        &self.related_ais
    }

    /// Returns a human-readable explanation of the normative violation.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for RelationDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Mutually exclusive fixed AI pairs defined by GS1 General Specifications Section 4.14.1.
const MUTUALLY_EXCLUSIVE_PAIRS: &[(&str, &str)] = &[
    ("01", "02"),
    ("01", "03"),
    ("01", "37"),
    ("01", "255"),
    ("01", "8006"),
    ("01", "8026"),
    ("02", "03"),
    ("02", "21"),
    ("02", "8006"),
    ("02", "8026"),
    ("03", "8006"),
    ("03", "8026"),
    ("21", "235"),
    ("420", "421"),
    ("422", "426"),
    ("423", "426"),
    ("424", "426"),
    ("425", "426"),
    ("426", "427"),
    ("8006", "8026"),
    ("8017", "8018"),
];

/// Validates all GS1 Section 4.14 inter-AI relational rules in a single pass.
///
/// Checks duplicate Application Identifiers, mutually exclusive AI pairs
/// (Section 4.14.1), and mandatory companion associations (Section 4.14.2),
/// returning every violation in deterministic order.
///
/// # Examples
///
/// ```
/// use zetik_gs1::{Gs1Element, RelationViolationKind, validate_relations};
///
/// let orphan_lot = [Gs1Element::new("10", "LOT42").expect("valid lot")];
/// let diags = validate_relations(&orphan_lot);
/// assert_eq!(diags.len(), 1);
/// assert_eq!(diags[0].kind(), RelationViolationKind::MissingMandatoryAssociation);
/// ```
#[must_use]
pub fn validate_relations(elements: &[Gs1Element]) -> Vec<RelationDiagnostic> {
    let pairs: Vec<(&str, &str)> = elements
        .iter()
        .map(|elem| (elem.ai(), elem.value()))
        .collect();
    validate_relations_raw(&pairs)
}

/// Validates GS1 Section 4.14 inter-AI relational rules over raw `(ai, value)` pairs.
///
/// Used by the single-pass auditor so relational diagnostics run even when individual
/// elements fail check-digit or date validation, preventing false-positive missing-companion
/// errors.
#[must_use]
pub(crate) fn validate_relations_raw(items: &[(&str, &str)]) -> Vec<RelationDiagnostic> {
    let mut diagnostics = Vec::new();
    let mut seen_values: BTreeMap<&str, &str> = BTreeMap::new();
    let mut reported_duplicates: BTreeSet<&str> = BTreeSet::new();

    for &(ai, value) in items {
        if let Some(&first_value) = seen_values.get(ai) {
            if reported_duplicates.insert(ai) {
                let message = if first_value == value {
                    format!("duplicate AI `{ai}` appears multiple times in the same element string")
                } else {
                    format!(
                        "duplicate AI `{ai}` appears with conflicting values (`{first_value}` vs `{value}`)"
                    )
                };
                diagnostics.push(RelationDiagnostic::new(
                    RelationViolationKind::DuplicateAi,
                    ai,
                    vec![ai.to_owned()],
                    message,
                ));
            }
        } else {
            seen_values.insert(ai, value);
        }
    }

    let present: BTreeSet<&str> = seen_values.keys().copied().collect();

    check_mutually_exclusive(&present, &mut diagnostics);
    check_mandatory_associations(&present, &mut diagnostics);

    diagnostics
}

fn check_mutually_exclusive(present: &BTreeSet<&str>, diagnostics: &mut Vec<RelationDiagnostic>) {
    for &(left, right) in MUTUALLY_EXCLUSIVE_PAIRS {
        if present.contains(left) && present.contains(right) {
            diagnostics.push(RelationDiagnostic::new(
                RelationViolationKind::MutuallyExclusive,
                left,
                vec![right.to_owned()],
                format!(
                    "AI `{left}` and AI `{right}` are mutually exclusive per GS1 Section 4.14.1"
                ),
            ));
        }
    }

    // Parametric measure/amount families: two distinct AIs sharing the same 3-digit
    // prefix in 310n-369n or 390n-395n represent the same measure with conflicting scales.
    let mut parametric_families: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for &ai in present {
        if is_parametric_decimal_ai(ai) {
            parametric_families.entry(&ai[..3]).or_default().push(ai);
        }
    }
    for ais in parametric_families.values() {
        if ais.len() > 1 {
            let first = ais[0];
            for &other in &ais[1..] {
                diagnostics.push(RelationDiagnostic::new(
                    RelationViolationKind::MutuallyExclusive,
                    first,
                    vec![other.to_owned()],
                    format!(
                        "AI `{first}` and AI `{other}` conflict within the same decimal measure family"
                    ),
                ));
            }
        }
    }

    // Parametric cross-family exclusions: 390n+391n, 392n+393n, and 394n+8111.
    check_prefix_exclusion(present, "390", "391", diagnostics);
    check_prefix_exclusion(present, "392", "393", diagnostics);
    if present.contains("8111")
        && let Some(&ai394) = present.iter().find(|ai| ai.starts_with("394"))
    {
        diagnostics.push(RelationDiagnostic::new(
            RelationViolationKind::MutuallyExclusive,
            ai394,
            vec!["8111".to_owned()],
            format!("AI `{ai394}` and AI `8111` are mutually exclusive per GS1 Section 4.14.1"),
        ));
    }
}

fn check_prefix_exclusion(
    present: &BTreeSet<&str>,
    left_prefix: &str,
    right_prefix: &str,
    diagnostics: &mut Vec<RelationDiagnostic>,
) {
    if let (Some(&left), Some(&right)) = (
        present.iter().find(|ai| ai.starts_with(left_prefix)),
        present.iter().find(|ai| ai.starts_with(right_prefix)),
    ) {
        diagnostics.push(RelationDiagnostic::new(
            RelationViolationKind::MutuallyExclusive,
            left,
            vec![right.to_owned()],
            format!("AI `{left}` and AI `{right}` are mutually exclusive per GS1 Section 4.14.1"),
        ));
    }
}

fn check_mandatory_associations(
    present: &BTreeSet<&str>,
    diagnostics: &mut Vec<RelationDiagnostic>,
) {
    for &ai in present {
        if let Some(required_any) = required_companion_ais(ai)
            && !required_any.iter().any(|req| present.contains(req))
        {
            let formatted = required_any.join("`, `");
            diagnostics.push(RelationDiagnostic::new(
                RelationViolationKind::MissingMandatoryAssociation,
                ai,
                required_any.iter().map(|&s| s.to_owned()).collect(),
                format!(
                    "AI `{ai}` requires at least one companion AI from [`{formatted}`] per GS1 Section 4.14.2"
                ),
            ));
        }

        // Secondary serial number (250) additionally requires AI 21 alongside GTIN/ITIP.
        if ai == "250" && !present.contains("21") {
            diagnostics.push(RelationDiagnostic::new(
                RelationViolationKind::MissingMandatoryAssociation,
                "250",
                vec!["21".to_owned()],
                "AI `250` requires companion AI `21` per GS1 Section 4.14.2",
            ));
        }
    }
}

/// Returns the set of acceptable companion AIs (any-of) mandated by GS1 Section 4.14.2.
fn required_companion_ais(ai: &str) -> Option<&'static [&'static str]> {
    match ai {
        "02" | "8026" => Some(&["37"]),
        "37" => Some(&["02", "8026"]),
        "10" | "11" | "13" | "15" | "16" | "17" | "20" | "240" | "241" | "242" => {
            Some(&["01", "02", "03", "8006", "8026"])
        }
        "21" | "250" => Some(&["01", "03", "8006"]),
        "22" | "243" | "8001" | "8200" => Some(&["01"]),
        "251" | "8008" | "8012" => Some(&["01", "8006"]),
        "30" | "7001" | "8005" => Some(&["01", "02"]),
        "403" => Some(&["00"]),
        "8011" => Some(&["8010"]),
        "8019" => Some(&["8017", "8018"]),
        "8020" => Some(&["415"]),
        "8111" => Some(&["255"]),
        _ => required_companion_for_parametric(ai),
    }
}

fn required_companion_for_parametric(ai: &str) -> Option<&'static [&'static str]> {
    if ai.len() == 4 && ai.bytes().all(|b| b.is_ascii_digit()) {
        let prefix = &ai[..3];
        if let Ok(code) = prefix.parse::<u16>() {
            return match code {
                310..=316 | 320..=329 | 337 | 350..=352 | 356..=357 | 360..=361 | 364..=366 => {
                    Some(&["01", "02"])
                }
                330..=336 | 340..=349 | 353..=355 | 362..=363 | 367..=369 | 430..=432 => {
                    Some(&["00"])
                }
                392 | 393 | 395 => Some(&["01"]),
                394 => Some(&["255"]),
                _ => None,
            };
        }
    }
    None
}

fn is_parametric_decimal_ai(ai: &str) -> bool {
    if ai.len() != 4 || !ai.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    matches!(ai[..3].parse::<u16>(), Ok(310..=369 | 390..=395))
}
