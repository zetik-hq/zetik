//! Signed outbound Odoo webhook registration, delivery, and retry dispatcher.

// Rust guideline compliant 2026-12-08

use std::collections::BTreeSet;
use std::fmt::{Debug, Formatter};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, broadcast, oneshot};
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;
use tracing::{Level, event};
use zetik_crypto::compute_hmac_sha256;

use crate::auth::{encode_hex, generate_id};
use crate::clock::{Clock, format_unix_ms_rfc3339};
use crate::error::EdgeError;
use crate::events::EdgeEvent;
use crate::store::EdgeStore;

/// HTTP header carrying the `sha256=<hex>` HMAC-SHA256 webhook signature.
pub const WEBHOOK_SIGNATURE_HEADER: &str = "X-Zetik-Signature-256";

/// HTTP header carrying the replay-protection Unix timestamp in seconds.
pub const WEBHOOK_TIMESTAMP_HEADER: &str = "X-Zetik-Timestamp";

/// HTTP header carrying the operational event type name.
pub const WEBHOOK_EVENT_HEADER: &str = "X-Zetik-Event";

/// HTTP header carrying the unique webhook delivery identifier.
pub const WEBHOOK_DELIVERY_HEADER: &str = "X-Zetik-Delivery";

/// Default per-attempt HTTP timeout for outbound Odoo webhook deliveries (3 seconds).
///
/// Short enough that unreachable callbacks never tie up worker slots for long,
/// while allowing LAN or WAN Odoo endpoints to commit Chatter writes.
pub const DEFAULT_WEBHOOK_TIMEOUT: Duration = Duration::from_secs(3);

/// Default maximum delivery attempts per webhook event (initial try + 2 retries).
pub const DEFAULT_WEBHOOK_MAX_ATTEMPTS: u32 = 3;

/// Default base backoff duration between failed webhook delivery attempts.
pub const DEFAULT_WEBHOOK_RETRY_BACKOFF: Duration = Duration::from_millis(150);

/// Maximum concurrent in-flight outbound webhook HTTP deliveries.
///
/// Bounds memory and socket usage during bursty fault storms.
const MAX_CONCURRENT_DELIVERIES: usize = 32;

/// Maximum response bytes read from a webhook receiver to inspect the HTTP status line.
const MAX_WEBHOOK_RESPONSE_READ: usize = 1024;

/// Canonical operational event types dispatched to registered Odoo webhooks.
pub const WEBHOOK_SUBSCRIBED_EVENTS: &[&str] = &[
    "printer_faulted",
    "failover_triggered",
    "wear_alert",
    "job_completed",
];

/// Request body for `PUT /api/v1/webhooks/odoo`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpsertOdooWebhookRequest {
    /// HTTP or HTTPS callback URL on the Odoo instance.
    pub callback_url: String,
    /// Optional primary browser origin allowed for CORS and Private Network Access.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_origin: Option<String>,
    /// Optional list of additional browser origins allowed for CORS and PNA.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_origins: Option<Vec<String>>,
    /// Whether outbound webhook delivery is enabled (defaults to `true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Optional HMAC-SHA256 signing secret override when not using a paired connector key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_secret: Option<String>,
}

