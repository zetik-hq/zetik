//! Integration tests for pipelined ZPL2 RFID read-back dispatch (issue #89).

// Rust guideline compliant 2026-12-09

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "integration tests assert end-to-end pipelined RFID invariants via expect"
)]

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CborValue, CreatePrinterEndpointInput, CreatePrinterPoolInput,
    CreateTemplateCommitInput, CreateTemplateInput, EdgeEvent, EdgeServer, EdgeServerConfig,
    EdgeServerHandle, EdgeStore, EdgeStoreConfig, LedgerEntry, PRINT_PAUSED_EVENT_TYPE,
    PRINT_RESUMED_EVENT_TYPE, PausedRfidJobSummary, PrintJobResponse, PrinterRfidCalibration,
    RFID_RECONCILIATION_DECIDED_EVENT_TYPE, RFID_RECONCILIATION_REQUIRED_EVENT_TYPE,
    RfidPendingDecision, SystemClock, VOID_RFID_EVENT_TYPE, decode_deterministic_cbor,
};
use zetik_spool::{
    FaultKind, HostStatus, PoolRole, RfidCounters, VirtualPrinter, VirtualPrinterConfig,
    VirtualPrinterHandle,
};

const POOL_ID: &str = "pool-rfid-pipe";
const PRIMARY_ID: &str = "printer-primary";
const BACKUP_ID: &str = "printer-rfid-backup";

const EXPECTED_SIX: [&str; 6] = [
    "006141410000000012",
    "006141410000000029",
    "006141410000000036",
    "006141410000000043",
    "006141410000000050",
    "006141410000000067",
];

const EXPECTED_EIGHT: [&str; 8] = [
    "006141410000000012",
    "006141410000000029",
    "006141410000000036",
    "006141410000000043",
    "006141410000000050",
    "006141410000000067",
    "006141410000000074",
    "006141410000000081",
];

fn signing_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x89; 64]).expect("key")
}

fn sscc96_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc89",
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
    .expect("serialize SSCC-96 IR")
}

fn raw_hex_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abd89",
        "canvas": {
            "width_um": 100_000,
            "height_um": 50_000,
            "corner_radius_um": 0,
            "gap_um": 3_000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "variables": {
            "epc": { "type": "string", "max_length": 24 }
        },
        "layers": [
            {
                "type": "rich_text",
                "layer_id": "epc-text",
                "x_um": 4_000,
                "y_um": 4_000,
                "width_um": 92_000,
                "height_um": 12_000,
                "rotation": 0,
                "text_expr": "epc",
                "font_family": "sans",
                "font_size_um": 3_000,
                "align": "left"
            }
        ],
        "rfid": {
            "scheme": "raw_hex",
            "serial_expr": "epc",
            "verify_after_write": true,
            "void_pattern_on_fail": true,
            "filter_value": 0
        }
    }))
    .expect("serialize raw_hex IR")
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
    assert_eq!(completed.len(), 1, "expected single PRINT_COMPLETED");
    let payload = decode_deterministic_cbor(&completed[0].payload_cbor).expect("decode payload");
    let Some(CborValue::Array(rfid)) = cbor_field(&payload, "rfid") else {
        panic!("PRINT_COMPLETED must carry rfid array");
    };
    rfid.clone()
}

async fn encoded_ssccs(printer: &VirtualPrinterHandle) -> Vec<String> {
    printer
        .encoded_tags()
        .await
        .iter()
        .map(|tag| {
            let epc: zetik_gs1::Epc96 = tag.epc_hex.parse().expect("EPC hex");
            match zetik_gs1::decode_epc96(epc) {
                Ok(zetik_gs1::DecodedEpc::Sscc96(decoded)) => decoded.sscc().clone(),
                _ => panic!("tag {} is not SSCC-96", tag.epc_hex),
            }
        })
        .collect()
}

async fn spawn_printer(name: &str, tid_seed: u32) -> VirtualPrinterHandle {
    let loopback_any = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    VirtualPrinter::spawn(
        VirtualPrinterConfig::new(name)
            .with_rfid_tid_seed(tid_seed)
            .with_tcp_bind(loopback_any)
            .with_snmp_bind(loopback_any),
    )
    .await
    .expect("spawn printer")
}

