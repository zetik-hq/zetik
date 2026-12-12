//! `.zlic` license runtime driven end to end over the Edge HTTP API (issue #150).
//!
//! Each test boots a real `EdgeServer` with a persistent `ZlicLicensePort`, drives the
//! license routes over loopback, then restarts the node on the same state directory.
//! Keys are derived from fixed seeds and every clock is set by hand.

// Rust guideline compliant 2026-12-11

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use tempfile::{TempDir, tempdir};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, EdgeCapability, EdgeServer, EdgeServerConfig, EdgeServerHandle, EdgeStore,
    EdgeStoreConfig, EntitlementProvider as _, LICENSE_EVENT_TYPE, ManualClock,
    decode_deterministic_cbor,
};
use zetik_edge_enterprise::{
    EdgeEnterpriseError, EntitledService, HostSignalSource, LICENSE_SYSTEM_ACTOR, LicenseUpkeep,
    LicenseUpkeepHandle, ZlicLicenseConfig, ZlicLicensePort, newest_ledger_unix_ms,
};
use zetik_license::{
    Edition, FountainEncoder, HardwareFingerprint, HostSignals, LicenseClock,
    LicenseDelegationCertificate, LicensePayload, LicenseVerifier,
};

const DAY_MS: i64 = 86_400_000;
/// `issued_at_utc` of every test license (2023-11-14T22:13:20Z).
const ISSUED_AT: i64 = 1_700_000_000_000;
const EXPIRES_AT: i64 = ISSUED_AT + 365 * DAY_MS;
/// Ten days into the license term: Valid.
const IN_TERM: i64 = ISSUED_AT + 10 * DAY_MS;
const PRIMARY_KEY_ID: &str = "la-2026-01";
const ROTATED_KEY_ID: &str = "la-2026-02";
/// Ledger actor of the `license-admin` API key.
const ADMIN_ACTOR: &str = "apikey:license-admin";

const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const ZDIAG_EXPORT: &str = "/api/v1/assist/zdiag/export";
const ZFIX_PREVIEW: &str = "/api/v1/airgap/zfix/preview";

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn license_runtime_types_are_send_and_sync() {
    assert_send_sync::<ZlicLicensePort>();
    assert_send_sync::<ZlicLicenseConfig>();
    assert_send_sync::<HostSignalSource>();
    assert_send_sync::<LicenseUpkeep>();
    assert_send_sync::<LicenseUpkeepHandle>();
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

/// Delegates `la-2026-01` to the primary License Authority key.
fn primary_cert() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| {
        LicenseDelegationCertificate {
            cert_id: "ldc-0001".to_owned(),
            issuer_key_id: PRIMARY_KEY_ID.to_owned(),
            delegate_verifying_key: primary_license_key().verifying_key(),
            not_before_unix_ms: ISSUED_AT - DAY_MS,
            not_after_unix_ms: ISSUED_AT + 800 * DAY_MS,
            revoked_key_ids: Vec::new(),
        }
        .sign(cold_root())
        .expect("sign primary certificate")
    })
}

/// Rotates to `la-2026-02` and revokes `la-2026-01`.
fn rotation_cert() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| {
        LicenseDelegationCertificate {
            cert_id: "ldc-0002".to_owned(),
            issuer_key_id: ROTATED_KEY_ID.to_owned(),
            delegate_verifying_key: rotated_license_key().verifying_key(),
            not_before_unix_ms: ISSUED_AT - DAY_MS,
            not_after_unix_ms: ISSUED_AT + 800 * DAY_MS,
            revoked_key_ids: vec![PRIMARY_KEY_ID.to_owned()],
        }
        .sign(cold_root())
        .expect("sign rotation certificate")
    })
}

fn zlic(
    fingerprint: &HardwareFingerprint,
    license_id: &str,
    issuer_key_id: &str,
    signer: &CompositeSigningKey,
) -> Vec<u8> {
    LicensePayload {
        license_id: license_id.to_owned(),
        issuer_key_id: issuer_key_id.to_owned(),
        tenant_id: "tenant-acme".to_owned(),
        edition: Edition::Enterprise,
        max_sites: 12,
        hardware_fingerprint: fingerprint.clone(),
        issued_at_unix_ms: ISSUED_AT,
        expires_at_unix_ms: EXPIRES_AT,
        grace_days: 30,
        partner_id: None,
        modules: vec!["airgap-diagnostics".to_owned()],
    }
    .sign(signer)
    .expect("sign license")
}

