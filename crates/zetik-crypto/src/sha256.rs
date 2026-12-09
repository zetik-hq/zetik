//! Plain `SHA-256` digests for content-addressed files.
//!
//! The digest carries no domain framing, so an auditor can check a stored file with
//! standard tools such as `sha256sum`.

// Rust guideline compliant 2026-12-09

use sha2::{Digest as _, Sha256};

/// Length of a raw `SHA-256` digest in bytes.
///
/// Defined by FIPS 180-4 (`SHA-256` produces a 256-bit / 32-byte digest).
pub const SHA256_LEN: usize = 32;

/// Computes the raw 32-byte `SHA-256` digest of `content`.
///
/// # Examples
///
/// ```
/// use zetik_crypto::compute_sha256;
///
/// let digest = compute_sha256(b"abc");
/// assert_eq!(digest[..4], [0xba, 0x78, 0x16, 0xbf]);
/// ```
#[must_use]
pub fn compute_sha256(content: impl AsRef<[u8]>) -> [u8; SHA256_LEN] {
    let digest = Sha256::digest(content.as_ref());
    let mut out = [0_u8; SHA256_LEN];
    out.copy_from_slice(&digest);
    out
}
