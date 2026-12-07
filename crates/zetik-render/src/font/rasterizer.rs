//! Pure `i64` integer 1-bit scanline glyph rasterizer over `skrifa` outlines.

// Rust guideline compliant 2026-10-09

use skrifa::outline::OutlinePen;

use crate::bitmap::Bitmap1Bit;
use crate::error::RenderError;

/// Sub-unit fractional bits used when decoding IEEE-754 font-unit coordinates into `i64`.
///
/// 8 fractional bits (`256` sub-units per font unit) preserve fractional CFF coordinates
/// without introducing any floating-point arithmetic.
const FONT_UNIT_FRAC_BITS: u32 = 8;

/// Sub-dot fractional shift used during Bézier flattening and scanline intersection (`64` per dot).
///
/// 6 fractional bits (`1/64` dot resolution) provide crisp pixel-center sampling while
/// keeping intermediate `i128` cross-products well inside range.
const SUBPIXEL_SHIFT: u32 = 6;

/// Fixed-point sub-dot scale factor (`1 << SUBPIXEL_SHIFT = 64`).
const SUBPIXEL_SCALE: i64 = 1 << SUBPIXEL_SHIFT;

/// Half of one thermal dot in fixed-point sub-dot units (`32`).
const SUBPIXEL_HALF: i64 = SUBPIXEL_SCALE / 2;

/// Maximum Manhattan deviation allowed when flattening quadratic or cubic Bézier curves.
///
/// Equals `1/4` of a thermal dot (`16` sub-dot units), preventing visible polygonal facets
/// even at 600 dpi while bounding subdivision depth.
const FLATNESS_TOLERANCE: i64 = SUBPIXEL_SCALE / 4;

/// Maximum recursive De Casteljau subdivision depth for a single Bézier segment.
///
/// Limits each curve to at most `2^8 = 256` segments so malformed outlines cannot exhaust memory.
const MAX_BEZIER_DEPTH: u8 = 8;

/// Minimum non-zero horizontal span width in sub-dot units (`3/8` dot) to prevent stem dropout.
///
/// At low resolutions (203 dpi, `1,200 µm` legal floor), thin stems can straddle between
/// consecutive pixel centers; spans at least this wide light up their nearest dot.
const MIN_STEM_SPAN_SUB: i64 = 24;

/// Integer 2D point in fixed-point sub-dot coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SubPoint {
    x: i64,
    y: i64,
}

/// Directed line segment in fixed-point sub-dot coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Edge {
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
}

/// Rasterized 1-bit glyph bitmap and integer dot-space placement metrics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RasterizedGlyph {
    /// Horizontal advance width in integer thermal dots.
    pub advance_dots: i64,
    /// Horizontal offset from the pen origin to the bitmap left edge in thermal dots.
    pub bearing_x_dots: i64,
    /// Vertical offset from the baseline to the bitmap top edge in thermal dots (negative = above).
    pub offset_y_dots: i64,
    /// Tightly cropped 1-bit glyph bitmap, or `None` for whitespace/empty glyphs.
    pub bitmap: Option<Bitmap1Bit>,
}

/// Decodes an IEEE-754 `f32` value into a signed fixed-point `i64` using pure integer bit ops.
///
/// Avoids all floating-point arithmetic and comparisons (`#![deny(clippy::float_arithmetic)]`).
#[must_use]
pub(crate) fn f32_to_fixed_i64(value: f32, frac_bits: u32) -> i64 {
    let bits = value.to_bits();
    let negative = (bits >> 31) != 0;
    let exp_bits = (bits >> 23) & 0xFF;
    let frac = bits & 0x007F_FFFF;

    // Zero, subnormal, infinity, or NaN.
    if exp_bits == 0 || exp_bits == 0xFF {
        return 0;
    }

    let mantissa = i128::from(frac | 0x0080_0000);
    // Effective binary exponent for value * 2^frac_bits:
    // (exp_bits - 127) - 23 + frac_bits = exp_bits - 150 + frac_bits.
    let exp_i32 = i32::try_from(exp_bits).unwrap_or(0);
    let frac_i32 = i32::try_from(frac_bits).unwrap_or(0);
    let shift = exp_i32 - 150 + frac_i32;

    let mag: i128 = if shift >= 0 {
        let lshift = u32::try_from(shift).unwrap_or(0).min(60);
        mantissa << lshift
    } else {
        let rshift = u32::try_from(-shift).unwrap_or(64);
        if rshift >= 64 {
            return 0;
        }
        let round = 1i128 << (rshift - 1);
        (mantissa + round) >> rshift
    };

    let signed = if negative { -mag } else { mag };
    i64::try_from(signed).unwrap_or(if negative { i64::MIN } else { i64::MAX })
}

