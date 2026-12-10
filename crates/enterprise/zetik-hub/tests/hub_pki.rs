//! Integration tests for `zetik-hub` internal PKI, Enrollment Tokens, mTLS 1.3 renewal,
//! revocation denylist, and BYO-CA through public HTTP and `rustls-pure` mTLS seams.

#![expect(
    clippy::expect_used,
    reason = "integration tests assert PKI setup and HTTP/mTLS contract invariants with expect"
)]

use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyUsagePurpose, PublicKeyData, SerialNumber, SigningKey,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_postgres::NoTls;
use zetik_crypto::{Ed25519TlsKey, SymmetricKey};
use zetik_hub::{
    CaSigner, EncryptedEd25519CaSigner, HubConfig, HubMtlsClientConfig, HubMtlsServer, HubServer,
    HubServerHandle, HubStore, MAX_CA_PEM_BYTES, PgTlsMode,
};

const DEFAULT_PG17_URL: &str = "postgres://zetik:zetik@127.0.0.1:55432/zetik";

struct EphemeralDb {
    admin_url: String,
    db_name: String,
    db_url: String,
}

impl EphemeralDb {
    async fn create() -> Self {
        let admin_url =
            env::var("ZETIK_HUB_TEST_DATABASE_URL").unwrap_or_else(|_| DEFAULT_PG17_URL.to_owned());
        let mut rand_bytes = [0_u8; 8];
        getrandom::fill(&mut rand_bytes).expect("OS CSPRNG should succeed");
        let mut suffix = String::with_capacity(16);
        for byte in rand_bytes {
            let _ = write!(&mut suffix, "{byte:02x}");
        }
        let db_name = format!("zetik_hub_pki_test_{suffix}");

        let (client, conn) = tokio_postgres::connect(&admin_url, NoTls)
            .await
            .expect("connect to local PostgreSQL 17 admin database");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        client
            .batch_execute(&format!("CREATE DATABASE {db_name};"))
            .await
            .expect("create ephemeral test database");

        let db_url = replace_url_database(&admin_url, &db_name);
        Self {
            admin_url,
            db_name,
            db_url,
        }
    }

    async fn drop_db(self) {
        if let Ok((client, conn)) = tokio_postgres::connect(&self.admin_url, NoTls).await {
            tokio::spawn(async move {
                let _ = conn.await;
            });
            let _ = client
                .batch_execute(&format!(
                    "DROP DATABASE IF EXISTS {} WITH (FORCE);",
                    self.db_name
                ))
                .await;
        }
    }
}

fn replace_url_database(base_url: &str, db_name: &str) -> String {
    let (without_query, query) = match base_url.split_once('?') {
        Some((left, right)) => (left, Some(right)),
        None => (base_url, None),
    };
    let prefix = match without_query.rfind('/') {
        Some(idx) => &without_query[..=idx],
        None => without_query,
    };
    match query {
        Some(q) => format!("{prefix}{db_name}?{q}"),
        None => format!("{prefix}{db_name}"),
    }
}

struct TestHub {
    db: EphemeralDb,
    store: HubStore,
    handle: HubServerHandle,
    ca_master_key: [u8; 32],
}

impl TestHub {
    async fn start() -> Self {
        let db = EphemeralDb::create().await;
        let ca_master_key = [0x3C_u8; 32];
        let mut cfg = HubConfig::new(&db.db_url);
        cfg.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        cfg.pg_tls_mode = PgTlsMode::Prefer;
        cfg.ca_master_key = Some(ca_master_key);
        let store = HubStore::connect(&cfg)
            .await
            .expect("HubStore should connect and apply embedded PG17 migrations");
        let handle = HubServer::bind(&cfg, store.clone())
            .await
            .expect("HubServer should bind ephemeral loopback port");
        Self {
            db,
            store,
            handle,
            ca_master_key,
        }
    }

    fn addr(&self) -> SocketAddr {
        self.handle.local_addr()
    }

    async fn shutdown(self) {
        self.handle.shutdown().await;
        self.db.drop_db().await;
    }
}