fn primary_zlic(fingerprint: &HardwareFingerprint) -> Vec<u8> {
    zlic(
        fingerprint,
        "lic-0001",
        PRIMARY_KEY_ID,
        primary_license_key(),
    )
}

fn host_a() -> HostSignals {
    HostSignals::new(
        Some("0123456789abcdef0123456789abcdef"),
        Some("4c4c4544-0042-3510-8051-b4c04f4e3132"),
    )
}

/// The same node after a motherboard swap.
fn host_b() -> HostSignals {
    HostSignals::new(
        Some("fedcba9876543210fedcba9876543210"),
        Some("4c4c4544-0042-3510-8051-b4c04f4e9999"),
    )
}

/// License clock frozen at boot: no monotonic time passes, and `spike` moves only
/// the wall clock.
#[derive(Debug)]
struct TestLicenseClock(AtomicI64);

impl TestLicenseClock {
    fn spike(&self, wall_ms: i64) {
        self.0.store(wall_ms, Ordering::SeqCst);
    }
}

impl LicenseClock for TestLicenseClock {
    fn now_unix_ms(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }

    fn monotonic_ms(&self) -> i64 {
        0
    }
}

fn signing_key() -> CompositeSigningKey {
    key(SuiteId::Ed25519MlDsa65, 150)
}

/// Durable node state shared by successive boots: database, license dir and keys.
struct Site {
    dir: TempDir,
    admin: String,
    supervisor: String,
}

impl Site {
    fn new() -> Self {
        let dir = tempdir().expect("tempdir");
        let store = open_store(&dir, IN_TERM);
        let admin = store
            .create_api_key("license-admin", ApiKeyScope::Admin, None, "test-bootstrap")
            .expect("admin key");
        let supervisor = store
            .create_api_key("line-lead", ApiKeyScope::Supervise, None, "test-bootstrap")
            .expect("supervisor key");
        Self {
            dir,
            admin: format!("Bearer {}", admin.api_key),
            supervisor: format!("Bearer {}", supervisor.api_key),
        }
    }

    fn license_dir(&self) -> PathBuf {
        self.dir.path().join("license")
    }

    fn high_water_mark(&self) -> i64 {
        std::fs::read_to_string(self.license_dir().join("clock.hwm"))
            .expect("read clock.hwm")
            .trim()
            .parse()
            .expect("decimal high-water mark")
    }
}

fn open_store(dir: &TempDir, now_ms: i64) -> EdgeStore {
    EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        signing_key(),
        Arc::new(ManualClock::new(now_ms)),
    )
    .expect("store")
}

/// One running boot of the node.
struct Node {
    store: EdgeStore,
    port: Arc<ZlicLicensePort>,
    server: EdgeServer,
    handle: EdgeServerHandle,
    license_clock: Arc<TestLicenseClock>,
}

impl Node {
    fn addr(&self) -> SocketAddr {
        self.handle.local_addr()
    }

    async fn stop(self) {
        self.handle.shutdown().await;
    }
}

async fn boot(site: &Site, signals: HostSignals, now_ms: i64) -> Node {
    let store = open_store(&site.dir, now_ms);
    let license_clock = Arc::new(TestLicenseClock(AtomicI64::new(now_ms)));
    let mut config = ZlicLicenseConfig::new(
        site.license_dir(),
        LicenseVerifier::with_cold_root(cold_root().verifying_key()).expect("verifier"),
        license_clock.clone(),
    );
    config.host_signals = Arc::new(move || signals.clone());
    config.trusted_anchor_unix_ms = newest_ledger_unix_ms(&store).expect("ledger anchor");
    let port = Arc::new(ZlicLicensePort::open(config).expect("license port"));
    let server_config = EdgeServerConfig {
        entitlement: port.clone(),
        license: port.clone(),
        zfix_cold_root: Some(cold_root().verifying_key()),
        ..EdgeServerConfig::default()
    };
    let server = EdgeServer::new(
        store.clone(),
        Arc::new(ManualClock::new(now_ms)),
        server_config,
    )
    .expect("server");
    let handle = server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    Node {
        store,
        port,
        server,
        handle,
        license_clock,
    }
}

struct RawResponse {
    status: u16,
    body: String,
}

impl RawResponse {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).expect("JSON body")
    }
}

