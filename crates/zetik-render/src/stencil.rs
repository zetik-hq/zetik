//! Built-in B3 Swiss Stencil 1-bit monochrome thermal self-test monogram.

// Rust guideline compliant 2026-10-09

use crate::asset::{AssetResolver, ResolvedAsset};
use crate::bitmap::Bitmap1Bit;
use crate::error::RenderError;
use crate::geometry::{DotPoint, DotRect};
use crate::profile::ThermalHeadProfile;

/// Canonical asset URI for the built-in B3 Swiss Stencil thermal self-test monogram.
pub const BUILTIN_B3_STENCIL_URI: &str = "builtin://zetik-b3-stencil";

/// Default physical side length (`24 mm = 24,000 µm`) for [`render_b3_stencil_for_profile`].
///
/// Snaps cleanly to `192x192` dots at 203 dpi, `283x283` dots at 300 dpi, and
/// `567x567` dots at 600 dpi for industrial thermal optical calibration.
pub const B3_STENCIL_DEFAULT_SIZE_UM: i64 = 24_000;

/// Built-in [`AssetResolver`] serving Zetik internal self-test assets without I/O.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinAssetResolver {
    profile: ThermalHeadProfile,
}

impl BuiltinAssetResolver {
    /// Creates a [`BuiltinAssetResolver`] targeting `profile` for default built-in sizing.
    #[must_use]
    pub const fn new(profile: ThermalHeadProfile) -> Self {
        Self { profile }
    }

    /// Returns the thermal head profile configured on this resolver.
    #[must_use]
    pub const fn profile(self) -> ThermalHeadProfile {
        self.profile
    }
}

impl Default for BuiltinAssetResolver {
    fn default() -> Self {
        Self::new(ThermalHeadProfile::Dpi300)
    }
}

impl AssetResolver for BuiltinAssetResolver {
    fn resolve(&self, asset_ref: &str) -> Result<Option<ResolvedAsset>, RenderError> {
        if asset_ref == BUILTIN_B3_STENCIL_URI {
            let bitmap = render_b3_stencil_for_profile(self.profile)?;
            return Ok(Some(ResolvedAsset::Bitmap1Bit(bitmap)));
        }
        Ok(None)
    }
}

/// Renders the B3 Swiss Stencil self-test monogram at the default size for `profile`.
///
/// # Errors
/// Returns [`RenderError`] if nanometer quantization overflows or bitmap allocation fails.
pub fn render_b3_stencil_for_profile(
    profile: ThermalHeadProfile,
) -> Result<Bitmap1Bit, RenderError> {
    let side_i64 = profile.um_to_dots_round(B3_STENCIL_DEFAULT_SIZE_UM)?.max(1);
    let side = u32::try_from(side_i64).map_err(|_| RenderError::ArithmeticOverflow)?;
    render_b3_stencil(side, side)
}

/// Renders the 1-bit monochrome B3 Swiss Stencil self-test monogram at exact dot dimensions.
///
/// Draws a Swiss-stencil outer calibration frame with midpoint stencil bridges, a bold
/// geometric `Z` monogram, and corner optical registration marks using pure `i64` math.
///
/// # Errors
/// Returns [`RenderError::InvalidBitmapDimensions`] if `width_dots` or `height_dots` is
/// zero or exceeds [`MAX_BITMAP_DOTS`](crate::MAX_BITMAP_DOTS).
pub fn render_b3_stencil(width_dots: u32, height_dots: u32) -> Result<Bitmap1Bit, RenderError> {
    let mut bmp = Bitmap1Bit::new(width_dots, height_dots)?;

    let w = i64::from(width_dots);
    let h = i64::from(height_dots);
    let s = w.min(h);
    let ox = (w - s) / 2;
    let oy = (h - s) / 2;

    if s < 5 {
        bmp.fill_rect(DotRect::new(ox, oy, s, s), true);
        return Ok(bmp);
    }

    // 1. Outer Swiss stencil border frame with 4 midpoint stencil bridge cuts.
    let border = (s / 14).max(1);
    bmp.draw_shape_box(DotRect::new(ox, oy, s, s), border, 0, false);

    let bridge = (s / 16).max(1);
    let mid_x = ox + (s - bridge) / 2;
    let mid_y = oy + (s - bridge) / 2;
    // Top & bottom midpoint cuts
    bmp.fill_rect(DotRect::new(mid_x, oy, bridge, border), false);
    bmp.fill_rect(DotRect::new(mid_x, oy + s - border, bridge, border), false);
    // Left & right midpoint cuts
    bmp.fill_rect(DotRect::new(ox, mid_y, border, bridge), false);
    bmp.fill_rect(DotRect::new(ox + s - border, mid_y, border, bridge), false);

    // 2. Inner geometric Z monogram with Swiss stencil proportions.
    let pad = (s * 22 / 100).max(border + 2);
    let inner_size = s - pad * 2;
    if inner_size >= 3 {
        let ix = ox + pad;
        let iy = oy + pad;
        let bar = (inner_size * 22 / 100).max(1);

        // Top horizontal bar
        bmp.fill_rect(DotRect::new(ix, iy, inner_size, bar), true);
        // Bottom horizontal bar
        bmp.fill_rect(
            DotRect::new(ix, iy + inner_size - bar, inner_size, bar),
            true,
        );

        // Bold diagonal slash from top-right to bottom-left
        let half_bar = bar / 2;
        let start = DotPoint::new(ix + inner_size - 1 - half_bar, iy + half_bar);
        let end = DotPoint::new(ix + half_bar, iy + inner_size - 1 - half_bar);
        bmp.draw_line(start, end, bar);

        // Swiss stencil hairline cuts separating horizontal bars from the diagonal body
        let gap = (bar / 4).max(1);
        if inner_size >= bar * 3 + gap * 2 {
            bmp.fill_rect(DotRect::new(ix, iy + bar, inner_size / 3, gap), false);
            bmp.fill_rect(
                DotRect::new(
                    ix + inner_size - inner_size / 3,
                    iy + inner_size - bar - gap,
                    inner_size / 3,
                    gap,
                ),
                false,
            );
        }
    }

    // 3. Corner thermal calibration registration ticks (verifies head alignment & resistor health).
    let tick_inset = border + (s / 24).max(1);
    let tick_len = (s / 18).max(1);
    let tick_thick = (border / 2).max(1);
    if tick_inset * 2 + tick_len * 2 < s {
        // Top-left & bottom-right L-ticks
        bmp.fill_rect(
            DotRect::new(ox + tick_inset, oy + tick_inset, tick_len, tick_thick),
            true,
        );
        bmp.fill_rect(
            DotRect::new(ox + tick_inset, oy + tick_inset, tick_thick, tick_len),
            true,
        );
        bmp.fill_rect(
            DotRect::new(
                ox + s - tick_inset - tick_len,
                oy + s - tick_inset - tick_thick,
                tick_len,
                tick_thick,
            ),
            true,
        );
        bmp.fill_rect(
            DotRect::new(
                ox + s - tick_inset - tick_thick,
                oy + s - tick_inset - tick_len,
                tick_thick,
                tick_len,
            ),
            true,
        );
    }

    Ok(bmp)
}
