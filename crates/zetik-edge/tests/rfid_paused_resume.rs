//! Integration tests for authorized resume of `PAUSED` RFID print jobs (issue #91).
//!
//! Covers migration v24 (`024_rfid_paused_jobs`), authorization and state-transition
//! guards on `POST /api/v1/jobs/{job_id}/resume` and `GET /api/v1/rfid/paused-jobs`,
//! gap-free SSCC continuation across interleaved jobs and Edge restarts, and
//! `PRINT_RESUMED` audit chaining in `print_ledger`.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "integration tests assert end-to-end HTTP, SQLite, and ledger flows via expect"
)]

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::Connection;
use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CborValue, CreatePrinterEndpointInput, CreatePrinterPoolInput,
    CreateTemplateCommitInput, CreateTemplateInput, EdgeEvent, EdgeServer, EdgeServerConfig,
    EdgeStore, EdgeStoreConfig, LedgerEntry, MIGRATIONS, ManualClock, PRINT_PAUSED_EVENT_TYPE,
    PRINT_RESUMED_EVENT_TYPE, PausedRfidJobSummary, PrintJobRecord, PrintJobResponse,
    PrinterRfidCalibration, SystemClock, check_pg17_ddl_parity, decode_deterministic_cbor,
    expected_schema_tables,
};
use zetik_spool::{
    FaultKind, PoolRole, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle,
};

const EXPECTED_SSCCS: [&str; 6] = [
    "006141410000000012",
    "006141410000000029",
    "006141410000000036",
    "006141410000000043",
    "006141410000000050",
    "006141410000000067",
];

const POOL_ID: &str = "pool-rfid-resume";
const PRIMARY_ID: &str = "printer-rfid-primary";
const PLAIN_ID: &str = "printer-plain-standby";

fn assert_send_sync<T: Send + Sync>() {}

fn signing_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x91; 64]).expect("key")
}

fn sscc96_label_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc91",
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

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    auth: Option<&str>,
    idem: Option<&str>,
    body: Option<&str>,
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
    if let Some(auth) = auth {
        let _ = write!(req, "Authorization: {auth}\r\n");
    }
    if let Some(idem) = idem {
        let _ = write!(req, "Idempotency-Key: {idem}\r\n");
    }
    if let Some(body) = body {
        req.push_str("Content-Type: application/json\r\n");
        let _ = write!(req, "Content-Length: {}\r\n\r\n{body}", body.len());
    } else {
        req.push_str("Content-Length: 0\r\n\r\n");
    }
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, resp_body) = text.split_once("\r\n\r\n").expect("HTTP delimiter");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("HTTP status");
    (status, resp_body.to_owned())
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

fn cbor_u64(map: &CborValue, key: &str) -> u64 {
    match cbor_field(map, key) {
        Some(CborValue::Unsigned(n)) => *n,
        other => panic!("expected CBOR unsigned at `{key}`, got {other:?}"),
    }
}

fn rows<'a>(entries: &'a [LedgerEntry], event_type: &str) -> Vec<&'a LedgerEntry> {
    entries
        .iter()
        .filter(|e| e.event_type == event_type)
        .collect()
}

struct ResumeRig {
    dir: tempfile::TempDir,
    db_path: std::path::PathBuf,
    store: EdgeStore,
    primary: VirtualPrinterHandle,
    _plain: VirtualPrinterHandle,
    server: EdgeServer,
    print_auth: String,
    connector_auth: String,
    supervise_auth: String,
    station_auth: String,
    admin_auth: String,
    supervise_actor_id: String,
}