impl Debug for UpsertOdooWebhookRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpsertOdooWebhookRequest")
            .field("callback_url", &self.callback_url)
            .field("allowed_origin", &self.allowed_origin)
            .field("allowed_origins", &self.allowed_origins)
            .field("enabled", &self.enabled)
            .field(
                "webhook_secret",
                &self.webhook_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Public response returned by `PUT /api/v1/webhooks/odoo` and `GET /api/v1/webhooks/odoo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OdooWebhookConfigResponse {
    /// Persistent webhook registration identifier.
    pub id: String,
    /// Registered HTTP/HTTPS callback URL on Odoo.
    pub callback_url: String,
    /// Normalized browser origins authorized for CORS and Private Network Access.
    pub allowed_origins: Vec<String>,
    /// Whether outbound deliveries are currently active.
    pub enabled: bool,
    /// Event types subscribed by this webhook registration.
    pub events: Vec<String>,
    /// UTC RFC 3339 timestamp of the last update.
    pub updated_at: String,
}

/// JSON body sent in every signed outbound Odoo webhook HTTP POST.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OdooWebhookPayload {
    /// Unique delivery identifier (`wh_...`).
    pub event_id: String,
    /// Canonical event type (`printer_faulted`, `failover_triggered`, `wear_alert`, `job_completed`).
    pub event_type: String,
    /// Stable edge node identifier emitting the event.
    pub node_id: String,
    /// UTC RFC 3339 timestamp when the event was packaged.
    pub timestamp_utc: String,
    /// Replay-protection Unix timestamp in seconds matching `X-Zetik-Timestamp`.
    pub timestamp_unix: i64,
    /// Structured [`EdgeEvent`] payload.
    pub data: EdgeEvent,
}

/// Internal persisted Odoo webhook record including its redacted HMAC signing secret.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct OdooWebhookRecord {
    pub(crate) id: String,
    pub(crate) callback_url: String,
    pub(crate) allowed_origins: Vec<String>,
    pub(crate) webhook_secret: String,
    pub(crate) enabled: bool,
    pub(crate) updated_at: String,
}

impl Debug for OdooWebhookRecord {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OdooWebhookRecord")
            .field("id", &self.id)
            .field("callback_url", &self.callback_url)
            .field("allowed_origins", &self.allowed_origins)
            .field("webhook_secret", &"[REDACTED]")
            .field("enabled", &self.enabled)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

impl OdooWebhookRecord {
    /// Converts this internal record into a secret-free API response.
    #[must_use]
    pub(crate) fn to_response(&self) -> OdooWebhookConfigResponse {
        OdooWebhookConfigResponse {
            id: self.id.clone(),
            callback_url: self.callback_url.clone(),
            allowed_origins: self.allowed_origins.clone(),
            enabled: self.enabled,
            events: WEBHOOK_SUBSCRIBED_EVENTS
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            updated_at: self.updated_at.clone(),
        }
    }
}

/// Parsed HTTP target extracted from a validated webhook callback URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedHttpTarget {
    pub(crate) is_https: bool,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) host_header: String,
    pub(crate) path_and_query: String,
}

/// Validates and parses an HTTP or HTTPS webhook `callback_url`.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if the URL scheme, host, port, or characters are invalid.
pub(crate) fn parse_callback_url(raw: &str) -> Result<ParsedHttpTarget, EdgeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err(EdgeError::BadRequest(
            "callback_url must be a valid URL without control or whitespace characters".to_owned(),
        ));
    }

    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else {
        return Err(EdgeError::BadRequest(
            "callback_url must start with `http://` or `https://`".to_owned(),
        ));
    };

    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_owned()),
        None => (rest, "/".to_owned()),
    };

    if authority.is_empty() || authority.contains('@') {
        return Err(EdgeError::BadRequest(
            "callback_url must contain a valid host without embedded credentials".to_owned(),
        ));
    }

    let default_port: u16 = if is_https { 443 } else { 80 };
    let (host, port) = parse_host_port(authority, default_port)?;

    let host_header = if port == default_port {
        host.clone()
    } else {
        format!("{host}:{port}")
    };

    Ok(ParsedHttpTarget {
        is_https,
        host,
        port,
        host_header,
        path_and_query,
    })
}

