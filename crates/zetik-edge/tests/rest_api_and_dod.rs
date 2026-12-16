//! Loopback HTTP/SSE integration tests and EPIC 1.6 500-label `DoD` acceptance test.

#![expect(clippy::expect_used, reason = "integration tests assert via expect")]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end loopback integration scenarios"
)]

// Rust guideline compliant 2026-12-08

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    AdminSessionRecord, AdminUserRecord, ApiKeyCache, ApiKeyRecord, ApiKeyScope, AuthPrincipal,
    CachedApiKey, CreatePrinterEndpointInput, CreatePrinterPoolInput, CreateTemplateCommitInput,
    CreateTemplateInput, EdgeEvent, EdgeServer, EdgeServerConfig, EdgeServerHandle, EdgeStore,
    EdgeStoreConfig, IdempotencyReservation, IssuedAdminSession, IssuedApiKey, LedgerEntryView,
    LedgerVerifyResponse, ManualClock, OdometerEvent, PoolOverview, PoolStateEvent, PrintJobRecord,
    PrintJobResponse, PrinterEndpointRecord, PrinterPoolRecord, ReservePrintJobInput,
    TemplateCommitRecord, TemplateRecord,
};
use zetik_spool::{FaultKind, VirtualPrinter, VirtualPrinterConfig};

fn assert_send_sync<T: Send + Sync>() {}

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

fn test_signing_key(seed_byte: u8) -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[seed_byte; 64])
        .expect("derive test signing key")
}

struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|err| panic!("invalid JSON body `{}`: {err}", self.body))
    }
}

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&Value>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr).await.expect("connect loopback");
    let body_bytes = body.map_or_else(Vec::new, |v| {
        serde_json::to_vec(v).expect("serialize request body")
    });

    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in extra_headers {
        req.push_str(k);
        req.push_str(": ");
        req.push_str(v);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");

    stream
        .write_all(req.as_bytes())
        .await
        .expect("write HTTP headers");
    if !body_bytes.is_empty() {
        stream
            .write_all(&body_bytes)
            .await
            .expect("write HTTP body");
    }
    stream.flush().await.expect("flush request");

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .expect("read HTTP response");

    let raw_str = String::from_utf8_lossy(&raw);
    let (head, body_part) = raw_str
        .split_once("\r\n\r\n")
        .expect("HTTP response header/body split");
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("HTTP status line");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("HTTP status code")
        .parse()
        .expect("numeric status code");

    let mut headers = Vec::new();
    let mut is_chunked = false;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_owned();
            let val = v.trim().to_owned();
            if key.eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
            headers.push((key, val));
        }
    }

    let decoded_body = if is_chunked {
        decode_chunked(body_part)
    } else {
        body_part.to_owned()
    };

    HttpResponse {
        status,
        headers,
        body: decoded_body,
    }
}

fn decode_chunked(mut input: &str) -> String {
    let mut out = String::new();
    while let Some((len_hex, rest)) = input.split_once("\r\n") {
        let chunk_len = usize::from_str_radix(len_hex.trim(), 16).unwrap_or(0);
        if chunk_len == 0 {
            break;
        }
        if rest.len() < chunk_len {
            out.push_str(rest);
            break;
        }
        out.push_str(&rest[..chunk_len]);
        input = rest[chunk_len..].strip_prefix("\r\n").unwrap_or("");
    }
    out
}

