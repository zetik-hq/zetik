//! Deterministic pure-integer resizing and 1-bit monochrome dithering algorithms.

// Rust guideline compliant 2026-10-09

use zetik_ir::{DitherMode, Orientation};

use crate::asset::{GrayImage, ResolvedAsset};
use crate::bitmap::{Bitmap1Bit, MAX_BITMAP_DOTS};
use crate::error::RenderError;

/// Fixed-point fractional scale (`2^16`) for integer bilinear resampling.
///
/// Provides 1/65,536th pixel precision without floating-point arithmetic while keeping
/// bilinear weight products safely within `i128`.
const BILINEAR_FP_SHIFT: u32 = 16;
const BILINEAR_FP_SCALE: i64 = 1 << BILINEAR_FP_SHIFT;
const BILINEAR_FP_MASK: i64 = BILINEAR_FP_SCALE - 1;

/// Luminance cutoff (`128 / 255`) separating heated black dots from unheated white media.
const THRESHOLD_CUTOFF: i64 = 128;

/// Maximum 8-bit luminance value representing pure white unheated thermal stock.
const MAX_LUMA: i64 = 255;

/// Fixed-point error diffusion scale for Floyd-Steinberg (`16` denominator).
const FS_SCALE: i64 = 16;

/// Fixed-point error diffusion scale for Atkinson (`8` denominator).
const ATKINSON_SCALE: i64 = 8;

/// Resizes an 8-bit [`GrayImage`] to `target_width` by `target_height` using pure-integer math.
///
/// Uses fixed-point bilinear interpolation (`i64`/`i128`) so output pixels are bit-identical
/// across `x86_64`, `ARM64`, and `wasm32-unknown-unknown`.
///
/// # Errors
/// Returns [`RenderError::InvalidBitmapDimensions`] if target dimensions are zero or exceed
/// [`MAX_BITMAP_DOTS`].
pub fn resize_grayscale(
    src: &GrayImage,
    target_width: u32,
    target_height: u32,
) -> Result<GrayImage, RenderError> {
    if target_width == 0 || target_height == 0 {
        return Err(RenderError::InvalidBitmapDimensions {
            width_dots: target_width,
            height_dots: target_height,
            reason: "target width and height must both be greater than zero".to_owned(),
        });
    }
    let total = u64::from(target_width).saturating_mul(u64::from(target_height));
    if total > MAX_BITMAP_DOTS {
        return Err(RenderError::InvalidBitmapDimensions {
            width_dots: target_width,
            height_dots: target_height,
            reason: format!("target pixel count {total} exceeds maximum {MAX_BITMAP_DOTS}"),
        });
    }

    if src.width() == target_width && src.height() == target_height {
        return Ok(src.clone());
    }

    let src_w = i64::from(src.width());
    let src_h = i64::from(src.height());
    let dst_w = i64::from(target_width);
    let dst_h = i64::from(target_height);
    let src_w_usize = usize::try_from(src.width()).unwrap_or(1);
    let src_pixels = src.pixels();

    let out_len = usize::try_from(total).map_err(|_| RenderError::InvalidBitmapDimensions {
        width_dots: target_width,
        height_dots: target_height,
        reason: "target pixel count overflows usize".to_owned(),
    })?;
    let mut out = Vec::with_capacity(out_len);

    let max_col_fp = (src_w - 1) * BILINEAR_FP_SCALE;
    let max_row_fp = (src_h - 1) * BILINEAR_FP_SCALE;
    let weight_norm = i128::from(BILINEAR_FP_SCALE) * i128::from(BILINEAR_FP_SCALE);
    let half_norm = weight_norm / 2;

    for dy in 0..dst_h {
        let row_fp = map_pixel_center_fp(dy, dst_h, src_h).clamp(0, max_row_fp);
        let y0 = row_fp >> BILINEAR_FP_SHIFT;
        let fy = i128::from(row_fp & BILINEAR_FP_MASK);
        let y1 = (y0 + 1).min(src_h - 1);
        let one_minus_row = i128::from(BILINEAR_FP_SCALE) - fy;

        let row0 = usize::try_from(y0).unwrap_or(0) * src_w_usize;
        let row1 = usize::try_from(y1).unwrap_or(0) * src_w_usize;

        for dx in 0..dst_w {
            let col_fp = map_pixel_center_fp(dx, dst_w, src_w).clamp(0, max_col_fp);
            let x0 = col_fp >> BILINEAR_FP_SHIFT;
            let fx = i128::from(col_fp & BILINEAR_FP_MASK);
            let x1 = (x0 + 1).min(src_w - 1);
            let one_minus_col = i128::from(BILINEAR_FP_SCALE) - fx;

            let x0u = usize::try_from(x0).unwrap_or(0);
            let x1u = usize::try_from(x1).unwrap_or(0);

            let p00 = i128::from(src_pixels[row0 + x0u]);
            let p10 = i128::from(src_pixels[row0 + x1u]);
            let p01 = i128::from(src_pixels[row1 + x0u]);
            let p11 = i128::from(src_pixels[row1 + x1u]);

            let acc = p00 * (one_minus_col * one_minus_row)
                + p10 * (fx * one_minus_row)
                + p01 * (one_minus_col * fy)
                + p11 * (fx * fy);
            let value = (acc + half_norm) / weight_norm;
            out.push(u8::try_from(value.clamp(0, 255)).unwrap_or(255));
        }
    }

    GrayImage::new("resized", target_width, target_height, out)
}

