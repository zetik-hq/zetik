//! Boot-assessment routes: the edge self-test and the A/B update ledger events.
//!
//! Every socket is on loopback; no printer is ever dialed.

// Rust guideline compliant 2026-12-12

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CreatePrinterEndpointInput, CreatePrinterPoolInput, EdgeServer, EdgeServerConfig,
    EdgeStore, EdgeStoreConfig, SystemClock, cbor_to_json, decode_deterministic_cbor,
};

const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

struct Rig {
    _dir: TempDir,
    store: EdgeStore,
    admin: String,
    operator: String,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().expect("tempdir");
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[158_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        Arc::new(SystemClock),
    )
    .expect("store");
    let admin = store
        .create_api_key("assessor", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    let operator = store
        .create_api_key("operator", ApiKeyScope::Supervise, None, "test-bootstrap")
        .expect("operator key");
    Rig {
        _dir: dir,
        store,
        admin: format!("Bearer {}", admin.api_key),
        operator: format!("Bearer {}", operator.api_key),
    }
}

fn add_printer(store: &EdgeStore, pool_id: &str, name: &str) {
    if store
        .get_printer_pool(pool_id)
        .expect("lookup pool")
        .is_none()
    {
        let _ = store
            .create_printer_pool(CreatePrinterPoolInput {
                id: Some(pool_id.to_owned()),
                site_id: "site-1".to_owned(),
                name: pool_id.to_owned(),
                failover_policy: "ACTIVE_STANDBY".to_owned(),
                max_in_flight: 1,
            })
            .expect("create pool");
    }
    let _ = store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: None,
            pool_id: pool_id.to_owned(),
            name: name.to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 9,
            protocol: "ZPL".to_owned(),
            role: zetik_spool::PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");
}

async fn http(addr: SocketAddr, method: &str, path: &str, auth: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: {auth}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("HTTP delimiter");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("HTTP status");
    (status, body.to_owned())
}

/// Ledger rows written by the update-event route (key creation rows left out).
fn update_events(store: &EdgeStore) -> Vec<zetik_edge::LedgerEntry> {
    store
        .read_ledger_entries(1, 100)
        .expect("ledger")
        .into_iter()
        .filter(|entry| entry.event_type.starts_with("SYSTEM_UPDATE_"))
        .collect()
}

async fn spawn(rig: &Rig) -> zetik_edge::EdgeServerHandle {
    EdgeServer::new(
        rig.store.clone(),
        Arc::new(SystemClock),
        EdgeServerConfig::default(),
    )
    .expect("server")
    .spawn(SocketAddr::new(LOOPBACK, 0))
    .await
    .expect("spawn")
}

#[tokio::test]
async fn self_test_passes_when_every_pool_has_a_live_spooler() {
    let rig = rig();
    add_printer(&rig.store, "pool-1", "zebra-1");
    add_printer(&rig.store, "pool-1", "zebra-2");
    let handle = spawn(&rig).await;

    let (status, body) = http(
        handle.local_addr(),
        "GET",
        "/api/v1/system/self-test",
        &rig.admin,
        "",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let report: serde_json::Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(report["status"], "ok");
    assert_eq!(report["pools_checked"], 1);
    assert_eq!(report["sqlite"], "ok");
}

#[tokio::test]
async fn self_test_fails_when_a_pool_has_no_spooler_for_its_printers() {
    let rig = rig();
    let handle = spawn(&rig).await;
    // Written behind the server's back: no spooler is rebuilt for this pool.
    add_printer(&rig.store, "pool-orphan", "zebra-9");

    let (status, body) = http(
        handle.local_addr(),
        "GET",
        "/api/v1/system/self-test",
        &rig.admin,
        "",
    )
    .await;
    assert_eq!(status, 503, "{body}");
    assert!(body.contains("pool-orphan"), "{body}");
}

#[tokio::test]
async fn system_routes_need_the_admin_scope() {
    let rig = rig();
    let handle = spawn(&rig).await;
    let addr = handle.local_addr();

    let (status, _) = http(addr, "GET", "/api/v1/system/self-test", &rig.operator, "").await;
    assert_eq!(status, 403);
    let (status, _) = http(addr, "GET", "/api/v1/system/self-test", "Bearer nope", "").await;
    assert_eq!(status, 401);
    let event = r#"{"event_type":"SYSTEM_UPDATE_BLESSED","slot":"b","version":"2027.1.0"}"#;
    let (status, _) = http(
        addr,
        "POST",
        "/api/v1/system/update-events",
        &rig.operator,
        event,
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(update_events(&rig.store).len(), 0);
}

#[tokio::test]
async fn update_events_append_blessed_and_rollback_rows_to_the_ledger() {
    let rig = rig();
    let handle = spawn(&rig).await;
    let addr = handle.local_addr();

    let blessed = r#"{"event_type":"SYSTEM_UPDATE_BLESSED","slot":"b","version":"2027.1.0","previous_version":"2026.12.0"}"#;
    let (status, body) = http(
        addr,
        "POST",
        "/api/v1/system/update-events",
        &rig.admin,
        blessed,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let rollback = r#"{"event_type":"SYSTEM_UPDATE_ROLLBACK","slot":"b","version":"2027.1.0","previous_version":"2026.12.0","reason":"edge-healthz: connection refused","restored":true}"#;
    let (status, body) = http(
        addr,
        "POST",
        "/api/v1/system/update-events",
        &rig.admin,
        rollback,
    )
    .await;
    assert_eq!(status, 200, "{body}");

    let entries = update_events(&rig.store);
    let types: Vec<&str> = entries.iter().map(|e| e.event_type.as_str()).collect();
    assert_eq!(types, ["SYSTEM_UPDATE_BLESSED", "SYSTEM_UPDATE_ROLLBACK"]);
    let rollback_payload =
        cbor_to_json(&decode_deterministic_cbor(&entries[1].payload_cbor).expect("payload"));
    assert_eq!(
        rollback_payload,
        serde_json::json!({
            "slot": "b",
            "version": "2027.1.0",
            "previous_version": "2026.12.0",
            "reason": "edge-healthz: connection refused",
            "restored": true,
        })
    );
    rig.store.verify_ledger(None).expect("verify ledger chain");
}

#[tokio::test]
async fn update_events_refuse_other_event_types_and_bad_slots() {
    let rig = rig();
    let handle = spawn(&rig).await;
    let addr = handle.local_addr();

    for body in [
        r#"{"event_type":"PRINT_PAUSED","slot":"b","version":"2027.1.0"}"#,
        r#"{"event_type":"SYSTEM_UPDATE_BLESSED","slot":"c","version":"2027.1.0"}"#,
        r#"{"event_type":"SYSTEM_UPDATE_BLESSED","slot":"b","version":""}"#,
        r#"{"event_type":"SYSTEM_UPDATE_BLESSED","slot":"b","version":"1","extra":1}"#,
        r#"{"event_type":"SYSTEM_UPDATE_ROLLBACK","slot":"b","version":"1","dropped_ledger_head":"abc"}"#,
        r#"{"event_type":"SYSTEM_UPDATE_ROLLBACK","slot":"b","version":"1","dropped_ledger_rows":-1}"#,
    ] {
        let (status, _) = http(
            addr,
            "POST",
            "/api/v1/system/update-events",
            &rig.admin,
            body,
        )
        .await;
        assert_eq!(status, 400, "{body}");
    }
    assert_eq!(update_events(&rig.store).len(), 0);
}
