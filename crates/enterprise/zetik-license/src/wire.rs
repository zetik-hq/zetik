//! Shared framing for signed license artifacts: `magic || suite || payload || signature`.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use zetik_crypto::cbor::{CborValue, DecodeLimits, decode_canonical, encode_canonical};
use zetik_crypto::{
    CompositeSignature, CompositeSigningKey, CompositeVerifyingKey, Domain, SuiteId,
};

use crate::error::LicenseError;

/// Length of every artifact magic header.
pub(crate) const MAGIC_LEN: usize = 8;

/// Serialized `Ed25519 + ML-DSA-87` signature length: suite byte + 64 + 4627 (FIPS 204).
pub(crate) const ML_DSA_87_SIGNATURE_LEN: usize = 1 + 64 + 4627;
/// Serialized `Ed25519 + SLH-DSA-SHA2-256s` signature length: suite byte + 64 + 29 792 (FIPS 205).
pub(crate) const SLH_DSA_256S_SIGNATURE_LEN: usize = 1 + 64 + 29_792;

/// Maximum CBOR nesting accepted in a license or certificate payload.
const PAYLOAD_MAX_DEPTH: usize = 4;
/// Longest text value accepted in an identifier field.
pub(crate) const MAX_ID_LEN: usize = 128;

/// Static description of one signed artifact type.
pub(crate) struct ArtifactKind {
    pub(crate) magic: &'static [u8; MAGIC_LEN],
    pub(crate) suite: SuiteId,
    pub(crate) domain: Domain,
    pub(crate) signature_len: usize,
    pub(crate) max_bytes: usize,
}

impl ArtifactKind {
    fn signed_message(&self, payload: &[u8]) -> Vec<u8> {
        let mut message = Vec::with_capacity(MAGIC_LEN + 1 + payload.len());
        message.extend_from_slice(self.magic);
        message.push(self.suite.as_byte());
        message.extend_from_slice(payload);
        message
    }

    /// Encodes `payload` canonically, signs it, and frames the artifact bytes.
    pub(crate) fn seal(
        &self,
        payload: &CborValue,
        key: &CompositeSigningKey,
    ) -> Result<Vec<u8>, LicenseError> {
        if key.suite() != self.suite {
            return Err(LicenseError::WrongKeySuite {
                expected: suite_name(self.suite),
                actual: key.suite().to_string(),
            });
        }
        let payload_bytes = encode_canonical(payload);
        let message = self.signed_message(&payload_bytes);
        let signature = key
            .sign(self.domain, &message)
            .map_err(|err| LicenseError::Crypto(err.to_string()))?;
        let mut out = message;
        out.extend_from_slice(&signature.to_bytes());
        if out.len() > self.max_bytes {
            return Err(LicenseError::InputTooLarge {
                len: out.len(),
                max: self.max_bytes,
            });
        }
        Ok(out)
    }

    /// Checks the frame, verifies the signature with `key`, and decodes the payload map.
    pub(crate) fn open(
        &self,
        bytes: &[u8],
        key: &CompositeVerifyingKey,
    ) -> Result<BTreeMap<String, CborValue>, LicenseError> {
        let (payload, signature) = self.split(bytes)?;
        let message = &bytes[..bytes.len() - self.signature_len];
        key.verify(self.domain, message, &signature)
            .map_err(|_| LicenseError::SignatureInvalid)?;
        decode_payload(payload)
    }

    /// Checks the frame and decodes the payload map without verifying the signature.
    ///
    /// Used only to read the routing field (`issuer_key_id`) before the real verification.
    pub(crate) fn peek(&self, bytes: &[u8]) -> Result<BTreeMap<String, CborValue>, LicenseError> {
        let (payload, _) = self.split(bytes)?;
        decode_payload(payload)
    }

    fn split<'a>(&self, bytes: &'a [u8]) -> Result<(&'a [u8], CompositeSignature), LicenseError> {
        if bytes.len() > self.max_bytes {
            return Err(LicenseError::InputTooLarge {
                len: bytes.len(),
                max: self.max_bytes,
            });
        }
        if bytes.len() < MAGIC_LEN + 1 {
            return Err(LicenseError::Truncated);
        }
        if &bytes[..MAGIC_LEN] != self.magic {
            return Err(LicenseError::BadMagic);
        }
        let suite_byte = bytes[MAGIC_LEN];
        if suite_byte != self.suite.as_byte() {
            return Err(LicenseError::UnexpectedSuite(suite_byte));
        }
        if bytes.len() < MAGIC_LEN + 1 + self.signature_len + 1 {
            return Err(LicenseError::Truncated);
        }
        let split_at = bytes.len() - self.signature_len;
        let signature = CompositeSignature::from_bytes(&bytes[split_at..])
            .map_err(|_| LicenseError::SignatureInvalid)?;
        if signature.suite() != self.suite {
            return Err(LicenseError::SignatureInvalid);
        }
        Ok((&bytes[MAGIC_LEN + 1..split_at], signature))
    }
}

