//! Loopback integration tests for `zetik-assist` PQC WSS/Yamux tunnel, HTTP CONNECT proxy,
//! Level 1/2 RPC isolation, single-IP printer port-forward, and Kill Switch.

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rcgen::{CertificateParams, SigningKey};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpListener;
use zetik_assist::{
    AssistError, AssistLevel, AssistRpcHandler, AssistRpcRequest, AssistRpcResponse,
    AssistSessionSummary, AssistTlsConfig, EdgeAssistConfig, EdgeAssistSessionHandle,
    EncryptedPortForwardStream, HttpProxyConfig, RelayEndpoint, SupportAssistClient,
    TerminationReason, start_edge_assist_session,
};
use zetik_crypto::{CompositeSigningKey, Ed25519TlsKey, SuiteId};
use zetik_relay::{RelayConfig, RelayServer, RelayTlsConfig, RendezvousCode};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn assist_public_types_are_send_and_sync() {
    assert_send_sync::<AssistError>();
    assert_send_sync::<AssistLevel>();
    assert_send_sync::<AssistRpcRequest>();
    assert_send_sync::<AssistRpcResponse>();
    assert_send_sync::<AssistSessionSummary>();
    assert_send_sync::<AssistTlsConfig>();
    assert_send_sync::<EdgeAssistConfig>();
    assert_send_sync::<EdgeAssistSessionHandle>();
    assert_send_sync::<EncryptedPortForwardStream>();
    assert_send_sync::<HttpProxyConfig>();
    assert_send_sync::<RelayEndpoint>();
    assert_send_sync::<SupportAssistClient>();
    assert_send_sync::<TerminationReason>();
}

#[test]
fn http_proxy_config_debug_redacts_basic_auth_header() {
    let proxy = HttpProxyConfig {
        addr: SocketAddr::from(([127, 0, 0, 1], 8080)),
        basic_auth_header: Some("Basic c2VjcmV0OnBhc3M=".to_owned()),
    };
    let debug_out = format!("{proxy:?}");
    assert!(debug_out.contains("HttpProxyConfig"));
    assert!(debug_out.contains("[REDACTED]"));
    assert!(
        !debug_out.contains("c2VjcmV0OnBhc3M="),
        "HttpProxyConfig Debug must never leak basic_auth_header"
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

struct MockRpcHandler;

impl AssistRpcHandler for MockRpcHandler {
    fn get_logs(
        &self,
        limit: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<String>, AssistError>> + Send + '_>> {
        Box::pin(async move { Ok(vec![format!("log-entry-limit-{limit}")]) })
    }

    fn get_recent_jobs(
        &self,
        limit: usize,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<serde_json::Value>, AssistError>> + Send + '_>>
    {
        Box::pin(async move {
            Ok(vec![
                serde_json::json!({ "job_id": "job-1", "limit": limit }),
            ])
        })
    }

    fn query_printer_status(
        &self,
        printer_id: String,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, AssistError>> + Send + '_>> {
        Box::pin(
            async move { Ok(serde_json::json!({ "printer_id": printer_id, "healthy": true })) },
        )
    }

    fn render_preview(
        &self,
        template_id: String,
        _variables: BTreeMap<String, String>,
    ) -> Pin<Box<dyn Future<Output = Result<(String, u32, u32), AssistError>> + Send + '_>> {
        Box::pin(async move { Ok((format!("preview:{template_id}"), 400, 200)) })
    }

    fn replay_on_simulator(
        &self,
        payload_zpl: String,
        label_count: usize,
    ) -> Pin<Box<dyn Future<Output = Result<(bool, String), AssistError>> + Send + '_>> {
        Box::pin(async move {
            Ok((
                true,
                format!("replayed {} bytes x {label_count}", payload_zpl.len()),
            ))
        })
    }
}

/// Minimal HTTP `CONNECT` proxy on loopback for testing corporate proxy traversal.
async fn spawn_http_connect_proxy() -> Result<(SocketAddr, Arc<AtomicUsize>), std::io::Error> {
    let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
    let addr = listener.local_addr()?;
    let connects = Arc::new(AtomicUsize::new(0));
    let connects_clone = connects.clone();

    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let counter = connects_clone.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(socket);
                let mut first_line = String::new();
                if reader.read_line(&mut first_line).await.is_err() {
                    return;
                }
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or_default();
                let target = parts.next().unwrap_or_default().to_owned();
                if method != "CONNECT" || target.is_empty() {
                    return;
                }
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                }
                let mut client_stream = reader.into_inner();
                let Ok(mut upstream) = tokio::net::TcpStream::connect(&target).await else {
                    let _ = client_stream
                        .write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n")
                        .await;
                    return;
                };
                counter.fetch_add(1, Ordering::SeqCst);
                if client_stream
                    .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                    .await
                    .is_err()
                {
                    return;
                }
                let _ = tokio::io::copy_bidirectional(&mut client_stream, &mut upstream).await;
            });
        }
    });

    Ok((addr, connects))
}

