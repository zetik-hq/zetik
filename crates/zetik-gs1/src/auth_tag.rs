//! Support-agnostic `KMAC256` anti-counterfeit tagging and verification in GS1 AI `91`.
//!
//! All cryptographic primitives are delegated to `zetik-crypto` under
//! [`zetik_crypto::Domain::LabelTag`]. Validated GS1 elements are canonicalized
//! independently of barcode carrier (GS1 Digital Link QR, GS1 `DataMatrix`, GS1-128)
//! so printed tags remain verifiable across carriers and resolver domain changes.

// Rust guideline compliant 2026-10-09

use zetik_crypto::{CryptoError, Domain, ShortAuthTag, ShortAuthTagKey, TagBitLength};

use crate::element::Gs1Element;
use crate::error::Gs1Error;
use crate::validate_element;

/// GS1 Application Identifier carrying Zetik anti-counterfeit authentication tags (`"91"`).
pub const AUTH_TAG_AI: &str = "91";

/// Default `KMAC256` truncation length for GS1 AI `91` tags (96 bits, 20 Crockford chars).
pub const DEFAULT_TAG_BIT_LENGTH: TagBitLength = TagBitLength::Bits96;

/// ASCII Unit Separator (`0x1F`) placed between an AI code and its value.
///
/// Neither `0x1F` nor [`RECORD_SEPARATOR`] appears in any GS1 character set
/// (`Numeric`, `CSET 82`, `CSET 39`, `CSET 64`), guaranteeing unambiguous framing.
const FIELD_SEPARATOR: u8 = 0x1F;

/// ASCII Record Separator (`0x1E`) terminating each `(AI, value)` pair.
///
/// Paired with [`FIELD_SEPARATOR`] to prevent field-boundary collisions across
/// adjacent variable-length GS1 elements.
const RECORD_SEPARATOR: u8 = 0x1E;

/// Builds the canonical support-agnostic signing byte buffer for GS1 elements.
///
/// Excludes AI `91` elements, sorts all remaining elements by ascending AI code
/// (breaking ties by ascending value), and frames each pair as
/// `ai || 0x1F || value || 0x1E`.
///
/// # Examples
///
/// ```
/// use zetik_gs1::{Gs1Element, canonical_auth_tag_payload};
///
/// let elements = vec![
///     Gs1Element::new("10", "LOT42").expect("valid lot"),
///     Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
/// ];
/// let bytes = canonical_auth_tag_payload(&elements);
/// assert_eq!(bytes, b"01\x1F09506000134352\x1E10\x1FLOT42\x1E");
/// ```
#[must_use]
pub fn canonical_auth_tag_payload(elements: &[Gs1Element]) -> Vec<u8> {
    let mut filtered: Vec<&Gs1Element> = elements
        .iter()
        .filter(|el| el.ai() != AUTH_TAG_AI)
        .collect();
    filtered.sort_by(|left, right| {
        left.ai()
            .cmp(right.ai())
            .then_with(|| left.value().cmp(right.value()))
    });

    let capacity: usize = filtered
        .iter()
        .map(|el| el.ai().len() + el.value().len() + 2)
        .sum();
    let mut out = Vec::with_capacity(capacity);

    for el in filtered {
        out.extend_from_slice(el.ai().as_bytes());
        out.push(FIELD_SEPARATOR);
        out.extend_from_slice(el.value().as_bytes());
        out.push(RECORD_SEPARATOR);
    }

    out
}

/// Computes a support-agnostic `KMAC256` authentication tag for validated GS1 elements.
///
/// Canonicalizes `elements` (excluding AI `91`) via [`canonical_auth_tag_payload`]
/// and computes a Base32 Crockford tag under [`Domain::LabelTag`] with `bit_length`.
///
/// # Errors
///
/// Returns [`Gs1Error::InvalidAuthTag`] if `elements` contains no non-AI-`91` elements.
pub fn compute_auth_tag(
    key: &ShortAuthTagKey,
    elements: &[Gs1Element],
    bit_length: TagBitLength,
) -> Result<ShortAuthTag, Gs1Error> {
    let payload = canonical_auth_tag_payload(elements);
    if payload.is_empty() {
        return Err(Gs1Error::InvalidAuthTag {
            reason: "at least one non-AI-91 GS1 element is required to compute an auth tag"
                .to_owned(),
        });
    }
    Ok(key.compute(Domain::LabelTag, &payload, bit_length))
}

/// Computes a support-agnostic `KMAC256` authentication tag using [`DEFAULT_TAG_BIT_LENGTH`].
///
/// Equivalent to calling [`compute_auth_tag`] with [`TagBitLength::Bits96`]
/// (20 Base32 Crockford characters).
///
/// # Errors
///
/// Returns [`Gs1Error::InvalidAuthTag`] if `elements` contains no non-AI-`91` elements.
pub fn compute_auth_tag_default(
    key: &ShortAuthTagKey,
    elements: &[Gs1Element],
) -> Result<ShortAuthTag, Gs1Error> {
    compute_auth_tag(key, elements, DEFAULT_TAG_BIT_LENGTH)
}

/// Computes a support-agnostic `KMAC256` tag and wraps it in a validated AI `91` element.
///
/// # Errors
///
/// Returns [`Gs1Error::InvalidAuthTag`] if `elements` contains no non-AI-`91` elements,
/// or a validation [`Gs1Error`] if the resulting AI `91` element fails GS1 syntax checks.
pub fn compute_auth_tag_element(
    key: &ShortAuthTagKey,
    elements: &[Gs1Element],
    bit_length: TagBitLength,
) -> Result<Gs1Element, Gs1Error> {
    let tag = compute_auth_tag(key, elements, bit_length)?;
    Gs1Element::new(AUTH_TAG_AI, tag.as_str())
}

