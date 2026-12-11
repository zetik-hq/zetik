//! The print pipeline records one Flight Recorder frame per dispatched job (issue #150).
//!
//! Every socket is on loopback, printers are virtual, and the store clock is manual.

// Rust guideline compliant 2026-12-11

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, HybridDecapsulationKey, SuiteId};
use zetik_edge::{
    EdgeServer, EdgeServerConfig, EdgeServerHandle, EdgeStore, EdgeStoreConfig, ManualClock,
    ZDIAG_OPERATOR_RECIPIENT_ENV, parse_zdiag_recipient_spec,
};
use zetik_spool::{FaultKind, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle};

/// 2024-12-08T06:40:00Z, the instant the store clock is pinned to.
const T0_MS: i64 = 1_733_640_000_000;
const T0_RFC3339: &str = "2024-12-08T06:40:00.000Z";

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

struct HttpResponse {
    status: u16,
    body: String,
}

impl HttpResponse {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|err| panic!("invalid JSON body `{}`: {err}", self.body))
    }
}

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&Value>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr).await.expect("connect loopback");
    let body_bytes = body.map_or_else(Vec::new, |v| serde_json::to_vec(v).expect("body"));
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    for (name, value) in headers {
        write!(req, "{name}: {value}\r\n").expect("write to String");
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.expect("write head");
    stream.write_all(&body_bytes).await.expect("write body");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("header/body split");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("status code");
    HttpResponse {
        status,
        body: body.to_owned(),
    }
}

async fn spawn_daemon() -> (TempDir, EdgeStore, EdgeServerHandle) {
    let dir = TempDir::new().expect("temp dir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[150_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let server =
        EdgeServer::new(store.clone(), clock, EdgeServerConfig::default()).expect("server");
    let handle = server.spawn(loopback_ephemeral()).await.expect("spawn");
    (dir, store, handle)
}

/// Bootstraps the admin, logs in, and returns the session cookie and a print-scope bearer.
async fn admin_and_print_key(addr: SocketAddr) -> (String, String) {
    let creds = json!({ "username": "plant-admin", "password": "strong-password-42" });
    let boot = http_request(addr, "POST", "/api/v1/auth/bootstrap", &[], Some(&creds)).await;
    assert_eq!(boot.status, 201, "bootstrap: {}", boot.body);
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let body = serde_json::to_vec(&creds).expect("login body");
    let head = format!(
        "POST /api/v1/auth/login HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.expect("write");
    stream.write_all(&body).await.expect("write");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read");
    let text = String::from_utf8_lossy(&raw);
    let cookie = text
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("set-cookie")
                .then(|| value.trim().split(';').next().map(str::to_owned))?
        })
        .expect("session cookie");
    let key = http_request(
        addr,
        "POST",
        "/api/v1/auth/keys",
        &[("Cookie", &cookie)],
        Some(&json!({ "name": "wms", "scope": "print" })),
    )
    .await;
    assert_eq!(key.status, 201, "create key: {}", key.body);
    let bearer = format!(
        "Bearer {}",
        key.json()["api_key"].as_str().expect("api key")
    );
    (cookie, bearer)
}