async fn setup_rig() -> ResumeRig {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge.db");
    let clock = Arc::new(SystemClock);
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        signing_key(),
        clock.clone(),
    )
    .expect("store");
    let print_key = store
        .create_api_key("print-client", ApiKeyScope::Print, None, "bootstrap")
        .expect("print key");
    let connector_key = store
        .create_api_key("erp-connector", ApiKeyScope::Connector, None, "bootstrap")
        .expect("connector key");
    let supervise_key = store
        .create_api_key("line-supervisor", ApiKeyScope::Supervise, None, "bootstrap")
        .expect("supervise key");
    let station_key = store
        .create_api_key("station-kiosk", ApiKeyScope::Station, None, "bootstrap")
        .expect("station key");
    let admin_key = store
        .create_api_key("edge-admin", ApiKeyScope::Admin, None, "bootstrap")
        .expect("admin key");

    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some(POOL_ID.to_owned()),
            name: "RFID Resume Pool".to_owned(),
            site_id: "site-local".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");

    let primary = spawn_printer("RFID-PRIMARY", 0x4000_0000).await;
    let plain = spawn_printer("PLAIN-STANDBY", 0x5000_0000).await;
    add_printer(&store, PRIMARY_ID, PoolRole::Primary, &primary, true);
    add_printer(&store, PLAIN_ID, PoolRole::StandbyFailover, &plain, false);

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
    ResumeRig {
        dir,
        db_path,
        store,
        primary,
        _plain: plain,
        server,
        print_auth: format!("Bearer {}", print_key.api_key),
        connector_auth: format!("Bearer {}", connector_key.api_key),
        supervise_auth: format!("Bearer {}", supervise_key.api_key),
        station_auth: format!("Bearer {}", station_key.api_key),
        admin_auth: format!("Bearer {}", admin_key.api_key),
        supervise_actor_id: format!("apikey:{}", supervise_key.record.name),
    }
}

#[test]
fn migration_v24_registers_rfid_paused_jobs_and_passes_pg17_ddl_parity() {
    assert_send_sync::<PausedRfidJobSummary>();

    check_pg17_ddl_parity().expect("PG17 DDL parity must hold");
    let v24 = MIGRATIONS
        .iter()
        .find(|m| m.version == 24)
        .expect("migration v24 must exist");
    assert_eq!(v24.name, "024_rfid_paused_jobs");
    assert!(
        expected_schema_tables().contains(&"rfid_paused_jobs"),
        "expected_schema_tables() must contain rfid_paused_jobs"
    );

    // Upgrade cleanly from a v23 database.
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge-v23-upgrade.db");
    {
        let conn = Connection::open(&db_path).expect("open sqlite");
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE schema_migrations (
                 version INTEGER PRIMARY KEY,
                 name TEXT NOT NULL,
                 applied_at_ms INTEGER NOT NULL
             );",
        )
        .expect("init schema_migrations");
        for migration in MIGRATIONS.iter().filter(|m| m.version <= 23) {
            if migration.version == 16 || migration.version == 20 {
                conn.execute_batch("PRAGMA foreign_keys = OFF;")
                    .expect("disable fk");
            }
            conn.execute_batch(migration.sql)
                .unwrap_or_else(|err| panic!("migration {} failed: {err}", migration.version));
            conn.execute(
                "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
                rusqlite::params![migration.version, migration.name, 1_735_689_600_000_i64],
            )
            .expect("record migration");
            if migration.version == 16 || migration.version == 20 {
                conn.execute_batch("PRAGMA foreign_keys = ON;")
                    .expect("enable fk");
            }
        }
    }

    let clock = Arc::new(ManualClock::new(1_735_689_600_000));
    let store = EdgeStore::open(&EdgeStoreConfig::new(&db_path), signing_key(), clock)
        .expect("upgrade store to v24");
    assert_eq!(
        store.schema_version().expect("schema version"),
        MIGRATIONS.last().expect("latest migration").version
    );
    assert_eq!(
        store
            .list_paused_rfid_jobs(None)
            .expect("list paused")
            .len(),
        0
    );
    let _ = store.shutdown();
}

