//! Integration tests for persistent outbound Cloud tunnels (`zetik-edge` <-> `zetik-relay`).

// Rust guideline compliant 2026-12-08

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "Integration tests panic via expect and exercise multi-step end-to-end scenarios"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use rcgen::{CertificateParams, SigningKey};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use zetik_crypto::{CompositeSigningKey, Ed25519TlsKey, SuiteId};
use zetik_edge::{
    AssistStatusResponse, CloudTunnelConfig, CloudTunnelStatus, CloudTunnelTlsConfig, EdgeServer,
    EdgeServerConfig, EdgeStore, EdgeStoreConfig, IssuedPairingKey, PairExchangeResponse,
    PreviewResponse, PrintJobResponse, SystemClock, decode_pairing_key,
};
use zetik_relay::{RelayConfig, RelayServer, RelayTlsConfig};
use zetik_spool::{VirtualPrinter, VirtualPrinterConfig};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn cloud_tunnel_types_are_send_and_sync_and_redact_secrets() {
    assert_send_sync::<CloudTunnelConfig>();
    assert_send_sync::<CloudTunnelTlsConfig>();
    assert_send_sync::<CloudTunnelStatus>();

    let tls = CloudTunnelTlsConfig::from_root_certs_der(&[]).expect("empty tls");
    let cfg = CloudTunnelConfig {
        host: "127.0.0.1".to_owned(),
        port: 443,
        tls_server_name: "relay.zetik.io".to_owned(),
        tls_config: tls,
        proxy: None,
        tunnel_token: "ztk_node_super_secret_999".to_owned(),
        public_relay_url: None,
        initial_backoff: Duration::from_millis(50),
        max_backoff: Duration::from_secs(5),
    };
    let debug_str = format!("{cfg:?}");
    assert!(debug_str.contains("[REDACTED]"));
    assert!(
        !debug_str.contains("ztk_node_super_secret_999"),
        "CloudTunnelConfig Debug must never leak tunnel_token"
    );
}

struct TestEd25519Signer {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
}

