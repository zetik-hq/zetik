//! Integration tests for server-side Auto-Print on Stable Weight (Issue #70).

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "Integration tests panic via expect on test setup and exercise end-to-end weighing scenarios"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tempfile::tempdir;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::{TcpListener, TcpStream};
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, AutoPrintAction, AutoPrintConfig, AutoPrintPhase, AutoPrintStateMachine,
    AutoPrintTriggeredEvent, CreatePrinterEndpointInput, CreatePrinterPoolInput, CreateScaleInput,
    CreateStationOperatorInput, CreateTemplateCommitInput, CreateTemplateInput, EdgeEvent,
    EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig, Gs1Weight310n, ScaleProtocol,
    ScaleStatus, ScaleTransportType, ScaleWeightSnapshot, SerialParity, StationOperatorRole,
    StationWorkOrderStatus, SystemClock, UpsertStationProductInput, UpsertStationProfileInput,
    UpsertStationWorkOrderInput, WeightToleranceBounds, format_gs1_310n,
};
use zetik_spool::{PoolRole, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle};

fn assert_send_sync<T: Send + Sync>() {}

fn make_reading(
    net_mg: i64,
    tare_mg: i64,
    stable: bool,
    status: ScaleStatus,
) -> ScaleWeightSnapshot {
    ScaleWeightSnapshot {
        scale_id: "scale-line-1".to_owned(),
        weight_mg: net_mg,
        gross_mg: net_mg + tare_mg,
        tare_mg,
        net_mg,
        unit: "mg".to_owned(),
        unit_raw: "g".to_owned(),
        stable,
        status,
        timestamp_utc: "2026-12-08T12:00:00Z".to_owned(),
    }
}

#[test]
fn auto_print_public_types_are_send_and_sync() {
    assert_send_sync::<AutoPrintConfig>();
    assert_send_sync::<AutoPrintPhase>();
    assert_send_sync::<WeightToleranceBounds>();
    assert_send_sync::<Gs1Weight310n>();
    assert_send_sync::<AutoPrintAction>();
    assert_send_sync::<AutoPrintStateMachine>();
    assert_send_sync::<AutoPrintTriggeredEvent>();
    assert_send_sync::<zetik_edge::AutoPrintStep>();
}

#[test]
fn remaining_crate_root_types_are_send_and_sync() {
    assert_send_sync::<zetik_edge::AssistExtendRequest>();
    assert_send_sync::<zetik_edge::AssistKillRequest>();
    assert_send_sync::<zetik_edge::AssistStartRequest>();
    assert_send_sync::<zetik_edge::EdgePrintRequest>();
    assert_send_sync::<zetik_edge::Migration>();
    assert_send_sync::<zetik_edge::MqttPrinterWearSnapshot>();
    assert_send_sync::<zetik_edge::PrinterRfidCalibration>();
    assert_send_sync::<zetik_edge::PrinterVoidLogEntry>();
}

#[test]
fn gs1_310n_formats_exact_integer_milligrams_without_floats() {
    // 1.250 kg = 1_250_000 mg -> (3103)001250
    let w3 = format_gs1_310n(1_250_000, 3).expect("3103");
    assert_eq!(w3.ai, "3103");
    assert_eq!(w3.value, "001250");
    assert_eq!(w3.element_string, "3103001250");
    assert_eq!(w3.hri, "(3103)001250");

    // 254.6 g = 254_600 mg -> rounds half-up to 255 g = (3103)000255
    let w3_round = format_gs1_310n(254_600, 3).expect("3103 round");
    assert_eq!(w3_round.value, "000255");

    // 1.256 kg = 1_256_000 mg with 2 decimals -> (3102)000126
    let w2 = format_gs1_310n(1_256_000, 2).expect("3102");
    assert_eq!(w2.ai, "3102");
    assert_eq!(w2.value, "000126");

    // Negative weight or decimals > 6 rejected
    assert!(format_gs1_310n(-1, 3).is_err());
    assert!(format_gs1_310n(100_000, 7).is_err());
}

