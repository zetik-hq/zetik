//! Salted iterated `SHA-512` password stretching and constant-time verification.

// Rust guideline compliant 2026-10-09

use subtle::ConstantTimeEq as _;

use crate::content_hash::compute_content_hash;

/// Number of iterated `SHA-512` stretching rounds for local administrator passwords.
const PASSWORD_KDF_ROUNDS: u32 = 10_000;

/// Domain prefix separating password stretching from other `SHA-512` digests.
const PASSWORD_KDF_DOMAIN: &[u8] = b"zetik:edge:admin-pw:v1:";

/// Derives a 32-byte stretched password hash using salted iterated `SHA-512`.
#[must_use]
pub fn hash_password(password: &str, salt: &[u8; 16]) -> [u8; 32] {
    let mut input = Vec::with_capacity(PASSWORD_KDF_DOMAIN.len() + salt.len() + password.len());
    input.extend_from_slice(PASSWORD_KDF_DOMAIN);
    input.extend_from_slice(salt);
    input.extend_from_slice(password.as_bytes());
    let mut state = compute_content_hash(&input).into_bytes();

    let mut round_buf = [0_u8; 64 + 16 + 4];
    for round in 1..PASSWORD_KDF_ROUNDS {
        round_buf[..64].copy_from_slice(&state);
        round_buf[64..80].copy_from_slice(salt);
        round_buf[80..84].copy_from_slice(&round.to_be_bytes());
        state = compute_content_hash(round_buf).into_bytes();
    }

    let mut out = [0_u8; 32];
    out.copy_from_slice(&state[..32]);
    out
}

/// Verifies `password` against `(salt, expected_hash)` in constant time.
#[must_use]
pub fn verify_password(password: &str, salt: &[u8; 16], expected_hash: &[u8; 32]) -> bool {
    let derived = hash_password(password, salt);
    bool::from(derived.ct_eq(expected_hash))
}
