//! Shared production fail-closed guards, bounded HTTP rate limiting, and security headers.

// Rust guideline compliant 2026-10-09

mod env;
mod error;
mod headers;
mod rate_limit;

#[doc(inline)]
pub use env::{
    MIN_KEY_DISTINCT_BYTES, MIN_PRODUCTION_TOKEN_LEN, ZETIK_ENV_VAR, ZETIK_TRUSTED_PROXY_VAR,
    ZetikEnv, parse_bool_flag, trusted_proxy_from_env, trusted_proxy_from_lookup,
    validate_listener_exposure, validate_production_token, validate_secret_key_32,
};
#[doc(inline)]
pub use error::GuardError;
#[cfg(feature = "axum")]
#[doc(inline)]
pub use headers::security_headers_middleware;
#[doc(inline)]
pub use headers::{
    HSTS_HEADER_VALUE, SecurityHeadersConfig, WASM_COMPATIBLE_CSP, apply_security_headers,
};
#[doc(inline)]
pub use rate_limit::{
    DEFAULT_MAX_BUCKETS, DEFAULT_WINDOW_MS, FixedRateLimitClock, RateLimitClock, RateLimitConfig,
    RateLimitDecision, RateLimitKey, RateLimitRule, RateLimiter, SystemRateLimitClock,
    build_subject_key, extract_client_ip,
};
#[cfg(feature = "axum")]
#[doc(inline)]
pub use rate_limit::{
    RateLimitLayerState, RouteClassifier, RouteRateLimitMatch, rate_limit_middleware,
};