/// Collects unscaled outline commands from `skrifa`, scales them to fixed-point sub-dots,
/// and flattens quadratic and cubic Bézier curves into integer edges.
pub(crate) struct IntegerOutlinePen {
    /// Target em size in fixed-point sub-dots (`em_dots * SUBPIXEL_SCALE`).
    em_sub: i128,
    /// Font units per em (`units_per_em`, scaled by `1 << FONT_UNIT_FRAC_BITS`).
    upem_fixed: i128,
    /// Current contour start point in sub-dot coordinates.
    contour_start: Option<SubPoint>,
    /// Current pen position in sub-dot coordinates.
    current: SubPoint,
    /// Flattened directed edges in sub-dot coordinates.
    edges: Vec<Edge>,
}

impl IntegerOutlinePen {
    /// Creates a new integer outline pen scaling font units by `em_sub / units_per_em`.
    #[must_use]
    pub(crate) fn new(em_sub: i128, units_per_em: i64) -> Self {
        Self {
            em_sub,
            upem_fixed: i128::from(units_per_em.max(1)) << FONT_UNIT_FRAC_BITS,
            contour_start: None,
            current: SubPoint { x: 0, y: 0 },
            edges: Vec::with_capacity(64),
        }
    }

    fn map_point(&self, x: f32, y: f32) -> SubPoint {
        let fx = i128::from(f32_to_fixed_i64(x, FONT_UNIT_FRAC_BITS));
        let fy = i128::from(f32_to_fixed_i64(y, FONT_UNIT_FRAC_BITS));
        // Font Y increases upward; dot Y increases downward.
        let sx = rounded_div_i128(fx * self.em_sub, self.upem_fixed);
        let sy = rounded_div_i128((-fy) * self.em_sub, self.upem_fixed);
        SubPoint {
            x: i64::try_from(sx).unwrap_or(0),
            y: i64::try_from(sy).unwrap_or(0),
        }
    }

    fn push_edge(&mut self, a: SubPoint, b: SubPoint) {
        if a.y != b.y {
            self.edges.push(Edge {
                x0: a.x,
                y0: a.y,
                x1: b.x,
                y1: b.y,
            });
        }
    }

    fn flatten_quad(&mut self, p0: SubPoint, p1: SubPoint, p2: SubPoint, depth: u8) {
        let dx = (p0
            .x
            .saturating_add(p2.x)
            .saturating_sub(p1.x.saturating_mul(2)))
        .abs();
        let dy = (p0
            .y
            .saturating_add(p2.y)
            .saturating_sub(p1.y.saturating_mul(2)))
        .abs();
        if depth >= MAX_BEZIER_DEPTH || dx.saturating_add(dy) <= FLATNESS_TOLERANCE {
            self.push_edge(p0, p2);
            return;
        }
        let mid_start = midpoint(p0, p1);
        let mid_end = midpoint(p1, p2);
        let apex = midpoint(mid_start, mid_end);
        self.flatten_quad(p0, mid_start, apex, depth + 1);
        self.flatten_quad(apex, mid_end, p2, depth + 1);
    }

    fn flatten_cubic(&mut self, p0: SubPoint, p1: SubPoint, p2: SubPoint, p3: SubPoint, depth: u8) {
        let d1x = (p1
            .x
            .saturating_mul(3)
            .saturating_sub(p0.x.saturating_mul(2))
            .saturating_sub(p3.x))
        .abs();
        let d1y = (p1
            .y
            .saturating_mul(3)
            .saturating_sub(p0.y.saturating_mul(2))
            .saturating_sub(p3.y))
        .abs();
        let d2x = (p2
            .x
            .saturating_mul(3)
            .saturating_sub(p0.x)
            .saturating_sub(p3.x.saturating_mul(2)))
        .abs();
        let d2y = (p2
            .y
            .saturating_mul(3)
            .saturating_sub(p0.y)
            .saturating_sub(p3.y.saturating_mul(2)))
        .abs();

        let err = d1x.saturating_add(d1y).max(d2x.saturating_add(d2y));
        if depth >= MAX_BEZIER_DEPTH || err <= FLATNESS_TOLERANCE.saturating_mul(3) {
            self.push_edge(p0, p3);
            return;
        }

        let left_mid = midpoint(p0, p1);
        let center_mid = midpoint(p1, p2);
        let right_mid = midpoint(p2, p3);
        let left_ctrl = midpoint(left_mid, center_mid);
        let right_ctrl = midpoint(center_mid, right_mid);
        let split_pt = midpoint(left_ctrl, right_ctrl);
        self.flatten_cubic(p0, left_mid, left_ctrl, split_pt, depth + 1);
        self.flatten_cubic(split_pt, right_ctrl, right_mid, p3, depth + 1);
    }

