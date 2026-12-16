//! `lock_epc` labels lock each tag with an EPC-derived access password (issue #85).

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

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn rfid_lock_public_types_are_send_and_sync() {
    assert_send_sync::<RfidLockSecret>();
}

/// Fixture secret: 32 bytes of `0x55`. Test-only, never a production key.
const FIXTURE_SECRET_BYTE: u8 = 0x55;

/// EPCs of the first two SSCC-96 labels and their access passwords, computed
/// independently with Python's `hmac` module from the fixture secret.
const EXPECTED: [(&str, &str); 2] = [
    ("3154257BF400000001000000", "9F61D653"),
    ("3154257BF400000002000000", "E1952CE5"),
];

fn fixture_secret() -> RfidLockSecret {
    RfidLockSecret::from_bytes([FIXTURE_SECRET_BYTE; RFID_LOCK_SECRET_LEN])
}

fn locked_label_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc85",
        "canvas": {
            "width_um": 100_000,
            "height_um": 50_000,
            "corner_radius_um": 0,
            "gap_um": 3_000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "variables": {
            "sscc": { "type": "string", "max_length": 18 }
        },
        "layers": [],
        "rfid": {
            "scheme": "sscc_96",
            "gs1_company_prefix": "0614141",
            "serial_expr": "sscc",
            "verify_after_write": true,
            "void_pattern_on_fail": true,
            "filter_value": 2,
            "lock_epc": true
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

async fn fixture() -> Fixture {
    let dir = tempdir().expect("tempdir");
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[85_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        Arc::new(SystemClock),
    )
    .expect("store");
    let print_key = store
        .create_api_key("rfid-lock", ApiKeyScope::Print, None, "test-bootstrap")
        .expect("print key");
    let ephemeral = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("RFID-ZT411")
            .with_rfid_tid_seed(0x0085_0000)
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
            id: Some("printer-zt411r".to_owned()),
            pool_id: "pool-rfid".to_owned(),
            name: "Zebra ZT411 RFID".to_owned(),
            host: printer_addr.ip().to_string(),
            port: printer_addr.port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");
    store
        .create_template(CreateTemplateInput {
            id: Some("tpl-locked".to_owned()),
            tenant_id: "local".to_owned(),
            slug: "locked-sscc96".to_owned(),
            name: "Locked SSCC-96".to_owned(),
            description: "Pallet label whose tag EPC is locked".to_owned(),
        })
        .expect("create template");
    store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("commit-locked-v1".to_owned()),
            template_id: "tpl-locked".to_owned(),
            parent_commit_id: None,
            ir_payload: locked_label_ir_json(),
            author_id: "admin".to_owned(),
            commit_message: "Lock the EPC bank".to_owned(),
            activate: true,
        })
        .expect("create commit");
    Fixture {
        _dir: dir,
        store,
        auth: format!("Bearer {}", print_key.api_key),
        printer,
    }
}

async fn post_print(addr: SocketAddr, auth: &str, idem: &str) -> (u16, String) {
    let body = r#"{"pool_id":"pool-rfid","template_commit_id":"commit-locked-v1","variables":{}}"#;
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
async fn locked_labels_write_a_per_tag_password_then_lock_the_epc_bank() {
    let fx = fixture().await;
    let config = EdgeServerConfig {
        rfid_lock_secret: Some(fixture_secret()),
        ..EdgeServerConfig::default()
    };
    let server = EdgeServer::new(fx.store.clone(), Arc::new(SystemClock), config).expect("server");
    let server_debug = format!("{server:?}");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    for idx in 0..EXPECTED.len() {
        let (status, resp) = post_print(addr, &fx.auth, &format!("lock-job-{idx}")).await;
        assert_eq!(status, 201, "print response: {resp}");
    }

    let tags = fx.printer.encoded_tags().await;
    let printed = fx.printer.printed_labels().await;
    assert_eq!(tags.len(), EXPECTED.len());
    assert_eq!(printed.len(), EXPECTED.len());
    for ((tag, label), (epc, password)) in tags.iter().zip(&printed).zip(EXPECTED) {
        assert_eq!(tag.epc_hex, epc);
        let stream = String::from_utf8_lossy(label);
        let epc_write = stream
            .find(&format!("^RFW,H,,,A^FD{epc}^FS"))
            .expect("EPC write");
        let password_write = stream
            .find(&format!("^RFW,H,P^FD{password},00000000^FS"))
            .expect("access password write");
        let lock = stream.find("^RLM,L,L,L,U^FS").expect("lock command");
        assert!(epc_write < password_write && password_write < lock);
    }

    // The passwords and the secret never reach the ledger or a Debug dump.
    let secret_debug_bytes = format!("{:?}", [FIXTURE_SECRET_BYTE; RFID_LOCK_SECRET_LEN]);
    let ledger_dump = format!("{:?}", fx.store.read_ledger_entries(1, 64).expect("ledger"));
    for (_, password) in EXPECTED {
        for haystack in [&ledger_dump, &server_debug] {
            assert!(!haystack.contains(password));
            assert!(!haystack.contains(&password.to_ascii_lowercase()));
        }
        let decimal = u32::from_str_radix(password, 16)
            .expect("hex password")
            .to_string();
        assert!(!ledger_dump.contains(&decimal));
    }
    assert!(!server_debug.contains(&secret_debug_bytes));
    assert!(server_debug.contains("RfidLockSecret([REDACTED])"));

    handle.shutdown().await;
}

#[tokio::test]
async fn locked_template_is_refused_when_the_edge_has_no_lock_key() {
    let fx = fixture().await;
    let server = EdgeServer::new(
        fx.store.clone(),
        Arc::new(SystemClock),
        EdgeServerConfig::default(),
    )
    .expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, resp) = post_print(handle.local_addr(), &fx.auth, "lock-no-key").await;
    assert_eq!(status, 409, "print response: {resp}");
    assert!(resp.contains("rfid.lock_epc"), "print response: {resp}");
    assert_eq!(fx.printer.printed_labels().await, Vec::<Vec<u8>>::new());

    handle.shutdown().await;
}
