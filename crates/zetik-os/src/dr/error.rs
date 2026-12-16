//! Error type of the Disaster Recovery engine.

// Rust guideline compliant 2026-12-12

use thiserror::Error;

use crate::error::OsError;

/// Failure of a DR keypair, `.zdr` archive, export, or restore operation.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum DrError {
    /// A filesystem, path-confinement, or size-cap failure.
    #[error(transparent)]
    Os(#[from] OsError),
    /// The archive bytes do not follow the `.zdr` layout.
    #[error("malformed .zdr archive: {reason}")]
    MalformedArchive {
        /// What was wrong with the archive.
        reason: String,
    },
    /// Decryption failed: wrong recovery key, or the archive was altered.
    #[error("the .zdr archive failed authentication (wrong recovery key or tampered archive)")]
    AuthenticationFailed,
    /// The decrypted payload does not match the digest in the header.
    #[error("the .zdr payload does not match its SHA-512 digest")]
    PayloadDigestMismatch,
    /// The recovery key, its export, or the installed public key is unusable.
    #[error("DR recovery key error: {reason}")]
    RecoveryKey {
        /// What was wrong with the key material.
        reason: String,
    },
    /// The platform random source or a key operation failed.
    #[error("DR cryptographic operation failed: {reason}")]
    Crypto {
        /// Description of the failed operation.
        reason: String,
    },
    /// Taking or reading a SQLite snapshot failed.
    #[error("DR database operation failed: {reason}")]
    Database {
        /// Description of the SQLite failure.
        reason: String,
    },
    /// The restored database failed `PRAGMA integrity_check`.
    #[error("restored database failed its integrity check: {reason}")]
    IntegrityCheck {
        /// First line reported by SQLite.
        reason: String,
    },
    /// The restored `print_ledger` chain or a seal did not verify.
    #[error("restored print_ledger failed verification: {reason}")]
    LedgerVerification {
        /// Verification error reported by `zetik-edge`.
        reason: String,
    },
    /// The S3 Object Lock upload failed.
    #[error("S3 Object Lock export failed: {reason}")]
    S3 {
        /// Transport, protocol, or HTTP status failure.
        reason: String,
    },
    /// The request is refused by a DR safety rule.
    #[error("refused: {reason}")]
    Refused {
        /// The rule that refused the request.
        reason: String,
    },
}

impl DrError {
    pub(crate) fn malformed(reason: impl Into<String>) -> Self {
        Self::MalformedArchive {
            reason: reason.into(),
        }
    }

    pub(crate) fn recovery_key(reason: impl Into<String>) -> Self {
        Self::RecoveryKey {
            reason: reason.into(),
        }
    }

    pub(crate) fn database(reason: impl Into<String>) -> Self {
        Self::Database {
            reason: reason.into(),
        }
    }

    pub(crate) fn s3(reason: impl Into<String>) -> Self {
        Self::S3 {
            reason: reason.into(),
        }
    }

    pub(crate) fn refused(reason: impl Into<String>) -> Self {
        Self::Refused {
            reason: reason.into(),
        }
    }
}