#[tokio::test]
async fn resume_enforces_auth_state_and_rfid_printer_availability_then_completes_gap_free() {
    let rig = setup_rig().await;
    // Physical labels 0, 1 succeed (SSCC 1, 2); labels 2, 3, 4 fail (3 consecutive dead chips).
    for label in 2..=4 {
        rig.primary
            .schedule_fault_at_label(label, FaultKind::DeadChip)
            .await;
    }

    let mut events = rig.server.subscribe_events();
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let print_body = format!(
        r#"{{"pool_id":"{POOL_ID}","template_commit_id":"commit-pallet-v1","variables":{{}},"quantity":6}}"#
    );
    let (status, body) = http_request(
        addr,
        "POST",
        "/api/v1/print",
        Some(&rig.print_auth),
        Some("resume-auth-91"),
        Some(&print_body),
    )
    .await;
    assert_eq!(status, 409, "job must pause with 409 Conflict: {body}");

    // List paused jobs: unauthorized and Print/Connector scopes are rejected.
    let (st, _) = http_request(addr, "GET", "/api/v1/rfid/paused-jobs", None, None, None).await;
    assert_eq!(st, 401);
    let (st, _) = http_request(
        addr,
        "GET",
        "/api/v1/rfid/paused-jobs",
        Some(&rig.print_auth),
        None,
        None,
    )
    .await;
    assert_eq!(st, 403);
    let (st, _) = http_request(
        addr,
        "GET",
        "/api/v1/rfid/paused-jobs",
        Some(&rig.connector_auth),
        None,
        None,
    )
    .await;
    assert_eq!(st, 403);

    // Authorized supervise/station/admin scopes see the paused job.
    let (st, list_body) = http_request(
        addr,
        "GET",
        &format!("/api/v1/rfid/paused-jobs?pool_id={POOL_ID}"),
        Some(&rig.station_auth),
        None,
        None,
    )
    .await;
    assert_eq!(st, 200, "list paused jobs: {list_body}");
    let paused_list: Vec<PausedRfidJobSummary> =
        serde_json::from_str(&list_body).expect("parse paused list");
    assert_eq!(paused_list.len(), 1);
    let paused = &paused_list[0];
    let job_id = paused.job_id.clone();
    assert_eq!(paused.pool_id, POOL_ID);
    assert_eq!(paused.paused_sequence, 2);
    assert_eq!(paused.confirmed_count, 2);
    assert_eq!(paused.total_labels, 6);
    assert_eq!(paused.remaining_labels, 4);
    assert_eq!(paused.void_count, 3);
    assert_eq!(paused.next_sscc.as_deref(), Some(EXPECTED_SSCCS[2]));

    // Resume authorization & error guards.
    let resume_path = format!("/api/v1/jobs/{job_id}/resume");
    let (st, _) = http_request(addr, "POST", &resume_path, None, None, None).await;
    assert_eq!(st, 401);
    let (st, _) = http_request(
        addr,
        "POST",
        &resume_path,
        Some(&rig.print_auth),
        None,
        None,
    )
    .await;
    assert_eq!(st, 403);
    let (st, _) = http_request(
        addr,
        "POST",
        &resume_path,
        Some(&rig.connector_auth),
        None,
        None,
    )
    .await;
    assert_eq!(st, 403);
    let (st, _) = http_request(
        addr,
        "POST",
        "/api/v1/jobs/job-does-not-exist/resume",
        Some(&rig.admin_auth),
        None,
        None,
    )
    .await;
    assert_eq!(st, 404);

    // Disable RFID capability on primary so only plain printer is online -> resume rejects with 409.
    let disable_rfid_body = serde_json::to_string(&PrinterRfidCalibration {
        rfid_capable: false,
        ..PrinterRfidCalibration::default()
    })
    .expect("serialize calibration");
    let (st, cal_body) = http_request(
        addr,
        "PUT",
        &format!("/api/v1/pools/{POOL_ID}/printers/{PRIMARY_ID}/rfid"),
        Some(&rig.admin_auth),
        None,
        Some(&disable_rfid_body),
    )
    .await;
    assert_eq!(st, 200, "disable rfid calibration: {cal_body}");
    let (st, no_rfid_body) = http_request(
        addr,
        "POST",
        &resume_path,
        Some(&rig.supervise_auth),
        None,
        None,
    )
    .await;
    assert_eq!(
        st, 409,
        "resume without RFID-capable printer must fail with 409: {no_rfid_body}"
    );
    assert!(
        no_rfid_body.contains("no RFID-capable printer"),
        "expected clear error message, got: {no_rfid_body}"
    );

    // Re-enable RFID capability on primary (operator replaced media/encoder) and clear faults.
    let enable_rfid_body = serde_json::to_string(&PrinterRfidCalibration {
        rfid_capable: true,
        ..PrinterRfidCalibration::default()
    })
    .expect("serialize calibration");
    let (st, cal_body) = http_request(
        addr,
        "PUT",
        &format!("/api/v1/pools/{POOL_ID}/printers/{PRIMARY_ID}/rfid"),
        Some(&rig.admin_auth),
        None,
        Some(&enable_rfid_body),
    )
    .await;
    assert_eq!(st, 200, "enable rfid calibration: {cal_body}");
    rig.primary.clear_faults().await;

    // Authorized supervisor resumes the paused job -> completes gap-free.
    let (st, resume_body) = http_request(
        addr,
        "POST",
        &resume_path,
        Some(&rig.supervise_auth),
        None,
        None,
    )
    .await;
    assert_eq!(st, 200, "resume response: {resume_body}");
    let resp: PrintJobResponse = serde_json::from_str(&resume_body).expect("parse resume response");
    assert_eq!(resp.job_id, job_id);
    assert_eq!(resp.status, "COMPLETED");
    assert_eq!(resp.total_labels, 6);
    assert_eq!(resp.void_count, 3);
    assert!(resp.ledger_ref.is_some());

    // Job record is now COMPLETED and paused list is empty.
    let (st, job_body) = http_request(
        addr,
        "GET",
        &format!("/api/v1/jobs/{job_id}"),
        Some(&rig.supervise_auth),
        None,
        None,
    )
    .await;
    assert_eq!(st, 200);
    let job_record: PrintJobRecord = serde_json::from_str(&job_body).expect("parse job");
    assert_eq!(job_record.status, "COMPLETED");
    assert_eq!(job_record.printed_count, 6);

    let (st, after_list_body) = http_request(
        addr,
        "GET",
        "/api/v1/rfid/paused-jobs",
        Some(&rig.supervise_auth),
        None,
        None,
    )
    .await;
    assert_eq!(st, 200);
    let after_list: Vec<PausedRfidJobSummary> =
        serde_json::from_str(&after_list_body).expect("parse paused list after resume");
    assert_eq!(after_list.len(), 0);

    // Resuming a non-PAUSED (COMPLETED) job is rejected cleanly with 409.
    let (st, replay_body) = http_request(
        addr,
        "POST",
        &resume_path,
        Some(&rig.supervise_auth),
        None,
        None,
    )
    .await;
    assert_eq!(
        st, 409,
        "resuming COMPLETED job must return 409: {replay_body}"
    );

    // Physical proof: all 6 SSCCs encoded in exact order, zero gaps, zero duplicates.
    let physical = encoded_ssccs(&rig.primary).await;
    assert_eq!(physical, EXPECTED_SSCCS);
    assert_eq!(
        physical.iter().collect::<BTreeSet<_>>().len(),
        EXPECTED_SSCCS.len()
    );

    // SSE proof: RfidPaused and RfidResumed events were emitted.
    let mut saw_paused = false;
    let mut saw_resumed = false;
    while let Ok(Ok(evt)) = tokio::time::timeout(Duration::from_millis(50), events.recv()).await {
        match evt {
            EdgeEvent::RfidPaused {
                job_id: evt_job, ..
            } if evt_job == job_id => saw_paused = true,
            EdgeEvent::RfidResumed {
                job_id: evt_job,
                actor_id,
                resumed_from_sequence,
                sscc,
                ..
            } if evt_job == job_id => {
                assert_eq!(actor_id, rig.supervise_actor_id);
                assert_eq!(resumed_from_sequence, 2);
                assert_eq!(sscc.as_deref(), Some(EXPECTED_SSCCS[2]));
                saw_resumed = true;
            }
            _ => {}
        }
        if saw_paused && saw_resumed {
            break;
        }
    }
    assert!(saw_paused, "expected RfidPaused SSE event");
    assert!(saw_resumed, "expected RfidResumed SSE event");

    // Ledger proof: PRINT_PAUSED, PRINT_RESUMED (with operator identity & sequence boundary),
    // PRINT_COMPLETED (all 6 SSCCs), and hash-chain verification.
    let entries = rig.store.read_ledger_entries(1, 256).expect("read ledger");
    let paused_rows = rows(&entries, PRINT_PAUSED_EVENT_TYPE);
    assert_eq!(paused_rows.len(), 1);
    let resumed_rows = rows(&entries, PRINT_RESUMED_EVENT_TYPE);
    assert_eq!(resumed_rows.len(), 1);
    assert_eq!(resumed_rows[0].job_id.as_deref(), Some(job_id.as_str()));
    assert_eq!(resumed_rows[0].actor_id, rig.supervise_actor_id);
    let resumed_payload =
        decode_deterministic_cbor(&resumed_rows[0].payload_cbor).expect("decode resumed payload");
    assert_eq!(cbor_text(&resumed_payload, "pool_id"), POOL_ID);
    assert_eq!(cbor_u64(&resumed_payload, "resumed_from_sequence"), 2);
    assert_eq!(cbor_u64(&resumed_payload, "remaining_labels"), 4);
    assert_eq!(
        cbor_text(&resumed_payload, "resumed_from_sscc"),
        EXPECTED_SSCCS[2]
    );

    let completed_rows = rows(&entries, "PRINT_COMPLETED");
    assert_eq!(completed_rows.len(), 1);
    let completed_payload =
        decode_deterministic_cbor(&completed_rows[0].payload_cbor).expect("decode completed");
    let Some(CborValue::Array(tags)) = cbor_field(&completed_payload, "rfid") else {
        panic!("PRINT_COMPLETED must carry rfid array");
    };
    let ledger_ssccs: Vec<_> = tags.iter().map(|t| cbor_text(t, "sscc")).collect();
    assert_eq!(ledger_ssccs, EXPECTED_SSCCS);

    rig.store
        .verify_ledger(None)
        .expect("ledger hash chain must verify");

    handle.shutdown().await;
}

