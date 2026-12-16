//! Bounded in-process HTTP rate limiter with injectable clock and trusted-proxy IP extraction.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use http::HeaderMap;
use http::header::{AUTHORIZATION, COOKIE};
use zetik_crypto::compute_content_hash;

/// Default maximum number of concurrent rate-limit buckets held in memory.
pub const DEFAULT_MAX_BUCKETS: usize = 16_384;

/// Default rolling window length in milliseconds (60 seconds).
pub const DEFAULT_WINDOW_MS: i64 = 60_000;

/// Clock abstraction for deterministic rate-limit testing.
pub trait RateLimitClock: Send + Sync + Debug {
    /// Returns the current timestamp in Unix milliseconds.
    fn now_unix_ms(&self) -> i64;
}

/// Production wall-clock implementation backed by [`SystemTime`].
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemRateLimitClock;

impl RateLimitClock for SystemRateLimitClock {
    fn now_unix_ms(&self) -> i64 {
        let Ok(duration) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return 0;
        };
        i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
    }
}

/// Deterministic injectable clock for rate-limit unit and integration tests.
#[derive(Debug)]
pub struct FixedRateLimitClock {
    now_ms: AtomicI64,
}

impl FixedRateLimitClock {
    /// Creates a clock initialized at `initial_unix_ms`.
    #[must_use]
    pub const fn new(initial_unix_ms: i64) -> Self {
        Self {
            now_ms: AtomicI64::new(initial_unix_ms),
        }
    }

    /// Advances the clock forward by `delta_ms` milliseconds.
    pub fn advance_ms(&self, delta_ms: i64) {
        self.now_ms.fetch_add(delta_ms, Ordering::SeqCst);
    }

    /// Sets the clock to an exact Unix millisecond timestamp.
    pub fn set_ms(&self, unix_ms: i64) {
        self.now_ms.store(unix_ms, Ordering::SeqCst);
    }
}

impl RateLimitClock for FixedRateLimitClock {
    fn now_unix_ms(&self) -> i64 {
        self.now_ms.load(Ordering::SeqCst)
    }
}

/// Burst quota rule applied to a logical route group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimitRule {
    /// Maximum requests allowed per subject within one window.
    pub max_requests: u32,
    /// Fixed window duration in milliseconds.
    pub window_ms: i64,
}

impl RateLimitRule {
    /// Creates a rate-limit rule allowing `max_requests` per `window_ms`.
    #[must_use]
    pub const fn new(max_requests: u32, window_ms: i64) -> Self {
        Self {
            max_requests,
            window_ms,
        }
    }
}

/// Configuration for a bounded in-process [`RateLimiter`].
#[derive(Debug, Clone)]
pub struct RateLimitConfig {
    /// Whether `Forwarded` and `X-Forwarded-For` headers are honored.
    pub trusted_proxy: bool,
    /// Maximum number of active subject buckets retained in memory.
    pub max_buckets: usize,
    /// Default rule for authentication endpoints (login, TOTP, pairing, bootstrap).
    pub auth_rule: RateLimitRule,
    /// Default rule for public registration, signup, and trial claim redemption endpoints.
    pub public_signup_rule: RateLimitRule,
    /// Default rule for machine-to-machine renewal and PSP webhook endpoints.
    pub webhook_and_renewal_rule: RateLimitRule,
    /// Injectable clock driving window expiration.
    pub clock: Arc<dyn RateLimitClock>,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            trusted_proxy: false,
            max_buckets: DEFAULT_MAX_BUCKETS,
            auth_rule: RateLimitRule::new(20, DEFAULT_WINDOW_MS),
            public_signup_rule: RateLimitRule::new(15, DEFAULT_WINDOW_MS),
            webhook_and_renewal_rule: RateLimitRule::new(60, DEFAULT_WINDOW_MS),
            clock: Arc::new(SystemRateLimitClock),
        }
    }
}

