//! RFID failover after consecutive VOIDs, and pause without an RFID backup (issue #82).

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
    EdgeStore, EdgeStoreConfig, PrintJobResponse, PrinterRfidCalibration, SystemClock,
    VOID_RFID_EVENT_TYPE, decode_deterministic_cbor,
};
use zetik_spool::{
    FaultKind, PoolRole, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle,
};

const EXPECTED_SSCCS: [&str; 3] = [
    "006141410000000012",
    "006141410000000029",
    "006141410000000036",
];

const POOL_ID: &str = "pool-rfid";
const PRIMARY_ID: &str = "printer-primary";
const BACKUP_ID: &str = "printer-backup";

const BODY: &str = r#"{"pool_id":"pool-rfid","template_commit_id":"commit-pallet-v1","variables":{},"quantity":3}"#;

fn sscc96_label_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc82",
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

async fn post_json(addr: SocketAddr, auth: &str, idem: &str, body: &str) -> (u16, String) {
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

struct Rig {
    store: EdgeStore,
    primary: VirtualPrinterHandle,
    backup: VirtualPrinterHandle,
    server: EdgeServer,
    auth: String,
    _dir: tempfile::TempDir,
}

async fn spawn_printer(name: &str) -> VirtualPrinterHandle {
    let loopback_any_port = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    VirtualPrinter::spawn(
        VirtualPrinterConfig::new(name)
            .with_rfid_tid_seed(0x1234_5678)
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

/// Builds an RFID-capable primary and a backup whose encoder is `backup_rfid_capable`.
async fn rig(backup_rfid_capable: bool) -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[82_u8; 64]).expect("key");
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
    let primary = spawn_printer("RFID-PRIMARY").await;
    let backup = spawn_printer("RFID-BACKUP").await;
    add_printer(&store, PRIMARY_ID, PoolRole::Primary, &primary, true);
    add_printer(
        &store,
        BACKUP_ID,
        PoolRole::StandbyFailover,
        &backup,
        backup_rfid_capable,
    );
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
        backup,
        server,
        auth: format!("Bearer {}", print_key.api_key),
        _dir: dir,
    }
}

