//! Error types returned by `zetik-relay` operations.

// Rust guideline compliant 2026-12-08

/// Errors returned by the stateless blind `zetik-relay` server.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RelayError {
    /// Supplied rendezvous code did not match `ZTK-XXX-YYY`.
    #[error("invalid rendezvous code format")]
    InvalidCode,

    /// Rendezvous code is already registered as an active or pending slot.
    #[error("rendezvous code is already registered")]
    CodeAlreadyRegistered,

    /// Rendezvous code does not correspond to any waiting host session.
    #[error("rendezvous code not found")]
    CodeNotFound,

    /// Rendezvous code exceeded its 10-minute pairing TTL.
    #[error("rendezvous code pairing window expired")]
    CodeExpired,

    /// Rendezvous code was automatically revoked after 5 failed pairing attempts.
    #[error("rendezvous code was revoked due to failed attempts")]
    CodeRevoked,

    /// Rendezvous code was already paired and consumed (single-use).
    #[error("rendezvous code has already been used")]
    CodeAlreadyUsed,

    /// Client IP exceeded the 3 attempts/IP/minute anti-brute-force rate limit.
    #[error("rate limit exceeded for client IP")]
    RateLimited,

    /// Session extension request carried an invalid host token or unknown session.
    #[error("unauthorized session extension request")]
    UnauthorizedExtension,

    /// Supplied edge node identifier was empty or contained invalid characters.
    #[error("invalid edge node identifier")]
    InvalidNodeId,

    /// Node tunnel registration carried a missing or invalid persistent credential.
    #[error("unauthorized node tunnel credential")]
    UnauthorizedNodeTunnel,

    /// Yamux stream multiplexing failed on an active node tunnel.
    #[error("yamux error: {0}")]
    Yamux(String),

    /// Platform CSPRNG failed to generate random bytes.
    #[error("system random number generator failure")]
    RngFailure,

    /// TLS configuration or handshake failed.
    #[error("TLS error: {0}")]
    Tls(String),

    /// Network I/O operation failed.
    #[error("I/O error: {0}")]
    Io(String),
}
