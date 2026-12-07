//! Structured error types returned by `zetik-wasm` native and browser entrypoints.

// Rust guideline compliant 2026-10-09

use thiserror::Error;
use zetik_backends::BackendError;
use zetik_render::RenderError;

/// Error returned by `zetik-wasm` preview, compilation, and auditing entrypoints.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum WasmError {
    /// Input `LabelDocument` JSON could not be parsed.
    #[error("invalid label document JSON: {reason}")]
    InvalidDocumentJson {
        /// Human-readable JSON or schema parse failure.
        reason: String,
    },

    /// Input runtime data JSON could not be parsed into an evaluation context.
    #[error("invalid runtime data JSON: {reason}")]
    InvalidDataJson {
        /// Human-readable parse or type conversion failure.
        reason: String,
    },

    /// Input options JSON could not be parsed or contained an unsupported value.
    #[error("invalid options JSON: {reason}")]
    InvalidOptionsJson {
        /// Human-readable options validation failure.
        reason: String,
    },

    /// Requested preview page index exceeded the total page count.
    #[error("page_index {requested} is out of range for total page_count {page_count}")]
    InvalidPageIndex {
        /// Zero-based page index requested by the caller.
        requested: u32,
        /// Total number of paginated pages generated for the label.
        page_count: u32,
    },

    /// Thermal quantification or 1-bit rasterization failed.
    #[error("render error: {0}")]
    Render(#[from] RenderError),

    /// Native printer backend transpilation failed.
    #[error("backend error: {0}")]
    Backend(#[from] BackendError),

    /// Output JSON serialization failed.
    #[error("serialization error: {reason}")]
    Serialization {
        /// Human-readable serialization error message.
        reason: String,
    },
}
