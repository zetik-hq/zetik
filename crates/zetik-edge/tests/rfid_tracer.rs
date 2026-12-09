//! SSCC-96 RFID read-after-write tracer bullet on a virtual ZPL printer (issue #78).

// Rust guideline compliant 2026-12-09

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
    EdgeStore, EdgeStoreConfig, RfidDecision, RfidPendingDecision, RfidReadBackStatus,
    RfidTagRecord, RfidVoidReason, SystemClock, decode_deterministic_cbor,
};
use zetik_gs1::{DecodedEpc, Epc96, decode_epc96};
use zetik_spool::{PoolRole, VirtualPrinter, VirtualPrinterConfig};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn rfid_public_types_are_send_and_sync() {
    assert_send_sync::<RfidTagRecord>();
    assert_send_sync::<RfidReadBackStatus>();
    assert_send_sync::<RfidVoidReason>();
    assert_send_sync::<RfidDecision>();
    assert_send_sync::<RfidPendingDecision>();
}

fn sscc96_label_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc78",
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
        "layers": [
            {
                "type": "rich_text",
                "layer_id": "sscc-text",
                "x_um": 4_000,
                "y_um": 4_000,
                "width_um": 92_000,
                "height_um": 12_000,
                "rotation": 0,
                "text_expr": "sscc",
                "font_family": "sans",
                "font_size_um": 3_000,
                "align": "left"
            }
        ],
        "rfid": {
            "scheme": "sscc_96",
            "gs1_company_prefix": "0614141",
            "serial_expr": "sscc",
            "verify_after_write": true,
            "void_pattern_on_fail": true,
            "filter_value": 2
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

fn cbor_field<'a>(map: &'a CborValue, key: &str) -> &'a CborValue {
    let CborValue::Map(entries) = map else {
        panic!("expected CBOR map, got {map:?}");
    };
    entries
        .get(key)
        .unwrap_or_else(|| panic!("missing CBOR field `{key}`"))
}

fn cbor_text(value: &CborValue) -> &str {
    let CborValue::Text(text) = value else {
        panic!("expected CBOR text, got {value:?}");
    };
    text
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end tracer bullet asserts printer, ledger and event outputs"
)]
async fn sscc96_labels_are_verified_and_sealed_with_rfid_block() {
    const EXPECTED_SSCCS: [&str; 3] = [
        "006141410000000012",
        "006141410000000029",
        "006141410000000036",
    ];
    const EXPECTED_TIDS: [&str; 3] = ["E280116012345678", "E280116012345679", "E28011601234567A"];

    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[78_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let print_key = store
        .create_api_key("rfid-line", ApiKeyScope::Print, None, "test-bootstrap")
        .expect("print key");
    let auth = format!("Bearer {}", print_key.api_key);

    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("RFID-ZT411")
            .with_tcp_bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .with_snmp_bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .with_rfid_tid_seed(0x1234_5678),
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
            id: Some("tpl-pallet".to_owned()),
            tenant_id: "local".to_owned(),
            slug: "pallet-sscc96".to_owned(),
            name: "Pallet SSCC-96".to_owned(),
            description: "Pallet label with SSCC-96 RFID inlay".to_owned(),
        })
        .expect("create template");
    store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("commit-pallet-v1".to_owned()),
            template_id: "tpl-pallet".to_owned(),
            parent_commit_id: None,
            ir_payload: sscc96_label_ir_json(),
            author_id: "admin".to_owned(),
            commit_message: "SSCC-96 RFID pallet".to_owned(),
            activate: true,
        })
        .expect("create commit");

    let server =
        EdgeServer::new(store.clone(), clock, EdgeServerConfig::default()).expect("server");
    let mut events = server.subscribe_events();
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let body = r#"{"pool_id":"pool-rfid","template_commit_id":"commit-pallet-v1","variables":{}}"#;
    for idx in 0..EXPECTED_SSCCS.len() {
        let (status, resp) = post_json(
            addr,
            "/api/v1/print",
            &auth,
            &format!("rfid-job-{idx}"),
            body,
        )
        .await;
        assert_eq!(status, 201, "print response: {resp}");
    }

    // The printer encoded one tag per label, each carrying the next contiguous SSCC.
    let tags = printer.encoded_tags().await;
    assert_eq!(tags.len(), EXPECTED_SSCCS.len());
    // Header 0x31, filter 2, partition 5, prefix 0614141, serial 1 (GS1 TDS 2.3).
    assert_eq!(tags[0].epc_hex, "3154257BF400000001000000");
    for ((tag, expected_sscc), expected_tid) in tags.iter().zip(EXPECTED_SSCCS).zip(EXPECTED_TIDS) {
        let epc: Epc96 = tag.epc_hex.parse().expect("EPC hex");
        let Ok(DecodedEpc::Sscc96(decoded)) = decode_epc96(epc) else {
            panic!("tag {} is not an SSCC-96 EPC", tag.epc_hex);
        };
        assert_eq!(decoded.sscc(), expected_sscc);
        assert_eq!(decoded.filter(), 2);
        assert_eq!(tag.tid_hex, expected_tid);
    }

    // Each print event in the ledger carries the verified `rfid` block.
    let entries = store.read_ledger_entries(1, 64).expect("read ledger");
    let print_events: Vec<_> = entries
        .iter()
        .filter(|e| e.event_type == "PRINT_COMPLETED")
        .collect();
    assert_eq!(print_events.len(), EXPECTED_SSCCS.len());
    for (idx, entry) in print_events.iter().enumerate() {
        let payload = decode_deterministic_cbor(&entry.payload_cbor).expect("decode payload");
        let CborValue::Array(rfid) = cbor_field(&payload, "rfid") else {
            panic!("rfid block must be an array");
        };
        assert_eq!(rfid.len(), 1);
        let tag = &rfid[0];
        assert_eq!(cbor_text(cbor_field(tag, "sscc")), EXPECTED_SSCCS[idx]);
        assert_eq!(cbor_text(cbor_field(tag, "epc")), tags[idx].epc_hex);
        assert_eq!(cbor_text(cbor_field(tag, "tid")), EXPECTED_TIDS[idx]);
        assert_eq!(cbor_field(tag, "attempts"), &CborValue::Unsigned(1));
    }
    store.verify_ledger(None).expect("ledger chain verifies");

    // The live `job_completed` events expose the same tags to subscribers.
    let mut seen = Vec::new();
    while seen.len() < EXPECTED_SSCCS.len() {
        let evt = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("job_completed event in time")
            .expect("event channel open");
        if let EdgeEvent::JobCompleted { rfid, .. } = evt {
            seen.extend(rfid);
        }
    }
    let seen_ssccs: Vec<&str> = seen.iter().filter_map(|t| t.sscc.as_deref()).collect();
    assert_eq!(seen_ssccs, EXPECTED_SSCCS);
    assert!(seen.iter().all(|t| t.attempts == 1 && t.tid_hex.is_some()));

    handle.shutdown().await;
}
