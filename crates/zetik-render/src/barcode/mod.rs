//! Pure-Rust 1D/2D barcode encoders, smart Dot-Snapping, Quiet Zone redistribution, and rasterization.

// Rust guideline compliant 2026-10-09

mod layout;
mod linear;
mod matrix;

use serde::{Deserialize, Serialize};

#[doc(inline)]
pub use layout::snap_barcode_module_dots;
pub(crate) use layout::{
    quantize_barcode_1d, quantize_barcode_2d, rasterize_barcode_1d, rasterize_barcode_2d,
};
#[doc(inline)]
pub use linear::{
    encode_code128_b, encode_code128_raw, encode_ean13, encode_gs1_128, encode_itf14,
};
#[doc(inline)]
pub use matrix::{
    encode_datamatrix_raw, encode_gs1_datamatrix, encode_gs1_digital_link_qr, encode_qr_raw,
};

/// Encoded 1D linear barcode module pattern excluding Quiet Zones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinearBarcodeSymbol {
    /// Encoded bar/space pattern (`true` = black bar, `false` = white space).
    pub modules: Vec<bool>,
    /// Canonical encoded payload string.
    pub payload: String,
    /// Human Readable Interpretation string for display beneath the bars.
    pub hri: String,
}

/// Encoded 2D matrix barcode module pattern excluding Quiet Zones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatrixBarcodeSymbol {
    /// Matrix width in logical modules (columns).
    pub cols: u32,
    /// Matrix height in logical modules (rows).
    pub rows: u32,
    /// Row-major module grid (`true` = black module, `false` = white module).
    pub modules: Vec<bool>,
    /// Canonical encoded payload string.
    pub payload: String,
}

/// Result of smart `floor`-to-`ceil` thermal Dot-Snapping for a barcode module width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleSnapResult {
    /// Final integer module width in thermal dots.
    pub module_dots: i64,
    /// Initial `floor` dot count before any normative promotion.
    pub floor_dots: i64,
    /// Whether the module width was promoted from `floor` to `ceil` (`floor + 1`).
    pub promoted_to_ceil: bool,
    /// Physical module width in nanometers (`module_dots * dot_pitch_nm`).
    pub physical_nm: i64,
}
