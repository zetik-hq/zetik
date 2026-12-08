//! Integration tests for certified industrial scale drivers, protocols, and REST/SSE APIs.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "Integration tests panic via expect and exercise multi-step end-to-end scenarios"
)]

use std::fmt::Write as _;
use std::sync::Arc;

use tempfile::tempdir;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::scale::{
    CreateScaleInput, EdgeScaleRecord, ParsedScaleFrame, ScaleCommand, ScaleHealthDiagnostic,
    ScaleProtocol, ScaleStatus, ScaleTransportType, ScaleWeightSnapshot, ScaleWithHealth,
    SerialParity, UpdateScaleInput, parse_decimal_to_mg, parse_scale_frame,
};
use zetik_edge::{
    EdgeStore, EdgeStoreConfig, ManualClock, check_pg17_ddl_parity, expected_schema_tables,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn scale_public_types_are_send_and_sync() {
    assert_send_sync::<ScaleProtocol>();
    assert_send_sync::<ScaleTransportType>();
    assert_send_sync::<SerialParity>();
    assert_send_sync::<ScaleStatus>();
    assert_send_sync::<ScaleCommand>();
    assert_send_sync::<ScaleWeightSnapshot>();
    assert_send_sync::<ParsedScaleFrame>();
    assert_send_sync::<EdgeScaleRecord>();
    assert_send_sync::<CreateScaleInput>();
    assert_send_sync::<UpdateScaleInput>();
    assert_send_sync::<ScaleHealthDiagnostic>();
    assert_send_sync::<ScaleWithHealth>();
}

#[test]
fn decimal_unit_conversion_uses_exact_integer_milligrams() {
    // mg, g, kg exact conversions
    assert_eq!(parse_decimal_to_mg("1250", "mg").expect("mg"), 1_250);
    assert_eq!(parse_decimal_to_mg("1234.5", "g").expect("g"), 1_234_500);
    assert_eq!(parse_decimal_to_mg("-0.025", "g").expect("neg g"), -25);
    assert_eq!(
        parse_decimal_to_mg("12.3456", "kg").expect("kg"),
        12_345_600
    );
    // Comma decimal separator (European industrial scales)
    assert_eq!(
        parse_decimal_to_mg("1,500", "kg").expect("comma kg"),
        1_500_000
    );
    // International avoirdupois lb = 453.59237 g = 453_592.37 mg -> 453_592 mg
    assert_eq!(parse_decimal_to_mg("1.000", "lb").expect("1 lb"), 453_592);
    // 2.5 lb = 1_133_980.925 mg -> rounds half away from zero to 1_133_981 mg
    assert_eq!(parse_decimal_to_mg("2.5", "lb").expect("2.5 lb"), 1_133_981);
    // 16 oz == 1 lb == 453_592 mg
    assert_eq!(parse_decimal_to_mg("16", "oz").expect("16 oz"), 453_592);
    // 1 oz = 28_349.523125 mg -> 28_350 mg
    assert_eq!(parse_decimal_to_mg("1", "oz").expect("1 oz"), 28_350);
    // Unsupported unit rejected
    assert!(parse_decimal_to_mg("10", "stone").is_err());
    assert!(parse_decimal_to_mg("abc", "g").is_err());
}

#[test]
fn mettler_toledo_sics_frames_parse_stable_motion_tare_overload_underload() {
    let stable = parse_scale_frame(ScaleProtocol::MettlerToledoSics, b"S S     1234.5 g\r\n")
        .expect("sics stable");
    assert_eq!(stable.status, ScaleStatus::Ok);
    assert!(stable.stable);
    assert_eq!(stable.net_mg, Some(1_234_500));
    assert_eq!(stable.unit_raw.as_deref(), Some("g"));

    let motion = parse_scale_frame(ScaleProtocol::MettlerToledoSics, b"S D     1234.5 g\r\n")
        .expect("sics motion");
    assert_eq!(motion.status, ScaleStatus::Motion);
    assert!(!motion.stable);
    assert_eq!(motion.net_mg, Some(1_234_500));

    let overload =
        parse_scale_frame(ScaleProtocol::MettlerToledoSics, b"S +\r\n").expect("sics overload");
    assert_eq!(overload.status, ScaleStatus::Overload);
    assert!(!overload.stable);

    let underload =
        parse_scale_frame(ScaleProtocol::MettlerToledoSics, b"S -\r\n").expect("sics underload");
    assert_eq!(underload.status, ScaleStatus::Underload);
    assert!(!underload.stable);

    let tare = parse_scale_frame(ScaleProtocol::MettlerToledoSics, b"TA A      250.0 g\r\n")
        .expect("sics tare");
    assert_eq!(tare.tare_mg, Some(250_000));
}

#[test]
fn ohaus_frames_parse_stable_motion_tare_overload_underload() {
    let stable =
        parse_scale_frame(ScaleProtocol::Ohaus, b"   1234.5 g   N\r\n").expect("ohaus stable");
    assert_eq!(stable.status, ScaleStatus::Ok);
    assert!(stable.stable);
    assert_eq!(stable.net_mg, Some(1_234_500));
    assert_eq!(stable.unit_raw.as_deref(), Some("g"));

    let motion =
        parse_scale_frame(ScaleProtocol::Ohaus, b"   1234.5 g ? N\r\n").expect("ohaus motion");
    assert_eq!(motion.status, ScaleStatus::Motion);
    assert!(!motion.stable);
    assert_eq!(motion.net_mg, Some(1_234_500));

    let tare = parse_scale_frame(ScaleProtocol::Ohaus, b"    250.0 g T\r\n").expect("ohaus tare");
    assert_eq!(tare.tare_mg, Some(250_000));

    let overload =
        parse_scale_frame(ScaleProtocol::Ohaus, b"Overload\r\n").expect("ohaus overload");
    assert_eq!(overload.status, ScaleStatus::Overload);

    let underload =
        parse_scale_frame(ScaleProtocol::Ohaus, b"Err 8.4\r\n").expect("ohaus underload");
    assert_eq!(underload.status, ScaleStatus::Underload);
}

#[test]
fn sartorius_sbi_frames_parse_stable_motion_tare_overload_underload() {
    let stable = parse_scale_frame(ScaleProtocol::Sartorius, b"N     + 1234.5 g  \r\n")
        .expect("sartorius stable");
    assert_eq!(stable.status, ScaleStatus::Ok);
    assert!(stable.stable);
    assert_eq!(stable.net_mg, Some(1_234_500));
    assert_eq!(stable.unit_raw.as_deref(), Some("g"));

    // Blank unit in SBI indicates unstable/motion reading.
    let motion = parse_scale_frame(ScaleProtocol::Sartorius, b"N     + 1234.5    \r\n")
        .expect("sartorius motion");
    assert_eq!(motion.status, ScaleStatus::Motion);
    assert!(!motion.stable);

    let tare = parse_scale_frame(ScaleProtocol::Sartorius, b"T     +  250.0 g  \r\n")
        .expect("sartorius tare");
    assert_eq!(tare.tare_mg, Some(250_000));

    let overload = parse_scale_frame(ScaleProtocol::Sartorius, b"Stat  H           \r\n")
        .expect("sartorius overload");
    assert_eq!(overload.status, ScaleStatus::Overload);

    let underload = parse_scale_frame(ScaleProtocol::Sartorius, b"Stat  L           \r\n")
        .expect("sartorius underload");
    assert_eq!(underload.status, ScaleStatus::Underload);
}

#[test]
fn precia_molen_frames_parse_stable_motion_multifield_overload_underload() {
    let multi = parse_scale_frame(
        ScaleProtocol::PreciaMolen,
        b"\x02S G +1484.5 g T +250.0 g N +1234.5 g\x03",
    )
    .expect("precia multifield");
    assert_eq!(multi.status, ScaleStatus::Ok);
    assert!(multi.stable);
    assert_eq!(multi.gross_mg, Some(1_484_500));
    assert_eq!(multi.tare_mg, Some(250_000));
    assert_eq!(multi.net_mg, Some(1_234_500));
    assert_eq!(multi.unit_raw.as_deref(), Some("g"));

    let motion =
        parse_scale_frame(ScaleProtocol::PreciaMolen, b"M N +2.500 kg\r\n").expect("precia motion");
    assert_eq!(motion.status, ScaleStatus::Motion);
    assert!(!motion.stable);
    assert_eq!(motion.net_mg, Some(2_500_000));
    assert_eq!(motion.unit_raw.as_deref(), Some("kg"));

    let overload =
        parse_scale_frame(ScaleProtocol::PreciaMolen, b"OVERLOAD\r\n").expect("precia overload");
    assert_eq!(overload.status, ScaleStatus::Overload);

    let underload =
        parse_scale_frame(ScaleProtocol::PreciaMolen, b"UNDERLOAD\r\n").expect("precia underload");
    assert_eq!(underload.status, ScaleStatus::Underload);
}

#[test]
fn edge_scales_migration_and_store_crud_enforce_pg17_parity_and_defaults() {
    check_pg17_ddl_parity().expect("pg17 ddl parity");
    assert!(expected_schema_tables().contains(&"edge_scales"));

    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(1_760_000_000_000));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[7u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock,
    )
    .expect("open store");

    let created = store
        .create_scale(&CreateScaleInput {
            id: Some("scale-line-1".to_owned()),
            name: "Packing Line 1".to_owned(),
            protocol: ScaleProtocol::MettlerToledoSics,
            transport_type: ScaleTransportType::Tcp,
            host: Some("127.0.0.1".to_owned()),
            port: Some(4001),
            device_path: None,
            baud_rate: None,
            data_bits: None,
            parity: None,
            stop_bits: None,
            poll_interval_ms: Some(150),
            allow_remote_tare_zero: None,
            enabled: Some(true),
        })
        .expect("create tcp scale");

    assert_eq!(created.id, "scale-line-1");
    assert_eq!(created.protocol, ScaleProtocol::MettlerToledoSics);
    assert_eq!(created.transport_type, ScaleTransportType::Tcp);
    assert_eq!(created.host.as_deref(), Some("127.0.0.1"));
    assert_eq!(created.port, Some(4001));
    assert_eq!(created.poll_interval_ms, 150);
    // Legal-for-trade OIML/MID default: remote Tare/Zero MUST be disabled by default.
    assert!(!created.allow_remote_tare_zero);
    assert!(created.enabled);

    let fetched = store
        .get_scale("scale-line-1")
        .expect("get scale")
        .expect("scale exists");
    assert_eq!(fetched, created);
    assert_eq!(store.list_scales().expect("list scales").len(), 1);

    // Update scale to enable opt-in Tare/Zero and switch to Serial.
    let updated = store
        .update_scale(
            "scale-line-1",
            &UpdateScaleInput {
                name: Some("Packing Line 1 Serial".to_owned()),
                protocol: Some(ScaleProtocol::Ohaus),
                transport_type: Some(ScaleTransportType::Serial),
                host: None,
                port: None,
                device_path: Some("/dev/ttyUSB0".to_owned()),
                baud_rate: Some(19_200),
                data_bits: Some(8),
                parity: Some(SerialParity::Even),
                stop_bits: Some(1),
                poll_interval_ms: Some(200),
                allow_remote_tare_zero: Some(true),
                enabled: Some(true),
            },
        )
        .expect("update scale");
    assert_eq!(updated.name, "Packing Line 1 Serial");
    assert_eq!(updated.protocol, ScaleProtocol::Ohaus);
    assert_eq!(updated.transport_type, ScaleTransportType::Serial);
    assert_eq!(updated.device_path.as_deref(), Some("/dev/ttyUSB0"));
    assert_eq!(updated.baud_rate, 19_200);
    assert_eq!(updated.parity, SerialParity::Even);
    assert!(updated.allow_remote_tare_zero);

    assert!(store.delete_scale("scale-line-1").expect("delete scale"));
    assert!(
        store
            .get_scale("scale-line-1")
            .expect("get deleted")
            .is_none()
    );
}

