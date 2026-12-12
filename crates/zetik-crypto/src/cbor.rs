//! Shared deterministic RFC 8949 CBOR codec for every Zetik wire artifact.
//!
//! This is the one CBOR implementation of the workspace. `zetik-edge` (`print_ledger`
//! payloads), `zetik-hub` (ledger inspection), `zetik-assist` (`.zdiag`, `.zfix`) and
//! `zetik-license` (`.zlic`, License Delegation Certificates) all build on it, so a
//! payload hashed or signed by one crate decodes to the same value in every other.
//!
//! # Data model
//!
//! [`CborValue`] covers the subset Zetik artifacts need: integers, byte and text strings,
//! arrays, text-keyed maps, booleans and `null`. Floating-point numbers, tags,
//! indefinite-length items and other simple values are refused, because they either
//! break determinism or have no use in industrial audit payloads.
//!
//! # Encoding
//!
//! [`encode_canonical`] follows RFC 8949 Section 4.2.1 (core deterministic encoding):
//! shortest-form heads, definite lengths, and map keys sorted by the bytewise order of
//! their encodings.
//!
//! # Decoding
//!
//! Both decoders are bounded by [`DecodeLimits`]: the input length is checked before any
//! work, nesting depth is capped, and collection pre-allocation never trusts a length
//! prefix. Pick the decoder by what the bytes are used for:
//!
//! - [`decode`] accepts any well-formed encoding of the data model. Use it to read stored
//!   or received payloads that are not authenticated as bytes.
//! - [`decode_canonical`] also requires the input to be the exact canonical encoding of
//!   the decoded value. Use it for signed or hashed artifacts, so one value has exactly
//!   one accepted byte string.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use thiserror::Error;

/// Major type 0: unsigned integer (RFC 8949 Section 3.1).
const MAJOR_UNSIGNED: u8 = 0;
/// Major type 1: negative integer.
const MAJOR_NEGATIVE: u8 = 1;
/// Major type 2: byte string.
const MAJOR_BYTES: u8 = 2;
/// Major type 3: UTF-8 text string.
const MAJOR_TEXT: u8 = 3;
/// Major type 4: array of data items.
const MAJOR_ARRAY: u8 = 4;
/// Major type 5: map of pairs of data items.
const MAJOR_MAP: u8 = 5;
/// Major type 6: tagged data item.
const MAJOR_TAG: u8 = 6;

/// Simple value `false` (RFC 8949 Section 3.3).
const CBOR_FALSE: u8 = 0xf4;
/// Simple value `true`.
const CBOR_TRUE: u8 = 0xf5;
/// Simple value `null`.
const CBOR_NULL: u8 = 0xf6;

/// Additional information value: the argument follows in 1 byte.
const INFO_U8: u8 = 0x18;
/// Additional information value: the argument follows in 2 bytes.
const INFO_U16: u8 = 0x19;
/// Additional information value: the argument follows in 4 bytes.
const INFO_U32: u8 = 0x1a;
/// Additional information value: the argument follows in 8 bytes.
const INFO_U64: u8 = 0x1b;
/// Additional information value announcing an indefinite length.
const INFO_INDEFINITE: u8 = 0x1f;

/// Upper bound on any collection capacity reserved from an untrusted length prefix.
const MAX_PREALLOC: usize = 1024;

/// Deterministic CBOR data item.
///
/// `Integer` and `Unsigned` share one wire form for non-negative values: both encode as
/// major type 0, and decoding a non-negative integer always yields `Unsigned`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CborValue {
    /// CBOR `null` simple value.
    Null,
    /// CBOR boolean.
    Bool(bool),
    /// Signed 64-bit integer (negative values decode into this variant).
    Integer(i64),
    /// Unsigned 64-bit integer (non-negative values decode into this variant).
    Unsigned(u64),
    /// Byte string (major type 2).
    Bytes(Vec<u8>),
    /// UTF-8 text string (major type 3).
    Text(String),
    /// Array of data items (major type 4).
    Array(Vec<Self>),
    /// Text-keyed map (major type 5), encoded in canonical key order.
    Map(BTreeMap<String, Self>),
}

