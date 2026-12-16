//! GS1 Modulo-10 check-digit calculation and verification (GS1 Section 7.9.1).

// Rust guideline compliant 2026-10-09

use crate::error::Gs1Error;

/// Computes the GS1 Modulo-10 check digit for `payload` (excluding the check digit).
///
/// Digits are weighted right-to-left with alternating multipliers `3` and `1`
/// per GS1 General Specifications Section 7.9.1.
///
/// # Examples
///
/// ```
/// use zetik_gs1::compute_mod10_check_digit;
///
/// assert_eq!(compute_mod10_check_digit("400638133393").expect("valid"), 1);
/// assert_eq!(compute_mod10_check_digit("0950600013435").expect("valid"), 2);
/// ```
///
/// # Errors
///
/// Returns [`Gs1Error::InvalidCheckDigitInput`] if `payload` is empty or contains
/// any non-ASCII-digit character.
pub fn compute_mod10_check_digit(payload: impl AsRef<str>) -> Result<u8, Gs1Error> {
    let payload = payload.as_ref();
    let bytes = payload.as_bytes();
    if bytes.is_empty() {
        return Err(Gs1Error::InvalidCheckDigitInput {
            value: payload.to_owned(),
            reason: "payload must not be empty".to_owned(),
        });
    }

    let mut sum: u32 = 0;
    for (idx_from_right, &byte) in bytes.iter().rev().enumerate() {
        if !byte.is_ascii_digit() {
            return Err(Gs1Error::InvalidCheckDigitInput {
                value: payload.to_owned(),
                reason: "payload must contain only ASCII digits".to_owned(),
            });
        }
        let digit = u32::from(byte - b'0');
        // GS1 Section 7.9.1: rightmost payload digit has weight 3, alternating 3, 1, 3, 1...
        let weight = if idx_from_right % 2 == 0 { 3 } else { 1 };
        sum += digit * weight;
    }

    let check = (10 - (sum % 10)) % 10;
    Ok(check as u8)
}

/// Verifies the trailing GS1 Modulo-10 check digit of `code` (including the check digit).
///
/// # Examples
///
/// ```
/// use zetik_gs1::verify_mod10_check_digit;
///
/// assert!(verify_mod10_check_digit("09506000134352").is_ok());
/// assert!(verify_mod10_check_digit("09506000134359").is_err());
/// ```
///
/// # Errors
///
/// Returns [`Gs1Error::InvalidCheckDigitInput`] if `code` has fewer than 2 characters
/// or contains non-ASCII digits, or [`Gs1Error::InvalidCheckDigit`] if the trailing
/// check digit does not match the computed value.
pub fn verify_mod10_check_digit(code: impl AsRef<str>) -> Result<(), Gs1Error> {
    verify_mod10_with_label("mod10", code.as_ref())
}

/// Validates a GTIN-8, GTIN-12, GTIN-13, or GTIN-14 identifier and its Modulo-10 check digit.
///
/// # Errors
///
/// Returns [`Gs1Error::InvalidCheckDigitInput`] if `gtin` does not have length 8, 12,
/// 13, or 14 (or contains non-digits), or [`Gs1Error::InvalidCheckDigit`] if the
/// Modulo-10 check digit is invalid.
pub fn validate_gtin(gtin: impl AsRef<str>) -> Result<(), Gs1Error> {
    let gtin = gtin.as_ref();
    if !matches!(gtin.len(), 8 | 12 | 13 | 14) {
        return Err(Gs1Error::InvalidCheckDigitInput {
            value: gtin.to_owned(),
            reason: "GTIN must be 8, 12, 13, or 14 digits".to_owned(),
        });
    }
    verify_mod10_with_label("GTIN", gtin)
}

/// Validates an 18-digit SSCC identifier and its Modulo-10 check digit.
///
/// # Errors
///
/// Returns [`Gs1Error::InvalidCheckDigitInput`] if `sscc` is not 18 ASCII digits,
/// or [`Gs1Error::InvalidCheckDigit`] if the Modulo-10 check digit is invalid.
pub fn validate_sscc(sscc: impl AsRef<str>) -> Result<(), Gs1Error> {
    let sscc = sscc.as_ref();
    if sscc.len() != 18 {
        return Err(Gs1Error::InvalidCheckDigitInput {
            value: sscc.to_owned(),
            reason: "SSCC must be exactly 18 digits".to_owned(),
        });
    }
    verify_mod10_with_label("SSCC", sscc)
}

/// Verifies a Modulo-10 check digit and tags any mismatch with `label`.
pub(crate) fn verify_mod10_with_label(label: &str, code: &str) -> Result<(), Gs1Error> {
    let bytes = code.as_bytes();
    if bytes.len() < 2 {
        return Err(Gs1Error::InvalidCheckDigitInput {
            value: code.to_owned(),
            reason: "code must contain at least 2 digits".to_owned(),
        });
    }
    let last = bytes[bytes.len() - 1];
    if !last.is_ascii_digit() {
        return Err(Gs1Error::InvalidCheckDigitInput {
            value: code.to_owned(),
            reason: "code must contain only ASCII digits".to_owned(),
        });
    }

    let expected = compute_mod10_check_digit(&code[..bytes.len() - 1])?;
    let actual = last - b'0';
    if expected != actual {
        return Err(Gs1Error::InvalidCheckDigit {
            ai: label.to_owned(),
            expected,
            actual,
        });
    }
    Ok(())
}
