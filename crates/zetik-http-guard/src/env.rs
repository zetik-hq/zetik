//! Runtime environment mode (`ZETIK_ENV`) and fail-closed production validators.

// Rust guideline compliant 2026-10-09

use std::env;
use std::fmt::{Display, Formatter};
use std::net::SocketAddr;

use crate::error::GuardError;

/// Environment variable selecting the Zetik runtime environment mode.
pub const ZETIK_ENV_VAR: &str = "ZETIK_ENV";

/// Environment variable explicitly acknowledging a trusted TLS-terminating reverse proxy.
pub const ZETIK_TRUSTED_PROXY_VAR: &str = "ZETIK_TRUSTED_PROXY";

/// Minimum number of distinct byte values required in a 256-bit production key.
pub const MIN_KEY_DISTINCT_BYTES: usize = 8;

/// Minimum length in bytes required for a production shared secret or tunnel token.
pub const MIN_PRODUCTION_TOKEN_LEN: usize = 16;

/// Runtime environment mode controlling fail-closed startup enforcement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ZetikEnv {
    /// Local development mode (default when `ZETIK_ENV` is unset).
    #[default]
    Development,
    /// Automated test mode.
    Test,
    /// Strict production mode enforcing fail-closed startup checks.
    Production,
}

impl ZetikEnv {
    /// Parses a `ZETIK_ENV` value (`development`, `dev`, `test`, `production`, `prod`).
    ///
    /// # Errors
    ///
    /// Returns [`GuardError::InvalidConfig`] when `raw` is not a recognized mode.
    pub fn parse(raw: &str) -> Result<Self, GuardError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "dev" | "development" => Ok(Self::Development),
            "test" => Ok(Self::Test),
            "prod" | "production" => Ok(Self::Production),
            other => Err(GuardError::InvalidConfig(format!(
                "unsupported {ZETIK_ENV_VAR} `{other}` (expected development, test, or production)"
            ))),
        }
    }

    /// Reads `ZETIK_ENV` from the current process environment, defaulting to development.
    ///
    /// # Errors
    ///
    /// Returns [`GuardError::InvalidConfig`] when `ZETIK_ENV` holds an unknown value.
    pub fn from_env() -> Result<Self, GuardError> {
        Self::from_lookup(|name| env::var(name).ok())
    }

    /// Reads `ZETIK_ENV` using the supplied lookup closure for deterministic tests.
    ///
    /// # Errors
    ///
    /// Returns [`GuardError::InvalidConfig`] when `ZETIK_ENV` holds an unknown value.
    pub fn from_lookup<F>(lookup: F) -> Result<Self, GuardError>
    where
        F: Fn(&str) -> Option<String>,
    {
        match lookup(ZETIK_ENV_VAR) {
            Some(raw) => Self::parse(&raw),
            None => Ok(Self::Development),
        }
    }

    /// Returns `true` when running in strict production mode.
    #[must_use]
    pub const fn is_production(self) -> bool {
        matches!(self, Self::Production)
    }

    /// Returns the canonical lowercase environment name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Development => "development",
            Self::Test => "test",
            Self::Production => "production",
        }
    }
}

impl Display for ZetikEnv {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Parses a boolean environment variable (`true`/`1`/`yes`/`on` vs `false`/`0`/`no`/`off`).
///
/// # Errors
///
/// Returns [`GuardError::InvalidConfig`] when `raw` is not a recognized boolean literal.
pub fn parse_bool_flag(raw: &str, var_name: &str) -> Result<bool, GuardError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" | "" => Ok(false),
        other => Err(GuardError::InvalidConfig(format!(
            "invalid {var_name} `{other}` (expected true or false)"
        ))),
    }
}

/// Reads `ZETIK_TRUSTED_PROXY` from the current process environment (defaults to `false`).
///
/// # Errors
///
/// Returns [`GuardError::InvalidConfig`] if `ZETIK_TRUSTED_PROXY` holds an invalid boolean.
pub fn trusted_proxy_from_env() -> Result<bool, GuardError> {
    trusted_proxy_from_lookup(|name| env::var(name).ok())
}

