//! Decoding of the 1-bit BMP files a legacy stream stores in the printer.
//!
//! Design tools send logos as Windows bitmap files (`DOWNLOAD` in TSPL) and place them by
//! name. Only the form such tools produce for a thermal head is read: an uncompressed
//! file with one bit per dot and a two-color palette.

// Rust guideline compliant 2026-10-09

use zetik_render::Bitmap1Bit;

use crate::field::{MAX_DOTS, RASTER_BUDGET_DETAIL};

/// Length of the file header that precedes the image header.
const FILE_HEADER_LEN: usize = 14;
/// Shortest image header that carries every field read here (`BITMAPINFOHEADER`).
const MIN_INFO_HEADER_LEN: usize = 40;

/// Decodes an uncompressed 1-bit BMP `file` into black and white dots.
///
/// The palette entry closer to black gives the black dots; a file without a palette uses
/// entry 0 for black. Rows are read bottom first unless the file declares a negative
/// height. The dots are taken from `budget_dots`, the raster area the import may still
/// allocate: every placement of a stored file holds its own copy.
///
/// # Errors
///
/// Returns the reason when `file` is not a BMP file, is compressed, does not use one bit
/// per dot, is larger than a label can be, ends before its last row, or needs more dots
/// than `budget_dots` holds. Nothing is allocated in any of these cases.
pub(crate) fn decode_bmp(file: &[u8], budget_dots: &mut i64) -> Result<Bitmap1Bit, &'static str> {
    const NOT_BMP: &str = "the stored file is not a BMP image";
    const TRUNCATED: &str = "the BMP file ends before its last row";

    if file.get(..2) != Some(b"BM") {
        return Err(NOT_BMP);
    }
    let data_start = usize::try_from(u32_at(file, 10).ok_or(NOT_BMP)?).map_err(|_| NOT_BMP)?;
    let header_len = usize::try_from(u32_at(file, 14).ok_or(NOT_BMP)?).map_err(|_| NOT_BMP)?;
    if header_len < MIN_INFO_HEADER_LEN {
        return Err(NOT_BMP);
    }
    let width = i64::from(i32_at(file, 18).ok_or(NOT_BMP)?);
    let signed_height = i64::from(i32_at(file, 22).ok_or(NOT_BMP)?);
    let bits_per_dot = u16_at(file, 28).ok_or(NOT_BMP)?;
    let compression = u32_at(file, 30).ok_or(NOT_BMP)?;
    if bits_per_dot != 1 || compression != 0 {
        return Err("only uncompressed 1-bit BMP files are supported");
    }
    let height = signed_height.abs();
    if !(1..=MAX_DOTS).contains(&width) || !(1..=MAX_DOTS).contains(&height) {
        return Err("the BMP dimensions are out of range");
    }

    // Palette entries are blue, green, red, reserved.
    let palette = FILE_HEADER_LEN.checked_add(header_len).ok_or(NOT_BMP)?;
    let luminance = |entry: usize| {
        let start = palette.checked_add(entry * 4)?;
        let end = start.checked_add(4)?;
        (end <= data_start)
            .then(|| file.get(start..end - 1))
            .flatten()
            .map(|bgr| bgr.iter().map(|c| u32::from(*c)).sum::<u32>())
    };
    let black_bit = match (luminance(0), luminance(1)) {
        (Some(first), Some(second)) => second < first,
        _ => false,
    };

    let stride = usize::try_from((width + 31) / 32 * 4).map_err(|_| NOT_BMP)?;
    let dots_wide = u32::try_from(width).map_err(|_| NOT_BMP)?;
    let dots_high = u32::try_from(height).map_err(|_| NOT_BMP)?;
    // The rows must be in the file before any dot is allocated for them.
    let rows_end = usize::try_from(height)
        .ok()
        .and_then(|rows| rows.checked_mul(stride))
        .and_then(|len| len.checked_add(data_start))
        .ok_or(TRUNCATED)?;
    if rows_end > file.len() {
        return Err(TRUNCATED);
    }
    let area = width * height;
    if area > *budget_dots {
        return Err(RASTER_BUDGET_DETAIL);
    }
    *budget_dots -= area;
    let mut bitmap = Bitmap1Bit::new(dots_wide, dots_high).map_err(|_| NOT_BMP)?;
    for row in 0..height {
        let stored = if signed_height < 0 {
            row
        } else {
            height - 1 - row
        };
        let start = usize::try_from(stored)
            .ok()
            .and_then(|stored| stored.checked_mul(stride))
            .and_then(|skip| skip.checked_add(data_start))
            .ok_or(TRUNCATED)?;
        let bytes = start
            .checked_add(stride)
            .and_then(|end| file.get(start..end))
            .ok_or(TRUNCATED)?;
        for x in 0..width {
            let byte = bytes[usize::try_from(x / 8).map_err(|_| NOT_BMP)?];
            if (byte & (0x80 >> (x % 8)) != 0) == black_bit {
                bitmap.set_dot(x, row, true);
            }
        }
    }
    Ok(bitmap)
}

fn u16_at(file: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(file: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?))
}

fn i32_at(file: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?))
}