async fn call(addr: SocketAddr, method: &str, path: &str, auth: &str, body: &[u8]) -> RawResponse {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/octet-stream\r\nAuthorization: {auth}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.expect("write head");
    stream.write_all(body).await.expect("write body");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("HTTP delimiter");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("HTTP status");
    RawResponse {
        status,
        body: String::from_utf8_lossy(&raw[split + 4..]).into_owned(),
    }
}

async fn license(node: &Node, site: &Site) -> serde_json::Value {
    let response = call(node.addr(), "GET", "/api/v1/license", &site.supervisor, b"").await;
    assert_eq!(response.status, 200, "{}", response.body);
    response.json()
}

/// `(actor, action)` of every license audit row, in ledger order.
fn license_actions(store: &EdgeStore) -> Vec<(String, String)> {
    store
        .read_ledger_entries(1, 500)
        .expect("read ledger")
        .into_iter()
        .filter(|entry| entry.event_type == LICENSE_EVENT_TYPE)
        .map(|entry| {
            let payload = decode_deterministic_cbor(&entry.payload_cbor).expect("payload");
            let action = format!("{payload:?}")
                .split("\"action\"")
                .nth(1)
                .and_then(|rest| rest.split('"').nth(1))
                .expect("action field")
                .to_owned();
            (entry.actor_id, action)
        })
        .collect()
}

fn has_action(store: &EdgeStore, actor: &str, action: &str) -> bool {
    license_actions(store)
        .iter()
        .any(|(a, b)| a == actor && b == action)
}

async fn import_primary_delegation(node: &Node, site: &Site) {
    let cert = call(
        node.addr(),
        "POST",
        "/api/v1/license/delegations",
        &site.admin,
        primary_cert(),
    )
    .await;
    assert_eq!(cert.status, 200, "{}", cert.body);
}

async fn activate_primary(node: &Node, site: &Site) {
    import_primary_delegation(node, site).await;
    let fingerprint = node.port.provider().fingerprint();
    let installed = call(
        node.addr(),
        "POST",
        "/api/v1/license/zlic",
        &site.admin,
        &primary_zlic(&fingerprint),
    )
    .await;
    assert_eq!(installed.status, 200, "{}", installed.body);
}

#[tokio::test]
async fn zlic_upload_unlocks_air_gap_diagnostics_and_survives_restart() {
    let site = Site::new();
    let node = boot(&site, host_a(), IN_TERM).await;
    let addr = node.addr();

    let community = license(&node, &site).await;
    assert_eq!(community["status"], "community");
    let fingerprint = node.port.provider().fingerprint();
    assert_eq!(community["hardware_fingerprint"], fingerprint.as_str());
    assert_eq!(
        call(addr, "POST", ZDIAG_EXPORT, &site.admin, b"")
            .await
            .status,
        403
    );
    assert_eq!(
        call(addr, "POST", ZFIX_PREVIEW, &site.admin, b"x")
            .await
            .status,
        403
    );

    let undelegated = call(
        addr,
        "POST",
        "/api/v1/license/zlic",
        &site.admin,
        &primary_zlic(&fingerprint),
    )
    .await;
    assert_eq!(
        undelegated.status, 400,
        "no delegation yet: {}",
        undelegated.body
    );
    let cert = call(
        addr,
        "POST",
        "/api/v1/license/delegations",
        &site.admin,
        primary_cert(),
    )
    .await;
    assert_eq!(cert.status, 200, "{}", cert.body);
    assert_eq!(cert.json()["cert_id"], "ldc-0001");
    let installed = call(
        addr,
        "POST",
        "/api/v1/license/zlic",
        &site.admin,
        &primary_zlic(&fingerprint),
    )
    .await;
    assert_eq!(installed.status, 200, "{}", installed.body);
    let view = installed.json();
    assert_eq!(view["status"], "valid");
    assert_eq!(view["edition"], "enterprise");
    assert_eq!(view["license_id"], "lic-0001");
    assert_eq!(view["max_sites"], 12);

    let export = call(addr, "POST", ZDIAG_EXPORT, &site.admin, b"").await;
    assert_eq!(export.status, 200, "{}", export.body);
    let zfix = call(addr, "POST", ZFIX_PREVIEW, &site.admin, b"x").await;
    assert_eq!(
        zfix.status, 400,
        "capability unlocked, bad file: {}",
        zfix.body
    );
    assert!(has_action(&node.store, ADMIN_ACTOR, "DELEGATION_IMPORTED"));
    assert!(has_action(&node.store, ADMIN_ACTOR, "LICENSE_INSTALLED"));
    node.stop().await;

    let restarted = boot(&site, host_a(), IN_TERM + DAY_MS).await;
    let view = license(&restarted, &site).await;
    assert_eq!(view["status"], "valid", "{view}");
    assert_eq!(view["license_id"], "lic-0001");
    assert_eq!(view["hardware_fingerprint"], fingerprint.as_str());
    let zfix = call(restarted.addr(), "POST", ZFIX_PREVIEW, &site.admin, b"x").await;
    assert_eq!(
        zfix.status, 400,
        "still unlocked after restart: {}",
        zfix.body
    );
    restarted.stop().await;

    let expired = boot(&site, host_a(), EXPIRES_AT + 31 * DAY_MS).await;
    let view = license(&expired, &site).await;
    assert_eq!(view["status"], "expired", "{view}");
    assert_eq!(view["enterprise_features_locked"], true);
    let export = call(expired.addr(), "POST", ZDIAG_EXPORT, &site.admin, b"").await;
    assert_eq!(export.status, 403, "{}", export.body);
    assert!(expired.port.is_enabled(EdgeCapability::EdgePrint));
    assert!(expired.port.is_enabled(EdgeCapability::ShadowCampaigns));
    assert!(!expired.port.is_enabled(EdgeCapability::AirGapDiagnostics));
    expired.stop().await;
}

