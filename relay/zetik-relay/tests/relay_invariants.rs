//! Integration tests for the stateless blind `zetik-relay` server.

// Rust guideline compliant 2026-12-08

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use futures_util::{SinkExt as _, StreamExt as _};
use rcgen::{CertificateParams, SigningKey};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::Message;
use zetik_crypto::Ed25519TlsKey;
use zetik_relay::{
    DEFAULT_MAX_SESSION_DURATION_MS, EXTEND_TOKEN_HEADER, ManualRelayClock, PAIRING_TTL_MS,
    RelayConfig, RelayError, RelayRegistry, RelayServer, RelayTlsConfig, RendezvousCode,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn relay_public_types_are_send_and_sync() {
    assert_send_sync::<RendezvousCode>();
    assert_send_sync::<RelayRegistry>();
    assert_send_sync::<RelayServer>();
    assert_send_sync::<RelayConfig>();
    assert_send_sync::<RelayTlsConfig>();
    assert_send_sync::<RelayError>();
    assert_send_sync::<zetik_relay::HostRegistration>();
    assert_send_sync::<zetik_relay::ManualRelayClock>();
    assert_send_sync::<zetik_relay::PairedSessionTicket>();
    assert_send_sync::<zetik_relay::RelayServerHandle>();
    assert_send_sync::<zetik_relay::SystemRelayClock>();
}

#[test]
fn host_registration_debug_redacts_extend_token() {
    let clock = Arc::new(ManualRelayClock::new(1_000));
    let registry = RelayRegistry::new(clock, RelayConfig::default());
    let code = RendezvousCode::parse("ZTK-314-159").expect("valid code");
    let reg = registry.register_host(code).expect("register host");

    let debug_out = format!("{reg:?}");
    assert!(debug_out.contains("HostRegistration"));
    assert!(debug_out.contains("[REDACTED]"));
    assert!(
        !debug_out.contains(&reg.extend_token),
        "HostRegistration Debug output must never leak extend_token"
    );
}

#[test]
fn rendezvous_code_format_and_validation() {
    let generated = RendezvousCode::generate().expect("code generation must succeed");
    let text = generated.as_str();
    assert_eq!(text.len(), 11);
    assert!(text.starts_with("ZTK-"));
    assert_eq!(text.as_bytes()[7], b'-');
    assert_eq!(
        RendezvousCode::parse(text).expect("generated code must parse"),
        generated
    );

    assert!(RendezvousCode::parse("ZTK-482-910").is_ok());
    assert!(RendezvousCode::parse("ZTK-48A-910").is_err());
    assert!(RendezvousCode::parse("ABC-482-910").is_err());
    assert!(RendezvousCode::parse("ZTK-482910").is_err());
}

#[test]
fn pairing_ttl_and_single_use_enforced() {
    let clock = Arc::new(ManualRelayClock::new(1_000_000));
    let registry = RelayRegistry::new(clock.clone(), RelayConfig::default());

    let code = RendezvousCode::parse("ZTK-482-910").expect("valid code");
    let _host = registry.register_host(code.clone()).expect("register host");

    // Advance past 10-minute pairing TTL.
    clock.advance_ms(PAIRING_TTL_MS + 1);
    let expired = registry.try_join(&code, IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)));
    assert_eq!(expired.expect_err("expired code"), RelayError::CodeExpired);

    // Register a fresh code and pair within TTL; second join must fail as already used.
    let code2 = RendezvousCode::parse("ZTK-123-456").expect("valid code");
    let _host2 = registry
        .register_host(code2.clone())
        .expect("register host 2");
    let _paired = registry
        .try_join(&code2, IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2)))
        .expect("first join must succeed");
    let second = registry.try_join(&code2, IpAddr::V4(Ipv4Addr::new(10, 0, 0, 3)));
    assert_eq!(
        second.expect_err("single-use code"),
        RelayError::CodeAlreadyUsed
    );
}

