//! Dead-chip handling: `VOID_RFID` rows, same-serial re-issue and counters (issue #80).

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
    EdgeStore, EdgeStoreConfig, PRINT_PAUSED_EVENT_TYPE, PrintJobResponse, SystemClock,
    VOID_RFID_EVENT_TYPE, decode_deterministic_cbor,
};
use zetik_spool::{FaultKind, PoolRole, VirtualPrinter, VirtualPrinterConfig};

const EXPECTED_SSCCS: [&str; 3] = [
    "006141410000000012",
    "006141410000000029",
    "006141410000000036",
];

fn sscc96_label_ir_json(verify_after_write: bool) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc80",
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
            "verify_after_write": verify_after_write,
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

fn cbor_field<'a>(map: &'a CborValue, key: &str) -> Option<&'a CborValue> {
    let CborValue::Map(entries) = map else {
        panic!("expected CBOR map, got {map:?}");
    };
    entries.get(key)
}

fn cbor_text<'a>(map: &'a CborValue, key: &str) -> &'a str {
    match cbor_field(map, key) {
        Some(CborValue::Text(text)) => text,
        other => panic!("expected CBOR text at `{key}`, got {other:?}"),
    }
}

struct Rig {
    store: EdgeStore,
    printer: zetik_spool::VirtualPrinterHandle,
    server: EdgeServer,
    auth: String,
    _dir: tempfile::TempDir,
}

async fn rig() -> Rig {
    rig_with(true).await
}

async fn rig_with(verify_after_write: bool) -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[80_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let print_key = store
        .create_api_key("rfid-line", ApiKeyScope::Print, None, "test-bootstrap")
        .expect("print key");
    let loopback_any_port = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("RFID-ZT411")
            .with_rfid_tid_seed(0x1234_5678)
            .with_tcp_bind(loopback_any_port)
            .with_snmp_bind(loopback_any_port),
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
            ir_payload: sscc96_label_ir_json(verify_after_write),
            author_id: "admin".to_owned(),
            commit_message: "SSCC-96 RFID pallet".to_owned(),
            activate: true,
        })
        .expect("create commit");
    let server =
        EdgeServer::new(store.clone(), clock, EdgeServerConfig::default()).expect("server");
    Rig {
        store,
        printer,
        server,
        auth: format!("Bearer {}", print_key.api_key),
        _dir: dir,
    }
}

const BODY: &str = r#"{"pool_id":"pool-rfid","template_commit_id":"commit-pallet-v1","variables":{},"quantity":3}"#;

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end scenario asserts printer, ledger, counters and events"
)]
async fn dead_chip_is_voided_and_its_serial_reissued_on_the_next_tag() {
    let rig = rig().await;
    rig.printer
        .schedule_fault_at_label(1, FaultKind::DeadChip)
        .await;
    let mut events = rig.server.subscribe_events();
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, body) = post_json(
        handle.local_addr(),
        "/api/v1/print",
        &rig.auth,
        "dead-1",
        BODY,
    )
    .await;
    assert_eq!(status, 201, "print response: {body}");
    let resp: PrintJobResponse = serde_json::from_str(&body).expect("print response JSON");

    // The job count covers verified tags only; the VOID counter is separate.
    assert_eq!(resp.total_labels, 3);
    assert_eq!(resp.void_count, 1);
    // The printer fed four physical labels: three verified plus one voided.
    assert_eq!(rig.printer.printed_count().await, 4);
    assert_eq!(rig.printer.voided_labels().await.len(), 1);

    // Verified tags carry contiguous SSCCs with no gap and no duplicate.
    let tags = rig.printer.encoded_tags().await;
    let ssccs: Vec<String> = tags
        .iter()
        .map(|tag| {
            let epc: zetik_gs1::Epc96 = tag.epc_hex.parse().expect("EPC hex");
            let Ok(zetik_gs1::DecodedEpc::Sscc96(decoded)) = zetik_gs1::decode_epc96(epc) else {
                panic!("tag {} is not SSCC-96", tag.epc_hex);
            };
            decoded.sscc().clone()
        })
        .collect();
    assert_eq!(ssccs, EXPECTED_SSCCS);

    // Exactly one VOID_RFID row, naming the serial that the next tag re-used.
    let entries = rig.store.read_ledger_entries(1, 64).expect("read ledger");
    let voids: Vec<_> = entries
        .iter()
        .filter(|e| e.event_type == VOID_RFID_EVENT_TYPE)
        .collect();
    assert_eq!(voids.len(), 1);
    assert_eq!(voids[0].job_id.as_deref(), Some(resp.job_id.as_str()));
    let void = decode_deterministic_cbor(&voids[0].payload_cbor).expect("decode void");
    assert_eq!(cbor_text(&void, "sscc"), EXPECTED_SSCCS[1]);
    assert_eq!(cbor_text(&void, "intended_epc"), tags[1].epc_hex);
    assert_eq!(cbor_text(&void, "reason"), "no_read_back");
    assert_eq!(cbor_field(&void, "attempt"), Some(&CborValue::Unsigned(1)));
    assert_eq!(cbor_field(&void, "sequence"), Some(&CborValue::Unsigned(1)));
    assert_eq!(cbor_field(&void, "read_back_epc"), None);

    // The sealed print event counts verified tags and records the retry.
    let completed: Vec<_> = entries
        .iter()
        .filter(|e| e.event_type == "PRINT_COMPLETED")
        .collect();
    assert_eq!(completed.len(), 1);
    let payload = decode_deterministic_cbor(&completed[0].payload_cbor).expect("decode payload");
    assert_eq!(
        cbor_field(&payload, "printed_count"),
        Some(&CborValue::Unsigned(3))
    );
    assert_eq!(
        cbor_field(&payload, "void_count"),
        Some(&CborValue::Unsigned(1))
    );
    let Some(CborValue::Array(rfid)) = cbor_field(&payload, "rfid") else {
        panic!("rfid block must be an array");
    };
    let attempts: Vec<_> = rfid
        .iter()
        .map(|tag| cbor_field(tag, "attempts").cloned())
        .collect();
    assert_eq!(
        attempts,
        [
            Some(CborValue::Unsigned(1)),
            Some(CborValue::Unsigned(2)),
            Some(CborValue::Unsigned(1)),
        ]
    );
    rig.store
        .verify_ledger(None)
        .expect("ledger chain verifies");

    // The job record exposes both counters.
    let job = rig
        .store
        .get_print_job(&resp.job_id)
        .expect("get job")
        .expect("job exists");
    assert_eq!(job.printed_count, 3);
    assert_eq!(job.void_count, 1);

    // Subscribers see the VOID live, then the completed job with its counter.
    let mut voided = Vec::new();
    loop {
        let evt = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("event in time")
            .expect("event channel open");
        match evt {
            EdgeEvent::RfidVoided {
                sscc, void_count, ..
            } => voided.push((sscc, void_count)),
            EdgeEvent::JobCompleted {
                total_labels,
                void_count,
                ..
            } => {
                assert_eq!(total_labels, 3);
                assert_eq!(void_count, 1);
                break;
            }
            _ => {}
        }
    }
    assert_eq!(voided, [(Some(EXPECTED_SSCCS[1].to_owned()), 1)]);

    handle.shutdown().await;
}

