//! Integration tests for embedded `edge-ui` SPA serving, auth status, and manual pool failover.

// Rust guideline compliant 2026-12-08

#![expect(
    clippy::expect_used,
    reason = "Integration tests panic via expect on test setup and assertions"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, AuthStatusResponse, CreatePrinterEndpointInput, CreatePrinterPoolInput,
    EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig, SystemClock,
};
use zetik_spool::{FailoverRecord, PoolRole};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn edge_ui_api_types_are_send_and_sync() {
    assert_send_sync::<AuthStatusResponse>();
    assert_send_sync::<EdgeServer>();
}

struct HttpResponse {
    status: u16,
    headers: String,
    body: String,
}

async fn send_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&str>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to edge server");
    let body_bytes = body.unwrap_or("");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n",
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
    req.push_str(body_bytes);

    stream
        .write_all(req.as_bytes())
        .await
        .expect("write request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, resp_body) = text
        .split_once("\r\n\r\n")
        .expect("HTTP header/body delimiter");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("HTTP status code");
    HttpResponse {
        status,
        headers: head.to_owned(),
        body: resp_body.to_owned(),
    }
}

fn open_test_store(path: std::path::PathBuf) -> (EdgeStore, Arc<SystemClock>) {
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("key");
    let store = EdgeStore::open(&EdgeStoreConfig::new(path), key, clock.clone()).expect("store");
    (store, clock)
}

#[tokio::test]
async fn spa_routes_serve_html_and_unknown_api_routes_return_json_404() {
    let dir = tempdir().expect("tempdir");
    let (store, clock) = open_test_store(dir.path().join("edge.db"));
    let server = EdgeServer::new(store, clock, EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let root = send_http(addr, "GET", "/", &[], None).await;
    assert_eq!(root.status, 200);
    assert!(
        root.headers.to_ascii_lowercase().contains("text/html"),
        "expected text/html content-type, got: {}",
        root.headers
    );
    assert!(root.body.contains("<!doctype html>") || root.body.contains("<!DOCTYPE html>"));

    let spa_route = send_http(addr, "GET", "/watched-folders", &[], None).await;
    assert_eq!(spa_route.status, 200);
    assert!(
        spa_route.headers.to_ascii_lowercase().contains("text/html"),
        "SPA client route must return index.html"
    );

    let healthz = send_http(addr, "GET", "/healthz", &[], None).await;
    assert_eq!(healthz.status, 200);
    assert!(healthz.body.contains("\"status\":\"ok\""));

    let missing_api = send_http(addr, "GET", "/api/v1/does-not-exist", &[], None).await;
    assert_eq!(missing_api.status, 404);
    assert!(
        missing_api
            .headers
            .to_ascii_lowercase()
            .contains("application/json"),
        "unknown /api/* route must return JSON 404, not SPA HTML"
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn auth_status_reports_bootstrap_and_authentication_state() {
    let dir = tempdir().expect("tempdir");
    let (store, clock) = open_test_store(dir.path().join("edge.db"));
    let server =
        EdgeServer::new(store.clone(), clock, EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let before = send_http(addr, "GET", "/api/v1/auth/status", &[], None).await;
    assert_eq!(before.status, 200);
    let parsed_before: AuthStatusResponse =
        serde_json::from_str(&before.body).expect("parse auth status");
    assert!(!parsed_before.bootstrapped);
    assert!(!parsed_before.authenticated);

    let boot = send_http(
        addr,
        "POST",
        "/api/v1/auth/bootstrap",
        &[],
        Some(r#"{"username":"admin","password":"strong-password-123"}"#),
    )
    .await;
    assert_eq!(boot.status, 201);

    let issued = store
        .create_api_key("cockpit-sup", ApiKeyScope::Supervise, None, "admin:test")
        .expect("issue key");
    let auth_header = format!("Bearer {}", issued.api_key);

    let after = send_http(
        addr,
        "GET",
        "/api/v1/auth/status",
        &[("Authorization", auth_header.as_str())],
        None,
    )
    .await;
    assert_eq!(after.status, 200);
    let parsed_after: AuthStatusResponse =
        serde_json::from_str(&after.body).expect("parse auth status");
    assert!(parsed_after.bootstrapped);
    assert!(parsed_after.authenticated);
    assert_eq!(parsed_after.scope, Some(ApiKeyScope::Supervise));

    handle.shutdown().await;
}

#[tokio::test]
async fn manual_failover_and_recovery_lifecycle() {
    let dir = tempdir().expect("tempdir");
    let (store, clock) = open_test_store(dir.path().join("edge.db"));
    let issued = store
        .create_api_key("cockpit-sup", ApiKeyScope::Supervise, None, "admin:test")
        .expect("issue key");
    let auth_header = format!("Bearer {}", issued.api_key);

    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-dock-1".to_owned()),
            site_id: "site-eu".to_owned(),
            name: "Dock 1".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prt-01".to_owned()),
            pool_id: pool.id.clone(),
            name: "Printer 01".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 19101,
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create primary");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prt-02".to_owned()),
            pool_id: pool.id,
            name: "Printer 02".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 19102,
            protocol: "ZPL".to_owned(),
            role: PoolRole::StandbyFailover,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create standby");

    let server = EdgeServer::new(store, clock, EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let fo_resp = send_http(
        addr,
        "POST",
        "/api/v1/pools/pool-dock-1/failover",
        &[("Authorization", auth_header.as_str())],
        Some(r#"{"from_printer_id":"prt-01","reason":"Ribbon Out"}"#),
    )
    .await;
    assert_eq!(fo_resp.status, 200, "body: {}", fo_resp.body);
    let record: FailoverRecord = serde_json::from_str(&fo_resp.body).expect("parse failover");
    assert_eq!(record.from_printer_id, "prt-01");
    assert_eq!(record.to_printer_id, "prt-02");
    assert_eq!(record.reason, "Ribbon Out");

    let rec_resp = send_http(
        addr,
        "POST",
        "/api/v1/pools/pool-dock-1/printers/prt-01/recover",
        &[("Authorization", auth_header.as_str())],
        None,
    )
    .await;
    assert_eq!(rec_resp.status, 200, "body: {}", rec_resp.body);
    assert!(rec_resp.body.contains("\"state\":\"online\""));

    handle.shutdown().await;
}