#[test]
fn rate_limit_per_ip_and_five_failure_revocation() {
    let clock = Arc::new(ManualRelayClock::new(5_000_000));
    let registry = RelayRegistry::new(clock.clone(), RelayConfig::default());

    let active_code = RendezvousCode::parse("ZTK-999-001").expect("valid code");
    let wrong_code = RendezvousCode::parse("ZTK-000-000").expect("valid code");
    let _host = registry
        .register_host(active_code.clone())
        .expect("register host");

    // 3 attempts from same IP within 1 minute are allowed to be evaluated; 4th is rate-limited.
    let attacker_ip = IpAddr::V4(Ipv4Addr::new(203, 0, 113, 10));
    for _ in 0..3 {
        let err = registry
            .try_join(&wrong_code, attacker_ip)
            .expect_err("wrong code fails");
        assert_eq!(err, RelayError::CodeNotFound);
    }
    assert_eq!(
        registry
            .try_join(&active_code, attacker_ip)
            .expect_err("4th attempt in 1 min must be rate-limited"),
        RelayError::RateLimited
    );

    // 2 more failed attempts from distinct IPs bring total failures to 5 -> automatic revocation.
    assert_eq!(
        registry
            .try_join(&wrong_code, IpAddr::V4(Ipv4Addr::new(203, 0, 113, 11)))
            .expect_err("4th failure"),
        RelayError::CodeNotFound
    );
    assert_eq!(
        registry
            .try_join(&wrong_code, IpAddr::V4(Ipv4Addr::new(203, 0, 113, 12)))
            .expect_err("5th failure"),
        RelayError::CodeNotFound
    );

    // Now even a clean IP with the exact active code must be rejected as CodeRevoked.
    assert_eq!(
        registry
            .try_join(&active_code, IpAddr::V4(Ipv4Addr::new(198, 51, 100, 5)))
            .expect_err("code must be revoked after 5 failures"),
        RelayError::CodeRevoked
    );

    // After 60 seconds, the rate-limited IP can make attempts again.
    clock.advance_ms(60_001);
    let fresh_code = RendezvousCode::parse("ZTK-777-888").expect("valid code");
    let _fresh_host = registry
        .register_host(fresh_code.clone())
        .expect("register fresh");
    assert!(registry.try_join(&fresh_code, attacker_ip).is_ok());
}

