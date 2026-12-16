//! Exact integer-micrometer thermal printhead odometer and preventive wear alerts.

// Rust guideline compliant 2026-12-08

use serde::{Deserialize, Serialize};

use crate::error::SpoolError;

/// Micrometers per millimeter.
const UM_PER_MM: i64 = 1_000;

/// Default Amber wear alert threshold (80% of rated head life).
pub const DEFAULT_AMBER_THRESHOLD_PCT: u8 = 80;

/// Default Red wear alert threshold (95% of rated head life).
pub const DEFAULT_RED_THRESHOLD_PCT: u8 = 95;

/// Preventive maintenance wear severity for a thermal printhead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WearAlertLevel {
    /// Wear is below the Amber threshold.
    Normal,
    /// Wear reached the preventive Amber threshold.
    Amber,
    /// Wear reached the critical Red replacement threshold.
    Red,
}

/// Configurable percentage thresholds for preventive printhead wear alerts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WearThresholds {
    /// Percentage of `head_limit_mm` that triggers an Amber alert.
    amber_pct: u8,
    /// Percentage of `head_limit_mm` that triggers a Red alert.
    red_pct: u8,
}

impl WearThresholds {
    /// Default industrial thresholds (Amber at 80%, Red at 95%).
    pub const DEFAULT: Self = Self {
        amber_pct: DEFAULT_AMBER_THRESHOLD_PCT,
        red_pct: DEFAULT_RED_THRESHOLD_PCT,
    };

    /// Creates validated wear alert thresholds.
    ///
    /// # Errors
    /// Returns [`SpoolError::InvalidConfig`] when `amber_pct == 0`,
    /// `red_pct > 100`, or `amber_pct >= red_pct`.
    pub fn new(amber_pct: u8, red_pct: u8) -> Result<Self, SpoolError> {
        if amber_pct == 0 || red_pct > 100 || amber_pct >= red_pct {
            return Err(SpoolError::InvalidConfig(format!(
                "wear thresholds must satisfy 0 < amber ({amber_pct}) < red ({red_pct}) <= 100"
            )));
        }
        Ok(Self { amber_pct, red_pct })
    }

    /// Returns the Amber alert threshold percentage.
    #[must_use]
    pub const fn amber_pct(self) -> u8 {
        self.amber_pct
    }

    /// Returns the Red alert threshold percentage.
    #[must_use]
    pub const fn red_pct(self) -> u8 {
        self.red_pct
    }
}

impl Default for WearThresholds {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Linear thermal printhead odometer tracked in exact integer micrometers.
///
/// Accumulates `canvas.height_um + gap_um` per printed label without
/// floating-point arithmetic or millimeter truncation drift.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadOdometer {
    total_um: i64,
    head_limit_mm: i64,
    thresholds: WearThresholds,
    level: WearAlertLevel,
}

impl HeadOdometer {
    /// Creates a new printhead odometer at zero wear.
    ///
    /// # Errors
    /// Returns [`SpoolError::InvalidMeasurement`] if `head_limit_mm <= 0` or
    /// converting `head_limit_mm` to micrometers overflows `i64`.
    pub fn new(head_limit_mm: i64, thresholds: WearThresholds) -> Result<Self, SpoolError> {
        if head_limit_mm <= 0 {
            return Err(SpoolError::InvalidMeasurement(format!(
                "head_limit_mm must be positive, got {head_limit_mm}"
            )));
        }
        if head_limit_mm.checked_mul(UM_PER_MM).is_none() {
            return Err(SpoolError::InvalidMeasurement(format!(
                "head_limit_mm {head_limit_mm} overflows micrometer representation"
            )));
        }
        Ok(Self {
            total_um: 0,
            head_limit_mm,
            thresholds,
            level: WearAlertLevel::Normal,
        })
    }

    /// Records one printed label and returns any newly crossed alert level.
    ///
    /// Adds `height_um + gap_um` in exact integer micrometers and evaluates
    /// threshold crossings using `i128` cross-multiplication.
    ///
    /// # Errors
    /// Returns [`SpoolError::InvalidMeasurement`] if `height_um < 0`,
    /// `gap_um < 0`, or the sum overflows `i64`.
    pub fn record_label(
        &mut self,
        height_um: i64,
        gap_um: i64,
    ) -> Result<Option<WearAlertLevel>, SpoolError> {
        if height_um < 0 || gap_um < 0 {
            return Err(SpoolError::InvalidMeasurement(format!(
                "label height_um ({height_um}) and gap_um ({gap_um}) must be non-negative"
            )));
        }
        let step_um = height_um
            .checked_add(gap_um)
            .ok_or_else(|| SpoolError::InvalidMeasurement("label step overflow".to_owned()))?;
        self.total_um = self.total_um.checked_add(step_um).ok_or_else(|| {
            SpoolError::InvalidMeasurement("odometer total_um overflow".to_owned())
        })?;

        let next_level = self.compute_level();
        if next_level > self.level {
            self.level = next_level;
            Ok(Some(next_level))
        } else {
            Ok(None)
        }
    }

    /// Returns total accumulated printhead travel in integer micrometers.
    #[must_use]
    pub const fn total_um(&self) -> i64 {
        self.total_um
    }

    /// Returns accumulated printhead travel in whole millimeters.
    #[must_use]
    pub const fn head_odometer_mm(&self) -> i64 {
        self.total_um / UM_PER_MM
    }

    /// Returns the rated printhead lifetime limit in millimeters.
    #[must_use]
    pub const fn head_limit_mm(&self) -> i64 {
        self.head_limit_mm
    }

    /// Returns the configured preventive wear alert thresholds.
    #[must_use]
    pub const fn thresholds(&self) -> WearThresholds {
        self.thresholds
    }

    /// Returns the current preventive wear alert level.
    #[must_use]
    pub const fn wear_level(&self) -> WearAlertLevel {
        self.level
    }

    /// Returns integer wear percentage in basis points (10000 = 100.00%).
    #[must_use]
    pub fn wear_basis_points(&self) -> u32 {
        let limit_um = i128::from(self.head_limit_mm) * i128::from(UM_PER_MM);
        let bps = (i128::from(self.total_um) * 10_000) / limit_um;
        u32::try_from(bps).unwrap_or(u32::MAX)
    }

    fn compute_level(&self) -> WearAlertLevel {
        let limit_um = i128::from(self.head_limit_mm) * i128::from(UM_PER_MM);
        let scaled_total = i128::from(self.total_um) * 100;
        if scaled_total >= limit_um * i128::from(self.thresholds.red_pct) {
            WearAlertLevel::Red
        } else if scaled_total >= limit_um * i128::from(self.thresholds.amber_pct) {
            WearAlertLevel::Amber
        } else {
            WearAlertLevel::Normal
        }
    }
}