#[tokio::test]
async fn fountain_frames_activate_despite_dropped_and_reordered_frames() {
    let site = Site::new();
    let node = boot(&site, host_a(), IN_TERM).await;
    let addr = node.addr();
    let path = "/api/v1/license/fountain/frames";
    let cert = call(
        addr,
        "POST",
        "/api/v1/license/delegations",
        &site.admin,
        primary_cert(),
    )
    .await;
    assert_eq!(cert.status, 200, "{}", cert.body);

    let fingerprint = node.port.provider().fingerprint();
    let encoder = FountainEncoder::new(&primary_zlic(&fingerprint), 4).expect("encoder");
    // Systematic frames 2 and 4 never arrive; the rest come out of order.
    let order = [
        6_u32, 3, 1, 5, 8, 7, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20,
    ];

    let first = call(
        addr,
        "POST",
        path,
        &site.admin,
        encoder.frame(order[0]).expect("frame").as_bytes(),
    )
    .await;
    assert_eq!(first.status, 200, "{}", first.body);
    assert_eq!(first.json()["complete"], false);
    assert_eq!(first.json()["needed"], 4);

    let foreign = FountainEncoder::new(b"another payload entirely", 4).expect("encoder");
    let mixed = call(
        addr,
        "POST",
        path,
        &site.admin,
        foreign.frame(1).expect("frame").as_bytes(),
    )
    .await;
    assert_eq!(mixed.status, 409, "{}", mixed.body);
    let progress = license(&node, &site).await;
    assert_eq!(progress["fountain"]["needed"], 4, "{progress}");
    assert_eq!(progress["status"], "community");

    let mut completed = None;
    for seq in &order[1..] {
        let frame = encoder.frame(*seq).expect("frame");
        let response = call(addr, "POST", path, &site.admin, frame.as_bytes()).await;
        assert_eq!(response.status, 200, "frame {seq}: {}", response.body);
        if response.json()["complete"] == true {
            completed = Some(response.json());
            break;
        }
    }
    let completed = completed.expect("reception completes without frames 2 and 4");
    assert_eq!(completed["license"]["status"], "valid", "{completed}");
    assert_eq!(completed["license"]["license_id"], "lic-0001");
    assert!(completed["license"]["fountain"].is_null());
    assert!(has_action(&node.store, ADMIN_ACTOR, "LICENSE_INSTALLED"));
    node.stop().await;

    let restarted = boot(&site, host_a(), IN_TERM).await;
    assert_eq!(license(&restarted, &site).await["status"], "valid");
    restarted.stop().await;
}