#[tokio::test]
async fn consecutive_voids_fail_the_job_over_to_the_rfid_backup_at_the_cursor() {
    let rig = rig(true).await;
    // Label 0 verifies, then three dead chips in a row hit the second serial.
    for label in 1..=3 {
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

    let (status, body) = post_json(handle.local_addr(), &rig.auth, "failover-1", BODY).await;
    assert_eq!(status, 201, "print response: {body}");
    let resp: PrintJobResponse = serde_json::from_str(&body).expect("print response JSON");
    assert_eq!(resp.total_labels, 3);
    assert_eq!(resp.void_count, 3);

    // The primary printed one good tag, the backup resumed at the cursor.
    assert_eq!(encoded_ssccs(&rig.primary).await, [EXPECTED_SSCCS[0]]);
    assert_eq!(rig.primary.voided_labels().await.len(), 3);
    assert_eq!(
        encoded_ssccs(&rig.backup).await,
        [EXPECTED_SSCCS[1], EXPECTED_SSCCS[2]]
    );
    assert_eq!(rig.backup.voided_labels().await.len(), 0);

    let failover = resp
        .failovers
        .iter()
        .find(|fo| fo.from_printer_id == PRIMARY_ID)
        .expect("RFID failover in the response");
    assert_eq!(failover.to_printer_id, BACKUP_ID);
    assert_eq!(failover.at_sequence, 1);

    // FAILOVER_TRIGGERED names the source, the target and the serial cursor.
    let entries = rig.store.read_ledger_entries(1, 64).expect("read ledger");
    let failovers: Vec<_> = entries
        .iter()
        .filter(|e| e.event_type == "FAILOVER_TRIGGERED")
        .collect();
    assert_eq!(failovers.len(), 1);
    assert_eq!(failovers[0].job_id.as_deref(), Some(resp.job_id.as_str()));
    let payload = decode_deterministic_cbor(&failovers[0].payload_cbor).expect("decode failover");
    assert_eq!(cbor_text(&payload, "from_printer_id"), PRIMARY_ID);
    assert_eq!(cbor_text(&payload, "to_printer_id"), BACKUP_ID);
    assert_eq!(cbor_text(&payload, "reason"), "rfid_consecutive_voids");
    assert_eq!(cbor_text(&payload, "sscc"), EXPECTED_SSCCS[1]);
    assert_eq!(
        cbor_field(&payload, "at_sequence"),
        Some(&CborValue::Unsigned(1))
    );
    assert_eq!(
        cbor_field(&payload, "consecutive_voids"),
        Some(&CborValue::Unsigned(3))
    );
    rig.store
        .verify_ledger(None)
        .expect("ledger chain verifies");

    // The team lead gets an `rfid_failover` alert before the job completes.
    let mut alert = None;
    loop {
        let evt = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("event in time")
            .expect("event channel open");
        match evt {
            EdgeEvent::RfidFailover {
                record,
                sscc,
                consecutive_voids,
                ..
            } => alert = Some((record, sscc, consecutive_voids)),
            EdgeEvent::JobCompleted { .. } => break,
            _ => {}
        }
    }
    let (record, sscc, consecutive_voids) = alert.expect("rfid_failover event");
    assert_eq!(record.from_printer_id, PRIMARY_ID);
    assert_eq!(record.to_printer_id, BACKUP_ID);
    assert_eq!(record.at_sequence, 1);
    assert_eq!(sscc.as_deref(), Some(EXPECTED_SSCCS[1]));
    assert_eq!(consecutive_voids, 3);

    handle.shutdown().await;
}

#[tokio::test]
async fn without_an_rfid_backup_the_job_pauses_and_never_reaches_the_plain_printer() {
    let rig = rig(false).await;
    rig.primary.inject_fault(FaultKind::DeadChip).await;
    let mut events = rig.server.subscribe_events();
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, body) = post_json(handle.local_addr(), &rig.auth, "pause-1", BODY).await;
    assert_eq!(status, 409, "print response: {body}");
    assert_eq!(rig.primary.printed_count().await, 3);
    assert_eq!(rig.backup.printed_count().await, 0);

    let entries = rig.store.read_ledger_entries(1, 64).expect("read ledger");
    assert!(
        entries.iter().all(|e| e.event_type != "FAILOVER_TRIGGERED"),
        "no failover without an RFID backup"
    );
    let job_id = entries
        .iter()
        .find(|e| e.event_type == VOID_RFID_EVENT_TYPE)
        .and_then(|e| e.job_id.clone())
        .expect("voided job id");
    let job = rig
        .store
        .get_print_job(&job_id)
        .expect("get job")
        .expect("job exists");
    assert_eq!(job.status, "PAUSED");

    let paused = loop {
        let evt = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("event in time")
            .expect("event channel open");
        if let EdgeEvent::RfidPaused {
            job_id: paused_job,
            printer_id,
            sequence,
            sscc,
            consecutive_voids,
            ..
        } = evt
        {
            break (paused_job, printer_id, sequence, sscc, consecutive_voids);
        }
    };
    assert_eq!(
        paused,
        (
            job_id,
            Some(PRIMARY_ID.to_owned()),
            0,
            Some(EXPECTED_SSCCS[0].to_owned()),
            3
        )
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn voids_below_the_threshold_stay_on_the_primary() {
    let rig = rig(true).await;
    // Two dead chips on one serial, then a verified tag resets the streak,
    // then two more dead chips on the next serial.
    for label in [1, 2, 4, 5] {
        rig.primary
            .schedule_fault_at_label(label, FaultKind::DeadChip)
            .await;
    }
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, body) = post_json(handle.local_addr(), &rig.auth, "below-1", BODY).await;
    assert_eq!(status, 201, "print response: {body}");
    let resp: PrintJobResponse = serde_json::from_str(&body).expect("print response JSON");
    assert_eq!(resp.void_count, 4);
    assert!(resp.failovers.is_empty(), "failovers: {:?}", resp.failovers);
    assert_eq!(encoded_ssccs(&rig.primary).await, EXPECTED_SSCCS);
    assert_eq!(rig.backup.printed_count().await, 0);

    handle.shutdown().await;
}

/// Sets `write_power` on an RFID-capable printer of the test pool.
fn set_write_power(store: &EdgeStore, printer_id: &str, write_power: u8) {
    store
        .update_printer_rfid_calibration(
            POOL_ID,
            printer_id,
            PrinterRfidCalibration {
                rfid_capable: true,
                write_power: Some(write_power),
                ..PrinterRfidCalibration::default()
            },
        )
        .expect("set calibration");
}

/// Whether every label payload carries the `^RW` write power `power`.
fn all_use_write_power(labels: &[Vec<u8>], power: u8) -> bool {
    let needle = format!("^RW{power},{power}");
    !labels.is_empty()
        && labels
            .iter()
            .all(|label| String::from_utf8_lossy(label).contains(&needle))
}

#[tokio::test]
async fn the_backup_encodes_with_its_own_calibration_after_failover() {
    let rig = rig(true).await;
    set_write_power(&rig.store, PRIMARY_ID, 12);
    set_write_power(&rig.store, BACKUP_ID, 27);
    for label in 1..=3 {
        rig.primary
            .schedule_fault_at_label(label, FaultKind::DeadChip)
            .await;
    }
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, body) = post_json(handle.local_addr(), &rig.auth, "calibration-1", BODY).await;
    assert_eq!(status, 201, "print response: {body}");
    assert_eq!(
        encoded_ssccs(&rig.backup).await,
        [EXPECTED_SSCCS[1], EXPECTED_SSCCS[2]]
    );
    assert!(
        all_use_write_power(&rig.primary.printed_labels().await, 12),
        "the primary encodes at its own write power"
    );
    assert!(
        all_use_write_power(&rig.backup.printed_labels().await, 27),
        "the backup encodes at its own write power, not the primary's"
    );

    handle.shutdown().await;
}
