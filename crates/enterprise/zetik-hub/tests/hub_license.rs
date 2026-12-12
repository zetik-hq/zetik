//! Integration tests for the Hub `.zlic` license runtime through its public HTTP seam,
//! against a real PostgreSQL 17 database that survives simulated Hub restarts.

#![expect(
    clippy::expect_used,
    reason = "integration tests assert license setup and HTTP contract invariants with expect"
)]

use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_postgres::NoTls;
use zetik_crypto::{CompositeSigningKey, SuiteId, SymmetricKey, decrypt_aead};
use zetik_hub::{
    HubConfig, HubDelegationResponse, HubFountainFrameResponse, HubFountainProgress,
    HubHostSignalSource, HubLicense, HubLicenseConfig, HubLicenseView, HubServer, HubServerHandle,
    HubStore, PgTlsMode,
};
use zetik_license::{
    Edition, FountainEncoder, HardwareFingerprint, HostSignals, LicenseClock,
    LicenseDelegationCertificate, LicensePayload, LicenseVerifier, MAX_FOUNTAIN_FRAME_CHARS,
    NODE_SEED_LEN, NodeSeed,
};

const DEFAULT_PG17_URL: &str = "postgres://zetik:zetik@127.0.0.1:55432/zetik";
const DAY_MS: i64 = 86_400_000;
const ISSUED_AT: i64 = 1_700_000_000_000;
const EXPIRES_AT: i64 = ISSUED_AT + 365 * DAY_MS;
const GRACE_DAYS: u32 = 30;
const IN_TERM: i64 = ISSUED_AT + 10 * DAY_MS;
const PRIMARY_KEY_ID: &str = "la-2026-01";
const ROTATED_KEY_ID: &str = "la-2026-02";
const CA_MASTER_KEY: [u8; 32] = [0x3C_u8; 32];
/// Associated data the Hub binds to the encrypted license node seed.
const NODE_SEED_AAD: &[u8] = b"zetik-hub-license-node-seed-v1";

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn hub_license_types_are_send_and_sync() {
    assert_send_sync::<HubLicense>();
    assert_send_sync::<HubLicenseConfig>();
    assert_send_sync::<HubLicenseView>();
    assert_send_sync::<HubFountainProgress>();
    assert_send_sync::<HubFountainFrameResponse>();
    assert_send_sync::<HubDelegationResponse>();
    assert_send_sync::<HubHostSignalSource>();
}

fn key(suite: SuiteId, seed_byte: u8) -> CompositeSigningKey {
    CompositeSigningKey::from_seed(suite, &[seed_byte; 64]).expect("deterministic key")
}

fn primary_license_key() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| key(SuiteId::Ed25519MlDsa87, 0x11))
}

fn rotated_license_key() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| key(SuiteId::Ed25519MlDsa87, 0x22))
}

fn cold_root() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| key(SuiteId::Ed25519SlhDsaSha2_256s, 0x33))
}

fn delegation(
    cert_id: &str,
    issuer: &str,
    delegate: &CompositeSigningKey,
    revoked: &[&str],
) -> Vec<u8> {
    LicenseDelegationCertificate {
        cert_id: cert_id.to_owned(),
        issuer_key_id: issuer.to_owned(),
        delegate_verifying_key: delegate.verifying_key(),
        not_before_unix_ms: ISSUED_AT - DAY_MS,
        not_after_unix_ms: ISSUED_AT + 800 * DAY_MS,
        revoked_key_ids: revoked.iter().map(|id| (*id).to_owned()).collect(),
    }
    .sign(cold_root())
    .expect("sign delegation certificate")
}

/// Delegates `la-2026-01` to the primary License Authority key.
fn primary_cert() -> Vec<u8> {
    delegation("ldc-0001", PRIMARY_KEY_ID, primary_license_key(), &[])
}

/// Rotates to `la-2026-02` and revokes `la-2026-01`.
fn rotation_cert() -> Vec<u8> {
    delegation(
        "ldc-0002",
        ROTATED_KEY_ID,
        rotated_license_key(),
        &[PRIMARY_KEY_ID],
    )
}

