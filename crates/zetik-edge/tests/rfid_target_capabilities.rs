//! RFID options that only ZPL II supports are refused on other printer languages.

// Rust guideline compliant 2026-12-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tempfile::{TempDir, tempdir};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CreatePrinterEndpointInput, CreatePrinterPoolInput, CreateTemplateCommitInput,
    CreateTemplateInput, EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig,
    RFID_LOCK_SECRET_LEN, RfidLockSecret, SystemClock,
};
use zetik_spool::{PoolRole, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle};

/// Printer languages that write the EPC but cannot read it back or lock it.
const WRITE_ONLY_FORMATS: [&str; 3] = ["TSPL2", "SBPL", "DPL"];

/// Template commits of the fixture, one per RFID option set.
const VERIFIED_COMMIT: &str = "commit-verified";
const LOCKED_COMMIT: &str = "commit-locked";

fn sscc96_ir_json(id: &str, verify_after_write: bool, lock_epc: bool) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": id,
        "canvas": {
            "width_um": 100_000,
            "height_um": 50_000,
            "corner_radius_um": 0,
            "gap_um": 3_000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "variables": {},
        "layers": [],
        "rfid": {
            "scheme": "sscc_96",
            "gs1_company_prefix": "0614141",
            "serial_expr": "sscc",
            "verify_after_write": verify_after_write,
            "void_pattern_on_fail": true,
            "filter_value": 2,
            "lock_epc": lock_epc
        }
    }))
    .expect("serialize IR")
}

struct Fixture {
    _dir: TempDir,
    store: EdgeStore,
    auth: String,
    printer: VirtualPrinterHandle,
}

fn add_template(store: &EdgeStore, commit_id: &str, ir_id: &str, verify: bool, lock: bool) {
    let template_id = format!("tpl-{commit_id}");
    store
        .create_template(CreateTemplateInput {
            id: Some(template_id.clone()),
            tenant_id: "local".to_owned(),
            slug: template_id.clone(),
            name: template_id.clone(),
            description: "SSCC-96 pallet label".to_owned(),
        })
        .expect("create template");
    store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some(commit_id.to_owned()),
            template_id,
            parent_commit_id: None,
            ir_payload: sscc96_ir_json(ir_id, verify, lock),
            author_id: "admin".to_owned(),
            commit_message: "RFID options".to_owned(),
            activate: true,
        })
        .expect("create commit");
}

async fn fixture() -> Fixture {
    let dir = tempdir().expect("tempdir");
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[86_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        Arc::new(SystemClock),
    )
    .expect("store");
    let print_key = store
        .create_api_key("rfid-targets", ApiKeyScope::Print, None, "test-bootstrap")
        .expect("print key");
    let ephemeral = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("RFID-ZT411")
            .with_tcp_bind(ephemeral)
            .with_snmp_bind(ephemeral),
    )
    .await
    .expect("virtual printer");
    let printer_addr = printer.tcp_addr();
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-rfid".to_owned()),
            name: "RFID Pool".to_owned(),
            site_id: "site-local".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 4,
        })
        .expect("create pool");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("printer-rfid".to_owned()),
            pool_id: "pool-rfid".to_owned(),
            name: "RFID printer".to_owned(),
            host: printer_addr.ip().to_string(),
            port: printer_addr.port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");
    add_template(
        &store,
        VERIFIED_COMMIT,
        "0194f1a2-7b3c-7def-8012-3456789abc91",
        true,
        false,
    );
    add_template(
        &store,
        LOCKED_COMMIT,
        "0194f1a2-7b3c-7def-8012-3456789abc92",
        false,
        true,
    );
    Fixture {
        _dir: dir,
        store,
        auth: format!("Bearer {}", print_key.api_key),
        printer,
    }
}

async fn spawn_server(fx: &Fixture) -> zetik_edge::EdgeServerHandle {
    let config = EdgeServerConfig {
        rfid_lock_secret: Some(RfidLockSecret::from_bytes([0x66; RFID_LOCK_SECRET_LEN])),
        ..EdgeServerConfig::default()
    };
    EdgeServer::new(fx.store.clone(), Arc::new(SystemClock), config)
        .expect("server")
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn")
}

async fn post_print(addr: SocketAddr, auth: &str, commit: &str, format: &str) -> (u16, String) {
    let body = format!(
        r#"{{"pool_id":"pool-rfid","template_commit_id":"{commit}","variables":{{}},"format":"{format}"}}"#
    );
    let idem = format!("{commit}-{format}");
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let req = format!(
        "POST /api/v1/print HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: {auth}\r\nIdempotency-Key: {idem}\r\nContent-Length: {}\r\n\r\n{body}",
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

#[tokio::test]
async fn verify_after_write_is_refused_outside_zpl() {
    let fx = fixture().await;
    let handle = spawn_server(&fx).await;
    for format in WRITE_ONLY_FORMATS {
        let (status, resp) =
            post_print(handle.local_addr(), &fx.auth, VERIFIED_COMMIT, format).await;
        assert_eq!(status, 400, "{format}: {resp}");
        assert!(resp.contains("verify_after_write"), "{format}: {resp}");
    }
    assert_eq!(fx.printer.printed_labels().await, Vec::<Vec<u8>>::new());
    handle.shutdown().await;
}

#[tokio::test]
async fn lock_epc_is_refused_outside_zpl() {
    let fx = fixture().await;
    let handle = spawn_server(&fx).await;
    for format in WRITE_ONLY_FORMATS {
        let (status, resp) = post_print(handle.local_addr(), &fx.auth, LOCKED_COMMIT, format).await;
        assert_eq!(status, 400, "{format}: {resp}");
        assert!(resp.contains("lock_epc"), "{format}: {resp}");
    }
    assert_eq!(fx.printer.printed_labels().await, Vec::<Vec<u8>>::new());
    handle.shutdown().await;
}

#[tokio::test]
async fn zpl_accepts_verify_after_write_and_lock_epc() {
    let fx = fixture().await;
    let handle = spawn_server(&fx).await;
    for commit in [VERIFIED_COMMIT, LOCKED_COMMIT] {
        let (status, resp) = post_print(handle.local_addr(), &fx.auth, commit, "ZPL2").await;
        assert_eq!(status, 201, "{commit}: {resp}");
    }
    assert_eq!(fx.printer.printed_labels().await.len(), 2);
    handle.shutdown().await;
}