/// Composite key isolating rate-limit quotas by route group and actor/IP subject.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RateLimitKey {
    /// Logical route group identifier (e.g. `POST /api/v1/auth/login`).
    pub route: String,
    /// Actor-and-IP or IP-only subject key.
    pub subject: String,
}

/// Outcome of a single rate-limit evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateLimitDecision {
    /// Request is permitted with `remaining` requests left in the current window.
    Allow {
        /// Remaining requests permitted before throttling.
        remaining: u32,
    },
    /// Request exceeded the quota and must be rejected with `429 Too Many Requests`.
    Deny {
        /// Whole seconds to advertise in the `Retry-After` response header.
        retry_after_secs: u64,
    },
}

#[derive(Debug, Clone, Copy)]
struct Bucket {
    window_start_ms: i64,
    window_ms: i64,
    count: u32,
    last_seen_ms: i64,
}

/// Thread-safe, bounded-memory in-process rate limiter.
#[derive(Debug, Clone)]
pub struct RateLimiter {
    max_buckets: usize,
    clock: Arc<dyn RateLimitClock>,
    buckets: Arc<Mutex<BTreeMap<RateLimitKey, Bucket>>>,
}

impl RateLimiter {
    /// Creates a bounded rate limiter with `max_buckets` capacity and injectable `clock`.
    #[must_use]
    pub fn new(max_buckets: usize, clock: Arc<dyn RateLimitClock>) -> Self {
        Self {
            max_buckets: max_buckets.max(1),
            clock,
            buckets: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    /// Evaluates and records one request for `(route, subject)` against `rule`.
    #[must_use]
    pub fn check(&self, route: &str, subject: &str, rule: RateLimitRule) -> RateLimitDecision {
        let max_requests = rule.max_requests.max(1);
        let window_ms = rule.window_ms.max(1);
        let now_ms = self.clock.now_unix_ms();
        let key = RateLimitKey {
            route: route.to_owned(),
            subject: subject.to_owned(),
        };

        let mut guard = match self.buckets.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };

        if let Some(bucket) = guard.get_mut(&key) {
            if now_ms.saturating_sub(bucket.window_start_ms) >= window_ms {
                bucket.window_start_ms = now_ms;
                bucket.window_ms = window_ms;
                bucket.count = 1;
                bucket.last_seen_ms = now_ms;
                return RateLimitDecision::Allow {
                    remaining: max_requests.saturating_sub(1),
                };
            }
            if bucket.count < max_requests {
                bucket.count += 1;
                bucket.last_seen_ms = now_ms;
                return RateLimitDecision::Allow {
                    remaining: max_requests.saturating_sub(bucket.count),
                };
            }
            let reset_at_ms = bucket.window_start_ms.saturating_add(window_ms);
            let remaining_ms = reset_at_ms.saturating_sub(now_ms).max(1);
            let retry_after_secs =
                u64::try_from(remaining_ms.saturating_add(999) / 1_000).unwrap_or(1);
            return RateLimitDecision::Deny {
                retry_after_secs: retry_after_secs.max(1),
            };
        }

        if guard.len() >= self.max_buckets {
            guard.retain(|_, b| now_ms.saturating_sub(b.window_start_ms) < b.window_ms);
        }
        if guard.len() >= self.max_buckets
            && let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, b)| b.last_seen_ms)
                .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        }

        guard.insert(
            key,
            Bucket {
                window_start_ms: now_ms,
                window_ms,
                count: 1,
                last_seen_ms: now_ms,
            },
        );
        RateLimitDecision::Allow {
            remaining: max_requests.saturating_sub(1),
        }
    }

    /// Returns the number of active buckets currently held in memory.
    #[must_use]
    pub fn bucket_count(&self) -> usize {
        let guard = match self.buckets.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.len()
    }
}