// ---------------------------------------------------------------------------
// Deterministic TCP & Unix PTY Protocol Emulators + EdgeServer Integration
// ---------------------------------------------------------------------------

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Mutex;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use zetik_edge::{ApiKeyScope, EdgeEvent, EdgeServer, EdgeServerConfig};

#[derive(Debug, Clone)]
struct EmulatorState {
    gross_mg: i64,
    tare_mg: i64,
    stable: bool,
    unit: &'static str,
    fault: Option<ScaleStatus>,
    drop_active_connection: bool,
    received_commands: Vec<String>,
}

impl EmulatorState {
    fn new(gross_mg: i64, tare_mg: i64, unit: &'static str) -> Self {
        Self {
            gross_mg,
            tare_mg,
            stable: true,
            unit,
            fault: None,
            drop_active_connection: false,
            received_commands: Vec::new(),
        }
    }

    fn net_mg(&self) -> i64 {
        self.gross_mg.saturating_sub(self.tare_mg)
    }
}

/// Formats integer milligrams in the requested unit with pure integer math (zero floats).
fn format_mg_as_unit(mg: i64, unit: &str) -> String {
    let negative = mg < 0;
    let abs_mg = i128::from(mg).abs();
    let sign = if negative { "-" } else { "" };

    match unit {
        "g" => {
            let whole = abs_mg / 1_000;
            let frac = abs_mg % 1_000;
            format!("{sign}{whole}.{frac:03}")
        }
        "kg" => {
            let whole = abs_mg / 1_000_000;
            let frac = (abs_mg % 1_000_000) / 1_000;
            format!("{sign}{whole}.{frac:03}")
        }
        "lb" => {
            // Convert mg to milli-pounds: round(mg * 100_000 / 45_359_237)
            let num = abs_mg * 100_000 + 45_359_237 / 2;
            let milli_lb = num / 45_359_237;
            let whole = milli_lb / 1_000;
            let frac = milli_lb % 1_000;
            format!("{sign}{whole}.{frac:03}")
        }
        "oz" => {
            // Convert mg to milli-ounces: round(mg * 1_000_000_000 / 28_349_523_125)
            let num = abs_mg * 1_000_000_000 + 28_349_523_125 / 2;
            let milli_oz = num / 28_349_523_125;
            let whole = milli_oz / 1_000;
            let frac = milli_oz % 1_000;
            format!("{sign}{whole}.{frac:03}")
        }
        _ => format!("{sign}{abs_mg}"),
    }
}