fn add_printer(store: &EdgeStore, id: &str, role: PoolRole, addr: SocketAddr, rfid_capable: bool) {
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some(id.to_owned()),
            pool_id: POOL_ID.to_owned(),
            name: id.to_owned(),
            host: addr.ip().to_string(),
            port: addr.port(),
            protocol: "ZPL".to_owned(),
            role,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");
    store
        .update_printer_rfid_calibration(
            POOL_ID,
            id,
            PrinterRfidCalibration {
                rfid_capable,
                ..PrinterRfidCalibration::default()
            },
        )
        .expect("set calibration");
}

struct PipeRig {
    db_path: PathBuf,
    store: EdgeStore,
    primary: VirtualPrinterHandle,
    backup: Option<VirtualPrinterHandle>,
    print_auth: String,
    station_auth: String,
    admin_auth: String,
    _dir: tempfile::TempDir,
}

async fn setup_rig(with_backup: bool, max_in_flight: usize) -> PipeRig {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge-pipe.db");
    let clock = Arc::new(SystemClock);
    let store =
        EdgeStore::open(&EdgeStoreConfig::new(&db_path), signing_key(), clock).expect("open store");
    let print_key = store
        .create_api_key("rfid-line", ApiKeyScope::Print, None, "test-bootstrap")
        .expect("print key");
    let station_key = store
        .create_api_key("station-1", ApiKeyScope::Station, None, "test-bootstrap")
        .expect("station key");
    let admin_key = store
        .create_api_key("admin-1", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some(POOL_ID.to_owned()),
            name: "Pipelined RFID Pool".to_owned(),
            site_id: "site-local".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight,
        })
        .expect("create pool");
    let primary = spawn_printer("RFID-PRIMARY", 0x1000_0000).await;
    add_printer(
        &store,
        PRIMARY_ID,
        PoolRole::Primary,
        primary.tcp_addr(),
        true,
    );
    let backup = if with_backup {
        let b = spawn_printer("RFID-BACKUP", 0x2000_0000).await;
        add_printer(
            &store,
            BACKUP_ID,
            PoolRole::StandbyFailover,
            b.tcp_addr(),
            true,
        );
        Some(b)
    } else {
        None
    };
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
            ir_payload: sscc96_ir_json(),
            author_id: "admin".to_owned(),
            commit_message: "SSCC-96 RFID pallet".to_owned(),
            activate: true,
        })
        .expect("create commit");
    store
        .create_template(CreateTemplateInput {
            id: Some("tpl-raw".to_owned()),
            tenant_id: "local".to_owned(),
            slug: "raw-hex".to_owned(),
            name: "Raw Hex".to_owned(),
            description: "Raw hex RFID inlay".to_owned(),
        })
        .expect("create raw template");
    store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("commit-raw-v1".to_owned()),
            template_id: "tpl-raw".to_owned(),
            parent_commit_id: None,
            ir_payload: raw_hex_ir_json(),
            author_id: "admin".to_owned(),
            commit_message: "Raw hex RFID".to_owned(),
            activate: true,
        })
        .expect("create raw commit");

    PipeRig {
        db_path,
        store,
        primary,
        backup,
        print_auth: format!("Bearer {}", print_key.api_key),
        station_auth: format!("Bearer {}", station_key.api_key),
        admin_auth: format!("Bearer {}", admin_key.api_key),
        _dir: dir,
    }
}

async fn spawn_edge(store: &EdgeStore) -> (EdgeServer, EdgeServerHandle) {
    let clock = Arc::new(SystemClock);
    let server =
        EdgeServer::new(store.clone(), clock, EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    (server, handle)
}

async fn list_decisions(addr: SocketAddr, auth: &str) -> Vec<RfidPendingDecision> {
    let (status, body) = send_http(addr, "GET", "/api/v1/rfid/decisions", auth, None, None).await;
    assert_eq!(status, 200, "list decisions: {body}");
    serde_json::from_str(&body).expect("decisions JSON")
}

async fn decide(addr: SocketAddr, auth: &str, decision_id: &str, decision: &str) -> u16 {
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
        status == 200 || status == 404,
        "decision response {status}: {resp_body}"
    );
    status
}

