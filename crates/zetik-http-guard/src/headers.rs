//! Strict HTTP security response headers compatible with embedded SPAs and WebAssembly.

// Rust guideline compliant 2026-10-09

use http::header::{
    CONTENT_SECURITY_POLICY, HeaderMap, HeaderValue, REFERRER_POLICY, STRICT_TRANSPORT_SECURITY,
    X_CONTENT_TYPE_OPTIONS, X_FRAME_OPTIONS,
};

/// Wasm-compatible `Content-Security-Policy` allowing embedded SPAs and `zetik-wasm` bundles.
pub const WASM_COMPATIBLE_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self' blob:; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'";

/// `Strict-Transport-Security` directive attached when TLS or a trusted reverse proxy is active.
pub const HSTS_HEADER_VALUE: &str = "max-age=63072000; includeSubDomains";

/// Configuration controlling which HTTP security headers are attached to responses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityHeadersConfig {
    /// Whether `Strict-Transport-Security` should be sent (true under native TLS or trusted proxy).
    pub enable_hsts: bool,
    /// `Content-Security-Policy` value attached to every response.
    pub content_security_policy: String,
}

impl SecurityHeadersConfig {
    /// Builds the standard Zetik security header policy for a server listener.
    #[must_use]
    pub fn for_transport(native_tls: bool, trusted_proxy: bool) -> Self {
        Self {
            enable_hsts: native_tls || trusted_proxy,
            content_security_policy: WASM_COMPATIBLE_CSP.to_owned(),
        }
    }
}

impl Default for SecurityHeadersConfig {
    fn default() -> Self {
        Self::for_transport(false, false)
    }
}

/// Inserts standard Zetik security headers into `headers` without overriding existing values.
pub fn apply_security_headers(headers: &mut HeaderMap, config: &SecurityHeadersConfig) {
    headers
        .entry(X_CONTENT_TYPE_OPTIONS)
        .or_insert_with(|| HeaderValue::from_static("nosniff"));
    headers
        .entry(X_FRAME_OPTIONS)
        .or_insert_with(|| HeaderValue::from_static("DENY"));
    headers
        .entry(REFERRER_POLICY)
        .or_insert_with(|| HeaderValue::from_static("no-referrer"));
    if let Ok(csp) = HeaderValue::from_str(&config.content_security_policy) {
        headers.entry(CONTENT_SECURITY_POLICY).or_insert(csp);
    }
    if config.enable_hsts {
        headers
            .entry(STRICT_TRANSPORT_SECURITY)
            .or_insert_with(|| HeaderValue::from_static(HSTS_HEADER_VALUE));
    }
}

#[cfg(feature = "axum")]
/// Axum middleware attaching Zetik HTTP security headers to every response.
pub async fn security_headers_middleware(
    axum::extract::State(config): axum::extract::State<SecurityHeadersConfig>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut response = next.run(request).await;
    apply_security_headers(response.headers_mut(), &config);
    response
}