#[test]
fn session_duration_and_admin_extension() {
    let clock = Arc::new(ManualRelayClock::new(10_000));
    let registry = RelayRegistry::new(clock.clone(), RelayConfig::default());

    let code = RendezvousCode::parse("ZTK-222-333").expect("valid code");
    let host_reg = registry.register_host(code.clone()).expect("register host");
    let paired = registry
        .try_join(&code, IpAddr::V4(Ipv4Addr::new(10, 1, 1, 1)))
        .expect("join");

    assert_eq!(
        paired.expires_at_ms,
        10_000 + DEFAULT_MAX_SESSION_DURATION_MS
    );

    // Wrong extend token is rejected.
    assert_eq!(
        registry
            .extend_session(&code, "wrong-token", 3_600_000)
            .expect_err("wrong token must fail"),
        RelayError::UnauthorizedExtension
    );

    // Valid extend token extends session deadline.
    let new_expiry = registry
        .extend_session(&code, &host_reg.extend_token, 3_600_000)
        .expect("valid extend must succeed");
    assert_eq!(
        new_expiry,
        10_000 + DEFAULT_MAX_SESSION_DURATION_MS + 3_600_000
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

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end TLS 1.3 PQC WebSocket and HTTPS extend roundtrip"
)]
async fn tls13_pqc_blind_websocket_bridge_roundtrip() {
    let signer = TestEd25519Signer::generate().expect("ed25519 keygen");
    let mut params = CertificateParams::new(vec!["localhost".to_owned()]).expect("cert params");
    params.serial_number = Some(rcgen::SerialNumber::from(1_u64));
    let cert = params.self_signed(&signer).expect("self-signed cert");
    let cert_bytes = cert.der().to_vec();
    let cert_der = CertificateDer::from(cert_bytes.clone());
    let pkcs8 = signer.key.to_pkcs8_der();

    let tls_server_cfg =
        RelayTlsConfig::from_der(&[cert_bytes], pkcs8.as_bytes()).expect("server tls cfg");
    let relay = RelayServer::new(RelayConfig::default(), tls_server_cfg);
    let handle = relay
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("spawn relay");
    let addr = handle.local_addr();

    let mut roots = RootCertStore::empty();
    roots.add(cert_der).expect("add root cert");
    let client_cfg = Arc::new(
        ClientConfig::builder_with_provider(Arc::new(rustls_pure::provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("tls 1.3")
            .with_root_certificates(roots)
            .with_no_client_auth(),
    );

    let code = RendezvousCode::generate().expect("generate code");
    let host_connector = TlsConnector::from(client_cfg.clone());
    let host_tcp = TcpStream::connect(addr).await.expect("host tcp connect");
    let host_tls = host_connector
        .connect(ServerName::try_from("localhost").expect("sni"), host_tcp)
        .await
        .expect("host tls handshake");
    assert_eq!(
        host_tls
            .get_ref()
            .1
            .negotiated_key_exchange_group()
            .map(rustls::crypto::SupportedKxGroup::name),
        Some(rustls::NamedGroup::X25519MLKEM768)
    );

    let host_url = format!("wss://localhost:{}/v1/relay/host/{}", addr.port(), code);
    let (mut host_ws, host_resp) = tokio_tungstenite::client_async(&host_url, host_tls)
        .await
        .expect("host ws upgrade");
    let extend_token = host_resp
        .headers()
        .get(EXTEND_TOKEN_HEADER)
        .expect("extend token header")
        .to_str()
        .expect("ascii token")
        .to_owned();

    let support_connector = TlsConnector::from(client_cfg.clone());
    let support_tcp = TcpStream::connect(addr).await.expect("support tcp connect");
    let support_tls = support_connector
        .connect(ServerName::try_from("localhost").expect("sni"), support_tcp)
        .await
        .expect("support tls handshake");
    let support_url = format!("wss://localhost:{}/v1/relay/join/{}", addr.port(), code);
    let (mut support_ws, _support_resp) =
        tokio_tungstenite::client_async(&support_url, support_tls)
            .await
            .expect("support ws upgrade");

    // Verify POST /v1/relay/extend/{code} rejects invalid token and accepts valid token.
    let send_extend = |token: String| {
        let client_cfg = client_cfg.clone();
        let code_str = code.as_str().to_owned();
        async move {
            let tcp = TcpStream::connect(addr).await.expect("extend tcp");
            let mut tls = TlsConnector::from(client_cfg)
                .connect(ServerName::try_from("localhost").expect("sni"), tcp)
                .await
                .expect("extend tls");
            let body = r#"{"extra_ms":1800000}"#;
            let req = format!(
                "POST /v1/relay/extend/{code_str} HTTP/1.1\r\nHost: localhost\r\n{EXTEND_TOKEN_HEADER}: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            tls.write_all(req.as_bytes()).await.expect("write extend");
            tls.flush().await.expect("flush extend");
            let mut resp = String::new();
            tls.read_to_string(&mut resp).await.expect("read extend");
            resp
        }
    };

    let bad_resp = send_extend("wrong-token".to_owned()).await;
    assert!(bad_resp.starts_with("HTTP/1.1 403"), "got: {bad_resp}");

    let ok_resp = send_extend(extend_token).await;
    assert!(ok_resp.starts_with("HTTP/1.1 200"), "got: {ok_resp}");
    assert!(ok_resp.contains("expires_at_ms"), "got: {ok_resp}");

    // Pump opaque binary bytes in both directions without modification.
    let opaque_a = vec![0xDE, 0xAD, 0xBE, 0xEF, 0x42, 0x99];
    host_ws
        .send(Message::Binary(opaque_a.clone().into()))
        .await
        .expect("host send");
    let got_a = support_ws
        .next()
        .await
        .expect("support recv")
        .expect("ws ok");
    assert_eq!(got_a, Message::Binary(opaque_a.into()));

    let opaque_b = vec![0xCA, 0xFE, 0xBA, 0xBE, 0x01];
    support_ws
        .send(Message::Binary(opaque_b.clone().into()))
        .await
        .expect("support send");
    let got_b = host_ws.next().await.expect("host recv").expect("ws ok");
    assert_eq!(got_b, Message::Binary(opaque_b.into()));

    handle.shutdown().await;
}

#[test]
fn zetik_relay_binary_help_smoke_test() {
    let bin = env!("CARGO_BIN_EXE_zetik-relay");
    let output = std::process::Command::new(bin)
        .arg("--help")
        .output()
        .expect("run zetik-relay --help");
    assert!(
        output.status.success(),
        "zetik-relay --help failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("--bind"));
    assert!(stdout.contains("--cert-der"));
    assert!(stdout.contains("--key-der"));
    assert!(stdout.contains("--self-signed-dev"));
}
