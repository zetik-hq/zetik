//! Bounded RFC 8949 CBOR decoder for Edge `print_ledger` payloads.
//!
//! Mirrors the Edge encoder: definite lengths only, text map keys, no trailing bytes.
//! Allocation is capped up front so a forged length prefix cannot reserve memory.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

/// Maximum nesting depth accepted before the payload is rejected.
const MAX_DEPTH: usize = 64;
/// Upper bound on any pre-reserved collection capacity.
const MAX_PREALLOC: usize = 1024;

/// Decoded CBOR data item.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CborValue {
    Null,
    Bool(bool),
    Unsigned(u64),
    Integer(i64),
    Float,
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<CborValue>),
    Map(BTreeMap<String, CborValue>),
}

impl CborValue {
    /// Returns the map value under `key`, if `self` is a map holding it.
    pub(crate) fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Map(map) => map.get(key),
            _ => None,
        }
    }

    /// Renders a scalar as text: strings as-is, integers and booleans in decimal form.
    pub(crate) fn scalar_text(&self) -> Option<String> {
        match self {
            Self::Text(text) => Some(text.clone()),
            Self::Unsigned(n) => Some(n.to_string()),
            Self::Integer(n) => Some(n.to_string()),
            Self::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    }
}

/// Decodes exactly one CBOR data item spanning all of `bytes`.
///
/// Returns `None` for malformed, indefinite-length, too deeply nested, or trailing input.
pub(crate) fn decode(bytes: &[u8]) -> Option<CborValue> {
    let mut reader = Reader { buf: bytes, pos: 0 };
    let value = reader.value(0)?;
    (reader.pos == bytes.len()).then_some(value)
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        let slice = self.buf.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).and_then(|s| s.first().copied())
    }

    fn argument(&mut self, info: u8) -> Option<u64> {
        match info {
            0..=23 => Some(u64::from(info)),
            24 => self.byte().map(u64::from),
            25 => {
                let raw: [u8; 2] = self.take(2)?.try_into().ok()?;
                Some(u64::from(u16::from_be_bytes(raw)))
            }
            26 => {
                let raw: [u8; 4] = self.take(4)?.try_into().ok()?;
                Some(u64::from(u32::from_be_bytes(raw)))
            }
            27 => {
                let raw: [u8; 8] = self.take(8)?.try_into().ok()?;
                Some(u64::from_be_bytes(raw))
            }
            _ => None,
        }
    }

    fn length(&mut self, info: u8) -> Option<usize> {
        usize::try_from(self.argument(info)?).ok()
    }

    fn value(&mut self, depth: usize) -> Option<CborValue> {
        if depth > MAX_DEPTH {
            return None;
        }
        let head = self.byte()?;
        let info = head & 0x1f;
        match head >> 5 {
            0 => self.argument(info).map(CborValue::Unsigned),
            1 => {
                let magnitude = i64::try_from(self.argument(info)?).ok()?;
                (-1_i64).checked_sub(magnitude).map(CborValue::Integer)
            }
            2 => {
                let len = self.length(info)?;
                self.take(len).map(|s| CborValue::Bytes(s.to_vec()))
            }
            3 => {
                let len = self.length(info)?;
                let raw = self.take(len)?;
                std::str::from_utf8(raw)
                    .ok()
                    .map(|s| CborValue::Text(s.to_owned()))
            }
            4 => {
                let len = self.length(info)?;
                let mut items = Vec::with_capacity(len.min(MAX_PREALLOC));
                for _ in 0..len {
                    items.push(self.value(depth + 1)?);
                }
                Some(CborValue::Array(items))
            }
            5 => {
                let len = self.length(info)?;
                let mut map = BTreeMap::new();
                for _ in 0..len {
                    let CborValue::Text(key) = self.value(depth + 1)? else {
                        return None;
                    };
                    let value = self.value(depth + 1)?;
                    if map.insert(key, value).is_some() {
                        return None;
                    }
                }
                Some(CborValue::Map(map))
            }
            6 => {
                self.argument(info)?;
                self.value(depth + 1)
            }
            _ => self.simple(info),
        }
    }

    fn simple(&mut self, info: u8) -> Option<CborValue> {
        match info {
            20 => Some(CborValue::Bool(false)),
            21 => Some(CborValue::Bool(true)),
            22 | 23 => Some(CborValue::Null),
            25 => self.take(2).map(|_| CborValue::Float),
            26 => self.take(4).map(|_| CborValue::Float),
            27 => self.take(8).map(|_| CborValue::Float),
            _ => None,
        }
    }
}
