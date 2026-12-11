//! Flight Recorder persistence, FIFO eviction, and the `.zdiag` export route (issue #145).
//!
//! Every socket is on loopback and every stored timestamp comes from a manual clock.

// Rust guideline compliant 2026-12-11

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tempfile::{TempDir, tempdir};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_assist::{
    FlightRecorderFrame, PrinterProfile, PrinterStatusSnapshot, ZETIK_SUPPORT_ZDIAG_KEY_ID,
    ZdiagRecipient, open_zdiag, read_zdiag_header,
};
use zetik_crypto::{CompositeSigningKey, HybridDecapsulationKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, EdgeCapability, EdgeError, EdgeServer, EdgeServerConfig, EdgeStore,
    EdgeStoreConfig, EntitlementProvider, FLIGHT_RECORDER_MAX_BYTES, FLIGHT_RECORDER_MAX_FRAMES,
    FlightRecorderUsage, ManualClock, SUPPORT_ASSIST_ACTION_EVENT_TYPE, ZDIAG_MEDIA_TYPE,
    decode_deterministic_cbor,
};

/// 2026-12-11T00:00:00Z, the instant every test clock starts at.
const T0_MS: i64 = 1_796_947_200_000;
const T0_RFC3339: &str = "2026-12-11T00:00:00.000Z";

const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
const EXPORT_PATH: &str = "/api/v1/assist/zdiag/export";

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn flight_recorder_types_are_send_and_sync() {
    assert_send_sync::<FlightRecorderUsage>();
}

/// License policy of an Enterprise edge: every capability is enabled.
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

fn signing_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[145_u8; 64]).expect("key")
}

fn open_store(dir: &TempDir) -> EdgeStore {
    EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        signing_key(),
        Arc::new(ManualClock::new(T0_MS)),
    )
    .expect("store")
}

fn decapsulation_key(seed: u8) -> HybridDecapsulationKey {
    HybridDecapsulationKey::from_seed(SuiteId::X25519MlKem1024Aes256Gcm, &[seed; 64])
        .expect("decapsulation key")
}

fn recipient(key_id: &str, key: &HybridDecapsulationKey) -> ZdiagRecipient {
    ZdiagRecipient::new(key_id, key.encapsulation_key()).expect("recipient")
}

