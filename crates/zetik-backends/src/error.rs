//! Error types emitted by `zetik-backends` printer transpilers.

// Rust guideline compliant 2026-10-09

use thiserror::Error;
use zetik_render::RenderError;

use crate::config::BackendTarget;

/// Error returned when compiling quantized labels to a target printer stream.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum BackendError {
    /// No quantized labels were provided to `compile()`.
    #[error("cannot compile an empty label batch")]
    EmptyLabelBatch,

    /// One or more [`PrintJobConfig`](crate::PrintJobConfig) parameters are out of range.
    #[error("invalid print job configuration: {reason}")]
    InvalidJobConfig {
        /// Human-readable description of the invalid parameter.
        reason: String,
    },

    /// Requested backend target is not yet implemented.
    #[error("backend target '{target:?}' is not implemented")]
    UnsupportedBackend {
        /// Target printer language that was requested.
        target: BackendTarget,
    },

    /// The target printer language cannot honor a requested job feature.
    ///
    /// Raised instead of silently dropping the feature, for example when RFID
    /// read-after-write verification is requested on a TSPL2, SBPL or DPL printer.
    #[error("backend target '{target:?}' does not support {feature}")]
    UnsupportedFeature {
        /// Target printer language that was requested.
        target: BackendTarget,
        /// Short description of the unsupported feature.
        feature: &'static str,
    },

    /// Underlying `zetik-render` rasterization or dot conversion failed.
    #[error("render failure during backend compilation: {0}")]
    Render(#[from] RenderError),

    /// A quantized layer cannot be represented by the selected backend.
    #[error("backend '{backend}' cannot encode layer '{layer_id}': {reason}")]
    UnsupportedLayer {
        /// Name of the target backend.
        backend: &'static str,
        /// Source IR `layer_id`.
        layer_id: String,
        /// Human-readable explanation.
        reason: String,
    },

    /// Compressed graphic payload could not be decoded or validated.
    #[error("invalid compressed graphic data: {reason}")]
    InvalidGraphicData {
        /// Human-readable explanation.
        reason: String,
    },

    /// General serialization or encoding failure inside a backend transpiler.
    #[error("encoding error in backend '{backend}': {reason}")]
    Encoding {
        /// Name of the target backend.
        backend: &'static str,
        /// Human-readable explanation.
        reason: String,
    },
}
