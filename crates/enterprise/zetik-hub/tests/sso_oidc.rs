//! End-to-end integration tests for Enterprise SSO OIDC (Auth Code + PKCE + JWKS over `rustls-pure`).

#![expect(
    clippy::expect_used,
    reason = "integration tests assert setup, TLS mock IdP, and security invariants with expect"
)]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end OIDC lifecycle integration tests exercise multi-step flows sequentially"
)]
#![expect(
    clippy::similar_names,
    reason = "site_a/site_b and commit_a/commit_b identifiers intentionally mirror dual-site fixtures"
)]

use std::collections::HashMap;
use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rcgen::{CertificateParams, SanType, SigningKey};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_postgres::NoTls;
use tokio_rustls::TlsAcceptor;
use zetik_crypto::{Ed25519TlsKey, compute_sha256};
use zetik_hub::{
    CreateIdpGroupMappingRequest, CreateSsoProviderRequest, HubConfig, HubServer, HubServerHandle,
    HubStore, IdpGroupMappingRecord, OidcAuthorizeRequest, OidcAuthorizeResponse,
    OidcCallbackRequest, OidcProviderConfig, PgTlsMode, SsoAuthenticatedIdentity, SsoLoginResponse,
    SsoProviderRecord, SsoProviderType, UpdateSsoProviderRequest,
};

const DEFAULT_PG17_URL: &str = "postgres://zetik:zetik@127.0.0.1:55432/zetik";

fn assert_send_sync<T: Send + Sync>() {}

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
        let db_name = format!("zetik_hub_sso_test_{suffix}");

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
    handle: HubServerHandle,
}

impl TestHub {
    async fn start() -> Self {
        let db = EphemeralDb::create().await;
        let mut cfg = HubConfig::new(&db.db_url);
        cfg.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        cfg.pg_tls_mode = PgTlsMode::Prefer;
        cfg.ca_master_key = Some([0x2B_u8; 32]);
        let store = HubStore::connect(&cfg)
            .await
            .expect("HubStore should connect and apply embedded PG17 migrations");
        let handle = HubServer::bind(&cfg, store)
            .await
            .expect("HubServer should bind ephemeral loopback port");
        Self { db, handle }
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

    let serialized = body.map(Value::to_string);
    let payload = serialized.as_deref().unwrap_or("");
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
    req.push_str(payload);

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
        serde_json::from_str(resp_body).unwrap_or_else(|_| Value::String(resp_body.to_owned()))
    };
    (status_code, parsed)
}

async fn bootstrap_and_login(addr: SocketAddr, username: &str, password: &str) -> String {
    let (bs, _) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/bootstrap",
        None,
        Some(&json!({"username": username, "password": password})),
    )
    .await;
    assert_eq!(bs, 201);
    let (st, login_val) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/login",
        None,
        Some(&json!({"username": username, "password": password})),
    )
    .await;
    assert_eq!(st, 200);
    login_val["token"].as_str().expect("admin token").to_owned()
}

fn b64url(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0_usize;
    while i + 3 <= input.len() {
        let n =
            (u32::from(input[i]) << 16) | (u32::from(input[i + 1]) << 8) | u32::from(input[i + 2]);
        out.push(char::from(TABLE[((n >> 18) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 12) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 6) & 0x3f) as usize]));
        out.push(char::from(TABLE[(n & 0x3f) as usize]));
        i += 3;
    }
    let rem = input.len() - i;
    if rem == 1 {
        let n = u32::from(input[i]) << 16;
        out.push(char::from(TABLE[((n >> 18) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 12) & 0x3f) as usize]));
    } else if rem == 2 {
        let n = (u32::from(input[i]) << 16) | (u32::from(input[i + 1]) << 8);
        out.push(char::from(TABLE[((n >> 18) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 12) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 6) & 0x3f) as usize]));
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
                && let Ok(val) = u8::from_str_radix(hex, 16)
            {
                out.push(val);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).expect("valid UTF-8 query param")
}

fn parse_query_params(url_or_form: &str) -> HashMap<String, String> {
    let query = url_or_form.split_once('?').map_or(url_or_form, |(_, q)| q);
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(percent_decode(k), percent_decode(v));
        }
    }
    map
}

#[derive(Clone, Copy)]
enum IdpFaultMode {
    Normal,
    TamperPayload,
    TamperSignature,
    WrongNonce,
    ExpiredToken,
    WrongIssuer,
    WrongAudience,
    UntrustedKey,
    RejectPkce,
    /// Reports an `auth_time` one hour old, as an identity provider that reused an SSO session would.
    StaleAuthTime,
}

#[derive(Clone)]
struct IssuedAuthCode {
    sub: String,
    username: String,
    display_name: String,
    email: String,
    groups: Vec<String>,
    nonce: String,
    code_challenge: String,
    fault: IdpFaultMode,
}

