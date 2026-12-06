//! Error types returned by `zetik-expr` parsing and evaluation.

// Rust guideline compliant 2026-10-09

/// Errors returned by `zetik-expr` parsing, formatting, and evaluation operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ExprError {
    /// Expression source contained a syntax error.
    #[error("parse error at byte {position}: {message}")]
    ParseError {
        /// Human-readable description of the syntax error.
        message: String,
        /// Zero-based byte offset in the input string.
        position: usize,
    },

    /// Expression nesting exceeded the configured AST depth limit.
    #[error("expression nesting depth exceeded maximum of {max_depth}")]
    MaxDepthExceeded {
        /// Maximum permitted AST nesting depth.
        max_depth: usize,
    },

    /// Expression evaluation exceeded its deterministic fuel budget.
    #[error("expression evaluation exhausted fuel budget of {max_fuel}")]
    FuelExhausted {
        /// Maximum permitted evaluation steps.
        max_fuel: u64,
    },

    /// Expression referenced a variable absent from the evaluation context.
    #[error("unknown variable `{name}`")]
    UnknownVariable {
        /// Missing variable identifier.
        name: String,
    },

    /// Expression called an unrecognized function name.
    #[error("unknown function `{name}`")]
    UnknownFunction {
        /// Unrecognized function identifier.
        name: String,
    },

    /// Function call received the wrong number of arguments.
    #[error("function `{function}` expects {expected} argument(s), got {actual}")]
    InvalidArgumentCount {
        /// Function identifier.
        function: String,
        /// Expected argument count description.
        expected: String,
        /// Actual number of arguments supplied.
        actual: usize,
    },

    /// Expression operand or argument did not match the expected type.
    #[error("type mismatch: expected {expected}, got {actual}")]
    TypeMismatch {
        /// Expected value type name.
        expected: String,
        /// Actual value type name encountered.
        actual: String,
    },

    /// Decimal literal or scale was syntactically or numerically invalid.
    #[error("invalid fixed decimal: {input}")]
    InvalidDecimal {
        /// Invalid input representation or scale description.
        input: String,
    },

    /// Civil date was malformed or outside valid proleptic Gregorian bounds.
    #[error("invalid civil date: {input}")]
    InvalidDate {
        /// Invalid date string or component description.
        input: String,
    },

    /// Checked integer or fixed-decimal arithmetic overflowed.
    #[error("arithmetic overflow")]
    ArithmeticOverflow,

    /// Expression attempted to divide by zero.
    #[error("division by zero")]
    DivisionByZero,

    /// Expression invoked `kmac_tag(...)` without a configured tag provider.
    #[error("kmac_tag requires an AntiCounterfeitTagProvider on EvalContext")]
    MissingTagProvider,

    /// Configured `AntiCounterfeitTagProvider` returned an error.
    #[error("anti-counterfeit tag provider failed: {message}")]
    TagProviderFailed {
        /// Provider failure detail.
        message: String,
    },

    /// Function received an argument value outside its valid domain.
    #[error("invalid argument for `{function}`: {message}")]
    InvalidArgument {
        /// Function identifier.
        function: String,
        /// Explanation of the domain violation.
        message: String,
    },
}