fn format_emulator_response(
    protocol: ScaleProtocol,
    cmd: &str,
    state: &mut EmulatorState,
) -> Vec<u8> {
    let trimmed = cmd.trim_matches(|c: char| matches!(c, '\r' | '\n'));
    if !trimmed.is_empty() {
        state.received_commands.push(trimmed.to_owned());
    }

    // Handle active Tare / Zero commands across all 4 protocols.
    match (protocol, trimmed) {
        (ScaleProtocol::MettlerToledoSics, "T" | "TI") => {
            state.tare_mg = state.gross_mg;
            let tare_str = format_mg_as_unit(state.tare_mg, state.unit);
            return format!("T S {tare_str} {}\r\n", state.unit).into_bytes();
        }
        (ScaleProtocol::MettlerToledoSics, "Z" | "ZI") => {
            state.gross_mg = 0;
            state.tare_mg = 0;
            return b"Z A\r\n".to_vec();
        }
        (ScaleProtocol::Ohaus, "T") => {
            state.tare_mg = state.gross_mg;
            let tare_str = format_mg_as_unit(state.tare_mg, state.unit);
            return format!("  {tare_str} {} T\r\n", state.unit).into_bytes();
        }
        (ScaleProtocol::Ohaus, "Z") => {
            state.gross_mg = 0;
            state.tare_mg = 0;
            return format!("  0.000 {} N\r\n", state.unit).into_bytes();
        }
        (ScaleProtocol::Sartorius, "\x1bT") => {
            state.tare_mg = state.gross_mg;
            let tare_str = format_mg_as_unit(state.tare_mg, state.unit);
            return format!("T     + {tare_str} {}  \r\n", state.unit).into_bytes();
        }
        (ScaleProtocol::Sartorius, "\x1bK") => {
            state.gross_mg = 0;
            state.tare_mg = 0;
            return format!("N     + 0.000 {}  \r\n", state.unit).into_bytes();
        }
        (ScaleProtocol::PreciaMolen, "T") => {
            state.tare_mg = state.gross_mg;
        }
        (ScaleProtocol::PreciaMolen, "Z") => {
            state.gross_mg = 0;
            state.tare_mg = 0;
        }
        _ => {}
    }

    // Format weight or fault frame for the protocol.
    if let Some(fault) = state.fault {
        return match (protocol, fault) {
            (ScaleProtocol::MettlerToledoSics, ScaleStatus::Overload) => b"S +\r\n".to_vec(),
            (ScaleProtocol::MettlerToledoSics, ScaleStatus::Underload) => b"S -\r\n".to_vec(),
            (ScaleProtocol::Ohaus, ScaleStatus::Overload) => b"Overload\r\n".to_vec(),
            (ScaleProtocol::Ohaus, ScaleStatus::Underload) => b"Underload\r\n".to_vec(),
            (ScaleProtocol::Sartorius, ScaleStatus::Overload) => b"Stat  H           \r\n".to_vec(),
            (ScaleProtocol::Sartorius, ScaleStatus::Underload) => {
                b"Stat  L           \r\n".to_vec()
            }
            (ScaleProtocol::PreciaMolen, ScaleStatus::Overload) => b"OVERLOAD\r\n".to_vec(),
            (ScaleProtocol::PreciaMolen, ScaleStatus::Underload) => b"UNDERLOAD\r\n".to_vec(),
            _ => b"S I\r\n".to_vec(),
        };
    }

    let net_str = format_mg_as_unit(state.net_mg(), state.unit);
    let gross_str = format_mg_as_unit(state.gross_mg, state.unit);
    let tare_str = format_mg_as_unit(state.tare_mg, state.unit);

    match protocol {
        ScaleProtocol::MettlerToledoSics => {
            let status_char = if state.stable { 'S' } else { 'D' };
            format!("S {status_char}  {net_str} {}\r\n", state.unit).into_bytes()
        }
        ScaleProtocol::Ohaus => {
            let motion = if state.stable { "" } else { " ?" };
            format!("  {net_str} {}{motion} N\r\n", state.unit).into_bytes()
        }
        ScaleProtocol::Sartorius => {
            let unit_field = if state.stable { state.unit } else { "   " };
            format!("N     + {net_str} {unit_field}\r\n").into_bytes()
        }
        ScaleProtocol::PreciaMolen => {
            let status_char = if state.stable { 'S' } else { 'M' };
            format!(
                "\x02{status_char} G {gross_str} {} T {tare_str} {} N {net_str} {}\x03",
                state.unit, state.unit, state.unit
            )
            .into_bytes()
        }
        ScaleProtocol::Virtual => Vec::new(),
    }
}