#[tokio::test]
async fn paused_rfid_job_survives_edge_restart_and_interleaved_job_without_sscc_gaps_or_duplicates()
{
    let rig = setup_rig().await;
    // Job A (4 labels): labels 0, 1 succeed (SSCC 1, 2); labels 2..=4 fail -> pauses at seq 2.
    for label in 2..=4 {
        rig.primary
            .schedule_fault_at_label(label, FaultKind::DeadChip)
            .await;
    }

    let handle1 = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn edge 1");
    let addr1 = handle1.local_addr();

    let job_a_body = format!(
        r#"{{"pool_id":"{POOL_ID}","template_commit_id":"commit-pallet-v1","variables":{{}},"quantity":4}}"#
    );
    let (st, _) = http_request(
        addr1,
        "POST",
        "/api/v1/print",
        Some(&rig.print_auth),
        Some("job-a-restart-91"),
        Some(&job_a_body),
    )
    .await;
    assert_eq!(st, 409, "job A must pause");

    let paused_before = rig
        .store
        .list_paused_rfid_jobs(Some(POOL_ID))
        .expect("list paused");
    assert_eq!(paused_before.len(), 1);
    let job_a_id = paused_before[0].job_id.clone();

    // Operator clears printer fault and runs an interleaved Job B (2 labels) before resuming Job A.
    // Because Job A released its unused tail back to the lease, Job B consumes SSCCs 3 and 4.
    rig.primary.clear_faults().await;
    let interleaved_body = format!(
        r#"{{"pool_id":"{POOL_ID}","template_commit_id":"commit-pallet-v1","variables":{{}},"quantity":2}}"#
    );
    let (st, body_b) = http_request(
        addr1,
        "POST",
        "/api/v1/print",
        Some(&rig.print_auth),
        Some("job-b-interleaved-91"),
        Some(&interleaved_body),
    )
    .await;
    assert_eq!(st, 201, "job B must succeed: {body_b}");

    // Restart EdgeServer on the same SQLite database.
    handle1.shutdown().await;
    let _ = rig.store.shutdown();

    let clock2 = Arc::new(SystemClock);
    let store2 = EdgeStore::open(
        &EdgeStoreConfig::new(&rig.db_path),
        signing_key(),
        clock2.clone(),
    )
    .expect("reopen store");
    let server2 =
        EdgeServer::new(store2.clone(), clock2, EdgeServerConfig::default()).expect("server2");
    let handle2 = server2
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn edge 2");
    let addr2 = handle2.local_addr();

    // Paused Job A is still listed after restart.
    let (st, list_body) = http_request(
        addr2,
        "GET",
        "/api/v1/rfid/paused-jobs",
        Some(&rig.admin_auth),
        None,
        None,
    )
    .await;
    assert_eq!(st, 200);
    let paused_after: Vec<PausedRfidJobSummary> =
        serde_json::from_str(&list_body).expect("parse paused after restart");
    assert_eq!(paused_after.len(), 1);
    assert_eq!(paused_after[0].job_id, job_a_id);

    // Resume Job A after restart: allocates the exact next unallocated SSCCs (5, 6).
    let (st, resume_body) = http_request(
        addr2,
        "POST",
        &format!("/api/v1/jobs/{job_a_id}/resume"),
        Some(&rig.admin_auth),
        None,
        None,
    )
    .await;
    assert_eq!(st, 200, "resume after restart: {resume_body}");
    let resp: PrintJobResponse = serde_json::from_str(&resume_body).expect("parse resume");
    assert_eq!(resp.status, "COMPLETED");
    assert_eq!(resp.total_labels, 4);

    // Across Job A + Job B, all 6 physical tags form EXPECTED_SSCCS with zero gaps & zero duplicates.
    let physical = encoded_ssccs(&rig.primary).await;
    assert_eq!(physical, EXPECTED_SSCCS);
    assert_eq!(
        physical.iter().collect::<BTreeSet<_>>().len(),
        EXPECTED_SSCCS.len()
    );

    // Verify PRINT_RESUMED recorded SSCC 5 (EXPECTED_SSCCS[4]) as resumed_from_sscc.
    let entries = store2.read_ledger_entries(1, 256).expect("read ledger");
    let resumed_rows = rows(&entries, PRINT_RESUMED_EVENT_TYPE);
    assert_eq!(resumed_rows.len(), 1);
    let resumed_payload =
        decode_deterministic_cbor(&resumed_rows[0].payload_cbor).expect("decode resumed");
    assert_eq!(cbor_u64(&resumed_payload, "resumed_from_sequence"), 2);
    assert_eq!(
        cbor_text(&resumed_payload, "resumed_from_sscc"),
        EXPECTED_SSCCS[4]
    );

    store2
        .verify_ledger(None)
        .expect("ledger hash chain must verify after restart and resume");

    handle2.shutdown().await;
    drop(rig.dir);
}