impl CborValue {
    /// Returns the value under `key` when `self` is a map holding it.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        self.as_map().and_then(|map| map.get(key))
    }

    /// Returns the text when `self` is a text string.
    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    /// Returns the bytes when `self` is a byte string.
    #[must_use]
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// Returns the integer when `self` is a non-negative integer.
    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Unsigned(n) => Some(*n),
            Self::Integer(n) => u64::try_from(*n).ok(),
            _ => None,
        }
    }

    /// Returns the integer when `self` is an integer that fits `i64`.
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Integer(n) => Some(*n),
            Self::Unsigned(n) => i64::try_from(*n).ok(),
            _ => None,
        }
    }

    /// Returns the boolean when `self` is a boolean.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Returns the items when `self` is an array.
    #[must_use]
    pub fn as_array(&self) -> Option<&[Self]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    /// Returns the entries when `self` is a map.
    #[must_use]
    pub fn as_map(&self) -> Option<&BTreeMap<String, Self>> {
        match self {
            Self::Map(map) => Some(map),
            _ => None,
        }
    }
}

/// Bounds enforced by [`decode`] and [`decode_canonical`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeLimits {
    /// Largest accepted input, in bytes, checked before decoding starts.
    pub max_input_bytes: usize,
    /// Deepest accepted nesting; the top-level item sits at depth 0.
    pub max_depth: usize,
}

impl DecodeLimits {
    /// General-purpose limits: 64 MiB of input and 64 nesting levels.
    ///
    /// Artifact parsers with a smaller format cap (for example a ~5 KB `.zlic`) should
    /// pass their own tighter limits.
    pub const DEFAULT: Self = Self::new(64 * 1024 * 1024, 64);

    /// Creates limits from a byte cap and a depth cap.
    #[must_use]
    pub const fn new(max_input_bytes: usize, max_depth: usize) -> Self {
        Self {
            max_input_bytes,
            max_depth,
        }
    }
}

impl Default for DecodeLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Reason a CBOR input was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum CborError {
    /// The input is longer than [`DecodeLimits::max_input_bytes`].
    #[error("CBOR input of {len} bytes exceeds the {max}-byte limit")]
    InputTooLarge {
        /// Input length in bytes.
        len: usize,
        /// Configured limit in bytes.
        max: usize,
    },
    /// Nesting goes deeper than [`DecodeLimits::max_depth`].
    #[error("CBOR nesting exceeds the maximum depth of {max}")]
    DepthExceeded {
        /// Configured depth limit.
        max: usize,
    },
    /// The input ends inside a data item, or a length prefix points past the end.
    #[error("truncated CBOR input")]
    Truncated,
    /// Bytes remain after the top-level data item.
    #[error("{remaining} unexpected trailing bytes after the CBOR data item")]
    TrailingBytes {
        /// Number of bytes left over.
        remaining: usize,
    },
    /// A floating-point number was found; deterministic payloads use integers only.
    #[error("floating-point numbers are not allowed in deterministic CBOR")]
    FloatRejected,
    /// An indefinite-length string, array or map was found.
    #[error("indefinite-length items are not allowed in deterministic CBOR")]
    IndefiniteLength,
    /// A tagged data item (major type 6) was found.
    #[error("CBOR tags are not allowed in deterministic CBOR")]
    TagRejected,
    /// A simple value other than `false`, `true` or `null` was found.
    #[error("unsupported CBOR simple value (initial byte 0x{0:02x})")]
    UnsupportedSimple(u8),
    /// The additional information value is reserved (28 to 30).
    #[error("reserved CBOR additional information value {0}")]
    ReservedAdditionalInfo(u8),
    /// A text string is not valid UTF-8.
    #[error("invalid UTF-8 in CBOR text string")]
    InvalidUtf8,
    /// A map key is not a text string.
    #[error("CBOR map keys must be text strings")]
    NonTextMapKey,
    /// A map holds the same key twice.
    #[error("duplicate CBOR map key")]
    DuplicateMapKey,
    /// A negative integer is below `i64::MIN`, or a length overflows `usize`.
    #[error("CBOR integer out of range")]
    IntegerOverflow,
    /// The input is well formed but not the canonical encoding of its value.
    #[error("CBOR input is not in RFC 8949 Section 4.2 deterministic form")]
    NonCanonical,
}

/// Encodes `value` with RFC 8949 Section 4.2.1 core deterministic encoding rules.
#[must_use]
pub fn encode_canonical(value: &CborValue) -> Vec<u8> {
    let mut buf = Vec::new();
    encode_value(value, &mut buf);
    buf
}