struct MockOidcState {
    issuer: String,
    expected_client_id: String,
    expected_client_secret: String,
    signing_key: Ed25519TlsKey,
    rogue_key: Ed25519TlsKey,
    kid: String,
    codes: HashMap<String, IssuedAuthCode>,
}

struct MockOidcIdp {
    issuer: String,
    ca_pem: String,
    state: Arc<Mutex<MockOidcState>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

struct TestEd25519Signer {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
}

impl TestEd25519Signer {
    fn generate() -> Self {
        let key = Ed25519TlsKey::generate().expect("generate Ed25519 TLS key");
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

fn der_to_cert_pem(der: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::with_capacity(der.len().div_ceil(3) * 4);
    let mut i = 0_usize;
    while i + 3 <= der.len() {
        let n = (u32::from(der[i]) << 16) | (u32::from(der[i + 1]) << 8) | u32::from(der[i + 2]);
        b64.push(char::from(TABLE[((n >> 18) & 0x3f) as usize]));
        b64.push(char::from(TABLE[((n >> 12) & 0x3f) as usize]));
        b64.push(char::from(TABLE[((n >> 6) & 0x3f) as usize]));
        b64.push(char::from(TABLE[(n & 0x3f) as usize]));
        i += 3;
    }
    let rem = der.len() - i;
    if rem == 1 {
        let n = u32::from(der[i]) << 16;
        b64.push(char::from(TABLE[((n >> 18) & 0x3f) as usize]));
        b64.push(char::from(TABLE[((n >> 12) & 0x3f) as usize]));
        b64.push_str("==");
    } else if rem == 2 {
        let n = (u32::from(der[i]) << 16) | (u32::from(der[i + 1]) << 8);
        b64.push(char::from(TABLE[((n >> 18) & 0x3f) as usize]));
        b64.push(char::from(TABLE[((n >> 12) & 0x3f) as usize]));
        b64.push(char::from(TABLE[((n >> 6) & 0x3f) as usize]));
        b64.push('=');
    }
    let mut pem = String::from("-----BEGIN CERTIFICATE-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(chunk).expect("ASCII base64"));
        pem.push('\n');
    }
    pem.push_str("-----END CERTIFICATE-----\n");
    pem
}

impl MockOidcIdp {
    async fn start(client_id: &str, client_secret: &str) -> Self {
        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .expect("bind mock OIDC IdP listener");
        let local_addr = listener.local_addr().expect("mock IdP local addr");
        let issuer = format!("https://127.0.0.1:{}", local_addr.port());

        // Generate self-signed loopback TLS cert using pure-Rust Ed25519TlsKey.
        let mut params =
            CertificateParams::new(vec!["127.0.0.1".to_owned(), "localhost".to_owned()])
                .expect("rcgen params");
        params.serial_number = Some(rcgen::SerialNumber::from(119_u64));
        params
            .subject_alt_names
            .push(SanType::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        let tls_signer = TestEd25519Signer::generate();
        let cert = params.self_signed(&tls_signer).expect("self-signed cert");
        let ca_pem = der_to_cert_pem(cert.der().as_ref());
        let cert_der = CertificateDer::from(cert.der().to_vec());
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            tls_signer.key.to_pkcs8_der().as_bytes().to_vec(),
        ));

        let provider = Arc::new(rustls_pure::provider());
        let server_cfg = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("tls versions")
            .with_no_client_auth()
            .with_single_cert(vec![cert_der], key_der)
            .expect("server cert");
        let acceptor = TlsAcceptor::from(Arc::new(server_cfg));

        let state = Arc::new(Mutex::new(MockOidcState {
            issuer: issuer.clone(),
            expected_client_id: client_id.to_owned(),
            expected_client_secret: client_secret.to_owned(),
            signing_key: Ed25519TlsKey::generate().expect("Ed25519 signing key"),
            rogue_key: Ed25519TlsKey::generate().expect("Ed25519 rogue key"),
            kid: "zetik-mock-ed25519-1".to_owned(),
            codes: HashMap::new(),
        }));

        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();
        let state_clone = Arc::clone(&state);
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accept_res = listener.accept() => {
                        let Ok((tcp, _)) = accept_res else {
                            break;
                        };
                        let acceptor = acceptor.clone();
                        let st = Arc::clone(&state_clone);
                        tokio::spawn(async move {
                            let Ok(mut tls) = acceptor.accept(tcp).await else {
                                return;
                            };
                            let Ok(req_text) = read_http_request(&mut tls).await else {
                                return;
                            };
                            let (status, resp_body) = handle_mock_oidc_request(&st, &req_text);
                            let resp = format!(
                                "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                                resp_body.len()
                            );
                            let _ = tls.write_all(resp.as_bytes()).await;
                            let _ = tls.shutdown().await;
                        });
                    }
                }
            }
        });

        Self {
            issuer,
            ca_pem,
            state,
            shutdown_tx: Some(shutdown_tx),
            task: Some(task),
        }
    }

    fn discovery_url(&self) -> String {
        format!("{}/.well-known/openid-configuration", self.issuer)
    }

    fn issue_code_from_authorize_url(
        &self,
        authorize_url: &str,
        sub: &str,
        username: &str,
        groups: &[&str],
        fault: IdpFaultMode,
    ) -> (String, String) {
        let params = parse_query_params(authorize_url);
        assert_eq!(
            params.get("response_type").map(String::as_str),
            Some("code")
        );
        assert_eq!(
            params.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        let state_val = params.get("state").expect("state param").clone();
        let nonce = params.get("nonce").expect("nonce param").clone();
        let code_challenge = params
            .get("code_challenge")
            .expect("code_challenge param")
            .clone();

        let mut rand_bytes = [0_u8; 16];
        getrandom::fill(&mut rand_bytes).expect("OS CSPRNG");
        let code = format!("authcode_{}", b64url(&rand_bytes));

        let mut guard = self.state.lock().expect("lock mock IdP state");
        guard.codes.insert(
            code.clone(),
            IssuedAuthCode {
                sub: sub.to_owned(),
                username: username.to_owned(),
                display_name: format!("User {username}"),
                email: format!("{username}@factory.example"),
                groups: groups.iter().map(|g| (*g).to_owned()).collect(),
                nonce,
                code_challenge,
                fault,
            },
        );
        (code, state_val)
    }

    async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

async fn read_http_request<R: tokio::io::AsyncRead + Unpin>(reader: &mut R) -> Result<String, ()> {
    let mut raw = Vec::new();
    let mut chunk = [0_u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut content_length: usize = 0;

    loop {
        let n = reader.read(&mut chunk).await.map_err(|_| ())?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..n]);
        if header_end.is_none()
            && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
        {
            header_end = Some(pos + 4);
            let head = std::str::from_utf8(&raw[..pos]).map_err(|_| ())?;
            for line in head.lines() {
                if let Some((name, value)) = line.split_once(':')
                    && name.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = value.trim().parse().unwrap_or(0);
                }
            }
        }
        if let Some(end) = header_end
            && raw.len() >= end + content_length
        {
            break;
        }
    }
    if raw.is_empty() {
        return Err(());
    }
    String::from_utf8(raw).map_err(|_| ())
}

