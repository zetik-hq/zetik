//! Error types for Zetik intermediate representation operations.

// Rust guideline compliant 2026-10-09

use thiserror::Error;

/// Errors returned by `zetik-ir` parsing, serialization, and identifier validation.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum IrError {
    /// A document UUID string failed canonical RFC 4122/9562 syntax validation.
    #[error("invalid document UUID: {input:?}")]
    InvalidDocumentId {
        /// The rejected input string.
        input: String,
    },

    /// A `SHA-512` commit digest string failed 128-character hexadecimal validation.
    #[error("invalid SHA-512 commit_id: {input:?}")]
    InvalidCommitId {
        /// The rejected input string.
        input: String,
    },

    /// A Master Fragment reference failed `<fragment_id>@<commit_id>` validation.
    #[error("invalid fragment reference (expected <fragment_id>@<commit_id>): {input:?}")]
    InvalidFragmentRef {
        /// The rejected input string.
        input: String,
    },

    /// A document declared an `ir_version` other than `"1.0"`.
    #[error("unsupported ir_version {version:?}; expected \"1.0\"")]
    UnsupportedIrVersion {
        /// The unsupported version string encountered in the document.
        version: String,
    },

    /// JSON deserialization failed due to syntax, type, or unknown-field violations.
    #[error("failed to deserialize IR JSON: {message}")]
    JsonDeserialization {
        /// Human-readable description of the deserialization failure.
        message: String,
    },

    /// Canonical JSON serialization failed unexpectedly.
    #[error("failed to serialize canonical IR JSON: {message}")]
    JsonSerialization {
        /// Human-readable description of the serialization failure.
        message: String,
    },
}
