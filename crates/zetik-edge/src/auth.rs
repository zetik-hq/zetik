//! Scoped API key authentication, password hashing, and admin session cookies.

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use zetik_crypto::{
    compute_content_hash, hash_password as crypto_hash_password,
    verify_password as crypto_verify_password,
};

use crate::error::EdgeError;

/// Prefix shared by all Zetik edge bearer API keys.
pub const API_KEY_PREFIX: &str = "ztk_";

/// Name of the `HttpOnly` cookie carrying the local administrator session token.
pub const ADMIN_SESSION_COOKIE_NAME: &str = "zetik_session";

/// Name of the `HttpOnly` cookie carrying the shop-floor Zetik Station session token.
pub const STATION_SESSION_COOKIE_NAME: &str = "zetik_station_session";

/// Default administrator session lifetime (8 hours in milliseconds).
pub const DEFAULT_ADMIN_SESSION_TTL_MS: i64 = 8 * 60 * 60 * 1_000;

/// Default Zetik Station operator session lifetime (12 hours in milliseconds).
pub const DEFAULT_STATION_SESSION_TTL_MS: i64 = 12 * 60 * 60 * 1_000;

/// Least-privilege authorization scope bound to an edge API key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiKeyScope {
    /// Allowed to invoke print endpoints and query job status.
    Print,
    /// Allowed to inspect pools, templates, ledger verification, and SSE streams.
    Supervise,
    /// Least-privilege ERP connector scope for printing, previews, and read-only discovery.
    Connector,
    /// Least-privilege shop-floor Zetik Station kiosk runtime scope.
    Station,
    /// Full administrative privileges across all REST and SSE endpoints.
    Admin,
}

impl ApiKeyScope {
    /// Returns the canonical lowercase database and API representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Print => "print",
            Self::Supervise => "supervise",
            Self::Connector => "connector",
            Self::Station => "station",
            Self::Admin => "admin",
        }
    }

    /// Parses a scope string (`"print"`, `"supervise"`, `"connector"`, `"station"`, `"admin"`).
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when the scope string is unknown.
    pub fn parse(raw: &str) -> Result<Self, EdgeError> {
        match raw {
            "print" => Ok(Self::Print),
            "supervise" => Ok(Self::Supervise),
            "connector" => Ok(Self::Connector),
            "station" => Ok(Self::Station),
            "admin" => Ok(Self::Admin),
            other => Err(EdgeError::BadRequest(format!(
                "unsupported API key scope `{other}`"
            ))),
        }
    }

    /// Returns `true` when this scope satisfies `required`.
    #[must_use]
    pub const fn allows(self, required: Self) -> bool {
        match (self, required) {
            (Self::Admin, _)
            | (Self::Print, Self::Print)
            | (Self::Supervise, Self::Supervise)
            | (Self::Connector, Self::Connector | Self::Print)
            | (Self::Station, Self::Station) => true,
            (Self::Print | Self::Supervise | Self::Connector | Self::Station, _) => false,
        }
    }
}

impl Display for ApiKeyScope {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Authenticated caller identity extracted from a Bearer key or session cookie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthPrincipal {
    /// Stable actor identifier recorded in `print_ledger` (e.g. `apikey:...` or `admin:...`).
    pub actor_id: String,
    /// Granted authorization scope (`Admin` for local admin sessions).
    pub scope: ApiKeyScope,
    /// Optional API key identifier when authenticated via Bearer token.
    pub api_key_id: Option<String>,
    /// Optional admin session identifier when authenticated via cookie.
    pub session_id: Option<String>,
}

impl AuthPrincipal {
    /// Verifies that this principal holds at least `required` scope.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Forbidden`] if the principal's scope is insufficient.
    pub fn require_scope(&self, required: ApiKeyScope) -> Result<(), EdgeError> {
        if self.scope.allows(required) {
            Ok(())
        } else {
            Err(EdgeError::Forbidden(format!(
                "scope `{}` cannot access `{}` endpoint",
                self.scope, required
            )))
        }
    }