async fn spawn_printer(name: &str) -> VirtualPrinterHandle {
    VirtualPrinter::spawn(
        VirtualPrinterConfig::new(name)
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("virtual printer")
}

async fn add_printer(
    addr: SocketAddr,
    cookie: &str,
    pool: &str,
    id: &str,
    role: &str,
    p: &VirtualPrinterHandle,
) {
    let resp = http_request(
        addr,
        "POST",
        &format!("/api/v1/pools/{pool}/printers"),
        &[("Cookie", cookie)],
        Some(&json!({
            "id": id,
            "name": id,
            "host": p.tcp_addr().ip().to_string(),
            "port": p.tcp_addr().port(),
            "role": role
        })),
    )
    .await;
    assert_eq!(resp.status, 201, "add printer: {}", resp.body);
}

async fn add_pool(addr: SocketAddr, cookie: &str, pool: &str) {
    let resp = http_request(
        addr,
        "POST",
        "/api/v1/pools",
        &[("Cookie", cookie)],
        Some(&json!({ "id": pool, "name": pool, "max_in_flight": 1 })),
    )
    .await;
    assert_eq!(resp.status, 201, "add pool: {}", resp.body);
}

#[tokio::test]
async fn a_successful_print_records_a_frame_with_commit_variables_printer_and_payload() {
    let (_dir, store, handle) = spawn_daemon().await;
    let addr = handle.local_addr();
    let (cookie, bearer) = admin_and_print_key(addr).await;
    let printer = spawn_printer("FLIGHT-PRN").await;
    add_pool(addr, &cookie, "pool-flight").await;
    add_printer(
        addr,
        &cookie,
        "pool-flight",
        "prn-flight",
        "PRIMARY",
        &printer,
    )
    .await;
    for (path, body) in [
        (
            "/api/v1/templates",
            json!({ "id": "tpl-1", "slug": "pallet", "name": "Pallet" }),
        ),
        (
            "/api/v1/templates/tpl-1/commits",
            json!({ "id": "cmt-1", "ir_payload": { "version": 1 }, "commit_message": "v1" }),
        ),
    ] {
        let resp = http_request(addr, "POST", path, &[("Cookie", &cookie)], Some(&body)).await;
        assert_eq!(resp.status, 201, "{path}: {}", resp.body);
    }

    let print = http_request(
        addr,
        "POST",
        "/api/v1/print",
        &[("Authorization", &bearer), ("Idempotency-Key", "flight-1")],
        Some(&json!({
            "pool_id": "pool-flight",
            "template_commit_id": "cmt-1",
            "variables": { "lot": "L42" }
        })),
    )
    .await;
    assert_eq!(print.status, 201, "print: {}", print.body);
    let job_id = print.json()["job_id"].as_str().expect("job id").to_owned();

    let frames = store.list_flight_frames().expect("frames");
    assert_eq!(frames.len(), 1, "one frame per job");
    let frame = &frames[0];
    assert_eq!(frame.job_id.as_deref(), Some(job_id.as_str()));
    assert_eq!(frame.recorded_at_utc, T0_RFC3339);
    assert_eq!(frame.template_commit_id.as_deref(), Some("cmt-1"));
    assert_eq!(frame.variables_json.as_deref(), Some(r#"{"lot":"L42"}"#));
    assert_eq!(frame.printer.printer_id, "prn-flight");
    assert_eq!(
        frame.printer.host.as_deref(),
        Some(printer.tcp_addr().ip().to_string().as_str())
    );
    assert_eq!(frame.printer.protocol, "ZPL2");
    assert!(!frame.payload.is_empty(), "the printed payload is captured");
    assert_eq!(frame.fault_kind, None);
    assert_eq!(frame.status, None);

    handle.shutdown().await;
}

#[tokio::test]
async fn a_ribbon_out_failover_records_the_fault_status_and_printers() {
    let (_dir, store, handle) = spawn_daemon().await;
    let addr = handle.local_addr();
    let (cookie, bearer) = admin_and_print_key(addr).await;
    let primary = spawn_printer("FLIGHT-P1").await;
    let standby = spawn_printer("FLIGHT-P2").await;
    primary
        .schedule_fault_at_label(2, FaultKind::RibbonOut)
        .await;
    add_pool(addr, &cookie, "dock").await;
    add_printer(addr, &cookie, "dock", "prn-01", "PRIMARY", &primary).await;
    add_printer(
        addr,
        &cookie,
        "dock",
        "prn-02",
        "STANDBY_FAILOVER",
        &standby,
    )
    .await;

    let items: Vec<Value> = (0..4_u32)
        .map(|seq| {
            json!({
                "variables": { "sscc": format!("SSCC-{seq}") },
                "raw_payload": format!("^XA^FDSSCC-{seq}^FS^XZ")
            })
        })
        .collect();
    let batch = http_request(
        addr,
        "POST",
        "/api/v1/print/batch",
        &[
            ("Authorization", &bearer),
            ("Idempotency-Key", "flight-batch"),
        ],
        Some(&json!({ "pool_id": "dock", "items": items })),
    )
    .await;
    assert_eq!(batch.status, 201, "batch: {}", batch.body);
    let body = batch.json();
    assert_eq!(body["failovers"].as_array().map(Vec::len), Some(1));

    let frames = store.list_flight_frames().expect("frames");
    assert_eq!(frames.len(), 1, "one frame per job");
    let frame = &frames[0];
    assert_eq!(frame.job_id.as_deref(), body["job_id"].as_str());
    assert_eq!(frame.fault_kind.as_deref(), Some("ribbon_out"));
    let status = frame.status.as_ref().expect("status snapshot");
    assert!(status.ribbon_out);
    assert!(!status.paper_out);
    assert_eq!(
        frame
            .fault_metadata
            .get("from_printer_id")
            .map(String::as_str),
        Some("prn-01")
    );
    assert_eq!(
        frame
            .fault_metadata
            .get("to_printer_id")
            .map(String::as_str),
        Some("prn-02")
    );
    assert_eq!(frame.payload, b"^XA^FDSSCC-0^FS^XZ");
    assert_eq!(frame.printer.protocol, "ZPL2");
    assert!(
        frame
            .variables_json
            .as_deref()
            .is_some_and(|vars| vars.contains("SSCC-0")),
        "batch variables are captured: {:?}",
        frame.variables_json
    );

    handle.shutdown().await;
}

#[test]
fn the_operator_recipient_spec_parses_key_id_and_hex_key() {
    assert_eq!(
        ZDIAG_OPERATOR_RECIPIENT_ENV,
        "ZETIK_ZDIAG_OPERATOR_RECIPIENT"
    );
    let key = HybridDecapsulationKey::from_seed(SuiteId::X25519MlKem1024Aes256Gcm, &[7_u8; 64])
        .expect("decapsulation key");
    let mut hex = String::new();
    for byte in key.encapsulation_key().to_bytes() {
        write!(hex, "{byte:02x}").expect("write to String");
    }

    let recipient =
        parse_zdiag_recipient_spec(&format!(" plant-ops = {hex} ")).expect("valid spec");
    assert_eq!(recipient.key_id(), "plant-ops");

    for bad in ["no-separator", "ops=", "ops=abc", "ops=zz", "ops=00ff"] {
        assert!(
            parse_zdiag_recipient_spec(bad).is_err(),
            "`{bad}` must be refused"
        );
    }
}