/// Mock TCP 9100 printer that withholds `^HV` replies until `barrier` labels are in flight.
async fn spawn_barrier_printer(barrier: usize) -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("bind barrier printer");
    let addr = listener.local_addr().expect("addr");
    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&max_in_flight);
    tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let mut buf = [0u8; 4096];
        let mut pending = Vec::new();
        let mut held_epcs: Vec<String> = Vec::new();
        let mut valid_count = 0_u64;
        let mut hs_waiting = false;
        let ready_hs = HostStatus::ready().to_zpl_hs();
        while let Ok(n) = stream.read(&mut buf).await {
            if n == 0 {
                break;
            }
            pending.extend_from_slice(&buf[..n]);
            loop {
                let trim = pending
                    .iter()
                    .take_while(|&&b| b.is_ascii_whitespace())
                    .count();
                pending.drain(..trim);
                if pending.starts_with(b"~RV") {
                    pending.drain(..3);
                    let rv = RfidCounters {
                        valid: valid_count,
                        void: 0,
                    }
                    .to_zpl_rv();
                    if stream.write_all(rv.as_bytes()).await.is_err() {
                        return;
                    }
                    let _ = stream.flush().await;
                    continue;
                }
                if pending.starts_with(b"~HS") {
                    pending.drain(..3);
                    hs_waiting = true;
                    continue;
                }
                if pending.starts_with(b"^XA")
                    && let Some(end) = pending.windows(3).position(|w| w == b"^XZ")
                {
                    let label: Vec<u8> = pending.drain(..end + 3).collect();
                    let text = String::from_utf8_lossy(&label);
                    let start = text.find("^RFW,").expect("RFW");
                    let fd = text[start..].find("^FD").expect("FD") + start + 3;
                    let fs = text[fd..].find("^FS").expect("FS") + fd;
                    held_epcs.push(text[fd..fs].to_owned());
                    observed.fetch_max(held_epcs.len(), Ordering::SeqCst);
                    continue;
                }
                break;
            }
            if held_epcs.len() >= barrier {
                let mut reply = String::new();
                for epc in held_epcs.drain(..) {
                    let _ = write!(reply, "EPC:{epc}\r\nTID:E2801160{valid_count:08X}\r\n");
                    valid_count += 1;
                }
                if stream.write_all(reply.as_bytes()).await.is_err() {
                    break;
                }
            }
            if hs_waiting && held_epcs.is_empty() {
                hs_waiting = false;
                if stream.write_all(ready_hs.as_bytes()).await.is_err() {
                    break;
                }
            }
            let _ = stream.flush().await;
        }
    });
    (addr, max_in_flight)
}

#[tokio::test]
async fn pipelined_rfid_job_keeps_multiple_labels_in_flight_without_blocking() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge-barrier.db")),
        signing_key(),
        clock,
    )
    .expect("store");
    let print_key = store
        .create_api_key("rfid-line", ApiKeyScope::Print, None, "test-bootstrap")
        .expect("print key");
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some(POOL_ID.to_owned()),
            name: "Barrier Pool".to_owned(),
            site_id: "site-local".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 4,
        })
        .expect("pool");
    let (addr, max_in_flight) = spawn_barrier_printer(3).await;
    add_printer(&store, PRIMARY_ID, PoolRole::Primary, addr, true);
    store
        .create_template(CreateTemplateInput {
            id: Some("tpl-pallet".to_owned()),
            tenant_id: "local".to_owned(),
            slug: "pallet-sscc96".to_owned(),
            name: "Pallet SSCC-96".to_owned(),
            description: "SSCC-96".to_owned(),
        })
        .expect("template");
    store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("commit-pallet-v1".to_owned()),
            template_id: "tpl-pallet".to_owned(),
            parent_commit_id: None,
            ir_payload: sscc96_ir_json(),
            author_id: "admin".to_owned(),
            commit_message: "v1".to_owned(),
            activate: true,
        })
        .expect("commit");

    let (_server, handle) = spawn_edge(&store).await;
    let body = format!(
        r#"{{"pool_id":"{POOL_ID}","template_commit_id":"commit-pallet-v1","variables":{{}},"quantity":3}}"#
    );
    let auth = format!("Bearer {}", print_key.api_key);
    let (status, resp_body) = send_http(
        handle.local_addr(),
        "POST",
        "/api/v1/print",
        &auth,
        Some("pipe-barrier-89"),
        Some(&body),
    )
    .await;
    assert_eq!(
        status, 201,
        "pipelined barrier job must complete: {resp_body}"
    );
    assert_eq!(max_in_flight.load(Ordering::SeqCst), 3);

    let resp: PrintJobResponse = serde_json::from_str(&resp_body).expect("response JSON");
    assert_eq!(resp.total_labels, 3);
    assert_eq!(resp.void_count, 0);
    let entries = store.read_ledger_entries(1, 64).expect("ledger");
    let ssccs: Vec<_> = completed_tags(&entries, &resp.job_id)
        .iter()
        .map(|t| cbor_text(t, "sscc").to_owned())
        .collect();
    assert_eq!(ssccs, EXPECTED_SIX[..3]);
    store.verify_ledger(None).expect("hash chain verifies");
    handle.shutdown().await;
}

