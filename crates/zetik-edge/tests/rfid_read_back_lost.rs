//! Lost read-back reconciliation from the printer `~RV` counters (issue #83).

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
    EdgeServerHandle, EdgeStore, EdgeStoreConfig, LedgerEntry, PrintJobResponse,
    RFID_RECONCILIATION_DECIDED_EVENT_TYPE, RFID_RECONCILIATION_REQUIRED_EVENT_TYPE, SystemClock,
    VOID_RFID_EVENT_TYPE, decode_deterministic_cbor,
};
use zetik_spool::{FaultKind, PoolRole, RfidCounters, VirtualPrinter, VirtualPrinterConfig};

/// Golden ZPL II stream with one SSCC-96 write and an `^HV` read-back.
const OUT_OF_BAND_LABEL: &str =
    include_str!("../../zetik-backends/tests/golden/rfid/sscc96_zpl2.zpl");

const BODY: &str = r#"{"pool_id":"pool-rfid","template_commit_id":"commit-pallet-v1","variables":{},"quantity":3}"#;

fn sscc96_label_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc83",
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

fn rows<'a>(entries: &'a [LedgerEntry], event_type: &str) -> Vec<&'a LedgerEntry> {
    entries
        .iter()
        .filter(|e| e.event_type == event_type)
        .collect()
}

/// Returns the `rfid` array of the single `PRINT_COMPLETED` row for `job_id`.
fn completed_tags(entries: &[LedgerEntry], job_id: &str) -> (CborValue, Vec<CborValue>) {
    let completed: Vec<_> = entries
        .iter()
        .filter(|e| e.event_type == "PRINT_COMPLETED" && e.job_id.as_deref() == Some(job_id))
        .collect();
    assert_eq!(completed.len(), 1);
    let payload = decode_deterministic_cbor(&completed[0].payload_cbor).expect("decode payload");
    let Some(CborValue::Array(rfid)) = cbor_field(&payload, "rfid") else {
        panic!("rfid block must be an array");
    };
    let rfid = rfid.clone();
    (payload, rfid)
}

struct Rig {
    store: EdgeStore,
    printer: zetik_spool::VirtualPrinterHandle,
    server: EdgeServer,
    auth: String,
    station_auth: String,
    _dir: tempfile::TempDir,
}

async fn rig() -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[83_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let print_key = store
        .create_api_key("rfid-line", ApiKeyScope::Print, None, "test-bootstrap")
        .expect("print key");
    let station_key = store
        .create_api_key("station-1", ApiKeyScope::Station, None, "test-bootstrap")
        .expect("station key");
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
            ir_payload: sscc96_label_ir_json(),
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
        station_auth: format!("Bearer {}", station_key.api_key),
        _dir: dir,
    }
}

async fn spawn(rig: &Rig) -> EdgeServerHandle {
    rig.server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn")
}

async fn print_job(rig: &Rig, handle: &EdgeServerHandle, idem: &str) -> PrintJobResponse {
    let (status, body) =
        post_json(handle.local_addr(), "/api/v1/print", &rig.auth, idem, BODY).await;
    assert_eq!(status, 201, "print response: {body}");
    serde_json::from_str(&body).expect("print response JSON")
}

/// Encodes one RFID tag behind the edge's back, as a manual reprint from the panel would.
async fn print_out_of_band(rig: &Rig) {
    let mut stream = TcpStream::connect(rig.printer.tcp_addr())
        .await
        .expect("connect printer");
    let request = format!("{OUT_OF_BAND_LABEL}~HS");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write label");
    // The `~HS` reply is three STX..ETX frames.
    let mut etx_seen = 0_usize;
    let mut buf = [0_u8; 512];
    while etx_seen < 3 {
        let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
            .await
            .expect("printer reply in time")
            .expect("read reply");
        assert_ne!(n, 0, "printer closed the socket");
        for &byte in &buf[..n] {
            if byte == 0x03 {
                etx_seen += 1;
            }
        }
    }
}

/// Decoded SSCC of each SSCC-96 tag the printer encoded, from physical label `from` on.
async fn encoded_ssccs(rig: &Rig, from: usize) -> Vec<String> {
    rig.printer
        .encoded_tags()
        .await
        .iter()
        .skip(from)
        .map(|tag| {
            let epc: zetik_gs1::Epc96 = tag.epc_hex.parse().expect("EPC hex");
            match zetik_gs1::decode_epc96(epc) {
                Ok(zetik_gs1::DecodedEpc::Sscc96(decoded)) => decoded.sscc().clone(),
                _ => panic!("tag {} is not SSCC-96", tag.epc_hex),
            }
        })
        .collect()
}