#[tokio::test]
async fn weak_write_void_records_the_read_back_epc() {
    let rig = rig().await;
    rig.printer
        .schedule_fault_at_label(0, FaultKind::WeakWrite)
        .await;
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, body) = post_json(
        handle.local_addr(),
        "/api/v1/print",
        &rig.auth,
        "weak-1",
        BODY,
    )
    .await;
    assert_eq!(status, 201, "print response: {body}");

    let entries = rig.store.read_ledger_entries(1, 64).expect("read ledger");
    let voids: Vec<_> = entries
        .iter()
        .filter(|e| e.event_type == VOID_RFID_EVENT_TYPE)
        .collect();
    assert_eq!(voids.len(), 1);
    let void = decode_deterministic_cbor(&voids[0].payload_cbor).expect("decode void");
    assert_eq!(cbor_text(&void, "sscc"), EXPECTED_SSCCS[0]);
    assert_eq!(cbor_text(&void, "reason"), "epc_mismatch");
    assert_eq!(cbor_text(&void, "intended_epc"), "3154257BF400000001000000");
    assert_eq!(
        cbor_text(&void, "read_back_epc"),
        "3154257BF40000000100FFFF"
    );
    rig.store
        .verify_ledger(None)
        .expect("ledger chain verifies");

    handle.shutdown().await;
}

/// Decodes the SSCC of every tag the printer encoded, in print order.
async fn encoded_ssccs(printer: &zetik_spool::VirtualPrinterHandle) -> Vec<String> {
    printer
        .encoded_tags()
        .await
        .iter()
        .map(|tag| {
            let epc: zetik_gs1::Epc96 = tag.epc_hex.parse().expect("EPC hex");
            let Ok(zetik_gs1::DecodedEpc::Sscc96(decoded)) = zetik_gs1::decode_epc96(epc) else {
                panic!("tag {} is not SSCC-96", tag.epc_hex);
            };
            decoded.sscc().clone()
        })
        .collect()
}

#[tokio::test]
async fn zpl_reads_back_every_tag_even_when_verify_after_write_is_off() {
    let rig = rig_with(false).await;
    rig.printer
        .schedule_fault_at_label(1, FaultKind::DeadChip)
        .await;
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, body) = post_json(
        handle.local_addr(),
        "/api/v1/print",
        &rig.auth,
        "no-verify-1",
        BODY,
    )
    .await;
    assert_eq!(status, 201, "print response: {body}");
    let resp: PrintJobResponse = serde_json::from_str(&body).expect("print response JSON");

    // Read-back is mandatory on ZPL2: the dead chip is voided and its serial
    // goes on the next label, whatever the template's flag says.
    assert_eq!(resp.total_labels, 3);
    assert_eq!(resp.void_count, 1);
    assert_eq!(rig.printer.printed_count().await, 4);
    assert_eq!(encoded_ssccs(&rig.printer).await, EXPECTED_SSCCS);

    handle.shutdown().await;
}