/// Decodes exactly one data item spanning all of `bytes`, within `limits`.
///
/// Accepts any well-formed encoding of the [`CborValue`] model, canonical or not.
///
/// # Errors
///
/// Returns a [`CborError`] when the input exceeds `limits`, is truncated or malformed,
/// has trailing bytes, or uses floats, tags, indefinite lengths, unsupported simple
/// values, non-text or duplicate map keys.
pub fn decode(bytes: &[u8], limits: &DecodeLimits) -> Result<CborValue, CborError> {
    if bytes.len() > limits.max_input_bytes {
        return Err(CborError::InputTooLarge {
            len: bytes.len(),
            max: limits.max_input_bytes,
        });
    }
    let mut reader = Reader {
        buf: bytes,
        pos: 0,
        max_depth: limits.max_depth,
    };
    let value = reader.value(0)?;
    let remaining = bytes.len() - reader.pos;
    if remaining != 0 {
        return Err(CborError::TrailingBytes { remaining });
    }
    Ok(value)
}

/// Decodes like [`decode`], then requires `bytes` to be the canonical encoding.
///
/// Use this for signed or hashed artifacts so that one value has exactly one accepted
/// byte string.
///
/// # Errors
///
/// Returns every error of [`decode`], and [`CborError::NonCanonical`] when the input
/// differs from [`encode_canonical`] of the decoded value (non-shortest heads, unsorted
/// map keys).
pub fn decode_canonical(bytes: &[u8], limits: &DecodeLimits) -> Result<CborValue, CborError> {
    let value = decode(bytes, limits)?;
    if encode_canonical(&value) != bytes {
        return Err(CborError::NonCanonical);
    }
    Ok(value)
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    max_depth: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], CborError> {
        let end = self.pos.checked_add(len).ok_or(CborError::Truncated)?;
        let slice = self.buf.get(self.pos..end).ok_or(CborError::Truncated)?;
        self.pos = end;
        Ok(slice)
    }

    fn take_array<const N: usize>(&mut self) -> Result<[u8; N], CborError> {
        let slice = self.take(N)?;
        let mut out = [0_u8; N];
        out.copy_from_slice(slice);
        Ok(out)
    }

    fn argument(&mut self, info: u8) -> Result<u64, CborError> {
        match info {
            0..=23 => Ok(u64::from(info)),
            INFO_U8 => Ok(u64::from(self.take_array::<1>()?[0])),
            INFO_U16 => Ok(u64::from(u16::from_be_bytes(self.take_array()?))),
            INFO_U32 => Ok(u64::from(u32::from_be_bytes(self.take_array()?))),
            INFO_U64 => Ok(u64::from_be_bytes(self.take_array()?)),
            INFO_INDEFINITE => Err(CborError::IndefiniteLength),
            reserved => Err(CborError::ReservedAdditionalInfo(reserved)),
        }
    }

    fn length(&mut self, info: u8) -> Result<usize, CborError> {
        usize::try_from(self.argument(info)?).map_err(|_| CborError::IntegerOverflow)
    }

    fn value(&mut self, depth: usize) -> Result<CborValue, CborError> {
        if depth > self.max_depth {
            return Err(CborError::DepthExceeded {
                max: self.max_depth,
            });
        }
        let initial = self.take_array::<1>()?[0];
        let info = initial & 0x1f;
        match initial >> 5 {
            MAJOR_UNSIGNED => self.argument(info).map(CborValue::Unsigned),
            MAJOR_NEGATIVE => {
                let magnitude =
                    i64::try_from(self.argument(info)?).map_err(|_| CborError::IntegerOverflow)?;
                Ok(CborValue::Integer(-1 - magnitude))
            }
            MAJOR_BYTES => {
                let len = self.length(info)?;
                Ok(CborValue::Bytes(self.take(len)?.to_vec()))
            }
            MAJOR_TEXT => {
                let len = self.length(info)?;
                let raw = self.take(len)?;
                let text = std::str::from_utf8(raw).map_err(|_| CborError::InvalidUtf8)?;
                Ok(CborValue::Text(text.to_owned()))
            }
            MAJOR_ARRAY => {
                let len = self.length(info)?;
                let mut items = Vec::with_capacity(len.min(MAX_PREALLOC));
                for _ in 0..len {
                    items.push(self.value(depth + 1)?);
                }
                Ok(CborValue::Array(items))
            }
            MAJOR_MAP => {
                let len = self.length(info)?;
                let mut map = BTreeMap::new();
                for _ in 0..len {
                    let CborValue::Text(key) = self.value(depth + 1)? else {
                        return Err(CborError::NonTextMapKey);
                    };
                    let value = self.value(depth + 1)?;
                    if map.insert(key, value).is_some() {
                        return Err(CborError::DuplicateMapKey);
                    }
                }
                Ok(CborValue::Map(map))
            }
            MAJOR_TAG => Err(CborError::TagRejected),
            _ => match initial {
                CBOR_FALSE => Ok(CborValue::Bool(false)),
                CBOR_TRUE => Ok(CborValue::Bool(true)),
                CBOR_NULL => Ok(CborValue::Null),
                0xf9..=0xfb => Err(CborError::FloatRejected),
                0xff => Err(CborError::IndefiniteLength),
                other => Err(CborError::UnsupportedSimple(other)),
            },
        }
    }
}

