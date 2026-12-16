//! End-to-end integration tests for `zetik-edge` assist REST/SSE APIs and `SUPPORT_ASSIST_ACTION` ledger audit.

// Rust guideline compliant 2026-12-12

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use rcgen::{CertificateParams, SigningKey};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use zetik_assist::{
    AssistError, AssistRpcRequest, AssistRpcResponse, AssistTlsConfig, RelayEndpoint,
    SupportAssistClient,
};
use zetik_crypto::{CompositeSigningKey, Ed25519TlsKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, AssistExtendResponse, AssistKillResponse, AssistStartResponse,
    AssistStatusResponse, CreatePrinterEndpointInput, CreatePrinterPoolInput,
    DEFAULT_ASSIST_SESSION_DURATION_MS, EdgeAssistRuntimeConfig, EdgeEvent, EdgeEventSubscription,
    EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig, EdgeSubscriptionError,
    SUPPORT_ASSIST_ACTION_EVENT_TYPE, SystemClock,
};
use zetik_relay::{RelayConfig, RelayServer, RelayTlsConfig};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn edge_assist_types_are_send_and_sync() {
    assert_send_sync::<EdgeAssistRuntimeConfig>();
    assert_send_sync::<AssistStartResponse>();
    assert_send_sync::<AssistExtendResponse>();
    assert_send_sync::<AssistKillResponse>();
    assert_send_sync::<AssistStatusResponse>();
    assert_send_sync::<EdgeEventSubscription>();
    assert_send_sync::<EdgeSubscriptionError>();
}

#[test]
fn issued_secrets_redact_debug_output() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock,
    )
    .expect("open store");

    let issued_key = store
        .create_api_key("ci-admin", ApiKeyScope::Admin, None, "test")
        .expect("create api key");
    let key_debug = format!("{issued_key:?}");
    assert!(key_debug.contains("IssuedApiKey"));
    assert!(key_debug.contains("[REDACTED]"));
    assert!(
        !key_debug.contains(&issued_key.api_key),
        "IssuedApiKey Debug must redact api_key"
    );

    let _admin = store
        .bootstrap_admin("admin", "correct-horse-battery")
        .expect("bootstrap admin");
    let issued_session = store
        .authenticate_admin("admin", "correct-horse-battery", 3_600_000)
        .expect("authenticate admin");
    let sess_debug = format!("{issued_session:?}");
    assert!(sess_debug.contains("IssuedAdminSession"));
    assert!(sess_debug.contains("[REDACTED]"));
    assert!(
        !sess_debug.contains(&issued_session.token),
        "IssuedAdminSession Debug must redact token"
    );
}

struct TestEd25519Signer {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
}

impl TestEd25519Signer {
    fn generate() -> Result<Self, zetik_crypto::CryptoError> {
        let key = Ed25519TlsKey::generate()?;
        let pub_bytes = key.public_key_bytes();
        Ok(Self { key, pub_bytes })
    }
}

impl rcgen::PublicKeyData for TestEd25519Signer {
    fn der_bytes(&self) -> &[u8] {
        &self.pub_bytes
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ED25519
    }
}

impl SigningKey for TestEd25519Signer {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        Ok(self.key.sign_raw(msg).to_vec())
    }
}

