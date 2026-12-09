//! Per-printer RFID calibration and the per-printer VOID log (issue #81).

// Rust guideline compliant 2026-12-08

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CreatePrinterEndpointInput, CreatePrinterPoolInput, CreateTemplateCommitInput,
    CreateTemplateInput, EdgeError, EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig,
    PrinterRfidCalibration, PrinterVoidLogEntry, SystemClock,
};
use zetik_spool::{FaultKind, PoolRole, VirtualPrinter, VirtualPrinterConfig};

const POOL: &str = "pool-rfid";
const PRINTER: &str = "printer-zt411r";

fn sscc96_label_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.1",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc81",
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
            "filter_value": 2
        }
    }))
    .expect("serialize IR")
}

async fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    auth: &str,
    body: &str,
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: {auth}\r\nIdempotency-Key: {method}-{path}-{}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len(),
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

struct Rig {
    store: EdgeStore,
    printer: zetik_spool::VirtualPrinterHandle,
    server: EdgeServer,
    print_auth: String,
    supervise_auth: String,
    admin_auth: String,
    _dir: tempfile::TempDir,
}

async fn rig() -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[81_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let auth = |name: &str, scope: ApiKeyScope| {
        let issued = store
            .create_api_key(name, scope, None, "test-bootstrap")
            .expect("api key");
        format!("Bearer {}", issued.api_key)
    };
    let print_auth = auth("rfid-line", ApiKeyScope::Print);
    let supervise_auth = auth("rfid-supervisor", ApiKeyScope::Supervise);
    let admin_auth = auth("rfid-admin", ApiKeyScope::Admin);
    let loopback_any_port = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("RFID-ZT411")
            .with_rfid_tid_seed(0x0081_0081)
            .with_tcp_bind(loopback_any_port)
            .with_snmp_bind(loopback_any_port),
    )
    .await
    .expect("virtual printer");
    let printer_addr = printer.tcp_addr();
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some(POOL.to_owned()),
            name: "RFID Pool".to_owned(),
            site_id: "site-local".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 4,
        })
        .expect("create pool");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some(PRINTER.to_owned()),
            pool_id: POOL.to_owned(),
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
        print_auth,
        supervise_auth,
        admin_auth,
        _dir: dir,
    }
}

fn print_body(quantity: u32) -> String {
    format!(
        r#"{{"pool_id":"{POOL}","template_commit_id":"commit-pallet-v1","variables":{{}},"quantity":{quantity}}}"#
    )
}

const CALIBRATION_PATH: &str = "/api/v1/pools/pool-rfid/printers/printer-zt411r/rfid";
const VOID_LOG_PATH: &str = "/api/v1/pools/pool-rfid/printers/printer-zt411r/rfid/voids";

fn calibration(max_consecutive_voids: u32) -> PrinterRfidCalibration {
    PrinterRfidCalibration {
        rfid_capable: true,
        max_attempts: 5,
        void_length_dots: Some(120),
        write_power: Some(25),
        encode_position: Some("B30".to_owned()),
        max_consecutive_voids,
    }
}

#[tokio::test]
async fn new_printer_has_default_calibration_and_updates_persist() {
    let rig = rig().await;
    let endpoints = rig.store.list_printer_endpoints(Some(POOL)).expect("list");
    let default = &endpoints[0].rfid;
    assert!(!default.rfid_capable);
    assert_eq!(default.max_attempts, 3);
    assert_eq!(default.max_consecutive_voids, 3);
    assert_eq!(default.void_length_dots, None);
    assert_eq!(default.write_power, None);
    assert_eq!(default.encode_position, None);

    let updated = rig
        .store
        .update_printer_rfid_calibration(POOL, PRINTER, calibration(4))
        .expect("update calibration");
    assert_eq!(updated.rfid, calibration(4));
    let endpoints = rig.store.list_printer_endpoints(Some(POOL)).expect("list");
    assert_eq!(endpoints[0].rfid, calibration(4));

    let missing =
        rig.store
            .update_printer_rfid_calibration(POOL, "printer-unknown", calibration(4));
    assert!(
        matches!(missing, Err(EdgeError::NotFound(_))),
        "{missing:?}"
    );
}