fn handle_mock_oidc_request(state: &Arc<Mutex<MockOidcState>>, req_text: &str) -> (u16, String) {
    let first_line = req_text.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    let body = req_text.split_once("\r\n\r\n").map_or("", |(_, b)| b);

    let mut guard = state.lock().expect("lock mock IdP");
    match (method, path) {
        ("GET", "/.well-known/openid-configuration") => {
            let doc = json!({
                "issuer": guard.issuer,
                "authorization_endpoint": format!("{}/authorize", guard.issuer),
                "token_endpoint": format!("{}/token", guard.issuer),
                "jwks_uri": format!("{}/jwks.json", guard.issuer),
            });
            (200, doc.to_string())
        }
        ("GET", "/jwks.json") => {
            let x = b64url(&guard.signing_key.public_key_bytes());
            let jwks = json!({
                "keys": [{
                    "kty": "OKP",
                    "crv": "Ed25519",
                    "use": "sig",
                    "kid": guard.kid,
                    "x": x,
                }]
            });
            (200, jwks.to_string())
        }
        ("POST", "/token") => {
            let form = parse_query_params(body);
            if form.get("grant_type").map(String::as_str) != Some("authorization_code") {
                return (400, json!({"error": "unsupported_grant_type"}).to_string());
            }
            if form.get("client_id").map(String::as_str) != Some(guard.expected_client_id.as_str())
                || form.get("client_secret").map(String::as_str)
                    != Some(guard.expected_client_secret.as_str())
            {
                return (401, json!({"error": "invalid_client"}).to_string());
            }
            let Some(code) = form.get("code").cloned() else {
                return (400, json!({"error": "invalid_request"}).to_string());
            };
            let Some(issued) = guard.codes.remove(&code) else {
                return (400, json!({"error": "invalid_grant"}).to_string());
            };
            let Some(verifier) = form.get("code_verifier") else {
                return (400, json!({"error": "invalid_request"}).to_string());
            };
            let computed_challenge = b64url(&compute_sha256(verifier.as_bytes()));
            if matches!(issued.fault, IdpFaultMode::RejectPkce)
                || computed_challenge != issued.code_challenge
            {
                return (400, json!({"error": "invalid_grant", "error_description": "PKCE verification failed"}).to_string());
            }

            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0_u64, |d| d.as_secs());
            let iss = if matches!(issued.fault, IdpFaultMode::WrongIssuer) {
                "https://evil-idp.example".to_owned()
            } else {
                guard.issuer.clone()
            };
            let aud = if matches!(issued.fault, IdpFaultMode::WrongAudience) {
                "different-client-id".to_owned()
            } else {
                guard.expected_client_id.clone()
            };
            let exp = if matches!(issued.fault, IdpFaultMode::ExpiredToken) {
                now.saturating_sub(300)
            } else {
                now.saturating_add(600)
            };
            let nonce = if matches!(issued.fault, IdpFaultMode::WrongNonce) {
                "mismatched-nonce-value".to_owned()
            } else {
                issued.nonce.clone()
            };

            let auth_time = if matches!(issued.fault, IdpFaultMode::StaleAuthTime) {
                now.saturating_sub(3600)
            } else {
                now
            };

            let header = json!({
                "alg": "EdDSA",
                "typ": "JWT",
                "kid": guard.kid,
            });
            let claims = json!({
                "iss": iss,
                "sub": issued.sub,
                "aud": aud,
                "exp": exp,
                "iat": now,
                "auth_time": auth_time,
                "nonce": nonce,
                "preferred_username": issued.username,
                "name": issued.display_name,
                "email": issued.email,
                "groups": issued.groups,
            });

            let header_b64 = b64url(header.to_string().as_bytes());
            let mut payload_b64 = b64url(claims.to_string().as_bytes());
            let signing_input = format!("{header_b64}.{payload_b64}");

            let mut sig = if matches!(issued.fault, IdpFaultMode::UntrustedKey) {
                guard.rogue_key.sign_raw(signing_input.as_bytes())
            } else {
                guard.signing_key.sign_raw(signing_input.as_bytes())
            };

            if matches!(issued.fault, IdpFaultMode::TamperSignature) {
                sig[0] ^= 0x01;
            }
            if matches!(issued.fault, IdpFaultMode::TamperPayload) {
                let mut tampered = claims;
                tampered["groups"] = json!(["grp-super-admin"]);
                payload_b64 = b64url(tampered.to_string().as_bytes());
            }

            let id_token = format!("{header_b64}.{payload_b64}.{}", b64url(&sig));
            (
                200,
                json!({
                    "access_token": "mock-access-token",
                    "token_type": "Bearer",
                    "id_token": id_token,
                })
                .to_string(),
            )
        }
        _ => (404, json!({"error": "not_found"}).to_string()),
    }
}

