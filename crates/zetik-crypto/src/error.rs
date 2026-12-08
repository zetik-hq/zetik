//! Error types returned by `zetik-crypto` operations.

// Rust guideline compliant 2026-10-09

use crate::suite::SuiteId;

/// Errors returned by cryptographic operations in `zetik-crypto`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CryptoError {
    /// Wire byte does not correspond to any recognized cryptographic suite.
    #[error("unknown cryptographic suite identifier: 0x{0:02x}")]
    UnknownSuiteId(u8),

    /// Operation received a suite identifier not valid or not yet implemented for it.
    #[error("unsupported cryptographic suite for this operation: {0}")]
    UnsupportedSuite(SuiteId),

    /// Two artifacts or keys carried incompatible suite identifiers.
    #[error("cryptographic suite mismatch: expected {expected}, got {actual}")]
    SuiteMismatch {
        /// Expected suite identifier.
        expected: SuiteId,
        /// Actual suite identifier encountered.
        actual: SuiteId,
    },

    /// Encoded key bytes had an unexpected length.
    #[error("invalid key length: expected {expected} bytes, got {actual} bytes")]
    InvalidKeyLength {
        /// Expected byte length.
        expected: usize,
        /// Actual byte length.
        actual: usize,
    },

    /// Encoded signature bytes had an unexpected length.
    #[error("invalid signature length: expected {expected} bytes, got {actual} bytes")]
    InvalidSignatureLength {
        /// Expected byte length.
        expected: usize,
        /// Actual byte length.
        actual: usize,
    },

    /// Encoded ciphertext or envelope was truncated or structurally malformed.
    #[error("invalid or truncated ciphertext envelope")]
    InvalidCiphertext,

    /// Input bytes could not be decoded into a valid cryptographic key.
    #[error("failed to parse cryptographic key material")]
    KeyParsingFailed,

    /// Requested short authentication tag length is out of bounds.
    #[error("invalid tag length: {bytes} bytes")]
    InvalidTagLength {
        /// Invalid byte length requested.
        bytes: usize,
    },

    /// Base32 Crockford input contained an invalid character or length.
    #[error("invalid Base32 Crockford encoding")]
    InvalidBase32,

    /// Signature, MAC, or audit chain verification failed.
    #[error("cryptographic verification failed")]
    VerificationFailed,

    /// Authenticated decryption failed (wrong key, nonce, AAD, or tampered ciphertext).
    #[error("authenticated decryption failed")]
    DecryptionFailed,

    /// Operating system or WebAssembly CSPRNG failed to supply entropy.
    #[error("system random number generator failure")]
    RngFailure,

    /// Audit chain sequence numbers or parent hashes were inconsistent.
    #[error("audit chain integrity check failed at sequence {seq_no}")]
    AuditChainBroken {
        /// Sequence number where chain verification failed.
        seq_no: u64,
    },

    /// Remote peer presented a verifying key outside the authorized set.
    #[error("remote peer verifying key is not authorized")]
    UnauthorizedPeer,

    /// Encrypted stream received a replayed or out-of-order frame sequence number.
    #[error("stream frame replay or reorder detected: expected seq {expected}, got {actual}")]
    ReplayDetected {
        /// Next expected monotonic frame sequence number.
        expected: u64,
        /// Sequence number carried by the received frame.
        actual: u64,
    },

    /// Session cryptographic keys were zeroized and cannot process further frames.
    #[error("session cryptographic state has been destroyed")]
    SessionDestroyed,
}