fn parse_host_port(authority: &str, default_port: u16) -> Result<(String, u16), EdgeError> {
    if let Some(bracket_rest) = authority.strip_prefix('[') {
        let Some(end_bracket) = bracket_rest.find(']') else {
            return Err(EdgeError::BadRequest(
                "unterminated IPv6 bracket in URL host".to_owned(),
            ));
        };
        let host = format!("[{}]", &bracket_rest[..end_bracket]);
        let after = &bracket_rest[end_bracket + 1..];
        if after.is_empty() {
            return Ok((host, default_port));
        }
        let port_str = after.strip_prefix(':').ok_or_else(|| {
            EdgeError::BadRequest("invalid port syntax after IPv6 host".to_owned())
        })?;
        let port = port_str
            .parse::<u16>()
            .map_err(|_| EdgeError::BadRequest(format!("invalid URL port `{port_str}`")))?;
        if port == 0 {
            return Err(EdgeError::BadRequest(
                "URL port must be non-zero".to_owned(),
            ));
        }
        return Ok((host, port));
    }

    if let Some((h, p)) = authority.rsplit_once(':') {
        if h.is_empty() {
            return Err(EdgeError::BadRequest(
                "URL host must not be empty".to_owned(),
            ));
        }
        let port = p
            .parse::<u16>()
            .map_err(|_| EdgeError::BadRequest(format!("invalid URL port `{p}`")))?;
        if port == 0 {
            return Err(EdgeError::BadRequest(
                "URL port must be non-zero".to_owned(),
            ));
        }
        Ok((h.to_owned(), port))
    } else {
        Ok((authority.to_owned(), default_port))
    }
}

/// Validates and normalizes an HTTP/HTTPS browser origin for CORS and PNA allowlisting.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if the origin is wildcard `*`, contains a path or
/// whitespace, or does not use `http://` or `https://`.
pub(crate) fn normalize_origin(raw: &str) -> Result<String, EdgeError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "*" || trimmed.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err(EdgeError::BadRequest(
            "allowed_origin must be an explicit `http://` or `https://` origin (wildcards are forbidden)"
                .to_owned(),
        ));
    }

    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("http://") {
        ("http", r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        ("https", r)
    } else {
        return Err(EdgeError::BadRequest(format!(
            "allowed_origin `{trimmed}` must start with `http://` or `https://`"
        )));
    };

    if rest.is_empty() || rest.contains('/') || rest.contains('?') || rest.contains('#') {
        return Err(EdgeError::BadRequest(format!(
            "allowed_origin `{trimmed}` must not include a path, query, or fragment"
        )));
    }
    let default_port: u16 = if scheme == "https" { 443 } else { 80 };
    let _ = parse_host_port(rest, default_port)?;
    Ok(format!("{scheme}://{}", rest.to_ascii_lowercase()))
}

/// Collects and deduplicates normalized allowed origins from a webhook upsert request.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if any supplied origin is invalid.
pub(crate) fn collect_normalized_origins(
    req: &UpsertOdooWebhookRequest,
) -> Result<Vec<String>, EdgeError> {
    let mut set = BTreeSet::new();
    if let Some(primary) = req.allowed_origin.as_deref()
        && !primary.trim().is_empty()
    {
        set.insert(normalize_origin(primary)?);
    }
    if let Some(list) = req.allowed_origins.as_ref() {
        for item in list {
            if !item.trim().is_empty() {
                set.insert(normalize_origin(item)?);
            }
        }
    }
    Ok(set.into_iter().collect())
}

/// Computes the `X-Zetik-Signature-256` header value (`sha256=<64hex>`) for a webhook POST.
///
/// Signs `"{timestamp_unix}.{raw_body}"` with HMAC-SHA256 via `zetik-crypto` so both the
/// replay-protection timestamp and the exact JSON body are authenticated together.
#[must_use]
pub fn sign_webhook_payload(secret: &str, timestamp_unix: i64, body: &[u8]) -> String {
    let prefix = format!("{timestamp_unix}.");
    let mut signing_input = Vec::with_capacity(prefix.len() + body.len());
    signing_input.extend_from_slice(prefix.as_bytes());
    signing_input.extend_from_slice(body);
    let mac = compute_hmac_sha256(secret.as_bytes(), &signing_input);
    format!("sha256={}", encode_hex(&mac))
}

/// Returns `true` when `event` is one of the operational events forwarded to Odoo webhooks.
#[must_use]
pub(crate) const fn is_webhook_event(event: &EdgeEvent) -> bool {
    matches!(
        event,
        EdgeEvent::PrinterFaulted { .. }
            | EdgeEvent::FailoverTriggered { .. }
            | EdgeEvent::WearAlert { .. }
            | EdgeEvent::JobCompleted { .. }
    )
}

