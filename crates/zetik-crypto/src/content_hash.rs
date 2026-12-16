//! Canonical `SHA-512` content hashing for Zetik artifacts.
//!
//! Computes raw 64-byte `SHA-512` digests without binary domain framing so external
//! auditors can verify canonical payloads directly with standard tools such as `sha512sum`.

// Rust guideline compliant 2026-10-09

use core::fmt::{Display, Formatter};

use sha2::{Digest as _, Sha512};

/// Length of a raw `SHA-512` content digest in bytes.
///
/// Defined by FIPS 180-4 (`SHA-512` produces a 512-bit / 64-byte digest).
pub const CONTENT_HASH_LEN: usize = 64;

/// Owned 64-byte raw `SHA-512` digest of canonical artifact content.
///
/// Formats deterministically as a 128-character lowercase hexadecimal string via [`Display`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentHash([u8; CONTENT_HASH_LEN]);

impl ContentHash {
    /// Constructs a [`ContentHash`] from raw 64-byte digest material.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; CONTENT_HASH_LEN]) -> Self {
        Self(bytes)
    }

    /// Borrows the raw 64-byte `SHA-512` digest.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; CONTENT_HASH_LEN] {
        &self.0
    }

    /// Consumes the hash and returns the raw 64-byte `SHA-512` digest.
    #[must_use]
    pub const fn into_bytes(self) -> [u8; CONTENT_HASH_LEN] {
        self.0
    }
}

impl AsRef<[u8]> for ContentHash {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Display for ContentHash {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// Computes the raw 64-byte `SHA-512` digest of `content`.
///
/// # Examples
///
/// ```
/// use zetik_crypto::compute_content_hash;
///
/// let digest = compute_content_hash(b"abc");
/// assert_eq!(
///     digest.to_string(),
///     "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
///      2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
/// );
/// ```
#[must_use]
pub fn compute_content_hash(content: impl AsRef<[u8]>) -> ContentHash {
    let mut hasher = Sha512::new();
    hasher.update(content.as_ref());
    let digest = hasher.finalize();
    let mut out = [0_u8; CONTENT_HASH_LEN];
    out.copy_from_slice(&digest);
    ContentHash(out)
}

/// Incremental `SHA-512` hasher for content too large to buffer in memory.
///
/// Feeding the same bytes in any chunking yields the digest of
/// [`compute_content_hash`] over their concatenation.
///
/// # Examples
///
/// ```
/// use zetik_crypto::{ContentHasher, compute_content_hash};
///
/// let mut hasher = ContentHasher::new();
/// hasher.update(b"ab");
/// hasher.update(b"c");
/// assert_eq!(hasher.finalize(), compute_content_hash(b"abc"));
/// ```
#[derive(Clone, Default)]
pub struct ContentHasher(Sha512);

impl ContentHasher {
    /// Starts an empty digest.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Absorbs the next chunk of content.
    pub fn update(&mut self, chunk: impl AsRef<[u8]>) {
        self.0.update(chunk.as_ref());
    }

    /// Finishes the digest of every chunk absorbed so far.
    #[must_use]
    pub fn finalize(self) -> ContentHash {
        let digest = self.0.finalize();
        let mut out = [0_u8; CONTENT_HASH_LEN];
        out.copy_from_slice(&digest);
        ContentHash(out)
    }
}

impl core::fmt::Debug for ContentHasher {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ContentHasher").finish_non_exhaustive()
    }
}
