//! End-to-end Edge restart tests for durable RFID `~RV` baselines and pending decisions (#90).

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests assert restart recovery invariants via expect"
)]

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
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
    RFID_RECONCILIATION_DECIDED_EVENT_TYPE, RFID_RECONCILIATION_REQUIRED_EVENT_TYPE,
    RfidDecisionStatus, RfidPendingDecision, SystemClock, VOID_RFID_EVENT_TYPE,
    decode_deterministic_cbor,
};
use zetik_spool::{FaultKind, PoolRole, RfidCounters, VirtualPrinter, VirtualPrinterConfig};

const OUT_OF_BAND_LABEL: &str =
    include_str!("../../zetik-backends/tests/golden/rfid/sscc96_zpl2.zpl");

const BODY: &str = r#"{"pool_id":"pool-rfid","template_commit_id":"commit-pallet-v1","variables":{},"quantity":3}"#;

fn sscc96_label_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc90",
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

fn signing_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[90_u8; 64]).expect("key")
}

async fn send_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    auth: &str,
    idem: Option<&str>,
    body: Option<&str>,
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let body_str = body.unwrap_or("");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nAuthorization: {auth}\r\n"
    );
    if let Some(key) = idem {
        let _ = write!(req, "Idempotency-Key: {key}\r\n");
    }
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        let _ = write!(req, "Content-Length: {}\r\n", body_str.len());
    }
    req.push_str("\r\n");
    req.push_str(body_str);
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write request");
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut raw))
        .await
        .expect("HTTP response in time")
        .expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, resp_body) = text.split_once("\r\n\r\n").expect("HTTP delimiter");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("HTTP status");
    (status, resp_body.to_owned())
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

fn completed_tags(entries: &[LedgerEntry], job_id: &str) -> Vec<CborValue> {
    let completed: Vec<_> = entries
        .iter()
        .filter(|e| e.event_type == "PRINT_COMPLETED" && e.job_id.as_deref() == Some(job_id))
        .collect();
    assert_eq!(
        completed.len(),
        1,
        "expected one PRINT_COMPLETED for {job_id}"
    );
    let payload = decode_deterministic_cbor(&completed[0].payload_cbor).expect("decode payload");
    let Some(CborValue::Array(rfid)) = cbor_field(&payload, "rfid") else {
        panic!("rfid block must be an array");
    };
    rfid.clone()
}

struct RestartRig {
    db_path: PathBuf,
    printer: zetik_spool::VirtualPrinterHandle,
    auth: String,
    station_auth: String,
    _dir: tempfile::TempDir,
}

