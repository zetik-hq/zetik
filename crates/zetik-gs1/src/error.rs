//! Error types returned by `zetik-gs1` validation and parsing operations.

// Rust guideline compliant 2026-10-09

use crate::charset::AiCharset;
use crate::relations::RelationDiagnostic;

/// Errors returned by `zetik-gs1` dictionary, field, and normative validators.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Gs1Error {
    /// Application Identifier is not defined in the GS1 General Specifications.
    #[error("unknown GS1 Application Identifier `{ai}`")]
    UnknownAi {
        /// Unrecognized Application Identifier code.
        ai: String,
    },

    /// Element value length falls outside the AI's permitted bounds.
    #[error("invalid length for AI `{ai}`: expected {min}..={max} characters, got {actual}")]
    InvalidLength {
        /// Application Identifier code.
        ai: String,
        /// Minimum permitted character length.
        min: usize,
        /// Maximum permitted character length.
        max: usize,
        /// Actual character length supplied.
        actual: usize,
    },

    /// Element value contains a character forbidden by the AI's GS1 character set.
    #[error(
        "invalid character `{character}` at position {position} for AI `{ai}` (expected {charset})"
    )]
    InvalidCharacter {
        /// Application Identifier code.
        ai: String,
        /// Offending character.
        character: char,
        /// Zero-based character index in the value.
        position: usize,
        /// Required GS1 character set.
        charset: AiCharset,
    },

    /// Modulo-10 check digit did not match the computed GS1 check digit.
    #[error("invalid Modulo-10 check digit for AI `{ai}`: expected {expected}, got {actual}")]
    InvalidCheckDigit {
        /// Application Identifier or identifier type label (e.g., `"01"`, `"GTIN"`, `"SSCC"`).
        ai: String,
        /// Expected Modulo-10 check digit (`0`–`9`).
        expected: u8,
        /// Actual trailing check digit (`0`–`9`).
        actual: u8,
    },

    /// Standalone Modulo-10 check-digit input was empty, non-numeric, or wrong length.
    #[error("invalid Modulo-10 input `{value}`: {reason}")]
    InvalidCheckDigitInput {
        /// Offending input string.
        value: String,
        /// Human-readable reason the input is invalid.
        reason: String,
    },

    /// Date or date-time value failed GS1 `YYMMDD` calendar or window validation.
    #[error("invalid GS1 date `{value}`: {reason}")]
    InvalidDate {
        /// Offending date or date-time string.
        value: String,
        /// Human-readable calendar or syntax failure reason.
        reason: String,
    },

    /// Implicit-decimal AI or numeric value could not be parsed cleanly.
    #[error("invalid implicit decimal for AI `{ai}` value `{value}`: {reason}")]
    InvalidDecimal {
        /// Application Identifier code.
        ai: String,
        /// Offending value string.
        value: String,
        /// Human-readable reason the implicit decimal is invalid.
        reason: String,
    },

    /// Composite AI sub-component violated its normative format.
    #[error("invalid component for AI `{ai}`: {reason}")]
    InvalidComponent {
        /// Application Identifier code.
        ai: String,
        /// Human-readable description of the component violation.
        reason: String,
    },

    /// Element string builder or optimizer was invoked with zero GS1 elements.
    #[error("GS1 element string must contain at least one Application Identifier")]
    EmptyElementString,

    /// Same Application Identifier appeared more than once in the same element string.
    #[error("duplicate GS1 Application Identifier `{ai}` in element string")]
    DuplicateAi {
        /// Duplicated Application Identifier code.
        ai: String,
    },

    /// Element combination violated a GS1 Section 4.14 inter-AI relational rule.
    #[error("inter-AI relational violation: {diagnostic}")]
    RelationViolation {
        /// Structured diagnostic detailing the relational violation.
        diagnostic: RelationDiagnostic,
    },

    /// AI `91` authentication tag input or Base32 Crockford syntax was invalid.
    #[error("invalid AI 91 authentication tag: {reason}")]
    InvalidAuthTag {
        /// Human-readable reason the authentication tag or signing input is invalid.
        reason: String,
    },

    /// Constant-time `KMAC256` verification of an AI `91` authentication tag failed.
    #[error("AI 91 authentication tag verification failed")]
    AuthTagVerificationFailed,

    /// EPC binary encoding input, hex string, or decoded EPC bank was invalid.
    #[error("invalid EPC: {reason}")]
    InvalidEpc {
        /// Human-readable reason the EPC input or bank content is invalid.
        reason: String,
    },

    /// SGTIN-96 serial number violated the TDS 2.3 numeric serial rules.
    #[error("invalid SGTIN-96 serial `{serial}`: {violation}")]
    InvalidSgtinSerial {
        /// Offending serial string.
        serial: String,
        /// Rule the serial broke.
        violation: SgtinSerialViolation,
    },

    /// NFC NDEF URI record bytes were malformed or could not be encoded.
    #[error("invalid NDEF URI record: {reason}")]
    InvalidNdef {
        /// Human-readable reason the NDEF record is invalid.
        reason: String,
    },
}

/// Rule an SGTIN-96 serial number broke.
///
/// TDS 2.3 restricts the 38-bit SGTIN-96 serial to a decimal integer
/// without leading zeros, so it can be decoded back to the same string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum SgtinSerialViolation {
    /// Serial is empty or holds a character other than an ASCII digit.
    #[error("serial must contain only ASCII digits")]
    NonNumeric,
    /// Serial has more than one digit and starts with `0`.
    #[error("serial must not start with a leading zero")]
    LeadingZero,
    /// Serial exceeds 2^38 - 1 (274877906943).
    #[error("serial exceeds 274877906943 (2^38 - 1)")]
    TooLarge,
}
