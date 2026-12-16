//! EPIC 2.2 Definition of Done: one RFID job survives dead chips, a lost read-back and a failover.
//!
//! The job must still encode a contiguous SSCC range with no gap and no duplicate, and the
//! `print_ledger` hash chain must verify (issue #87).

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CborValue, CreatePrinterEndpointInput, CreatePrinterPoolInput,
    CreateTemplateCommitInput, CreateTemplateInput, EdgeServer, EdgeServerConfig, EdgeStore,
    EdgeStoreConfig, LedgerEntry, PRINT_PAUSED_EVENT_TYPE, PRINT_RESUMED_EVENT_TYPE,
    PrintJobResponse, PrinterRfidCalibration, RFID_RECONCILIATION_REQUIRED_EVENT_TYPE, SystemClock,
    VOID_RFID_EVENT_TYPE, decode_deterministic_cbor,
};
use zetik_spool::{
    FaultKind, PoolRole, RfidCounters, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle,
};

/// The six SSCC-18 serials of the job, from the GS1 check-digit algorithm by hand.
const EXPECTED_SSCCS: [&str; 6] = [
    "006141410000000012",
    "006141410000000029",
    "006141410000000036",
    "006141410000000043",
    "006141410000000050",
    "006141410000000067",
];

const POOL_ID: &str = "pool-rfid";
const PRIMARY_ID: &str = "printer-primary";
const PLAIN_ID: &str = "printer-plain";
const BACKUP_ID: &str = "printer-rfid-backup";

const BODY: &str = r#"{"pool_id":"pool-rfid","template_commit_id":"commit-pallet-v1","variables":{},"quantity":6}"#;

fn sscc96_label_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc87",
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

