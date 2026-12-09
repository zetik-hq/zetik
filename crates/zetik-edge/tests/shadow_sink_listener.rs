//! Shadow sink listeners, campaign endpoints, and the real spooler as sender (issue #102).
//!
//! Every socket is on loopback and every stored timestamp comes from a manual clock.

// Rust guideline compliant 2026-12-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, EdgeCapability, EdgeEvent, EdgeServer, EdgeServerConfig, EdgeStore,
    EdgeStoreConfig, EntitlementProvider, ManualClock, ShadowCaptureRecord,
};
use zetik_spool::{
    HostStatus, LabelUnit, PayloadFormat, PoolRole, PrinterConfig, PrinterHealth,
    PrinterPoolSpooler, SpoolError, SpoolerConfig,
};

/// 2026-12-09T00:00:00Z, the instant every test clock starts at.
const T0_MS: i64 = 1_796_774_400_000;
const T0_RFC3339: &str = "2026-12-09T00:00:00.000Z";

/// Length of one ZPL `~HS` reply: three STX/ETX-framed lines, measured on the prototype.
const READY_STATUS_LEN: usize = 82;
/// The spooler appends this 3-byte probe to each label.
const HOST_STATUS_QUERY_LEN: usize = 3;
/// Probe timeout of the sender, as on the prototype.
const PROBE_TIMEOUT: Duration = Duration::from_millis(300);

/// `printf '^XA^FO20,20^FDSHADOW-001^FS^XZ~HS' | sha256sum`
const LABEL_001_WITH_PROBE_SHA256: &str =
    "8f437f5306664810efa600c84525fbb9668f7cbf12b3799a2bedc30724cae863";

const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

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

struct Rig {
    store: EdgeStore,
    clock: Arc<ManualClock>,
    server: EdgeServer,
    auth: String,
    _dir: tempfile::TempDir,
}

fn rig(enterprise: bool) -> Rig {
    rig_with(enterprise, |_| {})
}

