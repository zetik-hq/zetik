//! Optional RFID/EPC encoding metadata for `LabelDocument` v1.0.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};

/// Supported UHF RFID/EPC encoding schemes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RfidScheme {
    /// GS1 Serial Shipping Container Code 96-bit EPC (`sscc_96`).
    #[serde(rename = "sscc_96")]
    Sscc96,
    /// GS1 Serialized Global Trade Item Number 96-bit EPC (`sgtin_96`).
    #[serde(rename = "sgtin_96")]
    Sgtin96,
    /// Raw hexadecimal EPC memory bank payload (`raw_hex`).
    #[serde(rename = "raw_hex")]
    RawHex,
}

impl RfidScheme {
    /// Returns the canonical `snake_case` wire representation of this RFID scheme.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sscc96 => "sscc_96",
            Self::Sgtin96 => "sgtin_96",
            Self::RawHex => "raw_hex",
        }
    }
}

/// Optional RFID encoding and verification configuration attached to a `LabelDocument`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RfidConfig {
    /// Target EPC/RFID encoding scheme.
    pub scheme: RfidScheme,
    /// Optional GS1 company prefix required by `sscc_96` and `sgtin_96` encodings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gs1_company_prefix: Option<String>,
    /// DSL expression producing the serial or raw hex payload to encode.
    pub serial_expr: String,
    /// Whether the printer must read back and verify the transponder after encoding.
    #[serde(default)]
    pub verify_after_write: bool,
    /// Whether the printer must overprint a void pattern when RFID encoding fails.
    #[serde(default)]
    pub void_pattern_on_fail: bool,
}
