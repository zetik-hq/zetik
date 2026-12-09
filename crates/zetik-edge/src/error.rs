//! Error types for the `zetik-edge` persistence and ledger subsystem.

// Rust guideline compliant 2026-12-08

use thiserror::Error;
use zetik_assist::AssistError;
use zetik_crypto::CryptoError;
use zetik_spool::SpoolError;

/// Error returned by `zetik-edge` storage, auth, spooler, and HTTP operations.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum EdgeError {
    /// Invalid configuration supplied when opening an edge store or server.
    #[error("invalid edge configuration: {0}")]
    InvalidConfig(String),

    /// Caller supplied an invalid request payload or parameter.
    #[error("bad request: {0}")]
    BadRequest(String),

    /// Authentication credentials are missing, invalid, expired, or revoked.
    #[error("unauthorized: {0}")]
    Unauthorized(String),

    /// Authenticated caller lacks the required authorization scope.
    #[error("forbidden: {0}")]
    Forbidden(String),

    /// Requested resource does not exist.
    #[error("not found: {0}")]
    NotFound(String),

    /// Operation conflicts with existing state or idempotency constraints.
    #[error("conflict: {0}")]
    Conflict(String),

    /// Dependent hardware or background service is temporarily unavailable.
    #[error("service unavailable: {0}")]
    ServiceUnavailable(String),

    /// SQLite storage operation failed.
    #[error("sqlite storage error: {0}")]
    Storage(String),

    /// SQL migration failed to apply cleanly.
    #[error("migration v{version} failed: {message}")]
    MigrationFailed {
        /// Monotonic schema migration version number.
        version: u32,
        /// Underlying failure message.
        message: String,
    },

    /// PostgreSQL 17+ structural DDL parity check failed.
    #[error("postgresql 17+ DDL parity violation: {0}")]
    DdlParityViolation(String),

    /// Deterministic CBOR encoding or value conversion failed.
    #[error("deterministic CBOR error: {0}")]
    Cbor(String),

    /// Cryptographic operation in `zetik-crypto` failed.
    #[error("cryptographic error: {0}")]
    Crypto(#[from] CryptoError),

    /// Printer pool spooling or failover operation failed.
    #[error("spooler error: {0}")]
    Spool(#[from] SpoolError),

    /// Zero-SSH post-quantum tele-maintenance tunnel error.
    #[error("assist tunnel error: {0}")]
    Assist(#[from] AssistError),

    /// Append-only ledger integrity verification detected tampering or corruption.
    #[error("ledger integrity violation at seq_no {seq_no}: {reason}")]
    LedgerIntegrityViolation {
        /// Sequence number where integrity verification failed.
        seq_no: u64,
        /// Detailed explanation of the detected anomaly.
        reason: String,
    },

    /// Single-writer actor thread stopped before completing the request.
    #[error("edge store writer actor is closed")]
    ActorClosed,

    /// The edge produced a result it cannot return; the request itself is not at fault.
    #[error("internal error: {0}")]
    Internal(String),

    /// Underlying filesystem or OS I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
