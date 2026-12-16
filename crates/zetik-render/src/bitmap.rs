//! Packed 1-bit monochrome thermal bitmap buffer and deterministic RGBA conversion.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};
use zetik_ir::Orientation;

use crate::error::RenderError;
use crate::geometry::{DotPoint, DotRect, oriented_dimensions, rotate_point};

/// Maximum total dot count permitted in a single [`Bitmap1Bit`] allocation (`64,000,000` dots).
///
/// Covers over 330 mm by 330 mm at 600 dpi (8 MB packed 1-bit buffer) while preventing
/// unbounded memory allocation from malformed label dimensions.
pub const MAX_BITMAP_DOTS: u64 = 64_000_000;

/// Default RGBA ink color for heated (black) thermal dots.
pub const DEFAULT_INK_RGBA: [u8; 4] = [0x00, 0x00, 0x00, 0xFF];

/// RGBA preview color of spot-red ink dots (`#D62828`).
pub const SPOT_RED_RGBA: [u8; 4] = [0xD6, 0x28, 0x28, 0xFF];

/// Default RGBA media color for unheated (white) thermal label stock.
pub const DEFAULT_MEDIA_RGBA: [u8; 4] = [0xFF, 0xFF, 0xFF, 0xFF];

/// Packed MSB-first 1-bit monochrome bitmap representing a thermal print-head grid.
///
/// Each row is byte-aligned with stride `width_dots.div_ceil(8)`. Within each byte,
/// bit 7 (`0x80`) is the leftmost dot and bit 0 (`0x01`) is the rightmost dot. A `1`
/// bit represents a heated (black) dot and `0` represents unheated (white) media.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bitmap1Bit {
    width_dots: u32,
    height_dots: u32,
    row_stride_bytes: usize,
    data: Vec<u8>,
}

impl Bitmap1Bit {
    /// Allocates an all-white 1-bit monochrome bitmap of `width_dots` by `height_dots`.
    ///
    /// # Errors
    /// Returns [`RenderError::InvalidBitmapDimensions`] if either dimension is zero or
    /// total dots exceed [`MAX_BITMAP_DOTS`].
    pub fn new(width_dots: u32, height_dots: u32) -> Result<Self, RenderError> {
        if width_dots == 0 || height_dots == 0 {
            return Err(RenderError::InvalidBitmapDimensions {
                width_dots,
                height_dots,
                reason: "width_dots and height_dots must both be greater than zero".to_owned(),
            });
        }

        let total_dots = u64::from(width_dots).saturating_mul(u64::from(height_dots));
        if total_dots > MAX_BITMAP_DOTS {
            return Err(RenderError::InvalidBitmapDimensions {
                width_dots,
                height_dots,
                reason: format!("total dot count {total_dots} exceeds maximum {MAX_BITMAP_DOTS}"),
            });
        }

        let row_stride_bytes = usize::try_from(width_dots.div_ceil(8)).map_err(|_| {
            RenderError::InvalidBitmapDimensions {
                width_dots,
                height_dots,
                reason: "row stride overflows usize".to_owned(),
            }
        })?;
        let height_usize =
            usize::try_from(height_dots).map_err(|_| RenderError::InvalidBitmapDimensions {
                width_dots,
                height_dots,
                reason: "height overflows usize".to_owned(),
            })?;
        let byte_len = row_stride_bytes.checked_mul(height_usize).ok_or_else(|| {
            RenderError::InvalidBitmapDimensions {
                width_dots,
                height_dots,
                reason: "buffer byte length overflows usize".to_owned(),
            }
        })?;

        Ok(Self {
            width_dots,
            height_dots,
            row_stride_bytes,
            data: vec![0u8; byte_len],
        })
    }

    /// Returns the bitmap width in thermal dots.
    #[must_use]
    pub const fn width_dots(&self) -> u32 {
        self.width_dots
    }

    /// Returns the bitmap height in thermal dots.
    #[must_use]
    pub const fn height_dots(&self) -> u32 {
        self.height_dots
    }

    /// Returns the number of packed bytes per horizontal scanline.
    #[must_use]
    pub const fn row_stride_bytes(&self) -> usize {
        self.row_stride_bytes
    }

