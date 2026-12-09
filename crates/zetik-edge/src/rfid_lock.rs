//! Per-tag RFID access password derivation for `lock_epc` labels.
//!
//! The edge keeps one 32-byte lock secret on disk next to its database.
//! Each tag's Gen2 access password is `HMAC-SHA256(secret, domain || EPC)`,
//! truncated to its first nonzero 32-bit big-endian word, so two tags with
//! different EPCs get different passwords while the same EPC and secret always
//! give the same one. The secret never leaves the edge: it is not serialized,
//! not sent to the cloud, and its `Debug` output is redacted.

// Rust guideline compliant 2026-12-09

use std::fmt;

use zetik_backends::RfidAccessPassword;
use zetik_crypto::compute_hmac_sha256;

use crate::error::EdgeError;

/// Length in bytes of an RFID lock secret.
pub const RFID_LOCK_SECRET_LEN: usize = 32;

/// Domain separation tag prefixed to the EPC before hashing.
const ACCESS_PASSWORD_DOMAIN: &[u8] = b"zetik/rfid-access/v1\0";

/// Edge-local secret used to derive per-tag RFID access passwords.
///
/// Losing this secret makes every tag it locked impossible to rewrite, so the
/// key file must be backed up with the edge database. See
/// `docs/ops/rfid-lock-key.md`.
#[derive(Clone, PartialEq, Eq)]
pub struct RfidLockSecret([u8; RFID_LOCK_SECRET_LEN]);

impl RfidLockSecret {
    /// Wraps raw secret bytes read from the edge keystore.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; RFID_LOCK_SECRET_LEN]) -> Self {
        Self(bytes)
    }

    /// Derives the Gen2 access password for one EPC.
    ///
    /// The EPC is decoded from hex before hashing, so uppercase and lowercase
    /// spellings of one EPC give the same password.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when `epc_hex` is empty, has an odd
    /// length, or contains a non-hex character.
    pub fn access_password(&self, epc_hex: &str) -> Result<RfidAccessPassword, EdgeError> {
        let epc = decode_hex(epc_hex)?;
        let mut message = Vec::with_capacity(ACCESS_PASSWORD_DOMAIN.len() + epc.len());
        message.extend_from_slice(ACCESS_PASSWORD_DOMAIN);
        message.extend_from_slice(&epc);
        let digest = compute_hmac_sha256(&self.0, &message);
        // Gen2 treats an all-zero access password as "no password", so skip
        // zero words; a digest of eight zero words is not a practical case.
        let (words, _) = digest.as_chunks::<4>();
        let password = words
            .iter()
            .find_map(|word| RfidAccessPassword::new(u32::from_be_bytes(*word)))
            .or_else(|| RfidAccessPassword::new(1));
        password.ok_or_else(|| EdgeError::BadRequest("RFID access password is zero".to_owned()))
    }
}

impl fmt::Debug for RfidLockSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RfidLockSecret([REDACTED])")
    }
}

fn decode_hex(hex: &str) -> Result<Vec<u8>, EdgeError> {
    if hex.is_empty() || !hex.len().is_multiple_of(2) {
        return Err(EdgeError::BadRequest(
            "EPC must be a non-empty, even-length hex string".to_owned(),
        ));
    }
    let (pairs, _) = hex.as_bytes().as_chunks::<2>();
    pairs
        .iter()
        .map(|&[high, low]| Some((hex_value(high)? << 4) | hex_value(low)?))
        .collect::<Option<Vec<u8>>>()
        .ok_or_else(|| EdgeError::BadRequest("EPC contains a non-hex character".to_owned()))
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_secret() -> RfidLockSecret {
        let mut bytes = [0_u8; RFID_LOCK_SECRET_LEN];
        for (idx, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::try_from(idx).unwrap_or_default();
        }
        RfidLockSecret::from_bytes(bytes)
    }

    // Expected values computed independently with Python's `hmac` module:
    // HMAC-SHA256(key = 00..1F, msg = b"zetik/rfid-access/v1\0" || EPC bytes).
    const EPC_A: &str = "3174257BF4499602D2000000";
    const EPC_B: &str = "3174257BF4499602D2000001";

    #[test]
    fn same_epc_and_secret_give_the_same_password() -> Result<(), EdgeError> {
        let secret = fixture_secret();
        let first = secret.access_password(EPC_A)?;
        let second = secret.access_password(EPC_A)?;
        assert_eq!(first, second);
        assert_eq!(first.get(), 0xAB7D_D6C2);
        Ok(())
    }

    #[test]
    fn different_epc_gives_a_different_password() -> Result<(), EdgeError> {
        let secret = fixture_secret();
        let a = secret.access_password(EPC_A)?;
        let b = secret.access_password(EPC_B)?;
        assert_ne!(a, b);
        assert_eq!(b.get(), 0xDE58_F33B);
        Ok(())
    }

    #[test]
    fn epc_hex_case_does_not_change_the_password() -> Result<(), EdgeError> {
        let secret = fixture_secret();
        assert_eq!(
            secret.access_password(EPC_A)?,
            secret.access_password(&EPC_A.to_ascii_lowercase())?
        );
        Ok(())
    }

    #[test]
    fn different_secret_gives_a_different_password() -> Result<(), EdgeError> {
        let other = RfidLockSecret::from_bytes([0xA5; RFID_LOCK_SECRET_LEN]);
        assert_ne!(
            fixture_secret().access_password(EPC_A)?,
            other.access_password(EPC_A)?
        );
        Ok(())
    }

    #[test]
    fn malformed_epc_is_rejected() {
        let secret = fixture_secret();
        assert!(secret.access_password("").is_err());
        assert!(secret.access_password("ABC").is_err());
        assert!(secret.access_password("ZZ").is_err());
    }

    #[test]
    fn debug_output_redacts_the_secret() {
        let rendered = format!("{:?}", fixture_secret());
        assert_eq!(rendered, "RfidLockSecret([REDACTED])");
        assert!(!rendered.contains("1F"));
    }
}