async fn spawn_test_daemon(seed: u8) -> (TempDir, EdgeStore, EdgeServerHandle) {
    let dir = TempDir::new().expect("create temp dir");
    let db_path = dir.path().join("edge.db");
    let clock = Arc::new(ManualClock::new(1_733_640_000_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(seed),
        clock.clone(),
    )
    .expect("open EdgeStore");
    let server = EdgeServer::new(store.clone(), clock, EdgeServerConfig::default())
        .expect("create EdgeServer");
    let handle = server
        .spawn(loopback_ephemeral())
        .await
        .expect("spawn loopback EdgeServer");
    (dir, store, handle)
}

async fn bootstrap_and_login(addr: SocketAddr) -> String {
    let boot = http_request(
        addr,
        "POST",
        "/api/v1/auth/bootstrap",
        &[],
        Some(&json!({ "username": "plant-admin", "password": "strong-password-42" })),
    )
    .await;
    assert_eq!(boot.status, 201, "bootstrap body: {}", boot.body);

    let login = http_request(
        addr,
        "POST",
        "/api/v1/auth/login",
        &[],
        Some(&json!({ "username": "plant-admin", "password": "strong-password-42" })),
    )
    .await;
    assert_eq!(login.status, 200, "login body: {}", login.body);
    let set_cookie = login
        .header("set-cookie")
        .expect("Set-Cookie header on admin login");
    assert!(set_cookie.contains("HttpOnly"), "cookie must be HttpOnly");
    assert!(
        set_cookie.contains("SameSite=Strict"),
        "cookie must be SameSite=Strict"
    );
    set_cookie
        .split(';')
        .next()
        .expect("cookie pair")
        .to_owned()
}

async fn create_scoped_key(
    addr: SocketAddr,
    cookie: &str,
    name: &str,
    scope: &str,
) -> (String, String) {
    let resp = http_request(
        addr,
        "POST",
        "/api/v1/auth/keys",
        &[("Cookie", cookie)],
        Some(&json!({ "name": name, "scope": scope })),
    )
    .await;
    assert_eq!(resp.status, 201, "create key body: {}", resp.body);
    let body = resp.json();
    let api_key = body["api_key"].as_str().expect("api_key").to_owned();
    let id = body["record"]["id"].as_str().expect("key id").to_owned();
    assert!(api_key.starts_with("ztk_"), "key must have ztk_ prefix");
    (id, api_key)
}

#[test]
fn new_public_types_are_send_and_sync() {
    assert_send_sync::<EdgeServer>();
    assert_send_sync::<EdgeServerConfig>();
    assert_send_sync::<EdgeServerHandle>();
    assert_send_sync::<ApiKeyScope>();
    assert_send_sync::<AuthPrincipal>();
    assert_send_sync::<ApiKeyCache>();
    assert_send_sync::<CachedApiKey>();
    assert_send_sync::<EdgeEvent>();
    assert_send_sync::<PoolStateEvent>();
    assert_send_sync::<OdometerEvent>();
    assert_send_sync::<PoolOverview>();
    assert_send_sync::<PrintJobResponse>();
    assert_send_sync::<LedgerVerifyResponse>();
    assert_send_sync::<LedgerEntryView>();
    assert_send_sync::<AdminUserRecord>();
    assert_send_sync::<AdminSessionRecord>();
    assert_send_sync::<IssuedAdminSession>();
    assert_send_sync::<ApiKeyRecord>();
    assert_send_sync::<IssuedApiKey>();
    assert_send_sync::<CreatePrinterPoolInput>();
    assert_send_sync::<PrinterPoolRecord>();
    assert_send_sync::<CreatePrinterEndpointInput>();
    assert_send_sync::<PrinterEndpointRecord>();
    assert_send_sync::<CreateTemplateInput>();
    assert_send_sync::<TemplateRecord>();
    assert_send_sync::<CreateTemplateCommitInput>();
    assert_send_sync::<TemplateCommitRecord>();
    assert_send_sync::<ReservePrintJobInput>();
    assert_send_sync::<PrintJobRecord>();
    assert_send_sync::<IdempotencyReservation>();
}

#[tokio::test]
async fn scoped_api_keys_and_admin_session_cookies_enforce_least_privilege_and_revocation() {
    let (_dir, _store, handle) = spawn_test_daemon(0x31).await;
    let addr = handle.local_addr();

    // Health endpoint is public.
    let health = http_request(addr, "GET", "/healthz", &[], None).await;
    assert_eq!(health.status, 200);

    // Protected endpoints reject unauthenticated calls.
    let unauth = http_request(addr, "GET", "/api/v1/pools", &[], None).await;
    assert_eq!(unauth.status, 401);

    // Bootstrap admin and verify double bootstrap returns 409 Conflict.
    let cookie = bootstrap_and_login(addr).await;
    let double_boot = http_request(
        addr,
        "POST",
        "/api/v1/auth/bootstrap",
        &[],
        Some(&json!({ "username": "other", "password": "strong-password-99" })),
    )
    .await;
    assert_eq!(double_boot.status, 409);

    // Invalid password returns 401.
    let bad_login = http_request(
        addr,
        "POST",
        "/api/v1/auth/login",
        &[],
        Some(&json!({ "username": "plant-admin", "password": "wrong-password" })),
    )
    .await;
    assert_eq!(bad_login.status, 401);

    // Issue scoped API keys via admin session cookie.
    let (print_id, print_key) = create_scoped_key(addr, &cookie, "erp-odoo", "print").await;
    let (_sup_id, sup_key) = create_scoped_key(addr, &cookie, "dock-dashboard", "supervise").await;
    let (adm_id, adm_key) = create_scoped_key(addr, &cookie, "ci-ops", "admin").await;

    let print_auth = format!("Bearer {print_key}");
    let sup_auth = format!("Bearer {sup_key}");
    let adm_auth = format!("Bearer {adm_key}");

    // `print` scope cannot supervise, verify ledger, or administer.
    assert_eq!(
        http_request(
            addr,
            "GET",
            "/api/v1/pools",
            &[("Authorization", &print_auth)],
            None
        )
        .await
        .status,
        403
    );
    assert_eq!(
        http_request(
            addr,
            "GET",
            "/api/v1/ledger/verify",
            &[("Authorization", &print_auth)],
            None
        )
        .await
        .status,
        403
    );
    assert_eq!(
        http_request(
            addr,
            "GET",
            "/api/v1/events",
            &[("Authorization", &print_auth)],
            None
        )
        .await
        .status,
        403
    );
    assert_eq!(
        http_request(
            addr,
            "GET",
            "/api/v1/auth/keys",
            &[("Authorization", &print_auth)],
            None
        )
        .await
        .status,
        403
    );
    // `print` scope IS authorized for print endpoint (returns 404 for nonexistent pool).
    assert_eq!(
        http_request(
            addr,
            "POST",
            "/api/v1/print",
            &[
                ("Authorization", &print_auth),
                ("Idempotency-Key", "scope-check-1"),
            ],
            Some(&json!({ "pool_id": "nonexistent" })),
        )
        .await
        .status,
        404
    );

    // `supervise` scope can read pools & verify ledger, but cannot print or mutate.
    assert_eq!(
        http_request(
            addr,
            "GET",
            "/api/v1/pools",
            &[("Authorization", &sup_auth)],
            None
        )
        .await
        .status,
        200
    );
    assert_eq!(
        http_request(
            addr,
            "GET",
            "/api/v1/ledger/verify",
            &[("Authorization", &sup_auth)],
            None
        )
        .await
        .status,
        200
    );
    assert_eq!(
        http_request(
            addr,
            "POST",
            "/api/v1/print",
            &[
                ("Authorization", &sup_auth),
                ("Idempotency-Key", "scope-check-2"),
            ],
            Some(&json!({ "pool_id": "nonexistent" })),
        )
        .await
        .status,
        403
    );
    assert_eq!(
        http_request(
            addr,
            "POST",
            "/api/v1/pools",
            &[("Authorization", &sup_auth)],
            Some(&json!({ "name": "DOCK-X" })),
        )
        .await
        .status,
        403
    );

    // `admin` key can list keys (warming the in-memory verification cache).
    let keys_resp = http_request(
        addr,
        "GET",
        "/api/v1/auth/keys",
        &[("Authorization", &adm_auth)],
        None,
    )
    .await;
    assert_eq!(keys_resp.status, 200);
    assert_eq!(keys_resp.json().as_array().expect("keys array").len(), 3);

    // Rotate the `print` key: old key must be immediately rejected (cache evicted), new key works.
    let rot_resp = http_request(
        addr,
        "POST",
        &format!("/api/v1/auth/keys/{print_id}/rotate"),
        &[("Authorization", &adm_auth)],
        Some(&json!({})),
    )
    .await;
    assert_eq!(rot_resp.status, 200, "rotate body: {}", rot_resp.body);
    let new_print_key = rot_resp.json()["api_key"]
        .as_str()
        .expect("rotated key")
        .to_owned();
    let new_print_auth = format!("Bearer {new_print_key}");

    assert_eq!(
        http_request(
            addr,
            "POST",
            "/api/v1/print",
            &[
                ("Authorization", &print_auth),
                ("Idempotency-Key", "after-rotate-old"),
            ],
            Some(&json!({ "pool_id": "nonexistent" })),
        )
        .await
        .status,
        401
    );
    assert_eq!(
        http_request(
            addr,
            "POST",
            "/api/v1/print",
            &[
                ("Authorization", &new_print_auth),
                ("Idempotency-Key", "after-rotate-new"),
            ],
            Some(&json!({ "pool_id": "nonexistent" })),
        )
        .await
        .status,
        404
    );

    // Revoke the `admin` key via session cookie: cached key immediately rejected.
    let del_resp = http_request(
        addr,
        "DELETE",
        &format!("/api/v1/auth/keys/{adm_id}"),
        &[("Cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(del_resp.status, 200);
    assert_eq!(
        http_request(
            addr,
            "GET",
            "/api/v1/auth/keys",
            &[("Authorization", &adm_auth)],
            None
        )
        .await
        .status,
        401
    );

    // Logout revokes the admin session cookie.
    let logout = http_request(
        addr,
        "POST",
        "/api/v1/auth/logout",
        &[("Cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(logout.status, 200);
    assert_eq!(
        http_request(
            addr,
            "GET",
            "/api/v1/auth/keys",
            &[("Cookie", &cookie)],
            None
        )
        .await
        .status,
        401
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn print_endpoints_enforce_idempotency_key_header_and_json_fallback() {
    let (_dir, _store, handle) = spawn_test_daemon(0x42).await;
    let addr = handle.local_addr();
    let cookie = bootstrap_and_login(addr).await;
    let (_kid, print_key) = create_scoped_key(addr, &cookie, "wms-client", "print").await;
    let print_auth = format!("Bearer {print_key}");

    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("IDEM-PRN")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn virtual printer");

    // Create pool, printer endpoint, template, and commit.
    let pool_resp = http_request(
        addr,
        "POST",
        "/api/v1/pools",
        &[("Cookie", &cookie)],
        Some(&json!({ "id": "pool-idem", "name": "Idempotency Pool", "max_in_flight": 1 })),
    )
    .await;
    assert_eq!(pool_resp.status, 201);

    let prn_resp = http_request(
        addr,
        "POST",
        "/api/v1/pools/pool-idem/printers",
        &[("Cookie", &cookie)],
        Some(&json!({
            "id": "prn-idem",
            "name": "Idem Printer",
            "host": printer.tcp_addr().ip().to_string(),
            "port": printer.tcp_addr().port(),
            "role": "PRIMARY"
        })),
    )
    .await;
    assert_eq!(prn_resp.status, 201);

    let tpl_resp = http_request(
        addr,
        "POST",
        "/api/v1/templates",
        &[("Cookie", &cookie)],
        Some(&json!({ "id": "tpl-1", "slug": "pallet-sscc", "name": "Pallet SSCC" })),
    )
    .await;
    assert_eq!(tpl_resp.status, 201);

    let cmt_resp = http_request(
        addr,
        "POST",
        "/api/v1/templates/tpl-1/commits",
        &[("Cookie", &cookie)],
        Some(&json!({
            "id": "cmt-1",
            "ir_payload": { "version": 1, "fields": ["sscc", "lot"] },
            "commit_message": "Initial pallet template"
        })),
    )
    .await;
    assert_eq!(cmt_resp.status, 201);

    // 1. First print with Idempotency-Key HTTP header.
    let first = http_request(
        addr,
        "POST",
        "/api/v1/print",
        &[
            ("Authorization", &print_auth),
            ("Idempotency-Key", "erp-order-1001"),
        ],
        Some(&json!({
            "pool_id": "pool-idem",
            "template_commit_id": "cmt-1",
            "variables": { "sscc": "003123456789012345", "lot": "L42" }
        })),
    )
    .await;
    assert_eq!(first.status, 201, "first print: {}", first.body);
    let first_json = first.json();
    let job_id = first_json["job_id"].as_str().expect("job_id").to_owned();
    assert_eq!(first_json["deduplicated"], false);
    assert_eq!(printer.printed_count().await, 1);

    // 2. Retry with identical payload (different JSON key order) -> 200 OK, original job_id, 0 reprints.
    let retry = http_request(
        addr,
        "POST",
        "/api/v1/print",
        &[
            ("Authorization", &print_auth),
            ("Idempotency-Key", "erp-order-1001"),
        ],
        Some(&json!({
            "pool_id": "pool-idem",
            "template_commit_id": "cmt-1",
            "variables": { "lot": "L42", "sscc": "003123456789012345" }
        })),
    )
    .await;
    assert_eq!(retry.status, 200, "retry print: {}", retry.body);
    let retry_json = retry.json();
    assert_eq!(retry_json["job_id"], job_id);
    assert_eq!(retry_json["deduplicated"], true);
    assert_eq!(printer.printed_count().await, 1);

    // 3. Reuse key with modified payload -> 409 Conflict, 0 reprints.
    let conflict = http_request(
        addr,
        "POST",
        "/api/v1/print",
        &[
            ("Authorization", &print_auth),
            ("Idempotency-Key", "erp-order-1001"),
        ],
        Some(&json!({
            "pool_id": "pool-idem",
            "template_commit_id": "cmt-1",
            "variables": { "sscc": "999999999999999999", "lot": "L42" }
        })),
    )
    .await;
    assert_eq!(conflict.status, 409, "conflict print: {}", conflict.body);
    assert_eq!(printer.printed_count().await, 1);

    // 4. JSON fallback `idempotency_key` without HTTP header.
    let json_first = http_request(
        addr,
        "POST",
        "/api/v1/print",
        &[("Authorization", &print_auth)],
        Some(&json!({
            "pool_id": "pool-idem",
            "template_commit_id": "cmt-1",
            "idempotency_key": "erp-json-2002",
            "variables": { "sscc": "003987654321098765" }
        })),
    )
    .await;
    assert_eq!(json_first.status, 201);
    let json_job_id = json_first.json()["job_id"]
        .as_str()
        .expect("json job_id")
        .to_owned();
    assert_eq!(printer.printed_count().await, 2);

    let json_retry = http_request(
        addr,
        "POST",
        "/api/v1/print",
        &[("Authorization", &print_auth)],
        Some(&json!({
            "pool_id": "pool-idem",
            "template_commit_id": "cmt-1",
            "idempotency_key": "erp-json-2002",
            "variables": { "sscc": "003987654321098765" }
        })),
    )
    .await;
    assert_eq!(json_retry.status, 200);
    assert_eq!(json_retry.json()["job_id"], json_job_id);
    assert_eq!(json_retry.json()["deduplicated"], true);
    assert_eq!(printer.printed_count().await, 2);

    printer.shutdown().await;
    handle.shutdown().await;
}

#[tokio::test]
async fn sse_events_stream_broadcasts_pool_state_failover_odometer_and_wear_alerts() {
    let (_dir, _store, handle) = spawn_test_daemon(0x53).await;
    let addr = handle.local_addr();
    let cookie = bootstrap_and_login(addr).await;
    let (_pk, print_key) = create_scoped_key(addr, &cookie, "sse-printer", "print").await;
    let (_sk, sup_key) = create_scoped_key(addr, &cookie, "sse-supervisor", "supervise").await;

    let p1 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("SSE-P1")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn p1");
    let p2 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("SSE-P2")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn p2");
    p1.schedule_fault_at_label(2, FaultKind::RibbonOut).await;

    assert_eq!(
        http_request(
            addr,
            "POST",
            "/api/v1/pools",
            &[("Cookie", &cookie)],
            Some(&json!({ "id": "pool-sse", "name": "SSE Pool", "max_in_flight": 1 })),
        )
        .await
        .status,
        201
    );
    // Low head_max_um = 100_000 um (100 mm) so 5 labels of 20 mm trigger Amber & Red wear alerts.
    for (id, name, role, tcp) in [
        ("sse-p1", "SSE Primary", "PRIMARY", p1.tcp_addr()),
        ("sse-p2", "SSE Standby", "STANDBY_FAILOVER", p2.tcp_addr()),
    ] {
        assert_eq!(
            http_request(
                addr,
                "POST",
                "/api/v1/pools/pool-sse/printers",
                &[("Cookie", &cookie)],
                Some(&json!({
                    "id": id,
                    "name": name,
                    "host": tcp.ip().to_string(),
                    "port": tcp.port(),
                    "role": role,
                    "head_max_um": 100_000
                })),
            )
            .await
            .status,
            201
        );
    }

    // Open an authenticated SSE stream with the `supervise` API key.
    let mut sse_stream = TcpStream::connect(addr).await.expect("connect SSE");
    let sse_req = format!(
        "GET /api/v1/events HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {sup_key}\r\nAccept: text/event-stream\r\n\r\n"
    );
    sse_stream
        .write_all(sse_req.as_bytes())
        .await
        .expect("write SSE request");
    sse_stream.flush().await.expect("flush SSE request");

    let mut reader = BufReader::new(sse_stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .await
        .expect("read SSE status line");
    assert!(
        status_line.contains("200"),
        "expected 200 OK for SSE, got {status_line}"
    );
    // Drain HTTP response headers until blank line.
    loop {
        let mut hdr = String::new();
        reader.read_line(&mut hdr).await.expect("read SSE header");
        if hdr == "\r\n" || hdr == "\n" || hdr.is_empty() {
            break;
        }
    }

    // Spawn a batch print of 7 labels (2 on P1 before RibbonOut, 5 on P2 hitting 100 mm wear).
    let print_auth = format!("Bearer {print_key}");
    let items: Vec<Value> = (0..7)
        .map(|i| json!({ "variables": { "seq": i } }))
        .collect();
    let print_task = tokio::spawn(async move {
        http_request(
            addr,
            "POST",
            "/api/v1/print/batch",
            &[
                ("Authorization", &print_auth),
                ("Idempotency-Key", "sse-burst-1"),
            ],
            Some(&json!({
                "pool_id": "pool-sse",
                "height_um": 18_000,
                "gap_um": 2_000,
                "items": items
            })),
        )
        .await
    });

    // Collect SSE event names until we see pool_state, failover_triggered, odometer_updated, wear_alert.
    let mut seen_events = BTreeSet::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        let mut line = String::new();
        match tokio::time::timeout(Duration::from_millis(500), reader.read_line(&mut line)).await {
            Ok(Ok(n)) if n > 0 => {
                let trimmed = line.trim();
                if let Some(evt_name) = trimmed.strip_prefix("event:") {
                    seen_events.insert(evt_name.trim().to_owned());
                    if seen_events.contains("pool_state")
                        && seen_events.contains("failover_triggered")
                        && seen_events.contains("odometer_updated")
                        && seen_events.contains("wear_alert")
                    {
                        break;
                    }
                }
            }
            _ => {}
        }
    }

    let print_resp = print_task.await.expect("print task joined");
    assert_eq!(print_resp.status, 201, "print resp: {}", print_resp.body);
    assert!(
        seen_events.contains("pool_state"),
        "missing pool_state in {seen_events:?}"
    );
    assert!(
        seen_events.contains("failover_triggered"),
        "missing failover_triggered in {seen_events:?}"
    );
    assert!(
        seen_events.contains("odometer_updated"),
        "missing odometer_updated in {seen_events:?}"
    );
    assert!(
        seen_events.contains("wear_alert"),
        "missing wear_alert in {seen_events:?}"
    );

    drop(reader);
    p1.shutdown().await;
    p2.shutdown().await;
    handle.shutdown().await;
}

#[tokio::test]
async fn epic_1_6_dod_500_label_rest_burst_ribbon_out_at_250_fails_over_under_1s_zero_loss_100pct_ledger()
 {
    let (_dir, store, handle) = spawn_test_daemon(0x64).await;
    let addr = handle.local_addr();
    let cookie = bootstrap_and_login(addr).await;

    let (_pk, print_key) = create_scoped_key(addr, &cookie, "erp-dod", "print").await;
    let (_sk, sup_key) = create_scoped_key(addr, &cookie, "auditor-dod", "supervise").await;
    let print_auth = format!("Bearer {print_key}");
    let sup_auth = format!("Bearer {sup_key}");

    let p1 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("DOD-PRN-01")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn printer 1");
    let p2 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("DOD-PRN-02")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn printer 2");

    // Inject Ribbon Out at exact label 250 on Printer 01.
    p1.schedule_fault_at_label(250, FaultKind::RibbonOut).await;

    // Configure Printer Pool DOCK-A with PRIMARY + STANDBY_FAILOVER.
    assert_eq!(
        http_request(
            addr,
            "POST",
            "/api/v1/pools",
            &[("Cookie", &cookie)],
            Some(&json!({ "id": "DOCK-A", "name": "Shipping Dock A", "max_in_flight": 1 })),
        )
        .await
        .status,
        201
    );
    assert_eq!(
        http_request(
            addr,
            "POST",
            "/api/v1/pools/DOCK-A/printers",
            &[("Cookie", &cookie)],
            Some(&json!({
                "id": "prn-01",
                "name": "Printer 01",
                "host": p1.tcp_addr().ip().to_string(),
                "port": p1.tcp_addr().port(),
                "role": "PRIMARY",
                "head_max_um": 50_000_000_000_i64
            })),
        )
        .await
        .status,
        201
    );
    assert_eq!(
        http_request(
            addr,
            "POST",
            "/api/v1/pools/DOCK-A/printers",
            &[("Cookie", &cookie)],
            Some(&json!({
                "id": "prn-02",
                "name": "Printer 02",
                "host": p2.tcp_addr().ip().to_string(),
                "port": p2.tcp_addr().port(),
                "role": "STANDBY_FAILOVER",
                "head_max_um": 50_000_000_000_i64
            })),
        )
        .await
        .status,
        201
    );

    // Fire 500-label serialized burst over loopback REST API (100 mm height + 3 mm gap = 103,000 um).
    let items: Vec<Value> = (0..500_u64)
        .map(|seq| {
            json!({
                "variables": { "sscc": format!("SSCC-{seq:06}") },
                "raw_payload": format!("^XA^FO20,20^FDSSCC-{seq:06}^FS^XZ")
            })
        })
        .collect();
    let burst_payload = json!({
        "pool_id": "DOCK-A",
        "height_um": 100_000,
        "gap_um": 3_000,
        "items": items
    });

    let burst_resp = http_request(
        addr,
        "POST",
        "/api/v1/print/batch",
        &[
            ("Authorization", &print_auth),
            ("Idempotency-Key", "dod-burst-500"),
        ],
        Some(&burst_payload),
    )
    .await;
    assert_eq!(burst_resp.status, 201, "burst resp: {}", burst_resp.body);

    let report: PrintJobResponse =
        serde_json::from_str(&burst_resp.body).expect("deserialize PrintJobResponse");
    assert!(!report.deduplicated);
    assert_eq!(report.total_labels, 500);
    assert_eq!(report.failovers.len(), 1);
    let fo = &report.failovers[0];
    assert_eq!(fo.from_printer_id, "prn-01");
    assert_eq!(fo.to_printer_id, "prn-02");
    assert_eq!(fo.reason, "ribbon_out");
    assert_eq!(fo.at_sequence, 250);
    assert!(
        fo.failover_latency_ms < 1_000,
        "failover latency must be < 1000 ms, got {} ms",
        fo.failover_latency_ms
    );

    // Verify 0 lost labels and 0 duplicates across Printer 01 + Printer 02.
    let p1_printed = p1.printed_labels().await;
    let p2_printed = p2.printed_labels().await;
    assert_eq!(p1_printed.len(), 250);
    assert_eq!(p2_printed.len(), 250);

    let mut seen = BTreeSet::new();
    for payload in p1_printed.iter().chain(p2_printed.iter()) {
        assert!(
            seen.insert(payload.clone()),
            "duplicate label detected: {:?}",
            String::from_utf8_lossy(payload)
        );
    }
    assert_eq!(seen.len(), 500);
    for seq in 0..500_u64 {
        let expected = format!("^XA^FO20,20^FDSSCC-{seq:06}^FS^XZ").into_bytes();
        assert!(seen.contains(&expected), "missing label seq {seq}");
    }

    // Verify exact head_odometer_mm (250 * 103 mm = 25,750 mm per printer) via REST pool overview.
    let pool_resp = http_request(
        addr,
        "GET",
        "/api/v1/pools/DOCK-A",
        &[("Authorization", &sup_auth)],
        None,
    )
    .await;
    assert_eq!(pool_resp.status, 200);
    let overview: PoolOverview =
        serde_json::from_str(&pool_resp.body).expect("deserialize PoolOverview");
    let snap1 = overview
        .live_printers
        .iter()
        .find(|s| s.id == "prn-01")
        .expect("prn-01 snapshot");
    let snap2 = overview
        .live_printers
        .iter()
        .find(|s| s.id == "prn-02")
        .expect("prn-02 snapshot");
    assert_eq!(snap1.head_odometer_mm, 25_750);
    assert_eq!(snap1.total_um, 25_750_000);
    assert_eq!(snap2.head_odometer_mm, 25_750);
    assert_eq!(snap2.total_um, 25_750_000);

    // Verify FAILOVER_TRIGGERED and PRINT_COMPLETED were recorded in print_ledger.
    let entries_resp = http_request(
        addr,
        "GET",
        "/api/v1/ledger/entries?from_seq=1&limit=100",
        &[("Authorization", &sup_auth)],
        None,
    )
    .await;
    assert_eq!(entries_resp.status, 200);
    let entries: Vec<LedgerEntryView> =
        serde_json::from_str(&entries_resp.body).expect("deserialize ledger entries");
    assert!(
        entries.iter().any(|e| e.event_type == "FAILOVER_TRIGGERED"),
        "expected FAILOVER_TRIGGERED in ledger"
    );
    assert!(
        entries.iter().any(|e| e.event_type == "PRINT_COMPLETED"),
        "expected PRINT_COMPLETED in ledger"
    );

    // Trigger PQC seal and verify 100% chain & seal integrity via REST and EdgeStore::verify_ledger.
    let seal_resp = http_request(
        addr,
        "POST",
        "/api/v1/ledger/seal",
        &[("Cookie", &cookie)],
        None,
    )
    .await;
    assert_eq!(seal_resp.status, 200);

    let verify_resp = http_request(
        addr,
        "GET",
        "/api/v1/ledger/verify",
        &[("Authorization", &sup_auth)],
        None,
    )
    .await;
    assert_eq!(verify_resp.status, 200);
    let verified: LedgerVerifyResponse =
        serde_json::from_str(&verify_resp.body).expect("deserialize LedgerVerifyResponse");
    assert!(verified.valid);
    assert!(verified.sealed_entries >= 1);

    let direct_report = store
        .verify_ledger(Some(&store.verifying_key()))
        .expect("direct verify_ledger passes 100%");
    assert_eq!(direct_report.total_entries, verified.total_entries);
    assert_eq!(direct_report.sealed_entries, verified.sealed_entries);

    // Retrying the 500-label burst with the same Idempotency-Key returns 200 OK without reprinting.
    let retry_resp = http_request(
        addr,
        "POST",
        "/api/v1/print/batch",
        &[
            ("Authorization", &print_auth),
            ("Idempotency-Key", "dod-burst-500"),
        ],
        Some(&burst_payload),
    )
    .await;
    assert_eq!(retry_resp.status, 200);
    let retry_report: PrintJobResponse =
        serde_json::from_str(&retry_resp.body).expect("deserialize retry PrintJobResponse");
    assert!(retry_report.deduplicated);
    assert_eq!(retry_report.job_id, report.job_id);
    assert_eq!(p1.printed_count().await + p2.printed_count().await, 500);

    p1.shutdown().await;
    p2.shutdown().await;
    handle.shutdown().await;
}