#[tokio::test]
async fn lost_read_back_with_one_more_valid_tag_confirms_the_serial() {
    let rig = rig().await;
    rig.printer
        .schedule_fault_at_label(1, FaultKind::ReadBackLost)
        .await;
    let handle = spawn(&rig).await;

    let resp = print_job(&rig, &handle, "lost-valid").await;

    // The tag was encoded; the printer counted it valid, so no VOID and no re-issue.
    assert_eq!(resp.total_labels, 3);
    assert_eq!(resp.void_count, 0);
    assert_eq!(rig.printer.printed_count().await, 3);
    assert_eq!(
        rig.printer.rfid_counters().await,
        RfidCounters { valid: 3, void: 0 }
    );

    let entries = rig.store.read_ledger_entries(1, 64).expect("read ledger");
    assert_eq!(rows(&entries, VOID_RFID_EVENT_TYPE).len(), 0);
    assert_eq!(
        rows(&entries, RFID_RECONCILIATION_REQUIRED_EVENT_TYPE).len(),
        0
    );
    let (_, rfid) = completed_tags(&entries, &resp.job_id);
    let read_backs: Vec<_> = rfid
        .iter()
        .map(|tag| cbor_field(tag, "read_back").cloned())
        .collect();
    assert_eq!(
        read_backs,
        [None, Some(CborValue::Text("missing".to_owned())), None]
    );
    assert!(cbor_field(&rfid[0], "tid").is_some());
    assert_eq!(
        cbor_field(&rfid[1], "tid"),
        None,
        "a lost read-back has no TID"
    );
    let ssccs: Vec<_> = rfid
        .iter()
        .map(|t| cbor_text(t, "sscc").to_owned())
        .collect();
    assert_eq!(ssccs, encoded_ssccs(&rig, 0).await);
    rig.store
        .verify_ledger(None)
        .expect("ledger chain verifies");

    handle.shutdown().await;
}

#[tokio::test]
async fn lost_read_back_with_one_more_void_reissues_the_serial() {
    let rig = rig().await;
    rig.printer
        .schedule_fault_at_label(1, FaultKind::DeadChip)
        .await;
    let handle = spawn(&rig).await;

    let resp = print_job(&rig, &handle, "lost-void").await;

    assert_eq!(resp.total_labels, 3);
    assert_eq!(resp.void_count, 1);
    assert_eq!(
        rig.printer.rfid_counters().await,
        RfidCounters { valid: 3, void: 1 }
    );
    let entries = rig.store.read_ledger_entries(1, 64).expect("read ledger");
    let voids = rows(&entries, VOID_RFID_EVENT_TYPE);
    assert_eq!(voids.len(), 1);
    let void = decode_deterministic_cbor(&voids[0].payload_cbor).expect("decode void");
    assert_eq!(cbor_text(&void, "reason"), "no_read_back");
    assert_eq!(
        rows(&entries, RFID_RECONCILIATION_REQUIRED_EVENT_TYPE).len(),
        0
    );
    let (_, rfid) = completed_tags(&entries, &resp.job_id);
    let ssccs: Vec<_> = rfid
        .iter()
        .map(|t| cbor_text(t, "sscc").to_owned())
        .collect();
    assert_eq!(ssccs, encoded_ssccs(&rig, 0).await);

    handle.shutdown().await;
}

/// Runs job 1, prints one tag out of band, then starts job 2 with a lost read-back.
///
/// Returns the decision id and the pending job 2 request.
async fn pause_on_unexplained_difference(
    rig: &Rig,
    handle: &EdgeServerHandle,
) -> (String, tokio::task::JoinHandle<(u16, String)>) {
    let _ = print_job(rig, handle, "baseline").await;
    print_out_of_band(rig).await;
    // Physical labels 0..=2 went to job 1 and label 3 out of band.
    rig.printer
        .schedule_fault_at_label(4, FaultKind::ReadBackLost)
        .await;
    let mut events = rig.server.subscribe_events();
    let addr = handle.local_addr();
    let auth = rig.auth.clone();
    let job =
        tokio::spawn(async move { post_json(addr, "/api/v1/print", &auth, "paused", BODY).await });

    let decision_id = loop {
        let evt = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("reconciliation event in time")
            .expect("event channel open");
        if let EdgeEvent::RfidReconciliationRequired(pending) = evt {
            assert_eq!(pending.sequence, 0);
            assert_eq!(pending.expected, Some(RfidCounters { valid: 3, void: 0 }));
            assert_eq!(pending.observed, Some(RfidCounters { valid: 5, void: 0 }));
            break pending.decision_id;
        }
    };
    assert!(!job.is_finished(), "the job waits for the operator");

    let entries = rig.store.read_ledger_entries(1, 128).expect("read ledger");
    let required = rows(&entries, RFID_RECONCILIATION_REQUIRED_EVENT_TYPE);
    assert_eq!(required.len(), 1);
    let payload = decode_deterministic_cbor(&required[0].payload_cbor).expect("decode");
    assert_eq!(cbor_text(&payload, "decision_id"), decision_id);
    assert_eq!(cbor_text(&payload, "printer_id"), "printer-zt411r");
    (decision_id, job)
}

