//! GS1-128, Sunrise 2027 Digital Link, and DPP normative engine for Zetik.
//!
//! `zetik-gs1` provides a float-free, offline, deterministic GS1 General
//! Specifications engine with a compile-time static Application Identifier (AI)
//! dictionary, Modulo-10 check-digit verification, `YYMMDD` calendar validation
//! (including `DD = 00` end-of-month and GS1 Section 7.12 century windowing),
//! and exact integer implicit-decimal parsing.

// Rust guideline compliant 2026-10-09

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

mod auditor;
mod auth_tag;
mod charset;
mod check_digit;
mod date;
mod decimal;
mod dictionary;
mod digital_link;
mod element;
mod epc;
mod error;
mod ndef;
mod optimizer;
mod relations;

#[doc(inline)]
pub use auditor::{
    AimSymbologyId, AuditError, AuditErrorKind, AuditWarning, AuditWarningKind, AuthTagAuditStatus,
    Gs1AuditOptions, Gs1AuditReport, Gs1InputFormat, ProfileAuditResult, RegulatoryProfile,
    audit_gs1, audit_gs1_with_options, detect_gs1_format,
};
#[doc(inline)]
pub use auth_tag::{
    AUTH_TAG_AI, DEFAULT_TAG_BIT_LENGTH, canonical_auth_tag_payload, compute_auth_tag,
    compute_auth_tag_default, compute_auth_tag_element, compute_raw_auth_tag, verify_auth_tag,
    verify_elements_auth_tag, verify_raw_auth_tag,
};
#[doc(inline)]
pub use charset::AiCharset;
#[doc(inline)]
pub use check_digit::{
    compute_mod10_check_digit, validate_gtin, validate_sscc, verify_mod10_check_digit,
};
#[doc(inline)]
pub use date::Gs1Date;
#[doc(inline)]
pub use decimal::{ImplicitDecimal, MAX_IMPLICIT_DECIMALS};
#[doc(inline)]
pub use dictionary::{AiSpec, CheckDigitSpec, DateFormat, lookup_ai, match_ai_prefix};
#[doc(inline)]
pub use digital_link::{
    DigitalLinkBuilder, DigitalLinkError, DigitalLinkPrimaryKey, DigitalLinkScheme, DigitalLinkUri,
    parse_digital_link, validate_eu_battery_passport_2027, validate_sunrise_2027,
};
#[doc(inline)]
pub use element::Gs1Element;
#[doc(inline)]
pub use epc::{
    DecodedEpc, Epc96, MAX_SGTIN96_SERIAL, RawEpc, Sgtin96, Sscc96, decode_epc96,
    parse_sgtin96_serial,
};
#[doc(inline)]
pub use error::{Gs1Error, SgtinSerialViolation};
#[doc(inline)]
pub use ndef::NdefUriRecord;
#[doc(inline)]
pub use optimizer::{EncodedGs1, FNC1_SEPARATOR, Gs1Builder, Gs1Token};
#[doc(inline)]
pub use relations::{RelationDiagnostic, RelationViolationKind, validate_relations};

/// Validates a GS1 Application Identifier and value using the default `2000..=2099` date window.
///
/// # Errors
///
/// Returns [`Gs1Error::UnknownAi`] if `ai` is not a recognized GS1 AI,
/// [`Gs1Error::InvalidLength`] if `value` is outside the AI's permitted length
/// bounds, [`Gs1Error::InvalidCharacter`] if any character violates the AI's
/// GS1 character set, [`Gs1Error::InvalidCheckDigit`] if a Modulo-10 check
/// digit fails, [`Gs1Error::InvalidDate`] if a date/time field is invalid, or
/// [`Gs1Error::InvalidComponent`] if a composite sub-component is malformed.
pub fn validate_element(ai: impl AsRef<str>, value: impl AsRef<str>) -> Result<AiSpec, Gs1Error> {
    validate_element_internal(ai.as_ref(), value.as_ref(), None)
}

/// Validates a GS1 AI and value with an explicit reference year.
///
/// Date and date-time AIs resolve two-digit years using the GS1 Section 7.12
/// 51-year sliding window around `reference_year` without consulting any OS clock.
///
/// # Errors
///
/// Returns the same [`Gs1Error`] variants as [`validate_element`], including
/// [`Gs1Error::InvalidDate`] when `reference_year` or the resolved calendar date is invalid.
pub fn validate_element_with_reference_year(
    ai: impl AsRef<str>,
    value: impl AsRef<str>,
    reference_year: i32,
) -> Result<AiSpec, Gs1Error> {
    validate_element_internal(ai.as_ref(), value.as_ref(), Some(reference_year))
}

fn validate_element_internal(
    ai: &str,
    value: &str,
    reference_year: Option<i32>,
) -> Result<AiSpec, Gs1Error> {
    let spec = lookup_ai(ai).ok_or_else(|| Gs1Error::UnknownAi { ai: ai.to_owned() })?;

    let actual_len = value.chars().count();
    if actual_len < spec.min_len() || actual_len > spec.max_len() {
        return Err(Gs1Error::InvalidLength {
            ai: ai.to_owned(),
            min: spec.min_len(),
            max: spec.max_len(),
            actual: actual_len,
        });
    }

    for (position, ch) in value.chars().enumerate() {
        if !spec.charset().contains(ch) {
            return Err(Gs1Error::InvalidCharacter {
                ai: ai.to_owned(),
                character: ch,
                position,
                charset: spec.charset(),
            });
        }
        if position < spec.numeric_prefix_len() && !ch.is_ascii_digit() {
            return Err(Gs1Error::InvalidCharacter {
                ai: ai.to_owned(),
                character: ch,
                position,
                charset: AiCharset::Numeric,
            });
        }
    }

    // GRAI (AI 8003) requires a leading '0' per GS1 Section 3.9.3.
    if ai == "8003" && !value.starts_with('0') {
        return Err(Gs1Error::InvalidComponent {
            ai: ai.to_owned(),
            reason: "GRAI (AI 8003) must begin with leading digit '0'".to_owned(),
        });
    }

    match spec.check_digit() {
        CheckDigitSpec::None => {}
        CheckDigitSpec::FullMod10 => {
            check_digit::verify_mod10_with_label(ai, value)?;
        }
        CheckDigitSpec::PrefixMod10 { prefix_len } => {
            check_digit::verify_mod10_with_label(ai, &value[..prefix_len])?;
        }
    }

    date::validate_ai_date(spec.date_format(), value, reference_year)?;

    Ok(spec)
}
