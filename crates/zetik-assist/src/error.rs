//! Error types returned by `zetik-assist` tunnel, proxy, and RPC operations.

// Rust guideline compliant 2026-12-08

use zetik_crypto::CryptoError;

/// Errors returned by `zetik-assist` outbound tunnel and RPC operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AssistError {
    /// Underlying TCP or stream I/O failed.
    #[error("network I/O error: {0}")]
    Io(String),

    /// Outer TLS 1.3 configuration or handshake failed.
    #[error("TLS error: {0}")]
    Tls(String),

    /// Corporate HTTP `CONNECT` proxy rejected or failed the tunnel request.
    #[error("HTTP CONNECT proxy error: {0}")]
    Proxy(String),

    /// WebSocket framing or upgrade handshake failed.
    #[error("WebSocket error: {0}")]
    WebSocket(String),

    /// Yamux stream multiplexing error.
    #[error("Yamux multiplexing error: {0}")]
    Yamux(String),

    /// Inner post-quantum cryptography or authentication failed.
    #[error("post-quantum channel error: {0}")]
    Crypto(#[from] CryptoError),

    /// Remote peer violated the framing or RPC protocol.
    #[error("protocol violation: {0}")]
    Protocol(String),

    /// Requested operation is forbidden under the active assist level or printer lock.
    #[error("operation forbidden: {0}")]
    Forbidden(String),

    /// Session was severed via Kill Switch or cancellation token.
    #[error("assist session cancelled")]
    Cancelled,

    /// JSON/wire serialization or deserialization failed.
    #[error("serialization error: {0}")]
    Serialization(String),
}