    /// Rasterizes collected edges into a cropped 1-bit bitmap using the non-zero winding rule.
    pub(crate) fn rasterize(
        self,
        advance_dots: i64,
        synthetic_bold_dots: i64,
    ) -> Result<RasterizedGlyph, RenderError> {
        if self.edges.is_empty() {
            return Ok(RasterizedGlyph {
                advance_dots: advance_dots.saturating_add(synthetic_bold_dots),
                bearing_x_dots: 0,
                offset_y_dots: 0,
                bitmap: None,
            });
        }

        let mut left_bound_sub = i64::MAX;
        let mut right_bound_sub = i64::MIN;
        let mut top_bound_sub = i64::MAX;
        let mut bottom_bound_sub = i64::MIN;
        for edge in &self.edges {
            left_bound_sub = left_bound_sub.min(edge.x0).min(edge.x1);
            right_bound_sub = right_bound_sub.max(edge.x0).max(edge.x1);
            top_bound_sub = top_bound_sub.min(edge.y0).min(edge.y1);
            bottom_bound_sub = bottom_bound_sub.max(edge.y0).max(edge.y1);
        }

        let min_x = left_bound_sub.div_euclid(SUBPIXEL_SCALE);
        let max_x = ceil_div_i64(right_bound_sub, SUBPIXEL_SCALE);
        let min_y = top_bound_sub.div_euclid(SUBPIXEL_SCALE);
        let max_y = ceil_div_i64(bottom_bound_sub, SUBPIXEL_SCALE);

        let raw_w = max_x.saturating_sub(min_x).max(1);
        let raw_h = max_y.saturating_sub(min_y).max(1);
        let extra_bold = synthetic_bold_dots.max(0);
        let bmp_w = u32::try_from(raw_w.saturating_add(extra_bold))
            .map_err(|_| RenderError::ArithmeticOverflow)?;
        let bmp_h = u32::try_from(raw_h).map_err(|_| RenderError::ArithmeticOverflow)?;
        let mut bitmap = Bitmap1Bit::new(bmp_w, bmp_h)?;

        let mut crossings: Vec<(i64, i32)> = Vec::with_capacity(16);

        for row_idx in 0..raw_h {
            let dot_y = min_y.saturating_add(row_idx);
            let sy = dot_y
                .saturating_mul(SUBPIXEL_SCALE)
                .saturating_add(SUBPIXEL_HALF);
            crossings.clear();

            for edge in &self.edges {
                let (y_lo, y_hi, winding) = if edge.y0 < edge.y1 {
                    (edge.y0, edge.y1, 1i32)
                } else {
                    (edge.y1, edge.y0, -1i32)
                };

                if sy < y_lo || sy >= y_hi {
                    continue;
                }

                let num = i128::from(edge.x1 - edge.x0) * i128::from(sy - edge.y0);
                let den = i128::from(edge.y1 - edge.y0);
                let ix = edge
                    .x0
                    .saturating_add(i64::try_from(rounded_div_i128(num, den)).unwrap_or(0));
                crossings.push((ix, winding));
            }

            if crossings.is_empty() {
                continue;
            }
            crossings.sort_unstable_by_key(|&(x, _)| x);

            let mut winding_sum = 0i32;
            let mut span_start = 0i64;
            for &(cx, w) in &crossings {
                let prev_inside = winding_sum != 0;
                winding_sum += w;
                let now_inside = winding_sum != 0;

                if !prev_inside && now_inside {
                    span_start = cx;
                } else if prev_inside && !now_inside {
                    fill_scanline_span(&mut bitmap, row_idx, min_x, span_start, cx, extra_bold);
                }
            }
        }

        if bitmap.black_dot_count() == 0 {
            return Ok(RasterizedGlyph {
                advance_dots: advance_dots.saturating_add(extra_bold),
                bearing_x_dots: min_x,
                offset_y_dots: min_y,
                bitmap: None,
            });
        }

        Ok(RasterizedGlyph {
            advance_dots: advance_dots.saturating_add(extra_bold),
            bearing_x_dots: min_x,
            offset_y_dots: min_y,
            bitmap: Some(bitmap),
        })
    }
}