    /// Returns the raw MSB-first packed 1-bit pixel buffer.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.data
    }

    /// Returns `true` when the dot at `(x, y)` is heated (black).
    ///
    /// Out-of-bounds coordinates return `false`.
    #[must_use]
    pub fn get_dot(&self, x: i64, y: i64) -> bool {
        let Some((byte_idx, mask)) = self.dot_location(x, y) else {
            return false;
        };
        (self.data[byte_idx] & mask) != 0
    }

    /// Sets the dot at `(x, y)` to heated or unheated.
    ///
    /// Coordinates outside the bitmap bounds are clipped cleanly.
    pub fn set_dot(&mut self, x: i64, y: i64, black: bool) {
        let Some((byte_idx, mask)) = self.dot_location(x, y) else {
            return;
        };
        if black {
            self.data[byte_idx] |= mask;
        } else {
            self.data[byte_idx] &= !mask;
        }
    }

    /// Fills an axis-aligned rectangle with `black` dots, clipping cleanly to bitmap bounds.
    pub fn fill_rect(&mut self, rect: DotRect, black: bool) {
        if rect.width <= 0 || rect.height <= 0 {
            return;
        }
        let x_start = rect.x.max(0);
        let y_start = rect.y.max(0);
        let x_end = rect.right().min(i64::from(self.width_dots));
        let y_end = rect.bottom().min(i64::from(self.height_dots));
        if x_start >= x_end || y_start >= y_end {
            return;
        }
        for y in y_start..y_end {
            for x in x_start..x_end {
                self.set_dot(x, y, black);
            }
        }
    }

    /// Copies all heated (black) dots from `src` onto `self` at `(dst_x, dst_y)`.
    pub fn blit(&mut self, src: &Self, dst_x: i64, dst_y: i64) {
        for sy in 0..i64::from(src.height_dots) {
            for sx in 0..i64::from(src.width_dots) {
                if src.get_dot(sx, sy) {
                    self.set_dot(dst_x.saturating_add(sx), dst_y.saturating_add(sy), true);
                }
            }
        }
    }

    /// Inverts the destination dots under the heated dots of `src`, placed at `(dst_x, dst_y)`.
    ///
    /// Dots outside the bitmap bounds are clipped cleanly.
    pub fn blit_inverting(&mut self, src: &Self, dst_x: i64, dst_y: i64) {
        for sy in 0..i64::from(src.height_dots) {
            for sx in 0..i64::from(src.width_dots) {
                if src.get_dot(sx, sy) {
                    let (x, y) = (dst_x.saturating_add(sx), dst_y.saturating_add(sy));
                    let black = !self.get_dot(x, y);
                    self.set_dot(x, y, black);
                }
            }
        }
    }

    /// Rasterizes a sharp or rounded rectangle (`ShapeBox`) using pure integer arithmetic.
    pub fn draw_shape_box(
        &mut self,
        rect: DotRect,
        stroke_dots: i64,
        corner_radius_dots: i64,
        filled: bool,
    ) {
        if rect.width <= 0 || rect.height <= 0 {
            return;
        }
        if !filled && stroke_dots <= 0 {
            return;
        }

        let min_dim = rect.width.min(rect.height);
        let radius = corner_radius_dots.max(0).min(min_dim / 2);

        if radius == 0 {
            if filled || stroke_dots.saturating_mul(2) >= min_dim {
                self.fill_rect(rect, true);
            } else {
                // Top and bottom horizontal borders
                self.fill_rect(DotRect::new(rect.x, rect.y, rect.width, stroke_dots), true);
                self.fill_rect(
                    DotRect::new(
                        rect.x,
                        rect.bottom().saturating_sub(stroke_dots),
                        rect.width,
                        stroke_dots,
                    ),
                    true,
                );
                // Left and right vertical borders between top and bottom
                let inner_h = rect.height.saturating_sub(stroke_dots.saturating_mul(2));
                self.fill_rect(
                    DotRect::new(
                        rect.x,
                        rect.y.saturating_add(stroke_dots),
                        stroke_dots,
                        inner_h,
                    ),
                    true,
                );
                self.fill_rect(
                    DotRect::new(
                        rect.right().saturating_sub(stroke_dots),
                        rect.y.saturating_add(stroke_dots),
                        stroke_dots,
                        inner_h,
                    ),
                    true,
                );
            }
            return;
        }

        let x_start = rect.x.max(0);
        let y_start = rect.y.max(0);
        let x_end = rect.right().min(i64::from(self.width_dots));
        let y_end = rect.bottom().min(i64::from(self.height_dots));
        if x_start >= x_end || y_start >= y_end {
            return;
        }

        let inner = if filled {
            None
        } else {
            let iw = rect.width.saturating_sub(stroke_dots.saturating_mul(2));
            let ih = rect.height.saturating_sub(stroke_dots.saturating_mul(2));
            if iw > 0 && ih > 0 {
                let inner_rect = DotRect::new(
                    rect.x.saturating_add(stroke_dots),
                    rect.y.saturating_add(stroke_dots),
                    iw,
                    ih,
                );
                let inner_r = radius.saturating_sub(stroke_dots).max(0);
                Some((inner_rect, inner_r))
            } else {
                None
            }
        };

        for y in y_start..y_end {
            for x in x_start..x_end {
                if !point_in_rounded_rect(x, y, rect, radius) {
                    continue;
                }
                if let Some((inner_rect, inner_r)) = inner
                    && point_in_rounded_rect(x, y, inner_rect, inner_r)
                {
                    continue;
                }
                self.set_dot(x, y, true);
            }
        }
    }

    /// Rasterizes a line segment between `start` and `end` with integer Bresenham math.
    pub fn draw_line(&mut self, start: DotPoint, end: DotPoint, stroke_dots: i64) {
        if stroke_dots <= 0 {
            return;
        }

        if start.y == end.y {
            let x0 = start.x.min(end.x);
            let x1 = start.x.max(end.x);
            let half = stroke_dots / 2;
            self.fill_rect(
                DotRect::new(
                    x0,
                    start.y.saturating_sub(half),
                    x1.saturating_sub(x0).saturating_add(1),
                    stroke_dots,
                ),
                true,
            );
            return;
        }

        if start.x == end.x {
            let y0 = start.y.min(end.y);
            let y1 = start.y.max(end.y);
            let half = stroke_dots / 2;
            self.fill_rect(
                DotRect::new(
                    start.x.saturating_sub(half),
                    y0,
                    stroke_dots,
                    y1.saturating_sub(y0).saturating_add(1),
                ),
                true,
            );
            return;
        }

        let mut x = start.x;
        let mut y = start.y;
        let dx = end.x.saturating_sub(start.x).abs();
        let sx: i64 = if start.x < end.x { 1 } else { -1 };
        let dy = -end.y.saturating_sub(start.y).abs();
        let sy: i64 = if start.y < end.y { 1 } else { -1 };
        let mut err = dx.saturating_add(dy);

        loop {
            if stroke_dots == 1 {
                self.set_dot(x, y, true);
            } else {
                self.stamp_disk(x, y, stroke_dots);
            }
            if x == end.x && y == end.y {
                break;
            }
            let e2 = err.saturating_mul(2);
            if e2 >= dy {
                if x == end.x {
                    break;
                }
                err = err.saturating_add(dy);
                x = x.saturating_add(sx);
            }
            if e2 <= dx {
                if y == end.y {
                    break;
                }
                err = err.saturating_add(dx);
                y = y.saturating_add(sy);
            }
        }
    }

    fn stamp_disk(&mut self, cx: i64, cy: i64, diameter: i64) {
        let half = diameter / 2;
        let min_off = -half;
        let max_off = diameter - 1 - half;
        // Center shift in doubled coordinates: 0 for odd diameter, 1 for even diameter
        let parity_shift = i128::from(1 - (diameter & 1));
        let diam_sq = i128::from(diameter) * i128::from(diameter);
        for oy in min_off..=max_off {
            let dy2 = i128::from(oy) * 2 + parity_shift;
            for ox in min_off..=max_off {
                let dx2 = i128::from(ox) * 2 + parity_shift;
                if dx2 * dx2 + dy2 * dy2 <= diam_sq {
                    self.set_dot(cx.saturating_add(ox), cy.saturating_add(oy), true);
                }
            }
        }
    }

    /// Returns the total number of heated (black) dots in this bitmap.
    #[must_use]
    pub fn black_dot_count(&self) -> u64 {
        let mut count = 0u64;
        for byte in &self.data {
            count += u64::from(byte.count_ones());
        }
        count
    }

    /// Returns a new [`Bitmap1Bit`] rotated clockwise by `orientation` via exact integer transposition.
    #[must_use]
    pub fn rotated(&self, orientation: Orientation) -> Self {
        if orientation == Orientation::Deg0 {
            return self.clone();
        }
        let w = i64::from(self.width_dots);
        let h = i64::from(self.height_dots);
        let (rotated_width, rotated_height) = oriented_dimensions(w, h, orientation);
        let new_w = u32::try_from(rotated_width).unwrap_or(self.width_dots);
        let new_h = u32::try_from(rotated_height).unwrap_or(self.height_dots);

        // Safe: total dots are identical to `self`, which already passed `Bitmap1Bit::new`.
        let Ok(mut out) = Self::new(new_w, new_h) else {
            return self.clone();
        };

        for y in 0..h {
            for x in 0..w {
                if self.get_dot(x, y) {
                    let dst = rotate_point(DotPoint::new(x, y), w, h, orientation);
                    out.set_dot(dst.x, dst.y, true);
                }
            }
        }
        out
    }

    /// Converts this 1-bit bitmap to a deterministic RGBA8888 preview buffer.
    #[must_use]
    pub fn to_rgba(&self) -> Vec<u8> {
        self.to_rgba_with_colors(DEFAULT_INK_RGBA, DEFAULT_MEDIA_RGBA)
    }

    /// Converts this 1-bit bitmap to an RGBA8888 buffer using custom `ink` and `media` colors.
    #[must_use]
    pub fn to_rgba_with_colors(&self, ink: [u8; 4], media: [u8; 4]) -> Vec<u8> {
        let w = usize::try_from(self.width_dots).unwrap_or(0);
        let h = usize::try_from(self.height_dots).unwrap_or(0);
        let mut out = Vec::with_capacity(w.saturating_mul(h).saturating_mul(4));
        for y in 0..h {
            let row_offset = y * self.row_stride_bytes;
            for x in 0..w {
                let byte = self.data[row_offset + (x >> 3)];
                let mask = 0x80u8 >> (x & 7);
                let color = if (byte & mask) != 0 { ink } else { media };
                out.extend_from_slice(&color);
            }
        }
        out
    }

    fn dot_location(&self, x: i64, y: i64) -> Option<(usize, u8)> {
        if x < 0 || y < 0 || x >= i64::from(self.width_dots) || y >= i64::from(self.height_dots) {
            return None;
        }
        let xu = usize::try_from(x).ok()?;
        let yu = usize::try_from(y).ok()?;
        let byte_idx = yu * self.row_stride_bytes + (xu >> 3);
        let mask = 0x80u8 >> (xu & 7);
        Some((byte_idx, mask))
    }
}

fn point_in_rounded_rect(px: i64, py: i64, rect: DotRect, radius: i64) -> bool {
    if px < rect.x || px >= rect.right() || py < rect.y || py >= rect.bottom() {
        return false;
    }
    if radius <= 0 {
        return true;
    }
    let cx2 = i128::from(px) * 2 + 1;
    let cy2 = i128::from(py) * 2 + 1;
    let left_arc = i128::from(rect.x + radius) * 2;
    let right_arc = i128::from(rect.right() - radius) * 2;
    let top_arc = i128::from(rect.y + radius) * 2;
    let bottom_arc = i128::from(rect.bottom() - radius) * 2;

    let dx2 = if cx2 < left_arc {
        left_arc - cx2
    } else if cx2 > right_arc {
        cx2 - right_arc
    } else {
        0
    };
    let dy2 = if cy2 < top_arc {
        top_arc - cy2
    } else if cy2 > bottom_arc {
        cy2 - bottom_arc
    } else {
        0
    };

    let r2 = i128::from(radius) * 2;
    dx2 * dx2 + dy2 * dy2 <= r2 * r2
}
