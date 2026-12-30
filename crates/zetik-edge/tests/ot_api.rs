//! Integration tests for the OT Bridge REST/SSE API and the inline coder routing (EPIC 4.1).

// Rust guideline compliant 2026-12-14

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and end-to-end assertions"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CborValue, CreateOtVisionCameraInput, CreatePrinterEndpointInput,
    CreatePrinterPoolInput, EdgeCapability, EdgeEvent, EdgeServer, EdgeServerConfig,
    EdgeServerHandle, EdgeStore, EdgeStoreConfig, EntitlementProvider, FailoverTrigger, IsoGrade,
    ManualClock, OtBridgePort, OtBridgeStatus, OtEscalationPolicyRecord, OtHandshakeEvent,
    OtHandshakePhase, OtPlcProfileInput, OtPlcProfileRecord, OtVisionCameraRecord, PlcProtocol,
    decode_deterministic_cbor, is_coder_protocol,
};
use zetik_spool::PoolRole;

const T0_MS: i64 = 1_760_000_000_000;
const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

#[derive(Debug)]
struct EnterpriseEntitlement;

impl EntitlementProvider for EnterpriseEntitlement {
    fn is_enabled(&self, _capability: EdgeCapability) -> bool {
        true
    }

    fn edition_label(&self) -> &'static str {
        "enterprise"
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    store: EdgeStore,
    server: EdgeServer,
    handle: EdgeServerHandle,
    auth: String,
}

impl Rig {
    fn addr(&self) -> SocketAddr {
        self.handle.local_addr()
    }

    async fn send(&self, method: &str, path: &str, body: Option<&serde_json::Value>) -> Response {
        request(self.addr(), method, path, &self.auth, body).await
    }
}

async fn rig(configure: impl FnOnce(&mut EdgeServerConfig), seed: impl FnOnce(&EdgeStore)) -> Rig {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[41_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let admin = store
        .create_api_key("ot-admin", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    seed(&store);
    let mut config = EdgeServerConfig::default();
    configure(&mut config);
    let server = EdgeServer::new(store.clone(), clock, config).expect("server");
    let handle = server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    Rig {
        _dir: dir,
        store,
        server,
        handle,
        auth: format!("Bearer {}", admin.api_key),
    }
}

fn enterprise(config: &mut EdgeServerConfig) {
    config.entitlement = Arc::new(EnterpriseEntitlement);
}

struct Response {
    status: u16,
    body: String,
}

impl Response {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).expect("JSON body")
    }
}

async fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    auth: &str,
    body: Option<&serde_json::Value>,
) -> Response {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let payload = body.map(ToString::to_string).unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nAuthorization: {auth}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
        payload.len()
    );
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("HTTP delimiter");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("HTTP status");
    Response {
        status,
        body: body.to_owned(),
    }
}

fn seed_pool(store: &EdgeStore, pool_id: &str) {
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some(pool_id.to_owned()),
            site_id: "site-1".to_owned(),
            name: pool_id.to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("pool");
}

fn seed_endpoint(store: &EdgeStore, pool_id: &str, id: &str, protocol: &str, port: u16) {
    seed_endpoint_with_role(store, pool_id, id, protocol, port, PoolRole::Primary);
}

fn seed_endpoint_with_role(
    store: &EdgeStore,
    pool_id: &str,
    id: &str,
    protocol: &str,
    port: u16,
    role: PoolRole,
) {
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some(id.to_owned()),
            pool_id: pool_id.to_owned(),
            name: id.to_owned(),
            host: "127.0.0.1".to_owned(),
            port,
            protocol: protocol.to_owned(),
            role,
            dpi: 300,
            head_max_um: 1_000_000_000,
        })
        .expect("endpoint");
}

/// Seeds a two-printer active/standby pool for the failover tests.
fn seed_failover_pool(store: &EdgeStore) {
    seed_pool(store, "pool-fo");
    seed_endpoint_with_role(store, "pool-fo", "prn-a", "ZPL", 19_301, PoolRole::Primary);
    seed_endpoint_with_role(
        store,
        "pool-fo",
        "prn-b",
        "ZPL",
        19_302,
        PoolRole::StandbyFailover,
    );
}

