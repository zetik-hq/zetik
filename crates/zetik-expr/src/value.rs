//! Typed runtime values produced and consumed by `zetik-expr` evaluation.

// Rust guideline compliant 2026-10-09

use std::fmt;

use crate::date::CivilDate;
use crate::decimal::FixedDecimal;

/// Typed value stored in [`EvalContext`](crate::EvalContext) or returned by [`Expression::eval`](crate::Expression::eval).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Value {
    /// Boolean value (`true` or `false`).
    Bool(bool),
    /// Signed 64-bit integer value.
    Int(i64),
    /// Deterministic float-free fixed-point decimal value.
    Decimal(FixedDecimal),
    /// Proleptic Gregorian civil calendar date.
    Date(CivilDate),
    /// UTF-8 string value.
    Str(String),
}

impl Value {
    /// Returns a human-readable name for this value's runtime type.
    #[must_use]
    pub const fn type_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "bool",
            Self::Int(_) => "int",
            Self::Decimal(_) => "decimal",
            Self::Date(_) => "date",
            Self::Str(_) => "string",
        }
    }

    /// Returns the inner boolean when this value is [`Value::Bool`].
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Returns the inner integer when this value is [`Value::Int`].
    #[must_use]
    pub const fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }

    /// Returns the inner decimal when this value is [`Value::Decimal`].
    #[must_use]
    pub const fn as_decimal(&self) -> Option<FixedDecimal> {
        match self {
            Self::Decimal(d) => Some(*d),
            _ => None,
        }
    }

    /// Returns the inner civil date when this value is [`Value::Date`].
    #[must_use]
    pub const fn as_date(&self) -> Option<CivilDate> {
        match self {
            Self::Date(d) => Some(*d),
            _ => None,
        }
    }

    /// Returns the inner string slice when this value is [`Value::Str`].
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(b) => write!(f, "{b}"),
            Self::Int(n) => write!(f, "{n}"),
            Self::Decimal(d) => write!(f, "{d}"),
            Self::Date(d) => write!(f, "{d}"),
            Self::Str(s) => f.write_str(s),
        }
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<FixedDecimal> for Value {
    fn from(value: FixedDecimal) -> Self {
        Self::Decimal(value)
    }
}

impl From<CivilDate> for Value {
    fn from(value: CivilDate) -> Self {
        Self::Date(value)
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::Str(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Str(value.to_owned())
    }
}