/// Converts an 8-bit [`GrayImage`] into a 1-bit [`Bitmap1Bit`] using `mode`.
///
/// Supports [`DitherMode::Threshold`], [`DitherMode::Atkinson`], and
/// [`DitherMode::FloydSteinberg`] with pure `i64` integer error diffusion.
///
/// # Errors
/// Returns [`RenderError::InvalidBitmapDimensions`] if the image dimensions cannot be
/// represented as a [`Bitmap1Bit`].
pub fn dither_grayscale(image: &GrayImage, mode: DitherMode) -> Result<Bitmap1Bit, RenderError> {
    let width = image.width();
    let height = image.height();
    let mut bitmap = Bitmap1Bit::new(width, height)?;

    match mode {
        DitherMode::Threshold => {
            let w_usize = usize::try_from(width).unwrap_or(0);
            let pixels = image.pixels();
            for y in 0..i64::from(height) {
                let row = usize::try_from(y).unwrap_or(0) * w_usize;
                for x in 0..i64::from(width) {
                    let xu = usize::try_from(x).unwrap_or(0);
                    if i64::from(pixels[row + xu]) < THRESHOLD_CUTOFF {
                        bitmap.set_dot(x, y, true);
                    }
                }
            }
        }
        DitherMode::FloydSteinberg => {
            dither_floyd_steinberg(image, &mut bitmap);
        }
        DitherMode::Atkinson => {
            dither_atkinson(image, &mut bitmap);
        }
    }

    Ok(bitmap)
}

/// Decodes, resizes, dithers, and rotates a [`ResolvedAsset`] into a 1-bit [`Bitmap1Bit`].
///
/// `target_width` and `target_height` specify the pre-rotation dimensions in thermal dots.
/// Pre-quantized [`ResolvedAsset::Bitmap1Bit`] assets matching `(target_width, target_height)`
/// are preserved bit-for-bit without resampling.
///
/// # Errors
/// Returns [`RenderError::AssetResolution`] if asset decoding fails, or
/// [`RenderError::InvalidBitmapDimensions`] if target dimensions are invalid.
pub fn quantize_asset_to_bitmap(
    asset_ref: &str,
    asset: &ResolvedAsset,
    target_width: u32,
    target_height: u32,
    mode: DitherMode,
    orientation: Orientation,
) -> Result<Bitmap1Bit, RenderError> {
    if target_width == 0 || target_height == 0 {
        return Err(RenderError::InvalidBitmapDimensions {
            width_dots: target_width,
            height_dots: target_height,
            reason: "target width and height must both be greater than zero".to_owned(),
        });
    }

    if let ResolvedAsset::Bitmap1Bit(bitmap) = asset
        && bitmap.width_dots() == target_width
        && bitmap.height_dots() == target_height
    {
        return Ok(bitmap.rotated(orientation));
    }

    let gray = GrayImage::from_resolved_asset(asset_ref, asset)?;
    let resized = resize_grayscale(&gray, target_width, target_height)?;
    let dithered = dither_grayscale(&resized, mode)?;
    Ok(dithered.rotated(orientation))
}

