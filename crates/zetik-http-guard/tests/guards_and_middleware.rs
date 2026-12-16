//! Integration tests for `zetik-http-guard` startup validators, rate limiter, and security headers.

// Rust guideline compliant 2026-10-09

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use http::HeaderMap;
use http::header::HeaderValue;
use zetik_http_guard::{
    FixedRateLimitClock, GuardError, HSTS_HEADER_VALUE, RateLimitDecision, RateLimitRule,
    RateLimiter, SecurityHeadersConfig, WASM_COMPATIBLE_CSP, ZetikEnv, apply_security_headers,
    build_subject_key, extract_client_ip, trusted_proxy_from_lookup, validate_listener_exposure,
    validate_production_token, validate_secret_key_32,
};

#[test]
fn zetik_env_defaults_to_development_and_rejects_typos() {
    assert_eq!(
        ZetikEnv::from_lookup(|_| None).expect("default env"),
        ZetikEnv::Development
    );
    assert_eq!(
        ZetikEnv::from_lookup(|_| Some("  PRODUCTION ".to_owned())).expect("prod"),
        ZetikEnv::Production
    );
    assert_eq!(
        ZetikEnv::from_lookup(|_| Some("test".to_owned())).expect("test"),
        ZetikEnv::Test
    );
    let err = ZetikEnv::from_lookup(|_| Some("producton".to_owned())).expect_err("typo fails");
    assert!(matches!(err, GuardError::InvalidConfig(_)));
}

#[test]
fn trusted_proxy_flag_defaults_false_and_rejects_invalid_values() {
    assert!(!trusted_proxy_from_lookup(|_| None).expect("default false"));
    assert!(trusted_proxy_from_lookup(|_| Some("true".to_owned())).expect("true"));
    assert!(trusted_proxy_from_lookup(|_| Some("1".to_owned())).expect("1"));
    assert!(!trusted_proxy_from_lookup(|_| Some("false".to_owned())).expect("false"));
    assert!(trusted_proxy_from_lookup(|_| Some("maybe".to_owned())).is_err());
}

#[test]
fn secret_key_validator_rejects_weak_and_default_keys() {
    assert!(validate_secret_key_32(&[0x00; 32], "k").is_err());
    assert!(validate_secret_key_32(&[0x5A; 32], "k").is_err());
    let mut repeating = [0_u8; 32];
    for (idx, b) in repeating.iter_mut().enumerate() {
        *b = [0xDE, 0xAD, 0xBE, 0xEF][idx % 4];
    }
    assert!(validate_secret_key_32(&repeating, "k").is_err());

    let sequential: [u8; 32] = std::array::from_fn(|i| u8::try_from(i).unwrap_or(0));
    assert!(validate_secret_key_32(&sequential, "k").is_err());

    let strong: [u8; 32] = [
        0x91, 0x3b, 0xf2, 0x04, 0x7c, 0xa8, 0x19, 0x55, 0xe3, 0x20, 0x6d, 0xbb, 0x47, 0x0f, 0xc9,
        0x82, 0x13, 0xfe, 0x5a, 0x9c, 0x28, 0xd4, 0x61, 0x0a, 0x77, 0xb0, 0x3e, 0x85, 0xc2, 0x49,
        0x1d, 0xa6,
    ];
    assert!(validate_secret_key_32(&strong, "k").is_ok());
}

#[test]
fn production_token_validator_rejects_short_or_low_entropy_tokens() {
    assert!(validate_production_token(ZetikEnv::Development, "short", "tok").is_ok());
    assert!(validate_production_token(ZetikEnv::Production, "short", "tok").is_err());
    assert!(
        validate_production_token(ZetikEnv::Production, "aaaaaaaaaaaaaaaaaaaa", "tok").is_err()
    );
    assert!(validate_production_token(ZetikEnv::Production, "tkn-9a3f7c2b1e4d8065", "tok").is_ok());
}

#[test]
fn listener_exposure_rejects_non_loopback_plaintext_in_production() {
    let loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080);
    let wildcard = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 8080);

    assert!(
        validate_listener_exposure(ZetikEnv::Development, wildcard, false, false, "http").is_ok()
    );
    assert!(
        validate_listener_exposure(ZetikEnv::Production, loopback, false, false, "http").is_ok()
    );
    assert!(
        validate_listener_exposure(ZetikEnv::Production, wildcard, false, false, "http").is_err()
    );
    assert!(
        validate_listener_exposure(ZetikEnv::Production, wildcard, true, false, "http").is_ok()
    );
    assert!(
        validate_listener_exposure(ZetikEnv::Production, wildcard, false, true, "http").is_ok()
    );
}