#[tokio::test]
async fn delegation_rotation_revokes_the_old_key_and_accepts_new_licenses() {
    let site = Site::new();
    let node = boot(&site, host_a(), IN_TERM).await;
    let addr = node.addr();
    activate_primary(&node, &site).await;
    let fingerprint = node.port.provider().fingerprint();

    let rotated = call(
        addr,
        "POST",
        "/api/v1/license/delegations",
        &site.admin,
        rotation_cert(),
    )
    .await;
    assert_eq!(rotated.status, 200, "{}", rotated.body);
    assert_eq!(rotated.json()["cert_id"], "ldc-0002");
    assert_eq!(
        rotated.json()["license"]["status"],
        "community",
        "{}",
        rotated.body
    );
    assert!(has_action(&node.store, ADMIN_ACTOR, "LICENSE_REVOKED"));

    let stale = call(
        addr,
        "POST",
        "/api/v1/license/zlic",
        &site.admin,
        &primary_zlic(&fingerprint),
    )
    .await;
    assert_eq!(stale.status, 400, "revoked issuer: {}", stale.body);
    let reissued = zlic(
        &fingerprint,
        "lic-0002",
        ROTATED_KEY_ID,
        rotated_license_key(),
    );
    let installed = call(addr, "POST", "/api/v1/license/zlic", &site.admin, &reissued).await;
    assert_eq!(installed.status, 200, "{}", installed.body);
    assert_eq!(installed.json()["license_id"], "lic-0002");
    node.stop().await;

    let restarted = boot(&site, host_a(), IN_TERM).await;
    let view = license(&restarted, &site).await;
    assert_eq!(view["status"], "valid", "{view}");
    assert_eq!(view["license_id"], "lic-0002");
    restarted.stop().await;
}

#[tokio::test]
async fn host_drift_needs_an_admin_rebind_that_survives_restart() {
    let site = Site::new();
    let node = boot(&site, host_a(), IN_TERM).await;
    activate_primary(&node, &site).await;
    let fingerprint = node.port.provider().fingerprint();
    node.stop().await;

    let swapped = boot(&site, host_b(), IN_TERM).await;
    let view = license(&swapped, &site).await;
    assert_eq!(view["status"], "grace", "{view}");
    assert_eq!(view["grace_reason"], "fingerprint_mismatch");
    swapped
        .server
        .flush_license_audit_events()
        .await
        .expect("flush audit");
    assert!(has_action(
        &swapped.store,
        LICENSE_SYSTEM_ACTOR,
        "HOST_DRIFT_DETECTED"
    ));

    let refused = call(
        swapped.addr(),
        "POST",
        "/api/v1/license/rebind",
        &site.supervisor,
        b"",
    )
    .await;
    assert_eq!(refused.status, 403, "{}", refused.body);
    let rebound = call(
        swapped.addr(),
        "POST",
        "/api/v1/license/rebind",
        &site.admin,
        b"",
    )
    .await;
    assert_eq!(rebound.status, 200, "{}", rebound.body);
    assert_eq!(rebound.json()["hardware_fingerprint"], fingerprint.as_str());
    assert_eq!(
        rebound.json()["license"]["status"],
        "valid",
        "{}",
        rebound.body
    );
    assert!(has_action(
        &swapped.store,
        ADMIN_ACTOR,
        "FINGERPRINT_REBOUND"
    ));
    swapped.stop().await;

    let again = boot(&site, host_b(), IN_TERM).await;
    assert_eq!(license(&again, &site).await["status"], "valid");
    again.stop().await;
}

/// Service that records every start and stop the license upkeep asks for.
#[derive(Debug, Default)]
struct RecordingService {
    running: bool,
    calls: Arc<Mutex<Vec<&'static str>>>,
}

impl EntitledService for RecordingService {
    fn is_running(&self) -> bool {
        self.running
    }

    fn start(&mut self) -> Result<(), EdgeEnterpriseError> {
        self.running = true;
        self.calls.lock().expect("calls").push("start");
        Ok(())
    }

    fn stop(&mut self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        self.running = false;
        self.calls.lock().expect("calls").push("stop");
        Box::pin(async {})
    }
}

#[tokio::test]
async fn license_upkeep_starts_and_stops_hub_sync_as_the_entitlement_changes() {
    let site = Site::new();
    let node = boot(&site, host_a(), IN_TERM).await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let service = RecordingService {
        running: false,
        calls: Arc::clone(&calls),
    };
    let mut upkeep = LicenseUpkeep::new(node.server.clone(), Arc::clone(&node.port))
        .with_service(EdgeCapability::HubSync, Box::new(service));

    upkeep.tick().await;
    assert!(
        calls.lock().expect("calls").is_empty(),
        "Community grants no HubSync"
    );

    activate_primary(&node, &site).await;
    upkeep.tick().await;
    upkeep.tick().await;
    assert_eq!(*calls.lock().expect("calls"), ["start"], "started once");

    let revoked = call(
        node.addr(),
        "POST",
        "/api/v1/license/delegations",
        &site.admin,
        rotation_cert(),
    )
    .await;
    assert_eq!(
        revoked.json()["license"]["status"],
        "community",
        "{}",
        revoked.body
    );
    upkeep.tick().await;
    assert_eq!(*calls.lock().expect("calls"), ["start", "stop"]);

    upkeep.tick().await;
    assert_eq!(
        *calls.lock().expect("calls"),
        ["start", "stop"],
        "stays stopped"
    );
    node.stop().await;
}