/// Runs an OIDC step-up re-authentication of Alice for `bearer` and returns the completion
/// response.
///
/// Asserts the authorization URL forces a fresh login (`prompt=login&max_age=0`).
async fn oidc_step_up(
    addr: SocketAddr,
    idp: &MockOidcIdp,
    provider_id: &str,
    bearer: &str,
    commit_id: &str,
    groups: &[&str],
    fault: IdpFaultMode,
) -> (u16, Value) {
    let (st, begin) = http_json(
        addr,
        "POST",
        &format!("/api/v1/reauth/oidc/{provider_id}/begin"),
        Some(bearer),
        Some(&json!({
            "commit_id": commit_id,
            "target_kind": "TEMPLATE_COMMIT",
            "target_state": "APPROVED_PROD"
        })),
    )
    .await;
    assert_eq!(st, 200, "step-up begin failed: {begin}");
    let auth_url = begin["authorization_url"]
        .as_str()
        .expect("step-up authorization_url");
    let params = parse_query_params(auth_url);
    assert_eq!(params.get("prompt").map(String::as_str), Some("login"));
    assert_eq!(params.get("max_age").map(String::as_str), Some("0"));
    let (code, state) =
        idp.issue_code_from_authorize_url(auth_url, "oidc-sub-alice", "alice.qa", groups, fault);
    http_json(
        addr,
        "POST",
        &format!("/api/v1/reauth/oidc/{provider_id}/complete"),
        Some(bearer),
        Some(&json!({"code": code, "state": state})),
    )
    .await
}

#[test]
fn sso_public_types_send_sync_and_redacted_debug() {
    assert_send_sync::<SsoProviderType>();
    assert_send_sync::<OidcProviderConfig>();
    assert_send_sync::<SsoProviderRecord>();
    assert_send_sync::<CreateSsoProviderRequest>();
    assert_send_sync::<UpdateSsoProviderRequest>();
    assert_send_sync::<IdpGroupMappingRecord>();
    assert_send_sync::<CreateIdpGroupMappingRequest>();
    assert_send_sync::<SsoAuthenticatedIdentity>();
    assert_send_sync::<SsoLoginResponse>();
    assert_send_sync::<OidcAuthorizeRequest>();
    assert_send_sync::<OidcAuthorizeResponse>();
    assert_send_sync::<OidcCallbackRequest>();

    let create_req = CreateSsoProviderRequest {
        slug: "okta-main".to_owned(),
        display_name: "Okta Prod".to_owned(),
        provider_type: SsoProviderType::Oidc,
        enabled: Some(true),
        client_secret: Some("super-secret-oidc-credential-999".to_owned()),
        oidc: None,
        saml2: None,
        ldap: None,
        raw_config_json: None,
    };
    let create_dbg = format!("{create_req:?}");
    assert!(!create_dbg.contains("super-secret-oidc-credential-999"));
    assert!(create_dbg.contains("[REDACTED]"));

    let update_req = UpdateSsoProviderRequest {
        display_name: None,
        enabled: Some(true),
        client_secret: Some("rotated-secret-value-777".to_owned()),
        oidc: None,
        saml2: None,
        ldap: None,
    };
    let update_dbg = format!("{update_req:?}");
    assert!(!update_dbg.contains("rotated-secret-value-777"));
    assert!(update_dbg.contains("[REDACTED]"));

    let cb_req = OidcCallbackRequest {
        code: "one-time-auth-code-secret-123".to_owned(),
        state: "state-abc".to_owned(),
    };
    let cb_dbg = format!("{cb_req:?}");
    assert!(!cb_dbg.contains("one-time-auth-code-secret-123"));
    assert!(cb_dbg.contains("[REDACTED]"));
}