fn zlic(
    fingerprint: &HardwareFingerprint,
    license_id: &str,
    issuer_key_id: &str,
    signer: &CompositeSigningKey,
    max_sites: u32,
) -> Vec<u8> {
    LicensePayload {
        license_id: license_id.to_owned(),
        issuer_key_id: issuer_key_id.to_owned(),
        tenant_id: "tenant-acme".to_owned(),
        edition: Edition::Enterprise,
        max_sites,
        hardware_fingerprint: fingerprint.clone(),
        issued_at_unix_ms: ISSUED_AT,
        expires_at_unix_ms: EXPIRES_AT,
        grace_days: GRACE_DAYS,
        partner_id: None,
        modules: vec!["hub-sync".to_owned()],
    }
    .sign(signer)
    .expect("sign license")
}

fn primary_zlic(fingerprint: &HardwareFingerprint, max_sites: u32) -> Vec<u8> {
    zlic(
        fingerprint,
        "lic-0001",
        PRIMARY_KEY_ID,
        primary_license_key(),
        max_sites,
    )
}

fn host_a() -> HostSignals {
    HostSignals::new(
        Some("0123456789abcdef0123456789abcdef"),
        Some("4c4c4544-0042-3510-8051-b4c04f4e3132"),
    )
}

/// The same Hub host after a motherboard swap.
fn host_b() -> HostSignals {
    HostSignals::new(
        Some("fedcba9876543210fedcba9876543210"),
        Some("4c4c4544-0042-3510-8051-b4c04f4e9999"),
    )
}

/// License clock moved by hand; every move counts as real elapsed time.
#[derive(Debug)]
struct TestLicenseClock(AtomicI64);

impl LicenseClock for TestLicenseClock {
    fn now_unix_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }

    fn monotonic_ms(&self) -> i64 {
        self.now_unix_ms()
    }
}

/// Durable Hub deployment: one PostgreSQL database, a clock and host signals.
struct Deployment {
    admin_url: String,
    db_name: String,
    db_url: String,
    clock: Arc<TestLicenseClock>,
    host: Arc<Mutex<HostSignals>>,
}

/// One running boot of the Hub.
struct Hub {
    license: Arc<HubLicense>,
    handle: HubServerHandle,
}

impl Hub {
    fn addr(&self) -> SocketAddr {
        self.handle.local_addr()
    }

    async fn stop(self) {
        self.handle.shutdown().await;
    }
}

