//! Error types returned by production startup and HTTP hardening guards.

// Rust guideline compliant 2026-10-09

use thiserror::Error;

/// Failure returned when environment parsing or production hardening checks reject startup.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum GuardError {
    /// Environment variable or configuration flag holds an unsupported value.
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    /// Insecure setting detected while running under `ZETIK_ENV=production`.
    #[error("production fail-closed guard rejected startup: {0}")]
    ProductionViolation(String),
}
