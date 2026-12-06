//! Chained `SHA-512` audit ledger hashing for append-only `print_ledger` tables.
//!
//! Each entry hash commits to `seq_no (u64 BE) || prev_entry_hash (64B) || payload`,
//! forming an unalterable chain anchored at [`AuditHash::GENESIS`].

// Rust guideline compliant 2026-10-09

use core::fmt::{Display, Formatter};

use sha2::{Digest as _, Sha512};
use subtle::ConstantTimeEq as _;

use crate::error::CryptoError;

/// Length of a `SHA-512` audit chain digest in bytes.
pub const AUDIT_HASH_LEN: usize = 64;

/// 64-byte `SHA-512` hash representing one link in an append-only `print_ledger` chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AuditHash([u8; AUDIT_HASH_LEN]);

impl AuditHash {
    /// Genesis parent hash (64 zero bytes) used for the first entry in a ledger chain.
    pub const GENESIS: Self = Self([0_u8; AUDIT_HASH_LEN]);

    /// Constructs an [`AuditHash`] from raw 64-byte digest material.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; AUDIT_HASH_LEN]) -> Self {
        Self(bytes)
    }

    /// Borrows the raw 64-byte `SHA-512` digest.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; AUDIT_HASH_LEN] {
        &self.0
    }
}

impl Display for AuditHash {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// Borrowed audit ledger record used to verify a contiguous sequence of chained entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuditChainEntry<'a> {
    /// Strictly monotonic sequence number (`seq_no`).
    pub seq_no: u64,
    /// Hash of the immediately preceding entry (`prev_entry_hash`).
    pub prev_hash: AuditHash,
    /// Canonical payload bytes (e.g., CBOR-encoded event payload).
    pub payload: &'a [u8],
    /// Stored `SHA-512` hash of this entry (`entry_hash`).
    pub entry_hash: AuditHash,
}

/// Computes `SHA-512(seq_no_be_u64 || prev_hash_64B || payload)` for one audit ledger entry.
#[must_use]
pub fn compute_audit_entry_hash(
    seq_no: u64,
    prev_hash: &AuditHash,
    payload: impl AsRef<[u8]>,
) -> AuditHash {
    let mut hasher = Sha512::new();
    hasher.update(seq_no.to_be_bytes());
    hasher.update(prev_hash.as_bytes());
    hasher.update(payload.as_ref());
    let digest = hasher.finalize();
    let mut out = [0_u8; AUDIT_HASH_LEN];
    out.copy_from_slice(&digest);
    AuditHash(out)
}

/// Verifies a contiguous sequence of chained audit entries starting from `expected_prev_hash`
/// and `expected_start_seq`.
///
/// # Errors
///
/// Returns [`CryptoError::AuditChainBroken`] naming the first `seq_no` where sequence monotonicity,
/// parent hash linkage, or the recomputed `SHA-512` digest fails.
pub fn verify_audit_chain(
    expected_prev_hash: &AuditHash,
    expected_start_seq: u64,
    entries: &[AuditChainEntry<'_>],
) -> Result<(), CryptoError> {
    let mut prev = *expected_prev_hash;
    let mut expected_seq = expected_start_seq;

    for entry in entries {
        if entry.seq_no != expected_seq {
            return Err(CryptoError::AuditChainBroken {
                seq_no: entry.seq_no,
            });
        }
        if !bool::from(entry.prev_hash.as_bytes().ct_eq(prev.as_bytes())) {
            return Err(CryptoError::AuditChainBroken {
                seq_no: entry.seq_no,
            });
        }
        let recomputed = compute_audit_entry_hash(entry.seq_no, &entry.prev_hash, entry.payload);
        if !bool::from(entry.entry_hash.as_bytes().ct_eq(recomputed.as_bytes())) {
            return Err(CryptoError::AuditChainBroken {
                seq_no: entry.seq_no,
            });
        }
        prev = entry.entry_hash;
        expected_seq = expected_seq
            .checked_add(1)
            .ok_or(CryptoError::AuditChainBroken {
                seq_no: entry.seq_no,
            })?;
    }

    Ok(())
}