#[tokio::test]
async fn oidc_auth_code_pkce_jwks_dynamic_rbac_and_quality_approver_flow() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_and_login(addr, "breakglass", "UltraSecure#2026!").await;

    // 1. Create organizational hierarchy: tenant -> site_a (+ line_a1), site_b.
    let (st, tenant) = http_json(
        addr,
        "POST",
        "/api/v1/tenants",
        Some(&admin_tok),
        Some(&json!({"slug": "acme-pharma", "name": "Acme Pharma"})),
    )
    .await;
    assert_eq!(st, 201);
    let tenant_id = tenant["id"].as_str().expect("tenant_id").to_owned();

    let (st, site_a) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin_tok),
        Some(&json!({"slug": "lyon", "name": "Lyon Plant"})),
    )
    .await;
    assert_eq!(st, 201);
    let site_a_id = site_a["id"].as_str().expect("site_a_id").to_owned();

    let (st, site_b) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin_tok),
        Some(&json!({"slug": "munich", "name": "Munich Plant"})),
    )
    .await;
    assert_eq!(st, 201);
    let site_b_id = site_b["id"].as_str().expect("site_b_id").to_owned();

    let (st, line_a1) = http_json(
        addr,
        "POST",
        &format!("/api/v1/sites/{site_a_id}/lines"),
        Some(&admin_tok),
        Some(&json!({"slug": "line-1", "name": "Blister Line 1"})),
    )
    .await;
    assert_eq!(st, 201);
    let line_a1_id = line_a1["id"].as_str().expect("line_a1_id").to_owned();

    // 2. Start in-process HTTPS Mock OIDC IdP over rustls-pure.
    let idp = MockOidcIdp::start("zetik-hub-client", "oidc-client-secret-topsecret").await;

    // 3. Configure OIDC provider via RBAC-protected REST endpoint.
    let (st, provider) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sso/providers"),
        Some(&admin_tok),
        Some(&json!({
            "slug": "corp-oidc",
            "display_name": "Corporate OIDC",
            "provider_type": "OIDC",
            "client_secret": "oidc-client-secret-topsecret",
            "oidc": {
                "issuer": idp.issuer,
                "client_id": "zetik-hub-client",
                "discovery_url": idp.discovery_url(),
                "redirect_uri": "https://hub.factory.local/auth/oidc/callback",
                "scopes": ["openid", "profile", "email", "groups"],
                "groups_claim": "groups",
                "ca_pem": idp.ca_pem
            }
        })),
    )
    .await;
    assert_eq!(st, 201, "create OIDC provider failed: {provider}");
    let provider_id = provider["id"].as_str().expect("provider_id").to_owned();
    assert_eq!(provider["has_client_secret"], json!(true));
    assert!(
        !provider
            .to_string()
            .contains("oidc-client-secret-topsecret"),
        "API response must never leak client_secret"
    );

    // 4. Configure IdP group-to-RBAC mappings across tenant/site/line.
    for (group, role, scope_type, scope_id) in [
        (
            "grp-site-a-designer",
            "DESIGNER",
            "SITE",
            site_a_id.as_str(),
        ),
        (
            "grp-site-a-qa",
            "QUALITY_APPROVER",
            "SITE",
            site_a_id.as_str(),
        ),
        (
            "grp-site-b-qa",
            "QUALITY_APPROVER",
            "SITE",
            site_b_id.as_str(),
        ),
        ("grp-line-a1-op", "OPERATOR", "LINE", line_a1_id.as_str()),
    ] {
        let (st, m) = http_json(
            addr,
            "POST",
            &format!("/api/v1/sso/providers/{provider_id}/group-mappings"),
            Some(&admin_tok),
            Some(&json!({
                "idp_group": group,
                "role": role,
                "scope_type": scope_type,
                "scope_id": scope_id
            })),
        )
        .await;
        assert_eq!(st, 201, "create mapping {group} failed: {m}");
    }

    // Helper: execute full OIDC Auth Code + PKCE S256 login flow for alice.
    let oidc_login = |groups: Vec<&'static str>| {
        let idp_ref = &idp;
        let pid = provider_id.clone();
        async move {
            let (st, authz) = http_json(
                addr,
                "POST",
                &format!("/api/v1/auth/sso/oidc/{pid}/authorize"),
                None,
                Some(&json!({})),
            )
            .await;
            assert_eq!(st, 200, "authorize failed: {authz}");
            assert_eq!(authz["code_challenge_method"], json!("S256"));
            let auth_url = authz["authorization_url"].as_str().expect("auth_url");
            let (code, state) = idp_ref.issue_code_from_authorize_url(
                auth_url,
                "oidc-sub-alice",
                "alice.qa",
                &groups,
                IdpFaultMode::Normal,
            );
            let (st, login) = http_json(
                addr,
                "POST",
                &format!("/api/v1/auth/sso/oidc/{pid}/callback"),
                None,
                Some(&json!({"code": code, "state": state})),
            )
            .await;
            assert_eq!(st, 200, "callback failed: {login}");
            login
        }
    };

    // 5. Login #1: Alice is a Site A DESIGNER (no QUALITY_APPROVER group).
    let login1 = oidc_login(vec!["grp-site-a-designer", "grp-line-a1-op"]).await;
    let tok1 = login1["session"]["token"]
        .as_str()
        .expect("tok1")
        .to_owned();
    assert_eq!(
        login1["effective_assignments"]
            .as_array()
            .expect("arr")
            .len(),
        2
    );

    // Non-admin OIDC user must be blocked from mutating SSO providers.
    let (st, _) = http_json(
        addr,
        "GET",
        &format!("/api/v1/tenants/{tenant_id}/sso/providers"),
        Some(&tok1),
        None,
    )
    .await;
    assert_eq!(st, 403);

    // Alice (DESIGNER) creates a template on Site A, pushes a commit, and submits to QA_REVIEW.
    let (st, tpl_a) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/templates"),
        Some(&tok1),
        Some(&json!({
            "site_id": site_a_id,
            "slug": "blister-label-a",
            "name": "Blister Label A"
        })),
    )
    .await;
    assert_eq!(st, 201, "create template failed: {tpl_a}");
    let tpl_a_id = tpl_a["id"].as_str().expect("tpl_a_id").to_owned();

    let ir_a = "{\"schema\":\"zetik-ir-v1\",\"label\":\"site-a\"}";
    let (st, commit_a) = http_json(
        addr,
        "POST",
        &format!("/api/v1/templates/{tpl_a_id}/commits"),
        Some(&tok1),
        Some(&json!({
            "ir_payload": ir_a,
            "commit_message": "Initial draft"
        })),
    )
    .await;
    assert_eq!(st, 201, "create commit failed: {commit_a}");
    let commit_a_id = commit_a["id"].as_str().expect("commit_a_id").to_owned();

    let (st, _) = http_json(
        addr,
        "POST",
        &format!("/api/v1/template-commits/{commit_a_id}/transition"),
        Some(&tok1),
        Some(&json!({"target_state": "QA_REVIEW"})),
    )
    .await;
    assert_eq!(st, 200);

    // Alice WITHOUT QUALITY_APPROVER must be blocked (403) from approving!
    let (st, _) = http_json(
        addr,
        "POST",
        &format!("/api/v1/template-commits/{commit_a_id}/transition"),
        Some(&tok1),
        Some(&json!({"target_state": "APPROVED_PROD"})),
    )
    .await;
    assert_eq!(
        st, 403,
        "OIDC user without QUALITY_APPROVER group must be blocked from approving"
    );

    // Also create a Site B template in QA_REVIEW (via admin) to verify scope isolation.
    let (st, tpl_b) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/templates"),
        Some(&admin_tok),
        Some(&json!({
            "site_id": site_b_id,
            "slug": "pallet-label-b",
            "name": "Pallet Label B"
        })),
    )
    .await;
    assert_eq!(st, 201);
    let tpl_b_id = tpl_b["id"].as_str().expect("tpl_b_id").to_owned();
    let ir_b = "{\"schema\":\"zetik-ir-v1\",\"label\":\"site-b\"}";
    let (st, commit_b) = http_json(
        addr,
        "POST",
        &format!("/api/v1/templates/{tpl_b_id}/commits"),
        Some(&admin_tok),
        Some(&json!({
            "ir_payload": ir_b,
            "commit_message": "Site B draft"
        })),
    )
    .await;
    assert_eq!(st, 201);
    let commit_b_id = commit_b["id"].as_str().expect("commit_b_id").to_owned();
    let (st, _) = http_json(
        addr,
        "POST",
        &format!("/api/v1/template-commits/{commit_b_id}/transition"),
        Some(&admin_tok),
        Some(&json!({"target_state": "QA_REVIEW"})),
    )
    .await;
    assert_eq!(st, 200);

    // 6. Login #2: Alice is promoted in IdP to Site A QUALITY_APPROVER (DESIGNER removed).
    let login2 = oidc_login(vec!["grp-site-a-qa"]).await;
    let tok2 = login2["session"]["token"]
        .as_str()
        .expect("tok2")
        .to_owned();
    let assigns2 = login2["effective_assignments"].as_array().expect("arr");
    assert_eq!(assigns2.len(), 1);
    assert_eq!(assigns2[0]["role"], json!("QUALITY_APPROVER"));
    assert_eq!(assigns2[0]["scope_id"], json!(site_a_id));

    // Alice now holds QUALITY_APPROVER on Site A, but she authored commit A: Four-Eyes
    // separation forbids signing her own commit even with a complete governed request.
    let (st, self_approval) = http_json(
        addr,
        "POST",
        &format!("/api/v1/template-commits/{commit_a_id}/transition"),
        Some(&tok2),
        Some(&json!({
            "target_state": "APPROVED_PROD",
            "reason": "QA verified against OQ protocol",
            "signature_meaning": "APPROVED_FOR_PRODUCTION",
            "reauth_token": "zreauth_not-checked-before-four-eyes"
        })),
    )
    .await;
    assert_eq!(
        st, 403,
        "the author must not approve its own commit: {self_approval}"
    );

    // Alice is still blocked from approving Site B commit (outside mapped scope).
    let (st, _) = http_json(
        addr,
        "POST",
        &format!("/api/v1/template-commits/{commit_b_id}/transition"),
        Some(&tok2),
        Some(&json!({"target_state": "APPROVED_PROD"})),
    )
    .await;
    assert_eq!(st, 403);

    // 7. Login #3: Site move — Alice moves to Site B QUALITY_APPROVER (Site A revoked).
    let login3 = oidc_login(vec!["grp-site-b-qa"]).await;
    let tok3 = login3["session"]["token"]
        .as_str()
        .expect("tok3")
        .to_owned();

    // A governed approval without a step-up token is rejected with 401.
    let approval_body = |token: Option<&str>| {
        json!({
            "target_state": "APPROVED_PROD",
            "reason": "QA verified against OQ protocol",
            "signature_meaning": "APPROVED_FOR_PRODUCTION",
            "reauth_token": token
        })
    };
    let (st, _) = http_json(
        addr,
        "POST",
        &format!("/api/v1/template-commits/{commit_b_id}/transition"),
        Some(&tok3),
        Some(&approval_body(None)),
    )
    .await;
    assert_eq!(st, 401, "approval without a step-up token must be rejected");

    // An IdP that reuses an old SSO session (stale auth_time) does not count as step-up.
    let (st, stale) = oidc_step_up(
        addr,
        &idp,
        &provider_id,
        &tok3,
        &commit_b_id,
        &["grp-site-b-qa"],
        IdpFaultMode::StaleAuthTime,
    )
    .await;
    assert_eq!(st, 401, "stale auth_time must be rejected: {stale}");

    // A fresh OIDC re-authentication issues a single-use token bound to commit B.
    let (st, step_up) = oidc_step_up(
        addr,
        &idp,
        &provider_id,
        &tok3,
        &commit_b_id,
        &["grp-site-b-qa"],
        IdpFaultMode::Normal,
    )
    .await;
    assert_eq!(st, 200, "OIDC step-up failed: {step_up}");
    assert_eq!(step_up["reauth_method"], json!("OIDC"));
    let reauth_token = step_up["reauth_token"]
        .as_str()
        .expect("reauth_token")
        .to_owned();

    let (st, approved_b) = http_json(
        addr,
        "POST",
        &format!("/api/v1/template-commits/{commit_b_id}/transition"),
        Some(&tok3),
        Some(&approval_body(Some(&reauth_token))),
    )
    .await;
    assert_eq!(
        st, 200,
        "Site B QUALITY_APPROVER should succeed: {approved_b}"
    );
    assert_eq!(approved_b["lifecycle_state"], json!("APPROVED_PROD"));

    // 8. Login #4: Offboarding — Alice has zero IdP groups; all SSO assignments are revoked.
    let login4 = oidc_login(vec![]).await;
    let tok4 = login4["session"]["token"]
        .as_str()
        .expect("tok4")
        .to_owned();
    assert_eq!(
        login4["effective_assignments"]
            .as_array()
            .expect("arr")
            .as_slice(),
        &[] as &[Value]
    );
    let (st, _) = http_json(
        addr,
        "GET",
        &format!("/api/v1/sites/{site_b_id}"),
        Some(&tok4),
        None,
    )
    .await;
    assert_eq!(st, 403, "offboarded user must lose all access immediately");

    // 9. Break-glass admin remains independent of IdP availability.
    idp.shutdown().await;
    let (st, bg_login) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/login",
        None,
        Some(&json!({"username": "breakglass", "password": "UltraSecure#2026!"})),
    )
    .await;
    assert_eq!(st, 200, "break-glass login must work while IdP is down");
    let bg_tok = bg_login["token"].as_str().expect("bg_tok");
    let (st, ledger) = http_json(
        addr,
        "GET",
        "/api/v1/audit/ledger?limit=100",
        Some(bg_tok),
        None,
    )
    .await;
    assert_eq!(st, 200);
    let sso_events = ledger
        .as_array()
        .expect("ledger array")
        .iter()
        .filter(|e| e["event_type"] == json!("SSO_LOGIN_SUCCEEDED"))
        .count();
    assert_eq!(sso_events, 4, "all 4 OIDC logins must be audited");

    hub.shutdown().await;
}