/// A frame carrying customer data in every free-text field the scrubber covers.
fn sample_frame(job_id: &str) -> FlightRecorderFrame {
    let mut fault_metadata = BTreeMap::new();
    fault_metadata.insert("operator".to_owned(), "Jean Dupont".to_owned());
    fault_metadata.insert("printer_ip".to_owned(), "10.42.7.19".to_owned());
    FlightRecorderFrame {
        recorded_at_utc: "2026-12-11T09:59:58.120Z".to_owned(),
        job_id: Some(job_id.to_owned()),
        template_commit_id: Some("c0ffee".to_owned()),
        template_ir_json: Some(r#"{"schema":"label"}"#.to_owned()),
        variables_json: Some(r#"{"customer":"ACME Pharma","lot":"LOT42"}"#.to_owned()),
        printer: PrinterProfile {
            printer_id: "Line4Lyon".to_owned(),
            host: Some("prn-lyon.acme.local".to_owned()),
            protocol: "ZPL2".to_owned(),
            dpi: 300,
        },
        payload: b"^XA^FO20,20^FDACME Pharma^FS^XZ".to_vec(),
        status: Some(PrinterStatusSnapshot {
            ribbon_out: true,
            ..PrinterStatusSnapshot::default()
        }),
        fault_kind: Some("ribbon_out".to_owned()),
        fault_metadata,
    }
}

fn frame_with_payload(job_id: &str, payload_len: usize) -> FlightRecorderFrame {
    FlightRecorderFrame {
        payload: vec![b'A'; payload_len],
        ..sample_frame(job_id)
    }
}

fn job_ids(store: &EdgeStore) -> Vec<String> {
    store
        .list_flight_frames()
        .expect("list frames")
        .into_iter()
        .map(|frame| frame.job_id.expect("job id"))
        .collect()
}

#[test]
fn frames_survive_a_store_restart_in_recording_order() {
    let dir = tempdir().expect("tempdir");
    {
        let store = open_store(&dir);
        store
            .record_flight_frame(&sample_frame("job-1"))
            .expect("record");
        store
            .record_flight_frame(&sample_frame("job-2"))
            .expect("record");
    }

    let reopened = open_store(&dir);
    let frames = reopened.list_flight_frames().expect("list frames");
    assert_eq!(frames, vec![sample_frame("job-1"), sample_frame("job-2")]);
    assert_eq!(
        reopened.flight_recorder_usage().expect("usage").frame_count,
        2
    );
}

#[test]
fn the_frame_over_the_count_cap_evicts_the_oldest_frame() {
    let dir = tempdir().expect("tempdir");
    let store = open_store(&dir);
    let cap = usize::try_from(FLIGHT_RECORDER_MAX_FRAMES).expect("cap fits usize");
    assert_eq!(cap, 1_000);

    for index in 0..=cap {
        store
            .record_flight_frame(&frame_with_payload(&format!("job-{index}"), 4))
            .expect("record");
    }

    let ids = job_ids(&store);
    assert_eq!(ids.len(), cap);
    assert_eq!(ids.first().map(String::as_str), Some("job-1"));
    assert_eq!(ids.last().map(String::as_str), Some("job-1000"));
}

#[test]
fn the_frame_over_the_size_cap_evicts_the_oldest_frames_first() {
    let dir = tempdir().expect("tempdir");
    let store = open_store(&dir);
    assert_eq!(FLIGHT_RECORDER_MAX_BYTES, 50 * 1024 * 1024);
    let nine_mib = 9 * 1024 * 1024;

    for index in 0..5 {
        store
            .record_flight_frame(&frame_with_payload(&format!("job-{index}"), nine_mib))
            .expect("record");
    }
    assert_eq!(job_ids(&store).len(), 5, "45 MiB stays under the cap");

    let usage = store
        .record_flight_frame(&frame_with_payload("job-5", nine_mib))
        .expect("record");

    assert_eq!(
        job_ids(&store),
        ["job-1", "job-2", "job-3", "job-4", "job-5"]
    );
    assert_eq!(usage.frame_count, 5);
    assert!(usage.total_bytes <= FLIGHT_RECORDER_MAX_BYTES);
    assert_eq!(usage, store.flight_recorder_usage().expect("usage"));
}

#[test]
fn a_single_frame_larger_than_the_size_cap_is_refused() {
    let dir = tempdir().expect("tempdir");
    let store = open_store(&dir);
    store
        .record_flight_frame(&sample_frame("kept"))
        .expect("record");
    let oversize = usize::try_from(FLIGHT_RECORDER_MAX_BYTES).expect("cap fits usize") + 1;

    let err = store
        .record_flight_frame(&frame_with_payload("huge", oversize))
        .expect_err("oversize frame");

    assert!(matches!(err, EdgeError::BadRequest(_)), "{err:?}");
    assert_eq!(job_ids(&store), ["kept"]);
}

struct Rig {
    store: EdgeStore,
    server: EdgeServer,
    auth: String,
    _dir: TempDir,
}

fn rig_with(enterprise: bool, configure: impl FnOnce(&mut EdgeServerConfig)) -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        signing_key(),
        clock.clone(),
    )
    .expect("store");
    let admin = store
        .create_api_key("zdiag-admin", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    let mut config = EdgeServerConfig::default();
    if enterprise {
        config.entitlement = Arc::new(EnterpriseEntitlement);
    }
    configure(&mut config);
    let server = EdgeServer::new(store.clone(), clock, config).expect("server");
    Rig {
        store,
        server,
        auth: format!("Bearer {}", admin.api_key),
        _dir: dir,
    }
}

struct RawResponse {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl RawResponse {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

async fn post(addr: SocketAddr, path: &str, auth: &str, body: &str) -> RawResponse {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: {auth}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write request");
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
        head,
        body: raw[split + 4..].to_vec(),
    }
}

async fn export(rig: &Rig, body: &str) -> RawResponse {
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let response = post(handle.local_addr(), EXPORT_PATH, &rig.auth, body).await;
    handle.shutdown().await;
    response
}

fn support_assist_rows(store: &EdgeStore) -> Vec<zetik_edge::LedgerEntry> {
    store
        .read_ledger_entries(1, 100)
        .expect("read ledger")
        .into_iter()
        .filter(|entry| entry.event_type == SUPPORT_ASSIST_ACTION_EVENT_TYPE)
        .collect()
}

#[tokio::test]
async fn export_is_refused_under_the_community_edition_and_names_enterprise() {
    let rig = rig_with(false, |_| {});
    rig.store
        .record_flight_frame(&sample_frame("job-1"))
        .expect("record");

    let response = export(&rig, "").await;

    assert_eq!(response.status, 403, "{}", response.text());
    assert!(
        response.text().contains("Enterprise"),
        "the refusal names the edition: {}",
        response.text()
    );
    assert_eq!(support_assist_rows(&rig.store), []);
}

#[tokio::test]
async fn exported_bundle_holds_only_scrubbed_frames_and_is_audited() {
    let support = decapsulation_key(41);
    let rig = rig_with(true, |config| {
        config.zdiag_support_recipient = recipient("support-test", &support);
    });
    rig.store
        .record_flight_frame(&sample_frame("job-1"))
        .expect("record");

    let response = export(&rig, "").await;

    assert_eq!(response.status, 200, "{}", response.text());
    assert!(
        response.head.contains(ZDIAG_MEDIA_TYPE),
        "media type: {}",
        response.head
    );
    let header = read_zdiag_header(&response.body).expect("header");
    assert_eq!(header.recipient_key_id, "support-test");
    assert_eq!(header.created_at_utc, T0_RFC3339);
    assert_eq!(header.frame_count, 1);
    assert!(header.scrubbed);

    let contents = open_zdiag(&response.body, &support).expect("open");
    let frame = contents.frames.first().expect("one frame");
    assert_eq!(
        frame.variables_json.as_deref(),
        Some(r#"{"customer":"XXXX Xxxxxx","lot":"XXX99"}"#)
    );
    assert_eq!(frame.payload, b"^XA^FO20,20^FDXXXX Xxxxxx^FS^XZ".to_vec());
    assert_eq!(frame.printer.printer_id, "Xxxx9Xxxx");
    assert_eq!(frame.printer.host.as_deref(), Some("xxx-xxxx.xxxx.xxxxx"));
    assert_eq!(frame.fault_metadata["operator"], "Xxxx Xxxxxx");
    assert_eq!(frame.fault_metadata["printer_ip"], "99.99.9.99");
    assert_eq!(frame.job_id.as_deref(), Some("job-1"));
    assert_eq!(frame.fault_kind.as_deref(), Some("ribbon_out"));
    for secret in ["ACME", "Jean", "Dupont", "10.42.7.19", "Lyon"] {
        assert!(
            !String::from_utf8_lossy(&contents.payload).contains(secret),
            "`{secret}` leaked into the bundle"
        );
    }

    let rows = support_assist_rows(&rig.store);
    assert_eq!(rows.len(), 1);
    let payload = decode_deterministic_cbor(&rows[0].payload_cbor).expect("ledger payload");
    let rendered = format!("{payload:?}");
    assert!(rendered.contains("ZDIAG_EXPORT"), "{rendered}");
    assert!(rendered.contains("support-test"), "{rendered}");
}

#[tokio::test]
async fn export_seals_to_the_pinned_support_key_by_default() {
    let rig = rig_with(true, |_| {});
    rig.store
        .record_flight_frame(&sample_frame("job-1"))
        .expect("record");

    let response = export(&rig, r#"{"recipient":"support"}"#).await;

    assert_eq!(response.status, 200, "{}", response.text());
    let header = read_zdiag_header(&response.body).expect("header");
    assert_eq!(header.recipient_key_id, ZETIK_SUPPORT_ZDIAG_KEY_ID);
}

#[tokio::test]
async fn export_seals_to_the_operator_key_when_asked() {
    let operator = decapsulation_key(77);
    let rig = rig_with(true, |config| {
        config.zdiag_operator_recipient = Some(recipient("integrator-1", &operator));
    });
    rig.store
        .record_flight_frame(&sample_frame("job-1"))
        .expect("record");

    let response = export(&rig, r#"{"recipient":"operator"}"#).await;

    assert_eq!(response.status, 200, "{}", response.text());
    let contents = open_zdiag(&response.body, &operator).expect("open");
    assert_eq!(contents.header.recipient_key_id, "integrator-1");
}

#[tokio::test]
async fn operator_export_without_a_configured_key_is_a_bad_request() {
    let rig = rig_with(true, |_| {});

    let response = export(&rig, r#"{"recipient":"operator"}"#).await;

    assert_eq!(response.status, 400, "{}", response.text());
    assert_eq!(support_assist_rows(&rig.store), []);
}
