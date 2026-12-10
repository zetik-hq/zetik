//! Target backend selection, print job configuration, and multi-up sheet layout types.

// Rust guideline compliant 2026-12-09

use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::BackendError;
use crate::rfid::RfidEncodeJob;

/// Standard ISO 216 A4 sheet width in micrometers (`210 mm`).
pub const A4_WIDTH_UM: i64 = 210_000;

/// Standard ISO 216 A4 sheet height in micrometers (`297 mm`).
pub const A4_HEIGHT_UM: i64 = 297_000;

/// Minimum allowed ZPL II media darkness delta (`^MD`).
///
/// Zebra ZPL II specifies media darkness delta values in `-30..=30`.
pub const MIN_DARKNESS: i8 = -30;

/// Maximum allowed ZPL II media darkness delta (`^MD`).
///
/// Zebra ZPL II specifies media darkness delta values in `-30..=30`.
pub const MAX_DARKNESS: i8 = 30;

/// Maximum allowed thermal print speed override in inches per second.
///
/// Industrial thermal print heads support speeds up to 14 inches per second.
pub const MAX_PRINT_SPEED: u8 = 14;

/// Target printer language or document format supported by `zetik-backends`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BackendTarget {
    /// Zebra Programming Language II (ZPL II).
    Zpl2,
    /// TSC / Printronix TSPL2 thermal language.
    Tspl2,
    /// Sato Barcode Printer Language (SBPL).
    Sbpl,
    /// Honeywell / Datamax Programming Language (DPL).
    Dpl,
    /// Archival vector PDF/A-2b document format (ISO 19005-2).
    PdfA2b,
}

impl BackendTarget {
    /// Every backend target, in declaration order.
    ///
    /// Contract fixtures shared with Studio iterate this list, so a new target
    /// must be added here; the exhaustive match below fails to compile until it is.
    pub const ALL: [Self; 5] = [Self::Zpl2, Self::Tspl2, Self::Sbpl, Self::Dpl, Self::PdfA2b];

    /// Returns the canonical lowercase identifier for this backend target.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zpl2 => "zpl2",
            Self::Tspl2 => "tspl2",
            Self::Sbpl => "sbpl",
            Self::Dpl => "dpl",
            Self::PdfA2b => "pdf_a2b",
        }
    }

    /// Whether this target drives an RFID encoder that writes the EPC.
    ///
    /// PDF/A-2b has no encoder, so its RFID job is ignored.
    #[must_use]
    pub const fn encodes_rfid(self) -> bool {
        !matches!(self, Self::PdfA2b)
    }

    /// Whether this target can read a tag back after writing it.
    ///
    /// Only ZPL II reports the written EPC and TID (`^HV`). TSPL2, SBPL and
    /// DPL rely on the printer's own retry and VOID.
    #[must_use]
    pub const fn supports_rfid_read_back(self) -> bool {
        matches!(self, Self::Zpl2)
    }

    /// Whether this target can lock the EPC bank behind an access password.
    #[must_use]
    pub const fn supports_rfid_lock(self) -> bool {
        matches!(self, Self::Zpl2)
    }
}

/// Compile-time guard: adding a `BackendTarget` variant breaks this match, which
/// is the reminder to extend `BackendTarget::ALL` as well.
const _: () = {
    const fn guard(target: BackendTarget) {
        match target {
            BackendTarget::Zpl2
            | BackendTarget::Tspl2
            | BackendTarget::Sbpl
            | BackendTarget::Dpl
            | BackendTarget::PdfA2b => {}
        }
    }
    guard(BackendTarget::Zpl2);
};

impl FromStr for BackendTarget {
    type Err = BackendError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "zpl" | "zpl2" | "zpl_2" | "zplii" => Ok(Self::Zpl2),
            "tspl" | "tspl2" | "tspl_2" => Ok(Self::Tspl2),
            "sbpl" | "sato" => Ok(Self::Sbpl),
            "dpl" | "datamax" => Ok(Self::Dpl),
            "pdf" | "pdfa" | "pdf_a2b" | "pdfa2b" | "pdf/a-2b" => Ok(Self::PdfA2b),
            other => Err(BackendError::InvalidJobConfig {
                reason: format!("unknown backend target '{other}'"),
            }),
        }
    }
}