fn rig_with(enterprise: bool, configure: impl FnOnce(&mut EdgeServerConfig)) -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[102_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let admin = store
        .create_api_key("shadow-admin", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    let mut config = EdgeServerConfig {
        shadow_sink_bind_ip: LOOPBACK,
        ..EdgeServerConfig::default()
    };
    if enterprise {
        config.entitlement = Arc::new(EnterpriseEntitlement);
    }
    configure(&mut config);
    let server = EdgeServer::new(store.clone(), clock.clone(), config).expect("server");
    Rig {
        store,
        clock,
        server,
        auth: format!("Bearer {}", admin.api_key),
        _dir: dir,
    }
}

async fn http(addr: SocketAddr, method: &str, path: &str, auth: &str, body: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: {auth}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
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
    (status, body.to_owned())
}

fn json_field(body: &str, field: &str) -> String {
    let value: serde_json::Value = serde_json::from_str(body).expect("JSON body");
    value[field]
        .as_str()
        .unwrap_or_else(|| panic!("no string field `{field}` in {body}"))
        .to_owned()
}

/// Reserves a loopback port that nothing listens on when this returns.
async fn free_port() -> u16 {
    let listener = TcpListener::bind(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("bind probe listener");
    listener.local_addr().expect("local addr").port()
}

async fn open_campaign(edge: SocketAddr, auth: &str, size_cap_bytes: Option<u64>) -> String {
    let body = serde_json::json!({
        "name": "Line 4 homologation",
        "site_id": "site-lyon",
        "size_cap_bytes": size_cap_bytes,
    })
    .to_string();
    let (status, body) = http(edge, "POST", "/api/v1/shadow/campaigns", auth, &body).await;
    assert_eq!(status, 200, "open campaign: {body}");
    json_field(&body, "id")
}

async fn declare_sink(
    edge: SocketAddr,
    auth: &str,
    campaign_id: &str,
    tcp_port: u16,
    reply_mode: &str,
) -> (u16, String) {
    let body = serde_json::json!({
        "name": "legacy line 4",
        "tcp_port": tcp_port,
        "dpi": 203,
        "language": "ZPL",
        "reply_mode": reply_mode,
    })
    .to_string();
    let path = format!("/api/v1/shadow/campaigns/{campaign_id}/sinks");
    http(edge, "POST", &path, auth, &body).await
}

/// Closes the campaign, which also ends its sink sessions, then returns its captures.
async fn close_and_list_captures(
    rig: &Rig,
    edge: SocketAddr,
    campaign_id: &str,
) -> Vec<ShadowCaptureRecord> {
    let path = format!("/api/v1/shadow/campaigns/{campaign_id}/close");
    let (status, body) = http(edge, "POST", &path, &rig.auth, "").await;
    assert_eq!(status, 200, "close campaign: {body}");
    assert_eq!(json_field(&body, "status"), "CLOSED");
    rig.store
        .list_shadow_captures(campaign_id)
        .expect("list captures")
}

/// The sender of the prototype: window 1, 300 ms timeouts, one printer in pool `SHADOW`.
fn spooler_to(sink_port: u16) -> PrinterPoolSpooler {
    let config = SpoolerConfig::new("SHADOW")
        .with_window_size(1)
        .with_tcp_timeout(PROBE_TIMEOUT)
        .with_probe_timeout(PROBE_TIMEOUT);
    let printer = PrinterConfig::tcp(
        "legacy-target",
        "Legacy target",
        PoolRole::Primary,
        SocketAddr::new(LOOPBACK, sink_port),
    );
    PrinterPoolSpooler::new(config, vec![printer]).expect("spooler")
}

/// Five 30-byte ZPL labels, `SHADOW-001` to `SHADOW-005`.
fn five_labels() -> Vec<LabelUnit> {
    (1..=5_u64)
        .map(|sequence| LabelUnit {
            sequence,
            format: PayloadFormat::Zpl2,
            payload: format!("^XA^FO20,20^FDSHADOW-{sequence:03}^FS^XZ").into_bytes(),
            height_um: 150_000,
            gap_um: 3_000,
            rfid_read_back: false,
        })
        .collect()
}

#[tokio::test]
async fn community_edition_refuses_shadow_endpoints_and_names_enterprise() {
    let rig = rig(false);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();

    let campaign = r#"{"name":"Line 4","site_id":"site-lyon"}"#;
    let sink = r#"{"name":"s","tcp_port":9100,"language":"ZPL"}"#;
    let requests = [
        ("POST", "/api/v1/shadow/campaigns", campaign),
        ("GET", "/api/v1/shadow/campaigns", ""),
        ("GET", "/api/v1/shadow/campaigns/shc_x", ""),
        ("POST", "/api/v1/shadow/campaigns/shc_x/close", ""),
        ("POST", "/api/v1/shadow/campaigns/shc_x/sinks", sink),
        ("GET", "/api/v1/shadow/campaigns/shc_x/sinks", ""),
        ("GET", "/api/v1/shadow/campaigns/shc_x/captures", ""),
    ];
    for (method, path, body) in requests {
        let (status, response) = http(edge, method, path, &rig.auth, body).await;
        assert_eq!(status, 403, "{method} {path}: {response}");
        assert!(
            response.contains("Enterprise"),
            "{method} {path} must name the required edition: {response}"
        );
    }
    assert!(
        rig.store
            .list_shadow_campaigns()
            .expect("campaigns")
            .is_empty(),
        "a refused request must not open a campaign"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn sink_listens_on_its_port_only_while_its_campaign_is_open() {
    let rig = rig(true);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let port = free_port().await;
    let sink_addr = SocketAddr::new(LOOPBACK, port);

    let campaign_id = open_campaign(edge, &rig.auth, None).await;
    assert!(
        TcpStream::connect(sink_addr).await.is_err(),
        "nothing listens before the sink is declared"
    );

    let (status, body) = declare_sink(edge, &rig.auth, &campaign_id, port, "READY_STATUS").await;
    assert_eq!(status, 200, "declare sink: {body}");
    drop(
        TcpStream::connect(sink_addr)
            .await
            .expect("declared sink listens"),
    );

    // A restart keeps the sinks of an open campaign listening.
    handle.shutdown().await;
    assert!(
        TcpStream::connect(sink_addr).await.is_err(),
        "a stopped edge releases the sink port"
    );
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("respawn");
    let edge = handle.local_addr();
    drop(
        TcpStream::connect(sink_addr)
            .await
            .expect("sink listens again after a restart"),
    );

    let captures = close_and_list_captures(&rig, edge, &campaign_id).await;
    assert!(captures.is_empty(), "no bytes were sent: {captures:?}");
    assert!(
        TcpStream::connect(sink_addr).await.is_err(),
        "a closed campaign releases the sink port"
    );

    // A closed campaign stays closed across a restart.
    handle.shutdown().await;
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("respawn");
    assert!(
        TcpStream::connect(sink_addr).await.is_err(),
        "a restart must not reopen the sink of a closed campaign"
    );
    let (status, body) = declare_sink(
        handle.local_addr(),
        &rig.auth,
        &campaign_id,
        port,
        "READY_STATUS",
    )
    .await;
    assert_eq!(status, 409, "sink on a closed campaign: {body}");
    handle.shutdown().await;
}

#[tokio::test]
async fn ready_status_sink_lets_the_spooler_complete_a_five_label_burst() {
    let rig = rig(true);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let port = free_port().await;
    let campaign_id = open_campaign(edge, &rig.auth, None).await;
    let (status, body) = declare_sink(edge, &rig.auth, &campaign_id, port, "READY_STATUS").await;
    assert_eq!(status, 200, "declare sink: {body}");
    let sink_id = json_field(&body, "id");

    let spooler = spooler_to(port);
    let labels = five_labels();
    let report = spooler.dispatch_burst(&labels).await.expect("burst");

    assert_eq!(report.total_labels, 5);
    assert!(
        report.failovers.is_empty(),
        "failovers: {:?}",
        report.failovers
    );
    let snapshots = spooler.snapshots().await;
    assert_eq!(snapshots[0].health, PrinterHealth::Online);
    assert_eq!(snapshots[0].printed_labels, 5);

    let captures = close_and_list_captures(&rig, edge, &campaign_id).await;
    assert_eq!(captures.len(), 5, "one capture per label: {captures:?}");
    for (capture, label) in captures.iter().zip(&labels) {
        assert_eq!(
            capture.size_bytes,
            (label.payload.len() + HOST_STATUS_QUERY_LEN) as u64
        );
        assert_eq!(capture.sink_id.as_deref(), Some(sink_id.as_str()));
        assert_eq!(capture.captured_at, T0_RFC3339);
        assert!(
            capture.verdict.is_some(),
            "a sink capture is compared when it is recorded"
        );
        assert_eq!(capture.reply.len(), READY_STATUS_LEN);
        let status = HostStatus::parse_zpl_hs(&String::from_utf8_lossy(&capture.reply))
            .expect("stored reply is a host status");
        assert!(status.is_healthy(), "stored reply: {status:?}");
        let mut stream = rig
            .store
            .read_shadow_capture_stream(&capture.sha256)
            .expect("stored stream");
        assert_eq!(stream.split_off(label.payload.len()), b"~HS");
        assert_eq!(stream, label.payload);
    }
    assert_eq!(captures[0].sha256, LABEL_001_WITH_PROBE_SHA256);
    // Prototype measures: 165 bytes in, 410 bytes out.
    assert_eq!(captures.iter().map(|c| c.size_bytes).sum::<u64>(), 165);
    assert_eq!(captures.iter().map(|c| c.reply.len()).sum::<usize>(), 410);
    handle.shutdown().await;
}

#[tokio::test]
async fn ready_status_sink_writes_one_status_per_query_and_nothing_else() {
    let rig = rig(true);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let port = free_port().await;
    let campaign_id = open_campaign(edge, &rig.auth, None).await;
    let (status, body) = declare_sink(edge, &rig.auth, &campaign_id, port, "READY_STATUS").await;
    assert_eq!(status, 200, "declare sink: {body}");

    // Two labels, one query split across two writes, then a label with no query.
    let mut sender = TcpStream::connect(SocketAddr::new(LOOPBACK, port))
        .await
        .expect("connect sink");
    sender
        .write_all(b"^XA^FDA^FS^XZ^XA^FDB^FS^XZ~H")
        .await
        .expect("write");
    sender.flush().await.expect("flush");
    sender.write_all(b"S^XA^FDC^FS^XZ").await.expect("write");
    sender.shutdown().await.expect("end of stream");
    let mut written = Vec::new();
    sender
        .read_to_end(&mut written)
        .await
        .expect("read replies");

    assert_eq!(written.len(), READY_STATUS_LEN, "exactly one status");
    let status = HostStatus::parse_zpl_hs(&String::from_utf8_lossy(&written)).expect("host status");
    assert!(status.is_healthy(), "reply: {status:?}");

    let captures = close_and_list_captures(&rig, edge, &campaign_id).await;
    assert_eq!(captures.len(), 2, "captures: {captures:?}");
    assert_eq!(captures[0].size_bytes, 29);
    assert_eq!(captures[0].reply, written);
    assert_eq!(captures[1].size_bytes, 13);
    assert!(captures[1].reply.is_empty(), "no query, no reply");
    assert_eq!(
        rig.store
            .read_shadow_capture_stream(&captures[1].sha256)
            .expect("stored stream"),
        b"^XA^FDC^FS^XZ"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn never_reply_sink_writes_zero_bytes_and_the_spooler_faults() {
    let rig = rig(true);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let port = free_port().await;
    let campaign_id = open_campaign(edge, &rig.auth, None).await;
    let (status, body) = declare_sink(edge, &rig.auth, &campaign_id, port, "NEVER_REPLY").await;
    assert_eq!(status, 200, "declare sink: {body}");

    let spooler = spooler_to(port);
    let started = Instant::now();
    let outcome = spooler.dispatch_burst(&five_labels()).await;
    let elapsed = started.elapsed();

    assert!(
        matches!(&outcome, Err(SpoolError::PoolExhausted { pool_id }) if pool_id == "SHADOW"),
        "outcome: {outcome:?}"
    );
    assert!(
        elapsed >= PROBE_TIMEOUT,
        "the fault must come from the probe timeout, got {elapsed:?}"
    );
    let snapshots = spooler.snapshots().await;
    assert_eq!(snapshots[0].printed_labels, 0);
    assert_eq!(
        snapshots[0].health,
        PrinterHealth::Faulted {
            reason: "printer operation timed out after 300 ms".to_owned()
        }
    );

    let captures = close_and_list_captures(&rig, edge, &campaign_id).await;
    assert_eq!(captures.len(), 1, "captures: {captures:?}");
    assert_eq!(captures[0].size_bytes, 33);
    assert_eq!(captures[0].sha256, LABEL_001_WITH_PROBE_SHA256);
    assert!(
        captures[0].reply.is_empty(),
        "a never-reply sink writes nothing: {:?}",
        captures[0].reply
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn sink_refuses_sessions_beyond_its_concurrent_session_cap() {
    let rig = rig_with(true, |config| config.shadow_sink_max_sessions = 2);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let port = free_port().await;
    let campaign_id = open_campaign(edge, &rig.auth, None).await;
    let (status, body) = declare_sink(edge, &rig.auth, &campaign_id, port, "READY_STATUS").await;
    assert_eq!(status, 200, "declare sink: {body}");

    // Two senders hold a session each; a reply proves each session is served.
    let mut held = Vec::new();
    for _ in 0..2 {
        let mut sender = TcpStream::connect(SocketAddr::new(LOOPBACK, port))
            .await
            .expect("connect sink");
        sender.write_all(b"~HS").await.expect("write");
        let mut reply = [0_u8; READY_STATUS_LEN];
        sender.read_exact(&mut reply).await.expect("read reply");
        held.push(sender);
    }

    // A third session is closed at once and records nothing.
    let mut refused = TcpStream::connect(SocketAddr::new(LOOPBACK, port))
        .await
        .expect("connect sink");
    let mut written = Vec::new();
    let end = tokio::time::timeout(Duration::from_secs(10), refused.read_to_end(&mut written))
        .await
        .expect("the sink closes a session beyond its cap");
    assert!(
        end.is_err() || written.is_empty(),
        "sink wrote {written:?}"
    );

    // The held sessions are still served.
    held[0].write_all(b"~HS").await.expect("write");
    let mut reply = [0_u8; READY_STATUS_LEN];
    held[0].read_exact(&mut reply).await.expect("read reply");

    let captures = close_and_list_captures(&rig, edge, &campaign_id).await;
    assert_eq!(captures.len(), 3, "captures: {captures:?}");
    handle.shutdown().await;
}

#[tokio::test]
async fn sink_ends_a_session_that_stays_idle_and_keeps_what_it_received() {
    let rig = rig_with(true, |config| {
        config.shadow_sink_idle_timeout = Duration::from_millis(50);
    });
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let port = free_port().await;
    let campaign_id = open_campaign(edge, &rig.auth, None).await;
    let (status, body) = declare_sink(edge, &rig.auth, &campaign_id, port, "NEVER_REPLY").await;
    assert_eq!(status, 200, "declare sink: {body}");

    // The sender writes a label, then holds the session open without a word.
    let mut sender = TcpStream::connect(SocketAddr::new(LOOPBACK, port))
        .await
        .expect("connect sink");
    sender.write_all(b"^XA^FDA^FS^XZ").await.expect("write");
    let mut written = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), sender.read_to_end(&mut written))
        .await
        .expect("the sink ends an idle session")
        .expect("read");
    assert!(written.is_empty(), "sink wrote {written:?}");

    // The session ended on the sink side, so its bytes are already a capture.
    let captures = rig
        .store
        .list_shadow_captures(&campaign_id)
        .expect("list captures");
    assert_eq!(captures.len(), 1, "captures: {captures:?}");
    assert_eq!(captures[0].size_bytes, 13);
    handle.shutdown().await;
}

#[tokio::test]
async fn never_reply_sink_sends_nothing_before_the_sender_hangs_up() {
    let rig = rig(true);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let port = free_port().await;
    let campaign_id = open_campaign(edge, &rig.auth, None).await;
    let (status, body) = declare_sink(edge, &rig.auth, &campaign_id, port, "NEVER_REPLY").await;
    assert_eq!(status, 200, "declare sink: {body}");

    let mut sender = TcpStream::connect(SocketAddr::new(LOOPBACK, port))
        .await
        .expect("connect sink");
    sender
        .write_all(b"^XA^FDA^FS^XZ~HS^XA^FDB^FS^XZ~HS")
        .await
        .expect("write");
    sender.shutdown().await.expect("end of stream");
    let mut written = Vec::new();
    sender.read_to_end(&mut written).await.expect("read");
    assert!(written.is_empty(), "sink wrote {written:?}");

    let captures = close_and_list_captures(&rig, edge, &campaign_id).await;
    assert_eq!(captures.len(), 2);
    assert!(captures.iter().all(|c| c.reply.is_empty()));
    handle.shutdown().await;
}

#[tokio::test]
async fn reaching_the_size_cap_stops_capture_and_raises_an_alert() {
    let rig = rig(true);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let port = free_port().await;
    // Room for one 16-byte stream, not for two.
    let campaign_id = open_campaign(edge, &rig.auth, Some(20)).await;
    let (status, body) = declare_sink(edge, &rig.auth, &campaign_id, port, "READY_STATUS").await;
    assert_eq!(status, 200, "declare sink: {body}");
    let mut events = rig.server.subscribe_events();

    let mut sender = TcpStream::connect(SocketAddr::new(LOOPBACK, port))
        .await
        .expect("connect sink");
    let mut reply = [0_u8; READY_STATUS_LEN];
    sender.write_all(b"^XA^FDA^FS^XZ~HS").await.expect("write");
    sender.read_exact(&mut reply).await.expect("first reply");
    // The first capture is stored before the sink reads again; the second one is
    // refused five seconds later.
    sender.write_all(b"^XA^").await.expect("write");
    rig.clock.advance_secs(5);
    sender.write_all(b"FDB^FS^XZ~HS").await.expect("write");
    // The sender still gets its ready status: the cap must not disturb the line.
    sender.read_exact(&mut reply).await.expect("second reply");

    let alert = loop {
        let event = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("an alert is raised")
            .expect("event stream open");
        if matches!(event, EdgeEvent::ShadowCaptureStopped { .. }) {
            break event;
        }
    };
    let EdgeEvent::ShadowCaptureStopped {
        campaign_id: alert_campaign,
        site_id,
        size_cap_bytes,
        captured_bytes,
        stopped_at,
    } = alert
    else {
        unreachable!("the loop only breaks on the alert");
    };
    assert_eq!(alert_campaign, campaign_id);
    assert_eq!(site_id, "site-lyon");
    assert_eq!(size_cap_bytes, 20);
    assert_eq!(captured_bytes, 16);
    assert_eq!(stopped_at, "2026-12-09T00:00:05.000Z");

    // A third stream is dropped too and raises no second alert.
    sender.write_all(b"^XA^FDC^FS^XZ~HS").await.expect("write");
    sender.read_exact(&mut reply).await.expect("third reply");
    drop(sender);

    let captures = close_and_list_captures(&rig, edge, &campaign_id).await;
    assert_eq!(captures.len(), 1, "captures: {captures:?}");
    assert_eq!(captures[0].size_bytes, 16);
    while let Some(event) = events.try_recv() {
        assert!(
            !matches!(event, EdgeEvent::ShadowCaptureStopped { .. }),
            "the alert is raised once: {event:?}"
        );
    }
    handle.shutdown().await;
}

#[tokio::test]
async fn sink_port_already_in_use_is_refused_and_leaves_no_sink() {
    let rig = rig(true);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let occupied = TcpListener::bind(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("occupy a port");
    let port = occupied.local_addr().expect("local addr").port();
    let campaign_id = open_campaign(edge, &rig.auth, None).await;

    let (status, body) = declare_sink(edge, &rig.auth, &campaign_id, port, "READY_STATUS").await;

    assert_eq!(status, 409, "declare sink: {body}");
    assert!(
        rig.store
            .list_shadow_sinks(&campaign_id)
            .expect("sinks")
            .is_empty(),
        "a sink that cannot listen must not stay declared"
    );
    handle.shutdown().await;
}

/// The sink is a listener: its module must hold no API that dials out.
#[test]
fn shadow_sink_module_opens_no_outbound_connection() {
    let source = include_str!("../src/shadow_sink.rs");
    for outbound in [
        "connect(",
        "UdpSocket",
        "TcpSocket",
        "send_to(",
        "reqwest",
        "hyper",
        "rumqttc",
    ] {
        assert!(
            !source.contains(outbound),
            "shadow_sink.rs must not use `{outbound}`"
        );
    }
    assert!(
        source.contains("TcpListener::bind("),
        "the guard reads the sink listener source"
    );
}

#[tokio::test]
async fn sink_dials_no_bystander_while_it_receives_a_burst() {
    // Behavioral side of the no-outbound rule: a listener next to the sink gets no
    // connection while the sink receives a burst.
    let rig = rig(true);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let port = free_port().await;
    let bystander = TcpListener::bind(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("bystander");
    let campaign_id = open_campaign(edge, &rig.auth, None).await;
    let (status, body) = declare_sink(edge, &rig.auth, &campaign_id, port, "READY_STATUS").await;
    assert_eq!(status, 200, "declare sink: {body}");

    let report = spooler_to(port)
        .dispatch_burst(&five_labels())
        .await
        .expect("burst");
    assert_eq!(report.total_labels, 5);
    let captures = close_and_list_captures(&rig, edge, &campaign_id).await;
    assert_eq!(captures.len(), 5);

    let accepted = tokio::time::timeout(Duration::from_millis(50), bystander.accept()).await;
    assert!(accepted.is_err(), "the sink dialed out: {accepted:?}");
    handle.shutdown().await;
}
