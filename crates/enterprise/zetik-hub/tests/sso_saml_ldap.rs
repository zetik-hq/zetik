//! End-to-end integration tests for Enterprise SSO SAML 2.0 (XML-DSig/C14N) and LDAP/AD (LDAPS/StartTLS).

#![expect(
    clippy::expect_used,
    reason = "integration tests assert setup, mock SAML IdP, mock LDAP servers, and security invariants"
)]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end SSO security test suites exercise full multi-step protocol flows"
)]
#![expect(
    clippy::similar_names,
    reason = "site_a/site_b and cert_a/cert_b fixtures intentionally mirror dual-site tests"
)]

use std::collections::HashMap;
use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, SanType, SigningKey};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_postgres::NoTls;
use tokio_rustls::TlsAcceptor;
use zetik_crypto::{Ed25519TlsKey, compute_sha256, compute_sha384};
use zetik_hub::{
    HubConfig, HubServer, HubServerHandle, HubStore, LDAP_STARTTLS_OID, MAX_LDAP_MESSAGE_BYTES,
    MAX_LDAP_PASSWORD_LEN, MAX_LDAP_USERNAME_LEN, MAX_SAML_RESPONSE_B64_BYTES, PgTlsMode,
};

const DEFAULT_PG17_URL: &str = "postgres://zetik:zetik@127.0.0.1:55432/zetik";

const NS_SAMLP: &str = "urn:oasis:names:tc:SAML:2.0:protocol";
const NS_SAML: &str = "urn:oasis:names:tc:SAML:2.0:assertion";
const NS_DS: &str = "http://www.w3.org/2000/09/xmldsig#";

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
        let db_name = format!("zetik_hub_saml_ldap_{suffix}");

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
        cfg.ca_master_key = Some([0x2C_u8; 32]);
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

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock after epoch")
        .as_secs()
}

fn format_utc_rfc3339(unix_secs: u64) -> String {
    let days_since_epoch = unix_secs / 86_400;
    let secs_of_day = unix_secs % 86_400;
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    let z = days_since_epoch.cast_signed() + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097).cast_unsigned();
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe.cast_signed() + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

// ---------------------------------------------------------------------------
// Mock SAML 2.0 IdP Fixture (Pure-Rust Ed25519 + Exc-C14N XML-DSig)
// ---------------------------------------------------------------------------

struct TestEd25519Signer {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
}

impl TestEd25519Signer {
    fn from_seed(seed: [u8; 32]) -> Self {
        let key = Ed25519TlsKey::from_seed(seed);
        let pub_bytes = key.public_key_bytes();
        Self { key, pub_bytes }
    }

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
    let b64 = BASE64_STANDARD.encode(der);
    let mut pem = String::from("-----BEGIN CERTIFICATE-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(chunk).expect("ascii base64"));
        pem.push('\n');
    }
    pem.push_str("-----END CERTIFICATE-----\n");
    pem
}

struct MockSamlIdp {
    signing_key: Ed25519TlsKey,
    cert_pem: String,
    idp_entity_id: String,
    sp_entity_id: String,
    acs_url: String,
}

impl MockSamlIdp {
    fn new(seed: [u8; 32], idp_entity_id: &str, sp_entity_id: &str, acs_url: &str) -> Self {
        let signer = TestEd25519Signer::from_seed(seed);
        let mut params =
            CertificateParams::new(vec!["idp.factory.example".to_owned()]).expect("cert params");
        params.serial_number = Some(rcgen::SerialNumber::from(seed[..8].to_vec()));
        let cert = params.self_signed(&signer).expect("self-sign IdP cert");
        Self {
            signing_key: signer.key,
            cert_pem: der_to_cert_pem(cert.der().as_ref()),
            idp_entity_id: idp_entity_id.to_owned(),
            sp_entity_id: sp_entity_id.to_owned(),
            acs_url: acs_url.to_owned(),
        }
    }

