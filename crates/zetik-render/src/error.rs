//! Error types for thermal quantification and rasterization in `zetik-render`.

// Rust guideline compliant 2026-10-09

use thiserror::Error;

/// Error returned by thermal layout quantification or 1-bit rasterization.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum RenderError {
    /// Canvas dimensions or inter-label gap are outside valid bounds.
    #[error("invalid canvas dimensions: {reason}")]
    InvalidCanvasDimensions {
        /// Human-readable explanation of the invalid canvas dimension.
        reason: String,
    },

    /// Layer geometry parameter is negative, zero where positive is required, or invalid.
    #[error("invalid geometry in layer `{layer_id}`: {reason}")]
    InvalidGeometry {
        /// Identifier of the offending layer (or `"canvas"`).
        layer_id: String,
        /// Human-readable explanation of the geometric violation.
        reason: String,
    },

    /// Signed 64-bit integer arithmetic overflowed during nanometer quantization.
    #[error("integer arithmetic overflow during nanometer dot-snapping")]
    ArithmeticOverflow,

    /// Bitmap dimensions are zero or exceed the maximum addressable dot buffer size.
    #[error("invalid bitmap dimensions ({width_dots}x{height_dots}): {reason}")]
    InvalidBitmapDimensions {
        /// Requested bitmap width in thermal dots.
        width_dots: u32,
        /// Requested bitmap height in thermal dots.
        height_dots: u32,
        /// Human-readable explanation of why the dimensions were rejected.
        reason: String,
    },

    /// Expression parsing or evaluation failed for a computed field or layer expression.
    #[error("expression evaluation failed in `{context}`: {message}")]
    ExpressionEvaluation {
        /// Name of the computed variable or layer identifier.
        context: String,
        /// Diagnostic message produced by `zetik-expr`.
        message: String,
    },

    /// Computed expressions contain an unresolvable dependency cycle.
    #[error("cyclic dependency among computed expressions: {variables}")]
    ComputedCycle {
        /// Comma-separated list of computed variable names involved in the cycle.
        variables: String,
    },

    /// Requested asset reference could not be resolved or decoded.
    #[error("asset resolution failed for `{asset_ref}`: {reason}")]
    AssetResolution {
        /// Referenced asset identifier.
        asset_ref: String,
        /// Human-readable failure reason.
        reason: String,
    },

    /// Requested font family is not one of the four embedded fonts.
    #[error("unknown font family `{font_family}` in layer `{layer_id}`")]
    UnknownFontFamily {
        /// Identifier of the offending layer.
        layer_id: String,
        /// Requested logical font family name.
        font_family: String,
    },

    /// Text still overflows its bounding box at the effective minimum font size floor.
    #[error(
        "text overflow at floor ({floor_um} um) in layer `{layer_id}`: requires {required_height_dots} dots, available {available_height_dots} dots"
    )]
    TextOverflowAtFloor {
        /// Identifier of the overflowing text layer.
        layer_id: String,
        /// Effective minimum font size floor in micrometers (`µm`).
        floor_um: i64,
        /// Required vertical layout height in thermal dots at `floor_um`.
        required_height_dots: i64,
        /// Available vertical box height in thermal dots.
        available_height_dots: i64,
    },

    /// Dynamic table `source_var` data is missing or malformed.
    #[error("invalid table data for `{source_var}` in layer `{layer_id}`: {reason}")]
    InvalidTableData {
        /// Identifier of the offending table layer.
        layer_id: String,
        /// Name of the table data variable.
        source_var: String,
        /// Human-readable reason why the table data could not be parsed.
        reason: String,
    },

    /// Layer type is not yet supported by the active pipeline stage.
    #[error("unsupported layer `{layer_id}` of type `{layer_type}`")]
    UnsupportedLayer {
        /// Identifier of the unsupported layer.
        layer_id: String,
        /// Snake-case IR layer type name.
        layer_type: &'static str,
    },
}