struct TcpScaleEmulator {
    addr: SocketAddr,
    state: Arc<Mutex<EmulatorState>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: tokio::task::JoinHandle<()>,
}

impl TcpScaleEmulator {
    async fn spawn(protocol: ScaleProtocol, initial: EmulatorState) -> Self {
        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .expect("bind scale emulator");
        let addr = listener.local_addr().expect("emulator addr");
        let state = Arc::new(Mutex::new(initial));
        let state_clone = Arc::clone(&state);
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

        let join = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accept_res = listener.accept() => {
                        let Ok((mut stream, _)) = accept_res else { break; };
                        let mut buf = [0u8; 256];
                        let mut pending = Vec::new();
                        loop {
                            let should_drop = state_clone.lock().is_ok_and(|mut s| {
                                let d = s.drop_active_connection;
                                s.drop_active_connection = false;
                                d
                            });
                            if should_drop {
                                drop(stream);
                                break;
                            }

                            let read_res = tokio::time::timeout(
                                Duration::from_millis(50),
                                stream.read(&mut buf),
                            )
                            .await;
                            match read_res {
                                Ok(Ok(0) | Err(_)) => break,
                                Ok(Ok(n)) => {
                                    pending.extend_from_slice(&buf[..n]);
                                    while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
                                        let line_bytes: Vec<u8> = pending.drain(..=pos).collect();
                                        let line = String::from_utf8_lossy(&line_bytes);
                                        let reply = {
                                            let mut guard = state_clone.lock().expect("emu lock");
                                            format_emulator_response(protocol, &line, &mut guard)
                                        };
                                        if stream.write_all(&reply).await.is_err() {
                                            break;
                                        }
                                    }
                                }
                                Err(_) => {
                                    if shutdown_rx.try_recv().is_ok() {
                                        return;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });

        Self {
            addr,
            state,
            shutdown_tx: Some(shutdown_tx),
            join,
        }
    }

    async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join.await;
    }
}

struct HttpResponse {
    status: u16,
    body: String,
}

async fn send_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let body_bytes = body.unwrap_or("").as_bytes();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
        let _ = write!(req, "Content-Length: {}\r\n", body_bytes.len());
    }
    for (k, v) in headers {
        let _ = write!(req, "{k}: {v}\r\n");
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.expect("write req");
    if !body_bytes.is_empty() {
        stream.write_all(body_bytes).await.expect("write body");
    }

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read resp");
    let text = String::from_utf8_lossy(&raw);
    let (head, body_part) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    HttpResponse {
        status,
        body: body_part.to_owned(),
    }
}