async fn http_json(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (u16, Value) {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to test HubServer");
    let payload = body.map(Value::to_string).unwrap_or_default();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n",
        payload.len()
    );
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    if let Some(tok) = bearer {
        let _ = write!(&mut req, "Authorization: Bearer {tok}\r\n");
    }
    req.push_str("\r\n");
    req.push_str(&payload);

    stream
        .write_all(req.as_bytes())
        .await
        .expect("write HTTP request");

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .expect("read HTTP response");
    let text = String::from_utf8(raw).expect("valid UTF-8 HTTP response");
    let (head, resp_body) = text
        .split_once("\r\n\r\n")
        .expect("HTTP response should contain header/body separator");
    let status_line = head.lines().next().expect("HTTP status line");
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("HTTP status code token")
        .parse()
        .expect("numeric HTTP status code");
    let parsed = if resp_body.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(resp_body).unwrap_or(Value::String(resp_body.to_owned()))
    };
    (status_code, parsed)
}

async fn bootstrap_and_login(addr: SocketAddr) -> String {
    let (bs, _) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/bootstrap",
        None,
        Some(&json!({"username": "root-pki", "password": "SuperSecurePassword123!"})),
    )
    .await;
    assert_eq!(bs, 201);
    let (ls, login) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/login",
        None,
        Some(&json!({"username": "root-pki", "password": "SuperSecurePassword123!"})),
    )
    .await;
    assert_eq!(ls, 200);
    login["token"]
        .as_str()
        .expect("bearer token in login response")
        .to_owned()
}

async fn create_org_hierarchy(addr: SocketAddr, admin_tok: &str) -> (String, String, String) {
    let (st, tenant) = http_json(
        addr,
        "POST",
        "/api/v1/tenants",
        Some(admin_tok),
        Some(&json!({"slug": "acme-pharma", "name": "Acme Pharma"})),
    )
    .await;
    assert_eq!(st, 201);
    let tenant_id = tenant["id"].as_str().expect("tenant id").to_owned();

    let (st, site) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(admin_tok),
        Some(&json!({"slug": "lyon-plant", "name": "Lyon Plant"})),
    )
    .await;
    assert_eq!(st, 201);
    let site_id = site["id"].as_str().expect("site id").to_owned();

    let (st, line) = http_json(
        addr,
        "POST",
        &format!("/api/v1/sites/{site_id}/lines"),
        Some(admin_tok),
        Some(&json!({"slug": "line-01", "name": "Packaging Line 01"})),
    )
    .await;
    assert_eq!(st, 201);
    let line_id = line["id"].as_str().expect("line id").to_owned();

    (tenant_id, site_id, line_id)
}

async fn create_user_with_role(
    addr: SocketAddr,
    admin_tok: &str,
    username: &str,
    role: &str,
    scope_type: &str,
    scope_id: &str,
) -> String {
    let (st, user) = http_json(
        addr,
        "POST",
        "/api/v1/users",
        Some(admin_tok),
        Some(&json!({"username": username, "display_name": username})),
    )
    .await;
    assert_eq!(st, 201);
    let user_id = user["id"].as_str().expect("user id");

    let (st, _) = http_json(
        addr,
        "POST",
        "/api/v1/rbac/assignments",
        Some(admin_tok),
        Some(&json!({
            "user_id": user_id,
            "role": role,
            "scope_type": scope_type,
            "scope_id": scope_id,
        })),
    )
    .await;
    assert_eq!(st, 201);

    let (st, sess) = http_json(
        addr,
        "POST",
        &format!("/api/v1/users/{user_id}/sessions"),
        Some(admin_tok),
        None,
    )
    .await;
    assert_eq!(st, 201);
    sess["token"]
        .as_str()
        .expect("user session token")
        .to_owned()
}

struct TestEd25519Key {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
}

impl TestEd25519Key {
    fn generate() -> Self {
        let key = Ed25519TlsKey::generate().expect("generate Ed25519 test key");
        let pub_bytes = key.public_key_bytes();
        Self { key, pub_bytes }
    }
}

impl PublicKeyData for TestEd25519Key {
    fn der_bytes(&self) -> &[u8] {
        &self.pub_bytes
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ED25519
    }
}

impl SigningKey for TestEd25519Key {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        Ok(self.key.sign_raw(msg).to_vec())
    }
}