    /// Builds an Exc-C14N canonicalized `<saml:Assertion>` and embeds its enveloped `<ds:Signature>`.
    #[expect(
        clippy::too_many_arguments,
        reason = "test builder parameterizes assertion fields for positive and negative security cases"
    )]
    fn build_signed_assertion_response(
        &self,
        response_id: &str,
        assertion_id: &str,
        in_response_to: &str,
        name_id: &str,
        email: &str,
        display_name: &str,
        groups: &[&str],
        not_before: &str,
        not_on_or_after: &str,
        use_sha384: bool,
    ) -> String {
        let issue_instant = format_utc_rfc3339(unix_now_secs());
        let mut group_values = String::new();
        for g in groups {
            let _ = write!(
                &mut group_values,
                "<saml:AttributeValue>{g}</saml:AttributeValue>"
            );
        }

        // Canonical Exc-C14N form of <saml:Assertion> WITHOUT <ds:Signature>:
        // Attributes sorted lexicographically: ID, IssueInstant, Version.
        let assertion_open = format!(
            "<saml:Assertion xmlns:saml=\"{NS_SAML}\" ID=\"{assertion_id}\" IssueInstant=\"{issue_instant}\" Version=\"2.0\">"
        );
        let assertion_issuer = format!("<saml:Issuer>{}</saml:Issuer>", self.idp_entity_id);
        let assertion_rest = format!(
            "<saml:Subject>\
             <saml:NameID>{name_id}</saml:NameID>\
             <saml:SubjectConfirmation Method=\"urn:oasis:names:tc:SAML:2.0:cm:bearer\">\
             <saml:SubjectConfirmationData InResponseTo=\"{in_response_to}\" NotOnOrAfter=\"{not_on_or_after}\" Recipient=\"{}\"></saml:SubjectConfirmationData>\
             </saml:SubjectConfirmation>\
             </saml:Subject>\
             <saml:Conditions NotBefore=\"{not_before}\" NotOnOrAfter=\"{not_on_or_after}\">\
             <saml:AudienceRestriction><saml:Audience>{}</saml:Audience></saml:AudienceRestriction>\
             </saml:Conditions>\
             <saml:AuthnStatement AuthnInstant=\"{issue_instant}\">\
             <saml:AuthnContext><saml:AuthnContextClassRef>urn:oasis:names:tc:SAML:2.0:ac:classes:PasswordProtectedTransport</saml:AuthnContextClassRef></saml:AuthnContext>\
             </saml:AuthnStatement>\
             <saml:AttributeStatement>\
             <saml:Attribute Name=\"groups\">{group_values}</saml:Attribute>\
             <saml:Attribute Name=\"email\"><saml:AttributeValue>{email}</saml:AttributeValue></saml:Attribute>\
             <saml:Attribute Name=\"displayName\"><saml:AttributeValue>{display_name}</saml:AttributeValue></saml:Attribute>\
             </saml:AttributeStatement>\
             </saml:Assertion>",
            self.acs_url, self.sp_entity_id
        );

        let canonical_assertion = format!("{assertion_open}{assertion_issuer}{assertion_rest}");
        let sig_xml =
            self.build_enveloped_signature(assertion_id, &canonical_assertion, use_sha384);

        format!(
            "<samlp:Response xmlns:samlp=\"{NS_SAMLP}\" xmlns:saml=\"{NS_SAML}\" \
             Destination=\"{}\" ID=\"{response_id}\" InResponseTo=\"{in_response_to}\" \
             IssueInstant=\"{issue_instant}\" Version=\"2.0\">\
             <saml:Issuer>{}</saml:Issuer>\
             <samlp:Status><samlp:StatusCode Value=\"urn:oasis:names:tc:SAML:2.0:status:Success\"/></samlp:Status>\
             {assertion_open}{assertion_issuer}{sig_xml}{assertion_rest}\
             </samlp:Response>",
            self.acs_url, self.idp_entity_id
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "test builder parameterizes response-level SAML fixture fields"
    )]
    fn build_response_level_signed(
        &self,
        response_id: &str,
        assertion_id: &str,
        in_response_to: &str,
        name_id: &str,
        groups: &[&str],
        not_before: &str,
        not_on_or_after: &str,
    ) -> String {
        let issue_instant = format_utc_rfc3339(unix_now_secs());
        let mut group_values = String::new();
        for g in groups {
            let _ = write!(
                &mut group_values,
                "<saml:AttributeValue>{g}</saml:AttributeValue>"
            );
        }

        let resp_open = format!(
            "<samlp:Response xmlns:samlp=\"{NS_SAMLP}\" Destination=\"{}\" ID=\"{response_id}\" InResponseTo=\"{in_response_to}\" IssueInstant=\"{issue_instant}\" Version=\"2.0\">",
            self.acs_url
        );
        let resp_issuer = format!(
            "<saml:Issuer xmlns:saml=\"{NS_SAML}\">{}</saml:Issuer>",
            self.idp_entity_id
        );
        let resp_body = format!(
            "<samlp:Status><samlp:StatusCode Value=\"urn:oasis:names:tc:SAML:2.0:status:Success\"></samlp:StatusCode></samlp:Status>\
             <saml:Assertion xmlns:saml=\"{NS_SAML}\" ID=\"{assertion_id}\" IssueInstant=\"{issue_instant}\" Version=\"2.0\">\
             <saml:Issuer>{}</saml:Issuer>\
             <saml:Subject><saml:NameID>{name_id}</saml:NameID></saml:Subject>\
             <saml:Conditions NotBefore=\"{not_before}\" NotOnOrAfter=\"{not_on_or_after}\">\
             <saml:AudienceRestriction><saml:Audience>{}</saml:Audience></saml:AudienceRestriction>\
             </saml:Conditions>\
             <saml:AttributeStatement><saml:Attribute Name=\"groups\">{group_values}</saml:Attribute></saml:AttributeStatement>\
             </saml:Assertion>\
             </samlp:Response>",
            self.idp_entity_id, self.sp_entity_id
        );

        let canonical_resp = format!("{resp_open}{resp_issuer}{resp_body}");
        let sig_xml = self.build_enveloped_signature(response_id, &canonical_resp, false);
        format!("{resp_open}{resp_issuer}{sig_xml}{resp_body}")
    }

    fn build_enveloped_signature(
        &self,
        target_id: &str,
        canonical_target: &str,
        use_sha384: bool,
    ) -> String {
        let (digest_alg, digest_b64) = if use_sha384 {
            (
                "http://www.w3.org/2001/04/xmldsig-more#sha384",
                BASE64_STANDARD.encode(compute_sha384(canonical_target.as_bytes())),
            )
        } else {
            (
                "http://www.w3.org/2001/04/xmlenc#sha256",
                BASE64_STANDARD.encode(compute_sha256(canonical_target.as_bytes())),
            )
        };

        // Canonical Exc-C14N form of <ds:SignedInfo> (namespaces declared on SignedInfo itself).
        let canonical_signed_info = format!(
            "<ds:SignedInfo xmlns:ds=\"{NS_DS}\">\
             <ds:CanonicalizationMethod Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"></ds:CanonicalizationMethod>\
             <ds:SignatureMethod Algorithm=\"http://www.w3.org/2007/05/xmldsig-more#eddsa-ed25519\"></ds:SignatureMethod>\
             <ds:Reference URI=\"#{target_id}\">\
             <ds:Transforms>\
             <ds:Transform Algorithm=\"http://www.w3.org/2000/09/xmldsig#enveloped-signature\"></ds:Transform>\
             <ds:Transform Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"></ds:Transform>\
             </ds:Transforms>\
             <ds:DigestMethod Algorithm=\"{digest_alg}\"></ds:DigestMethod>\
             <ds:DigestValue>{digest_b64}</ds:DigestValue>\
             </ds:Reference>\
             </ds:SignedInfo>"
        );

        let sig_bytes = self.signing_key.sign_raw(canonical_signed_info.as_bytes());
        let sig_b64 = BASE64_STANDARD.encode(sig_bytes);

        format!(
            "<ds:Signature xmlns:ds=\"{NS_DS}\">{canonical_signed_info}<ds:SignatureValue>{sig_b64}</ds:SignatureValue></ds:Signature>"
        )
    }
}

// ---------------------------------------------------------------------------
// In-Process Mock LDAPv3 Server (LDAPS & StartTLS over rustls-pure)
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct MockLdapUser {
    dn: String,
    uid: String,
    password: String,
    email: String,
    display_name: String,
    groups: Vec<String>,
}

struct MockLdapState {
    service_bind_dn: String,
    service_bind_pw: String,
    users: HashMap<String, MockLdapUser>,
    oversized_response: bool,
}