async fn decide(rig: &Rig, handle: &EdgeServerHandle, decision_id: &str, decision: &str) -> u16 {
    let (status, body) = post_json(
        handle.local_addr(),
        &format!("/api/v1/rfid/decisions/{decision_id}"),
        &rig.station_auth,
        &format!("decide-{decision_id}"),
        &format!(r#"{{"decision":"{decision}"}}"#),
    )
    .await;
    assert!(status == 200 || status == 404, "decision response: {body}");
    status
}

#[tokio::test]
async fn unexplained_difference_pauses_until_the_operator_confirms() {
    let rig = rig().await;
    let handle = spawn(&rig).await;
    let (decision_id, job) = pause_on_unexplained_difference(&rig, &handle).await;

    assert_eq!(decide(&rig, &handle, "rdec-unknown", "confirm").await, 404);
    assert_eq!(decide(&rig, &handle, &decision_id, "confirm").await, 200);

    let (status, body) = tokio::time::timeout(Duration::from_secs(10), job)
        .await
        .expect("job resumes")
        .expect("job task");
    assert_eq!(status, 201, "print response: {body}");
    let resp: PrintJobResponse = serde_json::from_str(&body).expect("print response JSON");
    assert_eq!(resp.total_labels, 3);
    assert_eq!(resp.void_count, 0);

    let entries = rig.store.read_ledger_entries(1, 128).expect("read ledger");
    let decided = rows(&entries, RFID_RECONCILIATION_DECIDED_EVENT_TYPE);
    assert_eq!(decided.len(), 1);
    let payload = decode_deterministic_cbor(&decided[0].payload_cbor).expect("decode");
    assert_eq!(cbor_text(&payload, "decision"), "confirm");
    assert_eq!(cbor_text(&payload, "decision_id"), decision_id);
    assert_eq!(decided[0].actor_id, "apikey:station-1");
    assert_eq!(rows(&entries, VOID_RFID_EVENT_TYPE).len(), 0);

    let (_, rfid) = completed_tags(&entries, &resp.job_id);
    assert_eq!(
        cbor_field(&rfid[0], "read_back"),
        Some(&CborValue::Text("missing".to_owned()))
    );
    let ssccs: Vec<_> = rfid
        .iter()
        .map(|t| cbor_text(t, "sscc").to_owned())
        .collect();
    assert_eq!(ssccs, encoded_ssccs(&rig, 4).await);
    rig.store
        .verify_ledger(None)
        .expect("ledger chain verifies");

    handle.shutdown().await;
}

#[tokio::test]
async fn unexplained_difference_voided_by_the_operator_reissues_the_serial() {
    let rig = rig().await;
    let handle = spawn(&rig).await;
    let (decision_id, job) = pause_on_unexplained_difference(&rig, &handle).await;

    assert_eq!(decide(&rig, &handle, &decision_id, "void").await, 200);

    let (status, body) = tokio::time::timeout(Duration::from_secs(10), job)
        .await
        .expect("job resumes")
        .expect("job task");
    assert_eq!(status, 201, "print response: {body}");
    let resp: PrintJobResponse = serde_json::from_str(&body).expect("print response JSON");
    assert_eq!(resp.total_labels, 3);
    assert_eq!(resp.void_count, 1);

    let entries = rig.store.read_ledger_entries(1, 128).expect("read ledger");
    let decided = rows(&entries, RFID_RECONCILIATION_DECIDED_EVENT_TYPE);
    assert_eq!(decided.len(), 1);
    let payload = decode_deterministic_cbor(&decided[0].payload_cbor).expect("decode");
    assert_eq!(cbor_text(&payload, "decision"), "void");
    let voids = rows(&entries, VOID_RFID_EVENT_TYPE);
    assert_eq!(voids.len(), 1);
    let void = decode_deterministic_cbor(&voids[0].payload_cbor).expect("decode void");
    assert_eq!(cbor_text(&void, "reason"), "operator_void");

    // The voided tag and its re-issue carry the same serial; the job range stays contiguous.
    let physical = encoded_ssccs(&rig, 4).await;
    assert_eq!(physical.len(), 4);
    assert_eq!(cbor_text(&void, "sscc"), physical[0]);
    let (_, rfid) = completed_tags(&entries, &resp.job_id);
    let ssccs: Vec<_> = rfid
        .iter()
        .map(|t| cbor_text(t, "sscc").to_owned())
        .collect();
    assert_eq!(ssccs, physical[1..]);
    assert_eq!(cbor_field(&rfid[0], "read_back"), None);

    handle.shutdown().await;
}