#[tokio::test]
async fn paused_job_returns_its_unprinted_serials_to_the_pool() {
    let rig = rig().await;
    for label in 1..=3 {
        rig.printer
            .schedule_fault_at_label(label, FaultKind::DeadChip)
            .await;
    }
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, body) = post_json(
        handle.local_addr(),
        "/api/v1/print",
        &rig.auth,
        "pause-1",
        BODY,
    )
    .await;
    assert_eq!(status, 409, "print response: {body}");
    assert_eq!(encoded_ssccs(&rig.printer).await, EXPECTED_SSCCS[..1]);

    // The next job starts at the first serial no tag carries: no SSCC is lost.
    let (status, body) = post_json(
        handle.local_addr(),
        "/api/v1/print",
        &rig.auth,
        "pause-2",
        BODY,
    )
    .await;
    assert_eq!(status, 201, "print response: {body}");
    assert_eq!(
        encoded_ssccs(&rig.printer).await,
        [
            EXPECTED_SSCCS[0],
            EXPECTED_SSCCS[1],
            EXPECTED_SSCCS[2],
            "006141410000000043",
        ]
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn paused_job_seals_the_tags_it_verified_before_the_pause() {
    let rig = rig().await;
    for label in 1..=3 {
        rig.printer
            .schedule_fault_at_label(label, FaultKind::DeadChip)
            .await;
    }
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, body) = post_json(
        handle.local_addr(),
        "/api/v1/print",
        &rig.auth,
        "pause-seal",
        BODY,
    )
    .await;
    assert_eq!(status, 409, "print response: {body}");

    let entries = rig.store.read_ledger_entries(1, 64).expect("read ledger");
    let paused: Vec<_> = entries
        .iter()
        .filter(|e| e.event_type == PRINT_PAUSED_EVENT_TYPE)
        .collect();
    assert_eq!(
        paused.len(),
        1,
        "one PRINT_PAUSED row seals the verified tags"
    );
    let job_id = paused[0].job_id.clone().expect("paused row names the job");
    let payload = decode_deterministic_cbor(&paused[0].payload_cbor).expect("decode paused");
    assert_eq!(
        cbor_field(&payload, "printed_count"),
        Some(&CborValue::Unsigned(1))
    );
    assert_eq!(
        cbor_field(&payload, "void_count"),
        Some(&CborValue::Unsigned(3))
    );
    let Some(CborValue::Array(tags)) = cbor_field(&payload, "rfid") else {
        panic!("PRINT_PAUSED must carry an rfid array: {payload:?}");
    };
    assert_eq!(tags.len(), 1);
    assert_eq!(cbor_text(&tags[0], "sscc"), EXPECTED_SSCCS[0]);

    let job = rig
        .store
        .get_print_job(&job_id)
        .expect("read job")
        .expect("job exists");
    assert_eq!(job.status, "PAUSED");
    assert_eq!(job.printed_count, 1);
    rig.store
        .verify_ledger(None)
        .expect("ledger chain verifies");

    handle.shutdown().await;
}

#[tokio::test]
async fn three_consecutive_voids_pause_the_job_without_an_rfid_backup() {
    let rig = rig().await;
    rig.printer.inject_fault(FaultKind::DeadChip).await;
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, body) = post_json(
        handle.local_addr(),
        "/api/v1/print",
        &rig.auth,
        "dead-3",
        BODY,
    )
    .await;
    assert_eq!(status, 409, "print response: {body}");
    assert_eq!(rig.printer.printed_count().await, 3);

    let entries = rig.store.read_ledger_entries(1, 64).expect("read ledger");
    let voids: Vec<_> = entries
        .iter()
        .filter(|e| e.event_type == VOID_RFID_EVENT_TYPE)
        .map(|e| decode_deterministic_cbor(&e.payload_cbor).expect("decode void"))
        .collect();
    assert_eq!(voids.len(), 3);
    for (attempt, void) in (1_u64..).zip(&voids) {
        assert_eq!(cbor_text(void, "sscc"), EXPECTED_SSCCS[0]);
        assert_eq!(
            cbor_field(void, "attempt"),
            Some(&CborValue::Unsigned(attempt))
        );
    }
    let job_id = entries
        .iter()
        .find(|e| e.event_type == VOID_RFID_EVENT_TYPE)
        .and_then(|e| e.job_id.clone())
        .expect("void row carries the job id");
    let job = rig
        .store
        .get_print_job(&job_id)
        .expect("read job")
        .expect("job exists");
    assert_eq!(job.status, "PAUSED");
    rig.store
        .verify_ledger(None)
        .expect("ledger chain verifies");

    handle.shutdown().await;
}