struct MockLdapServer {
    addr: SocketAddr,
    ca_pem: String,
    state: Arc<Mutex<MockLdapState>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl MockLdapServer {
    async fn start(starttls_mode: bool, state: MockLdapState) -> Self {
        // Generate CA + leaf cert signed by CA for 127.0.0.1 using pure-Rust rcgen + Ed25519TlsKey.
        let ca_signer = TestEd25519Signer::generate();
        let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("CA params");
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.serial_number = Some(rcgen::SerialNumber::from(vec![0x01, 0x02, 0x03, 0x04]));
        let ca_cert = ca_params.self_signed(&ca_signer).expect("self-sign CA");
        let ca_issuer = Issuer::from_params(&ca_params, &ca_signer);

        let leaf_signer = TestEd25519Signer::generate();
        let mut leaf_params =
            CertificateParams::new(vec!["localhost".to_owned()]).expect("leaf params");
        leaf_params.serial_number = Some(rcgen::SerialNumber::from(vec![0x05, 0x06, 0x07, 0x08]));
        leaf_params
            .subject_alt_names
            .push(SanType::IpAddress(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        let leaf_cert = leaf_params
            .signed_by(&leaf_signer, &ca_issuer)
            .expect("sign LDAP server cert");

        let cert_chain = vec![CertificateDer::from(leaf_cert.der().to_vec())];
        let pkcs8 = leaf_signer.key.to_pkcs8_der();
        let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8.as_bytes().to_vec()));
        let server_cfg = ServerConfig::builder_with_provider(Arc::new(rustls_pure::provider()))
            .with_safe_default_protocol_versions()
            .expect("rustls versions")
            .with_no_client_auth()
            .with_single_cert(cert_chain, key_der)
            .expect("LDAP server TLS config");
        let acceptor = TlsAcceptor::from(Arc::new(server_cfg));

        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .expect("bind mock LDAP server");
        let addr = listener.local_addr().expect("mock LDAP local_addr");
        let shared = Arc::new(Mutex::new(state));
        let (tx, mut rx) = oneshot::channel::<()>();

        let shared_clone = Arc::clone(&shared);
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accept_res = listener.accept() => {
                        let Ok((mut tcp, _)) = accept_res else { break };
                        let acc = acceptor.clone();
                        let st = Arc::clone(&shared_clone);
                        tokio::spawn(async move {
                            if starttls_mode {
                                // Expect StartTLS ExtendedRequest first in cleartext.
                                let Ok(raw) = mock_read_ber(&mut tcp).await else { return };
                                let Ok((msg_id, op_tag, op_body)) = mock_parse_msg(&raw) else { return };
                                if op_tag != 0x77 {
                                    return;
                                }
                                let Ok((oid_tag, oid_bytes)) = mock_read_tlv(&mut op_body.as_slice()) else { return };
                                if oid_tag != 0x80 || oid_bytes != LDAP_STARTTLS_OID.as_bytes() {
                                    return;
                                }
                                let resp = mock_ldap_result(msg_id, 0x78, 0);
                                if tcp.write_all(&resp).await.is_err() {
                                    return;
                                }
                                let _ = tcp.flush().await;
                            }
                            let Ok(mut tls) = acc.accept(tcp).await else { return };
                            handle_mock_ldap_session(&mut tls, &st).await;
                        });
                    }
                }
            }
        });

        Self {
            addr,
            ca_pem: der_to_cert_pem(ca_cert.der().as_ref()),
            state: shared,
            shutdown_tx: Some(tx),
            task: Some(task),
        }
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

type MockLdapEntry = (String, Vec<(String, Vec<String>)>);

async fn handle_mock_ldap_session<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    state: &Arc<Mutex<MockLdapState>>,
) {
    loop {
        let Ok(raw) = mock_read_ber(stream).await else {
            break;
        };
        let Ok((msg_id, op_tag, op_body)) = mock_parse_msg(&raw) else {
            break;
        };

        let oversized = state.lock().expect("lock").oversized_response;
        if oversized {
            // Send a BER SEQUENCE header claiming MAX_LDAP_MESSAGE_BYTES + 1 bytes.
            let fake_len = u32::try_from(MAX_LDAP_MESSAGE_BYTES + 1).expect("fits u32");
            let mut hdr = vec![0x30_u8, 0x84];
            hdr.extend_from_slice(&fake_len.to_be_bytes());
            let _ = stream.write_all(&hdr).await;
            let _ = stream.flush().await;
            break;
        }

        match op_tag {
            0x60 => {
                // BindRequest: version INT, name OCTET STRING, [0] password
                let mut cur = op_body.as_slice();
                let Ok((_, _ver)) = mock_read_tlv(&mut cur) else {
                    break;
                };
                let Ok((_, dn_bytes)) = mock_read_tlv(&mut cur) else {
                    break;
                };
                let Ok((_, pw_bytes)) = mock_read_tlv(&mut cur) else {
                    break;
                };
                let dn = String::from_utf8_lossy(dn_bytes);
                let pw = String::from_utf8_lossy(pw_bytes);

                let ok = {
                    let st = state.lock().expect("lock");
                    if dn == st.service_bind_dn && pw == st.service_bind_pw {
                        true
                    } else {
                        st.users.values().any(|u| u.dn == dn && u.password == pw)
                    }
                };
                let code = if ok { 0 } else { 49 }; // 49 = invalidCredentials
                let resp = mock_ldap_result(msg_id, 0x61, code);
                if stream.write_all(&resp).await.is_err() {
                    break;
                }
            }
            0x63 => {
                // SearchRequest: baseObject, scope, deref, size, time, typesOnly, filter, attrs
                let mut cur = op_body.as_slice();
                let Ok((_, base_bytes)) = mock_read_tlv(&mut cur) else {
                    break;
                };
                let _ = mock_read_tlv(&mut cur); // scope
                let _ = mock_read_tlv(&mut cur); // deref
                let _ = mock_read_tlv(&mut cur); // size
                let _ = mock_read_tlv(&mut cur); // time
                let _ = mock_read_tlv(&mut cur); // typesOnly
                let Ok((filter_tag, filter_body)) = mock_read_tlv(&mut cur) else {
                    break;
                };
                let base_dn = String::from_utf8_lossy(base_bytes);
                let eq_pairs = extract_eq_pairs(filter_tag, filter_body);

                let entries_to_send: Vec<MockLdapEntry> = {
                    let st = state.lock().expect("lock");
                    if base_dn.contains("ou=groups") || eq_pairs.iter().any(|(k, _)| k == "member")
                    {
                        // Group search: find matching user by member=user_dn or memberUid=uid
                        let mut matched_groups = Vec::new();
                        for u in st.users.values() {
                            let is_match = eq_pairs.iter().any(|(k, v)| {
                                ((k == "member" || k == "uniqueMember") && v == &u.dn)
                                    || (k == "memberUid" && v == &u.uid)
                            });
                            if is_match {
                                for g in &u.groups {
                                    matched_groups.push((
                                        format!("cn={g},ou=groups,dc=factory,dc=example"),
                                        vec![("cn".to_owned(), vec![g.clone()])],
                                    ));
                                }
                            }
                        }
                        matched_groups
                    } else {
                        // User search: match uid=...
                        let mut matched_users = Vec::new();
                        for u in st.users.values() {
                            if eq_pairs.iter().any(|(k, v)| k == "uid" && v == &u.uid) {
                                matched_users.push((
                                    u.dn.clone(),
                                    vec![
                                        ("mail".to_owned(), vec![u.email.clone()]),
                                        ("displayName".to_owned(), vec![u.display_name.clone()]),
                                    ],
                                ));
                            }
                        }
                        matched_users
                    }
                };

                for (entry_dn, attrs) in entries_to_send {
                    let entry_msg = mock_search_entry(msg_id, &entry_dn, &attrs);
                    if stream.write_all(&entry_msg).await.is_err() {
                        return;
                    }
                }
                let done = mock_ldap_result(msg_id, 0x65, 0);
                if stream.write_all(&done).await.is_err() {
                    break;
                }
            }
            0x42 => {
                // UnbindRequest
                break;
            }
            _ => break,
        }
        let _ = stream.flush().await;
    }
}