async fn spawn_test_relay()
-> Result<(zetik_relay::RelayServerHandle, AssistTlsConfig), Box<dyn std::error::Error>> {
    let signer = TestEd25519Signer::generate()?;
    let mut params = CertificateParams::new(vec!["localhost".to_owned()])?;
    params.serial_number = Some(rcgen::SerialNumber::from(42_u64));
    let cert = params.self_signed(&signer)?;
    let cert_bytes = cert.der().to_vec();
    let pkcs8 = signer.key.to_pkcs8_der();
    let server_tls = RelayTlsConfig::from_der(std::slice::from_ref(&cert_bytes), pkcs8.as_bytes())?;
    let relay = RelayServer::new(RelayConfig::default(), server_tls);
    let handle = relay.spawn(SocketAddr::from(([127, 0, 0, 1], 0))).await?;

    let client_tls = AssistTlsConfig::from_root_certs_der(&[cert_bytes.as_slice()])?;
    Ok((handle, client_tls))
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end Level 1 proxy + RPC + Kill Switch test"
)]
async fn level1_through_http_connect_proxy_and_kill_switch() {
    let (relay_handle, client_tls) = spawn_test_relay().await.expect("spawn relay");
    let relay_addr = relay_handle.local_addr();
    let (proxy_addr, proxy_connects) = spawn_http_connect_proxy().await.expect("spawn proxy");

    let edge_sk = Arc::new(CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge"));
    let support_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("support");
    let code = RendezvousCode::generate().expect("code");

    let edge_endpoint = RelayEndpoint {
        host: "127.0.0.1".to_owned(),
        port: relay_addr.port(),
        tls_server_name: "localhost".to_owned(),
        tls_config: client_tls.clone(),
        proxy: Some(HttpProxyConfig {
            addr: proxy_addr,
            basic_auth_header: None,
        }),
    };

    let edge_handle = start_edge_assist_session(
        EdgeAssistConfig {
            session_id: "sess-level1".to_owned(),
            code: code.to_string(),
            level: AssistLevel::Level1,
            relay: edge_endpoint,
            edge_signing_key: edge_sk.clone(),
            authorized_support_keys: vec![support_sk.verifying_key()],
        },
        Arc::new(MockRpcHandler),
    )
    .await
    .expect("start edge session");

    assert_eq!(edge_handle.negotiated_kx(), Some("X25519MLKEM768"));
    let extend_token = edge_handle
        .extend_token()
        .expect("relay must issue extend token")
        .to_owned();
    let handle_debug = format!("{edge_handle:?}");
    assert!(handle_debug.contains("[REDACTED]"));
    assert!(
        !handle_debug.contains(&extend_token),
        "EdgeAssistSessionHandle Debug must redact extend_token"
    );
    assert_eq!(proxy_connects.load(Ordering::SeqCst), 1);

    let support_endpoint = RelayEndpoint {
        host: "127.0.0.1".to_owned(),
        port: relay_addr.port(),
        tls_server_name: "localhost".to_owned(),
        tls_config: client_tls,
        proxy: None,
    };

    let mut support = SupportAssistClient::connect(
        &support_endpoint,
        code.as_str(),
        &support_sk,
        Some(&edge_sk.verifying_key()),
    )
    .await
    .expect("support connect");

    // Propagate session extension over HTTPS POST /v1/relay/extend/{code} through the proxy.
    let new_expiry = edge_handle
        .extend(1_800_000)
        .await
        .expect("relay extend must succeed for active paired session");
    assert!(new_expiry > 0);
    assert_eq!(proxy_connects.load(Ordering::SeqCst), 2);

    // Level 1 allowed operations succeed.
    let logs = support
        .call_rpc(AssistRpcRequest::GetLogs { limit: 5 })
        .await
        .expect("get_logs");
    assert_eq!(
        logs,
        AssistRpcResponse::Logs {
            entries: vec!["log-entry-limit-5".to_owned()]
        }
    );

    let jobs = support
        .call_rpc(AssistRpcRequest::GetRecentJobs { limit: 2 })
        .await
        .expect("get_recent_jobs");
    assert!(matches!(jobs, AssistRpcResponse::RecentJobs { .. }));

    let status = support
        .call_rpc(AssistRpcRequest::QueryPrinterStatus {
            printer_id: "prn-01".to_owned(),
        })
        .await
        .expect("query_printer_status");
    assert!(matches!(status, AssistRpcResponse::PrinterStatus { .. }));

    let preview = support
        .call_rpc(AssistRpcRequest::RenderPreview {
            template_id: "tpl-01".to_owned(),
            variables: BTreeMap::new(),
        })
        .await
        .expect("render_preview");
    assert!(matches!(preview, AssistRpcResponse::Preview { .. }));

    // Level 2 operations MUST be rejected under Level 1.
    let replay_resp = support
        .call_rpc(AssistRpcRequest::ReplayOnSimulator {
            payload_zpl: "^XA^XZ".to_owned(),
            label_count: 1,
        })
        .await
        .expect("rpc returns typed error response");
    assert!(matches!(
        replay_resp,
        AssistRpcResponse::Error { ref code, .. } if code == "forbidden"
    ));

    let pf_err = support
        .open_port_forward(IpAddr::V4(Ipv4Addr::LOCALHOST), 9100)
        .await
        .expect_err("Level 1 must reject port-forward");
    assert!(matches!(pf_err, AssistError::Forbidden(_)));

    // Trigger Kill Switch -> immediately severs tunnel and returns audit summary.
    let summary = edge_handle.kill(TerminationReason::KillSwitch).await;
    assert_eq!(summary.termination_reason, TerminationReason::KillSwitch);
    assert!(summary.resources_read.iter().any(|r| r == "rpc:get_logs"));
    assert!(
        summary
            .resources_read
            .iter()
            .any(|r| r == "rpc:query_printer_status:prn-01")
    );

    // Subsequent RPC from support must fail now that the tunnel is severed.
    assert!(
        support
            .call_rpc(AssistRpcRequest::GetLogs { limit: 1 })
            .await
            .is_err()
    );

    relay_handle.shutdown().await;
}

#[tokio::test]
async fn level2_allows_simulator_and_single_ip_printer_port_forward_only() {
    let (relay_handle, client_tls) = spawn_test_relay().await.expect("spawn relay");
    let relay_addr = relay_handle.local_addr();

    // Mock TCP printer listener on loopback.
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
                let mut reply = b"PRINTER-ACK:".to_vec();
                reply.extend_from_slice(&buf[..n]);
                let _ = sock.write_all(&reply).await;
            }
        }
    });

    let edge_sk = Arc::new(CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge"));
    let support_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("support");
    let code = RendezvousCode::generate().expect("code");

    let endpoint = RelayEndpoint {
        host: "127.0.0.1".to_owned(),
        port: relay_addr.port(),
        tls_server_name: "localhost".to_owned(),
        tls_config: client_tls,
        proxy: None,
    };

    let edge_handle = start_edge_assist_session(
        EdgeAssistConfig {
            session_id: "sess-level2".to_owned(),
            code: code.to_string(),
            level: AssistLevel::Level2 {
                allowed_printer_ip: printer_addr.ip(),
                allowed_printer_port: printer_addr.port(),
            },
            relay: endpoint.clone(),
            edge_signing_key: edge_sk.clone(),
            authorized_support_keys: vec![support_sk.verifying_key()],
        },
        Arc::new(MockRpcHandler),
    )
    .await
    .expect("start level2 edge");

    let mut support = SupportAssistClient::connect(
        &endpoint,
        code.as_str(),
        &support_sk,
        Some(&edge_sk.verifying_key()),
    )
    .await
    .expect("support connect");

    // Simulator replay allowed under Level 2.
    let replay = support
        .call_rpc(AssistRpcRequest::ReplayOnSimulator {
            payload_zpl: "^XA^FDTEST^FS^XZ".to_owned(),
            label_count: 3,
        })
        .await
        .expect("replay");
    assert!(matches!(
        replay,
        AssistRpcResponse::SimulatorReplay { accepted: true, .. }
    ));

    // Port-forward to a different IP MUST be rejected.
    let wrong_ip = support
        .open_port_forward(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)), printer_addr.port())
        .await
        .expect_err("wrong IP rejected");
    assert!(matches!(wrong_ip, AssistError::Forbidden(_)));

    // Port-forward to a different port on the same IP MUST be rejected.
    let wrong_port = support
        .open_port_forward(printer_addr.ip(), printer_addr.port().wrapping_add(1))
        .await
        .expect_err("wrong port rejected");
    assert!(matches!(wrong_port, AssistError::Forbidden(_)));

    // Port-forward to the exact registered printer IP + port succeeds and tunnels ZPL bytes.
    let mut pf = support
        .open_port_forward(printer_addr.ip(), printer_addr.port())
        .await
        .expect("allowed printer port-forward succeeds");
    pf.send(b"^XA^FDZETIK^FS^XZ").await.expect("send zpl");
    let ack = pf.recv().await.expect("recv printer ack");
    assert_eq!(ack, b"PRINTER-ACK:^XA^FDZETIK^FS^XZ");

    let summary = edge_handle.kill(TerminationReason::KillSwitch).await;
    assert!(
        summary
            .resources_read
            .iter()
            .any(|r| r.starts_with("port_forward:127.0.0.1:"))
    );

    relay_handle.shutdown().await;
}