    /// Verifies that this principal satisfies at least one scope in `allowed`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Forbidden`] if none of the allowed scopes match.
    pub fn require_any_scope(&self, allowed: &[ApiKeyScope]) -> Result<(), EdgeError> {
        if allowed.iter().any(|&req| self.scope.allows(req)) {
            Ok(())
        } else {
            let names = allowed
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(EdgeError::Forbidden(format!(
                "scope `{}` cannot access endpoint requiring one of [{names}]",
                self.scope
            )))
        }
    }
}

/// Cached API key verification entry held in RAM for high-cadence REST checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedApiKey {
    /// Stable API key identifier.
    pub id: String,
    /// Human-readable key name.
    pub name: String,
    /// Authorization scope.
    pub scope: ApiKeyScope,
    /// Optional expiration timestamp in Unix milliseconds.
    pub expires_at_ms: Option<i64>,
}

/// In-memory verification cache for hashed `ztk_...` bearer API keys.
///
/// Avoids hitting SQLite on every high-cadence print request while supporting
/// immediate invalidation upon key rotation or revocation.
#[derive(Debug, Default)]
pub struct ApiKeyCache {
    entries: RwLock<BTreeMap<[u8; 32], CachedApiKey>>,
}

impl ApiKeyCache {
    /// Creates an empty in-memory API key verification cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Looks up a cached key entry by its 32-byte token digest.
    #[must_use]
    pub fn get(&self, key_hash: &[u8; 32]) -> Option<CachedApiKey> {
        self.entries
            .read()
            .ok()
            .and_then(|guard| guard.get(key_hash).cloned())
    }

    /// Inserts or updates a verified key entry in the cache.
    pub fn insert(&self, key_hash: [u8; 32], entry: CachedApiKey) {
        if let Ok(mut guard) = self.entries.write() {
            guard.insert(key_hash, entry);
        }
    }

    /// Evicts any cached entry matching `key_id` immediately upon revocation or rotation.
    pub fn evict_by_id(&self, key_id: &str) {
        if let Ok(mut guard) = self.entries.write() {
            guard.retain(|_, v| v.id != key_id);
        }
    }

    /// Clears all entries from the cache.
    pub fn clear(&self) {
        if let Ok(mut guard) = self.entries.write() {
            guard.clear();
        }
    }
}

/// Generates `N` cryptographically secure random bytes via OS entropy.
///
/// # Errors
///
/// Returns [`EdgeError::Storage`] if the OS CSPRNG fails.
pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N], EdgeError> {
    let mut buf = [0_u8; N];
    getrandom::fill(&mut buf)
        .map_err(|err| EdgeError::Storage(format!("CSPRNG entropy failure: {err}")))?;
    Ok(buf)
}

/// Generates a prefixed unique identifier (e.g. `job_<hex>`).
///
/// # Errors
///
/// Returns [`EdgeError::Storage`] if the OS CSPRNG fails.
pub(crate) fn generate_id(prefix: &str) -> Result<String, EdgeError> {
    let raw = random_bytes::<16>()?;
    Ok(format!("{prefix}_{}", encode_hex(&raw)))
}

/// Generates a new `ztk_...` bearer API key, its non-secret prefix, and 32-byte digest.
///
/// # Errors
///
/// Returns [`EdgeError::Storage`] if the OS CSPRNG fails.
pub(crate) fn generate_api_key() -> Result<(String, String, [u8; 32]), EdgeError> {
    let secret = random_bytes::<24>()?;
    let raw_key = format!("{API_KEY_PREFIX}{}", encode_hex(&secret));
    let prefix = raw_key.chars().take(12).collect::<String>();
    let key_hash = hash_api_key(&raw_key);
    Ok((raw_key, prefix, key_hash))
}

/// Generates a new opaque administrator session token and its 32-byte digest.
///
/// # Errors
///
/// Returns [`EdgeError::Storage`] if the OS CSPRNG fails.
pub(crate) fn generate_session_token() -> Result<(String, [u8; 32]), EdgeError> {
    let secret = random_bytes::<32>()?;
    let token = encode_hex(&secret);
    let token_hash = hash_session_token(&token);
    Ok((token, token_hash))
}

/// Computes the 32-byte domain-separated digest of a `ztk_...` API key via `zetik-crypto`.
#[must_use]
pub(crate) fn hash_api_key(raw_key: &str) -> [u8; 32] {
    hash_domain_32(b"zetik:edge:api-key:v1:", raw_key.as_bytes())
}

/// Computes the 32-byte domain-separated digest of an admin session token via `zetik-crypto`.
#[must_use]
pub(crate) fn hash_session_token(token: &str) -> [u8; 32] {
    hash_domain_32(b"zetik:edge:admin-session:v1:", token.as_bytes())
}