/// Verifies an AI `91` `KMAC256` authentication tag against GS1 elements in constant time.
///
/// Canonicalizes `elements` (excluding AI `91`), validates that `candidate_tag`
/// conforms to AI `91` syntax, and delegates Base32 Crockford normalization
/// (case-insensitivity, optional hyphens, `I`/`L` -> `1`, `O` -> `0`) and
/// constant-time verification to `zetik-crypto` under [`Domain::LabelTag`].
///
/// # Errors
///
/// Returns [`Gs1Error::InvalidAuthTag`] if `elements` has no non-AI-`91` elements,
/// `candidate_tag` violates AI `91` syntax, or `candidate_tag` has invalid Base32
/// Crockford encoding/length; returns [`Gs1Error::AuthTagVerificationFailed`] if
/// the cryptographic tag check fails.
pub fn verify_auth_tag(
    key: &ShortAuthTagKey,
    elements: &[Gs1Element],
    candidate_tag: impl AsRef<str>,
    bit_length: TagBitLength,
) -> Result<(), Gs1Error> {
    let payload = canonical_auth_tag_payload(elements);
    if payload.is_empty() {
        return Err(Gs1Error::InvalidAuthTag {
            reason: "at least one non-AI-91 GS1 element is required to verify an auth tag"
                .to_owned(),
        });
    }
    verify_payload_tag(key, &payload, candidate_tag.as_ref(), bit_length)
}

/// Verifies the embedded AI `91` element inside a set of parsed GS1 elements.
///
/// Extracts the single AI `91` element from `elements` and verifies it in constant
/// time against all remaining elements via [`verify_auth_tag`].
///
/// # Errors
///
/// Returns [`Gs1Error::InvalidAuthTag`] if AI `91` is missing, duplicated, or
/// syntactically invalid, or if no non-AI-`91` elements are present; returns
/// [`Gs1Error::AuthTagVerificationFailed`] if constant-time verification fails.
pub fn verify_elements_auth_tag(
    key: &ShortAuthTagKey,
    elements: &[Gs1Element],
    bit_length: TagBitLength,
) -> Result<(), Gs1Error> {
    let mut auth_tags = elements.iter().filter(|el| el.ai() == AUTH_TAG_AI);
    let Some(tag_element) = auth_tags.next() else {
        return Err(Gs1Error::InvalidAuthTag {
            reason: "missing AI 91 authentication tag element".to_owned(),
        });
    };
    if auth_tags.next().is_some() {
        return Err(Gs1Error::InvalidAuthTag {
            reason: "multiple AI 91 authentication tag elements present".to_owned(),
        });
    }
    verify_auth_tag(key, elements, tag_element.value(), bit_length)
}

fn verify_payload_tag(
    key: &ShortAuthTagKey,
    payload: &[u8],
    candidate_tag: &str,
    bit_length: TagBitLength,
) -> Result<(), Gs1Error> {
    validate_element(AUTH_TAG_AI, candidate_tag).map_err(|err| Gs1Error::InvalidAuthTag {
        reason: err.to_string(),
    })?;

    key.verify(Domain::LabelTag, payload, bit_length, candidate_tag)
        .map_err(|err| match err {
            CryptoError::VerificationFailed => Gs1Error::AuthTagVerificationFailed,
            other => Gs1Error::InvalidAuthTag {
                reason: other.to_string(),
            },
        })
}

/// Computes an AI `91` `KMAC256` tag over caller-supplied raw payload bytes.
///
/// Intended for custom template expression payloads while still enforcing
/// [`Domain::LabelTag`] domain separation and valid GS1 AI `91` element syntax.
///
/// # Examples
///
/// ```
/// use zetik_crypto::{ShortAuthTagKey, TagBitLength};
/// use zetik_gs1::{compute_raw_auth_tag, verify_raw_auth_tag};
///
/// let key = ShortAuthTagKey::from_bytes([0x11_u8; 32]);
/// let tag_el = compute_raw_auth_tag(&key, b"custom-payload", TagBitLength::Bits96)
///     .expect("valid AI 91 element");
/// verify_raw_auth_tag(&key, b"custom-payload", tag_el.value(), TagBitLength::Bits96)
///     .expect("tag verifies");
/// ```
///
/// # Errors
///
/// Returns [`Gs1Error`] if the generated tag fails AI `91` syntax validation.
pub fn compute_raw_auth_tag(
    key: &ShortAuthTagKey,
    payload: impl AsRef<[u8]>,
    bit_length: TagBitLength,
) -> Result<Gs1Element, Gs1Error> {
    let tag = key.compute(Domain::LabelTag, payload, bit_length);
    Gs1Element::new(AUTH_TAG_AI, tag.as_str())
}

/// Verifies an AI `91` `KMAC256` tag over caller-supplied raw payload bytes in constant time.
///
/// Validates AI `91` syntax on `candidate_tag` and delegates Base32 Crockford
/// normalization and constant-time comparison to `zetik-crypto` under [`Domain::LabelTag`].
///
/// # Errors
///
/// Returns [`Gs1Error::InvalidAuthTag`] if `candidate_tag` violates AI `91` syntax
/// or Base32 Crockford encoding/length, or [`Gs1Error::AuthTagVerificationFailed`]
/// if constant-time verification fails.
pub fn verify_raw_auth_tag(
    key: &ShortAuthTagKey,
    payload: impl AsRef<[u8]>,
    candidate_tag: impl AsRef<str>,
    bit_length: TagBitLength,
) -> Result<(), Gs1Error> {
    verify_payload_tag(key, payload.as_ref(), candidate_tag.as_ref(), bit_length)
}
