//! Synchronous raster asset resolution and pure-Rust PNG decoding.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::fmt;
use std::io::Cursor;

use png::{ColorType, Decoder, Limits, Transformations};

use crate::bitmap::{Bitmap1Bit, MAX_BITMAP_DOTS};
use crate::error::RenderError;

/// Maximum decoded PNG buffer size in bytes (`64 MiB`) to prevent decompression bombs.
const MAX_PNG_DECODE_BYTES: usize = 64 * 1024 * 1024;

/// Integer BT.601 luminance weight for the red channel (`0.299 * 1000`).
const LUMA_RED_WEIGHT: i64 = 299;

/// Integer BT.601 luminance weight for the green channel (`0.587 * 1000`).
const LUMA_GREEN_WEIGHT: i64 = 587;

/// Integer BT.601 luminance weight for the blue channel (`0.114 * 1000`).
const LUMA_BLUE_WEIGHT: i64 = 114;

/// Sum of the integer BT.601 luminance channel weights (`1000`).
const LUMA_WEIGHT_SUM: i64 = 1_000;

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

impl AssetResolver for BTreeMap<String, ResolvedAsset> {
    fn resolve(&self, asset_ref: &str) -> Result<Option<ResolvedAsset>, RenderError> {
        Ok(self.get(asset_ref).cloned())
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

/// Normalized 8-bit grayscale raster buffer ready for integer resizing and 1-bit dithering.
///
/// Pixel values follow standard luminance polarity where `0` is pure black (heated thermal dot)
/// and `255` is pure white (unheated thermal media).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrayImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl GrayImage {
    /// Constructs a validated 8-bit grayscale image from raw row-major `pixels`.
    ///
    /// # Errors
    /// Returns [`RenderError::AssetResolution`] if dimensions are zero, exceed
    /// [`MAX_BITMAP_DOTS`], or do not match `pixels.len()`.
    pub fn new(
        asset_ref: &str,
        width: u32,
        height: u32,
        pixels: Vec<u8>,
    ) -> Result<Self, RenderError> {
        let expected_len = validated_pixel_count(asset_ref, width, height)?;
        if pixels.len() != expected_len {
            return Err(RenderError::AssetResolution {
                asset_ref: asset_ref.to_owned(),
                reason: format!(
                    "grayscale buffer length {} does not match {width}x{height} ({expected_len})",
                    pixels.len()
                ),
            });
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Converts an RGBA8888 buffer to 8-bit grayscale composited over white thermal media.
    ///
    /// Uses pure integer alpha blending and BT.601 luminance weights with zero floats.
    ///
    /// # Errors
    /// Returns [`RenderError::AssetResolution`] if dimensions are invalid or buffer length
    /// does not equal `width * height * 4`.
    pub fn from_rgba(
        asset_ref: &str,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<Self, RenderError> {
        let pixel_count = validated_pixel_count(asset_ref, width, height)?;
        let expected_bytes =
            pixel_count
                .checked_mul(4)
                .ok_or_else(|| RenderError::AssetResolution {
                    asset_ref: asset_ref.to_owned(),
                    reason: "RGBA byte length overflow".to_owned(),
                })?;
        if rgba.len() != expected_bytes {
            return Err(RenderError::AssetResolution {
                asset_ref: asset_ref.to_owned(),
                reason: format!(
                    "RGBA buffer length {} does not match {width}x{height}x4 ({expected_bytes})",
                    rgba.len()
                ),
            });
        }

        let mut pixels = Vec::with_capacity(pixel_count);
        for &[r, g, b, a] in rgba.as_chunks::<4>().0 {
            pixels.push(rgba_to_luma_over_white(r, g, b, a));
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Decodes raw PNG bytes in pure Rust into a normalized 8-bit [`GrayImage`].
    ///
    /// Expands indexed palettes, 1/2/4-bit depths, and `tRNS` chunks, strips 16-bit
    /// channels to 8-bit, and composites alpha channels over white thermal media.
    ///
    /// # Errors
    /// Returns [`RenderError::AssetResolution`] if the PNG header or stream is malformed,
    /// exceeds memory limits, or uses an unsupported color format.
    pub fn from_png(asset_ref: &str, png_bytes: &[u8]) -> Result<Self, RenderError> {
        let limits = Limits {
            bytes: MAX_PNG_DECODE_BYTES,
        };
        let mut decoder = Decoder::new_with_limits(Cursor::new(png_bytes), limits);
        decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);

        let mut reader = decoder
            .read_info()
            .map_err(|err| RenderError::AssetResolution {
                asset_ref: asset_ref.to_owned(),
                reason: format!("PNG header decode error: {err}"),
            })?;

        let info = reader.info();
        let width = info.width;
        let height = info.height;
        let pixel_count = validated_pixel_count(asset_ref, width, height)?;

        let buf_size = reader
            .output_buffer_size()
            .ok_or_else(|| RenderError::AssetResolution {
                asset_ref: asset_ref.to_owned(),
                reason: "PNG output buffer size overflow".to_owned(),
            })?;
        if buf_size > MAX_PNG_DECODE_BYTES {
            return Err(RenderError::AssetResolution {
                asset_ref: asset_ref.to_owned(),
                reason: format!(
                    "decoded PNG buffer ({buf_size} bytes) exceeds limit ({MAX_PNG_DECODE_BYTES} bytes)"
                ),
            });
        }

        let mut raw = vec![0u8; buf_size];
        let output_info =
            reader
                .next_frame(&mut raw)
                .map_err(|err| RenderError::AssetResolution {
                    asset_ref: asset_ref.to_owned(),
                    reason: format!("PNG frame decode error: {err}"),
                })?;
        let frame = &raw[..output_info.buffer_size()];

        let pixels = match output_info.color_type {
            ColorType::Grayscale => {
                if frame.len() != pixel_count {
                    return Err(RenderError::AssetResolution {
                        asset_ref: asset_ref.to_owned(),
                        reason: "decoded PNG grayscale frame length mismatch".to_owned(),
                    });
                }
                frame.to_vec()
            }
            ColorType::GrayscaleAlpha => {
                let mut out = Vec::with_capacity(pixel_count);
                for &[luma, alpha] in frame.as_chunks::<2>().0 {
                    out.push(blend_channel_over_white(luma, alpha));
                }
                out
            }
            ColorType::Rgb => {
                let mut out = Vec::with_capacity(pixel_count);
                for &[r, g, b] in frame.as_chunks::<3>().0 {
                    out.push(rgb_to_luma(r, g, b));
                }
                out
            }
            ColorType::Rgba => {
                let mut out = Vec::with_capacity(pixel_count);
                for &[r, g, b, a] in frame.as_chunks::<4>().0 {
                    out.push(rgba_to_luma_over_white(r, g, b, a));
                }
                out
            }
            ColorType::Indexed => {
                return Err(RenderError::AssetResolution {
                    asset_ref: asset_ref.to_owned(),
                    reason: "unexpected unexpanded indexed PNG color type".to_owned(),
                });
            }
        };

        Self::new(asset_ref, output_info.width, output_info.height, pixels)
    }

    /// Converts a 1-bit [`Bitmap1Bit`] into an 8-bit [`GrayImage`] (`0 = black`, `255 = white`).
    #[must_use]
    pub fn from_bitmap_1bit(bitmap: &Bitmap1Bit) -> Self {
        let w = bitmap.width_dots();
        let h = bitmap.height_dots();
        let cap = usize::try_from(w)
            .unwrap_or(0)
            .saturating_mul(usize::try_from(h).unwrap_or(0));
        let mut pixels = Vec::with_capacity(cap);
        for y in 0..i64::from(h) {
            for x in 0..i64::from(w) {
                pixels.push(if bitmap.get_dot(x, y) { 0 } else { 255 });
            }
        }
        Self {
            width: w,
            height: h,
            pixels,
        }
    }

    /// Normalizes any [`ResolvedAsset`] into an 8-bit [`GrayImage`].
    ///
    /// # Errors
    /// Returns [`RenderError::AssetResolution`] if the asset buffer is invalid or PNG decoding fails.
    pub fn from_resolved_asset(
        asset_ref: &str,
        asset: &ResolvedAsset,
    ) -> Result<Self, RenderError> {
        match asset {
            ResolvedAsset::Grayscale {
                width,
                height,
                pixels,
            } => Self::new(asset_ref, *width, *height, pixels.clone()),
            ResolvedAsset::Rgba {
                width,
                height,
                pixels,
            } => Self::from_rgba(asset_ref, *width, *height, pixels),
            ResolvedAsset::Png(bytes) => Self::from_png(asset_ref, bytes),
            ResolvedAsset::Bitmap1Bit(bitmap) => Ok(Self::from_bitmap_1bit(bitmap)),
        }
    }

    /// Returns the image width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Returns the image height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Returns the row-major 8-bit grayscale pixel slice (`0 = black`, `255 = white`).
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

fn validated_pixel_count(asset_ref: &str, width: u32, height: u32) -> Result<usize, RenderError> {
    if width == 0 || height == 0 {
        return Err(RenderError::AssetResolution {
            asset_ref: asset_ref.to_owned(),
            reason: format!("image dimensions ({width}x{height}) must be greater than zero"),
        });
    }
    let total = u64::from(width).saturating_mul(u64::from(height));
    if total > MAX_BITMAP_DOTS {
        return Err(RenderError::AssetResolution {
            asset_ref: asset_ref.to_owned(),
            reason: format!("image pixel count {total} exceeds maximum {MAX_BITMAP_DOTS}"),
        });
    }
    usize::try_from(total).map_err(|_| RenderError::AssetResolution {
        asset_ref: asset_ref.to_owned(),
        reason: "image pixel count overflows usize".to_owned(),
    })
}

#[inline]
fn blend_channel_over_white(channel: u8, alpha: u8) -> u8 {
    let c = i64::from(channel);
    let a = i64::from(alpha);
    // Exact integer alpha composite over white (255) with half-up rounding.
    let blended = (c * a + 255 * (255 - a) + 127) / 255;
    u8::try_from(blended.clamp(0, 255)).unwrap_or(255)
}

#[inline]
fn rgb_to_luma(r: u8, g: u8, b: u8) -> u8 {
    let luma = (LUMA_RED_WEIGHT * i64::from(r)
        + LUMA_GREEN_WEIGHT * i64::from(g)
        + LUMA_BLUE_WEIGHT * i64::from(b)
        + LUMA_WEIGHT_SUM / 2)
        / LUMA_WEIGHT_SUM;
    u8::try_from(luma.clamp(0, 255)).unwrap_or(255)
}

#[inline]
fn rgba_to_luma_over_white(r: u8, g: u8, b: u8, a: u8) -> u8 {
    if a == 255 {
        return rgb_to_luma(r, g, b);
    }
    if a == 0 {
        return 255;
    }
    let cr = blend_channel_over_white(r, a);
    let cg = blend_channel_over_white(g, a);
    let cb = blend_channel_over_white(b, a);
    rgb_to_luma(cr, cg, cb)
}
