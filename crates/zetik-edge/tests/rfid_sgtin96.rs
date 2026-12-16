//! SGTIN-96 RFID labels through the ZPL read-after-write loop (issue #79).

// Rust guideline compliant 2026-12-08

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CborValue, CreatePrinterEndpointInput, CreatePrinterPoolInput,
    CreateTemplateCommitInput, CreateTemplateInput, EdgeEvent, EdgeServer, EdgeServerConfig,
    EdgeStore, EdgeStoreConfig, SystemClock, decode_deterministic_cbor,
};
use zetik_gs1::{DecodedEpc, Epc96, decode_epc96};
use zetik_spool::{PoolRole, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle};

fn sgtin96_label_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc79",
        "canvas": {
            "width_um": 100_000,
            "height_um": 50_000,
            "corner_radius_um": 0,
            "gap_um": 3_000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "variables": {
            "gtin": { "type": "gs1_gtin14" }
        },
        "layers": [
            {
                "type": "rich_text",
                "layer_id": "serial-text",
                "x_um": 4_000,
                "y_um": 4_000,
                "width_um": 92_000,
                "height_um": 12_000,
                "rotation": 0,
                "text_expr": "serial",
                "font_family": "sans",
                "font_size_um": 3_000,
                "align": "left"
            }
        ],
        "rfid": {
            "scheme": "sgtin_96",
            "gs1_company_prefix": "0614141",
            "serial_expr": "serial",
            "verify_after_write": true,
            "void_pattern_on_fail": false,
            "filter_value": 3
        }
    }))
    .expect("serialize IR")
}

async fn post_json(
    addr: SocketAddr,
    path: &str,
    auth: &str,
    idem: &str,
    body: &str,
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: {auth}\r\nIdempotency-Key: {idem}\r\nContent-Length: {}\r\n\r\n{body}",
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

fn cbor_field<'a>(map: &'a CborValue, key: &str) -> Option<&'a CborValue> {
    let CborValue::Map(entries) = map else {
        panic!("expected CBOR map, got {map:?}");
    };
    entries.get(key)
}

async fn spawn_edge() -> (tempfile::TempDir, EdgeStore, VirtualPrinterHandle, String) {
    let dir = tempdir().expect("tempdir");
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[79_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        Arc::new(SystemClock),
    )
    .expect("store");
    let print_key = store
        .create_api_key("rfid-line", ApiKeyScope::Print, None, "test-bootstrap")
        .expect("print key");
    // Ephemeral ports: both tests in this binary run in parallel.
    let loopback_any = SocketAddr::from(([127, 0, 0, 1], 0));
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("RFID-ZT411")
            .with_rfid_tid_seed(0x1234_5678)
            .with_tcp_bind(loopback_any)
            .with_snmp_bind(loopback_any),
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
            id: Some("tpl-item".to_owned()),
            tenant_id: "local".to_owned(),
            slug: "item-sgtin96".to_owned(),
            name: "Item SGTIN-96".to_owned(),
            description: "Item label with SGTIN-96 RFID inlay".to_owned(),
        })
        .expect("create template");
    store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("commit-item-v1".to_owned()),
            template_id: "tpl-item".to_owned(),
            parent_commit_id: None,
            ir_payload: sgtin96_label_ir_json(),
            author_id: "admin".to_owned(),
            commit_message: "SGTIN-96 RFID item".to_owned(),
            activate: true,
        })
        .expect("create commit");
    (dir, store, printer, format!("Bearer {}", print_key.api_key))
}

#[tokio::test]
async fn sgtin96_labels_are_encoded_verified_and_sealed() {
    // GS1 TDS 2.3 example `urn:epc:tag:sgtin-96:3.0614141.812345.6789` and its successor.
    const EXPECTED_EPCS: [&str; 2] = ["3074257BF7194E4000001A85", "3074257BF7194E4000001A86"];
    const SERIALS: [&str; 2] = ["6789", "6790"];

    let (_dir, store, printer, auth) = spawn_edge().await;
    let server = EdgeServer::new(
        store.clone(),
        Arc::new(SystemClock),
        EdgeServerConfig::default(),
    )
    .expect("server");
    let mut events = server.subscribe_events();
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    for (idx, serial) in SERIALS.iter().enumerate() {
        let body = format!(
            r#"{{"pool_id":"pool-rfid","template_commit_id":"commit-item-v1","variables":{{"gtin":"80614141123458","serial":"{serial}"}}}}"#
        );
        let (status, resp) =
            post_json(addr, "/api/v1/print", &auth, &format!("sgtin-{idx}"), &body).await;
        assert_eq!(status, 201, "print response: {resp}");
    }

    let tags = printer.encoded_tags().await;
    let written: Vec<&str> = tags.iter().map(|t| t.epc_hex.as_str()).collect();
    assert_eq!(written, EXPECTED_EPCS);
    for (tag, serial) in tags.iter().zip(SERIALS) {
        let epc: Epc96 = tag.epc_hex.parse().expect("EPC hex");
        let Ok(DecodedEpc::Sgtin96(decoded)) = decode_epc96(epc) else {
            panic!("tag {} is not an SGTIN-96 EPC", tag.epc_hex);
        };
        assert_eq!(decoded.gtin(), "80614141123458");
        assert_eq!(decoded.serial().to_string(), serial);
    }

    let entries = store.read_ledger_entries(1, 64).expect("read ledger");
    let print_events: Vec<_> = entries
        .iter()
        .filter(|e| e.event_type == "PRINT_COMPLETED")
        .collect();
    assert_eq!(print_events.len(), SERIALS.len());
    for (entry, expected_epc) in print_events.iter().zip(EXPECTED_EPCS) {
        let payload = decode_deterministic_cbor(&entry.payload_cbor).expect("decode payload");
        let Some(CborValue::Array(rfid)) = cbor_field(&payload, "rfid") else {
            panic!("rfid block must be an array");
        };
        let tag = &rfid[0];
        assert_eq!(
            cbor_field(tag, "epc"),
            Some(&CborValue::Text(expected_epc.to_owned()))
        );
        assert_eq!(cbor_field(tag, "sscc"), None, "SGTIN tags carry no SSCC");
        assert!(cbor_field(tag, "tid").is_some());
    }
    store.verify_ledger(None).expect("ledger chain verifies");

    let mut seen = Vec::new();
    while seen.len() < SERIALS.len() {
        let evt = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("job_completed event in time")
            .expect("event channel open");
        if let EdgeEvent::JobCompleted { rfid, .. } = evt {
            seen.extend(rfid);
        }
    }
    assert!(seen.iter().all(|t| t.sscc.is_none() && t.tid_hex.is_some()));

    handle.shutdown().await;
}

#[tokio::test]
async fn sgtin96_serial_with_a_leading_zero_is_rejected_before_printing() {
    let (_dir, store, printer, auth) = spawn_edge().await;
    let server =
        EdgeServer::new(store, Arc::new(SystemClock), EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let body = r#"{"pool_id":"pool-rfid","template_commit_id":"commit-item-v1","variables":{"gtin":"80614141123458","serial":"0042"}}"#;
    let (status, resp) = post_json(
        handle.local_addr(),
        "/api/v1/print",
        &auth,
        "sgtin-bad",
        body,
    )
    .await;

    assert_eq!(status, 400, "print response: {resp}");
    assert!(resp.contains("serial_leading_zero"), "{resp}");
    assert_eq!(
        printer.encoded_tags().await.len(),
        0,
        "no tag may be encoded"
    );

    handle.shutdown().await;
}
