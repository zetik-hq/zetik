//! CLP Annex I hazard statement table, Article 26 pictogram precedence, and Article 20
//! signal word precedence.

// Rust guideline compliant 2026-12-10

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::pictogram::GhsPictogram;

/// CLP signal word (Article 20). [`SignalWord::Danger`] ranks above [`SignalWord::Warning`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalWord {
    /// Less severe hazard categories.
    Warning,
    /// More severe hazard categories.
    Danger,
}

impl SignalWord {
    /// Returns the language-pack key of this signal word (`"danger"` or `"warning"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Warning => "warning",
            Self::Danger => "danger",
        }
    }
}

/// Label elements a single hazard statement contributes before precedence rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HazardEffect {
    /// Pictograms the statement requires.
    pub pictograms: &'static [GhsPictogram],
    /// Signal word the statement requires, if any.
    pub signal_word: Option<SignalWord>,
}

/// Why a hazard statement code could not be resolved to label elements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HazardLookupError {
    /// The code is not a CLP hazard statement.
    Unknown,
    /// The statement covers several categories and no category was given.
    MissingCategory,
    /// The given category is not one the statement covers.
    InvalidCategory,
}

use GhsPictogram::{Ghs01, Ghs02, Ghs03, Ghs04, Ghs05, Ghs06, Ghs07, Ghs08, Ghs09};
use SignalWord::{Danger, Warning};

const fn effect(
    pictograms: &'static [GhsPictogram],
    signal_word: Option<SignalWord>,
) -> HazardEffect {
    HazardEffect {
        pictograms,
        signal_word,
    }
}

/// `(code, pictograms, danger categories, warning categories)`.
type CategoryRule = (
    &'static str,
    &'static [GhsPictogram],
    &'static [&'static str],
    &'static [&'static str],
);

/// Statements whose signal word depends on the hazard category.
const CATEGORY_DEPENDENT: &[CategoryRule] = &[
    ("H207", &[Ghs02], &["2"], &["3"]),
    ("H228", &[Ghs02], &["1"], &["2"]),
    ("H242", &[Ghs02], &["C", "D"], &["E", "F"]),
    ("H261", &[Ghs02], &["2"], &["3"]),
    ("H272", &[Ghs03], &["2"], &["3"]),
];

/// Resolves a hazard statement code (and its category, when the code needs one).
pub(crate) fn lookup(
    code: &str,
    category: Option<&str>,
) -> Result<HazardEffect, HazardLookupError> {
    if let Some((_, pictograms, danger, warning)) =
        CATEGORY_DEPENDENT.iter().find(|(c, ..)| *c == code)
    {
        let category = category.ok_or(HazardLookupError::MissingCategory)?;
        return if danger.contains(&category) {
            Ok(effect(pictograms, Some(Danger)))
        } else if warning.contains(&category) {
            Ok(effect(pictograms, Some(Warning)))
        } else {
            Err(HazardLookupError::InvalidCategory)
        };
    }
    fixed(code).ok_or(HazardLookupError::Unknown)
}

