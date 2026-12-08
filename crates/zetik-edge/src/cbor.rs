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

    /// Converts this [`CborValue`] back into a [`serde_json::Value`].
    #[must_use]
    pub fn to_json(&self) -> JsonValue {
        match self {
            Self::Null => JsonValue::Null,
            Self::Bool(b) => JsonValue::Bool(*b),
            Self::Integer(i) => JsonValue::Number(serde_json::Number::from(*i)),
            Self::Unsigned(u) => JsonValue::Number(serde_json::Number::from(*u)),
            Self::Bytes(bytes) => JsonValue::Array(
                bytes
                    .iter()
                    .map(|&b| JsonValue::Number(serde_json::Number::from(b)))
                    .collect(),
            ),
            Self::Text(s) => JsonValue::String(s.clone()),
            Self::Array(items) => JsonValue::Array(items.iter().map(Self::to_json).collect()),
            Self::Map(entries) => {
                let mut map = serde_json::Map::with_capacity(entries.len());
                for (k, v) in entries {
                    map.insert(k.clone(), v.to_json());
                }
                JsonValue::Object(map)
            }
        }
    }
}

/// Maximum nesting depth permitted when decoding CBOR structures.
///
/// Prevents stack exhaustion from malformed or deeply nested CBOR payloads.
const MAX_CBOR_DEPTH: usize = 64;

/// Decodes an RFC 8949 CBOR payload into a [`CborValue`].
///
/// # Errors
///
/// Returns [`EdgeError::Cbor`] if the payload is truncated, malformed, exceeds
/// maximum nesting depth, uses unsupported major/simple types, or has trailing bytes.
pub fn decode_deterministic_cbor(bytes: &[u8]) -> Result<CborValue, EdgeError> {
    let mut cursor = 0_usize;
    let value = decode_value(bytes, &mut cursor, 0)?;
    if cursor != bytes.len() {
        return Err(EdgeError::Cbor(format!(
            "unexpected trailing bytes in CBOR payload ({} remaining)",
            bytes.len().saturating_sub(cursor)
        )));
    }
    Ok(value)
}

fn decode_value(bytes: &[u8], cursor: &mut usize, depth: usize) -> Result<CborValue, EdgeError> {
    if depth > MAX_CBOR_DEPTH {
        return Err(EdgeError::Cbor(
            "CBOR payload exceeds maximum nesting depth".to_owned(),
        ));
    }
    let initial = *bytes
        .get(*cursor)
        .ok_or_else(|| EdgeError::Cbor("unexpected end of CBOR input".to_owned()))?;
    *cursor += 1;

    let major = initial & 0xe0;
    let info = initial & 0x1f;

    match major {
        MAJOR_UNSIGNED => {
            let val = decode_arg(bytes, cursor, info)?;
            Ok(CborValue::Unsigned(val))
        }
        MAJOR_NEGATIVE => {
            let arg = decode_arg(bytes, cursor, info)?;
            let signed = -1_i128 - i128::from(arg);
            let val = i64::try_from(signed).map_err(|_| {
                EdgeError::Cbor(format!("negative CBOR integer {signed} overflows i64"))
            })?;
            Ok(CborValue::Integer(val))
        }
        MAJOR_BYTES => {
            let len = decode_len(bytes, cursor, info)?;
            let slice = take_slice(bytes, cursor, len)?;
            Ok(CborValue::Bytes(slice.to_vec()))
        }
        MAJOR_TEXT => {
            let len = decode_len(bytes, cursor, info)?;
            let slice = take_slice(bytes, cursor, len)?;
            let text = std::str::from_utf8(slice)
                .map_err(|err| EdgeError::Cbor(format!("invalid UTF-8 in CBOR text: {err}")))?;
            Ok(CborValue::Text(text.to_owned()))
        }
        MAJOR_ARRAY => {
            let len = decode_len(bytes, cursor, info)?;
            let mut items = Vec::with_capacity(len.min(1024));
            for _ in 0..len {
                items.push(decode_value(bytes, cursor, depth + 1)?);
            }
            Ok(CborValue::Array(items))
        }
        MAJOR_MAP => {
            let len = decode_len(bytes, cursor, info)?;
            let mut map = BTreeMap::new();
            for _ in 0..len {
                let key = match decode_value(bytes, cursor, depth + 1)? {
                    CborValue::Text(s) => s,
                    other => {
                        return Err(EdgeError::Cbor(format!(
                            "CBOR map keys must be UTF-8 text strings, got {other:?}"
                        )));
                    }
                };
                let val = decode_value(bytes, cursor, depth + 1)?;
                map.insert(key, val);
            }
            Ok(CborValue::Map(map))
        }
        _ => match initial {
            CBOR_FALSE => Ok(CborValue::Bool(false)),
            CBOR_TRUE => Ok(CborValue::Bool(true)),
            CBOR_NULL => Ok(CborValue::Null),
            other => Err(EdgeError::Cbor(format!(
                "unsupported CBOR initial byte 0x{other:02x}"
            ))),
        },
    }
}

fn decode_arg(bytes: &[u8], cursor: &mut usize, info: u8) -> Result<u64, EdgeError> {
    match info {
        0..=23 => Ok(u64::from(info)),
        0x18 => {
            let b = take_slice(bytes, cursor, 1)?;
            Ok(u64::from(b[0]))
        }
        0x19 => {
            let b = take_slice(bytes, cursor, 2)?;
            Ok(u64::from(u16::from_be_bytes([b[0], b[1]])))
        }
        0x1a => {
            let b = take_slice(bytes, cursor, 4)?;
            Ok(u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])))
        }
        0x1b => {
            let b = take_slice(bytes, cursor, 8)?;
            Ok(u64::from_be_bytes([
                b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
            ]))
        }
        other => Err(EdgeError::Cbor(format!(
            "unsupported CBOR additional info 0x{other:02x}"
        ))),
    }
}

fn decode_len(bytes: &[u8], cursor: &mut usize, info: u8) -> Result<usize, EdgeError> {
    let raw = decode_arg(bytes, cursor, info)?;
    usize::try_from(raw)
        .map_err(|_| EdgeError::Cbor(format!("CBOR length {raw} overflows platform usize")))
}

fn take_slice<'a>(bytes: &'a [u8], cursor: &mut usize, len: usize) -> Result<&'a [u8], EdgeError> {
    let end = cursor
        .checked_add(len)
        .ok_or_else(|| EdgeError::Cbor("CBOR slice offset overflow".to_owned()))?;
    let slice = bytes
        .get(*cursor..end)
        .ok_or_else(|| EdgeError::Cbor("truncated CBOR payload".to_owned()))?;
    *cursor = end;
    Ok(slice)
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
