//! GS1 Section 7.8.4 `FNC1 (0x1D)` optimizer, builder, and `EncodedGs1` output contract.
//!
//! Elements are partitioned strictly according to the GS1 General Specifications
//! Section 7.8.4 predefined-length table:
//! - Predefined-Length AIs (`00`, `01`–`04`, `11`–`19`, `20`, `31xx`–`36xx`, `41x`)
//!   are placed first in caller input order with zero `0x1D` separators.
//! - All remaining AIs (both fixed-length AIs absent from Section 7.8.4 such as
//!   `7001`, `8001`, `8018`, and variable-length AIs such as `10`, `21`, `91`)
//!   follow in caller input order, separated by `0x1D` whenever followed by
//!   another AI, with any trailing `0x1D` omitted.

// Rust guideline compliant 2026-10-09

use crate::element::Gs1Element;
use crate::error::Gs1Error;
use crate::relations::{RelationViolationKind, validate_relations};
use core::fmt;
use serde::{Deserialize, Serialize};

/// ASCII Group Separator (`0x1D`) representing `FNC1` in GS1 element strings.
///
/// Defined by GS1 General Specifications Section 7.8.4 as the separator character
/// terminating non-predefined-length Application Identifiers when followed by
/// another AI.
pub const FNC1_SEPARATOR: char = '\x1D';

/// Typed token in an optimized GS1 element string for downstream renderers and backends.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Gs1Token {
    /// Function Code 1 (`FNC1`, ASCII `0x1D`) field separator.
    Fnc1,
    /// Contiguous GS1 data segment (`AI` concatenated with its validated value).
    Data(String),
}

/// Immutable, Section 7.8.4-optimized GS1 element string contract.
///
/// Consumed by downstream `zetik-render` and `zetik-backends` emitters (ZPL II,
/// TSPL2, SBPL, DPL, PDF/A) without re-parsing raw `0x1D` bytes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "RawEncodedGs1")]
pub struct EncodedGs1 {
    elements: Vec<Gs1Element>,
    element_string: String,
    hri: String,
    tokens: Vec<Gs1Token>,
}

/// Wire helper used by `serde::Deserialize` so deserialized payloads enforce all invariants.
#[derive(Deserialize)]
struct RawEncodedGs1 {
    elements: Vec<Gs1Element>,
}

impl TryFrom<RawEncodedGs1> for EncodedGs1 {
    type Error = Gs1Error;

    fn try_from(raw: RawEncodedGs1) -> Result<Self, Self::Error> {
        Self::from_elements(raw.elements)
    }
}

