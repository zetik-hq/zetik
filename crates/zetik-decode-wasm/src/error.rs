//! Rejections of an image that the decoder refuses to read.

// Rust guideline compliant 2026-10-09

use crate::MAX_DIMENSION_PX;

/// Reason why an image was refused before decoding.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DecodeError {
    /// The width or the height is zero.
    #[error("the image has no pixels")]
    EmptyImage,
    /// One side is longer than [`MAX_DIMENSION_PX`].
    #[error("the image is {width}x{height} pixels; the limit is {MAX_DIMENSION_PX} per side")]
    DimensionOverLimit {
        /// Submitted width in pixels.
        width: u32,
        /// Submitted height in pixels.
        height: u32,
    },
    /// The pixel buffer is longer than the largest accepted image.
    #[error("the pixel buffer holds {actual} bytes; the limit is {limit}")]
    ByteLengthOverLimit {
        /// Submitted length in bytes.
        actual: usize,
        /// Largest accepted length in bytes for this pixel format.
        limit: usize,
    },
    /// The pixel buffer does not hold exactly one image of the given dimensions.
    #[error("the pixel buffer holds {actual} bytes; the dimensions need {expected}")]
    ByteLengthMismatch {
        /// Submitted length in bytes.
        actual: usize,
        /// Length in bytes that the dimensions need.
        expected: usize,
    },
}