#[tokio::test]
async fn unauthorized_support_key_rejected_by_inner_pqc_handshake() {
    let (relay_handle, client_tls) = spawn_test_relay().await.expect("spawn relay");
    let relay_addr = relay_handle.local_addr();

    let edge_sk = Arc::new(CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge"));
    let allowed_support_sk =
        CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("allowed");
    let rogue_support_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("rogue");
    let code = RendezvousCode::generate().expect("code");

    let endpoint = RelayEndpoint {
        host: "127.0.0.1".to_owned(),
        port: relay_addr.port(),
        tls_server_name: "localhost".to_owned(),
        tls_config: client_tls,
        proxy: None,
    };

    let edge_handle = start_edge_assist_session(
        EdgeAssistConfig {
            session_id: "sess-rogue".to_owned(),
            code: code.to_string(),
            level: AssistLevel::Level1,
            relay: endpoint.clone(),
            edge_signing_key: edge_sk.clone(),
            authorized_support_keys: vec![allowed_support_sk.verifying_key()],
        },
        Arc::new(MockRpcHandler),
    )
    .await
    .expect("start edge");

    let rogue_res = SupportAssistClient::connect(
        &endpoint,
        code.as_str(),
        &rogue_support_sk,
        Some(&edge_sk.verifying_key()),
    )
    .await;
    // Either connect fails during handshake confirmation or first RPC fails because edge closed.
    if let Ok(mut rogue_client) = rogue_res {
        assert!(
            rogue_client
                .call_rpc(AssistRpcRequest::GetLogs { limit: 1 })
                .await
                .is_err()
        );
    }

    let summary = edge_handle.wait_for_exit().await;
    assert_eq!(summary.termination_reason, TerminationReason::AuthFailed);

    relay_handle.shutdown().await;
}