/// Reads the `manual` flag of the only `FAILOVER_TRIGGERED` ledger entry.
fn failover_manual_flag(store: &EdgeStore) -> CborValue {
    let entries = store.read_ledger_entries(1, 256).expect("read ledger");
    let failovers: Vec<_> = entries
        .iter()
        .filter(|entry| entry.event_type == "FAILOVER_TRIGGERED")
        .collect();
    assert_eq!(failovers.len(), 1, "exactly one failover is recorded");
    let CborValue::Map(payload) =
        decode_deterministic_cbor(&failovers[0].payload_cbor).expect("decode payload")
    else {
        panic!("FAILOVER_TRIGGERED payload is a map");
    };
    payload.get("manual").cloned().expect("manual flag")
}

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn ot_api_types_are_send_and_sync() {
    assert_send_sync::<OtPlcProfileInput>();
    assert_send_sync::<OtPlcProfileRecord>();
    assert_send_sync::<CreateOtVisionCameraInput>();
    assert_send_sync::<OtVisionCameraRecord>();
    assert_send_sync::<OtEscalationPolicyRecord>();
    assert_send_sync::<OtHandshakeEvent>();
    assert_send_sync::<OtHandshakePhase>();
    assert_send_sync::<FailoverTrigger>();
}

#[test]
fn only_coder_protocols_are_inline_coders() {
    assert!(is_coder_protocol("CODER_DOMINO"));
    assert!(is_coder_protocol("CODER_MARKEM"));
    assert!(is_coder_protocol("CODER_VIDEOJET"));
    assert!(!is_coder_protocol("ZPL"));
    assert!(!is_coder_protocol("RAW"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn coder_endpoints_are_never_spooled_as_raw_tcp_printers() {
    let rig = rig(enterprise, |store| {
        seed_pool(store, "pool-mixed");
        seed_endpoint(store, "pool-mixed", "prn-zpl", "ZPL", 9100);
        seed_endpoint(store, "pool-mixed", "coder-1", "CODER_DOMINO", 9200);
        seed_pool(store, "pool-coders");
        seed_endpoint(store, "pool-coders", "coder-2", "CODER_VIDEOJET", 3100);
    })
    .await;

    let states = rig.server.pool_states().await.expect("pool states");
    let mixed = states
        .iter()
        .find(|pool| pool.pool_id == "pool-mixed")
        .expect("mixed pool is spooled");
    let spooled: Vec<&str> = mixed.printers.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(spooled, ["prn-zpl"]);
    let coders = states
        .iter()
        .find(|pool| pool.pool_id == "pool-coders")
        .expect("coder pool is listed");
    assert!(
        coders.printers.is_empty(),
        "a coder-only pool has no raw TCP spooler"
    );

    let report = rig.send("GET", "/api/v1/system/self-test", None).await;
    assert_eq!(report.status, 200, "{}", report.body);
    assert_eq!(report.json()["pools_checked"], 1);
    rig.handle.shutdown().await;
    drop(rig.store);
}

#[derive(Debug, Default)]
struct CountingBridge {
    reloads: std::sync::atomic::AtomicUsize,
}

impl OtBridgePort for CountingBridge {
    fn status(&self) -> OtBridgeStatus {
        OtBridgeStatus::default()
    }

    fn reload(&self) {
        self.reloads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

fn profile_body(line_id: &str) -> serde_json::Value {
    serde_json::json!({
        "endpoint_url": "127.0.0.1:1502",
        "pool_id": "pool-line",
        "profile": {
            "line_id": line_id,
            "protocol": "MODBUS",
            "trigger_seq": "hr:100:2",
            "ack_seq": "hr:102:2",
            "reject_code": "hr:104",
            "line_stop": "coil:3",
            "variables": { "lot": "hr:110:8" }
        }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn community_refuses_every_ot_route_naming_enterprise() {
    let rig = rig(|_| {}, |_| {}).await;
    let routes = [
        ("GET", "/api/v1/ot/profiles"),
        ("POST", "/api/v1/ot/profiles"),
        ("GET", "/api/v1/ot/profiles/line-1"),
        ("PUT", "/api/v1/ot/profiles/line-1"),
        ("DELETE", "/api/v1/ot/profiles/line-1"),
        ("GET", "/api/v1/ot/cameras"),
        ("POST", "/api/v1/ot/cameras"),
        ("DELETE", "/api/v1/ot/cameras/cam-1"),
        ("GET", "/api/v1/ot/escalation-policies/line-1"),
        ("PUT", "/api/v1/ot/escalation-policies/line-1"),
        ("GET", "/api/v1/ot/coders"),
        ("POST", "/api/v1/ot/coders"),
        ("DELETE", "/api/v1/ot/coders/coder-1"),
        ("GET", "/api/v1/ot/events"),
    ];
    let body = serde_json::json!({});
    for (method, path) in routes {
        let response = rig.send(method, path, Some(&body)).await;
        assert_eq!(response.status, 403, "{method} {path}: {}", response.body);
        assert!(
            response.body.contains("Enterprise"),
            "{method} {path}: {}",
            response.body
        );
    }
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn profile_crud_validates_input_and_reloads_the_bridge() {
    let bridge = Arc::new(CountingBridge::default());
    let port: Arc<dyn OtBridgePort> = bridge.clone();
    let rig = rig(
        |config| {
            enterprise(config);
            config.ot_bridge = port;
        },
        |store| seed_pool(store, "pool-line"),
    )
    .await;

    let created = rig
        .send("POST", "/api/v1/ot/profiles", Some(&profile_body("line-1")))
        .await;
    assert_eq!(created.status, 201, "{}", created.body);
    let record = created.json();
    assert_eq!(record["line_id"], "line-1");
    assert_eq!(record["protocol"], "MODBUS");
    assert_eq!(record["profile"]["variables"]["lot"], "hr:110:8");
    assert_eq!(record["enabled"], true);

    let duplicate = rig
        .send("POST", "/api/v1/ot/profiles", Some(&profile_body("line-1")))
        .await;
    assert_eq!(duplicate.status, 409, "{}", duplicate.body);

    let mut invalid = profile_body("line-2");
    invalid["profile"]["trigger_seq"] = serde_json::json!("  ");
    let refused = rig
        .send("POST", "/api/v1/ot/profiles", Some(&invalid))
        .await;
    assert_eq!(refused.status, 400, "{}", refused.body);

    let mut unknown_pool = profile_body("line-3");
    unknown_pool["pool_id"] = serde_json::json!("pool-missing");
    let refused = rig
        .send("POST", "/api/v1/ot/profiles", Some(&unknown_pool))
        .await;
    assert_eq!(refused.status, 409, "{}", refused.body);

    let listed = rig.send("GET", "/api/v1/ot/profiles", None).await;
    assert_eq!(listed.status, 200);
    assert_eq!(listed.json().as_array().map(Vec::len), Some(1));

    let mut update = profile_body("line-1");
    update["enabled"] = serde_json::json!(false);
    update["endpoint_url"] = serde_json::json!("127.0.0.1:1503");
    let updated = rig
        .send("PUT", "/api/v1/ot/profiles/line-1", Some(&update))
        .await;
    assert_eq!(updated.status, 200, "{}", updated.body);
    assert_eq!(updated.json()["enabled"], false);

    let mismatch = rig
        .send("PUT", "/api/v1/ot/profiles/line-9", Some(&update))
        .await;
    assert_eq!(mismatch.status, 400, "{}", mismatch.body);

    let fetched = rig.send("GET", "/api/v1/ot/profiles/line-1", None).await;
    assert_eq!(fetched.status, 200);
    assert_eq!(fetched.json()["endpoint_url"], "127.0.0.1:1503");

    let deleted = rig.send("DELETE", "/api/v1/ot/profiles/line-1", None).await;
    assert_eq!(deleted.status, 204, "{}", deleted.body);
    let missing = rig.send("GET", "/api/v1/ot/profiles/line-1", None).await;
    assert_eq!(missing.status, 404);
    let missing = rig.send("DELETE", "/api/v1/ot/profiles/line-1", None).await;
    assert_eq!(missing.status, 404);

    assert_eq!(
        bridge.reloads.load(std::sync::atomic::Ordering::SeqCst),
        3,
        "create, update and delete each reload the bridge"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn modbus_server_profile_round_trips_and_validates_bind_address_and_ack_width() {
    let rig = rig(enterprise, |store| seed_pool(store, "pool-line")).await;

    let mut body = profile_body("line-ms-1");
    body["endpoint_url"] = serde_json::json!("127.0.0.1:15020");
    body["profile"]["protocol"] = serde_json::json!("MODBUS_SERVER");

    let created = rig.send("POST", "/api/v1/ot/profiles", Some(&body)).await;
    assert_eq!(created.status, 201, "{}", created.body);
    let record = created.json();
    assert_eq!(record["line_id"], "line-ms-1");
    assert_eq!(record["protocol"], "MODBUS_SERVER");
    assert_eq!(record["endpoint_url"], "127.0.0.1:15020");

    let fetched = rig.send("GET", "/api/v1/ot/profiles/line-ms-1", None).await;
    assert_eq!(fetched.status, 200, "{}", fetched.body);
    assert_eq!(fetched.json()["protocol"], "MODBUS_SERVER");

    // IPv6 and hostname bind addresses are also accepted.
    let mut ipv6 = body.clone();
    ipv6["endpoint_url"] = serde_json::json!("[::1]:15021");
    let updated = rig
        .send("PUT", "/api/v1/ot/profiles/line-ms-1", Some(&ipv6))
        .await;
    assert_eq!(updated.status, 200, "{}", updated.body);
    assert_eq!(updated.json()["endpoint_url"], "[::1]:15021");

    // Invalid bind addresses must be rejected with 400.
    for bad_addr in [
        "127.0.0.1",
        "127.0.0.1:0",
        "127.0.0.1:70000",
        ":502",
        "modbus://127.0.0.1:502",
        "127.0.0.1:502/path",
        "bad host:502",
        "[::1]",
    ] {
        let mut bad = body.clone();
        bad["profile"]["line_id"] = serde_json::json!("line-ms-bad-addr");
        bad["endpoint_url"] = serde_json::json!(bad_addr);
        let refused = rig.send("POST", "/api/v1/ot/profiles", Some(&bad)).await;
        assert_eq!(
            refused.status, 400,
            "expected 400 for invalid bind addr `{bad_addr}`, got {}: {}",
            refused.status, refused.body
        );
    }

    // Narrow ack_seq must be rejected just like PlcProtocol::Modbus.
    let mut narrow_ack = body.clone();
    narrow_ack["profile"]["line_id"] = serde_json::json!("line-ms-narrow-ack");
    narrow_ack["profile"]["trigger_seq"] = serde_json::json!("hr:100:2");
    narrow_ack["profile"]["ack_seq"] = serde_json::json!("hr:102:1");
    let refused = rig
        .send("POST", "/api/v1/ot/profiles", Some(&narrow_ack))
        .await;
    assert_eq!(refused.status, 400, "{}", refused.body);

    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn camera_and_escalation_policy_crud_round_trip() {
    let rig = rig(enterprise, |store| {
        seed_pool(store, "pool-line");
        seed_endpoint(store, "pool-line", "prn-1", "ZPL", 9100);
    })
    .await;

    let camera = serde_json::json!({
        "id": "cam-1",
        "line_id": "line-1",
        "name": "exit camera",
        "vendor": "KEYENCE",
        "host": "127.0.0.1",
        "port": 9004,
        "printer_endpoint_id": "prn-1"
    });
    let created = rig.send("POST", "/api/v1/ot/cameras", Some(&camera)).await;
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(created.json()["vendor"], "KEYENCE");

    let duplicate = rig.send("POST", "/api/v1/ot/cameras", Some(&camera)).await;
    assert_eq!(duplicate.status, 409, "{}", duplicate.body);

    let mut bad_port = camera.clone();
    bad_port["id"] = serde_json::json!("cam-2");
    bad_port["port"] = serde_json::json!(0);
    let refused = rig
        .send("POST", "/api/v1/ot/cameras", Some(&bad_port))
        .await;
    assert_eq!(refused.status, 400, "{}", refused.body);

    let mut bad_vendor = camera.clone();
    bad_vendor["vendor"] = serde_json::json!("ACME");
    let refused = rig
        .send("POST", "/api/v1/ot/cameras", Some(&bad_vendor))
        .await;
    assert!(
        refused.status == 400 || refused.status == 422,
        "{}",
        refused.body
    );

    let listed = rig
        .send("GET", "/api/v1/ot/cameras?line_id=line-1", None)
        .await;
    assert_eq!(listed.status, 200);
    assert_eq!(listed.json().as_array().map(Vec::len), Some(1));
    let other = rig
        .send("GET", "/api/v1/ot/cameras?line_id=line-2", None)
        .await;
    assert_eq!(other.json().as_array().map(Vec::len), Some(0));

    let deleted = rig.send("DELETE", "/api/v1/ot/cameras/cam-1", None).await;
    assert_eq!(deleted.status, 204, "{}", deleted.body);
    let missing = rig.send("DELETE", "/api/v1/ot/cameras/cam-1", None).await;
    assert_eq!(missing.status, 404);

    let default = rig
        .send("GET", "/api/v1/ot/escalation-policies/line-1", None)
        .await;
    assert_eq!(default.status, 200, "{}", default.body);
    let json = default.json();
    assert_eq!(json["policy"]["grade_c_action"], "WARN_ONLY");
    assert_eq!(json["policy"]["failover_after_consecutive_failures"], 3);
    assert!(json["updated_at"].is_null());

    let strict = serde_json::json!({
        "grade_c_action": "EJECT_CARTON",
        "diverter_enabled": true,
        "failover_after_consecutive_failures": 1
    });
    let stored = rig
        .send(
            "PUT",
            "/api/v1/ot/escalation-policies/line-1",
            Some(&strict),
        )
        .await;
    assert_eq!(stored.status, 200, "{}", stored.body);
    let reread = rig
        .send("GET", "/api/v1/ot/escalation-policies/line-1", None)
        .await;
    let json = reread.json();
    assert_eq!(json["policy"]["grade_c_action"], "EJECT_CARTON");
    assert_eq!(json["policy"]["diverter_enabled"], true);
    assert_eq!(json["policy"]["failover_after_consecutive_failures"], 1);
    assert!(json["updated_at"].is_string());

    let zero = serde_json::json!({
        "grade_c_action": "WARN_ONLY",
        "diverter_enabled": false,
        "failover_after_consecutive_failures": 0
    });
    let refused = rig
        .send("PUT", "/api/v1/ot/escalation-policies/line-1", Some(&zero))
        .await;
    assert!(
        refused.status == 400 || refused.status == 422,
        "{}",
        refused.body
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn coder_crud_accepts_only_coder_protocols() {
    let rig = rig(enterprise, |store| seed_pool(store, "pool-coders")).await;
    let coder = serde_json::json!({
        "id": "coder-1",
        "pool_id": "pool-coders",
        "name": "line 1 coder",
        "host": "127.0.0.1",
        "port": 9200,
        "protocol": "CODER_MARKEM",
        "role": "PRIMARY",
        "dpi": 300,
        "head_max_um": 1_000_000_000_i64
    });
    let created = rig.send("POST", "/api/v1/ot/coders", Some(&coder)).await;
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(created.json()["protocol"], "CODER_MARKEM");

    let mut thermal = coder.clone();
    thermal["id"] = serde_json::json!("prn-2");
    thermal["name"] = serde_json::json!("thermal");
    thermal["protocol"] = serde_json::json!("ZPL");
    let refused = rig.send("POST", "/api/v1/ot/coders", Some(&thermal)).await;
    assert_eq!(refused.status, 400, "{}", refused.body);

    // The coder driver takes an IP address only, so a host name is never saved.
    let mut named = coder.clone();
    named["id"] = serde_json::json!("coder-2");
    named["name"] = serde_json::json!("line 2 coder");
    named["host"] = serde_json::json!("coder.local");
    let refused = rig.send("POST", "/api/v1/ot/coders", Some(&named)).await;
    assert_eq!(refused.status, 400, "{}", refused.body);
    assert!(refused.body.contains("coder.local"), "{}", refused.body);

    let listed = rig.send("GET", "/api/v1/ot/coders", None).await;
    assert_eq!(listed.status, 200);
    let ids: Vec<String> = listed
        .json()
        .as_array()
        .expect("array")
        .iter()
        .filter_map(|c| c["id"].as_str().map(ToOwned::to_owned))
        .collect();
    assert_eq!(ids, ["coder-1"]);

    let deleted = rig.send("DELETE", "/api/v1/ot/coders/coder-1", None).await;
    assert_eq!(deleted.status, 204, "{}", deleted.body);
    let missing = rig.send("DELETE", "/api/v1/ot/coders/coder-1", None).await;
    assert_eq!(missing.status, 404);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ot_events_stream_live_handshake_telemetry() {
    let rig = rig(enterprise, |_| {}).await;
    let mut stream = TcpStream::connect(rig.addr()).await.expect("connect");
    let req = format!(
        "GET /api/v1/ot/events HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: {}\r\n\r\n",
        rig.auth
    );
    stream.write_all(req.as_bytes()).await.expect("write");

    let mut seen = String::new();
    let mut buf = [0_u8; 4096];
    let mut ticker = tokio::time::interval(std::time::Duration::from_millis(20));
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while !seen.contains("ot_handshake") {
        assert!(tokio::time::Instant::now() < deadline, "no event: {seen}");
        ticker.tick().await;
        rig.server
            .publish_event(EdgeEvent::OtHandshake(Box::new(OtHandshakeEvent {
                line_id: "line-1".to_owned(),
                protocol: PlcProtocol::OpcUa,
                trigger_seq: 7,
                phase: OtHandshakePhase::AckSeq,
                job_id: Some("job-1".to_owned()),
                grade: Some(IsoGrade::B),
                reject_code: None,
                replayed: false,
            })));
        if let Ok(Ok(read)) =
            tokio::time::timeout(std::time::Duration::from_millis(50), stream.read(&mut buf)).await
        {
            seen.push_str(&String::from_utf8_lossy(&buf[..read]));
        }
    }
    assert!(seen.starts_with("HTTP/1.1 200"), "{seen}");
    assert!(seen.contains("\"phase\":\"ACK_SEQ\""), "{seen}");
    assert!(seen.contains("\"grade\":\"B\""), "{seen}");
    drop(stream);
    rig.handle.shutdown().await;
}

fn handshake_event() -> EdgeEvent {
    EdgeEvent::OtHandshake(Box::new(OtHandshakeEvent {
        line_id: "line-1".to_owned(),
        protocol: PlcProtocol::OpcUa,
        trigger_seq: 7,
        phase: OtHandshakePhase::AckSeq,
        job_id: Some("job-1".to_owned()),
        grade: Some(IsoGrade::B),
        reject_code: None,
        replayed: false,
    }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn generic_event_stream_never_carries_ot_handshake_telemetry() {
    let rig = rig(enterprise, |_| {}).await;
    let supervisor = rig
        .store
        .create_api_key("cockpit", ApiKeyScope::Supervise, None, "test-bootstrap")
        .expect("supervise key");
    let mut stream = TcpStream::connect(rig.addr()).await.expect("connect");
    let req = format!(
        "GET /api/v1/events HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\n\r\n",
        supervisor.api_key
    );
    stream.write_all(req.as_bytes()).await.expect("write");

    // Each round publishes a handshake, then a sentinel. The broadcast keeps
    // order, so a forwarded handshake would reach the stream before the sentinel.
    let mut seen = String::new();
    let mut buf = [0_u8; 4096];
    let mut ticker = tokio::time::interval(std::time::Duration::from_millis(20));
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while !seen.contains("printer_faulted") {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no sentinel: {seen}"
        );
        ticker.tick().await;
        rig.server.publish_event(handshake_event());
        rig.server.publish_event(EdgeEvent::PrinterFaulted {
            pool_id: "pool-1".to_owned(),
            printer_id: "prn-1".to_owned(),
            reason: "sentinel".to_owned(),
        });
        if let Ok(Ok(read)) =
            tokio::time::timeout(std::time::Duration::from_millis(50), stream.read(&mut buf)).await
        {
            seen.push_str(&String::from_utf8_lossy(&buf[..read]));
        }
    }
    assert!(seen.starts_with("HTTP/1.1 200"), "{seen}");
    assert!(
        !seen.contains("ot_handshake"),
        "OT telemetry is Admin-only and stays on /api/v1/ot/events: {seen}"
    );
    drop(stream);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn generic_printer_route_refuses_coder_protocols() {
    let rig = rig(|_| {}, |store| seed_pool(store, "pool-line")).await;
    for protocol in ["CODER_MARKEM", "coder_domino"] {
        let body = serde_json::json!({
            "id": "coder-x",
            "name": "sneaky coder",
            "host": "127.0.0.1",
            "port": 9200,
            "protocol": protocol
        });
        let refused = rig
            .send("POST", "/api/v1/pools/pool-line/printers", Some(&body))
            .await;
        assert_eq!(refused.status, 400, "{protocol}: {}", refused.body);
        assert!(
            refused.body.contains("/api/v1/ot/coders"),
            "{protocol}: {}",
            refused.body
        );
    }
    assert!(
        rig.store
            .list_printer_endpoints(None)
            .expect("endpoints")
            .iter()
            .all(|endpoint| endpoint.id != "coder-x"),
        "the refused coder is not stored"
    );

    let thermal = serde_json::json!({
        "id": "prn-ok",
        "name": "thermal",
        "host": "127.0.0.1",
        "port": 9100,
        "protocol": "ZPL"
    });
    let created = rig
        .send("POST", "/api/v1/pools/pool-line/printers", Some(&thermal))
        .await;
    assert_eq!(created.status, 201, "{}", created.body);
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn operator_failover_is_recorded_as_manual() {
    let rig = rig(|_| {}, seed_failover_pool).await;
    let body = serde_json::json!({ "from_printer_id": "prn-a", "reason": "Ribbon Out" });
    let response = rig
        .send("POST", "/api/v1/pools/pool-fo/failover", Some(&body))
        .await;
    assert_eq!(response.status, 200, "{}", response.body);
    assert_eq!(failover_manual_flag(&rig.store), CborValue::Bool(true));
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn automatic_failover_is_recorded_as_not_manual() {
    let rig = rig(|_| {}, seed_failover_pool).await;
    rig.server
        .fail_over_printer(
            "pool-fo",
            "prn-a",
            "vision grade D",
            "ot-vision",
            FailoverTrigger::Automatic,
        )
        .await
        .expect("automatic failover");
    assert_eq!(failover_manual_flag(&rig.store), CborValue::Bool(false));
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn modbus_profile_refuses_an_ack_narrower_than_the_trigger() {
    let rig = rig(enterprise, |store| seed_pool(store, "pool-line")).await;
    let mut narrow = profile_body("line-1");
    narrow["profile"]["ack_seq"] = serde_json::json!("hr:102");
    let refused = rig.send("POST", "/api/v1/ot/profiles", Some(&narrow)).await;
    assert_eq!(refused.status, 400, "{}", refused.body);
    assert!(refused.body.contains("ack_seq"), "{}", refused.body);

    let created = rig
        .send("POST", "/api/v1/ot/profiles", Some(&profile_body("line-1")))
        .await;
    assert_eq!(created.status, 201, "{}", created.body);
    let refused = rig
        .send("PUT", "/api/v1/ot/profiles/line-1", Some(&narrow))
        .await;
    assert_eq!(refused.status, 400, "{}", refused.body);

    let mut wider = profile_body("line-2");
    wider["profile"]["ack_seq"] = serde_json::json!("hr:120:4");
    let accepted = rig.send("POST", "/api/v1/ot/profiles", Some(&wider)).await;
    assert_eq!(accepted.status, 201, "{}", accepted.body);
    rig.handle.shutdown().await;
}