impl Deployment {
    async fn create() -> Self {
        let admin_url =
            env::var("ZETIK_HUB_TEST_DATABASE_URL").unwrap_or_else(|_| DEFAULT_PG17_URL.to_owned());
        let mut rand_bytes = [0_u8; 8];
        getrandom::fill(&mut rand_bytes).expect("OS CSPRNG should succeed");
        let mut suffix = String::with_capacity(16);
        for byte in rand_bytes {
            let _ = write!(&mut suffix, "{byte:02x}");
        }
        let db_name = format!("zetik_hub_license_test_{suffix}");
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
            clock: Arc::new(TestLicenseClock(AtomicI64::new(IN_TERM))),
            host: Arc::new(Mutex::new(host_a())),
        }
    }

    fn set_clock(&self, now_ms: i64) {
        self.clock.0.store(now_ms, Ordering::SeqCst);
    }

    fn set_host(&self, signals: HostSignals) {
        *self.host.lock().unwrap_or_else(PoisonError::into_inner) = signals;
    }

    async fn boot(&self) -> Hub {
        let mut cfg = HubConfig::new(&self.db_url);
        cfg.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        cfg.pg_tls_mode = PgTlsMode::Prefer;
        cfg.ca_master_key = Some(CA_MASTER_KEY);
        let store = HubStore::connect(&cfg)
            .await
            .expect("HubStore should connect and apply embedded PG17 migrations");
        let clock: Arc<dyn LicenseClock> = self.clock.clone();
        let mut license_cfg = HubLicenseConfig::new(
            LicenseVerifier::with_cold_root(cold_root().verifying_key()).expect("verifier"),
            clock,
        );
        let host = Arc::clone(&self.host);
        license_cfg.host_signals =
            Arc::new(move || host.lock().unwrap_or_else(PoisonError::into_inner).clone());
        let license = HubLicense::open(&store, license_cfg)
            .await
            .expect("open hub license runtime");
        let handle = HubServer::bind(&cfg, store.with_license(Arc::clone(&license)))
            .await
            .expect("HubServer should bind ephemeral loopback port");
        Hub { license, handle }
    }

    async fn client(&self) -> tokio_postgres::Client {
        let (client, conn) = tokio_postgres::connect(&self.db_url, NoTls)
            .await
            .expect("connect to ephemeral test database");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        client
    }

    async fn high_water_mark(&self) -> Option<i64> {
        self.client()
            .await
            .query_one(
                "SELECT clock_high_water_unix_ms FROM hub_license_state WHERE id = 1",
                &[],
            )
            .await
            .expect("read hub license state")
            .get(0)
    }

    async fn audit_event_types(&self) -> Vec<String> {
        self.client()
            .await
            .query("SELECT event_type FROM print_ledger ORDER BY seq_no", &[])
            .await
            .expect("read audit ledger")
            .iter()
            .map(|row| row.get(0))
            .collect()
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

async fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    content_type: &str,
    body: &[u8],
) -> (u16, Value) {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to test HubServer");
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\nContent-Type: {content_type}\r\n",
        body.len()
    );
    if let Some(tok) = bearer {
        let _ = write!(&mut head, "Authorization: Bearer {tok}\r\n");
    }
    head.push_str("\r\n");
    let mut request = head.into_bytes();
    request.extend_from_slice(body);
    stream
        .write_all(&request)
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
    let status: u16 = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .expect("HTTP status code token")
        .parse()
        .expect("numeric HTTP status code");
    let parsed = if resp_body.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(resp_body).unwrap_or(Value::String(resp_body.to_owned()))
    };
    (status, parsed)
}

async fn http_json(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: &Value,
) -> (u16, Value) {
    http(
        addr,
        method,
        path,
        bearer,
        "application/json",
        body.to_string().as_bytes(),
    )
    .await
}

async fn post_bytes(addr: SocketAddr, path: &str, bearer: &str, body: &[u8]) -> (u16, Value) {
    http(
        addr,
        "POST",
        path,
        Some(bearer),
        "application/octet-stream",
        body,
    )
    .await
}

async fn license_view(addr: SocketAddr, bearer: &str) -> Value {
    let (status, view) = http(
        addr,
        "GET",
        "/api/v1/license",
        Some(bearer),
        "text/plain",
        b"",
    )
    .await;
    assert_eq!(status, 200, "{view}");
    view
}

/// Bootstraps the break-glass `SuperAdmin`, or logs it in on later boots.
async fn admin_token(addr: SocketAddr) -> String {
    let creds = json!({"username": "root-license", "password": "SuperSecurePassword123!"});
    let _ = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/bootstrap",
        None,
        &creds,
    )
    .await;
    let (status, login) =
        http_json(addr, "POST", "/api/v1/auth/break-glass/login", None, &creds).await;
    assert_eq!(status, 200, "{login}");
    login["token"]
        .as_str()
        .expect("bearer token in login response")
        .to_owned()
}

async fn create_tenant(addr: SocketAddr, admin: &str) -> String {
    let (status, tenant) = http_json(
        addr,
        "POST",
        "/api/v1/tenants",
        Some(admin),
        &json!({"slug": "acme-pharma", "name": "Acme Pharma"}),
    )
    .await;
    assert_eq!(status, 201, "{tenant}");
    tenant["id"].as_str().expect("tenant id").to_owned()
}