impl RestartRig {
    async fn new() -> Self {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("edge-restart.db");
        let clock = Arc::new(SystemClock);
        let store = EdgeStore::open(&EdgeStoreConfig::new(&db_path), signing_key(), clock)
            .expect("open store");
        let print_key = store
            .create_api_key("rfid-line", ApiKeyScope::Print, None, "test-bootstrap")
            .expect("print key");
        let station_key = store
            .create_api_key("station-1", ApiKeyScope::Station, None, "test-bootstrap")
            .expect("station key");
        let loopback_any = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        let printer = VirtualPrinter::spawn(
            VirtualPrinterConfig::new("RFID-ZT411")
                .with_rfid_tid_seed(0x9090_1234)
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
        let _ = store.shutdown();
        Self {
            db_path,
            printer,
            auth: format!("Bearer {}", print_key.api_key),
            station_auth: format!("Bearer {}", station_key.api_key),
            _dir: dir,
        }
    }

    async fn start_edge(&self) -> (EdgeStore, EdgeServer, EdgeServerHandle) {
        let clock = Arc::new(SystemClock);
        let store = EdgeStore::open(
            &EdgeStoreConfig::new(&self.db_path),
            signing_key(),
            clock.clone(),
        )
        .expect("open store");
        let server = EdgeServer::new(store.clone(), clock, EdgeServerConfig::default())
            .expect("create server");
        let handle = server
            .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .expect("spawn server");
        (store, server, handle)
    }

    async fn print_out_of_band(&self) {
        let mut stream = TcpStream::connect(self.printer.tcp_addr())
            .await
            .expect("connect printer");
        let request = format!("{OUT_OF_BAND_LABEL}~HS");
        stream
            .write_all(request.as_bytes())
            .await
            .expect("write label");
        let mut etx_seen = 0_usize;
        let mut buf = [0_u8; 512];
        while etx_seen < 3 {
            let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
                .await
                .expect("printer reply in time")
                .expect("read reply");
            assert_ne!(n, 0, "printer closed socket");
            for &byte in &buf[..n] {
                if byte == 0x03 {
                    etx_seen += 1;
                }
            }
        }
    }

    async fn encoded_ssccs(&self, from: usize) -> Vec<String> {
        self.printer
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
}

async fn list_decisions(addr: SocketAddr, auth: &str) -> Vec<RfidPendingDecision> {
    let (status, body) = send_http(addr, "GET", "/api/v1/rfid/decisions", auth, None, None).await;
    assert_eq!(status, 200, "list decisions response: {body}");
    serde_json::from_str(&body).expect("decisions JSON")
}

async fn post_decision(addr: SocketAddr, auth: &str, decision_id: &str, decision: &str) -> u16 {
    let body = format!(r#"{{"decision":"{decision}"}}"#);
    let (status, resp_body) = send_http(
        addr,
        "POST",
        &format!("/api/v1/rfid/decisions/{decision_id}"),
        auth,
        Some(&format!("decide-{decision_id}")),
        Some(&body),
    )
    .await;
    assert!(
        status == 200 || status == 404 || status == 409,
        "unexpected decision status {status}: {resp_body}"
    );
    status
}

/// Triggers an unexplained lost read-back on job 2, then stops the Edge server cleanly.
async fn trigger_lost_read_back_and_stop_edge(rig: &RestartRig) -> RfidPendingDecision {
    let (store, server, handle) = rig.start_edge().await;
    let addr = handle.local_addr();

    // Job 1 establishes persisted ~RV baseline (valid = 3, void = 0).
    let (status, body) = send_http(
        addr,
        "POST",
        "/api/v1/print",
        &rig.auth,
        Some("job-1-baseline"),
        Some(BODY),
    )
    .await;
    assert_eq!(status, 201, "job 1 response: {body}");
    let _job1: PrintJobResponse = serde_json::from_str(&body).expect("job 1 JSON");

    // Out-of-band print advances printer valid counter to 4 behind Edge's back.
    rig.print_out_of_band().await;
    rig.printer
        .schedule_fault_at_label(4, FaultKind::ReadBackLost)
        .await;

    let mut events = server.subscribe_events();
    let auth = rig.auth.clone();
    let job_task = tokio::spawn(async move {
        send_http(
            addr,
            "POST",
            "/api/v1/print",
            &auth,
            Some("job-2-paused"),
            Some(BODY),
        )
        .await
    });

    let pending = loop {
        let evt = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("reconciliation event in time")
            .expect("event channel open");
        if let EdgeEvent::RfidReconciliationRequired(pending) = evt {
            break pending;
        }
    };
    assert_eq!(pending.sequence, 0);
    assert_eq!(pending.expected, Some(RfidCounters { valid: 3, void: 0 }));
    assert_eq!(pending.observed, Some(RfidCounters { valid: 5, void: 0 }));

    // Stop Edge server cleanly while the decision is still pending.
    handle.shutdown().await;
    let (detached_status, _) = tokio::time::timeout(Duration::from_secs(5), job_task)
        .await
        .expect("detached print request returns on shutdown")
        .expect("job task join");
    assert_eq!(detached_status, 503);
    let _ = store.shutdown();
    pending
}

#[tokio::test]
async fn restart_preserves_rv_baseline_and_detects_out_of_band_delta() {
    let rig = RestartRig::new().await;

    // 1. Run job 1 to establish persisted ~RV baseline (valid = 3, void = 0), then stop Edge.
    {
        let (store, _server, handle) = rig.start_edge().await;
        let (status, body) = send_http(
            handle.local_addr(),
            "POST",
            "/api/v1/print",
            &rig.auth,
            Some("baseline-before-restart"),
            Some(BODY),
        )
        .await;
        assert_eq!(status, 201, "job 1 response: {body}");
        handle.shutdown().await;
        let _ = store.shutdown();
    }

    // 2. While Edge is down, an out-of-band print advances printer counters to valid = 4.
    rig.print_out_of_band().await;
    rig.printer
        .schedule_fault_at_label(4, FaultKind::ReadBackLost)
        .await;

    // 3. Restart Edge: it must hydrate the persisted baseline (valid = 3) rather than
    //    overwriting it with valid = 4, so job 2's lost read-back pauses for operator review.
    let (store, server, handle) = rig.start_edge().await;
    let addr = handle.local_addr();
    let mut events = server.subscribe_events();
    let auth = rig.auth.clone();
    let job_task = tokio::spawn(async move {
        send_http(
            addr,
            "POST",
            "/api/v1/print",
            &auth,
            Some("job-2-after-restart"),
            Some(BODY),
        )
        .await
    });

    let pending = loop {
        let evt = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("reconciliation event in time")
            .expect("event channel open");
        if let EdgeEvent::RfidReconciliationRequired(pending) = evt {
            break pending;
        }
    };
    assert_eq!(pending.expected, Some(RfidCounters { valid: 3, void: 0 }));
    assert_eq!(pending.observed, Some(RfidCounters { valid: 5, void: 0 }));

    assert_eq!(
        post_decision(addr, &rig.station_auth, &pending.decision_id, "confirm").await,
        200
    );
    let (status, body) = tokio::time::timeout(Duration::from_secs(10), job_task)
        .await
        .expect("job finishes")
        .expect("job task");
    assert_eq!(status, 201, "job 2 response: {body}");
    store.verify_ledger(None).expect("ledger chain verifies");

    handle.shutdown().await;
    let _ = store.shutdown();
}

#[tokio::test]
async fn restart_between_lost_read_back_and_operator_confirm_completes_job_with_valid_ledger() {
    let rig = RestartRig::new().await;
    let pending = trigger_lost_read_back_and_stop_edge(&rig).await;

    // Restart Edge on the same SQLite database.
    let (store, _server, handle) = rig.start_edge().await;
    let addr = handle.local_addr();

    // Hydrated pending decision is served on GET /api/v1/rfid/decisions.
    let decisions = list_decisions(addr, &rig.station_auth).await;
    assert_eq!(decisions, vec![pending.clone()]);

    // Operator submits Confirm after restart.
    assert_eq!(
        post_decision(addr, &rig.station_auth, &pending.decision_id, "confirm").await,
        200
    );
    // Subsequent resolution is rejected with 404 and the pending list is now empty.
    assert_eq!(
        post_decision(addr, &rig.station_auth, &pending.decision_id, "confirm").await,
        404
    );
    assert_eq!(
        list_decisions(addr, &rig.station_auth).await,
        Vec::<RfidPendingDecision>::new()
    );

    let persisted = store
        .get_rfid_pending_decision(&pending.decision_id)
        .expect("get persisted decision")
        .expect("decision row exists");
    assert_eq!(persisted.status, RfidDecisionStatus::Confirmed);
    assert_eq!(persisted.resolved_by.as_deref(), Some("apikey:station-1"));

    let entries = store.read_ledger_entries(1, 128).expect("read ledger");
    assert_eq!(
        rows(&entries, RFID_RECONCILIATION_REQUIRED_EVENT_TYPE).len(),
        1
    );
    let decided = rows(&entries, RFID_RECONCILIATION_DECIDED_EVENT_TYPE);
    assert_eq!(decided.len(), 1);
    let decided_payload = decode_deterministic_cbor(&decided[0].payload_cbor).expect("decode");
    assert_eq!(cbor_text(&decided_payload, "decision"), "confirm");
    assert_eq!(
        cbor_text(&decided_payload, "decision_id"),
        pending.decision_id
    );
    assert_eq!(decided[0].actor_id, "apikey:station-1");
    assert_eq!(rows(&entries, VOID_RFID_EVENT_TYPE).len(), 0);

    // All 3 labels of job 2 completed with zero gaps, zero duplicates, and read_back = missing on label 0.
    let rfid = completed_tags(&entries, &pending.job_id);
    assert_eq!(rfid.len(), 3);
    assert_eq!(
        cbor_field(&rfid[0], "read_back"),
        Some(&CborValue::Text("missing".to_owned()))
    );
    assert_eq!(cbor_field(&rfid[0], "tid"), None);
    let ssccs: Vec<_> = rfid
        .iter()
        .map(|t| cbor_text(t, "sscc").to_owned())
        .collect();
    assert_eq!(ssccs, rig.encoded_ssccs(4).await);

    let job_record = store
        .get_print_job(&pending.job_id)
        .expect("get print job")
        .expect("job exists");
    assert_eq!(job_record.status, "COMPLETED");
    assert_eq!(job_record.printed_count, 3);

    store.verify_ledger(None).expect("ledger chain verifies");
    handle.shutdown().await;
    let _ = store.shutdown();
}

#[tokio::test]
async fn restart_between_lost_read_back_and_operator_void_reissues_exact_sscc_with_valid_ledger() {
    let rig = RestartRig::new().await;
    let pending = trigger_lost_read_back_and_stop_edge(&rig).await;

    // Restart Edge on the same SQLite database.
    let (store, _server, handle) = rig.start_edge().await;
    let addr = handle.local_addr();

    let decisions = list_decisions(addr, &rig.station_auth).await;
    assert_eq!(decisions, vec![pending.clone()]);

    // Operator submits Void after restart: Edge must void and re-issue the exact same SSCC.
    assert_eq!(
        post_decision(addr, &rig.station_auth, &pending.decision_id, "void").await,
        200
    );
    assert_eq!(
        list_decisions(addr, &rig.station_auth).await,
        Vec::<RfidPendingDecision>::new()
    );

    let persisted = store
        .get_rfid_pending_decision(&pending.decision_id)
        .expect("get persisted decision")
        .expect("decision row exists");
    assert_eq!(persisted.status, RfidDecisionStatus::Voided);
    assert_eq!(persisted.resolved_by.as_deref(), Some("apikey:station-1"));

    let entries = store.read_ledger_entries(1, 128).expect("read ledger");
    let decided = rows(&entries, RFID_RECONCILIATION_DECIDED_EVENT_TYPE);
    assert_eq!(decided.len(), 1);
    let decided_payload = decode_deterministic_cbor(&decided[0].payload_cbor).expect("decode");
    assert_eq!(cbor_text(&decided_payload, "decision"), "void");
    assert_eq!(decided[0].actor_id, "apikey:station-1");

    let voids = rows(&entries, VOID_RFID_EVENT_TYPE);
    assert_eq!(voids.len(), 1);
    let void_payload = decode_deterministic_cbor(&voids[0].payload_cbor).expect("decode void");
    assert_eq!(cbor_text(&void_payload, "reason"), "operator_void");
    assert_eq!(voids[0].actor_id, "apikey:station-1");

    // Physical labels from index 4 onward: [voided_sscc0, reissued_sscc0, sscc1, sscc2].
    let physical = rig.encoded_ssccs(4).await;
    assert_eq!(physical.len(), 4);
    assert_eq!(cbor_text(&void_payload, "sscc"), physical[0]);
    assert_eq!(
        physical[0], physical[1],
        "re-issued tag must carry exact same SSCC"
    );

    let rfid = completed_tags(&entries, &pending.job_id);
    assert_eq!(rfid.len(), 3);
    let ssccs: Vec<_> = rfid
        .iter()
        .map(|t| cbor_text(t, "sscc").to_owned())
        .collect();
    assert_eq!(ssccs, physical[1..]);
    assert_eq!(cbor_field(&rfid[0], "read_back"), None);
    assert_eq!(
        cbor_field(&rfid[0], "attempts"),
        Some(&CborValue::Unsigned(2))
    );

    let job_record = store
        .get_print_job(&pending.job_id)
        .expect("get print job")
        .expect("job exists");
    assert_eq!(job_record.status, "COMPLETED");
    assert_eq!(job_record.printed_count, 3);

    store.verify_ledger(None).expect("ledger chain verifies");
    handle.shutdown().await;
    let _ = store.shutdown();
}