fn extract_eq_pairs(tag: u8, body: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    match tag {
        0xA3 => {
            let mut cur = body;
            if let (Ok((_, attr)), Ok((_, val))) =
                (mock_read_tlv(&mut cur), mock_read_tlv(&mut cur))
            {
                out.push((
                    String::from_utf8_lossy(attr).into_owned(),
                    String::from_utf8_lossy(val).into_owned(),
                ));
            }
        }
        0xA0 | 0xA1 => {
            let mut cur = body;
            while !cur.is_empty() {
                if let Ok((ctag, cbody)) = mock_read_tlv(&mut cur) {
                    out.extend(extract_eq_pairs(ctag, cbody));
                } else {
                    break;
                }
            }
        }
        _ => {}
    }
    out
}

fn mock_ber_tlv(tag: u8, val: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(val.len() + 6);
    out.push(tag);
    if val.len() < 128 {
        out.push(u8::try_from(val.len()).expect("len < 128"));
    } else if val.len() < 256 {
        out.push(0x81);
        out.push(u8::try_from(val.len()).expect("len < 256"));
    } else {
        out.push(0x82);
        let l16 = u16::try_from(val.len()).expect("len < 65536");
        out.extend_from_slice(&l16.to_be_bytes());
    }
    out.extend_from_slice(val);
    out
}

fn mock_ldap_result(msg_id: i64, op_tag: u8, code: u8) -> Vec<u8> {
    let mut op_body = mock_ber_tlv(0x0A, &[code]);
    op_body.extend_from_slice(&mock_ber_tlv(0x04, b""));
    op_body.extend_from_slice(&mock_ber_tlv(0x04, b""));
    let op = mock_ber_tlv(op_tag, &op_body);
    let mut seq = mock_ber_tlv(0x02, &[u8::try_from(msg_id).expect("small msg_id")]);
    seq.extend_from_slice(&op);
    mock_ber_tlv(0x30, &seq)
}

fn mock_search_entry(msg_id: i64, dn: &str, attrs: &[(String, Vec<String>)]) -> Vec<u8> {
    let mut attrs_body = Vec::new();
    for (name, vals) in attrs {
        let mut set_body = Vec::new();
        for v in vals {
            set_body.extend_from_slice(&mock_ber_tlv(0x04, v.as_bytes()));
        }
        let mut partial = mock_ber_tlv(0x04, name.as_bytes());
        partial.extend_from_slice(&mock_ber_tlv(0x31, &set_body));
        attrs_body.extend_from_slice(&mock_ber_tlv(0x30, &partial));
    }
    let mut entry_body = mock_ber_tlv(0x04, dn.as_bytes());
    entry_body.extend_from_slice(&mock_ber_tlv(0x30, &attrs_body));
    let op = mock_ber_tlv(0x64, &entry_body);
    let mut seq = mock_ber_tlv(0x02, &[u8::try_from(msg_id).expect("small msg_id")]);
    seq.extend_from_slice(&op);
    mock_ber_tlv(0x30, &seq)
}

async fn mock_read_ber<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Vec<u8>, ()> {
    let mut hdr = [0_u8; 2];
    reader.read_exact(&mut hdr).await.map_err(|_| ())?;
    let mut out = vec![hdr[0], hdr[1]];
    let len = if (hdr[1] & 0x80) == 0 {
        usize::from(hdr[1])
    } else {
        let n = usize::from(hdr[1] & 0x7F);
        let mut lb = vec![0_u8; n];
        reader.read_exact(&mut lb).await.map_err(|_| ())?;
        out.extend_from_slice(&lb);
        let mut v = 0_usize;
        for b in lb {
            v = (v << 8) | usize::from(b);
        }
        v
    };
    let start = out.len();
    out.resize(start + len, 0);
    reader.read_exact(&mut out[start..]).await.map_err(|_| ())?;
    Ok(out)
}

fn mock_read_tlv<'a>(cur: &mut &'a [u8]) -> Result<(u8, &'a [u8]), ()> {
    let (&tag, rest) = cur.split_first().ok_or(())?;
    let (&fl, mut after) = rest.split_first().ok_or(())?;
    let len = if (fl & 0x80) == 0 {
        usize::from(fl)
    } else {
        let n = usize::from(fl & 0x7F);
        if after.len() < n {
            return Err(());
        }
        let (lb, tail) = after.split_at(n);
        let mut v = 0_usize;
        for &b in lb {
            v = (v << 8) | usize::from(b);
        }
        after = tail;
        v
    };
    if after.len() < len {
        return Err(());
    }
    let (val, rem) = after.split_at(len);
    *cur = rem;
    Ok((tag, val))
}

fn mock_parse_msg(raw: &[u8]) -> Result<(i64, u8, Vec<u8>), ()> {
    let mut outer = raw;
    let (_, seq) = mock_read_tlv(&mut outer)?;
    let mut cur = seq;
    let (_, id_b) = mock_read_tlv(&mut cur)?;
    let mut id = 0_i64;
    for &b in id_b {
        id = (id << 8) | i64::from(b);
    }
    let (op_tag, op_body) = mock_read_tlv(&mut cur)?;
    Ok((id, op_tag, op_body.to_vec()))
}