/// Reads `ZETIK_TRUSTED_PROXY` using a lookup closure for deterministic tests.
///
/// # Errors
///
/// Returns [`GuardError::InvalidConfig`] if `ZETIK_TRUSTED_PROXY` holds an invalid boolean.
pub fn trusted_proxy_from_lookup<F>(lookup: F) -> Result<bool, GuardError>
where
    F: Fn(&str) -> Option<String>,
{
    match lookup(ZETIK_TRUSTED_PROXY_VAR) {
        Some(raw) => parse_bool_flag(&raw, ZETIK_TRUSTED_PROXY_VAR),
        None => Ok(false),
    }
}

/// Rejects weak, default, all-constant, or trivial sequential 32-byte encryption keys.
///
/// # Errors
///
/// Returns [`GuardError::ProductionViolation`] when `key` has low byte diversity or
/// matches a trivial constant or sequential pattern.
pub fn validate_secret_key_32(key: &[u8; 32], key_name: &str) -> Result<(), GuardError> {
    let mut seen = [false; 256];
    let mut distinct = 0_usize;
    for &byte in key {
        let idx = usize::from(byte);
        if !seen[idx] {
            seen[idx] = true;
            distinct += 1;
        }
    }
    if distinct <= 1 {
        return Err(GuardError::ProductionViolation(format!(
            "{key_name} uses a constant/default byte pattern; configure a 32-byte CSPRNG key"
        )));
    }
    if distinct < MIN_KEY_DISTINCT_BYTES {
        return Err(GuardError::ProductionViolation(format!(
            "{key_name} has insufficient byte diversity ({distinct} distinct bytes; minimum {MIN_KEY_DISTINCT_BYTES}); configure a 32-byte CSPRNG key"
        )));
    }
    let ascending = key.windows(2).all(|w| w[1] == w[0].wrapping_add(1));
    let descending = key.windows(2).all(|w| w[1] == w[0].wrapping_sub(1));
    if ascending || descending {
        return Err(GuardError::ProductionViolation(format!(
            "{key_name} is a trivial sequential pattern; configure a 32-byte CSPRNG key"
        )));
    }
    Ok(())
}

/// Rejects weak shared secrets or tunnel tokens in production mode.
///
/// # Errors
///
/// Returns [`GuardError::ProductionViolation`] when `env` is production and `token`
/// is shorter than [`MIN_PRODUCTION_TOKEN_LEN`] or has fewer than 4 distinct bytes.
pub fn validate_production_token(
    env: ZetikEnv,
    token: &str,
    token_name: &str,
) -> Result<(), GuardError> {
    if !env.is_production() {
        return Ok(());
    }
    let bytes = token.as_bytes();
    if bytes.len() < MIN_PRODUCTION_TOKEN_LEN {
        return Err(GuardError::ProductionViolation(format!(
            "{token_name} must be at least {MIN_PRODUCTION_TOKEN_LEN} bytes in production"
        )));
    }
    let mut seen = [false; 256];
    let mut distinct = 0_usize;
    for &byte in bytes {
        let idx = usize::from(byte);
        if !seen[idx] {
            seen[idx] = true;
            distinct += 1;
        }
    }
    if distinct < 4 {
        return Err(GuardError::ProductionViolation(format!(
            "{token_name} has too little entropy ({distinct} distinct bytes) for production"
        )));
    }
    Ok(())
}

/// Rejects non-loopback plaintext HTTP listeners in production without TLS or trusted proxy.
///
/// # Errors
///
/// Returns [`GuardError::ProductionViolation`] when `env` is production, `bind_addr` is not
/// loopback, and neither `native_tls` nor `trusted_proxy` is enabled.
pub fn validate_listener_exposure(
    env: ZetikEnv,
    bind_addr: SocketAddr,
    native_tls: bool,
    trusted_proxy: bool,
    listener_name: &str,
) -> Result<(), GuardError> {
    if !env.is_production() {
        return Ok(());
    }
    if !bind_addr.ip().is_loopback() && !native_tls && !trusted_proxy {
        return Err(GuardError::ProductionViolation(format!(
            "{listener_name} cannot bind non-loopback address {bind_addr} in production without native TLS or {ZETIK_TRUSTED_PROXY_VAR}=true"
        )));
    }
    Ok(())
}
