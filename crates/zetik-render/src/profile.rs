//! Physical thermal print-head profiles and integer nanometer Dot-Snapping math.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};

use crate::error::RenderError;

/// Exact number of nanometers in one international inch (`25.4 mm`).
///
/// Defined by the international yard and pound agreement (`1 inch = 25.4 mm` exactly).
pub const NM_PER_INCH: i64 = 25_400_000;

/// Exact number of nanometers in one micrometer (`1 µm = 1,000 nm`).
pub const NM_PER_UM: i64 = 1_000;

/// Physical dot pitch in nanometers for a 203 dpi (8 dots/mm) thermal print head.
///
/// Standard industrial 203 dpi heads use a 1/8 mm = `125_000 nm` physical resistor pitch.
pub const PITCH_203_DPI_NM: i64 = 125_000;

/// Physical dot pitch in nanometers for a 300 dpi thermal print head.
///
/// Rounded to the nearest integer nanometer from `25_400_000 / 300 = 84_666.666... nm`
/// (12 dots/mm nominal).
pub const PITCH_300_DPI_NM: i64 = 84_667;

/// Physical dot pitch in nanometers for a 600 dpi thermal print head.
///
/// Rounded to the nearest integer nanometer from `25_400_000 / 600 = 42_333.333... nm`
/// (24 dots/mm nominal).
pub const PITCH_600_DPI_NM: i64 = 42_333;

/// Physical thermal print-head profile defining exact integer nanometer dot pitch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalHeadProfile {
    /// 203 dpi thermal print head (`125_000 nm` pitch, 8 dots/mm).
    Dpi203,
    /// 300 dpi thermal print head (`84_667 nm` pitch, 12 dots/mm nominal).
    Dpi300,
    /// 600 dpi thermal print head (`42_333 nm` pitch, 24 dots/mm nominal).
    Dpi600,
}

impl ThermalHeadProfile {
    /// Returns the nominal dots-per-inch resolution of this thermal head.
    #[must_use]
    pub const fn dpi(self) -> u16 {
        match self {
            Self::Dpi203 => 203,
            Self::Dpi300 => 300,
            Self::Dpi600 => 600,
        }
    }

    /// Returns the physical dot pitch in integer nanometers.
    #[must_use]
    pub const fn dot_pitch_nm(self) -> i64 {
        match self {
            Self::Dpi203 => PITCH_203_DPI_NM,
            Self::Dpi300 => PITCH_300_DPI_NM,
            Self::Dpi600 => PITCH_600_DPI_NM,
        }
    }

    /// Returns the nominal integer dots per millimeter (`8`, `12`, or `24`).
    #[must_use]
    pub const fn dots_per_mm_nominal(self) -> u16 {
        match self {
            Self::Dpi203 => 8,
            Self::Dpi300 => 12,
            Self::Dpi600 => 24,
        }
    }

    /// Converts micrometers to integer thermal dots using mathematical floor division.
    ///
    /// Uses 128-bit intermediate arithmetic so large micrometer values never overflow
    /// before division.
    ///
    /// # Errors
    /// Returns [`RenderError::ArithmeticOverflow`] if the result cannot fit in `i64`.
    pub fn um_to_dots_floor(self, um: i64) -> Result<i64, RenderError> {
        let nm = i128::from(um) * i128::from(NM_PER_UM);
        let pitch = i128::from(self.dot_pitch_nm());
        let dots = nm.div_euclid(pitch);
        i64::try_from(dots).map_err(|_| RenderError::ArithmeticOverflow)
    }

    /// Converts micrometers to integer thermal dots using mathematical ceiling division.
    ///
    /// Uses 128-bit intermediate arithmetic so large micrometer values never overflow
    /// before division.
    ///
    /// # Errors
    /// Returns [`RenderError::ArithmeticOverflow`] if the result cannot fit in `i64`.
    pub fn um_to_dots_ceil(self, um: i64) -> Result<i64, RenderError> {
        let nm = i128::from(um) * i128::from(NM_PER_UM);
        let pitch = i128::from(self.dot_pitch_nm());
        let quot = nm.div_euclid(pitch);
        let rem = nm.rem_euclid(pitch);
        let dots = if rem == 0 { quot } else { quot + 1 };
        i64::try_from(dots).map_err(|_| RenderError::ArithmeticOverflow)
    }

    /// Converts micrometers to the nearest integer thermal dot (half away from zero).
    ///
    /// Quantizes `25_400 µm` (1 inch) to exact `203`, `300`, and `600` dots across
    /// the three thermal head profiles.
    ///
    /// # Errors
    /// Returns [`RenderError::ArithmeticOverflow`] if the result cannot fit in `i64`.
    pub fn um_to_dots_round(self, um: i64) -> Result<i64, RenderError> {
        let nm = i128::from(um) * i128::from(NM_PER_UM);
        let pitch = i128::from(self.dot_pitch_nm());
        let half = pitch / 2;
        let dots = if nm >= 0 {
            (nm + half) / pitch
        } else {
            -(((-nm) + half) / pitch)
        };
        i64::try_from(dots).map_err(|_| RenderError::ArithmeticOverflow)
    }

    /// Converts integer thermal dots back to physical nanometers.
    ///
    /// # Errors
    /// Returns [`RenderError::ArithmeticOverflow`] if `dots * dot_pitch_nm()` overflows `i64`.
    pub fn dots_to_nm(self, dots: i64) -> Result<i64, RenderError> {
        dots.checked_mul(self.dot_pitch_nm())
            .ok_or(RenderError::ArithmeticOverflow)
    }

    /// Snaps a non-negative stroke width in micrometers to integer thermal dots.
    ///
    /// A zero stroke maps to `0` dots; any positive stroke maps to at least `1` dot
    /// so thin borders never disappear on lower-DPI print heads.
    ///
    /// # Errors
    /// Returns [`RenderError::InvalidGeometry`] when `stroke_um` is negative, or
    /// [`RenderError::ArithmeticOverflow`] on overflow.
    pub fn snap_stroke_dots(self, stroke_um: i64) -> Result<i64, RenderError> {
        if stroke_um < 0 {
            return Err(RenderError::InvalidGeometry {
                layer_id: "stroke".to_owned(),
                reason: format!("stroke_um must be non-negative, got {stroke_um}"),
            });
        }
        if stroke_um == 0 {
            return Ok(0);
        }
        let snapped = self.um_to_dots_round(stroke_um)?;
        Ok(snapped.max(1))
    }
}
