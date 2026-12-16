//! `P_SHA256` key expansion (RFC 5246 section 5) used by OPC-UA secure channels.

// Rust guideline compliant 2026-12-13

use crate::error::CryptoError;
use crate::hmac::{HMAC_SHA256_LEN, compute_hmac_sha256};
use crate::secret::SecretBytes;

/// Largest output [`derive_p_sha256`] produces, in bytes.
///
/// OPC-UA `Basic256Sha256` needs 80 bytes per direction; the cap bounds CPU use.
pub const MAX_P_SHA256_OUTPUT_BYTES: usize = 1024;

/// Expands `secret` and `seed` into `len` bytes with `P_SHA256`.
///
/// `A(0) = seed`, `A(i) = HMAC(secret, A(i-1))`, and the output is the
/// concatenation of `HMAC(secret, A(i) || seed)`, truncated to `len`.
///
/// # Errors
///
/// Returns [`CryptoError::InvalidKeyLength`] when `len` exceeds
/// [`MAX_P_SHA256_OUTPUT_BYTES`].
pub fn derive_p_sha256(secret: &[u8], seed: &[u8], len: usize) -> Result<SecretBytes, CryptoError> {
    if len > MAX_P_SHA256_OUTPUT_BYTES {
        return Err(CryptoError::InvalidKeyLength {
            expected: MAX_P_SHA256_OUTPUT_BYTES,
            actual: len,
        });
    }
    let mut output = SecretBytes::zeroed(len);
    let mut a_value = compute_hmac_sha256(secret, seed);
    let mut written = 0;
    let mut input = Vec::with_capacity(HMAC_SHA256_LEN + seed.len());
    while written < len {
        input.clear();
        input.extend_from_slice(&a_value);
        input.extend_from_slice(seed);
        let block = compute_hmac_sha256(secret, &input);
        let take = (len - written).min(HMAC_SHA256_LEN);
        output.as_mut_slice()[written..written + take].copy_from_slice(&block[..take]);
        written += take;
        a_value = compute_hmac_sha256(secret, &a_value);
    }
    Ok(output)
}
