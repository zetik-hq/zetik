//! Exact float-free integer implicit-decimal representation for GS1 measure and price AIs.

// Rust guideline compliant 2026-10-09

use crate::error::Gs1Error;
use crate::validate_element;
use core::fmt;
use serde::{Deserialize, Serialize};

/// Maximum implied decimal scale supported by GS1 AIs (`0..=9`).
pub const MAX_IMPLICIT_DECIMALS: u8 = 9;

/// Exact integer representation `(mantissa, decimals)` for GS1 implicit-decimal AIs.
///
/// Covers trade/logistics measurement AIs (`310n`–`369n`) and monetary/discount AIs
/// (`390n`–`395n`) with zero floating-point arithmetic, ensuring bit-identical results
/// across `x86_64`, `aarch64`, and `wasm32-unknown-unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImplicitDecimal {
    mantissa: i64,
    decimals: u8,
}

impl ImplicitDecimal {
    /// Creates an [`ImplicitDecimal`] from an explicit integer `mantissa` and `decimals` scale.
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error::InvalidDecimal`] if `decimals > 9`.
    pub fn new(mantissa: i64, decimals: u8) -> Result<Self, Gs1Error> {
        if decimals > MAX_IMPLICIT_DECIMALS {
            return Err(Gs1Error::InvalidDecimal {
                ai: String::new(),
                value: mantissa.to_string(),
                reason: format!(
                    "implied decimal scale {decimals} exceeds maximum {MAX_IMPLICIT_DECIMALS}"
                ),
            });
        }
        Ok(Self { mantissa, decimals })
    }

    /// Parses an implicit-decimal GS1 AI (`310n`–`369n` or `390n`–`395n`) into an exact integer value.
    ///
    /// For ISO 4217 currency-prefixed AIs (`391n` and `393n`), the leading 3-digit
    /// currency code is validated and stripped before parsing the numeric amount.
    ///
    /// # Examples
    ///
    /// ```
    /// use zetik_gs1::ImplicitDecimal;
    ///
    /// let weight = ImplicitDecimal::from_ai_value("3103", "001250").expect("valid");
    /// assert_eq!(weight.mantissa(), 1250);
    /// assert_eq!(weight.decimals(), 3);
    /// assert_eq!(weight.to_string(), "1.250");
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error::UnknownAi`], [`Gs1Error::InvalidLength`], or
    /// [`Gs1Error::InvalidCharacter`] if the AI/value fails base validation, or
    /// [`Gs1Error::InvalidDecimal`] if `ai` is not an implicit-decimal AI or the
    /// numeric mantissa cannot be parsed as an `i64`.
    pub fn from_ai_value(ai: impl AsRef<str>, value: impl AsRef<str>) -> Result<Self, Gs1Error> {
        let ai = ai.as_ref();
        let value = value.as_ref();
        let spec = validate_element(ai, value)?;
        let Some(decimals) = spec.implicit_decimals() else {
            return Err(Gs1Error::InvalidDecimal {
                ai: ai.to_owned(),
                value: value.to_owned(),
                reason: "AI does not carry an implicit decimal indicator".to_owned(),
            });
        };

        let digits = if spec.has_iso_currency_prefix() {
            &value[3..]
        } else {
            value
        };

        let mantissa = digits
            .parse::<i64>()
            .map_err(|_| Gs1Error::InvalidDecimal {
                ai: ai.to_owned(),
                value: value.to_owned(),
                reason: "mantissa out of i64 range".to_owned(),
            })?;

        Ok(Self { mantissa, decimals })
    }

    /// Returns the unscaled integer mantissa.
    #[must_use]
    pub const fn mantissa(&self) -> i64 {
        self.mantissa
    }

    /// Returns the number of implied decimal places (`0..=9`).
    #[must_use]
    pub const fn decimals(&self) -> u8 {
        self.decimals
    }
}

impl fmt::Display for ImplicitDecimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.decimals == 0 {
            return write!(f, "{}", self.mantissa);
        }

        let scale = 10_u128.pow(u32::from(self.decimals));
        let negative = self.mantissa < 0;
        let abs = self.mantissa.unsigned_abs();
        let abs_u128 = u128::from(abs);
        let int_part = abs_u128 / scale;
        let frac_part = abs_u128 % scale;
        let width = usize::from(self.decimals);

        if negative {
            write!(f, "-{int_part}.{frac_part:0width$}")
        } else {
            write!(f, "{int_part}.{frac_part:0width$}")
        }
    }
}
