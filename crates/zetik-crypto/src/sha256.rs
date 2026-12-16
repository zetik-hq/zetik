//! Plain `SHA-256` digests for content-addressed files.
//!
//! The digest carries no domain framing, so an auditor can check a stored file with
//! standard tools such as `sha256sum`.

// Rust guideline compliant 2026-12-09

use std::io;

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

/// Incremental `SHA-256` over data that arrives in pieces.
///
/// Produces the same digest as [`compute_sha256`] over the concatenation of
/// every [`Sha256Hasher::update`] call. It also implements [`io::Write`], so
/// [`io::copy`] can hash a file without loading it.
///
/// # Examples
///
/// ```
/// use zetik_crypto::{Sha256Hasher, compute_sha256};
///
/// let mut hasher = Sha256Hasher::new();
/// hasher.update(b"a");
/// hasher.update(b"bc");
/// assert_eq!(hasher.finalize(), compute_sha256(b"abc"));
/// ```
#[derive(Debug, Clone, Default)]
pub struct Sha256Hasher {
    inner: Sha256,
}

impl Sha256Hasher {
    /// Starts an empty digest.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds `bytes` into the digest.
    pub fn update(&mut self, bytes: &[u8]) {
        self.inner.update(bytes);
    }

    /// Returns the raw 32-byte digest of everything fed so far.
    #[must_use]
    pub fn finalize(self) -> [u8; SHA256_LEN] {
        let digest = self.inner.finalize();
        let mut out = [0_u8; SHA256_LEN];
        out.copy_from_slice(&digest);
        out
    }
}

impl io::Write for Sha256Hasher {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