/// Derives a 32-byte stretched password hash using `zetik-crypto`.
#[must_use]
pub(crate) fn hash_password(password: &str, salt: &[u8; 16]) -> [u8; 32] {
    crypto_hash_password(password, salt)
}

/// Verifies `password` against `(salt, expected_hash)` in constant time via `zetik-crypto`.
#[must_use]
pub(crate) fn verify_password(password: &str, salt: &[u8; 16], expected_hash: &[u8; 32]) -> bool {
    crypto_verify_password(password, salt, expected_hash)
}

/// Computes a 32-byte truncated `SHA-512` digest through `zetik-crypto`.
#[must_use]
pub(crate) fn hash_domain_32(domain: &[u8], data: &[u8]) -> [u8; 32] {
    let mut framed = Vec::with_capacity(domain.len() + data.len());
    framed.extend_from_slice(domain);
    framed.extend_from_slice(data);
    let digest = compute_content_hash(&framed);
    let mut out = [0_u8; 32];
    out.copy_from_slice(&digest.as_bytes()[..32]);
    out
}

/// Encodes `bytes` as lowercase hexadecimal.
#[must_use]
pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Formats the `Set-Cookie` header for an authenticated local admin session.
#[must_use]
pub(crate) fn format_session_set_cookie(token: &str, max_age_secs: i64, secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{ADMIN_SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Strict{secure_attr}; Path=/; Max-Age={max_age_secs}"
    )
}

/// Formats the `Set-Cookie` header that clears the local admin session cookie.
#[must_use]
pub(crate) fn format_session_clear_cookie(secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{ADMIN_SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Strict{secure_attr}; Path=/; Max-Age=0"
    )
}

/// Generates a new opaque station operator session token and its 32-byte digest.
///
/// # Errors
///
/// Returns [`EdgeError::Storage`] if the OS CSPRNG fails.
pub(crate) fn generate_station_session_token() -> Result<(String, [u8; 32]), EdgeError> {
    let secret = random_bytes::<32>()?;
    let token = encode_hex(&secret);
    let token_hash = hash_station_session_token(&token);
    Ok((token, token_hash))
}

/// Computes the 32-byte domain-separated digest of a station session token via `zetik-crypto`.
#[must_use]
pub(crate) fn hash_station_session_token(token: &str) -> [u8; 32] {
    hash_domain_32(b"zetik:edge:station-session:v1:", token.as_bytes())
}

/// Computes the 32-byte domain-separated digest of an operator RFID/barcode badge via `zetik-crypto`.
#[must_use]
pub(crate) fn hash_station_badge(raw_badge: &str) -> [u8; 32] {
    hash_domain_32(b"zetik:edge:station-badge:v1:", raw_badge.trim().as_bytes())
}

/// Formats the `Set-Cookie` header for an authenticated Zetik Station operator session.
#[must_use]
pub(crate) fn format_station_session_set_cookie(
    token: &str,
    max_age_secs: i64,
    secure: bool,
) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{STATION_SESSION_COOKIE_NAME}={token}; HttpOnly; SameSite=Strict{secure_attr}; Path=/; Max-Age={max_age_secs}"
    )
}

/// Formats the `Set-Cookie` header that clears the Zetik Station session cookie.
#[must_use]
pub(crate) fn format_station_session_clear_cookie(secure: bool) -> String {
    let secure_attr = if secure { "; Secure" } else { "" };
    format!(
        "{STATION_SESSION_COOKIE_NAME}=; HttpOnly; SameSite=Strict{secure_attr}; Path=/; Max-Age=0"
    )
}

/// Extracts the `zetik_station_session` cookie value from a raw `Cookie` header.
#[must_use]
pub(crate) fn extract_station_session_cookie(cookie_header: &str) -> Option<&str> {
    extract_cookie_by_name(cookie_header, STATION_SESSION_COOKIE_NAME)
}

/// Extracts the `zetik_session` cookie value from a raw `Cookie` header.
#[must_use]
pub(crate) fn extract_session_cookie(cookie_header: &str) -> Option<&str> {
    extract_cookie_by_name(cookie_header, ADMIN_SESSION_COOKIE_NAME)
}

fn extract_cookie_by_name<'a>(cookie_header: &'a str, name: &str) -> Option<&'a str> {
    for part in cookie_header.split(';') {
        let trimmed = part.trim();
        if let Some(val) = trimmed.strip_prefix(name)
            && let Some(val) = val.strip_prefix('=')
            && !val.is_empty()
        {
            return Some(val);
        }
    }
    None
}
