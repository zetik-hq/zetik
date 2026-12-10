//! Configuration types for the `zetik-hub` control plane server.

// Rust guideline compliant 2026-10-09

use std::fmt::{Debug, Formatter};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// Default loopback bind address for `zetik-hub`.
///
/// Binds loopback by default per Zetik listener security rules; wider
/// network exposure requires explicit operator configuration.
pub const DEFAULT_HUB_BIND_ADDR: SocketAddr =
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080);

/// Default maximum HTTP JSON request body size in bytes (1 MiB).
///
/// Bounds untrusted payloads before allocation so oversized bodies are
/// rejected with `413 Payload Too Large`.
pub const DEFAULT_MAX_REQUEST_BODY_BYTES: usize = 1_048_576;

/// Default maximum PostgreSQL connection pool size.
///
/// Sized for moderate concurrent control-plane requests without exhausting
/// default PostgreSQL `max_connections`.
pub const DEFAULT_MAX_POOL_SIZE: usize = 16;

/// Default authenticated session time-to-live in seconds (8 hours).
///
/// Matches one industrial shift before requiring re-authentication.
pub const DEFAULT_SESSION_TTL_SECS: u64 = 8 * 3600;

/// TLS mode for PostgreSQL connections using pure-Rust `rustls-pure`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PgTlsMode {
    /// Negotiate TLS when supported by PostgreSQL, falling back to plaintext.
    #[default]
    Prefer,
    /// Require TLS via `rustls-pure` and reject plaintext connections.
    Require,
    /// Disable TLS for local loopback test instances.
    Disable,
}

/// Runtime configuration for `zetik-hub`.
#[derive(Clone, PartialEq, Eq)]
pub struct HubConfig {
    /// Socket address on which the HTTP API listens.
    pub bind_addr: SocketAddr,
    /// PostgreSQL 17+ connection URL (redacted in `Debug` output).
    pub database_url: String,
    /// PostgreSQL TLS negotiation mode.
    pub pg_tls_mode: PgTlsMode,
    /// Optional PEM-encoded CA certificate bundle for PostgreSQL TLS verification.
    pub pg_ca_pem: Option<String>,
    /// Maximum number of pooled PostgreSQL connections.
    pub max_pool_size: usize,
    /// Maximum allowed HTTP request body size in bytes.
    pub max_request_body_bytes: usize,
    /// Session token lifetime in seconds.
    pub session_ttl_secs: u64,
}

impl HubConfig {
    /// Creates a loopback-bound configuration targeting `database_url`.
    #[must_use]
    pub fn new(database_url: impl Into<String>) -> Self {
        Self {
            bind_addr: DEFAULT_HUB_BIND_ADDR,
            database_url: database_url.into(),
            pg_tls_mode: PgTlsMode::Prefer,
            pg_ca_pem: None,
            max_pool_size: DEFAULT_MAX_POOL_SIZE,
            max_request_body_bytes: DEFAULT_MAX_REQUEST_BODY_BYTES,
            session_ttl_secs: DEFAULT_SESSION_TTL_SECS,
        }
    }
}

impl Debug for HubConfig {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubConfig")
            .field("bind_addr", &self.bind_addr)
            .field("database_url", &"[REDACTED]")
            .field("pg_tls_mode", &self.pg_tls_mode)
            .field("pg_ca_pem", &self.pg_ca_pem.as_ref().map(|_| "[REDACTED]"))
            .field("max_pool_size", &self.max_pool_size)
            .field("max_request_body_bytes", &self.max_request_body_bytes)
            .field("session_ttl_secs", &self.session_ttl_secs)
            .finish()
    }
}