// ---------------------------------------------------------------------------
// SAML 2.0 Integration Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn saml2_sp_initiated_login_verifies_xmldsig_c14n_and_reconciles_rbac() {
    let hub = TestHub::start().await;
    let admin_tok =
        bootstrap_and_login(hub.addr(), "root_admin", "SuperSecretBreakGlass!2026").await;

    // Create tenant, site A, site B, line A1.
    let (st, tenant) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/tenants",
        Some(&admin_tok),
        Some(&json!({"slug": "pharma-corp", "name": "Pharma Corp"})),
    )
    .await;
    assert_eq!(st, 201);
    let tenant_id = tenant["id"].as_str().expect("tenant id");

    let (st, site_a) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin_tok),
        Some(&json!({"slug": "lyon", "name": "Lyon Plant"})),
    )
    .await;
    assert_eq!(st, 201);
    let site_a_id = site_a["id"].as_str().expect("site A id");

    let (st, site_b) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin_tok),
        Some(&json!({"slug": "basel", "name": "Basel Plant"})),
    )
    .await;
    assert_eq!(st, 201);
    let site_b_id = site_b["id"].as_str().expect("site B id");

    let (st, line_a1) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/sites/{site_a_id}/lines"),
        Some(&admin_tok),
        Some(&json!({"slug": "line-1", "name": "Packaging Line 1"})),
    )
    .await;
    assert_eq!(st, 201);
    let line_a1_id = line_a1["id"].as_str().expect("line A1 id");

    let idp_primary = MockSamlIdp::new(
        [0x11_u8; 32],
        "https://idp.pharma.example/saml",
        "https://hub.zetik.example/sp",
        "https://hub.zetik.example/api/v1/auth/sso/saml/acs",
    );
    let idp_rollover = MockSamlIdp::new(
        [0x22_u8; 32],
        "https://idp.pharma.example/saml",
        "https://hub.zetik.example/sp",
        "https://hub.zetik.example/api/v1/auth/sso/saml/acs",
    );

    // Register SAML2 provider with two certificates (rollover support).
    let (st, prov) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sso/providers"),
        Some(&admin_tok),
        Some(&json!({
            "slug": "adfs-saml",
            "display_name": "Corporate SAML 2.0",
            "provider_type": "SAML2",
            "saml2": {
                "sp_entity_id": idp_primary.sp_entity_id,
                "acs_url": idp_primary.acs_url,
                "idp_entity_id": idp_primary.idp_entity_id,
                "idp_sso_url": "https://idp.pharma.example/sso",
                "idp_certificates_pem": [idp_primary.cert_pem, idp_rollover.cert_pem],
                "groups_attribute": "groups",
                "email_attribute": "email",
                "display_name_attribute": "displayName"
            }
        })),
    )
    .await;
    assert_eq!(st, 201, "create SAML2 provider: {prov}");
    let provider_id = prov["id"].as_str().expect("provider id");

    // Map IdP groups to RBAC scopes.
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/sso/providers/{provider_id}/group-mappings"),
        Some(&admin_tok),
        Some(&json!({
            "idp_group": "lyon-qa-approvers",
            "role": "QUALITY_APPROVER",
            "scope_type": "SITE",
            "scope_id": site_a_id
        })),
    )
    .await;
    assert_eq!(st, 201);

    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/sso/providers/{provider_id}/group-mappings"),
        Some(&admin_tok),
        Some(&json!({
            "idp_group": "lyon-line1-operators",
            "role": "OPERATOR",
            "scope_type": "LINE",
            "scope_id": line_a1_id
        })),
    )
    .await;
    assert_eq!(st, 201);

    // 1. SP-initiated AuthnRequest generation.
    let (st, init) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/authorize"),
        None,
        Some(&json!({"relay_state": "/sites/lyon"})),
    )
    .await;
    assert_eq!(st, 200, "SAML authorize: {init}");
    let request_id = init["request_id"].as_str().expect("request_id");
    let authn_xml = init["authn_request_xml"]
        .as_str()
        .expect("authn_request_xml");
    assert!(authn_xml.contains(&format!("ID=\"{request_id}\"")));
    assert!(authn_xml.contains("AssertionConsumerServiceURL="));
    assert!(authn_xml.contains(&idp_primary.sp_entity_id));

    // 2. Complete ACS with signed Assertion (SHA-256 + Ed25519).
    let now = unix_now_secs();
    let nb = format_utc_rfc3339(now.saturating_sub(10));
    let nooa = format_utc_rfc3339(now + 300);
    let saml_xml = idp_primary.build_signed_assertion_response(
        "_resp_001",
        "_assert_001",
        request_id,
        "claire.martin",
        "claire.martin@pharma.example",
        "Claire Martin",
        &["lyon-qa-approvers"],
        &nb,
        &nooa,
        false,
    );
    let (st, login) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({
            "saml_response": BASE64_STANDARD.encode(saml_xml.as_bytes()),
            "relay_state": "/sites/lyon"
        })),
    )
    .await;
    assert_eq!(st, 200, "SAML ACS login should succeed: {login}");
    let sso_tok = login["session"]["token"].as_str().expect("session token");
    assert_eq!(login["user"]["email"], "claire.martin@pharma.example");
    assert_eq!(
        login["effective_assignments"]
            .as_array()
            .expect("arr")
            .len(),
        1
    );
    assert_eq!(
        login["effective_assignments"][0]["role"],
        "QUALITY_APPROVER"
    );
    assert_eq!(login["effective_assignments"][0]["scope_id"], site_a_id);

    // Verify RBAC enforcement: Claire can read Site A, denied on Site B.
    let (st_a, _) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/sites/{site_a_id}"),
        Some(sso_tok),
        None,
    )
    .await;
    assert_eq!(st_a, 200);
    let (st_b, _) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/sites/{site_b_id}"),
        Some(sso_tok),
        None,
    )
    .await;
    assert_eq!(st_b, 403);

    // 3. Re-login using rollover certificate + SHA-384 digest + changed group (dynamic RBAC revocation).
    let (st, init2) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/authorize"),
        None,
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, 200);
    let req2 = init2["request_id"].as_str().expect("req2");
    let saml_xml2 = idp_rollover.build_signed_assertion_response(
        "_resp_002",
        "_assert_002",
        req2,
        "claire.martin",
        "claire.martin@pharma.example",
        "Claire Martin",
        &["lyon-line1-operators"],
        &nb,
        &nooa,
        true,
    );
    let (st, login2) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(saml_xml2.as_bytes())})),
    )
    .await;
    assert_eq!(st, 200, "rollover cert + SHA-384 login: {login2}");
    assert_eq!(
        login2["effective_assignments"]
            .as_array()
            .expect("arr")
            .len(),
        1
    );
    assert_eq!(login2["effective_assignments"][0]["role"], "OPERATOR");
    assert_eq!(login2["effective_assignments"][0]["scope_id"], line_a1_id);

    // 4. Response-level signature also verifies cleanly.
    let (st, init3) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/authorize"),
        None,
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, 200);
    let req3 = init3["request_id"].as_str().expect("req3");
    let resp_signed = idp_primary.build_response_level_signed(
        "_resp_003",
        "_assert_003",
        req3,
        "claire.martin",
        &["lyon-qa-approvers"],
        &nb,
        &nooa,
    );
    let (st, login3) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(resp_signed.as_bytes())})),
    )
    .await;
    assert_eq!(st, 200, "response-level signature should succeed: {login3}");

    // 5. Four-Eyes step-up: ForceAuthn re-prompt bound to the signed-in user and commit.
    let target = json!({
        "commit_id": "tc_saml_step_up",
        "target_kind": "TEMPLATE_COMMIT",
        "target_state": "APPROVED_PROD"
    });
    let (st, step_up) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/reauth/saml/{provider_id}/begin"),
        Some(sso_tok),
        Some(&target),
    )
    .await;
    assert_eq!(st, 200, "SAML step-up begin: {step_up}");
    let step_up_req = step_up["request_id"].as_str().expect("step-up request_id");
    assert!(
        step_up["authn_request_xml"]
            .as_str()
            .expect("step-up authn_request_xml")
            .contains("ForceAuthn=\"true\""),
        "step-up AuthnRequest must force re-authentication"
    );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/reauth/saml/{provider_id}/begin"),
        None,
        Some(&target),
    )
    .await;
    assert_eq!(st, 401, "step-up requires an authenticated session");

    let step_up_xml = idp_primary.build_signed_assertion_response(
        "_resp_step_up",
        "_assert_step_up",
        step_up_req,
        "claire.martin",
        "claire.martin@pharma.example",
        "Claire Martin",
        &["lyon-qa-approvers"],
        &nb,
        &nooa,
        false,
    );
    let step_up_body = json!({"saml_response": BASE64_STANDARD.encode(step_up_xml.as_bytes())});
    let (st, token) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/reauth/saml/{provider_id}/complete"),
        Some(sso_tok),
        Some(&step_up_body),
    )
    .await;
    assert_eq!(st, 200, "SAML step-up complete: {token}");
    assert_eq!(token["reauth_method"], "SAML");
    assert!(
        token["reauth_token"]
            .as_str()
            .is_some_and(|t| !t.is_empty())
    );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/reauth/saml/{provider_id}/complete"),
        Some(sso_tok),
        Some(&step_up_body),
    )
    .await;
    assert_eq!(st, 401, "a replayed step-up assertion must be rejected");

    hub.shutdown().await;
}