async fn assert_mtls_rejected_by_server(
    client_cfg: &HubMtlsClientConfig,
    addr: SocketAddr,
    context: &str,
) {
    match client_cfg.connect(addr, "localhost").await {
        Err(_) => {}
        Ok(mut conn) => {
            // In TLS 1.3 (RFC 8446), the client completes its handshake after sending
            // Certificate+Finished before receiving the server's post-handshake Alert.
            // The server's TLS Alert (CertificateRevoked / UnknownCa) arrives on the first I/O.
            let res = conn
                .send_json_request("GET", "/api/v1/pki/whoami", None)
                .await;
            assert!(
                res.is_err(),
                "{context}: server must reject TLS 1.3 client cert with a TLS alert, got {res:?}"
            );
        }
    }
}

fn encode_pem(label: &str, der: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::with_capacity(der.len().div_ceil(3) * 4);
    for chunk in der.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        b64.push(char::from(TABLE[((triple >> 18) & 0x3F) as usize]));
        b64.push(char::from(TABLE[((triple >> 12) & 0x3F) as usize]));
        if chunk.len() > 1 {
            b64.push(char::from(TABLE[((triple >> 6) & 0x3F) as usize]));
        } else {
            b64.push('=');
        }
        if chunk.len() > 2 {
            b64.push(char::from(TABLE[(triple & 0x3F) as usize]));
        } else {
            b64.push('=');
        }
    }
    let mut out = format!("-----BEGIN {label}-----\n");
    for line in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(line).expect("ASCII base64"));
        out.push('\n');
    }
    let _ = writeln!(&mut out, "-----END {label}-----");
    out
}

fn generate_byo_ca_and_client_cert(edge_node_id: &str) -> (String, String, String) {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock")
        .as_secs();
    let epoch = rcgen::date_time_ymd(1970, 1, 1);

    let ca_key = TestEd25519Key::generate();
    let mut ca_params = CertificateParams::default();
    let mut ca_dn = DistinguishedName::new();
    ca_dn.push(DnType::CommonName, "Acme Enterprise Corporate Root CA");
    ca_params.distinguished_name = ca_dn;
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    ca_params.serial_number = Some(SerialNumber::from(1001_u64));
    ca_params.not_before = epoch + Duration::from_secs(now_secs.saturating_sub(300));
    ca_params.not_after = epoch + Duration::from_secs(now_secs.saturating_add(365 * 86_400));
    let ca_cert = ca_params
        .self_signed(&ca_key)
        .expect("self-sign corporate BYO-CA");
    let ca_pem = encode_pem("CERTIFICATE", ca_cert.der());

    let issuer = Issuer::from_params(&ca_params, &ca_key);
    let client_key = TestEd25519Key::generate();
    let mut client_params = CertificateParams::default();
    let mut client_dn = DistinguishedName::new();
    client_dn.push(DnType::CommonName, edge_node_id);
    client_params.distinguished_name = client_dn;
    client_params.is_ca = IsCa::NoCa;
    client_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    client_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    client_params.serial_number = Some(SerialNumber::from(2002_u64));
    client_params.not_before = epoch + Duration::from_secs(now_secs.saturating_sub(300));
    client_params.not_after = epoch + Duration::from_secs(now_secs.saturating_add(90 * 86_400));
    let client_cert = client_params
        .signed_by(&client_key, &issuer)
        .expect("sign BYO-CA client cert");
    let client_cert_pem = encode_pem("CERTIFICATE", client_cert.der());
    let client_key_pem = encode_pem("PRIVATE KEY", client_key.key.to_pkcs8_der().as_bytes());

    (ca_pem, client_cert_pem, client_key_pem)
}