/// Runtime parameters controlling outbound Odoo webhook delivery timeouts and retries.
#[derive(Debug, Clone)]
pub(crate) struct WebhookDeliveryConfig {
    pub(crate) timeout: Duration,
    pub(crate) max_attempts: u32,
    pub(crate) retry_backoff: Duration,
    pub(crate) tls_root_certs_der: Vec<Vec<u8>>,
}

/// Handle to the background outbound Odoo webhook dispatcher task.
#[derive(Debug)]
pub(crate) struct WebhookDispatcherHandle {
    shutdown_tx: Option<oneshot::Sender<()>>,
    join_handle: JoinHandle<()>,
}

impl WebhookDispatcherHandle {
    /// Signals the background webhook dispatcher to stop and awaits its exit.
    pub(crate) async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join_handle.await;
    }
}

/// Spawns the non-blocking background webhook dispatcher subscribed to `events_rx`.
pub(crate) fn spawn_webhook_dispatcher(
    store: EdgeStore,
    clock: Arc<dyn Clock>,
    node_id: String,
    mut events_rx: broadcast::Receiver<EdgeEvent>,
    config: &WebhookDeliveryConfig,
) -> WebhookDispatcherHandle {
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_DELIVERIES));
    let tls_config = Arc::new(build_webhook_tls_config(&config.tls_root_certs_der));
    let timeout = config.timeout;
    let max_attempts = config.max_attempts;
    let retry_backoff = config.retry_backoff;

    let join_handle = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut shutdown_rx => break,
                recv = events_rx.recv() => {
                    match recv {
                        Ok(edge_event) => {
                            if !is_webhook_event(&edge_event) {
                                continue;
                            }
                            let targets = match store.list_enabled_odoo_webhooks() {
                                Ok(list) if !list.is_empty() => list,
                                Ok(_) => continue,
                                Err(err) => {
                                    event!(
                                        Level::WARN,
                                        error = %err,
                                        "failed to load Odoo webhook targets"
                                    );
                                    continue;
                                }
                            };

                            let now_ms = clock.now_unix_ms();
                            let timestamp_unix = now_ms / 1_000;
                            let timestamp_utc = format_unix_ms_rfc3339(now_ms);
                            let event_type = edge_event.event_name().to_owned();
                            let event_id = generate_id("wh").unwrap_or_else(|_| {
                                format!("wh_{now_ms}")
                            });

                            let payload = OdooWebhookPayload {
                                event_id: event_id.clone(),
                                event_type: event_type.clone(),
                                node_id: node_id.clone(),
                                timestamp_utc,
                                timestamp_unix,
                                data: edge_event,
                            };

                            let body = match serde_json::to_vec(&payload) {
                                Ok(bytes) => Arc::new(bytes),
                                Err(err) => {
                                    event!(
                                        Level::WARN,
                                        error = %err,
                                        "failed to serialize Odoo webhook payload"
                                    );
                                    continue;
                                }
                            };

                            for target in targets {
                                let sem = Arc::clone(&semaphore);
                                let body_ref = Arc::clone(&body);
                                let ev_id = event_id.clone();
                                let ev_type = event_type.clone();
                                let tls_cfg = Arc::clone(&tls_config);
                                tokio::spawn(async move {
                                    let Ok(_permit) = sem.acquire_owned().await else {
                                        return;
                                    };
                                    deliver_with_retries(
                                        &target,
                                        &ev_id,
                                        &ev_type,
                                        timestamp_unix,
                                        &body_ref,
                                        timeout,
                                        max_attempts,
                                        retry_backoff,
                                        &tls_cfg,
                                    )
                                    .await;
                                });
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(skipped)) => {
                            event!(
                                Level::WARN,
                                skipped,
                                "Odoo webhook dispatcher lagged behind EdgeEvent broadcast"
                            );
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    WebhookDispatcherHandle {
        shutdown_tx: Some(shutdown_tx),
        join_handle,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal webhook delivery helper passes decomposed retry settings and shared TLS config"
)]
async fn deliver_with_retries(
    target: &OdooWebhookRecord,
    event_id: &str,
    event_type: &str,
    timestamp_unix: i64,
    body: &[u8],
    timeout: Duration,
    max_attempts: u32,
    retry_backoff: Duration,
    tls_config: &Result<Arc<ClientConfig>, String>,
) {
    let parsed = match parse_callback_url(&target.callback_url) {
        Ok(t) => t,
        Err(err) => {
            event!(
                Level::WARN,
                webhook_id = %target.id,
                error = %err,
                "skipping invalid Odoo webhook callback_url"
            );
            return;
        }
    };

    let signature = sign_webhook_payload(&target.webhook_secret, timestamp_unix, body);
    let max_attempts = max_attempts.max(1);

    for attempt in 1..=max_attempts {
        let outcome = tokio::time::timeout(
            timeout,
            send_webhook_http_post(
                &parsed,
                event_id,
                event_type,
                timestamp_unix,
                &signature,
                body,
                tls_config,
            ),
        )
        .await;

        match outcome {
            Ok(Ok(status)) if (200..300).contains(&status) => {
                event!(
                    Level::DEBUG,
                    webhook_id = %target.id,
                    event_type,
                    status,
                    attempt,
                    "delivered signed Odoo webhook"
                );
                return;
            }
            Ok(Ok(status)) => {
                event!(
                    Level::WARN,
                    webhook_id = %target.id,
                    event_type,
                    status,
                    attempt,
                    max_attempts,
                    "Odoo webhook endpoint returned non-2xx status"
                );
            }
            Ok(Err(err)) => {
                event!(
                    Level::WARN,
                    webhook_id = %target.id,
                    event_type,
                    error = %err,
                    attempt,
                    max_attempts,
                    "Odoo webhook HTTP delivery failed"
                );
            }
            Err(_) => {
                event!(
                    Level::WARN,
                    webhook_id = %target.id,
                    event_type,
                    attempt,
                    max_attempts,
                    "Odoo webhook HTTP delivery timed out"
                );
            }
        }

        if attempt < max_attempts {
            let multiplier = u32::from(1_u8 << (attempt - 1).min(4));
            tokio::time::sleep(retry_backoff.saturating_mul(multiplier)).await;
        }
    }
}

/// Standard system CA bundle locations checked when no explicit DER root certs are supplied.
const SYSTEM_CA_BUNDLE_PATHS: &[&str] = &[
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/ca-bundle.pem",
    "/etc/ssl/cert.pem",
];

fn build_webhook_tls_config(extra_roots_der: &[Vec<u8>]) -> Result<Arc<ClientConfig>, String> {
    let mut root_certs = RootCertStore::empty();
    for der in extra_roots_der {
        root_certs
            .add(CertificateDer::from(der.clone()))
            .map_err(|err| format!("invalid webhook root certificate DER: {err}"))?;
    }

    if root_certs.is_empty() {
        load_system_pem_roots(&mut root_certs);
    }

    let provider = Arc::new(rustls_pure::provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|err| format!("webhook TLS 1.3 setup failed: {err}"))?
        .with_root_certificates(root_certs)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

fn load_system_pem_roots(store: &mut RootCertStore) {
    if let Ok(env_path) = std::env::var("SSL_CERT_FILE")
        && load_pem_file_into_store(Path::new(&env_path), store)
    {
        return;
    }
    for candidate in SYSTEM_CA_BUNDLE_PATHS {
        if load_pem_file_into_store(Path::new(candidate), store) {
            return;
        }
    }
}

fn load_pem_file_into_store(path: &Path, store: &mut RootCertStore) -> bool {
    let Ok(pem) = std::fs::read_to_string(path) else {
        return false;
    };
    let mut added = 0_usize;
    let mut in_cert = false;
    let mut b64_buf = String::new();
    for line in pem.lines() {
        let trimmed = line.trim();
        if trimmed == "-----BEGIN CERTIFICATE-----" {
            in_cert = true;
            b64_buf.clear();
        } else if trimmed == "-----END CERTIFICATE-----" {
            if in_cert
                && let Some(der) = decode_standard_base64(&b64_buf)
                && store.add(CertificateDer::from(der)).is_ok()
            {
                added = added.saturating_add(1);
            }
            in_cert = false;
            b64_buf.clear();
        } else if in_cert {
            b64_buf.push_str(trimmed);
        }
    }
    added > 0
}

fn decode_standard_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() / 4) * 3);
    let mut vals = [0_u8; 4];
    let mut count = 0_usize;
    let mut pad = 0_usize;

    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            vals[count] = 0;
            count += 1;
            pad += 1;
        } else {
            let v = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            };
            vals[count] = v;
            count += 1;
        }
        if count == 4 {
            out.push((vals[0] << 2) | (vals[1] >> 4));
            if pad < 2 {
                out.push((vals[1] << 4) | (vals[2] >> 2));
            }
            if pad < 1 {
                out.push((vals[2] << 6) | vals[3]);
            }
            count = 0;
            pad = 0;
        }
    }
    if count != 0 {
        return None;
    }
    Some(out)
}