/// Extracts the effective client IP, honoring forwarded headers only when `trusted_proxy` is true.
///
/// When `trusted_proxy` is `true`, parses the rightmost valid IP from RFC 7239 `Forwarded`
/// (`for=...`) or `X-Forwarded-For` so clients cannot spoof prepended proxy headers.
/// When `trusted_proxy` is `false`, ignores all forwarded headers and returns `peer_addr`.
#[must_use]
pub fn extract_client_ip(
    headers: &HeaderMap,
    peer_addr: Option<SocketAddr>,
    trusted_proxy: bool,
) -> IpAddr {
    if trusted_proxy {
        if let Some(ip) = extract_forwarded_header_ip(headers) {
            return ip;
        }
        if let Some(ip) = extract_x_forwarded_for_ip(headers) {
            return ip;
        }
    }
    peer_addr.map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |addr| addr.ip())
}

fn extract_forwarded_header_ip(headers: &HeaderMap) -> Option<IpAddr> {
    for value in headers.get_all("forwarded").iter().rev() {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for element in raw.rsplit(',') {
            for param in element.split(';') {
                let trimmed = param.trim();
                if let Some((key, val)) = trimmed.split_once('=')
                    && key.trim().eq_ignore_ascii_case("for")
                    && let Some(ip) = parse_forwarded_ip_token(val)
                {
                    return Some(ip);
                }
            }
        }
    }
    None
}

fn parse_forwarded_ip_token(raw: &str) -> Option<IpAddr> {
    let unquoted = raw.trim().trim_matches('"').trim();
    if let Some(rest) = unquoted.strip_prefix('[') {
        let end = rest.find(']')?;
        return rest[..end].parse::<IpAddr>().ok();
    }
    if let Ok(ip) = unquoted.parse::<IpAddr>() {
        return Some(ip);
    }
    if let Ok(sock) = unquoted.parse::<SocketAddr>() {
        return Some(sock.ip());
    }
    None
}

fn extract_x_forwarded_for_ip(headers: &HeaderMap) -> Option<IpAddr> {
    for value in headers.get_all("x-forwarded-for").iter().rev() {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for entry in raw.rsplit(',') {
            let trimmed = entry.trim();
            if let Ok(ip) = trimmed.parse::<IpAddr>() {
                return Some(ip);
            }
            if let Ok(sock) = trimmed.parse::<SocketAddr>() {
                return Some(sock.ip());
            }
        }
    }
    None
}

/// Derives an opaque, non-reversible actor-plus-IP subject key for rate-limit scoping.
///
/// Combines optional explicit `actor_hint` (such as a station ID), or a hashed
/// credential fingerprint from `Authorization` / `Cookie`, with `client_ip` so
/// distinct authenticated operators behind one shop-floor NAT IP do not starve each other.
#[must_use]
pub fn build_subject_key(
    headers: &HeaderMap,
    client_ip: IpAddr,
    actor_hint: Option<&str>,
) -> String {
    if let Some(hint) = actor_hint.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("actor:{hint}@{client_ip}");
    }
    if let Some(fp) = extract_credential_fingerprint(headers) {
        return format!("cred:{fp}@{client_ip}");
    }
    format!("ip:{client_ip}")
}

fn extract_credential_fingerprint(headers: &HeaderMap) -> Option<String> {
    if let Some(auth) = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        return Some(short_hash_hex(b"zetik:rl:auth:v1:", auth.as_bytes()));
    }
    if let Some(cookie) = headers
        .get(COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        for part in cookie.split(';') {
            let trimmed = part.trim();
            if let Some((name, val)) = trimmed.split_once('=')
                && matches!(
                    name.trim(),
                    "zetik_session" | "zetik_station_session" | "zetik_portal_session"
                )
                && !val.trim().is_empty()
            {
                return Some(short_hash_hex(
                    b"zetik:rl:cookie:v1:",
                    val.trim().as_bytes(),
                ));
            }
        }
    }
    None
}

