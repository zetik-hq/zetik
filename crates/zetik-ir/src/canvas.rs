//! Physical label media canvas geometry and orientation types.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// Physical printing media stock type for a label canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaType {
    /// Heat-sensitive direct thermal media requiring no ribbon.
    DirectThermal,
    /// Thermal transfer media printed with wax, resin, or wax-resin ribbon.
    ThermalTransfer,
    /// Continuous film stock without pre-cut inter-label gaps.
    ContinuousFilm,
    /// Die-cut label stock with pre-printed red/black GHS hazard diamonds.
    DieCutBicolorGhs,
}

impl MediaType {
    /// Returns the canonical `snake_case` wire representation of this media type.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DirectThermal => "direct_thermal",
            Self::ThermalTransfer => "thermal_transfer",
            Self::ContinuousFilm => "continuous_film",
            Self::DieCutBicolorGhs => "die_cut_bicolor_ghs",
        }
    }
}

/// Clockwise rotation angle in degrees for a canvas or layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Orientation {
    /// Unrotated (`0` degrees).
    #[default]
    Deg0,
    /// Rotated `90` degrees clockwise.
    Deg90,
    /// Rotated `180` degrees clockwise.
    Deg180,
    /// Rotated `270` degrees clockwise.
    Deg270,
}

impl Orientation {
    /// Returns the rotation angle in integer degrees (`0`, `90`, `180`, or `270`).
    #[must_use]
    pub const fn degrees(self) -> u16 {
        match self {
            Self::Deg0 => 0,
            Self::Deg90 => 90,
            Self::Deg180 => 180,
            Self::Deg270 => 270,
        }
    }
}

impl Serialize for Orientation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u16(self.degrees())
    }
}

impl<'de> Deserialize<'de> for Orientation {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let deg = u16::deserialize(deserializer)?;
        match deg {
            0 => Ok(Self::Deg0),
            90 => Ok(Self::Deg90),
            180 => Ok(Self::Deg180),
            270 => Ok(Self::Deg270),
            other => Err(de::Error::custom(format!(
                "invalid orientation {other}: expected one of 0, 90, 180, 270"
            ))),
        }
    }
}

/// Physical dimensions and stock configuration of a label canvas in integer micrometers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Canvas {
    /// Label width in micrometers (`µm`).
    pub width_um: i64,
    /// Label height in micrometers (`µm`).
    pub height_um: i64,
    /// Corner radius in micrometers (`µm`), or `0` for square corners.
    #[serde(default)]
    pub corner_radius_um: i64,
    /// Inter-label web gap in micrometers (`µm`), or `0` for continuous film.
    #[serde(default)]
    pub gap_um: i64,
    /// Physical media stock type.
    pub media_type: MediaType,
    /// Base canvas rotation in integer degrees (`0`, `90`, `180`, `270`).
    #[serde(default)]
    pub orientation: Orientation,
}