#[tokio::test]
async fn clock_high_water_mark_survives_restart_and_flags_rollback() {
    let site = Site::new();
    let later = ISSUED_AT + 100 * DAY_MS;
    let node = boot(&site, host_a(), later).await;
    activate_primary(&node, &site).await;
    node.stop().await;
    assert!(site.high_water_mark() >= later, "mark persisted at install");

    let rolled_back = boot(&site, host_a(), later - 20 * DAY_MS).await;
    let view = license(&rolled_back, &site).await;
    assert_eq!(view["status"], "grace", "{view}");
    assert_eq!(view["grace_reason"], "clock_rollback");
    rolled_back
        .server
        .flush_license_audit_events()
        .await
        .expect("flush audit");
    assert!(has_action(
        &rolled_back.store,
        LICENSE_SYSTEM_ACTOR,
        "CLOCK_ROLLBACK_DETECTED"
    ));
    assert!(site.high_water_mark() >= later, "mark never moves back");
    rolled_back.stop().await;
}

#[tokio::test]
async fn forward_clock_spike_keeps_the_license_valid_and_is_audited() {
    let site = Site::new();
    let node = boot(&site, host_a(), IN_TERM).await;
    activate_primary(&node, &site).await;

    node.license_clock.spike(EXPIRES_AT + 400 * DAY_MS);
    let view = license(&node, &site).await;
    assert_eq!(view["status"], "valid", "{view}");
    node.server
        .flush_license_audit_events()
        .await
        .expect("flush audit");
    assert!(has_action(
        &node.store,
        LICENSE_SYSTEM_ACTOR,
        "CLOCK_FORWARD_JUMP_DETECTED"
    ));
    node.port.persist_high_water().expect("persist mark");
    assert!(
        site.high_water_mark() < EXPIRES_AT,
        "the spike never reaches the persisted mark"
    );
    node.stop().await;
}

#[tokio::test]
async fn failed_license_writes_leave_nothing_trusted_or_active() {
    let site = Site::new();
    let node = boot(&site, host_a(), IN_TERM).await;
    let addr = node.addr();
    let fingerprint = node.port.provider().fingerprint();

    // A directory where the next state file goes makes its atomic write fail.
    let delegation_blocker = site.license_dir().join("delegation-0001.ldc");
    std::fs::create_dir(&delegation_blocker).expect("block the delegation write");
    let cert = call(
        addr,
        "POST",
        "/api/v1/license/delegations",
        &site.admin,
        primary_cert(),
    )
    .await;
    assert_eq!(cert.status, 500, "{}", cert.body);
    let untrusted = call(
        addr,
        "POST",
        "/api/v1/license/zlic",
        &site.admin,
        &primary_zlic(&fingerprint),
    )
    .await;
    assert_eq!(
        untrusted.status, 400,
        "an unpersisted delegation is not trusted: {}",
        untrusted.body
    );
    assert!(!has_action(&node.store, ADMIN_ACTOR, "DELEGATION_IMPORTED"));

    std::fs::remove_dir(&delegation_blocker).expect("unblock the delegation write");
    let license_blocker = site.license_dir().join("license.zlic");
    std::fs::create_dir(&license_blocker).expect("block the license write");
    import_primary_delegation(&node, &site).await;
    let installed = call(
        addr,
        "POST",
        "/api/v1/license/zlic",
        &site.admin,
        &primary_zlic(&fingerprint),
    )
    .await;
    assert_eq!(installed.status, 500, "{}", installed.body);
    let view = license(&node, &site).await;
    assert_eq!(view["status"], "community", "{view}");
    assert!(!node.port.is_enabled(EdgeCapability::AirGapDiagnostics));
    node.server
        .flush_license_audit_events()
        .await
        .expect("flush audit");
    assert!(!has_action(&node.store, ADMIN_ACTOR, "LICENSE_INSTALLED"));
    node.stop().await;
}
