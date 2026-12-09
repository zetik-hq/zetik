//! Optional RFID/EPC encoding metadata for `LabelDocument` v1.0 and v1.1.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Deserializer, Serialize, de};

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
    /// EPC filter value (`0`–`7`) telling readers pallets from units (IR 1.1).
    ///
    /// Defaults to `0` and is omitted from canonical JSON when `0`, so IR 1.0
    /// documents keep their `commit_id`.
    #[serde(
        default,
        skip_serializing_if = "is_zero",
        deserialize_with = "deserialize_filter_value"
    )]
    pub filter_value: u8,
    /// Whether the edge write-locks the EPC bank with a per-tag access password (IR 1.1).
    ///
    /// Defaults to `false` and is omitted from canonical JSON when `false`, so
    /// unlocked documents keep their `commit_id`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub lock_epc: bool,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes the field by reference"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// Highest EPC filter value (3-bit field, GS1 TDS 2.3).
pub const MAX_RFID_FILTER_VALUE: u8 = 7;

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes the field by reference"
)]
fn is_zero(value: &u8) -> bool {
    *value == 0
}

fn deserialize_filter_value<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    let value = u8::deserialize(deserializer)?;
    if value > MAX_RFID_FILTER_VALUE {
        return Err(de::Error::custom(format!(
            "rfid.filter_value {value} exceeds {MAX_RFID_FILTER_VALUE}"
        )));
    }
    Ok(value)
}
