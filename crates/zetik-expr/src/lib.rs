//! Sandboxed deterministic date and EU INCO allergen expression engine for Zetik.
//!
//! `zetik-expr` is a pure leaf crate with zero dependencies on `zetik-ir`,
//! `zetik-crypto`, OS clocks, filesystems, or networks. Numeric operations are
//! strictly float-free and bounded by explicit AST depth and evaluation fuel limits.
//!
//! # Examples
//!
//! ```
//! use zetik_expr::{EvalContext, Expression, FixedDecimal, Value};
//!
//! let expr = Expression::parse("round(price * qty, 2, \"half_up\")").expect("valid DSL");
//! let ctx = EvalContext::new()
//!     .with_var("price", FixedDecimal::parse("3.335").expect("valid decimal"))
//!     .with_var("qty", 3_i64);
//! assert_eq!(
//!     expr.eval(&ctx).expect("evaluation succeeds"),
//!     Value::Decimal(FixedDecimal::parse("10.01").expect("valid decimal")),
//! );
//! ```

// Rust guideline compliant 2026-10-09

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

mod allergen;
mod allergen_lexicon;
mod ast;
mod context;
mod date;
mod decimal;
mod error;
mod eval;
mod holiday;
mod parser;
mod value;

#[doc(inline)]
pub use allergen::{
    AllergenFamily, AllergenLanguage, SpanStyle, StyledSpan, format_eu_inco_allergens,
};
#[doc(inline)]
pub use ast::{DEFAULT_MAX_DEPTH, Expression};
#[doc(inline)]
pub use context::{AntiCounterfeitTagProvider, DEFAULT_MAX_FUEL, EvalContext};
#[doc(inline)]
pub use date::{CivilDate, DateUnit, MAX_YEAR, MIN_YEAR, Weekday, days_in_month, is_leap_year};
#[doc(inline)]
pub use decimal::{FixedDecimal, MAX_DECIMAL_SCALE, RoundingMode};
#[doc(inline)]
pub use error::ExprError;
#[doc(inline)]
pub use holiday::{CountryCode, HolidayCalendar, HolidayOverrides, RollDirection, easter_sunday};
#[doc(inline)]
pub use value::Value;
