//! Error types for the `zetik-hub` control plane.

// Rust guideline compliant 2026-10-09

use thiserror::Error;

/// Errors returned by `zetik-hub` storage, authentication, RBAC, and HTTP operations.
#[derive(Debug, Error)]
pub enum HubError {
    /// Invalid configuration or input parameter.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// Authentication failed or session is missing, expired, or revoked.
    #[error("unauthorized: {0}")]
    Unauthorized(String),

    /// Authenticated principal lacks the required RBAC role or scope.
    #[error("forbidden: {0}")]
    Forbidden(String),

    /// Too many failed attempts: the operation is locked out until a cool-down expires.
    #[error("too many attempts: {0}")]
    TooManyAttempts(String),

    /// Requested domain resource does not exist.
    #[error("not found: {0}")]
    NotFound(String),

    /// Operation conflicts with existing state or lifecycle rules.
    #[error("conflict: {0}")]
    Conflict(String),

    /// PostgreSQL connection, migration, or query error.
    #[error("database error: {0}")]
    Database(String),

    /// TLS configuration or certificate error.
    #[error("tls error: {0}")]
    Tls(String),

    /// Network listener or I/O error.
    #[error("io error: {0}")]
    Io(String),

    /// Internal invariant or cryptographic operation error.
    #[error("internal error: {0}")]
    Internal(String),
}