#[tokio::test]
async fn saml2_negative_security_tests_reject_xxe_xsw_comments_expiry_and_replay() {
    let hub = TestHub::start().await;
    let admin_tok =
        bootstrap_and_login(hub.addr(), "sec_admin", "SuperSecretBreakGlass!2026").await;

    let (st, tenant) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/tenants",
        Some(&admin_tok),
        Some(&json!({"slug": "sec-tenant", "name": "Security Tenant"})),
    )
    .await;
    assert_eq!(st, 201);
    let tenant_id = tenant["id"].as_str().expect("tenant id");

    let idp = MockSamlIdp::new(
        [0x33_u8; 32],
        "https://idp.sec.example/saml",
        "https://hub.zetik.example/sp",
        "https://hub.zetik.example/api/v1/auth/sso/saml/acs",
    );
    let rogue_idp = MockSamlIdp::new(
        [0x99_u8; 32],
        "https://idp.sec.example/saml",
        "https://hub.zetik.example/sp",
        "https://hub.zetik.example/api/v1/auth/sso/saml/acs",
    );

    let (st, prov) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sso/providers"),
        Some(&admin_tok),
        Some(&json!({
            "slug": "sec-saml",
            "display_name": "Hardened SAML",
            "provider_type": "SAML2",
            "saml2": {
                "sp_entity_id": idp.sp_entity_id,
                "acs_url": idp.acs_url,
                "idp_entity_id": idp.idp_entity_id,
                "idp_sso_url": "https://idp.sec.example/sso",
                "idp_certificates_pem": [idp.cert_pem]
            }
        })),
    )
    .await;
    assert_eq!(st, 201);
    let provider_id = prov["id"].as_str().expect("provider id");

    let now = unix_now_secs();
    let nb = format_utc_rfc3339(now.saturating_sub(10));
    let nooa = format_utc_rfc3339(now + 300);

    // Helper to mint a fresh AuthnRequest ID for each negative vector.
    let mint_req = || async {
        let (s, v) = http_json(
            hub.addr(),
            "POST",
            &format!("/api/v1/auth/sso/saml/{provider_id}/authorize"),
            None,
            Some(&json!({})),
        )
        .await;
        assert_eq!(s, 200);
        v["request_id"].as_str().expect("req id").to_owned()
    };

    // 1. DTD / XXE payload rejected.
    let req1 = mint_req().await;
    let valid_xml = idp.build_signed_assertion_response(
        "_r_xxe",
        "_a_xxe",
        &req1,
        "alice",
        "alice@sec.example",
        "Alice",
        &[],
        &nb,
        &nooa,
        false,
    );
    let xxe_xml = format!(
        "<!DOCTYPE samlp:Response [ <!ENTITY xxe SYSTEM \"file:///etc/passwd\"> ]>{valid_xml}"
    );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(xxe_xml.as_bytes())})),
    )
    .await;
    assert_eq!(st, 401, "DTD/XXE payload must be rejected");

    // 2. XSW: unsigned injected second assertion must be rejected.
    let req2 = mint_req().await;
    let valid_for_xsw = idp.build_signed_assertion_response(
        "_r_xsw",
        "_a_xsw_real",
        &req2,
        "alice",
        "alice@sec.example",
        "Alice",
        &[],
        &nb,
        &nooa,
        false,
    );
    let unsigned_evil = format!(
        "<saml:Assertion xmlns:saml=\"{NS_SAML}\" ID=\"_a_xsw_evil\" IssueInstant=\"{nb}\" Version=\"2.0\">\
         <saml:Issuer>{}</saml:Issuer>\
         <saml:Subject><saml:NameID>superadmin</saml:NameID></saml:Subject>\
         <saml:Conditions NotBefore=\"{nb}\" NotOnOrAfter=\"{nooa}\">\
         <saml:AudienceRestriction><saml:Audience>{}</saml:Audience></saml:AudienceRestriction>\
         </saml:Conditions>\
         </saml:Assertion>",
        idp.idp_entity_id, idp.sp_entity_id
    );
    let xsw_injected = valid_for_xsw.replace(
        "</samlp:Response>",
        &format!("{unsigned_evil}</samlp:Response>"),
    );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(xsw_injected.as_bytes())})),
    )
    .await;
    assert_eq!(
        st, 401,
        "unsigned injected assertion (XSW) must be rejected"
    );

    // 3. XSW: duplicate element ID attribute must be rejected.
    let req3 = mint_req().await;
    let valid_dup = idp.build_signed_assertion_response(
        "_r_dup",
        "_a_dup",
        &req3,
        "alice",
        "alice@sec.example",
        "Alice",
        &[],
        &nb,
        &nooa,
        false,
    );
    let dup_id_xml = valid_dup.replace(
        "<samlp:Status>",
        "<samlp:Extensions ID=\"_a_dup\"/><samlp:Status>",
    );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(dup_id_xml.as_bytes())})),
    )
    .await;
    assert_eq!(st, 401, "duplicate XML ID attribute must be rejected");

    // 4. Comment-splitting trick inside NameID (CVE-2017-11427 class) must be rejected.
    let req4 = mint_req().await;
    let comment_split = idp.build_signed_assertion_response(
        "_r_cmt",
        "_a_cmt",
        &req4,
        "admin<!--split-->@evil.example",
        "admin@evil.example",
        "Admin",
        &[],
        &nb,
        &nooa,
        false,
    );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(comment_split.as_bytes())})),
    )
    .await;
    assert_eq!(st, 401, "comment-splitting in NameID must be rejected");

    // 5. Tampered assertion body (1-char modification after signing) must fail digest/signature.
    let req5 = mint_req().await;
    let tampered = idp
        .build_signed_assertion_response(
            "_r_tmp",
            "_a_tmp",
            &req5,
            "alice",
            "alice@sec.example",
            "Alice",
            &[],
            &nb,
            &nooa,
            false,
        )
        .replace(
            "<saml:NameID>alice</saml:NameID>",
            "<saml:NameID>admin</saml:NameID>",
        );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(tampered.as_bytes())})),
    )
    .await;
    assert_eq!(st, 401, "tampered assertion must be rejected");

    // 6. Signed by untrusted/rogue IdP key must be rejected.
    let req6 = mint_req().await;
    let rogue_xml = rogue_idp.build_signed_assertion_response(
        "_r_rogue",
        "_a_rogue",
        &req6,
        "alice",
        "alice@sec.example",
        "Alice",
        &[],
        &nb,
        &nooa,
        false,
    );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(rogue_xml.as_bytes())})),
    )
    .await;
    assert_eq!(st, 401, "rogue IdP signature must be rejected");

    // 7. Expired assertion (NotOnOrAfter in the past) must be rejected.
    let req7 = mint_req().await;
    let past_nb = format_utc_rfc3339(now.saturating_sub(600));
    let past_nooa = format_utc_rfc3339(now.saturating_sub(120));
    let expired_xml = idp.build_signed_assertion_response(
        "_r_exp",
        "_a_exp",
        &req7,
        "alice",
        "alice@sec.example",
        "Alice",
        &[],
        &past_nb,
        &past_nooa,
        false,
    );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(expired_xml.as_bytes())})),
    )
    .await;
    assert_eq!(st, 401, "expired SAML assertion must be rejected");

    // 8. Replayed assertion ID (even with a fresh InResponseTo) must be rejected.
    let req8a = mint_req().await;
    let replay_xml_a = idp.build_signed_assertion_response(
        "_r_rep_a",
        "_a_replay_id",
        &req8a,
        "alice",
        "alice@sec.example",
        "Alice",
        &[],
        &nb,
        &nooa,
        false,
    );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(replay_xml_a.as_bytes())})),
    )
    .await;
    assert_eq!(st, 200, "first use of assertion ID should succeed");

    // Exact replay (same InResponseTo + same Assertion ID) -> 401.
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(replay_xml_a.as_bytes())})),
    )
    .await;
    assert_eq!(st, 401, "exact SAML replay must be rejected");

    // Fresh InResponseTo with reused Assertion ID -> 401.
    let req8b = mint_req().await;
    let replay_xml_b = idp.build_signed_assertion_response(
        "_r_rep_b",
        "_a_replay_id",
        &req8b,
        "alice",
        "alice@sec.example",
        "Alice",
        &[],
        &nb,
        &nooa,
        false,
    );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": BASE64_STANDARD.encode(replay_xml_b.as_bytes())})),
    )
    .await;
    assert_eq!(
        st, 401,
        "replayed assertion ID with fresh InResponseTo must be rejected"
    );

    // 9. Over-cap Base64 SAMLResponse (MAX_SAML_RESPONSE_B64_BYTES + 1) -> 400 Bad Request.
    let oversized_b64 = "A".repeat(MAX_SAML_RESPONSE_B64_BYTES + 1);
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/saml/{provider_id}/acs"),
        None,
        Some(&json!({"saml_response": oversized_b64})),
    )
    .await;
    assert_eq!(st, 400, "oversized SAMLResponse must be rejected with 400");

    hub.shutdown().await;
}

