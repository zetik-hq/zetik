//! Synchronous raster asset resolution seam for `MonochromeGraphic` layers.

// Rust guideline compliant 2026-10-09

use std::fmt;

use crate::bitmap::Bitmap1Bit;
use crate::error::RenderError;

/// Decoded or encoded raster asset returned by an [`AssetResolver`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResolvedAsset {
    /// Raw 8-bit grayscale buffer (1 byte per pixel, `0 = black`, `255 = white`).
    Grayscale {
        /// Image width in pixels.
        width: u32,
        /// Image height in pixels.
        height: u32,
        /// Row-major 8-bit luminance bytes (`width * height`).
        pixels: Vec<u8>,
    },
    /// Raw 8-bit RGBA buffer (4 bytes per pixel, row-major).
    Rgba {
        /// Image width in pixels.
        width: u32,
        /// Image height in pixels.
        height: u32,
        /// Row-major RGBA8888 pixel bytes (`width * height * 4`).
        pixels: Vec<u8>,
    },
    /// Raw PNG file bytes to be decoded in pure Rust.
    Png(Vec<u8>),
    /// Pre-quantized 1-bit monochrome thermal bitmap.
    Bitmap1Bit(Bitmap1Bit),
}

/// Synchronous resolver mapping `MonochromeGraphicLayer.asset_ref` identifiers to raster assets.
///
/// Mirrors [`zetik_ir::FragmentResolver`] so `zetik-render` stays completely free of
/// filesystem or network I/O across native and `wasm32` targets.
pub trait AssetResolver: fmt::Debug {
    /// Resolves `asset_ref` into a [`ResolvedAsset`], or `Ok(None)` if not found.
    ///
    /// # Errors
    /// Returns [`RenderError::AssetResolution`] if the backing store encounters an error.
    fn resolve(&self, asset_ref: &str) -> Result<Option<ResolvedAsset>, RenderError>;
}

impl<T: AssetResolver + ?Sized> AssetResolver for &T {
    fn resolve(&self, asset_ref: &str) -> Result<Option<ResolvedAsset>, RenderError> {
        (**self).resolve(asset_ref)
    }
}

/// Default no-op [`AssetResolver`] that resolves no external assets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EmptyAssetResolver;

impl AssetResolver for EmptyAssetResolver {
    fn resolve(&self, _asset_ref: &str) -> Result<Option<ResolvedAsset>, RenderError> {
        Ok(None)
    }
}