#[tokio::test]
async fn internal_hub_ca_persists_encrypted_across_restarts_and_rejects_wrong_key_or_tamper() {
    let hub = TestHub::start().await;
    let admin_tok = bootstrap_and_login(hub.addr()).await;

    let (status, ca_body) =
        http_json(hub.addr(), "GET", "/api/v1/pki/ca", Some(&admin_tok), None).await;
    assert_eq!(status, 200);
    assert_eq!(ca_body["algorithm"].as_str(), Some("Ed25519"));
    let ca_pem_1 = ca_body["ca_cert_pem"]
        .as_str()
        .expect("ca_cert_pem must be returned")
        .to_owned();
    let fp_1 = ca_body["ca_fingerprint_sha256"]
        .as_str()
        .expect("ca_fingerprint_sha256")
        .to_owned();
    assert!(ca_pem_1.contains("-----BEGIN CERTIFICATE-----"));

    // Reconnecting a fresh HubStore with the same master key reloads the exact persisted CA.
    let mut cfg_same = HubConfig::new(&hub.db.db_url);
    cfg_same.pg_tls_mode = PgTlsMode::Prefer;
    cfg_same.ca_master_key = Some(hub.ca_master_key);
    let restarted_store = HubStore::connect(&cfg_same)
        .await
        .expect("restarted HubStore should decrypt and reload persisted Hub CA");
    let reloaded_info = restarted_store.get_hub_ca_info().expect("reloaded CA info");
    assert_eq!(reloaded_info.ca_cert_pem, ca_pem_1);
    assert_eq!(reloaded_info.ca_fingerprint_sha256, fp_1);

    // Connecting without a CA master key must fail closed rather than using a fallback key.
    let mut cfg_missing = HubConfig::new(&hub.db.db_url);
    cfg_missing.pg_tls_mode = PgTlsMode::Prefer;
    cfg_missing.ca_master_key = None;
    let missing_err = HubStore::connect(&cfg_missing)
        .await
        .expect_err("missing ca_master_key must fail HubStore::connect");
    assert!(
        missing_err
            .to_string()
            .contains("ca_master_key is required"),
        "unexpected error for missing ca_master_key: {missing_err}"
    );

    // Reconnecting with a wrong master key must fail AEAD decryption of the persisted CA key.
    let mut cfg_wrong = HubConfig::new(&hub.db.db_url);
    cfg_wrong.pg_tls_mode = PgTlsMode::Prefer;
    cfg_wrong.ca_master_key = Some([0xFF_u8; 32]);
    assert!(
        HubStore::connect(&cfg_wrong).await.is_err(),
        "wrong CA master key must fail AEAD decryption"
    );

    // Verify 1-bit tamper rejection on EncryptedEd25519CaSigner directly.
    let master_key = SymmetricKey::from_bytes([0x11_u8; 32]);
    let signer = EncryptedEd25519CaSigner::generate(&master_key).expect("generate CA signer");
    let (nonce, ciphertext) = signer
        .encrypted_pkcs8_at_rest()
        .expect("software signer exposes encrypted PKCS#8");
    let mut tampered = ciphertext.to_vec();
    tampered[0] ^= 0x01;
    assert!(
        EncryptedEd25519CaSigner::from_encrypted(&master_key, *nonce, tampered).is_err(),
        "1-bit ciphertext tamper must fail AEAD authentication"
    );

    hub.shutdown().await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end enrollment RBAC, single-use, and expiry integration scenario"
)]
async fn enrollment_token_rbac_single_use_and_expiry_enforced() {
    let hub = TestHub::start().await;
    let admin_tok = bootstrap_and_login(hub.addr()).await;
    let (tenant_id, site_a, line_a1) = create_org_hierarchy(hub.addr(), &admin_tok).await;

    let (st, site_b_val) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin_tok),
        Some(&json!({"slug": "munich-plant", "name": "Munich Plant"})),
    )
    .await;
    assert_eq!(st, 201);
    let site_b = site_b_val["id"].as_str().expect("site_b id");

    let site_a_admin = create_user_with_role(
        hub.addr(),
        &admin_tok,
        "site-a-admin",
        "SITE_ADMIN",
        "SITE",
        &site_a,
    )
    .await;
    let site_a_operator = create_user_with_role(
        hub.addr(),
        &admin_tok,
        "site-a-operator",
        "OPERATOR",
        "SITE",
        &site_a,
    )
    .await;

    // OPERATOR cannot mint enrollment tokens.
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/enrollment-tokens",
        Some(&site_a_operator),
        Some(&json!({"tenant_id": tenant_id, "site_id": site_a, "line_id": line_a1})),
    )
    .await;
    assert_eq!(st, 403);

    // SITE_ADMIN on site_a cannot mint for site_b.
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/enrollment-tokens",
        Some(&site_a_admin),
        Some(&json!({"tenant_id": tenant_id, "site_id": site_b})),
    )
    .await;
    assert_eq!(st, 403);

    // SITE_ADMIN on site_a mints a short-TTL token scoped to site_a + line_a1.
    let (st, minted) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/enrollment-tokens",
        Some(&site_a_admin),
        Some(&json!({
            "tenant_id": tenant_id,
            "site_id": site_a,
            "line_id": line_a1,
            "ttl_secs": 300
        })),
    )
    .await;
    assert_eq!(st, 201);
    let raw_token = minted["token"].as_str().expect("raw enrollment token");
    assert!(raw_token.starts_with("zenr_"));

    // Redeeming the token issues an Ed25519 mTLS client cert bound to edge_node_id.
    let (st, enrolled) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/enroll",
        None,
        Some(&json!({
            "enrollment_token": raw_token,
            "hostname": "edge-lyon-01",
            "display_name": "Lyon Line 01 Edge"
        })),
    )
    .await;
    assert_eq!(st, 201);
    assert!(
        enrolled["edge_node_id"]
            .as_str()
            .expect("edge_node_id")
            .starts_with("edg_")
    );
    assert_eq!(enrolled["site_id"].as_str(), Some(site_a.as_str()));
    assert_eq!(enrolled["line_id"].as_str(), Some(line_a1.as_str()));
    assert!(
        enrolled["cert_pem"]
            .as_str()
            .expect("cert_pem")
            .contains("-----BEGIN CERTIFICATE-----")
    );
    assert!(
        enrolled["private_key_pem"]
            .as_str()
            .expect("private_key_pem")
            .contains("-----BEGIN PRIVATE KEY-----")
    );

    // Reusing the consumed token must be rejected.
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/enroll",
        None,
        Some(&json!({
            "enrollment_token": raw_token,
            "hostname": "edge-replay",
            "display_name": "Replay Attempt"
        })),
    )
    .await;
    assert_eq!(st, 401);

    // Minting a 60s token and advancing the logical clock by 61s rejects the expired token.
    let (st, short_tok) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/enrollment-tokens",
        Some(&site_a_admin),
        Some(&json!({
            "tenant_id": tenant_id,
            "site_id": site_a,
            "ttl_secs": 60
        })),
    )
    .await;
    assert_eq!(st, 201);
    let expiring_token = short_tok["token"].as_str().expect("expiring token");
    hub.store.advance_clock_secs(61);

    let (st, _) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/enroll",
        None,
        Some(&json!({
            "enrollment_token": expiring_token,
            "hostname": "edge-late",
            "display_name": "Late Edge"
        })),
    )
    .await;
    assert_eq!(st, 401);

    hub.shutdown().await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end mTLS 1.3 enrollment, auto-renewal, and active/new revocation scenario"
)]
async fn mtls_auto_renewal_and_immediate_revocation_on_active_and_subsequent_connections() {
    let hub = TestHub::start().await;
    let admin_tok = bootstrap_and_login(hub.addr()).await;
    let (tenant_id, site_id, line_id) = create_org_hierarchy(hub.addr(), &admin_tok).await;

    let mtls_handle = HubMtlsServer::bind(
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
        hub.store.clone(),
    )
    .await
    .expect("HubMtlsServer should bind loopback port");
    let mtls_addr = mtls_handle.local_addr();

    // Mint enrollment token and enroll Edge node.
    let (st, minted) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/enrollment-tokens",
        Some(&admin_tok),
        Some(&json!({"tenant_id": tenant_id, "site_id": site_id, "line_id": line_id})),
    )
    .await;
    assert_eq!(st, 201);
    let raw_token = minted["token"].as_str().expect("enrollment token");

    let (st, enrolled) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/enroll",
        None,
        Some(&json!({
            "enrollment_token": raw_token,
            "hostname": "edge-mtls-01",
            "display_name": "Edge mTLS 01"
        })),
    )
    .await;
    assert_eq!(st, 201);

    let edge_node_id = enrolled["edge_node_id"].as_str().expect("edge_node_id");
    let orig_fp = enrolled["cert_fingerprint_sha256"]
        .as_str()
        .expect("original fingerprint");
    let ca_pem = enrolled["ca_cert_pem"].as_str().expect("ca_cert_pem");
    let cert_pem = enrolled["cert_pem"].as_str().expect("cert_pem");
    let key_pem = enrolled["private_key_pem"]
        .as_str()
        .expect("private_key_pem");

    // Complete real rustls-pure mTLS 1.3 handshake and check PQC X25519MLKEM768 negotiation.
    let client_cfg =
        HubMtlsClientConfig::from_pem(ca_pem, cert_pem, key_pem).expect("build mTLS client config");
    let mut conn = client_cfg
        .connect(mtls_addr, "localhost")
        .await
        .expect("enrolled Edge cert should pass rustls-pure mTLS 1.3 handshake");
    assert_eq!(conn.negotiated_kx_group(), Some("X25519MLKEM768"));

    let (st, whoami_body) = conn
        .send_json_request("GET", "/api/v1/pki/whoami", None)
        .await
        .expect("whoami over mTLS");
    assert_eq!(st, 200);
    let whoami: Value = serde_json::from_str(&whoami_body).expect("parse whoami JSON");
    assert_eq!(whoami["edge_node_id"].as_str(), Some(edge_node_id));
    assert_eq!(whoami["cert_fingerprint_sha256"].as_str(), Some(orig_fp));

    // Renewal outside the 30-day window (90 days remaining) is rejected with 409 Conflict.
    let (st, _) = conn
        .send_json_request("POST", "/api/v1/pki/renew", Some("{}"))
        .await
        .expect("early renew request");
    assert_eq!(st, 409);

    // Advance logical clock by 61 days (29 days remaining <= 30-day renewal window).
    hub.store.advance_clock_secs(61 * 86_400);

    // Automatic renewal succeeds over mTLS without human intervention.
    let (st, renew_body) = conn
        .send_json_request("POST", "/api/v1/pki/renew", Some("{}"))
        .await
        .expect("automatic renew over mTLS");
    assert_eq!(st, 200);
    let renewed: Value = serde_json::from_str(&renew_body).expect("parse renew JSON");
    assert_eq!(renewed["edge_node_id"].as_str(), Some(edge_node_id));
    let new_fp = renewed["cert_fingerprint_sha256"]
        .as_str()
        .expect("renewed fingerprint");
    assert_ne!(
        new_fp, orig_fp,
        "renewed certificate must have a new fingerprint"
    );
    let new_cert_pem = renewed["cert_pem"].as_str().expect("new cert_pem");
    let new_key_pem = renewed["private_key_pem"]
        .as_str()
        .expect("new private_key_pem");

    // New mTLS 1.3 connection with the renewed certificate succeeds.
    let renewed_client_cfg = HubMtlsClientConfig::from_pem(ca_pem, new_cert_pem, new_key_pem)
        .expect("build renewed mTLS client config");
    let mut active_conn = renewed_client_cfg
        .connect(mtls_addr, "localhost")
        .await
        .expect("renewed cert should complete mTLS 1.3 handshake");
    let (st, body2) = active_conn
        .send_json_request("GET", "/api/v1/pki/whoami", None)
        .await
        .expect("whoami with renewed cert");
    assert_eq!(st, 200);
    let whoami2: Value = serde_json::from_str(&body2).expect("parse whoami2");
    assert_eq!(whoami2["cert_fingerprint_sha256"].as_str(), Some(new_fp));

    // Admin immediately revokes edge_node_id while `active_conn` is still open.
    let (st, rev) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/revocations",
        Some(&admin_tok),
        Some(&json!({
            "edge_node_id": edge_node_id,
            "reason": "Appliance reported stolen from plant floor"
        })),
    )
    .await;
    assert_eq!(st, 201);
    assert_eq!(rev["edge_node_id"].as_str(), Some(edge_node_id));

    // Active keep-alive mTLS connection is immediately rejected on the next request.
    let (st, _) = active_conn
        .send_json_request("GET", "/api/v1/pki/whoami", None)
        .await
        .expect("server returns 403 Forbidden before closing revoked connection");
    assert_eq!(st, 403);

    // Subsequent mTLS 1.3 handshakes with the revoked identity fail at TLS verification.
    assert_mtls_rejected_by_server(
        &renewed_client_cfg,
        mtls_addr,
        "revoked edge_node_id must be rejected during rustls-pure mTLS 1.3 handshake",
    )
    .await;

    let (st, rev_list) = http_json(
        hub.addr(),
        "GET",
        "/api/v1/pki/revocations",
        Some(&admin_tok),
        None,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(rev_list.as_array().expect("revocations array").len(), 1);

    mtls_handle.shutdown().await;
    hub.shutdown().await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end BYO-CA trust anchor, mTLS handshake, and revocation scenario"
)]
async fn byo_ca_accepts_corporate_client_cert_and_enforces_revocation_denylist() {
    let hub = TestHub::start().await;
    let admin_tok = bootstrap_and_login(hub.addr()).await;
    let (tenant_id, site_id, line_id) = create_org_hierarchy(hub.addr(), &admin_tok).await;

    let mtls_handle = HubMtlsServer::bind(
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
        hub.store.clone(),
    )
    .await
    .expect("HubMtlsServer should bind loopback port");
    let mtls_addr = mtls_handle.local_addr();

    // Pre-register an Edge node whose identity will be signed by the corporate BYO-CA.
    let (st, node) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/sites/{site_id}/edge-nodes"),
        Some(&admin_tok),
        Some(&json!({
            "line_id": line_id,
            "hostname": "edge-byo-01",
            "display_name": "BYO-CA Corporate Edge"
        })),
    )
    .await;
    assert_eq!(st, 201);
    let byo_edge_id = node["id"].as_str().expect("byo edge_node_id");

    let (st, hub_ca) = http_json(hub.addr(), "GET", "/api/v1/pki/ca", Some(&admin_tok), None).await;
    assert_eq!(st, 200);
    let hub_ca_pem = hub_ca["ca_cert_pem"].as_str().expect("hub ca_cert_pem");

    let (corp_ca_pem, corp_client_cert_pem, corp_client_key_pem) =
        generate_byo_ca_and_client_cert(byo_edge_id);

    let byo_client_cfg =
        HubMtlsClientConfig::from_pem(hub_ca_pem, &corp_client_cert_pem, &corp_client_key_pem)
            .expect("build BYO-CA client config");

    // Before adding the BYO-CA anchor, the corporate client cert is rejected at mTLS handshake.
    assert_mtls_rejected_by_server(
        &byo_client_cfg,
        mtls_addr,
        "untrusted corporate CA must be rejected before BYO-CA configuration",
    )
    .await;

    // Non-SUPER_ADMIN (SITE_ADMIN) cannot add a BYO-CA anchor.
    let site_admin = create_user_with_role(
        hub.addr(),
        &admin_tok,
        "byo-site-admin",
        "SITE_ADMIN",
        "SITE",
        &site_id,
    )
    .await;
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/byo-ca",
        Some(&site_admin),
        Some(&json!({"name": "corp-root", "cert_pem": corp_ca_pem})),
    )
    .await;
    assert_eq!(st, 403);

    // Oversized PEM bundle (1 byte over MAX_CA_PEM_BYTES) is rejected with 400 Bad Request.
    let oversized_pem = "A".repeat(MAX_CA_PEM_BYTES + 1);
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/byo-ca",
        Some(&admin_tok),
        Some(&json!({"name": "oversized", "cert_pem": oversized_pem})),
    )
    .await;
    assert_eq!(st, 400);

    // SUPER_ADMIN registers the corporate root CA trust anchor.
    let (st, byo_anchor) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/byo-ca",
        Some(&admin_tok),
        Some(&json!({"name": "acme-corporate-root", "cert_pem": corp_ca_pem})),
    )
    .await;
    assert_eq!(st, 201);
    let anchor_id = byo_anchor["id"].as_str().expect("anchor id");
    assert!(tenant_id.starts_with("ten_"));

    // Corporate-signed client certificate now completes rustls-pure mTLS 1.3 handshake!
    let mut byo_conn = byo_client_cfg
        .connect(mtls_addr, "localhost")
        .await
        .expect("BYO-CA client cert should succeed after corporate root is registered");
    assert_eq!(byo_conn.negotiated_kx_group(), Some("X25519MLKEM768"));

    let (st, whoami_text) = byo_conn
        .send_json_request("GET", "/api/v1/pki/whoami", None)
        .await
        .expect("whoami over BYO-CA mTLS");
    assert_eq!(st, 200);
    let whoami: Value = serde_json::from_str(&whoami_text).expect("parse BYO-CA whoami");
    assert_eq!(whoami["edge_node_id"].as_str(), Some(byo_edge_id));

    // Revoking the BYO-CA edge_node_id still enforces the per-node denylist immediately.
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/revocations",
        Some(&admin_tok),
        Some(&json!({
            "edge_node_id": byo_edge_id,
            "reason": "BYO-CA node decommissioned"
        })),
    )
    .await;
    assert_eq!(st, 201);

    let (st, _) = byo_conn
        .send_json_request("GET", "/api/v1/pki/whoami", None)
        .await
        .expect("active BYO-CA connection receives 403 Forbidden after revocation");
    assert_eq!(st, 403);

    assert_mtls_rejected_by_server(
        &byo_client_cfg,
        mtls_addr,
        "revoked BYO-CA edge_node_id must be rejected at mTLS 1.3 handshake",
    )
    .await;

    // Deleting the BYO-CA anchor succeeds with 204 No Content.
    let (st, _) = http_json(
        hub.addr(),
        "DELETE",
        &format!("/api/v1/pki/byo-ca/{anchor_id}"),
        Some(&admin_tok),
        None,
    )
    .await;
    assert_eq!(st, 204);

    mtls_handle.shutdown().await;
    hub.shutdown().await;
}