#[test]
fn rate_limiter_enforces_deterministic_burst_and_bounded_memory() {
    let clock = Arc::new(FixedRateLimitClock::new(1_000_000));
    let limiter = RateLimiter::new(
        3,
        Arc::clone(&clock) as Arc<dyn zetik_http_guard::RateLimitClock>,
    );
    let rule = RateLimitRule::new(2, 10_000);

    assert_eq!(
        limiter.check("POST /login", "ip:10.0.0.1", rule),
        RateLimitDecision::Allow { remaining: 1 }
    );
    assert_eq!(
        limiter.check("POST /login", "ip:10.0.0.1", rule),
        RateLimitDecision::Allow { remaining: 0 }
    );
    assert_eq!(
        limiter.check("POST /login", "ip:10.0.0.1", rule),
        RateLimitDecision::Deny {
            retry_after_secs: 10
        }
    );

    // Advance 4 seconds: Retry-After drops to 6 seconds.
    clock.advance_ms(4_000);
    assert_eq!(
        limiter.check("POST /login", "ip:10.0.0.1", rule),
        RateLimitDecision::Deny {
            retry_after_secs: 6
        }
    );

    // Advance past the 10-second window: quota resets.
    clock.advance_ms(6_000);
    assert_eq!(
        limiter.check("POST /login", "ip:10.0.0.1", rule),
        RateLimitDecision::Allow { remaining: 1 }
    );

    // Bounded memory: inserting 20 distinct IPs never exceeds max_buckets=3.
    for idx in 0_u8..20 {
        clock.advance_ms(1);
        let _ = limiter.check("POST /login", &format!("ip:10.0.0.{idx}"), rule);
        assert!(limiter.bucket_count() <= 3);
    }
}

#[test]
fn client_ip_ignores_spoofed_headers_unless_trusted_proxy_is_enabled() {
    let peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)), 44321);
    let mut headers = HeaderMap::new();
    headers.insert(
        "x-forwarded-for",
        HeaderValue::from_static("198.51.100.7, 203.0.113.42"),
    );

    // Untrusted mode: spoofed X-Forwarded-For is ignored.
    assert_eq!(
        extract_client_ip(&headers, Some(peer), false),
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50))
    );
    // Trusted proxy mode: rightmost IP appended by the trusted proxy is selected.
    assert_eq!(
        extract_client_ip(&headers, Some(peer), true),
        IpAddr::V4(Ipv4Addr::new(203, 0, 113, 42))
    );

    // RFC 7239 Forwarded header takes precedence in trusted proxy mode.
    headers.insert(
        "forwarded",
        HeaderValue::from_static("for=198.51.100.9, for=\"[2001:db8::5]:8443\";proto=https"),
    );
    assert_eq!(
        extract_client_ip(&headers, Some(peer), false),
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50))
    );
    assert_eq!(
        extract_client_ip(&headers, Some(peer), true),
        IpAddr::V6(Ipv6Addr::new(0x2001, 0x0db8, 0, 0, 0, 0, 0, 5))
    );
}

#[test]
fn client_ip_prefers_last_header_when_proxy_appends_multiple_forwarded_headers() {
    let peer = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 50)), 44321);

    let mut xff_headers = HeaderMap::new();
    // Client-spoofed first header, reverse-proxy-appended second header.
    xff_headers.append("x-forwarded-for", HeaderValue::from_static("198.51.100.7"));
    xff_headers.append(
        "x-forwarded-for",
        HeaderValue::from_static("10.0.0.1, 203.0.113.99"),
    );
    assert_eq!(
        extract_client_ip(&xff_headers, Some(peer), true),
        IpAddr::V4(Ipv4Addr::new(203, 0, 113, 99))
    );

    let mut fwd_headers = HeaderMap::new();
    fwd_headers.append("forwarded", HeaderValue::from_static("for=198.51.100.9"));
    fwd_headers.append(
        "forwarded",
        HeaderValue::from_static("for=10.0.0.2, for=203.0.113.77;proto=https"),
    );
    assert_eq!(
        extract_client_ip(&fwd_headers, Some(peer), true),
        IpAddr::V4(Ipv4Addr::new(203, 0, 113, 77))
    );
}

#[test]
fn subject_key_isolates_shop_floor_actors_behind_shared_nat() {
    let nat_ip = IpAddr::V4(Ipv4Addr::new(10, 20, 30, 40));
    let headers = HeaderMap::new();
    let k1 = build_subject_key(&headers, nat_ip, Some("station-line-1"));
    let k2 = build_subject_key(&headers, nat_ip, Some("station-line-2"));
    assert_ne!(k1, k2);
}

#[test]
fn security_headers_attach_csp_and_conditional_hsts() {
    let mut plain_headers = HeaderMap::new();
    apply_security_headers(
        &mut plain_headers,
        &SecurityHeadersConfig::for_transport(false, false),
    );
    assert_eq!(
        plain_headers
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        plain_headers
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        plain_headers
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    assert_eq!(
        plain_headers
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok()),
        Some(WASM_COMPATIBLE_CSP)
    );
    assert!(plain_headers.get("strict-transport-security").is_none());

    let mut tls_headers = HeaderMap::new();
    apply_security_headers(
        &mut tls_headers,
        &SecurityHeadersConfig::for_transport(false, true),
    );
    assert_eq!(
        tls_headers
            .get("strict-transport-security")
            .and_then(|v| v.to_str().ok()),
        Some(HSTS_HEADER_VALUE)
    );
}

