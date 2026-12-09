//! Error type of the legacy import pipeline.

// Rust guideline compliant 2026-10-09

use thiserror::Error;

/// Error returned when a legacy stream cannot produce a label at all.
///
/// Commands outside the support matrix are not errors: they are skipped and reported.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum MigrateError {
    /// The stream declares no label size and draws nothing a size could be inferred from.
    #[error("legacy stream declares no label size and draws no supported element")]
    EmptyLabel,
    /// A label dimension is outside the range a thermal label can have.
    #[error("label size {width_dots} x {height_dots} dots is outside 1..={max_dots} dots")]
    LabelSizeOutOfRange {
        /// Label width in dots.
        width_dots: i64,
        /// Label height in dots.
        height_dots: i64,
        /// Largest accepted dimension in dots.
        max_dots: i64,
    },
    /// The label covers more dots than a raster may hold.
    #[error("label size {width_dots} x {height_dots} dots covers more than {max_area_dots} dots")]
    RasterAreaOutOfRange {
        /// Label width in dots.
        width_dots: i64,
        /// Label height in dots.
        height_dots: i64,
        /// Largest accepted label area in dots.
        max_area_dots: i64,
    },
    /// The reference raster could not be allocated or drawn.
    #[error("reference raster could not be drawn: {reason}")]
    Raster {
        /// Underlying renderer message.
        reason: String,
    },
    /// A dot coordinate could not be converted to micrometers without overflow.
    #[error("coordinate overflow while converting dots to micrometers")]
    CoordinateOverflow,
    /// Strict mode met a command outside the support matrix.
    #[error("unknown command {name} at byte {offset}, line {line} (strict mode)")]
    UnknownCommand {
        /// Command name with its prefix, such as `^XX`.
        name: String,
        /// Byte offset of the command in the source.
        offset: usize,
        /// One-based source line of the command.
        line: u32,
    },
    /// The imported document could not be rendered for the equivalence verdict.
    #[error("imported document could not be rendered: {reason}")]
    IrRender {
        /// Underlying renderer message.
        reason: String,
    },
}