async fn create_site(addr: SocketAddr, admin: &str, tenant_id: &str, slug: &str) -> String {
    let (status, site) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(admin),
        &json!({"slug": slug, "name": slug}),
    )
    .await;
    assert_eq!(status, 201, "{site}");
    site["id"].as_str().expect("site id").to_owned()
}

/// Mints a token for `site_id` and redeems it; returns the enrollment HTTP status.
async fn enroll(addr: SocketAddr, admin: &str, tenant_id: &str, site_id: &str, host: &str) -> u16 {
    let (status, minted) = http_json(
        addr,
        "POST",
        "/api/v1/pki/enrollment-tokens",
        Some(admin),
        &json!({"tenant_id": tenant_id, "site_id": site_id, "ttl_secs": 300}),
    )
    .await;
    assert_eq!(status, 201, "{minted}");
    let token = minted["token"].as_str().expect("raw enrollment token");
    let (status, _) = http_json(
        addr,
        "POST",
        "/api/v1/pki/enroll",
        None,
        &json!({"enrollment_token": token, "hostname": host, "display_name": host}),
    )
    .await;
    status
}

async fn activate_primary(hub: &Hub, admin: &str, max_sites: u32) {
    let (status, body) = post_bytes(
        hub.addr(),
        "/api/v1/license/delegations",
        admin,
        &primary_cert(),
    )
    .await;
    assert_eq!(status, 201, "{body}");
    let fingerprint = hub.license.provider().fingerprint();
    let (status, view) = post_bytes(
        hub.addr(),
        "/api/v1/license/zlic",
        admin,
        &primary_zlic(&fingerprint, max_sites),
    )
    .await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["status"], "valid", "{view}");
}

#[tokio::test]
async fn zlic_upload_persists_license_and_clock_mark_across_restarts() {
    let deployment = Deployment::create().await;
    let later = ISSUED_AT + 100 * DAY_MS;
    deployment.set_clock(later);
    let hub = deployment.boot().await;
    let admin = admin_token(hub.addr()).await;

    let view = license_view(hub.addr(), &admin).await;
    assert_eq!(view["status"], "community", "{view}");
    assert_eq!(view["allows_new_site_enrollment"], false, "{view}");
    let qr = view["hardware_fingerprint_qr_svg"].as_str().unwrap_or("");
    assert!(qr.starts_with("<svg") && qr.contains("<path"), "{view}");

    let fingerprint = hub.license.provider().fingerprint();
    let (status, body) = post_bytes(
        hub.addr(),
        "/api/v1/license/zlic",
        &admin,
        &primary_zlic(&fingerprint, 5),
    )
    .await;
    assert_eq!(status, 400, "untrusted issuer: {body}");
    let (status, body) = post_bytes(hub.addr(), "/api/v1/license/zlic", &admin, b"garbage").await;
    assert_eq!(status, 400, "{body}");

    activate_primary(&hub, &admin, 5).await;
    let view = license_view(hub.addr(), &admin).await;
    assert_eq!(view["license_id"], "lic-0001", "{view}");
    assert_eq!(view["edition"], "enterprise", "{view}");
    assert_eq!(view["max_sites"], 5, "{view}");
    assert_eq!(view["enrolled_sites"], 0, "{view}");
    assert_eq!(view["allows_new_site_enrollment"], true, "{view}");
    assert_eq!(view["hardware_fingerprint"], fingerprint.as_str(), "{view}");
    let events = deployment.audit_event_types().await;
    assert!(
        events.iter().any(|e| e == "LICENSE_DELEGATION_IMPORTED"),
        "{events:?}"
    );
    assert!(
        events.iter().any(|e| e == "LICENSE_INSTALLED"),
        "{events:?}"
    );
    hub.stop().await;
    assert!(
        deployment.high_water_mark().await.expect("mark persisted") >= later,
        "mark persisted at install"
    );

    let restarted = deployment.boot().await;
    let view = license_view(restarted.addr(), &admin).await;
    assert_eq!(view["status"], "valid", "{view}");
    assert_eq!(view["license_id"], "lic-0001", "{view}");
    assert_eq!(view["hardware_fingerprint"], fingerprint.as_str(), "{view}");
    restarted.stop().await;

    deployment.set_clock(later - 20 * DAY_MS);
    let rolled_back = deployment.boot().await;
    let view = license_view(rolled_back.addr(), &admin).await;
    assert_eq!(view["status"], "grace", "{view}");
    assert_eq!(view["grace_reason"], "clock_rollback", "{view}");
    let events = deployment.audit_event_types().await;
    assert!(
        events
            .iter()
            .any(|e| e == "LICENSE_CLOCK_ROLLBACK_DETECTED"),
        "{events:?}"
    );
    rolled_back.stop().await;
    assert!(
        deployment.high_water_mark().await.expect("mark persisted") >= later,
        "mark never moves back"
    );
    deployment.drop_db().await;
}

