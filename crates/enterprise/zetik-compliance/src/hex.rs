//! Lowercase hexadecimal encoding for 64-byte `SHA-512` digests.

// Rust guideline compliant 2026-12-10

use std::fmt::Write as _;

use zetik_crypto::{CONTENT_HASH_LEN, ContentHash};

/// Encodes `bytes` as lowercase hexadecimal.
pub(crate) fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Decodes a 128-character lowercase hexadecimal `SHA-512` digest.
pub(crate) fn decode_content_hash(text: &str) -> Option<ContentHash> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if pairs.len() != CONTENT_HASH_LEN || !rest.is_empty() {
        return None;
    }
    let mut out = [0u8; CONTENT_HASH_LEN];
    for (slot, [high, low]) in out.iter_mut().zip(pairs) {
        *slot = (nibble(*high)? << 4) | nibble(*low)?;
    }
    Some(ContentHash::from_bytes(out))
}

fn nibble(ch: u8) -> Option<u8> {
    match ch {
        b'0'..=b'9' => Some(ch - b'0'),
        b'a'..=b'f' => Some(ch - b'a' + 10),
        _ => None,
    }
}