#[tokio::test]
async fn pipelined_job_reissues_dead_chip_and_reconciles_lost_read_back_in_order() {
    let rig = setup_rig(false, 4).await;
    // Window 1 (physical 0..=3) sends S0..S3; label 1 is a dead chip, labels 0, 2, 3 succeed.
    // After re-issuing S1, label 5 loses its read-back and is auto-confirmed by `~RV`.
    rig.primary
        .schedule_fault_at_label(1, FaultKind::DeadChip)
        .await;
    rig.primary
        .schedule_fault_at_label(5, FaultKind::ReadBackLost)
        .await;
    let (_server, handle) = spawn_edge(&rig.store).await;

    let body = format!(
        r#"{{"pool_id":"{POOL_ID}","template_commit_id":"commit-pallet-v1","variables":{{}},"quantity":6}}"#
    );
    let (status, resp_body) = send_http(
        handle.local_addr(),
        "POST",
        "/api/v1/print",
        &rig.print_auth,
        Some("pipe-dead-and-lost"),
        Some(&body),
    )
    .await;
    assert_eq!(status, 201, "print response: {resp_body}");
    let resp: PrintJobResponse = serde_json::from_str(&resp_body).expect("JSON");
    assert_eq!(resp.total_labels, 6);
    assert_eq!(resp.void_count, 1);

    // Physical tags hold every SSCC exactly once with zero duplicates (S1 re-issued after S3).
    let physical = encoded_ssccs(&rig.primary).await;
    assert_eq!(physical.len(), 6);
    assert_eq!(
        physical.iter().map(String::as_str).collect::<BTreeSet<_>>(),
        EXPECTED_SIX.into_iter().collect::<BTreeSet<_>>()
    );
    assert_eq!(rig.primary.voided_labels().await.len(), 1);
    assert_eq!(
        rig.primary.rfid_counters().await,
        RfidCounters { valid: 6, void: 1 }
    );

    // Logical PRINT_COMPLETED tags stay sorted 0..6 with retry count 2 on S1.
    let entries = rig.store.read_ledger_entries(1, 128).expect("ledger");
    assert_eq!(rows(&entries, VOID_RFID_EVENT_TYPE).len(), 1);
    assert_eq!(
        rows(&entries, RFID_RECONCILIATION_REQUIRED_EVENT_TYPE).len(),
        0
    );
    let rfid = completed_tags(&entries, &resp.job_id);
    let ledger_ssccs: Vec<_> = rfid
        .iter()
        .map(|t| cbor_text(t, "sscc").to_owned())
        .collect();
    assert_eq!(ledger_ssccs, EXPECTED_SIX);
    assert_eq!(
        cbor_field(&rfid[1], "attempts"),
        Some(&CborValue::Unsigned(2))
    );
    rig.store.verify_ledger(None).expect("hash chain verifies");
    handle.shutdown().await;
}