#[tokio::test]
async fn fountain_frames_activate_despite_dropped_and_reordered_frames() {
    let deployment = Deployment::create().await;
    let hub = deployment.boot().await;
    let admin = admin_token(hub.addr()).await;
    let path = "/api/v1/license/fountain/frames";
    let (status, body) = post_bytes(
        hub.addr(),
        "/api/v1/license/delegations",
        &admin,
        &primary_cert(),
    )
    .await;
    assert_eq!(status, 201, "{body}");

    let fingerprint = hub.license.provider().fingerprint();
    let encoder = FountainEncoder::new(&primary_zlic(&fingerprint, 5), 4).expect("encoder");
    // Systematic frames 2 and 4 never arrive; the rest come out of order.
    let order = [
        6_u32, 3, 1, 5, 8, 7, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
    ];
    let first = encoder.frame(order[0]).expect("frame");
    let (status, response) = post_bytes(hub.addr(), path, &admin, first.as_bytes()).await;
    assert_eq!(status, 200, "{response}");
    assert_eq!(response["complete"], false, "{response}");
    assert_eq!(response["progress"]["needed"], 4, "{response}");

    let foreign = FountainEncoder::new(b"another payload entirely", 4).expect("encoder");
    let mixed = foreign.frame(1).expect("frame");
    let (status, body) = post_bytes(hub.addr(), path, &admin, mixed.as_bytes()).await;
    assert_eq!(status, 409, "{body}");
    let view = license_view(hub.addr(), &admin).await;
    assert_eq!(view["fountain"]["needed"], 4, "{view}");
    assert_eq!(view["status"], "community", "{view}");

    let mut completed = None;
    for seq in &order[1..] {
        let frame = format!("{}\r\n", encoder.frame(*seq).expect("frame"));
        let (status, response) = post_bytes(hub.addr(), path, &admin, frame.as_bytes()).await;
        assert_eq!(status, 200, "frame {seq}: {response}");
        if response["complete"] == true {
            completed = Some(response);
            break;
        }
    }
    let completed = completed.expect("reception completes without frames 2 and 4");
    assert_eq!(completed["license"]["status"], "valid", "{completed}");
    assert_eq!(
        completed["license"]["license_id"], "lic-0001",
        "{completed}"
    );
    assert!(completed["license"]["fountain"].is_null(), "{completed}");
    hub.stop().await;

    let restarted = deployment.boot().await;
    assert_eq!(
        license_view(restarted.addr(), &admin).await["status"],
        "valid"
    );
    // A fresh reception can start, then be abandoned.
    let (status, _) = post_bytes(restarted.addr(), path, &admin, first.as_bytes()).await;
    assert_eq!(status, 200);
    let (status, _) = http(
        restarted.addr(),
        "DELETE",
        "/api/v1/license/fountain",
        Some(&admin),
        "text/plain",
        b"",
    )
    .await;
    assert_eq!(status, 204);
    assert!(license_view(restarted.addr(), &admin).await["fountain"].is_null());

    // The body limit is one largest frame plus a line ending, and no more.
    let largest = format!("{}\r\n", "A".repeat(MAX_FOUNTAIN_FRAME_CHARS));
    let (status, body) = post_bytes(restarted.addr(), path, &admin, largest.as_bytes()).await;
    assert_ne!(status, 413, "{body}");
    let oversized = format!("{largest}\n");
    let (status, _) = post_bytes(restarted.addr(), path, &admin, oversized.as_bytes()).await;
    assert_eq!(status, 413);
    restarted.stop().await;
    deployment.drop_db().await;
}