async fn post_print(addr: SocketAddr, auth: &str, idem: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let req = format!(
        "POST /api/v1/print HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: {auth}\r\nIdempotency-Key: {idem}\r\nContent-Length: {}\r\n\r\n{BODY}",
        BODY.len()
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

/// SSCCs encoded on the printer's verified tags, in print order.
async fn encoded_ssccs(printer: &VirtualPrinterHandle) -> Vec<String> {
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

async fn spawn_printer(name: &str, tid_seed: u32) -> VirtualPrinterHandle {
    let loopback_any_port = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    VirtualPrinter::spawn(
        VirtualPrinterConfig::new(name)
            .with_rfid_tid_seed(tid_seed)
            .with_tcp_bind(loopback_any_port)
            .with_snmp_bind(loopback_any_port),
    )
    .await
    .expect("virtual printer")
}

fn add_printer(
    store: &EdgeStore,
    id: &str,
    role: PoolRole,
    printer: &VirtualPrinterHandle,
    rfid_capable: bool,
) {
    let addr = printer.tcp_addr();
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

struct Rig {
    store: EdgeStore,
    primary: VirtualPrinterHandle,
    plain: VirtualPrinterHandle,
    backup: VirtualPrinterHandle,
    server: EdgeServer,
    auth: String,
    _dir: tempfile::TempDir,
}

/// RFID primary, a plain standby without an encoder, then an RFID-capable standby.
async fn rig() -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[87_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let print_key = store
        .create_api_key("rfid-line", ApiKeyScope::Print, None, "test-bootstrap")
        .expect("print key");
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some(POOL_ID.to_owned()),
            name: "RFID Pool".to_owned(),
            site_id: "site-local".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 4,
        })
        .expect("create pool");
    let primary = spawn_printer("RFID-PRIMARY", 0x1000_0000).await;
    let plain = spawn_printer("PLAIN-STANDBY", 0x2000_0000).await;
    let backup = spawn_printer("RFID-BACKUP", 0x3000_0000).await;
    add_printer(&store, PRIMARY_ID, PoolRole::Primary, &primary, true);
    add_printer(&store, PLAIN_ID, PoolRole::StandbyFailover, &plain, false);
    add_printer(&store, BACKUP_ID, PoolRole::StandbyFailover, &backup, true);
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
        primary,
        plain,
        backup,
        server,
        auth: format!("Bearer {}", print_key.api_key),
        _dir: dir,
    }
}

#[tokio::test]
async fn dead_chips_lost_read_back_and_failover_keep_the_serial_range_gap_free() {
    let rig = rig().await;
    // Physical labels on the primary:
    //   0 verified (serial 0), 1 dead chip, 2 verified (serial 1 re-issued),
    //   3 lost read-back confirmed by `~RV` (serial 2), 4..=6 dead chips in a row.
    // The third consecutive VOID fails the job over at serial 3.
    rig.primary
        .schedule_fault_at_label(1, FaultKind::DeadChip)
        .await;
    rig.primary
        .schedule_fault_at_label(3, FaultKind::ReadBackLost)
        .await;
    for label in 4..=6 {
        rig.primary
            .schedule_fault_at_label(label, FaultKind::DeadChip)
            .await;
    }
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, body) = post_print(handle.local_addr(), &rig.auth, "full-job-87").await;
    assert_eq!(status, 201, "print response: {body}");
    let resp: PrintJobResponse = serde_json::from_str(&body).expect("print response JSON");
    assert_eq!(resp.total_labels, 6);
    assert_eq!(resp.void_count, 4);

    // Exactly one failover, primary to the RFID backup, at serial 3; the plain printer is skipped.
    assert_eq!(resp.failovers.len(), 1, "failovers: {:?}", resp.failovers);
    assert_eq!(resp.failovers[0].from_printer_id, PRIMARY_ID);
    assert_eq!(resp.failovers[0].to_printer_id, BACKUP_ID);
    assert_eq!(resp.failovers[0].at_sequence, 3);
    assert_eq!(rig.plain.printed_count().await, 0);

    // Physical proof: the tags on both printers form the full range, no gap, no duplicate.
    let primary_tags = encoded_ssccs(&rig.primary).await;
    let backup_tags = encoded_ssccs(&rig.backup).await;
    assert_eq!(primary_tags, EXPECTED_SSCCS[..3]);
    assert_eq!(backup_tags, EXPECTED_SSCCS[3..]);
    let physical: Vec<_> = primary_tags.into_iter().chain(backup_tags).collect();
    assert_eq!(physical, EXPECTED_SSCCS);
    assert_eq!(
        physical.iter().collect::<BTreeSet<_>>().len(),
        physical.len(),
        "no serial is encoded twice"
    );
    assert_eq!(rig.primary.voided_labels().await.len(), 4);
    assert_eq!(rig.backup.voided_labels().await.len(), 0);
    assert_eq!(
        rig.primary.rfid_counters().await,
        RfidCounters { valid: 3, void: 4 }
    );

    // Ledger proof: four VOIDs on serials 1 and 3, one completion listing the full range.
    let entries = rig.store.read_ledger_entries(1, 256).expect("read ledger");
    let voided: Vec<_> = rows(&entries, VOID_RFID_EVENT_TYPE)
        .iter()
        .map(|row| {
            assert_eq!(row.job_id.as_deref(), Some(resp.job_id.as_str()));
            let payload = decode_deterministic_cbor(&row.payload_cbor).expect("decode void");
            cbor_text(&payload, "sscc").to_owned()
        })
        .collect();
    assert_eq!(
        voided,
        [
            EXPECTED_SSCCS[1],
            EXPECTED_SSCCS[3],
            EXPECTED_SSCCS[3],
            EXPECTED_SSCCS[3]
        ]
    );
    assert_eq!(
        rows(&entries, RFID_RECONCILIATION_REQUIRED_EVENT_TYPE).len(),
        0,
        "the printer counters explain the lost read-back"
    );
    let failovers = rows(&entries, "FAILOVER_TRIGGERED");
    assert_eq!(failovers.len(), 1);
    let failover = decode_deterministic_cbor(&failovers[0].payload_cbor).expect("decode");
    assert_eq!(cbor_text(&failover, "reason"), "rfid_consecutive_voids");
    assert_eq!(cbor_text(&failover, "sscc"), EXPECTED_SSCCS[3]);

    let completed: Vec<_> = rows(&entries, "PRINT_COMPLETED")
        .into_iter()
        .filter(|e| e.job_id.as_deref() == Some(resp.job_id.as_str()))
        .collect();
    assert_eq!(completed.len(), 1);
    let payload = decode_deterministic_cbor(&completed[0].payload_cbor).expect("decode");
    let Some(CborValue::Array(tags)) = cbor_field(&payload, "rfid") else {
        panic!("PRINT_COMPLETED must carry an rfid array");
    };
    let ledger_ssccs: Vec<_> = tags.iter().map(|t| cbor_text(t, "sscc")).collect();
    assert_eq!(ledger_ssccs, EXPECTED_SSCCS);
    let read_backs: Vec<_> = tags.iter().map(|t| cbor_field(t, "read_back")).collect();
    let missing = CborValue::Text("missing".to_owned());
    assert_eq!(
        read_backs,
        [None, None, Some(&missing), None, None, None],
        "only serial 2 lost its read-back"
    );

    rig.store
        .verify_ledger(None)
        .expect("ledger hash chain verifies");

    handle.shutdown().await;
}

