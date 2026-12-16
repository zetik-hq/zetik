//! Standard RFC 2104 HMAC-SHA256 authentication for webhook and connector payloads.

// Rust guideline compliant 2026-12-08

use sha1::Sha1;
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;
use zeroize::Zeroizing;

/// Output length in bytes of an HMAC-SHA1 authentication tag (RFC 6238 TOTP).
pub const HMAC_SHA1_LEN: usize = 20;

/// Output length in bytes of an HMAC-SHA256 authentication tag.
pub const HMAC_SHA256_LEN: usize = 32;

/// SHA-1 and SHA-256 internal block size in bytes per RFC 2104.
const SHA_BLOCK_LEN: usize = 64;

/// Inner padding byte per RFC 2104 Section 2.
const IPAD_BYTE: u8 = 0x36;

/// Outer padding byte per RFC 2104 Section 2.
const OPAD_BYTE: u8 = 0x5c;

/// Computes the 20-byte RFC 2104 HMAC-SHA1 tag for `message` under `key`.
///
/// Used exclusively for RFC 6238 / RFC 4226 TOTP one-time passwords.
#[must_use]
pub fn compute_hmac_sha1(key: &[u8], message: &[u8]) -> [u8; HMAC_SHA1_LEN] {
    let mut key_block = Zeroizing::new([0_u8; SHA_BLOCK_LEN]);
    if key.len() > SHA_BLOCK_LEN {
        let hashed = Sha1::digest(key);
        key_block[..HMAC_SHA1_LEN].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut inner_pad = Zeroizing::new([0_u8; SHA_BLOCK_LEN]);
    let mut outer_pad = Zeroizing::new([0_u8; SHA_BLOCK_LEN]);
    for i in 0..SHA_BLOCK_LEN {
        inner_pad[i] = key_block[i] ^ IPAD_BYTE;
        outer_pad[i] = key_block[i] ^ OPAD_BYTE;
    }

    let mut inner_hasher = Sha1::new();
    inner_hasher.update(*inner_pad);
    inner_hasher.update(message);
    let inner_digest = inner_hasher.finalize();

    let mut outer_hasher = Sha1::new();
    outer_hasher.update(*outer_pad);
    outer_hasher.update(inner_digest);
    let outer_digest = outer_hasher.finalize();

    let mut out = [0_u8; HMAC_SHA1_LEN];
    out.copy_from_slice(&outer_digest);
    out
}

/// Verifies `expected_mac` against the HMAC-SHA1 tag in constant time.
#[must_use]
pub fn verify_hmac_sha1(key: &[u8], message: &[u8], expected_mac: &[u8]) -> bool {
    if expected_mac.len() != HMAC_SHA1_LEN {
        return false;
    }
    let computed = compute_hmac_sha1(key, message);
    bool::from(computed.as_slice().ct_eq(expected_mac))
}

/// Computes the 32-byte RFC 2104 HMAC-SHA256 tag for `message` under `key`.
#[must_use]
pub fn compute_hmac_sha256(key: &[u8], message: &[u8]) -> [u8; HMAC_SHA256_LEN] {
    let mut key_block = Zeroizing::new([0_u8; SHA_BLOCK_LEN]);
    if key.len() > SHA_BLOCK_LEN {
        let hashed = Sha256::digest(key);
        key_block[..HMAC_SHA256_LEN].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut inner_pad = Zeroizing::new([0_u8; SHA_BLOCK_LEN]);
    let mut outer_pad = Zeroizing::new([0_u8; SHA_BLOCK_LEN]);
    for i in 0..SHA_BLOCK_LEN {
        inner_pad[i] = key_block[i] ^ IPAD_BYTE;
        outer_pad[i] = key_block[i] ^ OPAD_BYTE;
    }

    let mut inner_hasher = Sha256::new();
    inner_hasher.update(*inner_pad);
    inner_hasher.update(message);
    let inner_digest = inner_hasher.finalize();

    let mut outer_hasher = Sha256::new();
    outer_hasher.update(*outer_pad);
    outer_hasher.update(inner_digest);
    let outer_digest = outer_hasher.finalize();

    let mut out = [0_u8; HMAC_SHA256_LEN];
    out.copy_from_slice(&outer_digest);
    out
}

/// Verifies `expected_mac` against the HMAC-SHA256 tag in constant time.
#[must_use]
pub fn verify_hmac_sha256(key: &[u8], message: &[u8], expected_mac: &[u8]) -> bool {
    if expected_mac.len() != HMAC_SHA256_LEN {
        return false;
    }
    let computed = compute_hmac_sha256(key, message);
    bool::from(computed.as_slice().ct_eq(expected_mac))
}
