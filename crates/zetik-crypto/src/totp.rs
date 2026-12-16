//! RFC 6238 / RFC 4226 TOTP generation, Base32 encoding, and verification.

// Rust guideline compliant 2026-10-09

use std::fmt::{Debug, Formatter};

use zeroize::Zeroizing;

use crate::assist_channel::constant_time_eq_bytes;
use crate::error::CryptoError;
use crate::hmac::compute_hmac_sha1;
use crate::rsa::random_bytes;

/// TOTP time step duration in seconds per RFC 6238.
pub const TOTP_PERIOD_SECS: u64 = 30;

/// Number of decimal digits in a Zetik TOTP code.
pub const TOTP_DIGITS: u32 = 6;

/// Raw TOTP shared secret length in bytes (160 bits per RFC 4226).
pub const TOTP_SECRET_LEN: usize = 20;

/// Maximum clock skew tolerated in 30-second steps (`+-1` step = `+-30 s`).
pub const TOTP_SKEW_STEPS: i64 = 1;

/// RFC 4648 Base32 alphabet without padding.
const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// TOTP shared secret wrapper, zeroed on drop with redacted `Debug` output.
#[derive(Clone, PartialEq, Eq)]
pub struct TotpSecret {
    bytes: Zeroizing<[u8; TOTP_SECRET_LEN]>,
}

impl TotpSecret {
    /// Wraps a raw 20-byte TOTP shared secret.
    #[must_use]
    pub fn from_bytes(bytes: [u8; TOTP_SECRET_LEN]) -> Self {
        Self {
            bytes: Zeroizing::new(bytes),
        }
    }

    /// Generates a fresh 160-bit TOTP secret from the OS CSPRNG.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::RngFailure`] if OS randomness fails.
    pub fn generate() -> Result<Self, CryptoError> {
        let raw = random_bytes(TOTP_SECRET_LEN)?;
        let mut bytes = [0_u8; TOTP_SECRET_LEN];
        bytes.copy_from_slice(&raw);
        Ok(Self::from_bytes(bytes))
    }

    /// Parses an RFC 4648 Base32-encoded TOTP secret.
    ///
    /// Accepts case-insensitive input with optional spaces, hyphens, and `=` padding.
    ///
    /// # Errors
    ///
    /// Returns [`CryptoError::InvalidBase32`] on invalid characters or
    /// [`CryptoError::InvalidKeyLength`] if the decoded length is not 20 bytes.
    pub fn from_base32(encoded: &str) -> Result<Self, CryptoError> {
        let decoded = base32_decode(encoded)?;
        if decoded.len() != TOTP_SECRET_LEN {
            return Err(CryptoError::InvalidKeyLength {
                expected: TOTP_SECRET_LEN,
                actual: decoded.len(),
            });
        }
        let mut bytes = [0_u8; TOTP_SECRET_LEN];
        bytes.copy_from_slice(&decoded);
        Ok(Self::from_bytes(bytes))
    }

    /// Returns the raw 20-byte secret slice.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; TOTP_SECRET_LEN] {
        &self.bytes
    }

    /// Encodes the secret as unpadded uppercase RFC 4648 Base32.
    #[must_use]
    pub fn to_base32(&self) -> String {
        base32_encode(&*self.bytes)
    }

    /// Builds a standard `otpauth://totp/...` provisioning URI for authenticator apps.
    #[must_use]
    pub fn otpauth_uri(&self, issuer: &str, account: &str) -> String {
        let encoded_issuer = percent_encode(issuer);
        let encoded_account = percent_encode(account);
        let secret_b32 = self.to_base32();
        format!(
            "otpauth://totp/{encoded_issuer}:{encoded_account}?secret={secret_b32}&issuer={encoded_issuer}&digits={TOTP_DIGITS}&period={TOTP_PERIOD_SECS}"
        )
    }
}

impl Debug for TotpSecret {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TotpSecret")
            .field("bytes", &"REDACTED")
            .finish()
    }
}

/// Computes the 6-digit RFC 6238 TOTP code for `secret` at `unix_secs`.
#[must_use]
pub fn compute_totp_code(secret: &[u8], unix_secs: u64) -> String {
    let step = unix_secs / TOTP_PERIOD_SECS;
    compute_hotp_code(secret, step)
}