async fn send_webhook_http_post(
    target: &ParsedHttpTarget,
    event_id: &str,
    event_type: &str,
    timestamp_unix: i64,
    signature: &str,
    body: &[u8],
    tls_config: &Result<Arc<ClientConfig>, String>,
) -> Result<u16, String> {
    let connect_host = target
        .host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(&target.host);

    let mut req = format!(
        "POST {} HTTP/1.1\r\n\
         Host: {}\r\n\
         User-Agent: zetik-edge/0.1\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         {WEBHOOK_TIMESTAMP_HEADER}: {timestamp_unix}\r\n\
         {WEBHOOK_EVENT_HEADER}: {event_type}\r\n\
         {WEBHOOK_DELIVERY_HEADER}: {event_id}\r\n\
         {WEBHOOK_SIGNATURE_HEADER}: {signature}\r\n\r\n",
        target.path_and_query,
        target.host_header,
        body.len(),
    )
    .into_bytes();
    req.extend_from_slice(body);

    let tcp = TcpStream::connect((connect_host, target.port))
        .await
        .map_err(|err| format!("TCP connect failed: {err}"))?;

    if target.is_https {
        let client_cfg = tls_config.as_ref().map(Arc::clone).map_err(Clone::clone)?;
        let server_name = ServerName::try_from(connect_host.to_owned())
            .map_err(|err| format!("invalid HTTPS webhook TLS SNI `{connect_host}`: {err}"))?;
        let connector = TlsConnector::from(client_cfg);
        let mut tls_stream = connector
            .connect(server_name, tcp)
            .await
            .map_err(|err| format!("TLS 1.3 webhook handshake failed: {err}"))?;
        send_http_request_over_stream(&mut tls_stream, &req).await
    } else {
        let mut stream = tcp;
        send_http_request_over_stream(&mut stream, &req).await
    }
}

async fn send_http_request_over_stream<S>(stream: &mut S, req: &[u8]) -> Result<u16, String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    stream
        .write_all(req)
        .await
        .map_err(|err| format!("HTTP write failed: {err}"))?;
    stream
        .flush()
        .await
        .map_err(|err| format!("HTTP flush failed: {err}"))?;

    let mut buf = [0_u8; MAX_WEBHOOK_RESPONSE_READ];
    let n = stream
        .read(&mut buf)
        .await
        .map_err(|err| format!("HTTP read failed: {err}"))?;
    let head = String::from_utf8_lossy(&buf[..n]);
    let status_line = head
        .lines()
        .next()
        .ok_or_else(|| "empty HTTP response from webhook receiver".to_owned())?;
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed HTTP status line `{status_line}`"))?;
    Ok(status_code)
}
