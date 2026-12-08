//! Deterministic RFC 8949 Section 4.2 CBOR encoder for ledger payloads.

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use crate::error::EdgeError;

/// Major type 0: unsigned integer (RFC 8949 Section 3.1).
const MAJOR_UNSIGNED: u8 = 0 << 5;
/// Major type 1: negative integer (RFC 8949 Section 3.1).
const MAJOR_NEGATIVE: u8 = 1 << 5;
/// Major type 2: byte string (RFC 8949 Section 3.1).
const MAJOR_BYTES: u8 = 2 << 5;
/// Major type 3: UTF-8 text string (RFC 8949 Section 3.1).
const MAJOR_TEXT: u8 = 3 << 5;
/// Major type 4: array of data items (RFC 8949 Section 3.1).
const MAJOR_ARRAY: u8 = 4 << 5;
/// Major type 5: map of pairs of data items (RFC 8949 Section 3.1).
const MAJOR_MAP: u8 = 5 << 5;

/// Simple value `false` (RFC 8949 Section 3.3).
const CBOR_FALSE: u8 = 0xf4;
/// Simple value `true` (RFC 8949 Section 3.3).
const CBOR_TRUE: u8 = 0xf5;
/// Simple value `null` (RFC 8949 Section 3.3).
const CBOR_NULL: u8 = 0xf6;

/// Canonical CBOR value model supporting deterministic RFC 8949 Section 4.2 encoding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CborValue {
    /// CBOR `null` simple value.
    Null,
    /// CBOR boolean (`true` or `false`).
    Bool(bool),
    /// Signed 64-bit integer encoded in minimal CBOR form.
    Integer(i64),
    /// Unsigned 64-bit integer encoded in minimal CBOR form.
    Unsigned(u64),
    /// Raw byte string (major type 2).
    Bytes(Vec<u8>),
    /// UTF-8 text string (major type 3).
    Text(String),
    /// Ordered sequence of CBOR values (major type 4).
    Array(Vec<Self>),
    /// String-keyed map encoded with RFC 8949 canonical key ordering.
    Map(BTreeMap<String, Self>),
}

impl CborValue {
    /// Converts a [`serde_json::Value`] into a deterministic [`CborValue`].
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Cbor`] if the JSON contains floating-point numbers,
    /// which are disallowed in deterministic industrial audit payloads.
    pub fn from_json(value: &JsonValue) -> Result<Self, EdgeError> {
        match value {
            JsonValue::Null => Ok(Self::Null),
            JsonValue::Bool(b) => Ok(Self::Bool(*b)),
            JsonValue::Number(num) => {
                if let Some(u) = num.as_u64() {
                    Ok(Self::Unsigned(u))
                } else if let Some(i) = num.as_i64() {
                    Ok(Self::Integer(i))
                } else {
                    Err(EdgeError::Cbor(format!(
                        "non-integer JSON number '{num}' is disallowed in deterministic CBOR"
                    )))
                }
            }
            JsonValue::String(s) => Ok(Self::Text(s.clone())),
            JsonValue::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(Self::from_json(item)?);
                }
                Ok(Self::Array(out))
            }
            JsonValue::Object(entries) => {
                let mut map = BTreeMap::new();
                for (k, v) in entries {
                    map.insert(k.clone(), Self::from_json(v)?);
                }
                Ok(Self::Map(map))
            }
        }
    }
}

/// Encodes `value` using RFC 8949 Section 4.2 core deterministic CBOR rules.
///
/// Integers use shortest-form representation and map keys are sorted in
/// bytewise lexicographic order of their CBOR encodings.
#[must_use]
pub fn encode_deterministic_cbor(value: &CborValue) -> Vec<u8> {
    let mut buf = Vec::new();
    encode_value(value, &mut buf);
    buf
}

fn encode_value(value: &CborValue, buf: &mut Vec<u8>) {
    match value {
        CborValue::Null => buf.push(CBOR_NULL),
        CborValue::Bool(false) => buf.push(CBOR_FALSE),
        CborValue::Bool(true) => buf.push(CBOR_TRUE),
        CborValue::Unsigned(n) => encode_head(MAJOR_UNSIGNED, *n, buf),
        CborValue::Integer(n) => {
            if *n >= 0 {
                encode_head(MAJOR_UNSIGNED, n.cast_unsigned(), buf);
            } else {
                // RFC 8949 Section 3.1: negative integer value is -1 - arg.
                let arg = (-1_i128 - i128::from(*n)).unsigned_abs();
                let arg_u64 = u64::try_from(arg).unwrap_or(u64::MAX);
                encode_head(MAJOR_NEGATIVE, arg_u64, buf);
            }
        }
        CborValue::Bytes(bytes) => {
            encode_head(
                MAJOR_BYTES,
                u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                buf,
            );
            buf.extend_from_slice(bytes);
        }
        CborValue::Text(text) => {
            encode_head(
                MAJOR_TEXT,
                u64::try_from(text.len()).unwrap_or(u64::MAX),
                buf,
            );
            buf.extend_from_slice(text.as_bytes());
        }
        CborValue::Array(items) => {
            encode_head(
                MAJOR_ARRAY,
                u64::try_from(items.len()).unwrap_or(u64::MAX),
                buf,
            );
            for item in items {
                encode_value(item, buf);
            }
        }
        CborValue::Map(entries) => {
            encode_head(
                MAJOR_MAP,
                u64::try_from(entries.len()).unwrap_or(u64::MAX),
                buf,
            );
            // RFC 8949 Section 4.2.1: keys sorted by bytewise lexicographic order of encoded keys.
            let mut encoded_pairs: Vec<(Vec<u8>, &CborValue)> = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                let mut key_buf = Vec::with_capacity(k.len() + 9);
                encode_head(
                    MAJOR_TEXT,
                    u64::try_from(k.len()).unwrap_or(u64::MAX),
                    &mut key_buf,
                );
                key_buf.extend_from_slice(k.as_bytes());
                encoded_pairs.push((key_buf, v));
            }
            encoded_pairs.sort_by(|(a, _), (b, _)| a.cmp(b));
            for (key_bytes, val) in encoded_pairs {
                buf.extend_from_slice(&key_bytes);
                encode_value(val, buf);
            }
        }
    }
}

fn encode_head(major: u8, arg: u64, buf: &mut Vec<u8>) {
    if let Ok(small) = u8::try_from(arg)
        && small <= 23
    {
        buf.push(major | small);
    } else if let Ok(v) = u8::try_from(arg) {
        buf.push(major | 0x18);
        buf.push(v);
    } else if let Ok(v) = u16::try_from(arg) {
        buf.push(major | 0x19);
        buf.extend_from_slice(&v.to_be_bytes());
    } else if let Ok(v) = u32::try_from(arg) {
        buf.push(major | 0x1a);
        buf.extend_from_slice(&v.to_be_bytes());
    } else {
        buf.push(major | 0x1b);
        buf.extend_from_slice(&arg.to_be_bytes());
    }
}