#[tokio::test]
async fn pipelined_mixed_dead_chip_and_lost_read_back_pauses_and_resolves_across_restarts() {
    let rig = setup_rig(false, 4).await;
    // Same window [S0..S3]: physical 1 is DeadChip, physical 3 is ReadBackLost.
    // `~RV` sees (+1 valid, +1 void) across 2 missing labels -> unexplained operator pause.
    rig.primary
        .schedule_fault_at_label(1, FaultKind::DeadChip)
        .await;
    rig.primary
        .schedule_fault_at_label(3, FaultKind::ReadBackLost)
        .await;
    let (server, handle) = spawn_edge(&rig.store).await;
    let mut events = server.subscribe_events();
    let addr = handle.local_addr();
    let auth = rig.print_auth.clone();
    let body = format!(
        r#"{{"pool_id":"{POOL_ID}","template_commit_id":"commit-pallet-v1","variables":{{}},"quantity":6}}"#
    );
    let job_task = tokio::spawn(async move {
        send_http(
            addr,
            "POST",
            "/api/v1/print",
            &auth,
            Some("pipe-mixed-rv"),
            Some(&body),
        )
        .await
    });

    let first = loop {
        let evt = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("reconciliation event")
            .expect("channel open");
        if let EdgeEvent::RfidReconciliationRequired(pending) = evt {
            break pending;
        }
    };
    // S0 confirms via sliding window, letting S4 slide in alongside S1 (dead), S2 (ok), S3 (lost).
    // `~RV` sees (+1 valid, +1 void) across 2 missing labels -> unexplained operator pause.
    assert_eq!(first.sequence, 1);
    assert_eq!(first.expected, Some(RfidCounters { valid: 3, void: 0 }));
    assert_eq!(first.observed, Some(RfidCounters { valid: 4, void: 1 }));

    // Restart Edge before answering the first decision.
    handle.shutdown().await;
    let (detached_status, _) = tokio::time::timeout(Duration::from_secs(5), job_task)
        .await
        .expect("detached status")
        .expect("join");
    assert_eq!(detached_status, 503);
    let _ = rig.store.shutdown();

    let clock2 = Arc::new(SystemClock);
    let store2 = EdgeStore::open(&EdgeStoreConfig::new(&rig.db_path), signing_key(), clock2)
        .expect("reopen store");
    let (_server2, handle2) = spawn_edge(&store2).await;
    let addr2 = handle2.local_addr();

    let pending_1 = list_decisions(addr2, &rig.station_auth).await;
    assert_eq!(pending_1, vec![first.clone()]);
    assert_eq!(
        decide(addr2, &rig.station_auth, &first.decision_id, "void").await,
        200
    );

    // Resolving label 1 immediately surfaces the persisted decision for label 3.
    let pending_2 = list_decisions(addr2, &rig.station_auth).await;
    assert_eq!(pending_2.len(), 1);
    assert_eq!(pending_2[0].sequence, 3);
    assert_eq!(
        decide(
            addr2,
            &rig.station_auth,
            &pending_2[0].decision_id,
            "confirm"
        )
        .await,
        200
    );
    assert_eq!(
        list_decisions(addr2, &rig.station_auth).await,
        Vec::<RfidPendingDecision>::new()
    );

    let physical = encoded_ssccs(&rig.primary).await;
    assert_eq!(physical.len(), 6);
    assert_eq!(
        physical.iter().map(String::as_str).collect::<BTreeSet<_>>(),
        EXPECTED_SIX.into_iter().collect::<BTreeSet<_>>()
    );

    let entries = store2.read_ledger_entries(1, 128).expect("ledger");
    assert_eq!(
        rows(&entries, RFID_RECONCILIATION_DECIDED_EVENT_TYPE).len(),
        2
    );
    assert_eq!(rows(&entries, VOID_RFID_EVENT_TYPE).len(), 1);
    let rfid = completed_tags(&entries, &first.job_id);
    let ledger_ssccs: Vec<_> = rfid
        .iter()
        .map(|t| cbor_text(t, "sscc").to_owned())
        .collect();
    assert_eq!(ledger_ssccs, EXPECTED_SIX);
    assert_eq!(
        cbor_field(&rfid[1], "attempts"),
        Some(&CborValue::Unsigned(2))
    );
    assert_eq!(
        cbor_field(&rfid[3], "read_back"),
        Some(&CborValue::Text("missing".to_owned()))
    );
    store2.verify_ledger(None).expect("hash chain verifies");
    handle2.shutdown().await;
    let _ = store2.shutdown();
}