#[tokio::test]
async fn mtls_server_rejects_oversized_request_line_without_newline_before_allocation() {
    let hub = TestHub::start().await;
    let admin_tok = bootstrap_and_login(hub.addr()).await;
    let (tenant_id, site_id, line_id) = create_org_hierarchy(hub.addr(), &admin_tok).await;

    let (st, token_val) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/enrollment-tokens",
        Some(&admin_tok),
        Some(&json!({
            "tenant_id": tenant_id,
            "site_id": site_id,
            "line_id": line_id,
            "ttl_secs": 3600
        })),
    )
    .await;
    assert_eq!(st, 201);
    let raw_token = token_val["token"].as_str().expect("raw enrollment token");

    let (st, enroll_val) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/pki/enroll",
        None,
        Some(&json!({
            "enrollment_token": raw_token,
            "hostname": "edge-bounded-line",
            "display_name": "Edge Bounded Line"
        })),
    )
    .await;
    assert_eq!(st, 201);
    let client_cert_pem = enroll_val["cert_pem"].as_str().expect("client cert");
    let client_key_pem = enroll_val["private_key_pem"].as_str().expect("client key");
    let ca_cert_pem = enroll_val["ca_cert_pem"].as_str().expect("ca cert");

    let mtls_handle = HubMtlsServer::bind(
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
        hub.store.clone(),
    )
    .await
    .expect("bind mTLS server");
    let mtls_addr = mtls_handle.local_addr();

    // Connect with a raw rustls-pure mTLS client so we can send > 8 KiB without any '\n'.
    let mut ca_reader = std::io::Cursor::new(ca_cert_pem.as_bytes());
    let mut roots = rustls::RootCertStore::empty();
    for cert in rustls_pki_types::pem::PemObject::pem_reader_iter(&mut ca_reader) {
        roots
            .add(cert.expect("parse hub CA cert"))
            .expect("add hub CA cert");
    }
    let mut leaf_reader = std::io::Cursor::new(client_cert_pem.as_bytes());
    let leaf_certs: Vec<rustls::pki_types::CertificateDer<'static>> =
        rustls_pki_types::pem::PemObject::pem_reader_iter(&mut leaf_reader)
            .map(|c| c.expect("parse leaf cert"))
            .collect();
    let mut key_reader = std::io::Cursor::new(client_key_pem.as_bytes());
    let key_der: rustls::pki_types::PrivateKeyDer<'static> =
        rustls_pki_types::pem::PemObject::from_pem_reader(&mut key_reader)
            .expect("parse client key PEM");

    let tls_cfg =
        rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(rustls_pure::provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("TLS 1.3")
            .with_root_certificates(roots)
            .with_client_auth_cert(leaf_certs, key_der)
            .expect("client auth cert");

    let tcp = TcpStream::connect(mtls_addr).await.expect("connect mTLS");
    let connector = tokio_rustls::TlsConnector::from(std::sync::Arc::new(tls_cfg));
    let server_name = rustls::pki_types::ServerName::try_from("localhost").expect("server name");
    let mut tls = connector
        .connect(server_name, tcp)
        .await
        .expect("mTLS handshake");

    // Send 8 KiB + 64 bytes with zero '\n' characters.
    let oversized = vec![b'A'; 8 * 1024 + 64];
    tls.write_all(&oversized).await.expect("write oversized");
    tls.flush().await.expect("flush oversized");

    let mut resp_buf = vec![0_u8; 1024];
    let n = tokio::time::timeout(Duration::from_secs(5), tls.read(&mut resp_buf))
        .await
        .expect("server must reject oversized line promptly without waiting for newline")
        .expect("read response");
    let resp = String::from_utf8_lossy(&resp_buf[..n]);
    assert!(
        resp.starts_with("HTTP/1.1 400 Bad Request") && resp.contains("request line too large"),
        "expected 400 request line too large, got: {resp}"
    );

    mtls_handle.shutdown().await;
    hub.shutdown().await;
}