#[tokio::test]
async fn oidc_negative_security_tests_reject_forgeries_and_tampering() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_and_login(addr, "bgadmin", "NegativeSec#2026!").await;

    let (st, tenant) = http_json(
        addr,
        "POST",
        "/api/v1/tenants",
        Some(&admin_tok),
        Some(&json!({"slug": "sec-tenant", "name": "Security Tenant"})),
    )
    .await;
    assert_eq!(st, 201);
    let tenant_id = tenant["id"].as_str().expect("tenant_id").to_owned();

    let idp = MockOidcIdp::start("zetik-sec-client", "sec-client-secret-xyz").await;
    let (st, provider) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sso/providers"),
        Some(&admin_tok),
        Some(&json!({
            "slug": "sec-oidc",
            "display_name": "Security OIDC",
            "provider_type": "OIDC",
            "client_secret": "sec-client-secret-xyz",
            "oidc": {
                "issuer": idp.issuer,
                "client_id": "zetik-sec-client",
                "authorization_endpoint": format!("{}/authorize", idp.issuer),
                "token_endpoint": format!("{}/token", idp.issuer),
                "jwks_uri": format!("{}/jwks.json", idp.issuer),
                "redirect_uri": "https://hub.sec.local/callback",
                "ca_pem": idp.ca_pem
            }
        })),
    )
    .await;
    assert_eq!(st, 201);
    let provider_id = provider["id"].as_str().expect("provider_id").to_owned();

    // 1. Mismatched state is rejected (401).
    let (st, authz) = http_json(
        addr,
        "POST",
        &format!("/api/v1/auth/sso/oidc/{provider_id}/authorize"),
        None,
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, 200);
    let (code, valid_state) = idp.issue_code_from_authorize_url(
        authz["authorization_url"].as_str().expect("url"),
        "sub-1",
        "bob",
        &[],
        IdpFaultMode::Normal,
    );
    let (st, _) = http_json(
        addr,
        "POST",
        &format!("/api/v1/auth/sso/oidc/{provider_id}/callback"),
        None,
        Some(&json!({"code": code, "state": "forged-state-value"})),
    )
    .await;
    assert_eq!(st, 401, "mismatched state must be rejected");

    // Valid callback succeeds once, then replay of the same state must be rejected (401).
    let (st, _) = http_json(
        addr,
        "POST",
        &format!("/api/v1/auth/sso/oidc/{provider_id}/callback"),
        None,
        Some(&json!({"code": code, "state": valid_state})),
    )
    .await;
    assert_eq!(st, 200);
    let (st, _) = http_json(
        addr,
        "POST",
        &format!("/api/v1/auth/sso/oidc/{provider_id}/callback"),
        None,
        Some(&json!({"code": code, "state": valid_state})),
    )
    .await;
    assert_eq!(st, 401, "replayed state must be rejected");

    // 2. All cryptographic and claim forgery fault modes must be rejected with 401.
    for (label, fault) in [
        ("tampered payload", IdpFaultMode::TamperPayload),
        ("tampered signature", IdpFaultMode::TamperSignature),
        ("mismatched nonce", IdpFaultMode::WrongNonce),
        ("expired token", IdpFaultMode::ExpiredToken),
        ("wrong issuer", IdpFaultMode::WrongIssuer),
        ("wrong audience", IdpFaultMode::WrongAudience),
        ("untrusted JWKS key", IdpFaultMode::UntrustedKey),
        ("invalid PKCE verifier", IdpFaultMode::RejectPkce),
    ] {
        let (st, authz) = http_json(
            addr,
            "POST",
            &format!("/api/v1/auth/sso/oidc/{provider_id}/authorize"),
            None,
            Some(&json!({})),
        )
        .await;
        assert_eq!(st, 200, "authorize for {label}");
        let (code, state) = idp.issue_code_from_authorize_url(
            authz["authorization_url"].as_str().expect("url"),
            "sub-attacker",
            "mallory",
            &["grp-admin"],
            fault,
        );
        let (st, body) = http_json(
            addr,
            "POST",
            &format!("/api/v1/auth/sso/oidc/{provider_id}/callback"),
            None,
            Some(&json!({"code": code, "state": state})),
        )
        .await;
        assert_eq!(
            st, 401,
            "negative security test `{label}` must be rejected with 401, got {st}: {body}"
        );
    }

    idp.shutdown().await;
    hub.shutdown().await;
}