#[test]
fn state_machine_enforces_debounce_tolerance_faults_and_zero_return_hysteresis() {
    let config = AutoPrintConfig {
        enabled: true,
        debounce_ms: 300,
        min_weight_mg: 10_000,
        zero_return_mg: 5_000,
        gs1_310n_decimals: 3,
    };
    let bounds = WeightToleranceBounds {
        min_target_mg: Some(240_000),
        max_target_mg: Some(265_000),
    };
    let mut sm = AutoPrintStateMachine::new();
    assert_eq!(sm.phase(), AutoPrintPhase::Idle);

    // Unstable weight enters WEIGHING
    let step = sm.evaluate(
        "st-1",
        &make_reading(250_000, 20_000, false, ScaleStatus::Motion),
        &config,
        bounds,
        1_000,
        true,
    );
    assert_eq!(step.phase, AutoPrintPhase::Weighing);
    assert_eq!(step.action, AutoPrintAction::None);

    // Out-of-tolerance stabilized weight rejects without printing
    let step = sm.evaluate(
        "st-1",
        &make_reading(180_000, 20_000, true, ScaleStatus::Ok),
        &config,
        bounds,
        1_500,
        true,
    );
    assert_eq!(step.phase, AutoPrintPhase::OutOfTolerance);
    assert!(step.alert.is_some());
    assert_eq!(step.action, AutoPrintAction::None);

    // Faulted reading (OVERLOAD / UNDERLOAD / DISCONNECTED) never prints
    for fault in [
        ScaleStatus::Overload,
        ScaleStatus::Underload,
        ScaleStatus::Disconnected,
    ] {
        let step = sm.evaluate(
            "st-1",
            &make_reading(250_000, 20_000, true, fault),
            &config,
            bounds,
            2_000,
            true,
        );
        assert_eq!(step.phase, AutoPrintPhase::ScaleFault);
        assert_eq!(step.action, AutoPrintAction::None);
    }

    // Valid stable weight starts STABLE_PENDING debounce at t=3000
    let step = sm.evaluate(
        "st-1",
        &make_reading(252_000, 20_000, true, ScaleStatus::Ok),
        &config,
        bounds,
        3_000,
        true,
    );
    assert_eq!(step.phase, AutoPrintPhase::StablePending);
    assert_eq!(step.action, AutoPrintAction::None);

    // Before debounce_ms (t=3299), still STABLE_PENDING
    let step = sm.evaluate(
        "st-1",
        &make_reading(252_000, 20_000, true, ScaleStatus::Ok),
        &config,
        bounds,
        3_299,
        true,
    );
    assert_eq!(step.phase, AutoPrintPhase::StablePending);
    assert_eq!(step.action, AutoPrintAction::None);

    // At t=3300 (>= 300ms), triggers exactly one print and enters WAIT_ZERO_RETURN
    let step = sm.evaluate(
        "st-1",
        &make_reading(252_000, 20_000, true, ScaleStatus::Ok),
        &config,
        bounds,
        3_300,
        true,
    );
    assert_eq!(step.phase, AutoPrintPhase::WaitZeroReturn);
    match step.action {
        AutoPrintAction::TriggerPrint {
            cycle_id,
            idempotency_key,
            net_mg,
            tare_mg,
            ..
        } => {
            assert_eq!(cycle_id, 1);
            assert_eq!(net_mg, 252_000);
            assert_eq!(tare_mg, 20_000);
            assert_ne!(idempotency_key, "");
        }
        AutoPrintAction::None => panic!("expected TriggerPrint after debounce"),
    }

    // Leaving tray on platter never triggers a second print
    let step = sm.evaluate(
        "st-1",
        &make_reading(252_000, 20_000, true, ScaleStatus::Ok),
        &config,
        bounds,
        4_500,
        true,
    );
    assert_eq!(step.phase, AutoPrintPhase::WaitZeroReturn);
    assert_eq!(step.action, AutoPrintAction::None);

    // Weight dropping to 6_000 mg (> zero_return_mg 5_000) still does not re-arm
    let step = sm.evaluate(
        "st-1",
        &make_reading(6_000, 20_000, true, ScaleStatus::Ok),
        &config,
        bounds,
        5_000,
        true,
    );
    assert_eq!(step.phase, AutoPrintPhase::WaitZeroReturn);
    assert_eq!(step.action, AutoPrintAction::None);

    // Dropping to <= zero_return_mg (5_000 mg) re-arms to IDLE
    let step = sm.evaluate(
        "st-1",
        &make_reading(5_000, 20_000, true, ScaleStatus::Ok),
        &config,
        bounds,
        5_500,
        true,
    );
    assert_eq!(step.phase, AutoPrintPhase::Idle);
    assert_eq!(step.action, AutoPrintAction::None);

    // Next tray triggers cycle 2 after debounce
    let _ = sm.evaluate(
        "st-1",
        &make_reading(248_000, 20_000, true, ScaleStatus::Ok),
        &config,
        bounds,
        6_000,
        true,
    );
    let step = sm.evaluate(
        "st-1",
        &make_reading(248_000, 20_000, true, ScaleStatus::Ok),
        &config,
        bounds,
        6_350,
        true,
    );
    assert_eq!(step.phase, AutoPrintPhase::WaitZeroReturn);
    match step.action {
        AutoPrintAction::TriggerPrint {
            cycle_id, net_mg, ..
        } => {
            assert_eq!(cycle_id, 2);
            assert_eq!(net_mg, 248_000);
        }
        AutoPrintAction::None => panic!("expected cycle 2 TriggerPrint"),
    }
}

