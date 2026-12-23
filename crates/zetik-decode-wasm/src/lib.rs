//! Barcode decoder for raw label image pixels, built for the browser.

// Rust guideline compliant 2026-10-09

#![forbid(unsafe_code)]

mod browser;
mod error;
mod image;
mod linear;
mod matrix;
mod symbol;

#[doc(inline)]
pub use browser::{decode_luma_json, decode_rgba_json, max_dimension_px};
#[doc(inline)]
pub use error::DecodeError;
#[doc(inline)]
pub use symbol::{DecodedSymbol, SymbolBounds, Symbology};

use image::LumaImage;

/// Longest accepted image side, in pixels.
///
/// A 4 x 6 inch label scanned at 600 dpi is 2400 x 3600 pixels.
pub const MAX_DIMENSION_PX: u32 = 4_096;

/// Longest accepted grayscale buffer, in bytes.
pub const MAX_LUMA_BYTES: usize = 4_096 * 4_096;

/// Longest accepted RGBA buffer, in bytes.
pub const MAX_RGBA_BYTES: usize = RGBA_CHANNELS * MAX_LUMA_BYTES;

/// Bytes of one RGBA pixel.
const RGBA_CHANNELS: usize = 4;

/// Decodes every barcode in a grayscale image.
///
/// # Errors
/// Returns a [`DecodeError`] if the image is outside the input limits.
pub fn decode_luma(
    pixels: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<DecodedSymbol>, DecodeError> {
    check_limits(pixels, width, height, 1)?;
    Ok(decode(LumaImage::new(pixels.to_vec(), width, height)))
}

/// Decodes every barcode in an RGBA image.
///
/// The pixels have the layout of a browser canvas. Transparent pixels count as white media.
///
/// # Errors
/// Returns a [`DecodeError`] if the image is outside the input limits.
pub fn decode_rgba(
    pixels: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<DecodedSymbol>, DecodeError> {
    check_limits(pixels, width, height, RGBA_CHANNELS)?;
    Ok(decode(LumaImage::from_rgba(pixels, width, height)))
}

/// Checks an image against the input limits, before any allocation.
fn check_limits(
    pixels: &[u8],
    width: u32,
    height: u32,
    bytes_per_pixel: usize,
) -> Result<(), DecodeError> {
    if width == 0 || height == 0 {
        return Err(DecodeError::EmptyImage);
    }
    if width > MAX_DIMENSION_PX || height > MAX_DIMENSION_PX {
        return Err(DecodeError::DimensionOverLimit { width, height });
    }
    let actual = pixels.len();
    let limit = MAX_LUMA_BYTES * bytes_per_pixel;
    if actual > limit {
        return Err(DecodeError::ByteLengthOverLimit { actual, limit });
    }
    // Both sides are within the limit, so the product fits a 32-bit address space.
    let expected = width as usize * height as usize * bytes_per_pixel;
    if actual != expected {
        return Err(DecodeError::ByteLengthMismatch { actual, expected });
    }
    Ok(())
}

/// Runs every reader, and lists the symbols from top to bottom.
fn decode(mut image: LumaImage) -> Vec<DecodedSymbol> {
    image.stretch_contrast();
    let mut symbols = matrix::scan_qr(&image);
    // The rows of a matrix symbol can look like the start of a linear barcode, which makes
    // the linear reader reject the whole row. Erase matrix symbols before the linear scan.
    for bounds in symbols.iter().filter_map(|symbol| symbol.bounds) {
        image.erase(bounds);
    }
    symbols.extend(matrix::take_data_matrix(&mut image));
    symbols.extend(linear::scan(&image));
    symbols.sort_by_key(|symbol| symbol.bounds.map(|bounds| (bounds.y, bounds.x)));
    symbols
}