/// Multi-up laser sheet layout configuration for the vector `PDF/A-2b` backend.
///
/// All physical dimensions are expressed in integer micrometers (`i64`) so sheet
/// grids remain deterministic across platforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SheetLayout {
    /// Physical sheet width in micrometers (defaults to [`A4_WIDTH_UM`]).
    pub page_width_um: i64,
    /// Physical sheet height in micrometers (defaults to [`A4_HEIGHT_UM`]).
    pub page_height_um: i64,
    /// Number of label columns across the sheet (`>= 1`).
    pub columns: u32,
    /// Number of label rows down the sheet (`>= 1`).
    pub rows: u32,
    /// Left margin from the sheet edge to the first column in micrometers.
    pub margin_left_um: i64,
    /// Top margin from the sheet edge to the first row in micrometers.
    pub margin_top_um: i64,
    /// Horizontal pitch between adjacent column origins in micrometers.
    pub pitch_x_um: i64,
    /// Vertical pitch between adjacent row origins in micrometers.
    pub pitch_y_um: i64,
}

impl Default for SheetLayout {
    fn default() -> Self {
        Self {
            page_width_um: A4_WIDTH_UM,
            page_height_um: A4_HEIGHT_UM,
            columns: 2,
            rows: 4,
            margin_left_um: 5_000,
            margin_top_um: 8_500,
            pitch_x_um: 100_000,
            pitch_y_um: 70_000,
        }
    }
}

impl SheetLayout {
    /// Validates that sheet dimensions, grid counts, margins, and pitches are sensible.
    ///
    /// # Errors
    /// Returns [`BackendError::InvalidJobConfig`] if any dimension or count is invalid.
    pub fn validate(&self) -> Result<(), BackendError> {
        if self.page_width_um <= 0 || self.page_height_um <= 0 {
            return Err(BackendError::InvalidJobConfig {
                reason: "sheet page_width_um and page_height_um must be positive".to_owned(),
            });
        }
        if self.columns == 0 || self.rows == 0 {
            return Err(BackendError::InvalidJobConfig {
                reason: "sheet columns and rows must both be at least 1".to_owned(),
            });
        }
        if self.margin_left_um < 0 || self.margin_top_um < 0 {
            return Err(BackendError::InvalidJobConfig {
                reason: "sheet margins must be non-negative".to_owned(),
            });
        }
        if self.pitch_x_um <= 0 || self.pitch_y_um <= 0 {
            return Err(BackendError::InvalidJobConfig {
                reason: "sheet pitch_x_um and pitch_y_um must be positive".to_owned(),
            });
        }
        Ok(())
    }
}

/// Rectangle of red ink already printed on preprinted label stock, in micrometers.
///
/// Coordinates use the label origin of the IR canvas, before orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreprintedSlot {
    /// Left edge of the preprinted red frame in micrometers.
    pub x_um: i64,
    /// Top edge of the preprinted red frame in micrometers.
    pub y_um: i64,
    /// Width of the preprinted red frame in micrometers (`> 0`).
    pub width_um: i64,
    /// Height of the preprinted red frame in micrometers (`> 0`).
    pub height_um: i64,
}

/// How a thermal target prints labels that carry spot-red ink.
///
/// Thermal printers have one black ribbon, so red needs either a second print
/// head or media with the red already printed. The PDF/A-2b target always prints
/// red in color and ignores this setting.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode")]
#[non_exhaustive]
pub enum BicolorMode {
    /// Single black head: a spot-red layer fails with
    /// [`BackendError::UnsupportedFeature`] instead of printing in black.
    #[default]
    Monochrome,
    /// Two synchronized heads: the stream carries the black plane, then the red plane.
    DualHead,
    /// Red ink is preprinted on the stock: only the black plane is printed, after
    /// every spot-red layer is checked against the declared slots.
    PreprintedStock {
        /// Red frames printed on the stock.
        slots: Vec<PreprintedSlot>,
    },
}