#[inline]
fn map_pixel_center_fp(dst_coord: i64, dst_len: i64, src_len: i64) -> i64 {
    if dst_len <= 1 || src_len <= 1 {
        return 0;
    }
    // Maps destination pixel center `(dst + 0.5) / dst_len` onto source pixel center `src + 0.5`.
    let num = i128::from((2 * dst_coord + 1) * src_len - dst_len) * i128::from(BILINEAR_FP_SCALE);
    let den = i128::from(2 * dst_len);
    i64::try_from(num / den).unwrap_or(0)
}

fn dither_floyd_steinberg(image: &GrayImage, bitmap: &mut Bitmap1Bit) {
    let w = usize::try_from(image.width()).unwrap_or(0);
    let h = usize::try_from(image.height()).unwrap_or(0);
    let mut buf: Vec<i64> = image
        .pixels()
        .iter()
        .map(|&p| i64::from(p) * FS_SCALE)
        .collect();

    let threshold = THRESHOLD_CUTOFF * FS_SCALE;
    let white_val = MAX_LUMA * FS_SCALE;

    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let idx = row + x;
            let old = buf[idx];
            let is_black = old < threshold;
            if is_black {
                bitmap.set_dot(
                    i64::try_from(x).unwrap_or(0),
                    i64::try_from(y).unwrap_or(0),
                    true,
                );
            }
            let quantized = if is_black { 0 } else { white_val };
            let err = old - quantized;

            if x + 1 < w {
                buf[idx + 1] += (err * 7) / FS_SCALE;
            }
            if y + 1 < h {
                let next_row = (y + 1) * w;
                if x > 0 {
                    buf[next_row + x - 1] += (err * 3) / FS_SCALE;
                }
                buf[next_row + x] += (err * 5) / FS_SCALE;
                if x + 1 < w {
                    buf[next_row + x + 1] += err / FS_SCALE;
                }
            }
        }
    }
}

fn dither_atkinson(image: &GrayImage, bitmap: &mut Bitmap1Bit) {
    let w = usize::try_from(image.width()).unwrap_or(0);
    let h = usize::try_from(image.height()).unwrap_or(0);
    let mut buf: Vec<i64> = image
        .pixels()
        .iter()
        .map(|&p| i64::from(p) * ATKINSON_SCALE)
        .collect();

    let threshold = THRESHOLD_CUTOFF * ATKINSON_SCALE;
    let white_val = MAX_LUMA * ATKINSON_SCALE;

    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let idx = row + x;
            let old = buf[idx];
            let is_black = old < threshold;
            if is_black {
                bitmap.set_dot(
                    i64::try_from(x).unwrap_or(0),
                    i64::try_from(y).unwrap_or(0),
                    true,
                );
            }
            let quantized = if is_black { 0 } else { white_val };
            // Atkinson diffuses 6/8 (75%) of quantization error across 6 neighbors.
            let share = (old - quantized) / ATKINSON_SCALE;

            if x + 1 < w {
                buf[idx + 1] += share;
            }
            if x + 2 < w {
                buf[idx + 2] += share;
            }
            if y + 1 < h {
                let next_row = (y + 1) * w;
                if x > 0 {
                    buf[next_row + x - 1] += share;
                }
                buf[next_row + x] += share;
                if x + 1 < w {
                    buf[next_row + x + 1] += share;
                }
            }
            if y + 2 < h {
                buf[(y + 2) * w + x] += share;
            }
        }
    }
}