/// Computes the 6-digit RFC 4226 HOTP code for `secret` at `counter`.
#[must_use]
pub fn compute_hotp_code(secret: &[u8], counter: u64) -> String {
    let digest = compute_hmac_sha1(secret, &counter.to_be_bytes());
    let offset = usize::from(digest[digest.len() - 1] & 0x0f);
    let binary = (u32::from(digest[offset] & 0x7f) << 24)
        | (u32::from(digest[offset + 1]) << 16)
        | (u32::from(digest[offset + 2]) << 8)
        | u32::from(digest[offset + 3]);
    let code = binary % 1_000_000;
    format!("{code:06}")
}

/// Verifies a 6-digit TOTP code with +-1 step skew and replay protection.
///
/// Returns `Some(matched_step)` when valid and strictly greater than `last_used_step`.
#[must_use]
pub fn verify_totp_code(
    secret: &[u8],
    submitted_code: &str,
    unix_secs: i64,
    last_used_step: Option<i64>,
) -> Option<i64> {
    let trimmed = submitted_code.trim();
    if trimmed.len() != 6 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let now_u64 = u64::try_from(unix_secs.max(0)).ok()?;
    let current_step = i64::try_from(now_u64 / TOTP_PERIOD_SECS).ok()?;

    for delta in -TOTP_SKEW_STEPS..=TOTP_SKEW_STEPS {
        let candidate_step = current_step.saturating_add(delta);
        if candidate_step < 0 {
            continue;
        }
        if let Some(prev) = last_used_step
            && candidate_step <= prev
        {
            continue;
        }
        let Ok(step_u64) = u64::try_from(candidate_step) else {
            continue;
        };
        let expected = compute_hotp_code(secret, step_u64);
        if constant_time_eq_bytes(expected.as_bytes(), trimmed.as_bytes()) {
            return Some(candidate_step);
        }
    }
    None
}

/// Encodes `input` into uppercase unpadded RFC 4648 Base32.
#[must_use]
pub fn base32_encode(input: &[u8]) -> String {
    if input.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity((input.len() * 8).div_ceil(5));
    let mut buffer: u32 = 0;
    let mut bits_left: u32 = 0;
    for &byte in input {
        buffer = (buffer << 8) | u32::from(byte);
        bits_left += 8;
        while bits_left >= 5 {
            bits_left -= 5;
            let idx = ((buffer >> bits_left) & 0x1f) as usize;
            out.push(char::from(BASE32_ALPHABET[idx]));
        }
    }
    if bits_left > 0 {
        let idx = ((buffer << (5 - bits_left)) & 0x1f) as usize;
        out.push(char::from(BASE32_ALPHABET[idx]));
    }
    out
}

/// Decodes RFC 4648 Base32 (case-insensitive, ignoring spaces, hyphens, and padding).
///
/// # Errors
///
/// Returns [`CryptoError::InvalidBase32`] on any non-Base32 character.
pub fn base32_decode(encoded: &str) -> Result<Vec<u8>, CryptoError> {
    let mut out = Vec::with_capacity((encoded.len() * 5) / 8);
    let mut buffer: u32 = 0;
    let mut bits_left: u32 = 0;

    for ch in encoded.bytes() {
        if ch == b'=' || ch == b' ' || ch == b'-' {
            continue;
        }
        let val = match ch {
            b'A'..=b'Z' => u32::from(ch - b'A'),
            b'a'..=b'z' => u32::from(ch - b'a'),
            b'2'..=b'7' => u32::from(ch - b'2' + 26),
            _ => return Err(CryptoError::InvalidBase32),
        };
        buffer = (buffer << 5) | val;
        bits_left += 5;
        if bits_left >= 8 {
            bits_left -= 8;
            out.push(((buffer >> bits_left) & 0xff) as u8);
        }
    }
    Ok(out)
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let hi = hex_upper(byte >> 4);
            let lo = hex_upper(byte & 0x0f);
            out.push('%');
            out.push(hi);
            out.push(lo);
        }
    }
    out
}

const fn hex_upper(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        _ => (b'A' + (nibble - 10)) as char,
    }
}