// ---------------------------------------------------------------------------
// LDAP / Active Directory Integration Tests (LDAPS & StartTLS via rustls-pure)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ldap_ldaps_and_starttls_bind_group_lookup_and_negative_security_tests() {
    let hub = TestHub::start().await;
    let admin_tok =
        bootstrap_and_login(hub.addr(), "ldap_admin", "SuperSecretBreakGlass!2026").await;

    let (st, tenant) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/tenants",
        Some(&admin_tok),
        Some(&json!({"slug": "auto-corp", "name": "Auto Corp"})),
    )
    .await;
    assert_eq!(st, 201);
    let tenant_id = tenant["id"].as_str().expect("tenant id");

    let (st, site_a) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin_tok),
        Some(&json!({"slug": "munich", "name": "Munich Plant"})),
    )
    .await;
    assert_eq!(st, 201);
    let site_a_id = site_a["id"].as_str().expect("site A id");

    let mut users = HashMap::new();
    users.insert(
        "jdoe".to_owned(),
        MockLdapUser {
            dn: "uid=jdoe,ou=users,dc=factory,dc=example".to_owned(),
            uid: "jdoe".to_owned(),
            password: "CorrectHorseBatteryStaple!42".to_owned(),
            email: "jdoe@auto.example".to_owned(),
            display_name: "Jane Doe".to_owned(),
            groups: vec!["munich-site-admins".to_owned()],
        },
    );

    // 1. Start mock LDAPS server (implicit TLS via rustls-pure).
    let ldaps_server = MockLdapServer::start(
        false,
        MockLdapState {
            service_bind_dn: "cn=svc-zetik,ou=services,dc=factory,dc=example".to_owned(),
            service_bind_pw: "ServiceBindSecret!99".to_owned(),
            users: users.clone(),
            oversized_response: false,
        },
    )
    .await;

    let (st, ldaps_prov) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sso/providers"),
        Some(&admin_tok),
        Some(&json!({
            "slug": "ad-ldaps",
            "display_name": "Active Directory LDAPS",
            "provider_type": "LDAP",
            "client_secret": "ServiceBindSecret!99",
            "ldap": {
                "host": "127.0.0.1",
                "port": ldaps_server.addr.port(),
                "tls_mode": "LDAPS",
                "ca_pem": ldaps_server.ca_pem,
                "base_dn": "dc=factory,dc=example",
                "bind_dn": "cn=svc-zetik,ou=services,dc=factory,dc=example",
                "group_search_base_dn": "ou=groups,dc=factory,dc=example"
            }
        })),
    )
    .await;
    assert_eq!(st, 201, "create LDAPS provider: {ldaps_prov}");
    let ldaps_pid = ldaps_prov["id"].as_str().expect("ldaps provider id");

    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/sso/providers/{ldaps_pid}/group-mappings"),
        Some(&admin_tok),
        Some(&json!({
            "idp_group": "munich-site-admins",
            "role": "SITE_ADMIN",
            "scope_type": "SITE",
            "scope_id": site_a_id
        })),
    )
    .await;
    assert_eq!(st, 201);

    // Positive LDAPS login -> SITE_ADMIN on Munich Plant.
    let (st, login) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/ldap/{ldaps_pid}/login"),
        None,
        Some(&json!({
            "username": "jdoe",
            "password": "CorrectHorseBatteryStaple!42"
        })),
    )
    .await;
    assert_eq!(st, 200, "LDAPS login should succeed: {login}");
    assert_eq!(login["user"]["email"], "jdoe@auto.example");
    assert_eq!(login["effective_assignments"][0]["role"], "SITE_ADMIN");
    assert_eq!(login["effective_assignments"][0]["scope_id"], site_a_id);
    let jdoe_tok = login["session"]["token"].as_str().expect("jdoe token");

    let (st_site, _) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/sites/{site_a_id}"),
        Some(jdoe_tok),
        None,
    )
    .await;
    assert_eq!(st_site, 200);

    // Negative: invalid password -> 401.
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/ldap/{ldaps_pid}/login"),
        None,
        Some(&json!({"username": "jdoe", "password": "WrongPassword!"})),
    )
    .await;
    assert_eq!(st, 401, "wrong LDAP password must return 401");

    // Four-Eyes step-up: a fresh directory re-bind issues a token bound to the session user.
    let step_up = |password: &str| {
        json!({
            "commit_id": "tc_ldap_step_up",
            "target_kind": "TEMPLATE_COMMIT",
            "target_state": "APPROVED_PROD",
            "username": "jdoe",
            "password": password
        })
    };
    let reauth_path = format!("/api/v1/reauth/ldap/{ldaps_pid}");
    let (st, token) = http_json(
        hub.addr(),
        "POST",
        &reauth_path,
        Some(jdoe_tok),
        Some(&step_up("CorrectHorseBatteryStaple!42")),
    )
    .await;
    assert_eq!(st, 200, "LDAP re-bind step-up: {token}");
    assert_eq!(token["reauth_method"], "LDAP");
    assert!(
        token["reauth_token"]
            .as_str()
            .is_some_and(|t| !t.is_empty())
    );
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &reauth_path,
        Some(jdoe_tok),
        Some(&step_up("WrongPassword!")),
    )
    .await;
    assert_eq!(st, 401, "a failed LDAP re-bind must not issue a token");
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &reauth_path,
        Some(&admin_tok),
        Some(&step_up("CorrectHorseBatteryStaple!42")),
    )
    .await;
    assert_eq!(
        st, 401,
        "another user's directory credentials must not step up"
    );

    // Negative: RFC 4515 filter & RFC 4514 DN injection attempts -> 400.
    for injected_user in [
        "jdoe)(|(uid=*",
        "jdoe*",
        "jdoe\0admin",
        "jdoe,cn=admins",
        "jdoe\\2a",
    ] {
        let (st, _) = http_json(
            hub.addr(),
            "POST",
            &format!("/api/v1/auth/sso/ldap/{ldaps_pid}/login"),
            None,
            Some(&json!({"username": injected_user, "password": "any"})),
        )
        .await;
        assert_eq!(
            st, 400,
            "injection username `{injected_user}` must be rejected with 400"
        );
    }

    // Negative: over-cap username & password -> 400.
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/ldap/{ldaps_pid}/login"),
        None,
        Some(&json!({"username": "a".repeat(MAX_LDAP_USERNAME_LEN + 1), "password": "ok"})),
    )
    .await;
    assert_eq!(st, 400, "over-cap LDAP username must return 400");

    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/ldap/{ldaps_pid}/login"),
        None,
        Some(&json!({"username": "jdoe", "password": "p".repeat(MAX_LDAP_PASSWORD_LEN + 1)})),
    )
    .await;
    assert_eq!(st, 400, "over-cap LDAP password must return 400");

    // Negative: oversized BER response from malicious LDAP server -> rejected cleanly.
    ldaps_server.state.lock().expect("lock").oversized_response = true;
    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/ldap/{ldaps_pid}/login"),
        None,
        Some(&json!({"username": "jdoe", "password": "CorrectHorseBatteryStaple!42"})),
    )
    .await;
    assert_ne!(st, 200, "oversized LDAP BER message must be rejected");
    ldaps_server.state.lock().expect("lock").oversized_response = false;

    // 2. Start mock StartTLS LDAP server (cleartext ExtendedRequest -> rustls-pure upgrade).
    let starttls_server = MockLdapServer::start(
        true,
        MockLdapState {
            service_bind_dn: String::new(),
            service_bind_pw: String::new(),
            users,
            oversized_response: false,
        },
    )
    .await;

    let (st, stls_prov) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sso/providers"),
        Some(&admin_tok),
        Some(&json!({
            "slug": "openldap-starttls",
            "display_name": "OpenLDAP StartTLS",
            "provider_type": "LDAP",
            "ldap": {
                "host": "127.0.0.1",
                "port": starttls_server.addr.port(),
                "tls_mode": "START_TLS",
                "ca_pem": starttls_server.ca_pem,
                "base_dn": "dc=factory,dc=example",
                "user_dn_template": "uid={username},ou=users,dc=factory,dc=example",
                "group_search_base_dn": "ou=groups,dc=factory,dc=example"
            }
        })),
    )
    .await;
    assert_eq!(st, 201, "create StartTLS provider: {stls_prov}");
    let stls_pid = stls_prov["id"].as_str().expect("starttls provider id");

    let (st, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/sso/providers/{stls_pid}/group-mappings"),
        Some(&admin_tok),
        Some(&json!({
            "idp_group": "munich-site-admins",
            "role": "SITE_ADMIN",
            "scope_type": "SITE",
            "scope_id": site_a_id
        })),
    )
    .await;
    assert_eq!(st, 201);

    let (st, stls_login) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/ldap/{stls_pid}/login"),
        None,
        Some(&json!({
            "username": "jdoe",
            "password": "CorrectHorseBatteryStaple!42"
        })),
    )
    .await;
    assert_eq!(st, 200, "StartTLS login should succeed: {stls_login}");
    assert_eq!(stls_login["effective_assignments"][0]["role"], "SITE_ADMIN");

    // Dynamic offboarding: remove user's group in mock LDAP -> next login revokes RBAC role.
    starttls_server
        .state
        .lock()
        .expect("lock")
        .users
        .get_mut("jdoe")
        .expect("jdoe user")
        .groups
        .clear();
    let (st, stls_login2) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/ldap/{stls_pid}/login"),
        None,
        Some(&json!({
            "username": "jdoe",
            "password": "CorrectHorseBatteryStaple!42"
        })),
    )
    .await;
    assert_eq!(st, 200);
    assert!(
        stls_login2["effective_assignments"]
            .as_array()
            .expect("arr")
            .is_empty(),
        "removed LDAP group must revoke RBAC assignments on next login"
    );

    // Negative: untrusted TLS certificate (configured with wrong CA PEM) must fail rustls-pure verification.
    let (st, bad_ca_prov) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sso/providers"),
        Some(&admin_tok),
        Some(&json!({
            "slug": "untrusted-ldaps",
            "display_name": "Untrusted CA LDAPS",
            "provider_type": "LDAP",
            "ldap": {
                "host": "127.0.0.1",
                "port": ldaps_server.addr.port(),
                "tls_mode": "LDAPS",
                // Deliberately pin StartTLS server's CA instead of LDAPS server's CA.
                "ca_pem": starttls_server.ca_pem,
                "base_dn": "dc=factory,dc=example",
                "user_dn_template": "uid={username},ou=users,dc=factory,dc=example"
            }
        })),
    )
    .await;
    assert_eq!(st, 201);
    let bad_ca_pid = bad_ca_prov["id"].as_str().expect("bad ca pid");

    let (st, err_body) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/auth/sso/ldap/{bad_ca_pid}/login"),
        None,
        Some(&json!({
            "username": "jdoe",
            "password": "CorrectHorseBatteryStaple!42"
        })),
    )
    .await;
    assert_ne!(
        st, 200,
        "untrusted LDAPS certificate must be rejected: {err_body}"
    );

    ldaps_server.shutdown().await;
    starttls_server.shutdown().await;
    hub.shutdown().await;
}