async fn post_resume(addr: SocketAddr, auth: &str, job_id: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let req = format!(
        "POST /api/v1/jobs/{job_id}/resume HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nAuthorization: {auth}\r\nContent-Length: 0\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write resume request");
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .expect("read resume response");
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
async fn paused_rfid_job_without_backup_resumes_cleanly_after_recovery() {
    let rig = rig().await;
    let supervisor_key = rig
        .store
        .create_api_key(
            "rfid-supervisor",
            ApiKeyScope::Supervise,
            None,
            "test-setup",
        )
        .expect("supervisor key");
    let supervisor_auth = format!("Bearer {}", supervisor_key.api_key);
    let admin_key = rig
        .store
        .create_api_key("rfid-admin", ApiKeyScope::Admin, None, "test-setup")
        .expect("admin key");

    // Labels 0, 1, 2 succeed; labels 3..=5 fail with 3 consecutive dead chips -> job pauses.
    for label in 3..=5 {
        rig.primary
            .schedule_fault_at_label(label, FaultKind::DeadChip)
            .await;
    }

    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    // Disable RFID capability on the backup via HTTP so only the primary can encode RFID.
    let cal_body = serde_json::to_string(&PrinterRfidCalibration {
        rfid_capable: false,
        ..PrinterRfidCalibration::default()
    })
    .expect("serialize calibration");
    {
        let mut stream = TcpStream::connect(handle.local_addr())
            .await
            .expect("connect edge");
        let req = format!(
            "PUT /api/v1/pools/{POOL_ID}/printers/{BACKUP_ID}/rfid HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{cal_body}",
            admin_key.api_key,
            cal_body.len()
        );
        stream.write_all(req.as_bytes()).await.expect("write cal");
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.expect("read cal");
        let text = String::from_utf8_lossy(&raw);
        assert!(text.starts_with("HTTP/1.1 200"), "cal update: {text}");
    }

    let (status, body) = post_print(handle.local_addr(), &rig.auth, "full-job-91-pause").await;
    assert_eq!(status, 409, "job must pause with 409: {body}");
    assert_eq!(rig.plain.printed_count().await, 0);
    assert_eq!(rig.backup.printed_count().await, 0);

    let paused = rig
        .store
        .list_paused_rfid_jobs(Some(POOL_ID))
        .expect("list paused");
    assert_eq!(paused.len(), 1);
    let job_id = paused[0].job_id.clone();
    assert_eq!(paused[0].paused_sequence, 3);
    assert_eq!(paused[0].next_sscc.as_deref(), Some(EXPECTED_SSCCS[3]));

    // Operator clears the bad media roll and resumes the paused job.
    rig.primary.clear_faults().await;
    let (resume_status, resume_body) =
        post_resume(handle.local_addr(), &supervisor_auth, &job_id).await;
    assert_eq!(resume_status, 200, "resume response: {resume_body}");
    let resp: PrintJobResponse = serde_json::from_str(&resume_body).expect("resume JSON");
    assert_eq!(resp.status, "COMPLETED");
    assert_eq!(resp.total_labels, 6);
    assert_eq!(resp.void_count, 3);

    // Physical and ledger proof: exact gap-free SSCC sequence, zero duplicates.
    let physical = encoded_ssccs(&rig.primary).await;
    assert_eq!(physical, EXPECTED_SSCCS);
    assert_eq!(
        physical.iter().collect::<BTreeSet<_>>().len(),
        EXPECTED_SSCCS.len()
    );

    let entries = rig.store.read_ledger_entries(1, 256).expect("read ledger");
    assert_eq!(rows(&entries, PRINT_PAUSED_EVENT_TYPE).len(), 1);
    assert_eq!(rows(&entries, PRINT_RESUMED_EVENT_TYPE).len(), 1);
    assert_eq!(rows(&entries, "PRINT_COMPLETED").len(), 1);
    rig.store
        .verify_ledger(None)
        .expect("ledger hash chain verifies after resume");

    handle.shutdown().await;
}