#[cfg(feature = "axum")]
#[tokio::test]
async fn axum_middlewares_enforce_429_retry_after_and_security_headers() {
    use axum::Router;
    use axum::body::Body;
    use axum::middleware;
    use axum::routing::post;
    use http::{Method, Request, StatusCode};
    use tower::ServiceExt as _;
    use zetik_http_guard::{
        RateLimitConfig, RateLimitLayerState, RouteRateLimitMatch, rate_limit_middleware,
        security_headers_middleware,
    };

    let clock = Arc::new(FixedRateLimitClock::new(500_000));
    let rl_cfg = RateLimitConfig {
        trusted_proxy: false,
        max_buckets: 32,
        auth_rule: RateLimitRule::new(2, 30_000),
        clock: Arc::clone(&clock) as Arc<dyn zetik_http_guard::RateLimitClock>,
        ..RateLimitConfig::default()
    };
    let classifier = Arc::new(|method: &Method, path: &str, cfg: &RateLimitConfig| {
        if method == Method::POST && path == "/api/v1/auth/login" {
            Some(RouteRateLimitMatch {
                route_group: "POST /api/v1/auth/login".to_owned(),
                actor_hint: None,
                rule: cfg.auth_rule,
            })
        } else {
            None
        }
    });
    let app = Router::new()
        .route("/api/v1/auth/login", post(|| async { StatusCode::OK }))
        .layer(middleware::from_fn_with_state(
            RateLimitLayerState::new(rl_cfg, classifier),
            rate_limit_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            SecurityHeadersConfig::for_transport(false, true),
            security_headers_middleware,
        ));

    for attempt in 0..3 {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/auth/login")
            // Attempt to spoof a different IP on each request — must be ignored!
            .header("x-forwarded-for", format!("198.51.100.{attempt}"))
            .body(Body::empty())
            .expect("request");
        let resp = app.clone().oneshot(req).await.expect("response");
        assert_eq!(
            resp.headers()
                .get("x-frame-options")
                .and_then(|v| v.to_str().ok()),
            Some("DENY")
        );
        assert_eq!(
            resp.headers()
                .get("strict-transport-security")
                .and_then(|v| v.to_str().ok()),
            Some(HSTS_HEADER_VALUE)
        );
        if attempt < 2 {
            assert_eq!(resp.status(), StatusCode::OK);
        } else {
            assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(
                resp.headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok()),
                Some("30")
            );
        }
    }
}

#[cfg(feature = "axum")]
#[tokio::test]
async fn rotating_auth_and_cookie_headers_cannot_bypass_per_ip_rate_limit() {
    use axum::Router;
    use axum::body::Body;
    use axum::middleware;
    use axum::routing::post;
    use http::{Method, Request, StatusCode};
    use tower::ServiceExt as _;
    use zetik_http_guard::{
        RateLimitConfig, RateLimitLayerState, RouteRateLimitMatch, rate_limit_middleware,
    };

    let clock = Arc::new(FixedRateLimitClock::new(600_000));
    let rl_cfg = RateLimitConfig {
        trusted_proxy: false,
        max_buckets: 32,
        auth_rule: RateLimitRule::new(2, 30_000),
        clock: Arc::clone(&clock) as Arc<dyn zetik_http_guard::RateLimitClock>,
        ..RateLimitConfig::default()
    };
    let classifier = Arc::new(|method: &Method, path: &str, cfg: &RateLimitConfig| {
        if method == Method::POST && path == "/api/v1/auth/login" {
            Some(RouteRateLimitMatch {
                route_group: "POST /api/v1/auth/login".to_owned(),
                actor_hint: None,
                rule: cfg.auth_rule,
            })
        } else {
            None
        }
    });
    let app = Router::new()
        .route("/api/v1/auth/login", post(|| async { StatusCode::OK }))
        .layer(middleware::from_fn_with_state(
            RateLimitLayerState::new(rl_cfg, classifier),
            rate_limit_middleware,
        ));

    // Rotate distinct bogus Authorization and Cookie headers on every attempt.
    for attempt in 0..4 {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/api/v1/auth/login")
            .header("authorization", format!("Bearer fake-token-{attempt}"))
            .header("cookie", format!("zetik_session=fake-session-{attempt}"))
            .body(Body::empty())
            .expect("request");
        let resp = app.clone().oneshot(req).await.expect("response");
        if attempt < 2 {
            assert_eq!(resp.status(), StatusCode::OK);
        } else {
            assert_eq!(
                resp.status(),
                StatusCode::TOO_MANY_REQUESTS,
                "rotating headers must not bypass per-IP rate limit on attempt {attempt}"
            );
        }
    }
}
