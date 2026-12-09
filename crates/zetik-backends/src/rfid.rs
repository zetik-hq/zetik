//! Per-label RFID encode job consumed by backends that drive a UHF Gen2 encoder.

// Rust guideline compliant 2026-10-09

use std::fmt;
use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::error::BackendError;

/// Default number of tags a printer tries before it strikes the label as VOID.
pub const DEFAULT_RFID_MAX_ATTEMPTS: u8 = 3;

/// Highest encode attempt count accepted by Zebra `^RS` (`1..=10`).
pub const MAX_RFID_ATTEMPTS: u8 = 10;

/// Longest EPC bank payload accepted, in hex characters (496 bits).
const MAX_EPC_HEX_LEN: usize = 124;

/// Hex characters per 16-bit Gen2 memory word.
const HEX_CHARS_PER_WORD: usize = 4;

/// RFID encode instructions for one physical label.
///
/// The EPC is already binary-encoded by the caller (for example with
/// `zetik_gs1::Sscc96`). Backends only transpile the write, retry and read-back
/// commands; they never compute identifiers. One job targets exactly one tag, so
/// [`PrintJobConfig::copies`](crate::PrintJobConfig::copies) must stay at `1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RfidEncodeJob {
    /// EPC bank payload in hex, a whole number of 16-bit words (case-insensitive).
    pub epc_hex: String,
    /// Tags the printer tries before it gives up and prints VOID (`1..=10`).
    #[serde(default = "default_max_attempts")]
    pub max_attempts: u8,
    /// Length of the VOID overstrike in dot rows; `None` keeps the printer default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub void_length_dots: Option<u32>,
    /// Read the EPC and TID back to the host after the write.
    #[serde(default = "default_read_back")]
    pub read_back: bool,
    /// Encoder write power (`0..=30`); `None` keeps the printer default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_power: Option<u8>,
    /// Encode position such as `F0` or `B30`; `None` keeps the printer default.
    ///
    /// `F` counts dot rows forward from the label top, `B` backward from the
    /// bottom. Up to four digits follow the direction letter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encode_position: Option<String>,
    /// Access password that locks the EPC bank after the write; `None` leaves it open.
    ///
    /// The password is a per-tag secret, so it is never serialized: a job that
    /// round-trips through JSON loses it and prints an unlocked tag.
    #[serde(skip)]
    pub access_password: Option<RfidAccessPassword>,
}

/// Gen2 access password that write-locks the EPC bank of one tag.
///
/// The value is never zero: Gen2 treats `00000000` as "no password", which
/// would make the lock ineffective. Its [`Debug`] output is redacted so the
/// password never reaches logs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct RfidAccessPassword(NonZeroU32);

impl RfidAccessPassword {
    /// Wraps a 32-bit access password, or returns `None` for zero.
    #[must_use]
    pub const fn new(value: u32) -> Option<Self> {
        match NonZeroU32::new(value) {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }

    /// Returns the raw 32-bit password for transpilation into printer commands.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl fmt::Debug for RfidAccessPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RfidAccessPassword([REDACTED])")
    }
}

/// Highest RFID write power accepted by Zebra `^RW` (`0..=30`).
pub const MAX_RFID_WRITE_POWER: u8 = 30;

/// Longest digit run accepted after the encode position direction letter.
const MAX_ENCODE_POSITION_DIGITS: usize = 4;

/// Checks that `position` is `F` or `B` plus 1-4 ASCII digits.
#[must_use]
pub fn is_valid_encode_position(position: &str) -> bool {
    let Some(digits) = position
        .strip_prefix('F')
        .or_else(|| position.strip_prefix('B'))
    else {
        return false;
    };
    !digits.is_empty()
        && digits.len() <= MAX_ENCODE_POSITION_DIGITS
        && digits.bytes().all(|b| b.is_ascii_digit())
}

const fn default_max_attempts() -> u8 {
    DEFAULT_RFID_MAX_ATTEMPTS
}

const fn default_read_back() -> bool {
    true
}

impl RfidEncodeJob {
    /// Creates a job that writes `epc_hex` and reads it back with default retries.
    #[must_use]
    pub fn new(epc_hex: impl Into<String>) -> Self {
        Self {
            epc_hex: epc_hex.into(),
            max_attempts: DEFAULT_RFID_MAX_ATTEMPTS,
            void_length_dots: None,
            read_back: true,
            write_power: None,
            encode_position: None,
            access_password: None,
        }
    }

    /// Number of bytes in the EPC payload.
    #[must_use]
    pub fn epc_len_bytes(&self) -> usize {
        self.epc_hex.len() / 2
    }

    /// Number of bits in the EPC payload.
    #[must_use]
    pub fn epc_len_bits(&self) -> usize {
        self.epc_len_bytes().saturating_mul(8)
    }

    /// Validates the EPC payload and the retry parameters.
    ///
    /// # Errors
    /// Returns [`BackendError::InvalidJobConfig`] if `epc_hex` is empty, not hex,
    /// not a whole number of 16-bit words or longer than 496 bits, if
    /// `max_attempts` is outside `1..=10`, if `void_length_dots` is zero, if
    /// `write_power` exceeds 30, or if `encode_position` is not `F`/`B` plus 1-4 digits.
    pub fn validate(&self) -> Result<(), BackendError> {
        let len = self.epc_hex.len();
        if len == 0 || len > MAX_EPC_HEX_LEN || !len.is_multiple_of(HEX_CHARS_PER_WORD) {
            return Err(BackendError::InvalidJobConfig {
                reason: format!(
                    "rfid epc_hex must hold 1..=31 whole 16-bit words, got {len} hex characters"
                ),
            });
        }
        if !self.epc_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(BackendError::InvalidJobConfig {
                reason: "rfid epc_hex must contain only hexadecimal digits".to_owned(),
            });
        }
        if self.max_attempts == 0 || self.max_attempts > MAX_RFID_ATTEMPTS {
            return Err(BackendError::InvalidJobConfig {
                reason: format!(
                    "rfid max_attempts must be within 1..={MAX_RFID_ATTEMPTS}, got {}",
                    self.max_attempts
                ),
            });
        }
        if self.void_length_dots == Some(0) {
            return Err(BackendError::InvalidJobConfig {
                reason: "rfid void_length_dots must be positive".to_owned(),
            });
        }
        if let Some(power) = self.write_power
            && power > MAX_RFID_WRITE_POWER
        {
            return Err(BackendError::InvalidJobConfig {
                reason: format!(
                    "rfid write_power must be within 0..={MAX_RFID_WRITE_POWER}, got {power}"
                ),
            });
        }
        if let Some(position) = &self.encode_position
            && !is_valid_encode_position(position)
        {
            return Err(BackendError::InvalidJobConfig {
                reason: "rfid encode_position must be F or B followed by 1 to 4 digits".to_owned(),
            });
        }
        Ok(())
    }
}