fn short_hash_hex(domain: &[u8], payload: &[u8]) -> String {
    let mut buf = Vec::with_capacity(domain.len() + payload.len());
    buf.extend_from_slice(domain);
    buf.extend_from_slice(payload);
    let digest = compute_content_hash(&buf);
    let mut out = String::with_capacity(16);
    for byte in &digest.as_bytes()[..8] {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

#[cfg(feature = "axum")]
/// Per-route rate-limit match returned by a server's route classifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteRateLimitMatch {
    /// Logical route bucket key (e.g. `POST /api/v1/auth/login`).
    pub route_group: String,
    /// Optional actor scope hint (e.g. station ID for shop-floor kiosk logins).
    pub actor_hint: Option<String>,
    /// Quota rule enforced for this route.
    pub rule: RateLimitRule,
}

#[cfg(feature = "axum")]
/// Function mapping `(method, path)` to an optional [`RouteRateLimitMatch`].
pub type RouteClassifier =
    Arc<dyn Fn(&http::Method, &str, &RateLimitConfig) -> Option<RouteRateLimitMatch> + Send + Sync>;

#[cfg(feature = "axum")]
/// Shared Axum middleware state enforcing route-scoped HTTP rate limits.
#[derive(Clone)]
pub struct RateLimitLayerState {
    limiter: RateLimiter,
    config: RateLimitConfig,
    classifier: RouteClassifier,
}

#[cfg(feature = "axum")]
impl Debug for RateLimitLayerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RateLimitLayerState")
            .field("trusted_proxy", &self.config.trusted_proxy)
            .field("max_buckets", &self.config.max_buckets)
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "axum")]
impl RateLimitLayerState {
    /// Builds Axum rate-limit middleware state from `config` and a route `classifier`.
    #[must_use]
    pub fn new(config: RateLimitConfig, classifier: RouteClassifier) -> Self {
        let limiter = RateLimiter::new(config.max_buckets, Arc::clone(&config.clock));
        Self {
            limiter,
            config,
            classifier,
        }
    }
}

#[cfg(feature = "axum")]
/// Axum middleware enforcing bounded in-process rate limits on classified routes.
pub async fn rate_limit_middleware(
    axum::extract::State(state): axum::extract::State<RateLimitLayerState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::extract::ConnectInfo;
    use axum::response::IntoResponse as _;
    use http::StatusCode;
    use http::header::{CONTENT_TYPE, HeaderValue, RETRY_AFTER};

    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let Some(matched) = (state.classifier)(&method, &path, &state.config) else {
        return next.run(request).await;
    };

    let peer_addr = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0);
    let client_ip = extract_client_ip(request.headers(), peer_addr, state.config.trusted_proxy);
    let ip_subject = format!("ip:{client_ip}");
    let subject = build_subject_key(request.headers(), client_ip, matched.actor_hint.as_deref());

    // When the route classifier did not provide an explicit server-derived actor hint,
    // always enforce the per-IP bucket first so rotating bogus Authorization/Cookie
    // headers cannot bypass per-IP rate limits or exhaust the bucket table.
    let decision = if matched.actor_hint.is_some() {
        state
            .limiter
            .check(&matched.route_group, &subject, matched.rule)
    } else {
        match state
            .limiter
            .check(&matched.route_group, &ip_subject, matched.rule)
        {
            deny @ RateLimitDecision::Deny { .. } => deny,
            RateLimitDecision::Allow { remaining } if subject == ip_subject => {
                RateLimitDecision::Allow { remaining }
            }
            RateLimitDecision::Allow { .. } => {
                state
                    .limiter
                    .check(&matched.route_group, &subject, matched.rule)
            }
        }
    };

    match decision {
        RateLimitDecision::Allow { .. } => next.run(request).await,
        RateLimitDecision::Deny { retry_after_secs } => {
            let body = format!(
                "{{\"error\":\"too many requests\",\"retry_after_secs\":{retry_after_secs}}}"
            );
            let mut resp = (StatusCode::TOO_MANY_REQUESTS, body).into_response();
            resp.headers_mut()
                .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            if let Ok(retry_val) = HeaderValue::from_str(&retry_after_secs.to_string()) {
                resp.headers_mut().insert(RETRY_AFTER, retry_val);
            }
            resp
        }
    }
}
