//! Compile-time `Send + Sync` assertions for all public types in `zetik-http-guard` (`M-TYPES-SEND`).

// Rust guideline compliant 2026-10-09

use zetik_http_guard::{
    FixedRateLimitClock, GuardError, RateLimitConfig, RateLimitDecision, RateLimitKey,
    RateLimitRule, RateLimiter, SecurityHeadersConfig, SystemRateLimitClock, ZetikEnv,
};

#[cfg(feature = "axum")]
use zetik_http_guard::{RateLimitLayerState, RouteRateLimitMatch};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<ZetikEnv>();
    assert_send_sync::<GuardError>();
    assert_send_sync::<SecurityHeadersConfig>();
    assert_send_sync::<SystemRateLimitClock>();
    assert_send_sync::<FixedRateLimitClock>();
    assert_send_sync::<RateLimitRule>();
    assert_send_sync::<RateLimitConfig>();
    assert_send_sync::<RateLimitKey>();
    assert_send_sync::<RateLimitDecision>();
    assert_send_sync::<RateLimiter>();
    #[cfg(feature = "axum")]
    {
        assert_send_sync::<RouteRateLimitMatch>();
        assert_send_sync::<RateLimitLayerState>();
    }
}