#[tokio::test]
async fn delegation_rotation_revokes_the_old_key_and_survives_restart() {
    let deployment = Deployment::create().await;
    let hub = deployment.boot().await;
    let admin = admin_token(hub.addr()).await;
    activate_primary(&hub, &admin, 5).await;
    let fingerprint = hub.license.provider().fingerprint();

    let (status, rotated) = post_bytes(
        hub.addr(),
        "/api/v1/license/delegations",
        &admin,
        &rotation_cert(),
    )
    .await;
    assert_eq!(status, 201, "{rotated}");
    assert_eq!(rotated["cert_id"], "ldc-0002", "{rotated}");
    assert_eq!(rotated["license"]["status"], "community", "{rotated}");
    let events = deployment.audit_event_types().await;
    assert!(events.iter().any(|e| e == "LICENSE_REVOKED"), "{events:?}");

    let (status, body) = post_bytes(
        hub.addr(),
        "/api/v1/license/zlic",
        &admin,
        &primary_zlic(&fingerprint, 5),
    )
    .await;
    assert_eq!(status, 400, "revoked issuer: {body}");
    let reissued = zlic(
        &fingerprint,
        "lic-0002",
        ROTATED_KEY_ID,
        rotated_license_key(),
        5,
    );
    let (status, view) = post_bytes(hub.addr(), "/api/v1/license/zlic", &admin, &reissued).await;
    assert_eq!(status, 200, "{view}");
    assert_eq!(view["license_id"], "lic-0002", "{view}");
    hub.stop().await;

    let restarted = deployment.boot().await;
    let view = license_view(restarted.addr(), &admin).await;
    assert_eq!(view["status"], "valid", "{view}");
    assert_eq!(view["license_id"], "lic-0002", "{view}");
    restarted.stop().await;
    deployment.drop_db().await;
}

#[tokio::test]
async fn failed_license_writes_leave_nothing_trusted_or_active() {
    let deployment = Deployment::create().await;
    let hub = deployment.boot().await;
    let admin = admin_token(hub.addr()).await;
    let fingerprint = hub.license.provider().fingerprint();
    let db = deployment.client().await;
    db.batch_execute(
        "CREATE FUNCTION zetik_test_refuse_write() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN RAISE EXCEPTION 'write refused by test'; END $$; \
         CREATE TRIGGER zetik_test_refuse_delegation BEFORE INSERT ON hub_license_delegations \
         FOR EACH ROW EXECUTE FUNCTION zetik_test_refuse_write();",
    )
    .await
    .expect("block delegation writes");

    let (status, body) = post_bytes(
        hub.addr(),
        "/api/v1/license/delegations",
        &admin,
        &primary_cert(),
    )
    .await;
    assert_eq!(status, 500, "{body}");
    let (status, body) = post_bytes(
        hub.addr(),
        "/api/v1/license/zlic",
        &admin,
        &primary_zlic(&fingerprint, 5),
    )
    .await;
    assert_eq!(
        status, 400,
        "an unpersisted delegation is not trusted: {body}"
    );

    db.batch_execute(
        "DROP TRIGGER zetik_test_refuse_delegation ON hub_license_delegations; \
         CREATE TRIGGER zetik_test_refuse_license BEFORE UPDATE OF zlic ON hub_license_state \
         FOR EACH ROW EXECUTE FUNCTION zetik_test_refuse_write();",
    )
    .await
    .expect("block license writes");
    let (status, body) = post_bytes(
        hub.addr(),
        "/api/v1/license/delegations",
        &admin,
        &primary_cert(),
    )
    .await;
    assert_eq!(status, 201, "{body}");
    let (status, body) = post_bytes(
        hub.addr(),
        "/api/v1/license/zlic",
        &admin,
        &primary_zlic(&fingerprint, 5),
    )
    .await;
    assert_eq!(status, 500, "{body}");
    let view = license_view(hub.addr(), &admin).await;
    assert_eq!(view["status"], "community", "{view}");
    assert_eq!(view["allows_new_site_enrollment"], false, "{view}");
    let events = deployment.audit_event_types().await;
    assert!(
        !events.iter().any(|e| e == "LICENSE_INSTALLED"),
        "{events:?}"
    );
    hub.stop().await;
    deployment.drop_db().await;
}

