//! Short post-quantum symmetric anti-counterfeit tags (`KMAC256` + Base32 Crockford).
//!
//! Designed for space-constrained physical 2D barcodes (such as GS1 Digital Link AI `91`),
//! producing 16 to 26 unambiguous Base32 Crockford characters backed by `KMAC256`.

// Rust guideline compliant 2026-10-09

use core::fmt::{Debug, Display, Formatter};

use subtle::ConstantTimeEq as _;
use tiny_keccak::{Hasher as _, Kmac};
use zeroize::Zeroizing;

use crate::error::CryptoError;
use crate::suite::{Domain, SuiteId, frame_domain_message};

/// Length of a `KMAC256` symmetric authentication key in bytes.
const TAG_KEY_LEN: usize = 32;
/// KMAC256 customization string for Zetik short anti-counterfeit tags.
const TAG_CUSTOM_STRING: &[u8] = b"ZTK-SHORT-TAG-v1";
/// Base32 Crockford alphabet (excludes `I`, `L`, `O`, `U` to prevent human transcription errors).
const CROCKFORD_ENCODE: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Supported truncation bit lengths for [`ShortAuthTag`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TagBitLength {
    /// 80-bit tag encoded as 16 Base32 Crockford characters.
    Bits80,
    /// 96-bit tag encoded as 20 Base32 Crockford characters (default).
    #[default]
    Bits96,
    /// 110-bit tag encoded as 22 Base32 Crockford characters.
    Bits110,
    /// 128-bit tag encoded as 26 Base32 Crockford characters.
    Bits128,
}

impl TagBitLength {
    /// Returns the number of Base32 Crockford characters produced for this bit length.
    #[must_use]
    pub const fn char_len(self) -> usize {
        match self {
            Self::Bits80 => 16,
            Self::Bits96 => 20,
            Self::Bits110 => 22,
            Self::Bits128 => 26,
        }
    }

    const fn byte_len(self) -> usize {
        match self {
            Self::Bits80 => 10,
            Self::Bits96 => 12,
            Self::Bits110 => 14,
            Self::Bits128 => 16,
        }
    }

    const fn domain_marker(self) -> u8 {
        match self {
            Self::Bits80 => 80,
            Self::Bits96 => 96,
            Self::Bits110 => 110,
            Self::Bits128 => 128,
        }
    }
}

/// Encoded Base32 Crockford short authentication tag.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ShortAuthTag {
    encoded: String,
    bit_length: TagBitLength,
}

impl ShortAuthTag {
    /// Returns the canonical uppercase Base32 Crockford string without hyphens.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.encoded
    }

    /// Returns the truncation bit length of this tag.
    #[must_use]
    pub const fn bit_length(&self) -> TagBitLength {
        self.bit_length
    }
}

impl Display for ShortAuthTag {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.encoded)
    }
}

/// 256-bit symmetric key for computing and verifying `KMAC256` Base32 Crockford tags.
///
/// Secret key bytes are zeroized on drop and redacted in [`Debug`] output.
pub struct ShortAuthTagKey {
    bytes: Zeroizing<[u8; TAG_KEY_LEN]>,
}

impl Debug for ShortAuthTagKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.write_str("ShortAuthTagKey([REDACTED])")
    }
}

impl ShortAuthTagKey {
    /// Creates a [`ShortAuthTagKey`] from raw 32-byte key material.
    #[must_use]
    pub fn from_bytes(bytes: [u8; TAG_KEY_LEN]) -> Self {
        Self {
            bytes: Zeroizing::new(bytes),
        }
    }

    /// Generates a fresh 256-bit key using the system CSPRNG.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::RngFailure`] if the platform random source fails.
    pub fn generate() -> Result<Self, CryptoError> {
        let mut bytes = [0_u8; TAG_KEY_LEN];
        getrandom::fill(&mut bytes).map_err(|_| CryptoError::RngFailure)?;
        Ok(Self::from_bytes(bytes))
    }

    /// Computes a Base32 Crockford `KMAC256` tag for `payload` under `domain` and `bit_length`.
    #[must_use]
    pub fn compute(
        &self,
        domain: Domain,
        payload: impl AsRef<[u8]>,
        bit_length: TagBitLength,
    ) -> ShortAuthTag {
        let framed = frame_domain_message(SuiteId::Kmac256CrockfordTag, domain, payload);
        let mut kmac = Kmac::v256(&*self.bytes, TAG_CUSTOM_STRING);
        kmac.update(&[bit_length.domain_marker()]);
        kmac.update(&framed);

        let mut raw = [0_u8; 16];
        let byte_len = bit_length.byte_len();
        kmac.finalize(&mut raw[..byte_len]);

        let encoded = encode_crockford(&raw[..byte_len], bit_length.char_len());
        ShortAuthTag {
            encoded,
            bit_length,
        }
    }

    /// Verifies a candidate Base32 Crockford `candidate_tag` in constant time.
    ///
    /// Accepts lowercase input, optional `-` separators, and standard Crockford
    /// lookalike substitutions (`I`/`L` -> `1`, `O` -> `0`).
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::InvalidBase32`] if `candidate_tag` contains illegal characters or
    /// has an unexpected length, or [`CryptoError::VerificationFailed`] if the tag does not match.
    pub fn verify(
        &self,
        domain: Domain,
        payload: impl AsRef<[u8]>,
        bit_length: TagBitLength,
        candidate_tag: impl AsRef<str>,
    ) -> Result<(), CryptoError> {
        let normalized = normalize_crockford(candidate_tag.as_ref(), bit_length.char_len())?;
        let expected = self.compute(domain, payload, bit_length);
        if bool::from(normalized.as_bytes().ct_eq(expected.as_str().as_bytes())) {
            Ok(())
        } else {
            Err(CryptoError::VerificationFailed)
        }
    }
}

fn encode_crockford(bytes: &[u8], char_len: usize) -> String {
    let mut out = String::with_capacity(char_len);
    let mut buffer: u32 = 0;
    let mut bits_in_buffer: u32 = 0;

    for &byte in bytes {
        buffer = (buffer << 8) | u32::from(byte);
        bits_in_buffer += 8;
        while bits_in_buffer >= 5 && out.len() < char_len {
            bits_in_buffer -= 5;
            let idx = ((buffer >> bits_in_buffer) & 0x1F) as usize;
            out.push(char::from(CROCKFORD_ENCODE[idx]));
        }
    }

    if bits_in_buffer > 0 && out.len() < char_len {
        let idx = ((buffer << (5 - bits_in_buffer)) & 0x1F) as usize;
        out.push(char::from(CROCKFORD_ENCODE[idx]));
    }

    out
}

fn normalize_crockford(input: &str, expected_len: usize) -> Result<String, CryptoError> {
    let mut out = String::with_capacity(expected_len);
    for ch in input.chars() {
        if ch == '-' {
            continue;
        }
        let mapped = match ch.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c if c.is_ascii() && CROCKFORD_ENCODE.contains(&(c as u8)) => c,
            _ => return Err(CryptoError::InvalidBase32),
        };
        out.push(mapped);
    }

    if out.len() != expected_len {
        return Err(CryptoError::InvalidBase32);
    }
    Ok(out)
}