/// Statements whose label elements do not depend on the category.
fn fixed(code: &str) -> Option<HazardEffect> {
    let e = match code {
        "H200" | "H201" | "H202" | "H203" | "H205" | "H240" => effect(&[Ghs01], Some(Danger)),
        "H204" => effect(&[Ghs01], Some(Warning)),
        "H241" => effect(&[Ghs01, Ghs02], Some(Danger)),
        "H206" | "H220" | "H222" | "H224" | "H225" | "H232" | "H250" | "H251" | "H260" => {
            effect(&[Ghs02], Some(Danger))
        }
        "H208" | "H223" | "H226" | "H252" => effect(&[Ghs02], Some(Warning)),
        "H221" | "H229" => effect(&[], Some(Warning)),
        "H230" | "H231" | "H362" | "H412" | "H413" => effect(&[], None),
        "H411" => effect(&[Ghs09], None),
        "H270" | "H271" => effect(&[Ghs03], Some(Danger)),
        "H280" | "H281" => effect(&[Ghs04], Some(Warning)),
        "H290" => effect(&[Ghs05], Some(Warning)),
        "H314" | "H318" => effect(&[Ghs05], Some(Danger)),
        "H300" | "H301" | "H310" | "H311" | "H330" | "H331" => effect(&[Ghs06], Some(Danger)),
        "H302" | "H312" | "H315" | "H317" | "H319" | "H332" | "H335" | "H336" | "H420" => {
            effect(&[Ghs07], Some(Warning))
        }
        "H304" | "H334" | "H340" | "H350" | "H350i" | "H360" | "H360F" | "H360D" | "H360FD"
        | "H360Fd" | "H360Df" | "H370" | "H372" => effect(&[Ghs08], Some(Danger)),
        "H341" | "H351" | "H361" | "H361f" | "H361d" | "H361fd" | "H371" | "H373" => {
            effect(&[Ghs08], Some(Warning))
        }
        "H400" | "H410" => effect(&[Ghs09], Some(Warning)),
        _ => return None,
    };
    Some(e)
}

/// Irritation and sensitisation statements GHS05 and GHS08 (H334) override on GHS07.
const GHS05_OVERRIDES_GHS07: &[&str] = &["H315", "H319"];
const GHS08_RESP_OVERRIDES_GHS07: &[&str] = &["H315", "H317", "H319"];

/// Applies CLP Article 26 precedence to the pictograms triggered by `statements`.
///
/// Returns the remaining pictograms in ascending `GHS01..GHS09` order.
pub(crate) fn apply_precedence(statements: &[(&str, HazardEffect)]) -> Vec<GhsPictogram> {
    let mut triggers: BTreeMap<GhsPictogram, BTreeSet<&str>> = BTreeMap::new();
    for (code, effect) in statements {
        for pictogram in effect.pictograms {
            triggers.entry(*pictogram).or_default().insert(code);
        }
    }
    let has = |p: GhsPictogram| triggers.contains_key(&p);
    let only = |p: GhsPictogram, allowed: &[&str]| {
        triggers
            .get(&p)
            .is_some_and(|codes| codes.iter().all(|c| allowed.contains(c)))
    };

    let mut drop = BTreeSet::new();
    // Article 26(1)(a): GHS01 makes GHS02 and GHS03 optional, unless a statement
    // requires them together with GHS01 (H241).
    if has(Ghs01) {
        for p in [Ghs02, Ghs03] {
            let joint = triggers.get(&p).is_some_and(|codes| {
                codes.iter().any(|c| {
                    statements
                        .iter()
                        .any(|(sc, e)| sc == c && e.pictograms.contains(&Ghs01))
                })
            });
            if !joint {
                drop.insert(p);
            }
        }
    }
    // Article 26(1)(b): GHS06 removes GHS07.
    if has(Ghs06) {
        drop.insert(Ghs07);
    }
    // Article 26(1)(c): GHS05 removes GHS07 for skin or eye irritation.
    if has(Ghs05) && only(Ghs07, GHS05_OVERRIDES_GHS07) {
        drop.insert(Ghs07);
    }
    // Article 26(1)(d): GHS08 for respiratory sensitisation removes GHS07 for skin
    // sensitisation and skin or eye irritation.
    let resp_sens = triggers
        .get(&Ghs08)
        .is_some_and(|codes| codes.contains("H334"));
    if resp_sens && only(Ghs07, GHS08_RESP_OVERRIDES_GHS07) {
        drop.insert(Ghs07);
    }
    triggers.into_keys().filter(|p| !drop.contains(p)).collect()
}

/// Applies CLP Article 20(3): `Danger` excludes `Warning`.
pub(crate) fn signal_word<'a>(
    effects: impl IntoIterator<Item = &'a HazardEffect>,
) -> Option<SignalWord> {
    effects.into_iter().filter_map(|e| e.signal_word).max()
}
