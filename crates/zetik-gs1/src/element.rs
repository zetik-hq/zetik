//! Validated GS1 Application Identifier element newtype.

// Rust guideline compliant 2026-10-09

use crate::date::Gs1Date;
use crate::decimal::ImplicitDecimal;
use crate::dictionary::{AiSpec, DateFormat, lookup_ai};
use crate::error::Gs1Error;
use crate::{validate_element, validate_element_with_reference_year};
use core::fmt;
use serde::{Deserialize, Serialize};

/// Validated GS1 `(AI, value)` element enforcing all normative field invariants.
///
/// Every `Gs1Element` is guaranteed to hold a recognized GS1 Application Identifier,
/// valid length and character set, valid Modulo-10 check digit (when defined), and
/// valid calendar date/time (when defined).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "RawGs1Element")]
pub struct Gs1Element {
    ai: String,
    value: String,
}

/// Wire helper used by `serde::Deserialize` so deserialized elements still enforce invariants.
#[derive(Deserialize)]
struct RawGs1Element {
    ai: String,
    value: String,
}

impl TryFrom<RawGs1Element> for Gs1Element {
    type Error = Gs1Error;

    fn try_from(raw: RawGs1Element) -> Result<Self, Self::Error> {
        Self::new(raw.ai, raw.value)
    }
}

impl Gs1Element {
    /// Constructs a validated [`Gs1Element`] using the default `2000..=2099` date window.
    ///
    /// # Examples
    ///
    /// ```
    /// use zetik_gs1::Gs1Element;
    ///
    /// let gtin = Gs1Element::new("01", "09506000134352").expect("valid GTIN");
    /// assert_eq!(gtin.to_string(), "(01)09506000134352");
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error`] if `ai` is unknown or `value` violates any GS1 field rule.
    pub fn new(ai: impl AsRef<str>, value: impl AsRef<str>) -> Result<Self, Gs1Error> {
        let ai = ai.as_ref();
        let value = value.as_ref();
        validate_element(ai, value)?;
        Ok(Self {
            ai: ai.to_owned(),
            value: value.to_owned(),
        })
    }

    /// Constructs a validated [`Gs1Element`] using the GS1 Section 7.12 51-year date window.
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error`] if `ai` is unknown, `reference_year` is out of bounds, or
    /// `value` violates any GS1 field rule.
    pub fn with_reference_year(
        ai: impl AsRef<str>,
        value: impl AsRef<str>,
        reference_year: i32,
    ) -> Result<Self, Gs1Error> {
        let ai = ai.as_ref();
        let value = value.as_ref();
        validate_element_with_reference_year(ai, value, reference_year)?;
        Ok(Self {
            ai: ai.to_owned(),
            value: value.to_owned(),
        })
    }

    /// Returns the Application Identifier code (e.g., `"01"`, `"17"`, `"3103"`).
    #[must_use]
    pub fn ai(&self) -> &str {
        &self.ai
    }

    /// Returns the validated element value.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Returns the static [`AiSpec`] for this element's Application Identifier.
    ///
    /// # Panics
    ///
    /// Never panics because `Gs1Element` validates its AI against the static dictionary
    /// upon construction.
    #[must_use]
    pub fn spec(&self) -> AiSpec {
        #[expect(
            clippy::expect_used,
            reason = "Gs1Element invariants guarantee self.ai is in the static dictionary"
        )]
        lookup_ai(&self.ai).expect("validated Gs1Element always has a known AI")
    }

    /// Parses this element's value as a [`Gs1Date`] when it is a six-digit `YYMMDD` AI.
    ///
    /// Returns `None` for non-date AIs or multi-part date-time AIs.
    #[must_use]
    pub fn as_date(&self) -> Option<Gs1Date> {
        if self.spec().date_format() == DateFormat::YyMmDd {
            Gs1Date::parse(&self.value).ok()
        } else {
            None
        }
    }

    /// Parses this element's value as an [`ImplicitDecimal`] when it is a decimal AI.
    ///
    /// Returns `None` for AIs without an implied decimal indicator.
    #[must_use]
    pub fn as_implicit_decimal(&self) -> Option<ImplicitDecimal> {
        if self.spec().implicit_decimals().is_some() {
            ImplicitDecimal::from_ai_value(&self.ai, &self.value).ok()
        } else {
            None
        }
    }
}

impl fmt::Display for Gs1Element {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({}){}", self.ai, self.value)
    }
}