#[tokio::test]
async fn host_drift_needs_a_superadmin_rebind_that_survives_restart() {
    let deployment = Deployment::create().await;
    let hub = deployment.boot().await;
    let admin = admin_token(hub.addr()).await;
    activate_primary(&hub, &admin, 5).await;
    let fingerprint = hub.license.provider().fingerprint();
    hub.stop().await;

    deployment.set_host(host_b());
    let swapped = deployment.boot().await;
    let view = license_view(swapped.addr(), &admin).await;
    assert_eq!(view["status"], "grace", "{view}");
    assert_eq!(view["grace_reason"], "fingerprint_mismatch", "{view}");
    let events = deployment.audit_event_types().await;
    assert!(
        events.iter().any(|e| e == "LICENSE_HOST_DRIFT_DETECTED"),
        "{events:?}"
    );

    let (status, body) = http(
        swapped.addr(),
        "POST",
        "/api/v1/license/rebind",
        None,
        "text/plain",
        b"",
    )
    .await;
    assert_eq!(status, 401, "{body}");
    let (status, rebound) = post_bytes(swapped.addr(), "/api/v1/license/rebind", &admin, b"").await;
    assert_eq!(status, 200, "{rebound}");
    assert_eq!(rebound["status"], "valid", "{rebound}");
    assert_eq!(
        rebound["hardware_fingerprint"],
        fingerprint.as_str(),
        "{rebound}"
    );
    let events = deployment.audit_event_types().await;
    assert!(
        events.iter().any(|e| e == "LICENSE_FINGERPRINT_REBOUND"),
        "{events:?}"
    );
    swapped.stop().await;

    let again = deployment.boot().await;
    assert_eq!(license_view(again.addr(), &admin).await["status"], "valid");
    again.stop().await;
    deployment.drop_db().await;
}

/// Reads the persisted node seed row: `(node_seed, node_seed_nonce)`.
async fn stored_node_seed(deployment: &Deployment) -> (Vec<u8>, Option<Vec<u8>>) {
    let row = deployment
        .client()
        .await
        .query_one(
            "SELECT node_seed, node_seed_nonce FROM hub_license_state WHERE id = 1",
            &[],
        )
        .await
        .expect("read hub node seed");
    (row.get(0), row.get(1))
}

/// Decrypts a stored node seed with the deployment CA master key.
fn decrypt_node_seed(ciphertext: &[u8], nonce: Option<&[u8]>) -> [u8; NODE_SEED_LEN] {
    let nonce: [u8; 12] = nonce
        .expect("an encrypted node seed carries its nonce")
        .try_into()
        .expect("node seed nonce is 12 bytes");
    let plaintext = decrypt_aead(
        &SymmetricKey::from_bytes(CA_MASTER_KEY),
        &nonce,
        NODE_SEED_AAD,
        ciphertext,
    )
    .expect("node seed decrypts under the CA master key");
    plaintext.try_into().expect("node seed is 32 bytes")
}