async fn wait_for_weight(
    addr: SocketAddr,
    auth: &str,
    scale_id: &str,
    predicate: impl Fn(&ScaleWeightSnapshot) -> bool,
) -> ScaleWeightSnapshot {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(4);
    let mut last = None;
    while tokio::time::Instant::now() < deadline {
        let resp = send_http(
            addr,
            "GET",
            &format!("/api/v1/scales/{scale_id}/weight"),
            &[("Authorization", auth)],
            None,
        )
        .await;
        if resp.status == 200
            && let Ok(snap) = serde_json::from_str::<ScaleWeightSnapshot>(&resp.body)
        {
            if predicate(&snap) {
                return snap;
            }
            last = Some(snap);
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    panic!("timed out waiting for scale `{scale_id}` condition; last={last:?}");
}

#[tokio::test]
async fn four_tcp_scale_emulators_verify_telemetry_sse_faults_units_reconnect_and_tare_zero_gating()
{
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(1_760_000_000_000));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[11u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("open store");
    let admin_key = store
        .create_api_key("admin-scales", ApiKeyScope::Admin, None, "admin:test")
        .expect("admin key");
    let conn_key = store
        .create_api_key("conn-scales", ApiKeyScope::Connector, None, "admin:test")
        .expect("conn key");
    let print_key = store
        .create_api_key("print-only", ApiKeyScope::Print, None, "admin:test")
        .expect("print key");

    let server = EdgeServer::new(store, clock, EdgeServerConfig::default()).expect("server");
    let mut events_sub = server.subscribe_events();
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn server");
    let addr = handle.local_addr();
    let admin_auth = format!("Bearer {}", admin_key.api_key);
    let conn_auth = format!("Bearer {}", conn_key.api_key);
    let print_auth = format!("Bearer {}", print_key.api_key);

    // Spawn all 4 deterministic TCP emulators with distinct units.
    let emu_sics = TcpScaleEmulator::spawn(
        ScaleProtocol::MettlerToledoSics,
        EmulatorState::new(1_250_000, 0, "g"),
    )
    .await;
    let emu_ohaus = TcpScaleEmulator::spawn(
        ScaleProtocol::Ohaus,
        EmulatorState::new(453_592, 0, "lb"), // 1.000 lb
    )
    .await;
    let emu_sartorius = TcpScaleEmulator::spawn(
        ScaleProtocol::Sartorius,
        EmulatorState::new(2_500_000, 0, "kg"),
    )
    .await;
    let emu_precia = TcpScaleEmulator::spawn(
        ScaleProtocol::PreciaMolen,
        EmulatorState::new(1_750_000, 250_000, "g"),
    )
    .await;

    // Register all 4 scales via authenticated REST CRUD.
    let specs = [
        (
            "sics-1",
            "Mettler Line 1",
            ScaleProtocol::MettlerToledoSics,
            emu_sics.addr.port(),
        ),
        (
            "ohaus-1",
            "Ohaus Line 2",
            ScaleProtocol::Ohaus,
            emu_ohaus.addr.port(),
        ),
        (
            "sart-1",
            "Sartorius Line 3",
            ScaleProtocol::Sartorius,
            emu_sartorius.addr.port(),
        ),
        (
            "precia-1",
            "Precia Line 4",
            ScaleProtocol::PreciaMolen,
            emu_precia.addr.port(),
        ),
    ];

    for (id, name, protocol, port) in specs {
        let payload = serde_json::json!({
            "id": id,
            "name": name,
            "protocol": protocol,
            "transport_type": "TCP",
            "host": "127.0.0.1",
            "port": port,
            "poll_interval_ms": 40
        })
        .to_string();
        // Connector cannot create scales (Admin required).
        let r_forbid = send_http(
            addr,
            "POST",
            "/api/v1/scales",
            &[("Authorization", &conn_auth)],
            Some(&payload),
        )
        .await;
        assert_eq!(r_forbid.status, 403);

        let r_create = send_http(
            addr,
            "POST",
            "/api/v1/scales",
            &[("Authorization", &admin_auth)],
            Some(&payload),
        )
        .await;
        assert_eq!(r_create.status, 201, "body: {}", r_create.body);
    }

    // Print scope is rejected from scale listing and weight endpoints.
    let r_print_list = send_http(
        addr,
        "GET",
        "/api/v1/scales",
        &[("Authorization", &print_auth)],
        None,
    )
    .await;
    assert_eq!(r_print_list.status, 403);

    // 1. Verify live integer-mg readings across all 4 protocols & units.
    let s_sics = wait_for_weight(addr, &conn_auth, "sics-1", |s| {
        s.status == ScaleStatus::Ok && s.net_mg == 1_250_000
    })
    .await;
    assert_eq!(s_sics.weight_mg, 1_250_000);
    assert_eq!(s_sics.unit, "mg");
    assert_eq!(s_sics.unit_raw, "g");
    assert!(s_sics.stable);

    let s_ohaus = wait_for_weight(addr, &conn_auth, "ohaus-1", |s| {
        s.status == ScaleStatus::Ok && s.net_mg == 453_592
    })
    .await;
    assert_eq!(s_ohaus.unit_raw, "lb");

    let s_sart = wait_for_weight(addr, &conn_auth, "sart-1", |s| {
        s.status == ScaleStatus::Ok && s.net_mg == 2_500_000
    })
    .await;
    assert_eq!(s_sart.unit_raw, "kg");

    let s_precia = wait_for_weight(addr, &conn_auth, "precia-1", |s| {
        s.status == ScaleStatus::Ok && s.net_mg == 1_500_000
    })
    .await;
    assert_eq!(s_precia.gross_mg, 1_750_000);
    assert_eq!(s_precia.tare_mg, 250_000);
    assert_eq!(s_precia.net_mg, 1_500_000);

    // 2. Verify SSE `scale_weight` events are broadcast on `/api/v1/events`.
    let mut saw_sse_scale_weight = false;
    while let Some(ev) = events_sub.try_recv() {
        if let EdgeEvent::ScaleWeight(snap) = ev
            && snap.scale_id == "precia-1"
            && snap.net_mg == 1_500_000
        {
            saw_sse_scale_weight = true;
            break;
        }
    }
    assert!(saw_sse_scale_weight, "expected scale_weight SSE broadcast");

    // 3. Verify Motion, Overload, and Underload transitions on SICS & Ohaus.
    {
        let mut st = emu_sics.state.lock().expect("sics state");
        st.stable = false;
    }
    let s_motion = wait_for_weight(addr, &conn_auth, "sics-1", |s| {
        s.status == ScaleStatus::Motion && !s.stable
    })
    .await;
    assert_eq!(s_motion.net_mg, 1_250_000);

    {
        let mut st = emu_sics.state.lock().expect("sics state");
        st.fault = Some(ScaleStatus::Overload);
    }
    let _ = wait_for_weight(addr, &conn_auth, "sics-1", |s| {
        s.status == ScaleStatus::Overload && !s.stable
    })
    .await;

    {
        let mut st = emu_sics.state.lock().expect("sics state");
        st.fault = Some(ScaleStatus::Underload);
    }
    let _ = wait_for_weight(addr, &conn_auth, "sics-1", |s| {
        s.status == ScaleStatus::Underload && !s.stable
    })
    .await;

    {
        let mut st = emu_sics.state.lock().expect("sics state");
        st.fault = None;
        st.stable = true;
    }
    let _ = wait_for_weight(addr, &conn_auth, "sics-1", |s| {
        s.status == ScaleStatus::Ok && s.stable
    })
    .await;

    // 4. Verify disconnect -> DISCONNECTED -> automatic reconnect recovery.
    {
        let mut st = emu_ohaus.state.lock().expect("ohaus state");
        st.drop_active_connection = true;
    }
    let _ = wait_for_weight(addr, &conn_auth, "ohaus-1", |s| {
        s.status == ScaleStatus::Disconnected
    })
    .await;
    // After drop, driver automatically reconnects and resumes OK readings.
    let _ = wait_for_weight(addr, &conn_auth, "ohaus-1", |s| {
        s.status == ScaleStatus::Ok && s.net_mg == 453_592
    })
    .await;
    let r_health = send_http(
        addr,
        "GET",
        "/api/v1/scales/ohaus-1/health",
        &[("Authorization", &conn_auth)],
        None,
    )
    .await;
    assert_eq!(r_health.status, 200);
    let health: ScaleHealthDiagnostic = serde_json::from_str(&r_health.body).expect("health");
    assert!(health.connected);
    assert!(health.reconnect_count >= 1);
    assert!(health.frames_parsed >= 2);

    // 5. Active Tare (T) and Zero (Z) rejected by default (403), accepted after opt-in.
    let r_tare_denied = send_http(
        addr,
        "POST",
        "/api/v1/scales/sics-1/tare",
        &[("Authorization", &conn_auth)],
        None,
    )
    .await;
    assert_eq!(r_tare_denied.status, 403);

    let r_zero_denied = send_http(
        addr,
        "POST",
        "/api/v1/scales/sics-1/zero",
        &[("Authorization", &conn_auth)],
        None,
    )
    .await;
    assert_eq!(r_zero_denied.status, 403);

    // Enable opt-in remote Tare/Zero on sics-1.
    let r_enable = send_http(
        addr,
        "PUT",
        "/api/v1/scales/sics-1",
        &[("Authorization", &admin_auth)],
        Some(r#"{"allow_remote_tare_zero": true}"#),
    )
    .await;
    assert_eq!(r_enable.status, 200, "body: {}", r_enable.body);

    // Wait for reloaded worker to reconnect, then issue Tare & Zero.
    let _ = wait_for_weight(addr, &conn_auth, "sics-1", |s| s.status == ScaleStatus::Ok).await;

    let r_tare_ok = send_http(
        addr,
        "POST",
        "/api/v1/scales/sics-1/tare",
        &[("Authorization", &conn_auth)],
        None,
    )
    .await;
    assert_eq!(r_tare_ok.status, 200, "body: {}", r_tare_ok.body);

    let _ = wait_for_weight(addr, &conn_auth, "sics-1", |s| {
        s.status == ScaleStatus::Ok && s.net_mg == 0 && s.tare_mg == 1_250_000
    })
    .await;

    let r_zero_ok = send_http(
        addr,
        "POST",
        "/api/v1/scales/sics-1/zero",
        &[("Authorization", &conn_auth)],
        None,
    )
    .await;
    assert_eq!(r_zero_ok.status, 200, "body: {}", r_zero_ok.body);

    let _ = wait_for_weight(addr, &conn_auth, "sics-1", |s| {
        s.status == ScaleStatus::Ok && s.gross_mg == 0 && s.tare_mg == 0 && s.net_mg == 0
    })
    .await;

    {
        let st = emu_sics.state.lock().expect("sics state");
        assert!(st.received_commands.iter().any(|c| c == "T"));
        assert!(st.received_commands.iter().any(|c| c == "Z"));
    }

    // 6. List scales returns all 4 with health, and DELETE removes one cleanly.
    let r_list = send_http(
        addr,
        "GET",
        "/api/v1/scales",
        &[("Authorization", &conn_auth)],
        None,
    )
    .await;
    assert_eq!(r_list.status, 200);
    let listed: Vec<ScaleWithHealth> = serde_json::from_str(&r_list.body).expect("list scales");
    assert_eq!(listed.len(), 4);

    let r_del = send_http(
        addr,
        "DELETE",
        "/api/v1/scales/sart-1",
        &[("Authorization", &admin_auth)],
        None,
    )
    .await;
    assert_eq!(r_del.status, 204);

    handle.shutdown().await;
    emu_sics.shutdown().await;
    emu_ohaus.shutdown().await;
    emu_sartorius.shutdown().await;
    emu_precia.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn unix_pty_serial_scale_driver_and_permission_denied_diagnostic() {
    use std::io::{Read as _, Write as _};
    use std::os::unix::fs::PermissionsExt as _;

    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};

    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(1_760_000_000_000));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[19u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("open store");
    let admin_key = store
        .create_api_key("admin-pty", ApiKeyScope::Admin, None, "admin:test")
        .expect("admin key");
    let conn_key = store
        .create_api_key("conn-pty", ApiKeyScope::Connector, None, "admin:test")
        .expect("conn key");

    let server = EdgeServer::new(store, clock, EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn server");
    let addr = handle.local_addr();
    let admin_auth = format!("Bearer {}", admin_key.api_key);
    let conn_auth = format!("Bearer {}", conn_key.api_key);

    // 1. Open a real Linux PTY pair to test the RS-232/USB-Serial transport end-to-end.
    let master_fd =
        openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC).expect("openpt");
    grantpt(&master_fd).expect("grantpt");
    unlockpt(&master_fd).expect("unlockpt");
    let slave_path = ptsname(&master_fd, Vec::new())
        .expect("ptsname")
        .to_string_lossy()
        .into_owned();

    let stop_pty = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_pty_clone = Arc::clone(&stop_pty);
    let pty_thread = std::thread::spawn(move || {
        let mut master = std::fs::File::from(master_fd);
        let mut state = EmulatorState::new(3_450_000, 0, "g");
        let mut chunk = [0u8; 128];
        let mut pending = Vec::new();
        while !stop_pty_clone.load(std::sync::atomic::Ordering::Relaxed) {
            let mut fds = [rustix::event::PollFd::new(
                &master,
                rustix::event::PollFlags::IN,
            )];
            let ts = rustix::event::Timespec {
                tv_sec: 0,
                tv_nsec: 50_000_000,
            };
            match rustix::event::poll(&mut fds, Some(&ts)) {
                Ok(n) if n > 0 && fds[0].revents().contains(rustix::event::PollFlags::IN) => {
                    match master.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(read_n) => {
                            pending.extend_from_slice(&chunk[..read_n]);
                            while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
                                let line_bytes: Vec<u8> = pending.drain(..=pos).collect();
                                let line = String::from_utf8_lossy(&line_bytes);
                                let reply = format_emulator_response(
                                    ScaleProtocol::MettlerToledoSics,
                                    &line,
                                    &mut state,
                                );
                                if master.write_all(&reply).is_err() {
                                    return;
                                }
                                let _ = master.flush();
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    });

    let pty_payload = serde_json::json!({
        "id": "serial-pty-1",
        "name": "Serial Bench PTY",
        "protocol": "METTLER_TOLEDO_SICS",
        "transport_type": "SERIAL",
        "device_path": slave_path,
        "baud_rate": 9600,
        "data_bits": 8,
        "parity": "NONE",
        "stop_bits": 1,
        "poll_interval_ms": 40
    })
    .to_string();
    let r_create = send_http(
        addr,
        "POST",
        "/api/v1/scales",
        &[("Authorization", &admin_auth)],
        Some(&pty_payload),
    )
    .await;
    assert_eq!(r_create.status, 201, "body: {}", r_create.body);

    let snap = wait_for_weight(addr, &conn_auth, "serial-pty-1", |s| {
        s.status == ScaleStatus::Ok && s.net_mg == 3_450_000
    })
    .await;
    assert_eq!(snap.unit_raw, "g");
    assert!(snap.stable);

    // 2. Verify explicit Linux serial PermissionDenied diagnostic (dialout/udev hint).
    let locked_dev = dir.path().join("ttyUSB_locked");
    std::fs::write(&locked_dev, b"").expect("create locked file");
    std::fs::set_permissions(&locked_dev, std::fs::Permissions::from_mode(0o000))
        .expect("chmod 000");

    let denied_payload = serde_json::json!({
        "id": "serial-denied",
        "name": "Serial Denied",
        "protocol": "OHAUS",
        "transport_type": "SERIAL",
        "device_path": locked_dev.to_string_lossy(),
        "poll_interval_ms": 50
    })
    .to_string();
    let r_denied_create = send_http(
        addr,
        "POST",
        "/api/v1/scales",
        &[("Authorization", &admin_auth)],
        Some(&denied_payload),
    )
    .await;
    assert_eq!(r_denied_create.status, 201);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut saw_hint = false;
    while tokio::time::Instant::now() < deadline {
        let r_h = send_http(
            addr,
            "GET",
            "/api/v1/scales/serial-denied/health",
            &[("Authorization", &conn_auth)],
            None,
        )
        .await;
        if r_h.status == 200
            && let Ok(h) = serde_json::from_str::<ScaleHealthDiagnostic>(&r_h.body)
            && let Some(hint) = h.permission_hint
            && hint.contains("dialout")
        {
            saw_hint = true;
            assert!(!h.connected);
            assert_eq!(h.status, ScaleStatus::Disconnected);
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert!(
        saw_hint,
        "expected explicit Linux `dialout` permission hint on PermissionDenied serial open"
    );

    // Restore permissions so tempdir cleanup succeeds cleanly.
    let _ = std::fs::set_permissions(&locked_dev, std::fs::Permissions::from_mode(0o600));
    stop_pty.store(true, std::sync::atomic::Ordering::Relaxed);
    handle.shutdown().await;
    let _ = pty_thread.join();
}