impl TestEd25519Signer {
    fn generate() -> Self {
        let key = Ed25519TlsKey::generate().expect("ed25519 keygen");
        let pub_bytes = key.public_key_bytes();
        Self { key, pub_bytes }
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

fn make_localhost_tls() -> (RelayTlsConfig, Vec<u8>, Arc<ClientConfig>) {
    let signer = TestEd25519Signer::generate();
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).expect("cert params");
    params.serial_number = Some(rcgen::SerialNumber::from(88_u64));
    let cert = params.self_signed(&signer).expect("self-signed cert");
    let cert_der = cert.der().to_vec();
    let pkcs8 = signer.key.to_pkcs8_der();

    let server_tls = RelayTlsConfig::from_der(std::slice::from_ref(&cert_der), pkcs8.as_bytes())
        .expect("server TLS");

    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(cert_der.clone()))
        .expect("add root cert");
    let client_cfg = ClientConfig::builder_with_provider(Arc::new(rustls_pure::provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3")
        .with_root_certificates(roots)
        .with_no_client_auth();

    (server_tls, cert_der, Arc::new(client_cfg))
}

struct HttpResp {
    status: u16,
    body: String,
}

async fn send_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> HttpResp {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let body_bytes = body.unwrap_or("");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in headers {
        req.push_str(k);
        req.push_str(": ");
        req.push_str(v);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    req.push_str(body_bytes);

    stream.write_all(req.as_bytes()).await.expect("write http");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read http");
    parse_http_resp(&raw)
}

async fn send_https(
    addr: SocketAddr,
    client_cfg: Arc<ClientConfig>,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> HttpResp {
    let tcp = TcpStream::connect(addr).await.expect("connect relay");
    let connector = TlsConnector::from(client_cfg);
    let sni = ServerName::try_from("localhost".to_owned()).expect("sni");
    let mut tls = connector.connect(sni, tcp).await.expect("tls connect");

    let body_bytes = body.unwrap_or("");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in headers {
        req.push_str(k);
        req.push_str(": ");
        req.push_str(v);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    req.push_str(body_bytes);

    tls.write_all(req.as_bytes()).await.expect("write https");
    tls.flush().await.expect("flush https");
    let mut raw = Vec::new();
    let _ = tls.read_to_end(&mut raw).await;
    parse_http_resp(&raw)
}

fn parse_http_resp(raw: &[u8]) -> HttpResp {
    let text = String::from_utf8_lossy(raw).into_owned();
    let (head, body) = text
        .split_once("\r\n\r\n")
        .expect("HTTP response header/body split");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("HTTP status code");
    HttpResp {
        status,
        body: body.to_owned(),
    }
}

#[tokio::test]
async fn cloud_tunnel_e2e_pair_preview_print_reconnect_and_assist_isolation() {
    let tmp = tempdir().expect("tempdir");
    let db_path = tmp.path().join("edge.db");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("key");
    let store = EdgeStore::open(&EdgeStoreConfig::new(db_path), key, clock.clone()).expect("store");

    // 1. Start TCP 9100 virtual Zebra printer simulator.
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("CLOUD-DOCK-1")
            .with_tcp_bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .with_snmp_bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)),
    )
    .await
    .expect("spawn virtual printer");
    let printer_addr = printer.tcp_addr();

    // 2. Start zetik-relay with persistent node credential for `warehouse-cloud-1`.
    let (relay_tls, cert_der, https_client_cfg) = make_localhost_tls();
    let relay = RelayServer::new(RelayConfig::default(), relay_tls);
    relay
        .register_node_credential("warehouse-cloud-1", "ztk_node_tunnel_secret_01")
        .expect("register node credential");
    let relay_handle = relay
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("spawn relay");
    let relay_addr = relay_handle.local_addr();

    // 3. Start zetik-edge in outbound Cloud tunnel mode.
    let edge_tls =
        CloudTunnelTlsConfig::from_root_certs_der(&[cert_der.as_slice()]).expect("edge tls");
    let edge_cfg = EdgeServerConfig {
        node_id: Some("warehouse-cloud-1".to_owned()),
        public_edge_url: Some("http://192.168.10.42:4175".to_owned()),
        cloud_tunnel: Some(CloudTunnelConfig {
            host: "127.0.0.1".to_owned(),
            port: relay_addr.port(),
            tls_server_name: "localhost".to_owned(),
            tls_config: edge_tls,
            proxy: None,
            tunnel_token: "ztk_node_tunnel_secret_01".to_owned(),
            public_relay_url: None,
            initial_backoff: Duration::from_millis(30),
            max_backoff: Duration::from_millis(200),
        }),
        ..EdgeServerConfig::default()
    };
    let edge = EdgeServer::new(store, clock, edge_cfg).expect("edge server");
    let mut events_sub = edge.subscribe_events();
    let edge_handle = edge
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn edge");
    let edge_addr = edge_handle.local_addr();

    // Wait for outbound PQC WSS/Yamux tunnel to connect.
    let mut connected = false;
    for _ in 0..80 {
        if edge.cloud_tunnel_status().connected && relay.is_node_connected("warehouse-cloud-1") {
            connected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(connected, "zetik-edge must establish outbound cloud tunnel");
    let status = edge.cloud_tunnel_status();
    assert_eq!(
        status.negotiated_kx.as_deref(),
        Some("X25519MLKEM768"),
        "cloud tunnel must negotiate hybrid PQC X25519MLKEM768"
    );

    // 4. Bootstrap admin locally, create pool + printer + template commit, and mint a Pairing Key.
    let boot = send_http(
        edge_addr,
        "POST",
        "/api/v1/auth/bootstrap",
        &[],
        Some(r#"{"username":"admin","password":"strong-password-123"}"#),
    )
    .await;
    assert_eq!(boot.status, 201, "bootstrap failed: {}", boot.body);

    let key_resp = send_http(
        edge_addr,
        "POST",
        "/api/v1/auth/keys",
        &[("Authorization", "Bearer invalid")],
        Some(r#"{"name":"x","scope":"print"}"#),
    )
    .await;
    assert_eq!(key_resp.status, 401);

    // Login to get admin session cookie or issue admin API key via bootstrap cookie.
    let login_stream = TcpStream::connect(edge_addr).await.expect("connect");
    let mut login_stream = login_stream;
    let login_body = r#"{"username":"admin","password":"strong-password-123"}"#;
    let login_req = format!(
        "POST /api/v1/auth/login HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{login_body}",
        login_body.len()
    );
    login_stream
        .write_all(login_req.as_bytes())
        .await
        .expect("write login");
    let mut raw_login = Vec::new();
    login_stream
        .read_to_end(&mut raw_login)
        .await
        .expect("read login");
    let login_text = String::from_utf8_lossy(&raw_login);
    let session_cookie = login_text
        .lines()
        .find_map(|line| {
            let lower = line.to_ascii_lowercase();
            if lower.starts_with("set-cookie:") {
                line.split_once(':')
                    .map(|(_, v)| v.trim().split(';').next().unwrap_or("").to_owned())
            } else {
                None
            }
        })
        .expect("session cookie");

    // Create pool + virtual printer.
    let pool_resp = send_http(
        edge_addr,
        "POST",
        "/api/v1/pools",
        &[("Cookie", &session_cookie)],
        Some(r#"{"id":"pool-shipping","name":"Shipping Dock"}"#),
    )
    .await;
    assert_eq!(pool_resp.status, 201, "create pool: {}", pool_resp.body);

    let printer_body = format!(
        r#"{{"id":"zebra-dock-1","name":"Zebra Dock 1","host":"{}","port":{},"role":"PRIMARY","dpi":203}}"#,
        printer_addr.ip(),
        printer_addr.port()
    );
    let printer_resp = send_http(
        edge_addr,
        "POST",
        "/api/v1/pools/pool-shipping/printers",
        &[("Cookie", &session_cookie)],
        Some(&printer_body),
    )
    .await;
    assert_eq!(
        printer_resp.status, 201,
        "create printer: {}",
        printer_resp.body
    );

    // Create template + valid LabelDocument v1.0 commit.
    let tpl_resp = send_http(
        edge_addr,
        "POST",
        "/api/v1/templates",
        &[("Cookie", &session_cookie)],
        Some(r#"{"id":"tpl-shipping","slug":"shipping-label","name":"Shipping Label"}"#),
    )
    .await;
    assert_eq!(tpl_resp.status, 201, "create template: {}", tpl_resp.body);

    let commit_body = serde_json::json!({
        "ir_payload": {
            "ir_version": "1.0",
            "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
            "canvas": {
                "width_um": 100_000,
                "height_um": 50_000,
                "corner_radius_um": 0,
                "gap_um": 3_000,
                "media_type": "thermal_transfer",
                "orientation": 0
            },
            "variables": {
                "lot": { "type": "string", "max_length": 32 }
            },
            "layers": [
                {
                    "type": "rich_text",
                    "layer_id": "txt-lot",
                    "x_um": 5_000,
                    "y_um": 5_000,
                    "width_um": 80_000,
                    "height_um": 15_000,
                    "rotation": 0,
                    "text_expr": "lot",
                    "font_family": "sans",
                    "font_size_um": 5_000,
                    "align": "left"
                }
            ]
        }
    })
    .to_string();
    let commit_resp = send_http(
        edge_addr,
        "POST",
        "/api/v1/templates/tpl-shipping/commits",
        &[("Cookie", &session_cookie)],
        Some(&commit_body),
    )
    .await;
    assert_eq!(
        commit_resp.status, 201,
        "create commit: {}",
        commit_resp.body
    );
    let commit_json: serde_json::Value =
        serde_json::from_str(&commit_resp.body).expect("commit json");
    let commit_id = commit_json["id"].as_str().expect("commit id").to_owned();

    // Mint Pairing Key and assert `relay_url` is auto-populated!
    let pair_mint = send_http(
        edge_addr,
        "POST",
        "/api/v1/auth/pairing-keys",
        &[("Cookie", &session_cookie)],
        Some(r#"{"name":"odoo-cloud"}"#),
    )
    .await;
    assert_eq!(
        pair_mint.status, 201,
        "mint pairing key: {}",
        pair_mint.body
    );
    let issued: IssuedPairingKey = serde_json::from_str(&pair_mint.body).expect("IssuedPairingKey");
    let expected_relay_url = format!(
        "https://localhost:{}/nodes/warehouse-cloud-1",
        relay_addr.port()
    );
    assert_eq!(
        issued.relay_url.as_deref(),
        Some(expected_relay_url.as_str()),
        "relay_url must be auto-populated when cloud_tunnel is configured"
    );
    let decoded_payload = decode_pairing_key(&issued.pairing_key).expect("decode pairing key");
    assert_eq!(
        decoded_payload.relay_url.as_deref(),
        Some(expected_relay_url.as_str())
    );

    // 5. Proxy POST /nodes/warehouse-cloud-1/api/v1/auth/pair through zetik-relay!
    let pair_exchange_body = serde_json::json!({
        "pairing_key": issued.pairing_key,
        "connector_name": "odoo-sh-prod"
    })
    .to_string();
    let pair_res = send_https(
        relay_addr,
        https_client_cfg.clone(),
        "POST",
        "/nodes/warehouse-cloud-1/api/v1/auth/pair",
        &[],
        Some(&pair_exchange_body),
    )
    .await;
    assert_eq!(
        pair_res.status, 200,
        "proxied pair failed: {}",
        pair_res.body
    );
    let exchanged: PairExchangeResponse =
        serde_json::from_str(&pair_res.body).expect("PairExchangeResponse");
    assert!(exchanged.api_key.starts_with("ztk_"));
    let auth_header = format!("Bearer {}", exchanged.api_key);

    // 6. Proxy GET /nodes/warehouse-cloud-1/api/v1/pools with Authorization header.
    let pools_res = send_https(
        relay_addr,
        https_client_cfg.clone(),
        "GET",
        "/nodes/warehouse-cloud-1/api/v1/pools",
        &[("Authorization", &auth_header)],
        None,
    )
    .await;
    assert_eq!(
        pools_res.status, 200,
        "proxied pools failed: {}",
        pools_res.body
    );
    assert!(pools_res.body.contains("pool-shipping"));

    // 7. Proxy POST /nodes/warehouse-cloud-1/api/v1/preview.
    let preview_body = serde_json::json!({
        "template_commit_id": commit_id,
        "variables": { "lot": "LOT-2026-CLOUD" },
        "dpi": 203
    })
    .to_string();
    let preview_res = send_https(
        relay_addr,
        https_client_cfg.clone(),
        "POST",
        "/nodes/warehouse-cloud-1/api/v1/preview",
        &[("Authorization", &auth_header)],
        Some(&preview_body),
    )
    .await;
    assert_eq!(
        preview_res.status, 200,
        "proxied preview failed: {}",
        preview_res.body
    );
    let preview: PreviewResponse =
        serde_json::from_str(&preview_res.body).expect("PreviewResponse");
    assert_ne!(preview.png_base64, "");

    // 8. Proxy POST /nodes/warehouse-cloud-1/api/v1/print with Authorization + Idempotency-Key.
    let print_body = serde_json::json!({
        "pool_id": "pool-shipping",
        "template_commit_id": commit_id,
        "format": "ZPL2",
        "variables": { "lot": "LOT-2026-CLOUD" }
    })
    .to_string();
    let print_res = send_https(
        relay_addr,
        https_client_cfg.clone(),
        "POST",
        "/nodes/warehouse-cloud-1/api/v1/print",
        &[
            ("Authorization", &auth_header),
            ("Idempotency-Key", "odoo-cloud-print-001"),
        ],
        Some(&print_body),
    )
    .await;
    assert!(
        matches!(print_res.status, 200 | 201),
        "proxied print failed ({}): {}",
        print_res.status,
        print_res.body
    );
    let first_job: PrintJobResponse =
        serde_json::from_str(&print_res.body).expect("PrintJobResponse");
    let received_payloads = printer.printed_labels().await;
    assert_eq!(
        received_payloads.len(),
        1,
        "TCP 9100 simulator must receive exactly one ZPL payload"
    );
    let zpl = String::from_utf8_lossy(&received_payloads[0]);
    assert!(
        zpl.contains("^XA") && zpl.contains("^XZ"),
        "expected valid ZPL2 frame on TCP 9100 simulator, got: {zpl}"
    );

    // Replay same Idempotency-Key through relay -> must deduplicate!
    let replay_res = send_https(
        relay_addr,
        https_client_cfg.clone(),
        "POST",
        "/nodes/warehouse-cloud-1/api/v1/print",
        &[
            ("Authorization", &auth_header),
            ("Idempotency-Key", "odoo-cloud-print-001"),
        ],
        Some(&print_body),
    )
    .await;
    assert_eq!(replay_res.status, 200);
    let replayed: PrintJobResponse =
        serde_json::from_str(&replay_res.body).expect("PrintJobResponse replay");
    assert_eq!(replayed.job_id, first_job.job_id);
    assert_eq!(
        printer.printed_labels().await.len(),
        1,
        "idempotent replay through relay must not re-spool to TCP 9100"
    );

    // 9. Verify zetik-assist status remains completely inactive and zero assist events fired.
    let assist_res = send_http(
        edge_addr,
        "GET",
        "/api/v1/assist/status",
        &[("Cookie", &session_cookie)],
        None,
    )
    .await;
    assert_eq!(assist_res.status, 200);
    let assist_status: AssistStatusResponse =
        serde_json::from_str(&assist_res.body).expect("AssistStatusResponse");
    assert!(
        !assist_status.active,
        "ERP cloud tunnel must never activate zetik-assist banner or session"
    );
    while let Some(ev) = events_sub.try_recv() {
        let ev_json = serde_json::to_string(&ev).expect("serialize event");
        assert!(
            !ev_json.contains("assist"),
            "ERP cloud tunnel must never emit assist SSE events: {ev_json}"
        );
    }

    // 10. Simulate network drop and verify automatic exponential-backoff reconnect!
    let prior_connects = edge.cloud_tunnel_status().connect_count;
    relay.disconnect_node_tunnel("warehouse-cloud-1");

    let mut reconnected = false;
    for _ in 0..80 {
        let st = edge.cloud_tunnel_status();
        if st.connected
            && st.connect_count > prior_connects
            && relay.is_node_connected("warehouse-cloud-1")
        {
            reconnected = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        reconnected,
        "zetik-edge must automatically reconnect after a simulated network drop"
    );

    // Verify proxied traffic works again after reconnect!
    let pools_after = send_https(
        relay_addr,
        https_client_cfg.clone(),
        "GET",
        "/nodes/warehouse-cloud-1/api/v1/pools",
        &[("Authorization", &auth_header)],
        None,
    )
    .await;
    assert_eq!(
        pools_after.status, 200,
        "proxied request after reconnect must succeed: {}",
        pools_after.body
    );

    // 11. Shutdown edge and verify relay returns clean 502 Bad Gateway.
    edge_handle.shutdown().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let after_shutdown = send_https(
        relay_addr,
        https_client_cfg,
        "GET",
        "/nodes/warehouse-cloud-1/api/v1/pools",
        &[("Authorization", &auth_header)],
        None,
    )
    .await;
    assert_eq!(
        after_shutdown.status, 502,
        "disconnected edge after shutdown must return 502: {}",
        after_shutdown.body
    );

    relay_handle.shutdown().await;
    printer.shutdown().await;
}
