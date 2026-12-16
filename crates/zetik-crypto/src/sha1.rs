//! Legacy `SHA-1` digests required by OPC-UA `Basic256Sha256`.
//!
//! OPC-UA uses `SHA-1` for certificate thumbprints and inside RSA-OAEP. Never use
//! it for new signatures or content addressing.

// Rust guideline compliant 2026-12-13

use sha1::{Digest as _, Sha1};

/// Length of a raw `SHA-1` digest in bytes (FIPS 180-4).
pub const SHA1_LEN: usize = 20;

/// Computes the raw 20-byte `SHA-1` digest of `content`.
///
/// # Examples
///
/// ```
/// use zetik_crypto::compute_sha1;
///
/// let digest = compute_sha1(b"abc");
/// assert_eq!(digest[..4], [0xa9, 0x99, 0x3e, 0x36]);
/// ```
#[must_use]
pub fn compute_sha1(content: impl AsRef<[u8]>) -> [u8; SHA1_LEN] {
    let digest = Sha1::digest(content.as_ref());
    let mut out = [0_u8; SHA1_LEN];
    out.copy_from_slice(&digest);
    out
}