impl EncodedGs1 {
    /// Optimizes validated [`Gs1Element`] items into an immutable [`EncodedGs1`] contract.
    ///
    /// # Examples
    ///
    /// ```
    /// use zetik_gs1::{EncodedGs1, Gs1Element};
    ///
    /// let encoded = EncodedGs1::from_elements([
    ///     Gs1Element::new("10", "LOT1").expect("valid lot"),
    ///     Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
    /// ])
    /// .expect("valid GS1 payload");
    /// assert_eq!(encoded.element_string(), "010950600013435210LOT1");
    /// assert_eq!(encoded.hri(), "(01)09506000134352(10)LOT1");
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error::EmptyElementString`] if `elements` is empty,
    /// [`Gs1Error::DuplicateAi`] if an AI appears more than once, or
    /// [`Gs1Error::RelationViolation`] if an inter-AI relational rule fails.
    pub fn from_elements(elements: impl IntoIterator<Item = Gs1Element>) -> Result<Self, Gs1Error> {
        let collected: Vec<Gs1Element> = elements.into_iter().collect();
        if collected.is_empty() {
            return Err(Gs1Error::EmptyElementString);
        }
        check_relations_blocking(&collected)?;
        Ok(optimize_validated_elements(collected))
    }

    /// Returns the Section 7.8.4-ordered validated [`Gs1Element`] slice.
    #[must_use]
    pub fn elements(&self) -> &[Gs1Element] {
        &self.elements
    }

    /// Returns the raw GS1 element string with normative `0x1D` (`FNC1`) separators.
    #[must_use]
    pub fn element_string(&self) -> &str {
        &self.element_string
    }

    /// Returns the canonical parenthesized Human Readable Interpretation (e.g., `(01)...(10)...`).
    #[must_use]
    pub fn hri(&self) -> &str {
        &self.hri
    }

    /// Returns the typed [`Gs1Token`] (`Fnc1` / `Data`) stream for barcode encoders.
    #[must_use]
    pub fn tokens(&self) -> &[Gs1Token] {
        &self.tokens
    }
}

impl fmt::Display for EncodedGs1 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hri)
    }
}

/// Entry queued inside [`Gs1Builder`] prior to final `.build()` validation.
#[derive(Debug, Clone)]
enum BuilderEntry {
    Raw { ai: String, value: String },
    Validated(Gs1Element),
}

/// Blocking builder that validates elements and optimizes them per GS1 Section 7.8.4.
///
/// Per-field setters accept input without failing; all field syntax, check-digit,
/// calendar date, duplicate, and inter-AI relational checks run in [`Gs1Builder::build`].
#[derive(Debug, Clone, Default)]
pub struct Gs1Builder {
    entries: Vec<BuilderEntry>,
    reference_year: Option<i32>,
}

impl Gs1Builder {
    /// Creates an empty [`Gs1Builder`] using the default `2000..=2099` date window.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
            reference_year: None,
        }
    }

    /// Configures an explicit GS1 Section 7.12 51-year sliding century reference year.
    #[must_use]
    pub const fn with_reference_year(mut self, reference_year: i32) -> Self {
        self.reference_year = Some(reference_year);
        self
    }

    /// Appends a raw `(ai, value)` pair to be validated during [`Self::build`].
    #[must_use]
    pub fn ai(mut self, ai: impl Into<String>, value: impl Into<String>) -> Self {
        self.entries.push(BuilderEntry::Raw {
            ai: ai.into(),
            value: value.into(),
        });
        self
    }

    /// Appends a raw `(ai, value)` pair in place for iterative builder construction.
    pub fn push(&mut self, ai: impl Into<String>, value: impl Into<String>) -> &mut Self {
        self.entries.push(BuilderEntry::Raw {
            ai: ai.into(),
            value: value.into(),
        });
        self
    }

    /// Appends an already-validated [`Gs1Element`].
    #[must_use]
    pub fn element(mut self, element: Gs1Element) -> Self {
        self.entries.push(BuilderEntry::Validated(element));
        self
    }

    /// Appends multiple already-validated [`Gs1Element`] items.
    #[must_use]
    pub fn elements(mut self, elements: impl IntoIterator<Item = Gs1Element>) -> Self {
        self.entries
            .extend(elements.into_iter().map(BuilderEntry::Validated));
        self
    }

    /// Validates all queued elements and returns an optimized [`EncodedGs1`].
    ///
    /// # Examples
    ///
    /// ```
    /// use zetik_gs1::Gs1Builder;
    ///
    /// let encoded = Gs1Builder::new()
    ///     .ai("10", "LOT42")
    ///     .ai("01", "09506000134352")
    ///     .build()
    ///     .expect("valid GS1 payload");
    /// assert_eq!(encoded.element_string(), "010950600013435210LOT42");
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error::EmptyElementString`] if no elements were added,
    /// [`Gs1Error::DuplicateAi`] if an AI is repeated,
    /// [`Gs1Error::RelationViolation`] if inter-AI relational rules fail, or
    /// any field validation [`Gs1Error`] if an element is invalid.
    pub fn build(self) -> Result<EncodedGs1, Gs1Error> {
        if self.entries.is_empty() {
            return Err(Gs1Error::EmptyElementString);
        }

        let mut validated = Vec::with_capacity(self.entries.len());
        for entry in self.entries {
            match entry {
                BuilderEntry::Raw { ai, value } => {
                    let elem = match self.reference_year {
                        Some(year) => Gs1Element::with_reference_year(ai, value, year)?,
                        None => Gs1Element::new(ai, value)?,
                    };
                    validated.push(elem);
                }
                BuilderEntry::Validated(elem) => validated.push(elem),
            }
        }

        check_relations_blocking(&validated)?;
        Ok(optimize_validated_elements(validated))
    }
}

/// Converts the first relational diagnostic into a blocking [`Gs1Error`].
fn check_relations_blocking(elements: &[Gs1Element]) -> Result<(), Gs1Error> {
    if let Some(diagnostic) = validate_relations(elements).into_iter().next() {
        return match diagnostic.kind() {
            RelationViolationKind::DuplicateAi => Err(Gs1Error::DuplicateAi {
                ai: diagnostic.ai().to_owned(),
            }),
            RelationViolationKind::MutuallyExclusive
            | RelationViolationKind::MissingMandatoryAssociation => {
                Err(Gs1Error::RelationViolation { diagnostic })
            }
        };
    }
    Ok(())
}

/// Partitions validated elements per GS1 Section 7.8.4 and emits `element_string`, `hri`, and `tokens`.
fn optimize_validated_elements(elements: Vec<Gs1Element>) -> EncodedGs1 {
    let mut predefined = Vec::with_capacity(elements.len());
    let mut remaining = Vec::new();

    for elem in elements {
        if elem.spec().is_predefined_length() {
            predefined.push(elem);
        } else {
            remaining.push(elem);
        }
    }

    predefined.extend(remaining);
    let ordered = predefined;

    let mut element_string = String::new();
    let mut hri = String::new();
    let mut tokens = Vec::new();
    let mut current_chunk = String::new();

    let last_index = ordered.len().saturating_sub(1);

    for (idx, elem) in ordered.iter().enumerate() {
        let ai = elem.ai();
        let value = elem.value();

        element_string.push_str(ai);
        element_string.push_str(value);

        hri.push('(');
        hri.push_str(ai);
        hri.push(')');
        hri.push_str(value);

        current_chunk.push_str(ai);
        current_chunk.push_str(value);

        // GS1 Section 7.8.4: emit FNC1 (0x1D) after any AI not in the predefined-length
        // table whenever it is followed by another AI; omit any trailing FNC1.
        if !elem.spec().is_predefined_length() && idx < last_index {
            element_string.push(FNC1_SEPARATOR);
            tokens.push(Gs1Token::Data(core::mem::take(&mut current_chunk)));
            tokens.push(Gs1Token::Fnc1);
        }
    }

    if !current_chunk.is_empty() {
        tokens.push(Gs1Token::Data(current_chunk));
    }

    EncodedGs1 {
        elements: ordered,
        element_string,
        hri,
        tokens,
    }
}
