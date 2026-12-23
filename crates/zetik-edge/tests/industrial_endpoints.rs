//! Integration tests for `zetik-edge` industrial endpoints: SSCC-18, scales, webhooks, and CORS/PNA.

// Rust guideline compliant 2026-12-08

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "Integration tests panic via expect and exercise multi-step end-to-end scenarios"
)]

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use rcgen::{CertificateParams, SigningKey};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;
use zetik_crypto::{CompositeSigningKey, Ed25519TlsKey, SuiteId, verify_hmac_sha256};
use zetik_edge::{
    ApiKeyScope, EdgeEvent, EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig,
    IssuedPairingKey, ManualClock, OdooWebhookConfigResponse, OdooWebhookPayload,
    PairExchangeResponse, PoolOverview, RfidTagRecord, ScaleWeightSnapshot, SsccAllocateRequest,
    SsccAllocateResponse, SystemClock, UpsertOdooWebhookRequest, VirtualScaleReading,
    WEBHOOK_EVENT_HEADER, WEBHOOK_SIGNATURE_HEADER, WEBHOOK_TIMESTAMP_HEADER,
};
use zetik_gs1::validate_sscc;
use zetik_spool::{
    FailoverRecord, PrinterHealth, VirtualPrinter, VirtualPrinterConfig, WearAlert, WearAlertLevel,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn industrial_endpoint_types_are_send_and_sync() {
    assert_send_sync::<SsccAllocateRequest>();
    assert_send_sync::<SsccAllocateResponse>();
    assert_send_sync::<ScaleWeightSnapshot>();
    assert_send_sync::<VirtualScaleReading>();
    assert_send_sync::<UpsertOdooWebhookRequest>();
    assert_send_sync::<OdooWebhookConfigResponse>();
    assert_send_sync::<OdooWebhookPayload>();
}

struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

async fn send_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&str>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to edge server");
    let body_bytes = body.unwrap_or("");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n",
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

    stream
        .write_all(req.as_bytes())
        .await
        .expect("write request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, resp_body) = text
        .split_once("\r\n\r\n")
        .expect("HTTP header/body delimiter");
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("HTTP status code");
    let headers = lines
        .filter_map(|line| {
            let (k, v) = line.split_once(':')?;
            Some((k.trim().to_owned(), v.trim().to_owned()))
        })
        .collect();
    HttpResponse {
        status,
        headers,
        body: resp_body.to_owned(),
    }
}

fn open_test_store(path: std::path::PathBuf) -> (EdgeStore, Arc<SystemClock>) {
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("key");
    let store = EdgeStore::open(&EdgeStoreConfig::new(path), key, clock.clone()).expect("store");
    (store, clock)
}

#[tokio::test]
async fn sscc_allocate_is_monotonic_persistent_and_validates_caller_input() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge.sqlite");
    let (store, clock) = open_test_store(db_path.clone());

    let connector_key = store
        .create_api_key("odoo-conn", ApiKeyScope::Connector, None, "admin:test")
        .expect("connector key");
    let print_key = store
        .create_api_key("print-only", ApiKeyScope::Print, None, "admin:test")
        .expect("print key");
    let supervise_key = store
        .create_api_key("supervise-only", ApiKeyScope::Supervise, None, "admin:test")
        .expect("supervise key");

    let cfg = EdgeServerConfig {
        node_id: Some("edge-test-1".to_owned()),
        ..EdgeServerConfig::default()
    };
    let server = EdgeServer::new(store, clock, cfg.clone()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    // Print and Supervise scopes must be rejected.
    let print_auth = format!("Bearer {}", print_key.api_key);
    let r_print = send_http(
        addr,
        "POST",
        "/api/v1/sscc/allocate",
        &[("Authorization", &print_auth)],
        Some("{}"),
    )
    .await;
    assert_eq!(r_print.status, 403);

    let sup_auth = format!("Bearer {}", supervise_key.api_key);
    let r_sup = send_http(
        addr,
        "POST",
        "/api/v1/sscc/allocate",
        &[("Authorization", &sup_auth)],
        Some("{}"),
    )
    .await;
    assert_eq!(r_sup.status, 403);

    // Connector allocates 3 SSCC-18 values with custom company prefix and extension digit.
    let conn_auth = format!("Bearer {}", connector_key.api_key);
    let mut seen = BTreeSet::new();
    let mut serials = Vec::new();
    for _ in 0..3 {
        let resp = send_http(
            addr,
            "POST",
            "/api/v1/sscc/allocate",
            &[("Authorization", &conn_auth)],
            Some(r#"{"pool_id":"dock-1","extension_digit":3,"company_prefix":"3760123"}"#),
        )
        .await;
        assert_eq!(resp.status, 200, "body: {}", resp.body);
        let parsed: SsccAllocateResponse =
            serde_json::from_str(&resp.body).expect("parse allocate response");
        assert_eq!(parsed.mode, "allocated");
        assert!(parsed.valid);
        assert_eq!(parsed.extension_digit, 3);
        assert_eq!(parsed.company_prefix.as_deref(), Some("3760123"));
        assert_eq!(parsed.sscc.len(), 18);
        assert!(parsed.sscc.starts_with("33760123"));
        validate_sscc(&parsed.sscc).expect("valid GS1 SSCC-18");
        assert!(seen.insert(parsed.sscc.clone()), "duplicate SSCC");
        serials.push(parsed.serial_reference.expect("serial reference"));
    }
    assert_eq!(serials, vec!["000000001", "000000002", "000000003"]);

    // Validate caller-supplied valid SSCC-18.
    let valid_sscc = seen.iter().next().expect("at least one").clone();
    let validate_ok = send_http(
        addr,
        "POST",
        "/api/v1/sscc/allocate",
        &[("Authorization", &conn_auth)],
        Some(&format!(r#"{{"sscc":"{valid_sscc}"}}"#)),
    )
    .await;
    assert_eq!(validate_ok.status, 200, "body: {}", validate_ok.body);
    let parsed_ok: SsccAllocateResponse =
        serde_json::from_str(&validate_ok.body).expect("parse validate response");
    assert_eq!(parsed_ok.mode, "validated");
    assert_eq!(parsed_ok.sscc, valid_sscc);
    assert!(parsed_ok.valid);

    // Reject caller-supplied invalid SSCC-18 (wrong check digit).
    let mut bad_chars: Vec<char> = valid_sscc.chars().collect();
    let last = bad_chars[17];
    bad_chars[17] = if last == '0' { '1' } else { '0' };
    let bad_sscc: String = bad_chars.into_iter().collect();
    let validate_bad = send_http(
        addr,
        "POST",
        "/api/v1/sscc/allocate",
        &[("Authorization", &conn_auth)],
        Some(&format!(r#"{{"sscc":"{bad_sscc}"}}"#)),
    )
    .await;
    assert_eq!(validate_bad.status, 400, "body: {}", validate_bad.body);
    assert!(
        validate_bad.body.contains("check digit") || validate_bad.body.contains("Invalid"),
        "expected actionable check-digit error, got: {}",
        validate_bad.body
    );

    // Reject wrong length.
    let validate_short = send_http(
        addr,
        "POST",
        "/api/v1/sscc/allocate",
        &[("Authorization", &conn_auth)],
        Some(r#"{"sscc":"12345"}"#),
    )
    .await;
    assert_eq!(validate_short.status, 400);

    // Shutdown and restart against the same SQLite DB; next SSCC must be 000000004 (monotonic).
    handle.shutdown().await;

    let (store2, clock2) = open_test_store(db_path);
    let server2 = EdgeServer::new(store2, clock2, cfg).expect("server2");
    let handle2 = server2
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn2");
    let addr2 = handle2.local_addr();

    let after_restart = send_http(
        addr2,
        "POST",
        "/api/v1/sscc/allocate",
        &[("Authorization", &conn_auth)],
        Some(r#"{"pool_id":"dock-1","extension_digit":3,"company_prefix":"3760123"}"#),
    )
    .await;
    assert_eq!(after_restart.status, 200, "body: {}", after_restart.body);
    let parsed_restart: SsccAllocateResponse =
        serde_json::from_str(&after_restart.body).expect("parse restart response");
    assert_eq!(
        parsed_restart.serial_reference.as_deref(),
        Some("000000004")
    );
    assert!(seen.insert(parsed_restart.sscc.clone()));
    validate_sscc(&parsed_restart.sscc).expect("valid GS1 SSCC-18 after restart");

    handle2.shutdown().await;
}

#[tokio::test]
async fn virtual_scale_weight_returns_deterministic_integer_milligrams() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge.sqlite");
    let clock = Arc::new(ManualClock::new(1_760_000_000_000));
    let key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("key");
    let store = EdgeStore::open(&EdgeStoreConfig::new(db_path), key, clock.clone()).expect("store");

    let connector_key = store
        .create_api_key("odoo-conn", ApiKeyScope::Connector, None, "admin:test")
        .expect("connector key");
    let print_key = store
        .create_api_key("print-only", ApiKeyScope::Print, None, "admin:test")
        .expect("print key");

    let mut cfg = EdgeServerConfig::default();
    cfg.virtual_scales.insert(
        "bench-override".to_owned(),
        VirtualScaleReading {
            weight_mg: 12_345_000,
            tare_mg: 500_000,
            stable: false,
        },
    );

    let server = EdgeServer::new(store, clock, cfg).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    // Print scope is rejected.
    let print_auth = format!("Bearer {}", print_key.api_key);
    let r_print = send_http(
        addr,
        "GET",
        "/api/v1/scales/line-01/weight",
        &[("Authorization", &print_auth)],
        None,
    )
    .await;
    assert_eq!(r_print.status, 403);

    // Deterministic default virtual scale reading for any valid scale_id.
    let conn_auth = format!("Bearer {}", connector_key.api_key);
    let r1 = send_http(
        addr,
        "GET",
        "/api/v1/scales/line-01/weight",
        &[("Authorization", &conn_auth)],
        None,
    )
    .await;
    assert_eq!(r1.status, 200, "body: {}", r1.body);
    let snap1: ScaleWeightSnapshot = serde_json::from_str(&r1.body).expect("parse scale snap");
    assert_eq!(snap1.scale_id, "line-01");
    assert_eq!(snap1.unit, "mg");
    assert!(snap1.stable);
    assert!(snap1.weight_mg > 0);
    assert!(snap1.tare_mg >= 0);
    assert_eq!(snap1.timestamp_utc, "2025-10-09T08:53:20.000Z");

    // Repeated read is strictly deterministic.
    let r2 = send_http(
        addr,
        "GET",
        "/api/v1/scales/line-01/weight",
        &[("Authorization", &conn_auth)],
        None,
    )
    .await;
    assert_eq!(r2.status, 200);
    let snap2: ScaleWeightSnapshot = serde_json::from_str(&r2.body).expect("parse scale snap2");
    assert_eq!(snap1, snap2);

    // Configured override returns exact milligrams and stability flag.
    let r_ovr = send_http(
        addr,
        "GET",
        "/api/v1/scales/bench-override/weight",
        &[("Authorization", &conn_auth)],
        None,
    )
    .await;
    assert_eq!(r_ovr.status, 200, "body: {}", r_ovr.body);
    let snap_ovr: ScaleWeightSnapshot = serde_json::from_str(&r_ovr.body).expect("parse override");
    assert_eq!(snap_ovr.weight_mg, 12_345_000);
    assert_eq!(snap_ovr.tare_mg, 500_000);
    assert!(!snap_ovr.stable);
    assert_eq!(snap_ovr.unit, "mg");

    // Invalid scale_id returns 400.
    let r_bad = send_http(
        addr,
        "GET",
        "/api/v1/scales/bad$scale/weight",
        &[("Authorization", &conn_auth)],
        None,
    )
    .await;
    assert_eq!(r_bad.status, 400);

    handle.shutdown().await;
}

struct CapturedWebhook {
    headers: Vec<(String, String)>,
    body: String,
}

impl CapturedWebhook {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

fn decode_hex(hex: &str) -> Vec<u8> {
    assert_eq!(hex.len() % 2, 0, "hex length must be even");
    let mut out = Vec::with_capacity(hex.len() / 2);
    let (chunks, remainder) = hex.as_bytes().as_chunks::<2>();
    assert_eq!(remainder, &[] as &[u8]);
    for &[hi_b, lo_b] in chunks {
        let hi = match hi_b {
            b'0'..=b'9' => hi_b - b'0',
            b'a'..=b'f' => hi_b - b'a' + 10,
            _ => panic!("invalid hex byte"),
        };
        let lo = match lo_b {
            b'0'..=b'9' => lo_b - b'0',
            b'a'..=b'f' => lo_b - b'a' + 10,
            _ => panic!("invalid hex byte"),
        };
        out.push((hi << 4) | lo);
    }
    out
}

async fn spawn_mock_webhook_receiver(
    fail_first_n: usize,
) -> (SocketAddr, mpsc::Receiver<CapturedWebhook>) {
    let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("bind webhook receiver");
    let addr = listener.local_addr().expect("receiver local_addr");
    let (tx, rx) = mpsc::channel(32);

    tokio::spawn(async move {
        let mut remaining_failures = fail_first_n;
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = vec![0_u8; 65_536];
            let mut total = 0_usize;
            loop {
                let n = match stream.read(&mut buf[total..]).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                total += n;
                if let Some(pos) = buf[..total].windows(4).position(|w| w == b"\r\n\r\n") {
                    let head_str = String::from_utf8_lossy(&buf[..pos]);
                    let content_len = head_str
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            if k.eq_ignore_ascii_case("content-length") {
                                v.trim().parse::<usize>().ok()
                            } else {
                                None
                            }
                        })
                        .unwrap_or(0);
                    if total >= pos + 4 + content_len {
                        break;
                    }
                }
            }
            let raw = String::from_utf8_lossy(&buf[..total]).into_owned();
            if let Some((head, body)) = raw.split_once("\r\n\r\n") {
                let headers: Vec<(String, String)> = head
                    .lines()
                    .skip(1)
                    .filter_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        Some((k.trim().to_owned(), v.trim().to_owned()))
                    })
                    .collect();

                if remaining_failures > 0 {
                    remaining_failures -= 1;
                    let _ = stream
                        .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                } else {
                    let _ = stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        )
                        .await;
                    let _ = tx
                        .send(CapturedWebhook {
                            headers,
                            body: body.to_owned(),
                        })
                        .await;
                }
            }
        }
    });

    (addr, rx)
}

#[tokio::test]
async fn odoo_webhook_registration_and_signed_event_delivery_with_retry() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge.sqlite");
    let (store, clock) = open_test_store(db_path);

    let admin_key = store
        .create_api_key("admin-key", ApiKeyScope::Admin, None, "admin:test")
        .expect("admin key");
    let admin_auth = format!("Bearer {}", admin_key.api_key);

    let cfg = EdgeServerConfig {
        node_id: Some("edge-wh-1".to_owned()),
        webhook_timeout: Duration::from_millis(500),
        webhook_max_attempts: 3,
        webhook_retry_backoff: Duration::from_millis(25),
        ..EdgeServerConfig::default()
    };

    let server = EdgeServer::new(store, clock, cfg).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    // Pair an Odoo connector to obtain api_key + pairing webhook_secret.
    let mint_resp = send_http(
        addr,
        "POST",
        "/api/v1/auth/pairing-keys",
        &[("Authorization", &admin_auth)],
        Some(r#"{"name":"odoo-prod"}"#),
    )
    .await;
    assert_eq!(mint_resp.status, 201, "body: {}", mint_resp.body);
    let minted: IssuedPairingKey = serde_json::from_str(&mint_resp.body).expect("minted");

    let pair_resp = send_http(
        addr,
        "POST",
        "/api/v1/auth/pair",
        &[],
        Some(&format!(r#"{{"pairing_key":"{}"}}"#, minted.pairing_key)),
    )
    .await;
    assert_eq!(pair_resp.status, 200, "body: {}", pair_resp.body);
    let paired: PairExchangeResponse = serde_json::from_str(&pair_resp.body).expect("paired");
    let conn_auth = format!("Bearer {}", paired.api_key);

    // Spawn mock webhook receiver that fails the first attempt (500) to prove retry works.
    let (wh_addr, mut wh_rx) = spawn_mock_webhook_receiver(1).await;
    let callback_url = format!("http://{wh_addr}/zetik/webhook");

    let reg_resp = send_http(
        addr,
        "PUT",
        "/api/v1/webhooks/odoo",
        &[("Authorization", &conn_auth)],
        Some(&format!(
            r#"{{"callback_url":"{callback_url}","allowed_origin":"https://erp.example.com"}}"#
        )),
    )
    .await;
    assert_eq!(reg_resp.status, 200, "body: {}", reg_resp.body);
    let reg: OdooWebhookConfigResponse = serde_json::from_str(&reg_resp.body).expect("reg");
    assert_eq!(reg.callback_url, callback_url);
    assert_eq!(reg.allowed_origins, vec!["https://erp.example.com"]);
    assert!(reg.enabled);

    // Emit the 4 operational events covered by #58.
    server.publish_event(EdgeEvent::PrinterFaulted {
        pool_id: "pool-1".to_owned(),
        printer_id: "prn-1".to_owned(),
        reason: "ribbon_out".to_owned(),
    });
    server.publish_event(EdgeEvent::FailoverTriggered {
        pool_id: "pool-1".to_owned(),
        record: FailoverRecord {
            from_printer_id: "prn-1".to_owned(),
            to_printer_id: "prn-2".to_owned(),
            reason: "ribbon_out".to_owned(),
            at_sequence: 1,
            failover_latency_ms: 42,
        },
    });
    server.publish_event(EdgeEvent::WearAlert {
        pool_id: "pool-1".to_owned(),
        alert: WearAlert {
            printer_id: "prn-1".to_owned(),
            level: WearAlertLevel::Amber,
            head_odometer_mm: 40_000_000,
            head_limit_mm: 50_000_000,
        },
    });

    // Trigger a real job_completed through VirtualPrinter + POST /api/v1/print.
    let loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let vp = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("vp-1")
            .with_tcp_bind(loopback)
            .with_snmp_bind(loopback),
    )
    .await
    .expect("virtual printer");
    let pool_resp = send_http(
        addr,
        "POST",
        "/api/v1/pools",
        &[("Authorization", &admin_auth)],
        Some(r#"{"site_id":"site-1","name":"dock-pool"}"#),
    )
    .await;
    assert_eq!(pool_resp.status, 201);
    let pool_json: serde_json::Value = serde_json::from_str(&pool_resp.body).expect("pool json");
    let pool_id = pool_json["id"].as_str().expect("pool id").to_owned();

    let prn_resp = send_http(
        addr,
        "POST",
        &format!("/api/v1/pools/{pool_id}/printers"),
        &[("Authorization", &admin_auth)],
        Some(&format!(
            r#"{{"name":"vp-1","host":"127.0.0.1","port":{},"protocol":"ZPL","role":"PRIMARY","dpi":203}}"#,
            vp.tcp_addr().port()
        )),
    )
    .await;
    assert_eq!(prn_resp.status, 201, "body: {}", prn_resp.body);

    let print_resp = send_http(
        addr,
        "POST",
        "/api/v1/print",
        &[
            ("Authorization", &conn_auth),
            ("Idempotency-Key", "odoo-wh-test-1"),
        ],
        Some(&format!(
            r#"{{"pool_id":"{pool_id}","raw_payload":"^XA^FO20,20^FDHELLO^FS^XZ","format":"ZPL2","quantity":1}}"#
        )),
    )
    .await;
    assert_eq!(print_resp.status, 201, "body: {}", print_resp.body);

    // Collect all 4 signed webhook deliveries and verify HMAC-SHA256 against pairing webhook_secret.
    let mut received_types = BTreeSet::new();
    for _ in 0..4 {
        let captured = tokio::time::timeout(Duration::from_secs(3), wh_rx.recv())
            .await
            .expect("webhook delivery timeout")
            .expect("webhook channel open");

        let ts = captured
            .header(WEBHOOK_TIMESTAMP_HEADER)
            .expect("X-Zetik-Timestamp header");
        let sig_hdr = captured
            .header(WEBHOOK_SIGNATURE_HEADER)
            .expect("X-Zetik-Signature-256 header");
        let event_hdr = captured
            .header(WEBHOOK_EVENT_HEADER)
            .expect("X-Zetik-Event header");
        let sig_hex = sig_hdr.strip_prefix("sha256=").expect("sha256= prefix");
        let sig_bytes = decode_hex(sig_hex);
        let signing_input = format!("{ts}.{}", captured.body);
        assert!(
            verify_hmac_sha256(
                paired.webhook_secret.as_bytes(),
                signing_input.as_bytes(),
                &sig_bytes
            ),
            "HMAC-SHA256 verification failed for event {event_hdr}"
        );

        let payload: OdooWebhookPayload =
            serde_json::from_str(&captured.body).expect("parse webhook payload");
        assert_eq!(payload.event_type, event_hdr);
        assert_eq!(payload.node_id, "edge-wh-1");
        received_types.insert(payload.event_type);
    }

    assert_eq!(
        received_types,
        BTreeSet::from([
            "printer_faulted".to_owned(),
            "failover_triggered".to_owned(),
            "wear_alert".to_owned(),
            "job_completed".to_owned(),
        ])
    );

    vp.shutdown().await;
    handle.shutdown().await;
}

#[tokio::test]
async fn cors_and_private_network_access_headers_allow_registered_and_reject_unregistered_origins()
{
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge.sqlite");
    let (store, clock) = open_test_store(db_path.clone());

    let connector_key = store
        .create_api_key("odoo-cors", ApiKeyScope::Connector, None, "admin:test")
        .expect("connector key");
    let conn_auth = format!("Bearer {}", connector_key.api_key);

    let server = EdgeServer::new(store, clock, EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    // Register Odoo origin via PUT /api/v1/webhooks/odoo.
    let reg = send_http(
        addr,
        "PUT",
        "/api/v1/webhooks/odoo",
        &[("Authorization", &conn_auth)],
        Some(r#"{"callback_url":"http://127.0.0.1:8069/zetik/webhook","allowed_origin":"https://erp.acme.test"}"#),
    )
    .await;
    assert_eq!(reg.status, 200, "body: {}", reg.body);

    // Preflight OPTIONS for registered origin succeeds with CORS + PNA headers.
    let preflight_ok = send_http(
        addr,
        "OPTIONS",
        "/api/v1/print",
        &[
            ("Origin", "https://erp.acme.test"),
            ("Access-Control-Request-Method", "POST"),
            (
                "Access-Control-Request-Headers",
                "Authorization, Content-Type",
            ),
            ("Access-Control-Request-Private-Network", "true"),
        ],
        None,
    )
    .await;
    assert_eq!(preflight_ok.status, 204);
    assert_eq!(
        preflight_ok.header("Access-Control-Allow-Origin"),
        Some("https://erp.acme.test")
    );
    assert_eq!(
        preflight_ok.header("Access-Control-Allow-Private-Network"),
        Some("true")
    );

    // Actual request from registered origin carries CORS + PNA headers.
    let actual_ok = send_http(
        addr,
        "GET",
        "/api/v1/scales/line-01/weight",
        &[
            ("Authorization", &conn_auth),
            ("Origin", "https://erp.acme.test"),
        ],
        None,
    )
    .await;
    assert_eq!(actual_ok.status, 200);
    assert_eq!(
        actual_ok.header("Access-Control-Allow-Origin"),
        Some("https://erp.acme.test")
    );
    assert_eq!(
        actual_ok.header("Access-Control-Allow-Private-Network"),
        Some("true")
    );

    // Preflight OPTIONS for unregistered origin is rejected (403, no allow headers).
    let preflight_bad = send_http(
        addr,
        "OPTIONS",
        "/api/v1/print",
        &[
            ("Origin", "https://evil.unregistered.test"),
            ("Access-Control-Request-Method", "POST"),
            ("Access-Control-Request-Private-Network", "true"),
        ],
        None,
    )
    .await;
    assert_eq!(preflight_bad.status, 403);
    assert!(
        preflight_bad
            .header("Access-Control-Allow-Origin")
            .is_none()
    );
    assert!(
        preflight_bad
            .header("Access-Control-Allow-Private-Network")
            .is_none()
    );

    // Normal request from unregistered origin omits CORS/PNA headers.
    let actual_bad = send_http(
        addr,
        "GET",
        "/api/v1/scales/line-01/weight",
        &[
            ("Authorization", &conn_auth),
            ("Origin", "https://evil.unregistered.test"),
        ],
        None,
    )
    .await;
    assert_eq!(actual_bad.status, 200);
    assert!(actual_bad.header("Access-Control-Allow-Origin").is_none());
    assert!(
        actual_bad
            .header("Access-Control-Allow-Private-Network")
            .is_none()
    );

    // Restart server against same DB: registered origin persists and still passes preflight.
    handle.shutdown().await;
    let (store2, clock2) = open_test_store(db_path);
    let server2 = EdgeServer::new(store2, clock2, EdgeServerConfig::default()).expect("server2");
    let handle2 = server2
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn2");
    let addr2 = handle2.local_addr();

    let preflight_restart = send_http(
        addr2,
        "OPTIONS",
        "/api/v1/print",
        &[
            ("Origin", "https://erp.acme.test"),
            ("Access-Control-Request-Method", "POST"),
            ("Access-Control-Request-Private-Network", "true"),
        ],
        None,
    )
    .await;
    assert_eq!(preflight_restart.status, 204);
    assert_eq!(
        preflight_restart.header("Access-Control-Allow-Origin"),
        Some("https://erp.acme.test")
    );
    assert_eq!(
        preflight_restart.header("Access-Control-Allow-Private-Network"),
        Some("true")
    );

    handle2.shutdown().await;
}

#[tokio::test]
async fn stalled_webhook_endpoint_never_blocks_printing() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge.sqlite");
    let (store, clock) = open_test_store(db_path);

    let admin_key = store
        .create_api_key("admin-key", ApiKeyScope::Admin, None, "admin:test")
        .expect("admin key");
    let admin_auth = format!("Bearer {}", admin_key.api_key);

    // Start a blackhole TCP listener that accepts connections and never replies.
    let blackhole = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("bind blackhole");
    let bh_addr = blackhole.local_addr().expect("bh addr");
    let bh_task = tokio::spawn(async move {
        let mut sockets = Vec::new();
        while let Ok((sock, _)) = blackhole.accept().await {
            sockets.push(sock);
        }
    });

    let cfg = EdgeServerConfig {
        webhook_timeout: Duration::from_secs(2),
        webhook_max_attempts: 2,
        webhook_retry_backoff: Duration::from_millis(50),
        ..EdgeServerConfig::default()
    };

    let server = EdgeServer::new(store, clock, cfg).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let reg = send_http(
        addr,
        "PUT",
        "/api/v1/webhooks/odoo",
        &[("Authorization", &admin_auth)],
        Some(&format!(r#"{{"callback_url":"http://{bh_addr}/hang"}}"#)),
    )
    .await;
    assert_eq!(reg.status, 200);

    let loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let vp = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("vp-fast")
            .with_tcp_bind(loopback)
            .with_snmp_bind(loopback),
    )
    .await
    .expect("virtual printer");
    let pool_resp = send_http(
        addr,
        "POST",
        "/api/v1/pools",
        &[("Authorization", &admin_auth)],
        Some(r#"{"site_id":"site-1","name":"fast-pool"}"#),
    )
    .await;
    let pool_json: serde_json::Value = serde_json::from_str(&pool_resp.body).expect("pool json");
    let pool_id = pool_json["id"].as_str().expect("pool id").to_owned();
    let _ = send_http(
        addr,
        "POST",
        &format!("/api/v1/pools/{pool_id}/printers"),
        &[("Authorization", &admin_auth)],
        Some(&format!(
            r#"{{"name":"vp-fast","host":"127.0.0.1","port":{},"protocol":"ZPL","role":"PRIMARY","dpi":203}}"#,
            vp.tcp_addr().port()
        )),
    )
    .await;

    let started = std::time::Instant::now();
    let print_resp = send_http(
        addr,
        "POST",
        "/api/v1/print",
        &[
            ("Authorization", &admin_auth),
            ("Idempotency-Key", "non-blocking-wh-1"),
        ],
        Some(&format!(
            r#"{{"pool_id":"{pool_id}","raw_payload":"^XA^FO20,20^FDFAST^FS^XZ","format":"ZPL2","quantity":1}}"#
        )),
    )
    .await;
    let elapsed = started.elapsed();

    assert_eq!(print_resp.status, 201, "body: {}", print_resp.body);
    assert!(
        elapsed < Duration::from_millis(500),
        "printing stalled for {elapsed:?} despite non-blocking webhook dispatch"
    );

    bh_task.abort();
    vp.shutdown().await;
    handle.shutdown().await;
}

#[test]
fn upsert_odoo_webhook_request_debug_redacts_secret() {
    let req = UpsertOdooWebhookRequest {
        callback_url: "https://odoo.acme.test/zetik/webhook".to_owned(),
        allowed_origin: Some("https://odoo.acme.test".to_owned()),
        allowed_origins: None,
        enabled: Some(true),
        webhook_secret: Some("whsec_super_secret_do_not_leak_42".to_owned()),
    };
    let debug_out = format!("{req:?}");
    assert!(
        !debug_out.contains("whsec_super_secret_do_not_leak_42"),
        "UpsertOdooWebhookRequest Debug must redact webhook_secret: {debug_out}"
    );
    assert!(
        debug_out.contains("[REDACTED]"),
        "UpsertOdooWebhookRequest Debug should show [REDACTED]: {debug_out}"
    );
}

struct TestWebhookEd25519Signer {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
}

impl TestWebhookEd25519Signer {
    fn generate() -> Self {
        let key = Ed25519TlsKey::generate().expect("ed25519 keygen");
        let pub_bytes = key.public_key_bytes();
        Self { key, pub_bytes }
    }
}

impl rcgen::PublicKeyData for TestWebhookEd25519Signer {
    fn der_bytes(&self) -> &[u8] {
        &self.pub_bytes
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ED25519
    }
}

impl SigningKey for TestWebhookEd25519Signer {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        Ok(self.key.sign_raw(msg).to_vec())
    }
}

#[tokio::test]
async fn signed_https_webhook_delivers_over_tls_1_3() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge.sqlite");
    let (store, clock) = open_test_store(db_path);

    let admin_key = store
        .create_api_key("admin-key", ApiKeyScope::Admin, None, "admin:test")
        .expect("admin key");
    let admin_auth = format!("Bearer {}", admin_key.api_key);

    // Self-signed TLS 1.3 receiver for `localhost`.
    let signer = TestWebhookEd25519Signer::generate();
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).expect("cert params");
    params.serial_number = Some(rcgen::SerialNumber::from(99_u64));
    let cert = params.self_signed(&signer).expect("self-signed cert");
    let cert_der = cert.der().to_vec();
    let pkcs8 = signer.key.to_pkcs8_der();

    let server_tls = ServerConfig::builder_with_provider(Arc::new(rustls_pure::provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3 server")
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert_der.clone())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8.as_bytes().to_vec())),
        )
        .expect("server cert");
    let acceptor = TlsAcceptor::from(Arc::new(server_tls));

    let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("bind https webhook listener");
    let receiver_port = listener.local_addr().expect("receiver addr").port();

    let (tx, mut rx) = mpsc::channel::<(Vec<(String, String)>, Vec<u8>)>(4);
    let receiver_task = tokio::spawn(async move {
        if let Ok((tcp, _)) = listener.accept().await
            && let Ok(mut tls_stream) = acceptor.accept(tcp).await
        {
            let mut buf = Vec::new();
            let mut chunk = [0_u8; 4096];
            let mut content_len: Option<usize> = None;
            let mut header_end: Option<usize> = None;
            while let Ok(n) = tls_stream.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none()
                    && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let head_str = String::from_utf8_lossy(&buf[..pos]);
                    for line in head_str.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':')
                            && k.trim().eq_ignore_ascii_case("Content-Length")
                        {
                            content_len = v.trim().parse::<usize>().ok();
                        }
                    }
                }
                if let (Some(end), Some(len)) = (header_end, content_len)
                    && buf.len() >= end + len
                {
                    break;
                }
            }

            if let Some(end) = header_end {
                let head_str = String::from_utf8_lossy(&buf[..end - 4]);
                let headers: Vec<(String, String)> = head_str
                    .lines()
                    .skip(1)
                    .filter_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        Some((k.trim().to_owned(), v.trim().to_owned()))
                    })
                    .collect();
                let body = buf[end..].to_vec();
                let _ = tls_stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK",
                    )
                    .await;
                let _ = tls_stream.shutdown().await;
                let _ = tx.send((headers, body)).await;
            }
        }
    });

    let cfg = EdgeServerConfig {
        webhook_timeout: Duration::from_secs(3),
        webhook_max_attempts: 2,
        webhook_retry_backoff: Duration::from_millis(50),
        webhook_tls_root_certs_der: vec![cert_der],
        ..EdgeServerConfig::default()
    };

    let server = EdgeServer::new(store, clock, cfg).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let secret = "whsec_https_tls13_test_secret";
    let callback_url = format!("https://localhost:{receiver_port}/zetik/webhook");
    let reg = send_http(
        addr,
        "PUT",
        "/api/v1/webhooks/odoo",
        &[("Authorization", &admin_auth)],
        Some(&format!(
            r#"{{"callback_url":"{callback_url}","webhook_secret":"{secret}"}}"#
        )),
    )
    .await;
    assert_eq!(reg.status, 200, "body: {}", reg.body);

    server.publish_event(EdgeEvent::WearAlert {
        pool_id: "pool-tls".to_owned(),
        alert: WearAlert {
            printer_id: "prn-tls-1".to_owned(),
            level: WearAlertLevel::Amber,
            head_odometer_mm: 41_000_000,
            head_limit_mm: 50_000_000,
        },
    });

    let (headers, body) = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("HTTPS webhook delivery timed out")
        .expect("HTTPS webhook channel closed");

    let header_val = |name: &str| -> Option<String> {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    };
    assert_eq!(
        header_val(WEBHOOK_EVENT_HEADER).as_deref(),
        Some("wear_alert")
    );
    let ts = header_val(WEBHOOK_TIMESTAMP_HEADER).expect("timestamp header");
    let sig = header_val(WEBHOOK_SIGNATURE_HEADER).expect("signature header");
    let sig_hex = sig.strip_prefix("sha256=").expect("sha256= prefix");
    assert_eq!(sig_hex.len(), 64);

    let mut sig_bytes = [0_u8; 32];
    for (idx, chunk) in sig_hex.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let hex_pair = std::str::from_utf8(chunk).expect("utf8 hex");
        sig_bytes[idx] = u8::from_str_radix(hex_pair, 16).expect("hex byte");
    }
    let mut signing_input = format!("{ts}.").into_bytes();
    signing_input.extend_from_slice(&body);
    assert!(
        verify_hmac_sha256(secret.as_bytes(), &signing_input, &sig_bytes),
        "HTTPS webhook HMAC-SHA256 signature must verify"
    );

    let parsed: OdooWebhookPayload = serde_json::from_slice(&body).expect("webhook payload json");
    assert_eq!(parsed.event_type, "wear_alert");

    let _ = receiver_task.await;
    handle.shutdown().await;
}

