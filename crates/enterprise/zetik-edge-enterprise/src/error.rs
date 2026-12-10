//! Error types for the commercial `zetik-edge-enterprise` runtime.

// Rust guideline compliant 2026-10-09

use thiserror::Error;

/// Unified error type returned by `zetik-edge-enterprise` operations.
#[derive(Debug, Error)]
pub enum EdgeEnterpriseError {
    /// Invalid configuration, path, or caller argument.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// Enrollment HTTP or token redemption failure.
    #[error("enrollment error: {0}")]
    Enrollment(String),
    /// Pure-Rust TLS 1.3 or mTLS authentication failure.
    #[error("tls error: {0}")]
    Tls(String),
    /// Bidirectional gRPC transport or protocol error.
    #[error("grpc sync error: {0}")]
    Grpc(String),
    /// Cryptographic verification or CNSA 2.0 envelope failure.
    #[error("crypto error: {0}")]
    Crypto(String),
    /// Edge node certificate was revoked on the Control Plane.
    #[error("edge node revoked: {0}")]
    Revoked(String),
    /// Underlying `zetik-edge` store or runtime error.
    #[error("edge runtime error: {0}")]
    Edge(#[from] zetik_edge::EdgeError),
    /// Underlying `zetik-edge-ha` Raft cluster error.
    #[error("edge HA cluster error: {0}")]
    Ha(#[from] zetik_edge_ha::HaError),
    /// Filesystem or network I/O failure.
    #[error("io error: {0}")]
    Io(String),
}