impl OutlinePen for IntegerOutlinePen {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.map_point(x, y);
        self.contour_start = Some(p);
        self.current = p;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.map_point(x, y);
        self.push_edge(self.current, p);
        self.current = p;
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let c = self.map_point(cx0, cy0);
        let p = self.map_point(x, y);
        self.flatten_quad(self.current, c, p, 0);
        self.current = p;
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let c1 = self.map_point(cx0, cy0);
        let c2 = self.map_point(cx1, cy1);
        let p = self.map_point(x, y);
        self.flatten_cubic(self.current, c1, c2, p, 0);
        self.current = p;
    }

    fn close(&mut self) {
        if let Some(start) = self.contour_start.take() {
            self.push_edge(self.current, start);
            self.current = start;
        }
    }
}

fn fill_scanline_span(
    bitmap: &mut Bitmap1Bit,
    row_idx: i64,
    min_x: i64,
    x_start_sub: i64,
    x_end_sub: i64,
    extra_bold: i64,
) {
    if x_end_sub <= x_start_sub {
        return;
    }
    // Dots whose centers (dot_x * SUBPIXEL_SCALE + SUBPIXEL_HALF) fall inside [x_start_sub, x_end_sub).
    let start_dot = ceil_div_i64(x_start_sub.saturating_sub(SUBPIXEL_HALF), SUBPIXEL_SCALE);
    let end_dot = ceil_div_i64(x_end_sub.saturating_sub(SUBPIXEL_HALF), SUBPIXEL_SCALE);

    if start_dot < end_dot {
        for dot_x in start_dot..end_dot.saturating_add(extra_bold) {
            bitmap.set_dot(dot_x.saturating_sub(min_x), row_idx, true);
        }
    } else if x_end_sub.saturating_sub(x_start_sub) >= MIN_STEM_SPAN_SUB {
        // Prevent single-dot stem dropout on narrow strokes at low DPI (203 dpi).
        let mid_dot = x_start_sub
            .saturating_add(x_end_sub)
            .div_euclid(2 * SUBPIXEL_SCALE);
        for d in 0..=extra_bold {
            bitmap.set_dot(
                mid_dot.saturating_sub(min_x).saturating_add(d),
                row_idx,
                true,
            );
        }
    }
}

#[must_use]
const fn midpoint(a: SubPoint, b: SubPoint) -> SubPoint {
    SubPoint {
        x: a.x.midpoint(b.x),
        y: a.y.midpoint(b.y),
    }
}

#[must_use]
const fn ceil_div_i64(num: i64, den: i64) -> i64 {
    let q = num.div_euclid(den);
    let r = num.rem_euclid(den);
    if r == 0 { q } else { q + 1 }
}

#[must_use]
pub(crate) const fn rounded_div_i128(num: i128, den: i128) -> i128 {
    let abs_den = den.abs();
    let half = abs_den / 2;
    let same_sign = (num >= 0) == (den >= 0);
    let abs_num = num.abs();
    let quot = (abs_num + half) / abs_den;
    if same_sign { quot } else { -quot }
}

/// Computes target em height in sub-dot units (`SUBPIXEL_SCALE` per dot) from `font_size_um`.
#[must_use]
pub(crate) const fn em_sub_from_um(font_size_um: i64, dot_pitch_nm: i64) -> i128 {
    let nm = (font_size_um as i128) * 1_000 * (SUBPIXEL_SCALE as i128);
    rounded_div_i128(nm, dot_pitch_nm as i128)
}

/// Converts a horizontal advance or vertical metric in font units to rounded thermal dots.
#[must_use]
pub(crate) const fn font_units_to_dots_round(
    units: i64,
    font_size_um: i64,
    units_per_em: i64,
    dot_pitch_nm: i64,
) -> i64 {
    let num = (units as i128) * (font_size_um as i128) * 1_000;
    let den = (units_per_em as i128) * (dot_pitch_nm as i128);
    if den == 0 {
        return 0;
    }
    let dots = rounded_div_i128(num, den);
    #[expect(
        clippy::cast_possible_truncation,
        reason = "clamped explicitly to [i64::MIN, i64::MAX] before cast"
    )]
    if dots > i64::MAX as i128 {
        i64::MAX
    } else if dots < i64::MIN as i128 {
        i64::MIN
    } else {
        dots as i64
    }
}