fn encode_value(value: &CborValue, buf: &mut Vec<u8>) {
    match value {
        CborValue::Null => buf.push(CBOR_NULL),
        CborValue::Bool(false) => buf.push(CBOR_FALSE),
        CborValue::Bool(true) => buf.push(CBOR_TRUE),
        CborValue::Unsigned(n) => encode_head(MAJOR_UNSIGNED, *n, buf),
        CborValue::Integer(n) => match u64::try_from(*n) {
            Ok(non_negative) => encode_head(MAJOR_UNSIGNED, non_negative, buf),
            // RFC 8949 Section 3.1: a negative integer `n` is encoded as `-1 - n`,
            // which is `!n` in two's complement and always fits in `u64`.
            Err(_) => encode_head(MAJOR_NEGATIVE, (!*n).cast_unsigned(), buf),
        },
        CborValue::Bytes(bytes) => {
            encode_len(MAJOR_BYTES, bytes.len(), buf);
            buf.extend_from_slice(bytes);
        }
        CborValue::Text(text) => encode_text(text, buf),
        CborValue::Array(items) => {
            encode_len(MAJOR_ARRAY, items.len(), buf);
            for item in items {
                encode_value(item, buf);
            }
        }
        CborValue::Map(entries) => {
            encode_len(MAJOR_MAP, entries.len(), buf);
            // RFC 8949 Section 4.2.1: sort by the bytewise order of the encoded keys.
            let mut pairs: Vec<(Vec<u8>, &CborValue)> = entries
                .iter()
                .map(|(key, val)| {
                    let mut key_buf = Vec::with_capacity(key.len() + 9);
                    encode_text(key, &mut key_buf);
                    (key_buf, val)
                })
                .collect();
            pairs.sort_by(|(a, _), (b, _)| a.cmp(b));
            for (key_bytes, val) in pairs {
                buf.extend_from_slice(&key_bytes);
                encode_value(val, buf);
            }
        }
    }
}

fn encode_text(text: &str, buf: &mut Vec<u8>) {
    encode_len(MAJOR_TEXT, text.len(), buf);
    buf.extend_from_slice(text.as_bytes());
}

fn encode_len(major: u8, len: usize, buf: &mut Vec<u8>) {
    // `usize` is at most 64 bits on every supported target.
    encode_head(major, u64::try_from(len).unwrap_or(u64::MAX), buf);
}

fn encode_head(major: u8, arg: u64, buf: &mut Vec<u8>) {
    let major = major << 5;
    if let Ok(small) = u8::try_from(arg)
        && small < INFO_U8
    {
        buf.push(major | small);
    } else if let Ok(v) = u8::try_from(arg) {
        buf.push(major | INFO_U8);
        buf.push(v);
    } else if let Ok(v) = u16::try_from(arg) {
        buf.push(major | INFO_U16);
        buf.extend_from_slice(&v.to_be_bytes());
    } else if let Ok(v) = u32::try_from(arg) {
        buf.push(major | INFO_U32);
        buf.extend_from_slice(&v.to_be_bytes());
    } else {
        buf.push(major | INFO_U64);
        buf.extend_from_slice(&arg.to_be_bytes());
    }
}