#[tokio::test]
async fn invalid_calibration_is_rejected() {
    let rig = rig().await;
    let bad = [
        PrinterRfidCalibration {
            max_attempts: 0,
            ..calibration(3)
        },
        PrinterRfidCalibration {
            max_attempts: 11,
            ..calibration(3)
        },
        PrinterRfidCalibration {
            void_length_dots: Some(0),
            ..calibration(3)
        },
        PrinterRfidCalibration {
            write_power: Some(31),
            ..calibration(3)
        },
        PrinterRfidCalibration {
            encode_position: Some("X10".to_owned()),
            ..calibration(3)
        },
        calibration(0),
    ];
    for candidate in bad {
        let result = rig
            .store
            .update_printer_rfid_calibration(POOL, PRINTER, candidate.clone());
        assert!(
            matches!(result, Err(EdgeError::BadRequest(_))),
            "{candidate:?} must be rejected, got {result:?}"
        );
    }
}

#[tokio::test]
async fn calibrated_printer_emits_its_rfid_parameters_and_exposes_capability() {
    let rig = rig().await;
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();
    let body = serde_json::to_string(&calibration(3)).expect("calibration JSON");

    let (status, _) = request(addr, "PUT", CALIBRATION_PATH, &rig.print_auth, &body).await;
    assert_eq!(status, 403, "print scope must not edit calibration");
    let (status, resp) = request(addr, "PUT", CALIBRATION_PATH, &rig.admin_auth, &body).await;
    assert_eq!(status, 200, "calibration response: {resp}");

    let (status, pools) = request(addr, "GET", "/api/v1/pools", &rig.supervise_auth, "").await;
    assert_eq!(status, 200, "pools response: {pools}");
    let pools: serde_json::Value = serde_json::from_str(&pools).expect("pools JSON");
    assert_eq!(pools[0]["endpoints"][0]["rfid"]["rfid_capable"], true);

    let (status, resp) = request(
        addr,
        "POST",
        "/api/v1/print",
        &rig.print_auth,
        &print_body(1),
    )
    .await;
    assert_eq!(status, 201, "print response: {resp}");
    let labels = rig.printer.printed_labels().await;
    assert_eq!(labels.len(), 1);
    let zpl = String::from_utf8_lossy(&labels[0]);
    assert!(
        zpl.contains("^RW25,25\n^RS8,B30,120,5,N\n"),
        "calibrated ^RW/^RS expected: {zpl}"
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn consecutive_void_threshold_comes_from_the_printer_profile() {
    let rig = rig().await;
    rig.store
        .update_printer_rfid_calibration(POOL, PRINTER, calibration(2))
        .expect("update calibration");
    rig.printer.inject_fault(FaultKind::DeadChip).await;
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    let (status, body) = request(
        handle.local_addr(),
        "POST",
        "/api/v1/print",
        &rig.print_auth,
        &print_body(3),
    )
    .await;
    assert_eq!(status, 409, "print response: {body}");
    assert_eq!(rig.printer.printed_count().await, 2);

    handle.shutdown().await;
}

#[tokio::test]
async fn void_log_lists_the_printer_voids_with_job_serial_attempt_and_reason() {
    let rig = rig().await;
    rig.printer
        .schedule_fault_at_label(1, FaultKind::DeadChip)
        .await;
    let handle = rig
        .server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let (status, resp) = request(
        addr,
        "POST",
        "/api/v1/print",
        &rig.print_auth,
        &print_body(3),
    )
    .await;
    assert_eq!(status, 201, "print response: {resp}");
    let job: serde_json::Value = serde_json::from_str(&resp).expect("print JSON");

    let (status, _) = request(addr, "GET", VOID_LOG_PATH, &rig.print_auth, "").await;
    assert_eq!(status, 403, "print scope must not read the VOID log");
    let (status, log) = request(addr, "GET", VOID_LOG_PATH, &rig.supervise_auth, "").await;
    assert_eq!(status, 200, "void log response: {log}");
    let log: Vec<PrinterVoidLogEntry> = serde_json::from_str(&log).expect("void log JSON");
    assert_eq!(log.len(), 1);
    let entry = &log[0];
    assert_eq!(Some(entry.job_id.as_str()), job["job_id"].as_str());
    assert_eq!(entry.sscc.as_deref(), Some("006141410000000029"));
    assert_eq!(entry.attempt, 1);
    assert_eq!(entry.reason, "no_read_back");
    assert_eq!(entry.read_back_epc, None);
    assert_ne!(entry.occurred_at, "");

    let other = "/api/v1/pools/pool-rfid/printers/printer-other/rfid/voids";
    let (status, log) = request(addr, "GET", other, &rig.supervise_auth, "").await;
    assert_eq!(status, 404, "unknown printer must 404: {log}");

    handle.shutdown().await;
}
