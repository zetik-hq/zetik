//! Unique Formula Identifier (UFI) format and check character validation.

// Rust guideline compliant 2026-12-10

use serde::{Deserialize, Serialize};

/// Why a UFI was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UfiDefect {
    /// The text is not four groups of four uppercase alphanumerics joined by `-`.
    Format,
    /// The check character does not match the `ISO/IEC 7064` `MOD 37-2` checksum.
    Checksum,
}

/// Character set of `ISO/IEC 7064` `MOD 37-2`: digits, letters, then `*` (value 36).
const ALPHABET: &[u8; 37] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ*";
const MODULUS: u32 = 37;
const RADIX: u32 = 2;

fn value(ch: u8) -> Option<u32> {
    ALPHABET
        .iter()
        .position(|&c| c == ch)
        .and_then(|v| u32::try_from(v).ok())
}

/// Running `MOD 37-2` remainder of `chars`.
fn remainder(chars: &[u8]) -> Option<u32> {
    chars.iter().try_fold(0u32, |acc, &ch| {
        Some(((acc + value(ch)?) * RADIX) % MODULUS)
    })
}

/// Strips the `XXXX-XXXX-XXXX-XXXX` separators, checking the layout.
fn compact(ufi: &str) -> Option<Vec<u8>> {
    let bytes = ufi.as_bytes();
    if bytes.len() != 19 {
        return None;
    }
    let mut out = Vec::with_capacity(16);
    for (index, &ch) in bytes.iter().enumerate() {
        if index % 5 == 4 {
            if ch != b'-' {
                return None;
            }
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

/// Computes the check character completing the 15 data characters of a UFI.
///
/// Returns `None` unless `data` holds exactly 15 characters of `0-9A-Z`.
#[must_use]
pub fn ufi_check_character(data: &str) -> Option<char> {
    let bytes = data.as_bytes();
    if bytes.len() != 15
        || !bytes
            .iter()
            .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
    {
        return None;
    }
    let p = remainder(bytes)?;
    let check = (MODULUS + 1 - p) % MODULUS;
    ALPHABET
        .get(usize::try_from(check).ok()?)
        .map(|&c| char::from(c))
}

/// Validates a UFI written as `XXXX-XXXX-XXXX-XXXX`.
///
/// The first 15 characters are `0-9A-Z`; the 16th is the `ISO/IEC 7064` `MOD 37-2`
/// check character (`0-9A-Z` or `*`).
///
/// # Errors
///
/// Returns [`UfiDefect::Format`] for a malformed layout or alphabet, and
/// [`UfiDefect::Checksum`] when the check character does not match.
pub fn validate_ufi(ufi: &str) -> Result<(), UfiDefect> {
    let chars = compact(ufi).ok_or(UfiDefect::Format)?;
    let (data, check) = chars.split_at(15);
    let data = std::str::from_utf8(data).map_err(|_| UfiDefect::Format)?;
    let expected = ufi_check_character(data).ok_or(UfiDefect::Format)?;
    match check {
        [c] if value(*c).is_some() => {
            if char::from(*c) == expected {
                Ok(())
            } else {
                Err(UfiDefect::Checksum)
            }
        }
        _ => Err(UfiDefect::Format),
    }
}
