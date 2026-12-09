//! Error types for Zetik intermediate representation operations.

// Rust guideline compliant 2026-10-09

use thiserror::Error;

use crate::id::FragmentRef;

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

    /// A document declared an `ir_version` other than `"1.0"` or `"1.1"`.
    #[error("unsupported ir_version {version:?}; expected \"1.0\" or \"1.1\"")]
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

    /// A referenced Master Fragment could not be found by the resolver.
    #[error("master fragment not found: {fragment}")]
    FragmentNotFound {
        /// The missing pinned Master Fragment reference.
        fragment: FragmentRef,
    },

    /// A direct or indirect Master Fragment inclusion cycle was detected.
    #[error("master fragment inclusion cycle detected: {}", format_cycle(cycle))]
    FragmentCycleDetected {
        /// Ordered fragment references forming the cycle, ending with the repeated entry.
        cycle: Vec<FragmentRef>,
    },

    /// Master Fragment nesting depth exceeded the hard limit.
    #[error("master fragment nesting depth exceeded maximum of {max_depth} at {fragment}")]
    FragmentMaxDepthExceeded {
        /// The maximum permitted nesting depth.
        max_depth: usize,
        /// The fragment inclusion that exceeded the depth limit.
        fragment: FragmentRef,
    },

    /// Integer micrometer coordinate addition overflowed `i64` during fragment resolution.
    #[error("integer micrometer coordinate overflow while resolving layer {layer_id:?}")]
    CoordinateOverflow {
        /// Deterministic resolved layer identifier or fragment path where overflow occurred.
        layer_id: String,
    },

    /// A Master Fragment inclusion alias was empty or contained `/` or whitespace.
    #[error("invalid fragment alias {alias:?}: must be non-empty without '/' or whitespace")]
    InvalidFragmentAlias {
        /// The rejected inclusion alias string.
        alias: String,
    },

    /// Two layers in the resolved document share the same `layer_id`.
    #[error("duplicate resolved layer_id {layer_id:?}")]
    DuplicateLayerId {
        /// The colliding resolved layer identifier.
        layer_id: String,
    },

    /// A shared variable declared by a fragment conflicts with an existing declaration.
    #[error("variable {name:?} has conflicting type or constraints across fragments")]
    VariableConflict {
        /// The conflicting variable name.
        name: String,
    },

    /// A computed expression declared by a fragment conflicts with an existing expression.
    #[error("computed expression {name:?} conflicts across fragments")]
    ComputedConflict {
        /// The conflicting computed variable name.
        name: String,
    },

    /// A fragment inclusion bound a variable name not declared by the target fragment.
    #[error("fragment inclusion {alias:?} binds undeclared variable {variable:?}")]
    UnknownFragmentBinding {
        /// The local alias of the offending fragment inclusion.
        alias: String,
        /// The undeclared variable name supplied in `bindings`.
        variable: String,
    },
}

fn format_cycle(cycle: &[FragmentRef]) -> String {
    cycle
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" -> ")
}