#[tokio::test]
async fn pipelined_pause_with_confirmed_gap_releases_only_suffix_and_resumes_gap_free() {
    let rig = setup_rig(false, 4).await;
    // Window 1 slides S4 in after S0 confirms: [S0 ok, S1 dead, S2 ok, S3 dead, S4 dead].
    // Window 2 sends [S1, S3, S4, S5] at physical 5..=8 -> all dead chips, pauses with gap at seq 1!
    for label in [1, 3, 4, 5, 6, 7, 8] {
        rig.primary
            .schedule_fault_at_label(label, FaultKind::DeadChip)
            .await;
    }
    let (_server, handle) = spawn_edge(&rig.store).await;
    let addr = handle.local_addr();

    let job_a_body = format!(
        r#"{{"pool_id":"{POOL_ID}","template_commit_id":"commit-pallet-v1","variables":{{}},"quantity":6}}"#
    );
    let (status, pause_body) = send_http(
        addr,
        "POST",
        "/api/v1/print",
        &rig.print_auth,
        Some("pipe-gap-pause"),
        Some(&job_a_body),
    )
    .await;
    assert_eq!(status, 409, "job A must pause: {pause_body}");

    let paused = rig
        .store
        .list_paused_rfid_jobs(Some(POOL_ID))
        .expect("list paused");
    assert_eq!(paused.len(), 1);
    let job_a_id = paused[0].job_id.clone();
    assert_eq!(paused[0].paused_sequence, 1);
    assert_eq!(paused[0].confirmed_count, 2);
    assert_eq!(paused[0].remaining_labels, 4);
    assert_eq!(paused[0].next_sscc.as_deref(), Some(EXPECTED_EIGHT[1]));

    // Clear faults and run an interleaved Job B (2 labels): must consume S3 and S4, NOT S2!
    rig.primary.clear_faults().await;
    let interleaved_body = format!(
        r#"{{"pool_id":"{POOL_ID}","template_commit_id":"commit-pallet-v1","variables":{{}},"quantity":2}}"#
    );
    let (status, body_b) = send_http(
        addr,
        "POST",
        "/api/v1/print",
        &rig.print_auth,
        Some("pipe-interleaved-b"),
        Some(&interleaved_body),
    )
    .await;
    assert_eq!(status, 201, "job B: {body_b}");

    // Restart Edge, then resume Job A.
    handle.shutdown().await;
    let _ = rig.store.shutdown();

    let clock2 = Arc::new(SystemClock);
    let store2 = EdgeStore::open(&EdgeStoreConfig::new(&rig.db_path), signing_key(), clock2)
        .expect("reopen store");
    let (_server2, handle2) = spawn_edge(&store2).await;
    let addr2 = handle2.local_addr();

    let (st, list_body) = send_http(
        addr2,
        "GET",
        "/api/v1/rfid/paused-jobs",
        &rig.admin_auth,
        None,
        None,
    )
    .await;
    assert_eq!(st, 200);
    let listed: Vec<PausedRfidJobSummary> = serde_json::from_str(&list_body).expect("list JSON");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].job_id, job_a_id);

    let (st, resume_body) = send_http(
        addr2,
        "POST",
        &format!("/api/v1/jobs/{job_a_id}/resume"),
        &rig.admin_auth,
        None,
        None,
    )
    .await;
    assert_eq!(st, 200, "resume response: {resume_body}");
    let resp: PrintJobResponse = serde_json::from_str(&resume_body).expect("resume JSON");
    assert_eq!(resp.status, "COMPLETED");
    assert_eq!(resp.total_labels, 6);

    // Across Job A and Job B, all 8 SSCCs are encoded exactly once with zero gaps or duplicates.
    let physical = encoded_ssccs(&rig.primary).await;
    assert_eq!(physical.len(), 8);
    assert_eq!(
        physical.iter().map(String::as_str).collect::<BTreeSet<_>>(),
        EXPECTED_EIGHT.into_iter().collect::<BTreeSet<_>>()
    );

    let entries = store2.read_ledger_entries(1, 256).expect("ledger");
    assert_eq!(rows(&entries, PRINT_PAUSED_EVENT_TYPE).len(), 1);
    assert_eq!(rows(&entries, PRINT_RESUMED_EVENT_TYPE).len(), 1);
    store2.verify_ledger(None).expect("hash chain verifies");
    handle2.shutdown().await;
    let _ = store2.shutdown();
}