struct HttpResponse {
    status: u16,
    headers: String,
    body: Vec<u8>,
}

impl HttpResponse {
    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|err| {
            panic!(
                "invalid JSON (status {}): {err}\nraw: {}",
                self.status,
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    fn set_cookie_pair(&self, cookie_name: &str) -> Option<String> {
        let prefix = format!("{cookie_name}=");
        for line in self.headers.lines() {
            if let Some((name, val)) = line.split_once(':')
                && name.trim().eq_ignore_ascii_case("set-cookie")
            {
                let first = val.trim().split(';').next().unwrap_or("");
                if first.starts_with(&prefix) {
                    return Some(first.to_owned());
                }
            }
        }
        None
    }
}

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let body_bytes = body.unwrap_or("");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in extra_headers {
        req.push_str(k);
        req.push_str(": ");
        req.push_str(v);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    req.push_str(body_bytes);

    stream.write_all(req.as_bytes()).await.expect("write req");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read resp");

    let split_pos = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP delimiter");
    let head = String::from_utf8_lossy(&raw[..split_pos]).into_owned();
    let resp_body = raw[split_pos + 4..].to_vec();
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("status");
    HttpResponse {
        status,
        headers: head,
        body: resp_body,
    }
}

/// Upper bound for any single wait on the asynchronous weighing pipeline.
///
/// The scale poller, debounce timer, and spooler all run on background tasks. On a
/// loaded CI runner or a parallel `cargo test` they can lag by seconds, so waits poll
/// for the observable outcome with this generous deadline instead of sleeping for a
/// fixed time and asserting.
const PIPELINE_DEADLINE: Duration = Duration::from_secs(20);

/// Delay between two polls of an observable outcome.
const POLL_INTERVAL: Duration = Duration::from_millis(20);

/// Polls the station state endpoint until `weighing_phase` equals `expected`.
async fn wait_for_phase(addr: SocketAddr, cookie: &str, expected: &str) {
    let mut last = serde_json::Value::Null;
    let reached = tokio::time::timeout(PIPELINE_DEADLINE, async {
        loop {
            let state = http_request(
                addr,
                "GET",
                "/api/v1/stations/station-weigh-1/state",
                None,
                &[("Cookie", cookie)],
            )
            .await
            .json();
            if state["weighing_phase"] == expected {
                break;
            }
            last = state["weighing_phase"].clone();
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
    .await;
    assert!(
        reached.is_ok(),
        "weighing_phase never reached {expected}; last seen {last}"
    );
}

/// Polls the virtual printer until it holds exactly `expected` labels.
async fn wait_for_label_count(printer: &VirtualPrinterHandle, expected: usize) -> Vec<Vec<u8>> {
    let mut labels = Vec::new();
    let reached = tokio::time::timeout(PIPELINE_DEADLINE, async {
        loop {
            labels = printer.printed_labels().await;
            if labels.len() >= expected {
                break;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
    .await;
    assert!(
        reached.is_ok(),
        "printer never reached {expected} labels; holds {}",
        labels.len()
    );
    labels
}

struct MockSicsScale {
    addr: SocketAddr,
    frame: Arc<Mutex<String>>,
    commands: Arc<Mutex<Vec<String>>>,
}

impl MockSicsScale {
    async fn spawn(initial_frame: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock scale");
        let addr = listener.local_addr().expect("scale addr");
        let frame = Arc::new(Mutex::new(initial_frame.to_owned()));
        let commands = Arc::new(Mutex::new(Vec::new()));

        let frame_clone = Arc::clone(&frame);
        let commands_clone = Arc::clone(&commands);
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let frame_inner = Arc::clone(&frame_clone);
                let commands_inner = Arc::clone(&commands_clone);
                tokio::spawn(async move {
                    let (read_half, mut write_half) = socket.into_split();
                    let mut reader = BufReader::new(read_half);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line).await {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                let cmd = line.trim().to_owned();
                                if cmd == "T" || cmd == "Z" {
                                    commands_inner
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .push(cmd.clone());
                                    let _ = write_half.write_all(b"T S       0.0 g\r\n").await;
                                } else {
                                    let resp = frame_inner
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                                        .clone();
                                    let _ = write_half.write_all(resp.as_bytes()).await;
                                }
                            }
                        }
                    }
                });
            }
        });

        Self {
            addr,
            frame,
            commands,
        }
    }

    fn set_frame(&self, next: &str) {
        next.clone_into(
            &mut self
                .frame
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
    }

    fn received_commands(&self) -> Vec<String> {
        self.commands
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

fn catch_weight_gs1_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc70",
        "canvas": {
            "width_um": 100_000,
            "height_um": 50_000,
            "corner_radius_um": 0,
            "gap_um": 3_000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "variables": {
            "product_name": { "type": "string", "max_length": 64 },
            "gtin": { "type": "string", "max_length": 14 },
            "lot": { "type": "string", "max_length": 32 },
            "gs1_310n_value": { "type": "string", "max_length": 6 }
        },
        "layers": [
            {
                "type": "barcode_1d",
                "layer_id": "gs1_weight_bc",
                "x_um": 4_000,
                "y_um": 8_000,
                "width_um": 90_000,
                "height_um": 24_000,
                "symbology": "gs1_128",
                "target_module_um": 250,
                "quiet_zone_modules": 10,
                "show_human_readable": true,
                "gs1_elements": [
                    { "ai": "01", "expr": "gtin" },
                    { "ai": "3103", "expr": "gs1_310n_value" },
                    { "ai": "10", "expr": "lot" }
                ],
                "rotation": 0
            }
        ]
    }))
    .expect("serialize catch-weight IR")
}

#[tokio::test]
async fn end_to_end_auto_print_debounce_tolerance_hysteresis_gs1_310n_and_ledger() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[70_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("open store");

    // 1. Virtual TCP 9100 printer + loopback SICS scale emulator
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("WEIGH-PRN")
            .with_tcp_bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .with_snmp_bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)),
    )
    .await
    .expect("spawn virtual printer");
    let printer_addr = printer.tcp_addr();
    let mock_scale = MockSicsScale::spawn("S S       0.0 g\r\n").await;