#[test]
fn edge_event_contract_fixtures_match_odoo_consumer() {
    let fixture_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../addons/odoo_zetik_print/tests/fixtures/edge_contract_fixtures.json");
    let raw = std::fs::read_to_string(&fixture_path).expect("read shared Odoo contract fixtures");
    let fixtures: serde_json::Value =
        serde_json::from_str(&raw).expect("parse shared Odoo contract fixtures");

    let cases: [(&str, EdgeEvent); 5] = [
        (
            "printer_faulted",
            EdgeEvent::PrinterFaulted {
                pool_id: "pool-dock-a".to_owned(),
                printer_id: "zebra-zt411-1".to_owned(),
                reason: "ribbon_out".to_owned(),
            },
        ),
        (
            "failover_triggered",
            EdgeEvent::FailoverTriggered {
                pool_id: "pool-dock-a".to_owned(),
                record: FailoverRecord {
                    from_printer_id: "zebra-zt411-1".to_owned(),
                    to_printer_id: "zebra-zt411-2".to_owned(),
                    reason: "ribbon_out".to_owned(),
                    at_sequence: 1,
                    failover_latency_ms: 142,
                },
            },
        ),
        (
            "wear_alert",
            EdgeEvent::WearAlert {
                pool_id: "pool-dock-a".to_owned(),
                alert: WearAlert {
                    printer_id: "zebra-zt411-1".to_owned(),
                    level: WearAlertLevel::Amber,
                    head_odometer_mm: 42_000_000,
                    head_limit_mm: 50_000_000,
                },
            },
        ),
        (
            "job_completed",
            EdgeEvent::JobCompleted {
                job_id: "job_01JCONTRACT".to_owned(),
                pool_id: "pool-dock-a".to_owned(),
                total_labels: 4,
                void_count: 0,
                rfid: Vec::new(),
            },
        ),
        (
            "job_completed_rfid",
            EdgeEvent::JobCompleted {
                job_id: "job_01JCONTRACTRFID".to_owned(),
                pool_id: "pool-dock-a".to_owned(),
                total_labels: 1,
                void_count: 0,
                rfid: vec![RfidTagRecord {
                    sequence: 0,
                    sscc: Some("006141410000000012".to_owned()),
                    epc_hex: "3154257BF400000001000000".to_owned(),
                    tid_hex: Some("E280116012345678".to_owned()),
                    attempts: 1,
                    read_back: None,
                }],
            },
        ),
    ];

    for (key, event) in cases {
        let envelope = fixtures
            .get(key)
            .unwrap_or_else(|| panic!("missing contract fixture key `{key}`"));
        let expected_data = envelope
            .get("data")
            .unwrap_or_else(|| panic!("missing `data` field in fixture `{key}`"));
        let actual_data = serde_json::to_value(&event).expect("serialize EdgeEvent");
        assert_eq!(
            &actual_data, expected_data,
            "Rust EdgeEvent::{key} serialization drifted from shared Odoo contract fixture"
        );
    }
}

#[test]
fn pools_response_fixture_matches_odoo_consumer() {
    let fixture_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../addons/odoo_zetik_print/tests/fixtures/edge_pools_response.json");
    let raw = std::fs::read_to_string(&fixture_path).expect("read shared pools fixture");
    let expected: serde_json::Value = serde_json::from_str(&raw).expect("parse shared fixture");

    // The round trip fails on any field or value that the edge does not emit.
    let pools: Vec<PoolOverview> =
        serde_json::from_value(expected.clone()).expect("fixture is a valid pools response");
    let actual = serde_json::to_value(&pools).expect("serialize pools response");
    assert_eq!(
        actual, expected,
        "Rust PoolOverview serialization drifted from shared Odoo pools fixture"
    );

    // Exhaustive on purpose: a new state must reach `core/pool_health.py` and the fixture.
    let states: BTreeSet<&str> = pools
        .iter()
        .flat_map(|overview| &overview.live_printers)
        .map(|printer| match &printer.health {
            PrinterHealth::Online => "online",
            PrinterHealth::Faulted { .. } => "faulted",
        })
        .collect();
    assert_eq!(
        states,
        BTreeSet::from(["faulted", "online"]),
        "shared Odoo pools fixture must cover every printer state"
    );
}