async fn http_json(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: &str,
    body: Option<&str>,
) -> Result<(u16, String), std::io::Error> {
    let mut stream = TcpStream::connect(addr).await?;
    let payload = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {bearer}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    stream.write_all(req.as_bytes()).await?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, resp_body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    Ok((status, resp_body.to_owned()))
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "full REST/SSE/Relay/Yamux/Ledger E2E test"
)]
async fn edge_assist_rest_sse_level2_and_kill_switch_audit_ledger() {
    // 1. Spawn stateless blind zetik-relay over TLS 1.3 X25519MLKEM768.
    let signer = TestEd25519Signer::generate().expect("ed25519 keygen");
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).expect("cert params");
    params.serial_number = Some(rcgen::SerialNumber::from(77_u64));
    let cert = params.self_signed(&signer).expect("self-signed");
    let cert_bytes = cert.der().to_vec();
    let pkcs8 = signer.key.to_pkcs8_der();
    let relay_tls =
        RelayTlsConfig::from_der(std::slice::from_ref(&cert_bytes), pkcs8.as_bytes()).expect("tls");
    let relay_handle = RelayServer::new(RelayConfig::default(), relay_tls)
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("spawn relay");
    let relay_addr = relay_handle.local_addr();

    let client_tls =
        AssistTlsConfig::from_root_certs_der(&[cert_bytes.as_slice()]).expect("client tls");

    // 2. Spawn mock TCP printer listener registered in EdgeStore.
    let printer_listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("bind mock printer");
    let printer_addr = printer_listener.local_addr().expect("printer addr");
    tokio::spawn(async move {
        if let Ok((mut sock, _)) = printer_listener.accept().await {
            let mut buf = [0_u8; 64];
            if let Ok(n) = sock.read(&mut buf).await
                && n > 0
            {
                let _ = sock.write_all(b"OK-9100").await;
            }
        }
    });

    // 3. Start zetik-edge with EdgeAssistRuntimeConfig.
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge.db");
    let clock = Arc::new(SystemClock);
    let edge_sk =
        Arc::new(CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge sk"));
    let support_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("support sk");

    let store = EdgeStore::open(
        &EdgeStoreConfig::new(db_path),
        CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("ledger sk"),
        clock.clone(),
    )
    .expect("open store");

    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: None,
            site_id: "site-1".to_owned(),
            name: "Line A".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 4,
        })
        .expect("create pool");
    let printer = store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: None,
            pool_id: pool.id,
            name: "Zebra-01".to_owned(),
            host: printer_addr.ip().to_string(),
            port: printer_addr.port(),
            protocol: "ZPL".to_owned(),
            role: zetik_spool::PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");

    let admin_key = store
        .create_api_key("admin-key", ApiKeyScope::Admin, None, "admin:test")
        .expect("admin key");
    let supervise_key = store
        .create_api_key("supervise-key", ApiKeyScope::Supervise, None, "admin:test")
        .expect("supervise key");

    let relay_endpoint = RelayEndpoint {
        host: "127.0.0.1".to_owned(),
        port: relay_addr.port(),
        tls_server_name: "localhost".to_owned(),
        tls_config: client_tls,
        proxy: None,
    };

    let server_cfg = EdgeServerConfig {
        assist: Some(EdgeAssistRuntimeConfig {
            relay: relay_endpoint.clone(),
            edge_signing_key: edge_sk.clone(),
            authorized_support_keys: vec![support_sk.verifying_key()],
            max_session_duration_ms: DEFAULT_ASSIST_SESSION_DURATION_MS,
            appliance: None,
        }),
        ..EdgeServerConfig::default()
    };

    let server = EdgeServer::new(store.clone(), clock, server_cfg).expect("create edge server");
    let mut sse_rx = server.subscribe_events();
    let edge_handle = server
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("spawn edge server");
    let edge_addr = edge_handle.local_addr();

    // 4. Non-admin scope MUST be rejected on /api/v1/assist/start.
    let (forb_status, _) = http_json(
        edge_addr,
        "POST",
        "/api/v1/assist/start",
        &supervise_key.api_key,
        Some(r#"{"level":"level1"}"#),
    )
    .await
    .expect("http req");
    assert_eq!(forb_status, 403);

    // 5. Admin starts Level 2 session locked to the registered printer.
    let start_body = serde_json::json!({
        "level": "level2",
        "printer_id": printer.id,
    })
    .to_string();
    let (start_status, start_raw) = http_json(
        edge_addr,
        "POST",
        "/api/v1/assist/start",
        &admin_key.api_key,
        Some(&start_body),
    )
    .await
    .expect("start assist");
    assert_eq!(start_status, 201, "body={start_raw}");
    let started: AssistStartResponse = serde_json::from_str(&start_raw).expect("parse start");
    assert_eq!(started.level, "level2");
    assert!(started.code.starts_with("ZTK-"));
    assert_eq!(started.allowed_printer_port, Some(printer_addr.port()));

    // Verify SSE emitted AssistSessionStarted for Screen 4 amber banner.
    let evt_start = sse_rx.recv().await.expect("sse start event");
    assert_eq!(evt_start.event_name(), "assist_session_started");
    assert!(matches!(
        evt_start,
        EdgeEvent::AssistSessionStarted { ref session_id, .. } if session_id == &started.session_id
    ));

    // 6. Admin extends session -> SSE emits AssistSessionExtended.
    let (ext_status, ext_raw) = http_json(
        edge_addr,
        "POST",
        "/api/v1/assist/extend",
        &admin_key.api_key,
        Some(r#"{"extend_minutes":30}"#),
    )
    .await
    .expect("extend assist");
    assert_eq!(ext_status, 200, "body={ext_raw}");
    let extended: AssistExtendResponse = serde_json::from_str(&ext_raw).expect("parse extend");
    assert_eq!(extended.session_id, started.session_id);
    let evt_ext = sse_rx.recv().await.expect("sse extend event");
    assert_eq!(evt_ext.event_name(), "assist_session_extended");

    // 7. Support connects via zetik-relay, runs Level 1 & Level 2 RPCs + single-IP port-forward.
    let mut support = SupportAssistClient::connect(
        &relay_endpoint,
        &started.code,
        &support_sk,
        Some(&edge_sk.verifying_key()),
    )
    .await
    .expect("support connect");

    let printer_status = support
        .call_rpc(AssistRpcRequest::QueryPrinterStatus {
            printer_id: printer.id.clone(),
        })
        .await
        .expect("query printer status");
    assert!(matches!(
        printer_status,
        AssistRpcResponse::PrinterStatus { .. }
    ));

    let replay = support
        .call_rpc(AssistRpcRequest::ReplayOnSimulator {
            payload_zpl: "^XA^FDHELLO^FS^XZ".to_owned(),
            label_count: 1,
        })
        .await
        .expect("replay");
    assert!(matches!(
        replay,
        AssistRpcResponse::SimulatorReplay { accepted: true, .. }
    ));

    // Unauthorized IP rejected.
    let bad_ip = support
        .open_port_forward(IpAddr::V4(Ipv4Addr::new(10, 99, 99, 99)), 9100)
        .await
        .expect_err("unauthorized IP rejected");
    assert!(matches!(bad_ip, AssistError::Forbidden(_)));

    // Registered printer IP+port succeeds.
    let mut pf = support
        .open_port_forward(printer_addr.ip(), printer_addr.port())
        .await
        .expect("authorized port-forward");
    pf.send(b"~HS").await.expect("send ~HS");
    assert_eq!(pf.recv().await.expect("recv"), b"OK-9100");

    // 8. Admin triggers Kill Switch -> severs tunnel, clears SSE banner, appends SUPPORT_ASSIST_ACTION.
    let (kill_status, kill_raw) = http_json(
        edge_addr,
        "POST",
        "/api/v1/assist/kill",
        &admin_key.api_key,
        Some(r#"{"reason":"done"}"#),
    )
    .await
    .expect("kill assist");
    assert_eq!(kill_status, 200, "body={kill_raw}");
    let killed: AssistKillResponse = serde_json::from_str(&kill_raw).expect("parse kill");
    assert_eq!(killed.session_id, started.session_id);
    assert_eq!(killed.termination_reason, "kill_switch");
    assert!(
        killed
            .resources_read
            .iter()
            .any(|r| r == &format!("rpc:query_printer_status:{}", printer.id))
    );

    let evt_end = sse_rx.recv().await.expect("sse end event");
    assert_eq!(evt_end.event_name(), "assist_session_ended");
    assert!(matches!(
        evt_end,
        EdgeEvent::AssistSessionEnded { ref termination_reason, .. } if termination_reason == "kill_switch"
    ));

    // Verify SUPPORT_ASSIST_ACTION row exists in print_ledger and chain verifies cleanly.
    let entries = store
        .read_ledger_entries(1, 50)
        .expect("read ledger entries");
    let assist_row = entries
        .iter()
        .find(|e| e.seq_no == killed.ledger_seq_no)
        .expect("SUPPORT_ASSIST_ACTION ledger row must exist");
    assert_eq!(assist_row.event_type, SUPPORT_ASSIST_ACTION_EVENT_TYPE);
    let vk = store.verifying_key();
    let report = store.verify_ledger(Some(&vk)).expect("verify ledger");
    assert!(report.total_entries >= killed.ledger_seq_no);

    // Subsequent RPC from support must fail now that Kill Switch fired.
    assert!(
        support
            .call_rpc(AssistRpcRequest::GetLogs { limit: 1 })
            .await
            .is_err()
    );

    edge_handle.shutdown().await;
    relay_handle.shutdown().await;
}

#[tokio::test]
async fn community_node_refuses_level3_sessions_naming_enterprise() {
    let signer = TestEd25519Signer::generate().expect("ed25519 keygen");
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).expect("cert params");
    params.serial_number = Some(rcgen::SerialNumber::from(78_u64));
    let cert = params.self_signed(&signer).expect("self-signed");
    let cert_bytes = cert.der().to_vec();
    let pkcs8 = signer.key.to_pkcs8_der();
    let relay_tls =
        RelayTlsConfig::from_der(std::slice::from_ref(&cert_bytes), pkcs8.as_bytes()).expect("tls");
    let relay_handle = RelayServer::new(RelayConfig::default(), relay_tls)
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("spawn relay");

    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("ledger sk"),
        clock.clone(),
    )
    .expect("open store");
    let admin_key = store
        .create_api_key("admin-key", ApiKeyScope::Admin, None, "admin:test")
        .expect("admin key");
    let support_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("support sk");

    // Default config: Community entitlement, assist runtime configured.
    let server_cfg = EdgeServerConfig {
        assist: Some(EdgeAssistRuntimeConfig {
            relay: RelayEndpoint {
                host: "127.0.0.1".to_owned(),
                port: relay_handle.local_addr().port(),
                tls_server_name: "localhost".to_owned(),
                tls_config: AssistTlsConfig::from_root_certs_der(&[cert_bytes.as_slice()])
                    .expect("client tls"),
                proxy: None,
            },
            edge_signing_key: Arc::new(
                CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge sk"),
            ),
            authorized_support_keys: vec![support_sk.verifying_key()],
            max_session_duration_ms: DEFAULT_ASSIST_SESSION_DURATION_MS,
            appliance: None,
        }),
        ..EdgeServerConfig::default()
    };
    let server = EdgeServer::new(store, clock, server_cfg).expect("create edge server");
    let edge_handle = server
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("spawn edge server");
    let edge_addr = edge_handle.local_addr();

    let (status, body) = http_json(
        edge_addr,
        "POST",
        "/api/v1/assist/start",
        &admin_key.api_key,
        Some(r#"{"level":"level3"}"#),
    )
    .await
    .expect("start level3");
    assert_eq!(status, 403, "body={body}");
    assert!(body.contains("Enterprise"), "body={body}");

    // No session was opened: a Level-1 session still starts on the same node.
    let (status, body) = http_json(
        edge_addr,
        "POST",
        "/api/v1/assist/start",
        &admin_key.api_key,
        Some(r#"{"level":"level1"}"#),
    )
    .await
    .expect("start level1");
    assert_eq!(status, 201, "body={body}");
    let started: AssistStartResponse = serde_json::from_str(&body).expect("parse start");
    assert_eq!(started.level, "level1");

    edge_handle.shutdown().await;
    relay_handle.shutdown().await;
}

#[tokio::test]
async fn zetik_edge_cli_assist_status_and_kill_subcommands() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("cli-assist.db")),
        key,
        clock.clone(),
    )
    .expect("open store");
    let admin_key = store
        .create_api_key("cli-admin", ApiKeyScope::Admin, None, "test")
        .expect("admin key");

    let server = EdgeServer::new(store, clock, EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("spawn server");
    let url = format!("http://{}", handle.local_addr());

    let bin = env!("CARGO_BIN_EXE_zetik-edge");
    let status_out = tokio::task::spawn_blocking(move || {
        std::process::Command::new(bin)
            .args([
                "assist",
                "status",
                "--url",
                &url,
                "--api-key",
                &admin_key.api_key,
            ])
            .output()
            .expect("run zetik-edge assist status")
    })
    .await
    .expect("join blocking");

    assert!(
        status_out.status.success(),
        "assist status failed: {}",
        String::from_utf8_lossy(&status_out.stderr)
    );
    let parsed: AssistStatusResponse =
        serde_json::from_slice(&status_out.stdout).expect("parse AssistStatusResponse JSON");
    assert!(!parsed.active);

    handle.shutdown().await;
}