/// Hardware execution parameters kept separate from printer-agnostic [`zetik_ir::LabelDocument`].
///
/// Passed to [`compile`](crate::compile) to control copy counts, print speed, burn darkness,
/// physical registration offsets, full-raster fallback, and optional PDF/A sheet imposition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintJobConfig {
    /// Number of identical copies to print for each quantized label (`>= 1`).
    pub copies: u32,
    /// Optional print speed override in inches per second (`1..=14`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<u8>,
    /// Optional thermal darkness delta (`-30..=30`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub darkness: Option<i8>,
    /// Horizontal origin offset in integer micrometers (`i64`).
    #[serde(default)]
    pub offset_x_um: i64,
    /// Vertical origin offset in integer micrometers (`i64`).
    #[serde(default)]
    pub offset_y_um: i64,
    /// Emit a single compressed 1-bit raster frame per page instead of native commands.
    #[serde(default)]
    pub force_full_raster: bool,
    /// Optional A4 multi-up sheet layout consumed by the `PDF/A-2b` backend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_layout: Option<SheetLayout>,
    /// Optional RFID encode job for the tag inlaid in this label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rfid: Option<RfidEncodeJob>,
    /// How a thermal target prints spot-red layers (defaults to monochrome).
    #[serde(default, skip_serializing_if = "BicolorMode::is_monochrome")]
    pub bicolor: BicolorMode,
}

impl BicolorMode {
    /// Whether this is the default single-head mode.
    #[must_use]
    pub const fn is_monochrome(&self) -> bool {
        matches!(self, Self::Monochrome)
    }
}

impl Default for PrintJobConfig {
    fn default() -> Self {
        Self {
            copies: 1,
            speed: None,
            darkness: None,
            offset_x_um: 0,
            offset_y_um: 0,
            force_full_raster: false,
            sheet_layout: None,
            rfid: None,
            bicolor: BicolorMode::Monochrome,
        }
    }
}

impl PrintJobConfig {
    /// Validates all job configuration fields before compiling printer output.
    ///
    /// # Errors
    /// Returns [`BackendError::InvalidJobConfig`] if `copies` is zero, `speed` or `darkness`
    /// is outside supported printer bounds, or `sheet_layout` fails validation.
    pub fn validate(&self) -> Result<(), BackendError> {
        if self.copies == 0 {
            return Err(BackendError::InvalidJobConfig {
                reason: "copies must be at least 1".to_owned(),
            });
        }
        if let Some(speed) = self.speed
            && (speed == 0 || speed > MAX_PRINT_SPEED)
        {
            return Err(BackendError::InvalidJobConfig {
                reason: format!("speed must be within 1..={MAX_PRINT_SPEED}, got {speed}"),
            });
        }
        if let Some(darkness) = self.darkness
            && !(MIN_DARKNESS..=MAX_DARKNESS).contains(&darkness)
        {
            return Err(BackendError::InvalidJobConfig {
                reason: format!(
                    "darkness must be within {MIN_DARKNESS}..={MAX_DARKNESS}, got {darkness}"
                ),
            });
        }
        if let Some(layout) = &self.sheet_layout {
            layout.validate()?;
        }
        if let Some(rfid) = &self.rfid {
            rfid.validate()?;
            if self.copies != 1 {
                return Err(BackendError::InvalidJobConfig {
                    reason: format!(
                        "an rfid job encodes one tag, so copies must be 1, got {}",
                        self.copies
                    ),
                });
            }
        }
        if let BicolorMode::PreprintedStock { slots } = &self.bicolor {
            if slots.is_empty() {
                return Err(BackendError::InvalidJobConfig {
                    reason: "preprinted stock must declare at least one red slot".to_owned(),
                });
            }
            if slots
                .iter()
                .any(|slot| slot.width_um <= 0 || slot.height_um <= 0)
            {
                return Err(BackendError::InvalidJobConfig {
                    reason: "preprinted slot width_um and height_um must be positive".to_owned(),
                });
            }
        }
        Ok(())
    }
}