fn decode_payload(payload: &[u8]) -> Result<BTreeMap<String, CborValue>, LicenseError> {
    let limits = DecodeLimits::new(payload.len(), PAYLOAD_MAX_DEPTH);
    match decode_canonical(payload, &limits)? {
        CborValue::Map(map) => Ok(map),
        _ => Err(LicenseError::InvalidField {
            field: "payload",
            reason: "must be a CBOR map",
        }),
    }
}

/// Human-readable suite name for error messages.
pub(crate) fn suite_name(suite: SuiteId) -> &'static str {
    match suite {
        SuiteId::Ed25519MlDsa87 => "Ed25519+ML-DSA-87",
        SuiteId::Ed25519SlhDsaSha2_256s => "Ed25519+SLH-DSA-SHA2-256s",
        _ => "unsupported",
    }
}

/// Typed reader over a decoded payload map that refuses unknown keys.
pub(crate) struct FieldReader {
    map: BTreeMap<String, CborValue>,
}

impl FieldReader {
    pub(crate) fn new(
        map: BTreeMap<String, CborValue>,
        allowed: &[&str],
    ) -> Result<Self, LicenseError> {
        if map.keys().any(|key| !allowed.contains(&key.as_str())) {
            return Err(LicenseError::InvalidField {
                field: "payload",
                reason: "contains an unknown key",
            });
        }
        Ok(Self { map })
    }

    pub(crate) fn opt(&self, field: &'static str) -> Option<&CborValue> {
        self.map.get(field)
    }

    fn req(&self, field: &'static str) -> Result<&CborValue, LicenseError> {
        self.map.get(field).ok_or(LicenseError::InvalidField {
            field,
            reason: "is missing",
        })
    }

    pub(crate) fn id(&self, field: &'static str) -> Result<String, LicenseError> {
        let value = self.req(field)?;
        read_id(field, value)
    }

    pub(crate) fn text(&self, field: &'static str) -> Result<&str, LicenseError> {
        self.req(field)?
            .as_text()
            .ok_or(LicenseError::InvalidField {
                field,
                reason: "must be text",
            })
    }

    pub(crate) fn bytes(&self, field: &'static str) -> Result<&[u8], LicenseError> {
        self.req(field)?
            .as_bytes()
            .ok_or(LicenseError::InvalidField {
                field,
                reason: "must be a byte string",
            })
    }

    pub(crate) fn i64(&self, field: &'static str) -> Result<i64, LicenseError> {
        self.req(field)?.as_i64().ok_or(LicenseError::InvalidField {
            field,
            reason: "must be a 64-bit integer",
        })
    }

    pub(crate) fn u64(&self, field: &'static str) -> Result<u64, LicenseError> {
        self.req(field)?.as_u64().ok_or(LicenseError::InvalidField {
            field,
            reason: "must be an unsigned integer",
        })
    }

    pub(crate) fn id_list(
        &self,
        field: &'static str,
        max_items: usize,
    ) -> Result<Vec<String>, LicenseError> {
        let items = self
            .req(field)?
            .as_array()
            .ok_or(LicenseError::InvalidField {
                field,
                reason: "must be an array",
            })?;
        if items.len() > max_items {
            return Err(LicenseError::InvalidField {
                field,
                reason: "has too many entries",
            });
        }
        items.iter().map(|item| read_id(field, item)).collect()
    }
}

/// Reads an identifier: 1..=128 chars of `A-Z a-z 0-9 . _ - :`.
pub(crate) fn read_id(field: &'static str, value: &CborValue) -> Result<String, LicenseError> {
    let text = value.as_text().ok_or(LicenseError::InvalidField {
        field,
        reason: "must be text",
    })?;
    validate_id(field, text)?;
    Ok(text.to_owned())
}

/// Validates the identifier grammar shared by every id field.
pub(crate) fn validate_id(field: &'static str, text: &str) -> Result<(), LicenseError> {
    let well_formed = !text.is_empty()
        && text.len() <= MAX_ID_LEN
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'));
    if well_formed {
        Ok(())
    } else {
        Err(LicenseError::InvalidField {
            field,
            reason: "must be 1-128 characters of A-Z, a-z, 0-9, '.', '_', '-', ':'",
        })
    }
}

/// Builds a text array value from identifiers.
pub(crate) fn id_array(items: &[String]) -> CborValue {
    CborValue::Array(items.iter().cloned().map(CborValue::Text).collect())
}
