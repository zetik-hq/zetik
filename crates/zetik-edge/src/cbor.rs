//! Edge adapter over the shared deterministic CBOR codec of `zetik-crypto`.
//!
//! The codec itself lives in [`zetik_crypto::cbor`]. This module maps its errors onto
//! [`EdgeError::Cbor`] and adds the JSON bridge used by ledger payloads and label
//! documents.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use serde_json::Value as JsonValue;
use zetik_crypto::cbor::{self, DecodeLimits};

use crate::error::EdgeError;

pub use zetik_crypto::cbor::CborValue;

/// Converts a [`serde_json::Value`] into a deterministic [`CborValue`].
///
/// Non-negative integers become [`CborValue::Unsigned`], negative integers
/// [`CborValue::Integer`], and objects text-keyed maps.
///
/// # Errors
///
/// Returns [`EdgeError::Cbor`] if the JSON contains floating-point numbers,
/// which are disallowed in deterministic industrial audit payloads.
pub fn cbor_from_json(value: &JsonValue) -> Result<CborValue, EdgeError> {
    match value {
        JsonValue::Null => Ok(CborValue::Null),
        JsonValue::Bool(b) => Ok(CborValue::Bool(*b)),
        JsonValue::Number(num) => {
            if let Some(u) = num.as_u64() {
                Ok(CborValue::Unsigned(u))
            } else if let Some(i) = num.as_i64() {
                Ok(CborValue::Integer(i))
            } else {
                Err(EdgeError::Cbor(format!(
                    "non-integer JSON number '{num}' is disallowed in deterministic CBOR"
                )))
            }
        }
        JsonValue::String(s) => Ok(CborValue::Text(s.clone())),
        JsonValue::Array(items) => items
            .iter()
            .map(cbor_from_json)
            .collect::<Result<Vec<_>, _>>()
            .map(CborValue::Array),
        JsonValue::Object(entries) => {
            let mut map = BTreeMap::new();
            for (k, v) in entries {
                map.insert(k.clone(), cbor_from_json(v)?);
            }
            Ok(CborValue::Map(map))
        }
    }
}

/// Converts a [`CborValue`] into a [`serde_json::Value`].
///
/// Byte strings become arrays of numbers, since JSON has no byte string type.
#[must_use]
pub fn cbor_to_json(value: &CborValue) -> JsonValue {
    match value {
        CborValue::Null => JsonValue::Null,
        CborValue::Bool(b) => JsonValue::Bool(*b),
        CborValue::Integer(i) => JsonValue::Number(serde_json::Number::from(*i)),
        CborValue::Unsigned(u) => JsonValue::Number(serde_json::Number::from(*u)),
        CborValue::Bytes(bytes) => JsonValue::Array(
            bytes
                .iter()
                .map(|&b| JsonValue::Number(serde_json::Number::from(b)))
                .collect(),
        ),
        CborValue::Text(s) => JsonValue::String(s.clone()),
        CborValue::Array(items) => JsonValue::Array(items.iter().map(cbor_to_json).collect()),
        CborValue::Map(entries) => JsonValue::Object(
            entries
                .iter()
                .map(|(k, v)| (k.clone(), cbor_to_json(v)))
                .collect(),
        ),
    }
}

/// Decodes an RFC 8949 CBOR payload into a [`CborValue`].
///
/// Uses [`zetik_crypto::cbor::decode`] with [`DecodeLimits::DEFAULT`].
///
/// # Errors
///
/// Returns [`EdgeError::Cbor`] if the payload is truncated, malformed, too large or too
/// deeply nested, uses floats, tags or other unsupported items, repeats a map key, or
/// has trailing bytes.
pub fn decode_deterministic_cbor(bytes: &[u8]) -> Result<CborValue, EdgeError> {
    cbor::decode(bytes, &DecodeLimits::DEFAULT).map_err(|err| EdgeError::Cbor(err.to_string()))
}

/// Encodes `value` using RFC 8949 Section 4.2 core deterministic CBOR rules.
///
/// Delegates to [`zetik_crypto::cbor::encode_canonical`].
#[must_use]
pub fn encode_deterministic_cbor(value: &CborValue) -> Vec<u8> {
    cbor::encode_canonical(value)
}