#[tokio::test]
async fn pipelined_duplicate_raw_hex_epcs_never_share_a_window() {
    let rig = setup_rig(false, 4).await;
    let (_server, handle) = spawn_edge(&rig.store).await;
    let body = format!(
        r#"{{"pool_id":"{POOL_ID}","template_commit_id":"commit-raw-v1","variables":{{"epc":"3154257BF4000000AA000000"}},"quantity":4}}"#
    );
    let (status, resp_body) = send_http(
        handle.local_addr(),
        "POST",
        "/api/v1/print",
        &rig.print_auth,
        Some("pipe-dup-epc"),
        Some(&body),
    )
    .await;
    assert_eq!(status, 201, "print response: {resp_body}");
    let resp: PrintJobResponse = serde_json::from_str(&resp_body).expect("JSON");
    assert_eq!(resp.total_labels, 4);
    assert_eq!(resp.void_count, 0);
    assert_eq!(rig.primary.encoded_tags().await.len(), 4);
    handle.shutdown().await;
}

#[tokio::test]
async fn pipelined_consecutive_voids_fail_over_without_duplicating_confirmed_tags() {
    let rig = setup_rig(true, 4).await;
    let backup = rig.backup.as_ref().expect("backup");
    // Window 1 [S0..S3] confirms S0 and voids S1..S3 -> 3 consecutive voids trigger failover.
    for label in 1..=3 {
        rig.primary
            .schedule_fault_at_label(label, FaultKind::DeadChip)
            .await;
    }
    let (_server, handle) = spawn_edge(&rig.store).await;
    let body = format!(
        r#"{{"pool_id":"{POOL_ID}","template_commit_id":"commit-pallet-v1","variables":{{}},"quantity":6}}"#
    );
    let (status, resp_body) = send_http(
        handle.local_addr(),
        "POST",
        "/api/v1/print",
        &rig.print_auth,
        Some("pipe-failover-89"),
        Some(&body),
    )
    .await;
    assert_eq!(status, 201, "print response: {resp_body}");
    let resp: PrintJobResponse = serde_json::from_str(&resp_body).expect("JSON");
    assert_eq!(resp.total_labels, 6);
    assert_eq!(resp.void_count, 3);
    assert_eq!(resp.failovers.len(), 1);
    assert_eq!(resp.failovers[0].from_printer_id, PRIMARY_ID);
    assert_eq!(resp.failovers[0].to_printer_id, BACKUP_ID);

    // S0 confirms and S4 slides into the window before S1..S3 fail.
    // S4 is already encoded on primary, so failover must encode only S1..S3 and S5 on backup.
    let primary_ssccs = encoded_ssccs(&rig.primary).await;
    let backup_ssccs = encoded_ssccs(backup).await;
    assert_eq!(primary_ssccs, [EXPECTED_SIX[0], EXPECTED_SIX[4]]);
    assert_eq!(
        backup_ssccs,
        [
            EXPECTED_SIX[1],
            EXPECTED_SIX[2],
            EXPECTED_SIX[3],
            EXPECTED_SIX[5],
        ]
    );

    let entries = rig.store.read_ledger_entries(1, 128).expect("ledger");
    let rfid = completed_tags(&entries, &resp.job_id);
    let ledger_ssccs: Vec<_> = rfid
        .iter()
        .map(|t| cbor_text(t, "sscc").to_owned())
        .collect();
    assert_eq!(ledger_ssccs, EXPECTED_SIX);
    rig.store.verify_ledger(None).expect("hash chain verifies");
    handle.shutdown().await;
}
