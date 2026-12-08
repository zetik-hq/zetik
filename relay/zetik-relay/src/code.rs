//! Ephemeral 6-digit rendezvous codes (`ZTK-XXX-YYY`) for `zetik-relay`.

// Rust guideline compliant 2026-12-08

use core::fmt::{Display, Formatter};

use serde::{Deserialize, Serialize};

use crate::error::RelayError;

/// Exact byte length of a canonical `ZTK-XXX-YYY` rendezvous code.
const CODE_LEN: usize = 11;
/// Prefix required on every valid rendezvous code.
const CODE_PREFIX: &str = "ZTK-";

/// Single-use 6-digit ephemeral rendezvous code formatted as `ZTK-XXX-YYY`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RendezvousCode {
    value: String,
}

impl RendezvousCode {
    /// Generates a fresh CSPRNG 6-digit rendezvous code (`ZTK-XXX-YYY`).
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::RngFailure`] if the platform random generator fails.
    pub fn generate() -> Result<Self, RelayError> {
        let mut raw = [0_u8; 4];
        getrandom::fill(&mut raw).map_err(|_| RelayError::RngFailure)?;
        let n = u32::from_be_bytes(raw) % 1_000_000;
        let high = n / 1_000;
        let low = n % 1_000;
        Ok(Self {
            value: format!("ZTK-{high:03}-{low:03}"),
        })
    }

    /// Parses and validates a canonical `ZTK-XXX-YYY` rendezvous code.
    ///
    /// # Errors
    ///
    /// Returns [`RelayError::InvalidCode`] if `input` does not match `ZTK-[0-9]{3}-[0-9]{3}`.
    pub fn parse(input: &str) -> Result<Self, RelayError> {
        let bytes = input.as_bytes();
        if bytes.len() != CODE_LEN
            || !input.starts_with(CODE_PREFIX)
            || bytes[7] != b'-'
            || !bytes[4..7].iter().all(u8::is_ascii_digit)
            || !bytes[8..11].iter().all(u8::is_ascii_digit)
        {
            return Err(RelayError::InvalidCode);
        }
        Ok(Self {
            value: input.to_owned(),
        })
    }

    /// Returns the canonical string slice (`ZTK-XXX-YYY`).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.value
    }
}

impl Display for RendezvousCode {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.value)
    }
}

impl TryFrom<String> for RendezvousCode {
    type Error = RelayError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<RendezvousCode> for String {
    fn from(code: RendezvousCode) -> Self {
        code.value
    }
}