    // 2. Provision template, printer pool, scale, product (240..265g), OF, operator, station profile
    let tpl = store
        .create_template(CreateTemplateInput {
            id: Some("tpl-catch-weight".to_owned()),
            tenant_id: "local".to_owned(),
            slug: "catch-weight".to_owned(),
            name: "Catch Weight GS1-128".to_owned(),
            description: "Catch weight salmon tray".to_owned(),
        })
        .expect("create template");
    store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("commit-catch-weight-v1".to_owned()),
            template_id: tpl.id.clone(),
            parent_commit_id: None,
            ir_payload: catch_weight_gs1_ir_json(),
            commit_message: "initial catch-weight commit".to_owned(),
            author_id: "qa-admin".to_owned(),
            activate: true,
        })
        .expect("create commit");

    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-weigh-1".to_owned()),
            name: "Weighing Pool 1".to_owned(),
            site_id: "site-local".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 4,
        })
        .expect("create pool");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prt-weigh-1".to_owned()),
            pool_id: "pool-weigh-1".to_owned(),
            name: "Weigh Printer 1".to_owned(),
            host: printer_addr.ip().to_string(),
            port: printer_addr.port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create endpoint");

    store
        .create_scale(&CreateScaleInput {
            id: Some("scale-weigh-1".to_owned()),
            name: "Weigh Table 1".to_owned(),
            protocol: ScaleProtocol::MettlerToledoSics,
            transport_type: ScaleTransportType::Tcp,
            host: Some(mock_scale.addr.ip().to_string()),
            port: Some(mock_scale.addr.port()),
            device_path: None,
            baud_rate: Some(9_600),
            data_bits: Some(8),
            parity: Some(SerialParity::None),
            stop_bits: Some(1),
            poll_interval_ms: Some(25),
            allow_remote_tare_zero: Some(false),
            enabled: Some(true),
        })
        .expect("create scale");

    let product = store
        .create_station_product(UpsertStationProductInput {
            id: Some("prod-salmon".to_owned()),
            sku: "SALMON-250".to_owned(),
            gtin: "03760123456784".to_owned(),
            name: "Atlantic Salmon 250g".to_owned(),
            min_target_mg: Some(240_000),
            max_target_mg: Some(265_000),
            photo_mime: None,
            photo_base64: None,
            metadata: serde_json::json!({}),
        })
        .expect("create product");

    let wo = store
        .create_station_work_order(UpsertStationWorkOrderInput {
            id: Some("wo-weigh-1".to_owned()),
            of_number: "OF-WEIGH-001".to_owned(),
            product_id: product.id,
            locked_lot: "LOT2601".to_owned(),
            target_quantity: 100,
            status: StationWorkOrderStatus::Active,
            metadata: serde_json::json!({}),
        })
        .expect("create work order");

    store
        .create_station_operator(&CreateStationOperatorInput {
            id: Some("op-bob".to_owned()),
            display_name: "Bob Operator".to_owned(),
            badge: "BADGE-BOB-70".to_owned(),
            pin: Some("1234".to_owned()),
            role: StationOperatorRole::Operator,
            active: true,
        })
        .expect("create operator");

    store
        .create_station_profile(UpsertStationProfileInput {
            id: Some("station-weigh-1".to_owned()),
            name: "Weigh Station 1".to_owned(),
            template_id: tpl.id,
            pool_id: "pool-weigh-1".to_owned(),
            scale_id: Some("scale-weigh-1".to_owned()),
            auto_print_config: serde_json::json!({
                "enabled": true,
                "debounce_ms": 120,
                "min_weight_mg": 10_000,
                "zero_return_mg": 5_000,
                "gs1_310n_decimals": 3
            }),
            match_verify_config: serde_json::json!({}),
            allow_remote_tare_zero: false,
            reprint_reasons: vec!["DAMAGED_LABEL".to_owned()],
            max_reprints_per_job: None,
            visible_fields: vec![],
        })
        .expect("create station profile");

    let admin_key = store
        .create_api_key("admin-key", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key")
        .api_key;

    let server =
        EdgeServer::new(store.clone(), clock, EdgeServerConfig::default()).expect("create server");
    let mut events_sub = server.subscribe_events();
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn server");
    let addr = handle.local_addr();

    // 3. Operator signs in and selects active Work Order
    let login_resp = http_request(
        addr,
        "POST",
        "/api/v1/stations/station-weigh-1/auth/login",
        Some(r#"{"badge":"BADGE-BOB-70"}"#),
        &[],
    )
    .await;
    assert_eq!(login_resp.status, 200);
    let station_cookie = login_resp
        .set_cookie_pair("zetik_station_session")
        .expect("station session cookie");

    let select_resp = http_request(
        addr,
        "POST",
        "/api/v1/stations/station-weigh-1/select-work-order",
        Some(&format!(r#"{{"work_order_id":"{}"}}"#, wo.work_order.id)),
        &[("Cookie", &station_cookie)],
    )
    .await;
    assert_eq!(select_resp.status, 200);

    // 4. Out-of-tolerance (180 g < 240 g) & Overload must NEVER trigger printing
    mock_scale.set_frame("S S     180.0 g\r\n");
    wait_for_phase(addr, &station_cookie, "OUT_OF_TOLERANCE").await;
    // Hold past the 120 ms debounce so a wrongly armed print would have fired.
    tokio::time::sleep(Duration::from_millis(220)).await;
    assert_eq!(printer.printed_labels().await.len(), 0);

    mock_scale.set_frame("S +\r\n");
    wait_for_phase(addr, &station_cookie, "SCALE_FAULT").await;
    assert_eq!(printer.printed_labels().await.len(), 0);

    // 5. Place valid 252.0 g tray -> debounces 120 ms -> prints exactly 1 label with GS1 3103000252
    mock_scale.set_frame("S S     252.0 g\r\n");
    let first_evt = tokio::time::timeout(PIPELINE_DEADLINE, async {
        loop {
            if let Ok(EdgeEvent::AutoPrintTriggered(evt)) = events_sub.recv().await {
                break *evt;
            }
        }
    })
    .await
    .expect("expected first AutoPrintTriggered SSE event");
    assert_eq!(first_evt.station_id, "station-weigh-1");
    assert_eq!(first_evt.scale_id, "scale-weigh-1");
    assert_eq!(first_evt.cycle_id, 1);
    assert_eq!(first_evt.weight_net_mg, 252_000);
    assert_eq!(first_evt.gs1_310n_ai, "3103");
    assert_eq!(first_evt.gs1_310n_value, "000252");

    // Wait for the first label, then > 2x debounce with tray STILL on platter -> zero
    // duplicate labels!
    wait_for_label_count(&printer, 1).await;
    tokio::time::sleep(Duration::from_millis(320)).await;
    let labels_after_first = printer.printed_labels().await;
    assert_eq!(
        labels_after_first.len(),
        1,
        "leaving tray on platter must never produce a duplicate label"
    );
    let zpl_1 = String::from_utf8_lossy(&labels_after_first[0]);
    assert!(
        zpl_1.contains("3103000252"),
        "ZPL must contain GS1 AI 3103 weight 000252; got: {zpl_1}"
    );

    // 6. Remove tray (0.0 g <= zero_return_mg) -> re-arms -> place second tray (260.0 g) -> cycle 2
    // The second tray must only land once the poller has observed the zero return;
    // a fixed sleep raced the poller under load and left the machine disarmed.
    mock_scale.set_frame("S S       0.0 g\r\n");
    wait_for_phase(addr, &station_cookie, "IDLE").await;
    mock_scale.set_frame("S S     260.0 g\r\n");
    let second_evt = tokio::time::timeout(PIPELINE_DEADLINE, async {
        loop {
            if let Ok(EdgeEvent::AutoPrintTriggered(evt)) = events_sub.recv().await
                && evt.cycle_id == 2
            {
                break *evt;
            }
        }
    })
    .await
    .expect("expected second AutoPrintTriggered SSE event after zero return");
    assert_eq!(second_evt.weight_net_mg, 260_000);
    assert_eq!(second_evt.gs1_310n_value, "000260");

    let labels_after_second = wait_for_label_count(&printer, 2).await;
    assert_eq!(labels_after_second.len(), 2);
    let zpl_2 = String::from_utf8_lossy(&labels_after_second[1]);
    assert!(
        zpl_2.contains("3103000260"),
        "second ZPL must contain GS1 AI 3103 weight 000260; got: {zpl_2}"
    );

    // 7. Verify print_ledger seals weight_mg, tare_mg, scale_id and passes SHA-512 chain verification
    let auth_header = format!("Bearer {admin_key}");
    let verify_resp = http_request(
        addr,
        "GET",
        "/api/v1/ledger/verify",
        None,
        &[("Authorization", &auth_header)],
    )
    .await;
    assert_eq!(verify_resp.status, 200);
    assert_eq!(verify_resp.json()["valid"], true);

    let entries_resp = http_request(
        addr,
        "GET",
        "/api/v1/ledger/entries?from_seq=1&limit=50",
        None,
        &[("Authorization", &auth_header)],
    )
    .await;
    assert_eq!(entries_resp.status, 200);
    let entries = entries_resp.json();
    let print_entries: Vec<&serde_json::Value> = entries
        .as_array()
        .expect("entries array")
        .iter()
        .filter(|e| e["event_type"] == "PRINT_COMPLETED")
        .collect();
    assert_eq!(print_entries.len(), 2);
    assert_eq!(print_entries[0]["scale_id"], "scale-weigh-1");
    assert_eq!(print_entries[0]["weight_mg"], 252_000);
    assert_eq!(print_entries[0]["tare_mg"], 0);
    assert_eq!(print_entries[1]["scale_id"], "scale-weigh-1");
    assert_eq!(print_entries[1]["weight_mg"], 260_000);

    // 8. Verify station-scoped Tare/Zero opt-in gating
    let tare_forbidden = http_request(
        addr,
        "POST",
        "/api/v1/stations/station-weigh-1/scale/tare",
        Some("{}"),
        &[("Cookie", &station_cookie)],
    )
    .await;
    assert_eq!(tare_forbidden.status, 403);

    // Enable allow_remote_tare_zero on station profile and retry Tare
    let update_profile_resp = http_request(
        addr,
        "PUT",
        "/api/v1/stations/station-weigh-1",
        Some(
            r#"{
                "name": "Weigh Station 1",
                "template_id": "tpl-catch-weight",
                "pool_id": "pool-weigh-1",
                "scale_id": "scale-weigh-1",
                "auto_print_config": { "enabled": true, "debounce_ms": 120, "min_weight_mg": 10000, "zero_return_mg": 5000, "gs1_310n_decimals": 3 },
                "allow_remote_tare_zero": true
            }"#,
        ),
        &[("Authorization", &auth_header)],
    )
    .await;
    assert_eq!(update_profile_resp.status, 200);

    let tare_ok = http_request(
        addr,
        "POST",
        "/api/v1/stations/station-weigh-1/scale/tare",
        Some("{}"),
        &[("Cookie", &station_cookie)],
    )
    .await;
    assert_eq!(tare_ok.status, 200);
    let mut got_tare = false;
    for _ in 0..1_000 {
        if mock_scale.received_commands().iter().any(|c| c == "T") {
            got_tare = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(got_tare, "expected T command sent to scale");

    handle.shutdown().await;
    printer.shutdown().await;
}