#[tokio::test]
async fn node_seed_is_encrypted_at_rest_and_legacy_plaintext_is_upgraded() {
    let deployment = Deployment::create().await;
    let hub = deployment.boot().await;
    let fingerprint = hub.license.provider().fingerprint();
    hub.stop().await;

    let (ciphertext, nonce) = stored_node_seed(&deployment).await;
    assert_ne!(
        ciphertext.len(),
        NODE_SEED_LEN,
        "the node seed must not be stored as raw seed bytes"
    );
    let seed = decrypt_node_seed(&ciphertext, nonce.as_deref());
    assert_eq!(
        HardwareFingerprint::derive(&NodeSeed::from_bytes(seed), &host_a()),
        fingerprint,
        "the encrypted seed is the one the fingerprint was derived from"
    );

    // A Hub created before the seed was encrypted holds the raw seed and no nonce.
    let legacy_seed: &[u8] = &seed;
    deployment
        .client()
        .await
        .execute(
            "UPDATE hub_license_state SET node_seed = $1, node_seed_nonce = NULL WHERE id = 1",
            &[&legacy_seed],
        )
        .await
        .expect("simulate a legacy plaintext node seed");
    let upgraded = deployment.boot().await;
    assert_eq!(upgraded.license.provider().fingerprint(), fingerprint);
    upgraded.stop().await;

    let (ciphertext, nonce) = stored_node_seed(&deployment).await;
    assert_ne!(
        ciphertext, legacy_seed,
        "the legacy seed must be re-encrypted"
    );
    assert_eq!(decrypt_node_seed(&ciphertext, nonce.as_deref()), seed);
    deployment.drop_db().await;
}

#[tokio::test]
async fn new_site_enrollment_respects_max_sites_and_expiry() {
    let deployment = Deployment::create().await;
    let hub = deployment.boot().await;
    let admin = admin_token(hub.addr()).await;
    let tenant = create_tenant(hub.addr(), &admin).await;
    let lyon = create_site(hub.addr(), &admin, &tenant, "lyon").await;
    let munich = create_site(hub.addr(), &admin, &tenant, "munich").await;
    let porto = create_site(hub.addr(), &admin, &tenant, "porto").await;

    // Community: no new site may enroll.
    assert_eq!(
        enroll(hub.addr(), &admin, &tenant, &lyon, "edge-lyon-0").await,
        403
    );

    activate_primary(&hub, &admin, 2).await;
    assert_eq!(
        enroll(hub.addr(), &admin, &tenant, &lyon, "edge-lyon-1").await,
        201
    );
    // A second node on an enrolled site never counts against the cap.
    assert_eq!(
        enroll(hub.addr(), &admin, &tenant, &lyon, "edge-lyon-2").await,
        201
    );
    assert_eq!(
        enroll(hub.addr(), &admin, &tenant, &munich, "edge-munich-1").await,
        201
    );
    assert_eq!(
        enroll(hub.addr(), &admin, &tenant, &porto, "edge-porto-1").await,
        403
    );
    let view = license_view(hub.addr(), &admin).await;
    assert_eq!(view["enrolled_sites"], 2, "{view}");
    assert_eq!(view["allows_new_site_enrollment"], false, "{view}");
    hub.stop().await;

    // Expired: a larger license no longer admits new sites, enrolled sites keep growing.
    deployment.set_clock(IN_TERM);
    let hub = deployment.boot().await;
    let fingerprint = hub.license.provider().fingerprint();
    let roomy = zlic(
        &fingerprint,
        "lic-0003",
        PRIMARY_KEY_ID,
        primary_license_key(),
        10,
    );
    let (status, view) = post_bytes(hub.addr(), "/api/v1/license/zlic", &admin, &roomy).await;
    assert_eq!(status, 200, "{view}");
    hub.stop().await;
    deployment.set_clock(EXPIRES_AT + i64::from(GRACE_DAYS + 1) * DAY_MS);
    let expired = deployment.boot().await;
    let view = license_view(expired.addr(), &admin).await;
    assert_eq!(view["status"], "expired", "{view}");
    assert_eq!(view["allows_new_site_enrollment"], false, "{view}");
    assert_eq!(
        enroll(expired.addr(), &admin, &tenant, &porto, "edge-porto-2").await,
        403
    );
    assert_eq!(
        enroll(expired.addr(), &admin, &tenant, &munich, "edge-munich-2").await,
        201
    );
    expired.stop().await;
    deployment.drop_db().await;
}
