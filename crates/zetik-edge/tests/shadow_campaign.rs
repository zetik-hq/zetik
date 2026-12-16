//! Shadow campaign watched folder, capture verdicts, comparison re-run, and raw purge (issue #103).
//!
//! Every socket is on loopback and every stored timestamp comes from a manual clock.

// Rust guideline compliant 2026-12-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CreateShadowCampaignInput, DEFAULT_SHADOW_PURGE_DELAY, EdgeCapability, EdgeError,
    EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig, EntitlementProvider, ManualClock,
    NewShadowCapture, ShadowCampaignRecord, ShadowCampaignStatus, ShadowCaptureOutcome,
    ShadowCaptureRecord, ShadowComparisonSummary, ShadowLanguage, ShadowPurgeReport, ShadowVerdict,
};

/// 2026-12-09T00:00:00Z, the instant every test clock starts at.
const T0_MS: i64 = 1_796_774_400_000;
/// 2027-01-08T00:00:00Z: thirty days after [`T0_MS`].
const T0_PLUS_30_DAYS_RFC3339: &str = "2027-01-08T00:00:00.000Z";
const THIRTY_DAYS_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// A box the supported ZPL subset draws natively.
const BOX_LABEL: &[u8] = b"^XA^FO20,20^GB100,4,4^FS^XZ";
/// `printf '^XA^FO20,20^GB100,4,4^FS^XZ' | sha256sum`
const BOX_LABEL_SHA256: &str = "6027e161be584ab2b12a0aec8d87988cd2d5bcdfcf6e97d0d996b16af2922eb4";
/// The same box preceded by a command outside the supported subset.
const UNKNOWN_COMMAND_LABEL: &[u8] = b"^XA^ZZ1^FO20,20^GB100,4,4^FS^XZ";
/// A TSPL label; its first command names the language.
const TSPL_LABEL: &[u8] = b"SIZE 100 mm,50 mm\r\nCLS\r\nBAR 20,20,100,4\r\nPRINT 1\r\n";

/// Length of one ZPL `~HS` reply, as measured for the shadow sink.
const READY_STATUS_LEN: usize = 82;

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
    dir: tempfile::TempDir,
}

impl Rig {
    /// Creates the folder an administrator drops legacy files in.
    fn drop_folder(&self) -> std::path::PathBuf {
        let folder = self.drop_root().join("legacy-drop");
        fs::create_dir_all(&folder).expect("create drop folder");
        folder
    }

    /// The only directory this edge accepts watched folders under.
    fn drop_root(&self) -> std::path::PathBuf {
        fs::canonicalize(self.dir.path().join("drop")).expect("drop root")
    }

    fn open_campaign(&self) -> ShadowCampaignRecord {
        self.store
            .create_shadow_campaign(&CreateShadowCampaignInput {
                name: "Line 4 homologation".to_owned(),
                site_id: "site-lyon".to_owned(),
                size_cap_bytes: None,
            })
            .expect("open campaign")
    }

    fn open_campaign_watching(&self, folder: &Path) -> ShadowCampaignRecord {
        let campaign = self.open_campaign();
        self.server
            .set_shadow_watched_folder(
                &campaign.id,
                Some(folder.to_str().expect("UTF-8 path")),
                None,
            )
            .expect("set watched folder")
    }

    /// Scans twice: a file is captured once two scans in a row see it unchanged.
    fn scan_until_stable(&self) -> u64 {
        let first = self.server.scan_shadow_watched_folders().expect("scan");
        let second = self.server.scan_shadow_watched_folders().expect("scan");
        first + second
    }

    fn captures(&self, campaign_id: &str) -> Vec<ShadowCaptureRecord> {
        self.store
            .list_shadow_captures(campaign_id)
            .expect("list captures")
    }

    /// Records a stream at the store seam, which computes no verdict.
    fn record_without_verdict(&self, campaign_id: &str, stream: &[u8]) -> ShadowCaptureRecord {
        let outcome = self
            .store
            .record_shadow_capture(NewShadowCapture {
                campaign_id: campaign_id.to_owned(),
                sink_id: None,
                language: ShadowLanguage::Zpl,
                stream: stream.to_vec(),
                reply: Vec::new(),
            })
            .expect("record capture");
        match outcome {
            ShadowCaptureOutcome::Stored(record) => record,
            ShadowCaptureOutcome::Stopped { .. } => panic!("capture refused by the size cap"),
        }
    }
}

fn rig_with(enterprise: bool, configure: impl FnOnce(&mut EdgeServerConfig)) -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[103_u8; 64]).expect("key");
    fs::create_dir_all(dir.path().join("data")).expect("create data directory");
    fs::create_dir_all(dir.path().join("drop")).expect("create drop root");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("data").join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let admin = store
        .create_api_key("shadow-admin", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    let mut config = EdgeServerConfig {
        shadow_sink_bind_ip: LOOPBACK,
        shadow_drop_root: Some(dir.path().join("drop")),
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
        dir,
    }
}

fn rig() -> Rig {
    rig_with(true, |_| {})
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

/// Reserves a loopback port that nothing listens on when this returns.
async fn free_port() -> u16 {
    let listener = TcpListener::bind(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("bind probe listener");
    listener.local_addr().expect("local addr").port()
}

/// Polls `condition` until it holds; the background task runs on real time.
async fn eventually(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[test]
fn dropped_file_over_the_size_limit_is_left_in_place_and_never_read() {
    let rig = rig();
    let folder = rig.drop_folder();
    let campaign = rig.open_campaign_watching(&folder);

    // A sparse file one byte over the 16 MiB limit of a dropped file.
    let huge = folder.join("huge.zpl");
    fs::File::create(&huge)
        .and_then(|file| file.set_len(16 * 1024 * 1024 + 1))
        .expect("drop oversized file");
    fs::write(folder.join("carton.zpl"), BOX_LABEL).expect("drop ZPL file");

    assert_eq!(
        rig.scan_until_stable(),
        1,
        "only the small file is captured"
    );
    assert_eq!(rig.server.scan_shadow_watched_folders().expect("scan"), 0);

    let captures = rig.captures(&campaign.id);
    assert_eq!(captures.len(), 1, "{captures:?}");
    assert_eq!(captures[0].sha256, BOX_LABEL_SHA256);
    assert!(huge.exists(), "the oversized file stays in the folder");
}

#[test]
fn file_dropped_in_the_watched_folder_becomes_a_capture() {
    let rig = rig();
    let folder = rig.drop_folder();
    let campaign = rig.open_campaign_watching(&folder);
    assert_eq!(
        campaign.watched_folder.as_deref(),
        folder.to_str(),
        "the campaign reports its watched folder"
    );

    fs::write(folder.join("carton.zpl"), BOX_LABEL).expect("drop ZPL file");
    assert_eq!(
        rig.server.scan_shadow_watched_folders().expect("scan"),
        0,
        "a file seen for the first time may still be written"
    );
    assert_eq!(rig.server.scan_shadow_watched_folders().expect("scan"), 1);

    let captures = rig.captures(&campaign.id);
    assert_eq!(captures.len(), 1, "{captures:?}");
    let capture = &captures[0];
    assert_eq!(capture.sha256, BOX_LABEL_SHA256);
    assert_eq!(capture.size_bytes, 27);
    assert_eq!(capture.language, ShadowLanguage::Zpl);
    assert_eq!(capture.sink_id, None, "no sink received this stream");
    assert_eq!(capture.captured_at, "2026-12-09T00:00:00.000Z");
    assert!(capture.reply.is_empty(), "a folder writes nothing back");
    assert_eq!(
        rig.store
            .read_shadow_capture_stream(BOX_LABEL_SHA256)
            .expect("stored stream"),
        BOX_LABEL
    );
    assert!(
        !folder.join("carton.zpl").exists(),
        "a captured file leaves the watched folder"
    );
    assert_eq!(
        rig.scan_until_stable(),
        0,
        "a captured file is not captured again"
    );

    // The language comes from the content when the extension does not name it.
    fs::write(folder.join("pallet.prn"), TSPL_LABEL).expect("drop TSPL file");
    fs::write(folder.join("carton-2.prn"), BOX_LABEL).expect("drop ZPL file");
    assert_eq!(rig.scan_until_stable(), 2);
    let captures = rig.captures(&campaign.id);
    let language_of = |size: u64| {
        captures
            .iter()
            .rev()
            .find(|capture| capture.size_bytes == size)
            .map(|capture| capture.language)
    };
    assert_eq!(
        language_of(TSPL_LABEL.len() as u64),
        Some(ShadowLanguage::Tspl)
    );
    assert_eq!(language_of(27), Some(ShadowLanguage::Zpl));
    assert_eq!(captures.len(), 3, "a reprint gets its own capture row");
}

#[test]
fn dropped_file_in_no_known_language_is_left_in_place_and_not_captured() {
    let rig = rig();
    let folder = rig.drop_folder();
    let campaign = rig.open_campaign_watching(&folder);

    // Neither a ZPL format start nor a TSPL command line: not a label stream.
    // The first word must not be a TSPL command name: `SHIFT` is one.
    let stray = folder.join("readme.prn");
    fs::write(&stray, b"Night report, line 4\r\n").expect("drop stray file");
    // The content decides when the extension names no language, even without `^XA` first.
    fs::write(folder.join("pallet.prn"), TSPL_LABEL).expect("drop TSPL file");

    assert_eq!(
        rig.scan_until_stable(),
        1,
        "only the label stream is captured"
    );
    assert_eq!(
        rig.scan_until_stable(),
        0,
        "the stray file is not tried again"
    );

    let captures = rig.captures(&campaign.id);
    assert_eq!(captures.len(), 1, "{captures:?}");
    assert_eq!(captures[0].language, ShadowLanguage::Tspl);
    assert!(
        stray.exists(),
        "a file that is not captured is never deleted"
    );
}

#[test]
fn watched_folder_files_are_compared_at_the_density_set_with_the_folder() {
    let rig = rig();
    let folder = rig.drop_folder();
    let path = folder.to_str().expect("UTF-8 path");
    let campaign = rig.open_campaign();
    assert_eq!(campaign.watched_folder_dpi, 203, "203 dpi unless set");

    let zero = rig
        .server
        .set_shadow_watched_folder(&campaign.id, Some(path), Some(0));
    assert!(matches!(zero, Err(EdgeError::BadRequest(_))), "{zero:?}");

    // 400 dpi is a density the comparison has no head profile for.
    let watching = rig
        .server
        .set_shadow_watched_folder(&campaign.id, Some(path), Some(400))
        .expect("watch at 400 dpi");
    assert_eq!(watching.watched_folder_dpi, 400);
    fs::write(folder.join("a-box.zpl"), BOX_LABEL).expect("drop box");
    assert_eq!(rig.scan_until_stable(), 1);
    assert_eq!(
        rig.captures(&campaign.id)[0].verdict.as_deref(),
        Some("INCOMPLETE"),
        "a file is compared at the density of its folder, not at 203 dpi"
    );

    // The density is kept when the folder is set again without one.
    let again = rig
        .server
        .set_shadow_watched_folder(&campaign.id, Some(path), None)
        .expect("set the folder again");
    assert_eq!(again.watched_folder_dpi, 400);

    // A new density applies to the stored folder captures on the next comparison.
    rig.server
        .set_shadow_watched_folder(&campaign.id, Some(path), Some(300))
        .expect("watch at 300 dpi");
    let summary = rig
        .server
        .rerun_shadow_comparison(&campaign.id)
        .expect("compare again");
    assert_eq!((summary.equivalent, summary.incomplete), (1, 0));

    let certificate = rig
        .server
        .close_shadow_campaign(&campaign.id)
        .and_then(|_| rig.server.shadow_certificate(&campaign.id))
        .expect("certificate");
    assert_eq!(certificate.dpi, [300], "the certificate names the density");
}

#[test]
fn watched_folder_follows_the_campaign_lifecycle() {
    let rig = rig();
    let folder = rig.drop_folder();
    let campaign = rig.open_campaign_watching(&folder);

    let relative = rig
        .server
        .set_shadow_watched_folder(&campaign.id, Some("legacy-drop"), None);
    assert!(
        matches!(relative, Err(EdgeError::BadRequest(_))),
        "{relative:?}"
    );
    let other = rig.open_campaign();
    let shared = rig
        .server
        .set_shadow_watched_folder(&other.id, folder.to_str(), None);
    assert!(
        matches!(shared, Err(EdgeError::Conflict(_))),
        "two open campaigns cannot watch one folder: {shared:?}"
    );

    // A file still being written is left alone until it stops changing.
    let growing = folder.join("growing.zpl");
    fs::write(&growing, b"^XA^FO20,20").expect("first write");
    assert_eq!(rig.server.scan_shadow_watched_folders().expect("scan"), 0);
    fs::write(&growing, BOX_LABEL).expect("second write");
    assert_eq!(rig.server.scan_shadow_watched_folders().expect("scan"), 0);
    assert_eq!(rig.server.scan_shadow_watched_folders().expect("scan"), 1);
    assert_eq!(rig.captures(&campaign.id)[0].sha256, BOX_LABEL_SHA256);

    // A closed campaign captures nothing more and the file stays where it was dropped.
    rig.store
        .close_shadow_campaign(&campaign.id)
        .expect("close campaign");
    fs::write(folder.join("late.zpl"), BOX_LABEL).expect("drop late file");
    assert_eq!(rig.scan_until_stable(), 0);
    assert!(folder.join("late.zpl").exists());
    assert_eq!(rig.captures(&campaign.id).len(), 1);
    let closed = rig
        .server
        .set_shadow_watched_folder(&campaign.id, folder.to_str(), None);
    assert!(matches!(closed, Err(EdgeError::Conflict(_))), "{closed:?}");
}

#[test]
fn watched_folder_is_confined_to_the_configured_drop_root() {
    let rig = rig();
    let campaign = rig.open_campaign();
    let outside = rig.dir.path().join("elsewhere");
    fs::create_dir_all(&outside).expect("create outside folder");
    fs::write(outside.join("payroll.zpl"), BOX_LABEL).expect("write outside file");
    let inside = rig.drop_folder();

    let refused = [
        ("a folder outside the drop root", outside.clone()),
        ("the data directory", rig.dir.path().join("data")),
        (
            "a path that climbs out of the drop root",
            rig.drop_root().join("..").join("elsewhere"),
        ),
        (
            "a folder that does not exist",
            rig.drop_root().join("missing"),
        ),
        ("the parent of the drop root", rig.dir.path().to_path_buf()),
    ];
    for (what, path) in refused {
        let result = rig
            .server
            .set_shadow_watched_folder(&campaign.id, path.to_str(), None);
        assert!(
            matches!(result, Err(EdgeError::BadRequest(_))),
            "{what} must be refused: {result:?}"
        );
    }
    assert_eq!(rig.scan_until_stable(), 0);
    assert!(outside.join("payroll.zpl").exists());

    // One folder has one name: a trailing separator does not make a second folder.
    let with_separator = format!("{}/", inside.to_str().expect("UTF-8 path"));
    let watched = rig
        .server
        .set_shadow_watched_folder(&campaign.id, Some(&with_separator), None)
        .expect("watch the folder");
    assert_eq!(watched.watched_folder.as_deref(), inside.to_str());
    let other = rig.open_campaign();
    let shared = rig
        .server
        .set_shadow_watched_folder(&other.id, inside.to_str(), None);
    assert!(
        matches!(shared, Err(EdgeError::Conflict(_))),
        "the same folder under another spelling is still taken: {shared:?}"
    );
}

#[cfg(unix)]
#[test]
fn symlinks_never_lead_the_watched_folder_scan_out_of_the_drop_root() {
    use std::os::unix::fs::symlink;

    let rig = rig();
    let outside = rig.dir.path().join("elsewhere");
    fs::create_dir_all(&outside).expect("create outside folder");
    let secret = outside.join("payroll.zpl");
    fs::write(&secret, BOX_LABEL).expect("write outside file");

    // A link to a folder outside the drop root is not a folder under it.
    let link_folder = rig.drop_root().join("linked");
    symlink(&outside, &link_folder).expect("link folder");
    let campaign = rig.open_campaign();
    let linked = rig
        .server
        .set_shadow_watched_folder(&campaign.id, link_folder.to_str(), None);
    assert!(
        matches!(linked, Err(EdgeError::BadRequest(_))),
        "{linked:?}"
    );

    // A linked entry of a watched folder is neither read nor removed.
    let folder = rig.drop_folder();
    rig.server
        .set_shadow_watched_folder(&campaign.id, folder.to_str(), None)
        .expect("watch the folder");
    symlink(&secret, folder.join("carton.zpl")).expect("link file");
    assert_eq!(rig.scan_until_stable(), 0);
    assert_eq!(rig.scan_until_stable(), 0);
    assert!(secret.exists(), "the link target is left alone");
    assert_eq!(rig.captures(&campaign.id), []);

    // A watched folder later replaced by a link is no longer scanned.
    fs::remove_file(folder.join("carton.zpl")).expect("remove link");
    fs::remove_dir(&folder).expect("remove folder");
    symlink(&outside, &folder).expect("replace folder by a link");
    assert_eq!(rig.scan_until_stable(), 0);
    assert_eq!(rig.scan_until_stable(), 0);
    assert!(secret.exists());
    assert_eq!(rig.captures(&campaign.id), []);
}

#[tokio::test]
async fn watched_folder_is_refused_when_no_drop_root_is_configured() {
    let rig = rig_with(true, |config| config.shadow_drop_root = None);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let campaign = rig.open_campaign();
    let folder = rig.drop_folder();

    let path = format!("/api/v1/shadow/campaigns/{}/watched-folder", campaign.id);
    let body = serde_json::json!({"path": folder.to_str()}).to_string();
    let (status, response) = http(handle.local_addr(), "PUT", &path, &rig.auth, &body).await;
    assert_eq!(status, 400, "{response}");
    assert!(
        response.contains("drop root"),
        "the refusal names the missing setting: {response}"
    );
    let stored = rig
        .store
        .get_shadow_campaign(&campaign.id)
        .expect("campaign");
    assert_eq!(stored.watched_folder, None);
    handle.shutdown().await;
}

#[test]
fn every_capture_from_the_watched_folder_gets_a_verdict_stored_in_its_row() {
    let rig = rig();
    let folder = rig.drop_folder();
    let campaign = rig.open_campaign_watching(&folder);

    fs::write(folder.join("a-box.zpl"), BOX_LABEL).expect("drop box");
    fs::write(folder.join("b-unknown.zpl"), UNKNOWN_COMMAND_LABEL).expect("drop unknown");
    fs::write(folder.join("c-pallet.tspl"), TSPL_LABEL).expect("drop TSPL");
    assert_eq!(rig.scan_until_stable(), 3);

    let captures = rig.captures(&campaign.id);
    let verdicts: Vec<Option<&str>> = captures
        .iter()
        .map(|capture| capture.verdict.as_deref())
        .collect();
    assert_eq!(
        verdicts,
        [Some("EQUIVALENT"), Some("INCOMPLETE"), Some("EQUIVALENT")],
        "files are captured in name order; an unknown command is never reported as equivalent"
    );
}

#[test]
fn capture_holding_several_labels_gets_the_worst_verdict_of_its_labels() {
    let rig = rig();
    let folder = rig.drop_folder();
    let campaign = rig.open_campaign_watching(&folder);

    let two_boxes = [BOX_LABEL, BOX_LABEL].concat();
    let box_then_unknown = [BOX_LABEL, UNKNOWN_COMMAND_LABEL].concat();
    let two_tspl = [
        TSPL_LABEL,
        b"CLS\r\nBAR 20,40,60,4\r\nPRINT 1\r\n".as_slice(),
    ]
    .concat();
    fs::write(folder.join("a-two-boxes.zpl"), two_boxes).expect("drop two boxes");
    fs::write(folder.join("b-box-unknown.zpl"), box_then_unknown).expect("drop mixed");
    fs::write(folder.join("c-two-labels.tspl"), two_tspl).expect("drop TSPL");
    assert_eq!(rig.scan_until_stable(), 3);

    let captures = rig.captures(&campaign.id);
    let verdicts: Vec<Option<&str>> = captures
        .iter()
        .map(|capture| capture.verdict.as_deref())
        .collect();
    assert_eq!(
        verdicts,
        [Some("EQUIVALENT"), Some("INCOMPLETE"), Some("EQUIVALENT")],
        "every label of a capture is compared; one incomplete label marks the capture"
    );
}

#[tokio::test]
async fn every_capture_from_a_sink_gets_a_verdict_stored_in_its_row() {
    let rig = rig();
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let campaign = rig.open_campaign();
    let port = free_port().await;
    let sink = serde_json::json!({"name": "legacy line 4", "tcp_port": port, "language": "ZPL"});
    let path = format!("/api/v1/shadow/campaigns/{}/sinks", campaign.id);
    let (status, body) = http(edge, "POST", &path, &rig.auth, &sink.to_string()).await;
    assert_eq!(status, 200, "declare sink: {body}");

    let mut sender = TcpStream::connect(SocketAddr::new(LOOPBACK, port))
        .await
        .expect("connect sink");
    let mut stream = BOX_LABEL.to_vec();
    stream.extend_from_slice(b"~HS");
    sender.write_all(&stream).await.expect("send label");
    let mut reply = [0_u8; READY_STATUS_LEN];
    sender.read_exact(&mut reply).await.expect("ready status");
    drop(sender);

    let path = format!("/api/v1/shadow/campaigns/{}/close", campaign.id);
    let (status, body) = http(edge, "POST", &path, &rig.auth, "").await;
    assert_eq!(status, 200, "close campaign: {body}");

    let path = format!("/api/v1/shadow/campaigns/{}/captures", campaign.id);
    let (status, body) = http(edge, "GET", &path, &rig.auth, "").await;
    assert_eq!(status, 200, "list captures: {body}");
    let listed: serde_json::Value = serde_json::from_str(&body).expect("JSON body");
    let listed = listed.as_array().expect("capture array");
    assert_eq!(listed.len(), 1, "{body}");
    assert_eq!(
        listed[0]["verdict"], "EQUIVALENT",
        "the status probe of the sender prints nothing and must not make the label incomplete"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn rerun_updates_verdicts_without_capturing_again_and_is_refused_once_closed() {
    let rig = rig();
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let campaign = rig.open_campaign();
    let first = rig.record_without_verdict(&campaign.id, BOX_LABEL);
    let second = rig.record_without_verdict(&campaign.id, UNKNOWN_COMMAND_LABEL);
    assert_eq!((first.verdict, second.verdict), (None, None));
    let stored_files = || {
        fs::read_dir(rig.store.shadow_capture_dir())
            .expect("capture dir")
            .count()
    };
    assert_eq!(stored_files(), 2);

    let path = format!("/api/v1/shadow/campaigns/{}/compare", campaign.id);
    let (status, body) = http(edge, "POST", &path, &rig.auth, "").await;
    assert_eq!(status, 200, "re-run comparison: {body}");
    let summary: serde_json::Value = serde_json::from_str(&body).expect("JSON body");
    assert_eq!(summary["campaign_id"], campaign.id.as_str());
    assert_eq!(summary["compared"], 2);
    assert_eq!(summary["equivalent"], 1);
    assert_eq!(summary["not_equivalent"], 0);
    assert_eq!(summary["incomplete"], 1);

    let captures = rig.captures(&campaign.id);
    assert_eq!(captures.len(), 2, "a re-run captures nothing");
    assert_eq!(stored_files(), 2);
    assert_eq!(
        (captures[0].id.as_str(), captures[0].verdict.as_deref()),
        (first.id.as_str(), Some("EQUIVALENT"))
    );
    assert_eq!(
        (captures[1].id.as_str(), captures[1].verdict.as_deref()),
        (second.id.as_str(), Some("INCOMPLETE"))
    );
    assert_eq!(
        rig.store
            .get_shadow_campaign(&campaign.id)
            .expect("campaign")
            .captured_bytes,
        (BOX_LABEL.len() + UNKNOWN_COMMAND_LABEL.len()) as u64
    );

    // The same call on the server seam gives the same counts.
    let again = rig
        .server
        .rerun_shadow_comparison(&campaign.id)
        .expect("re-run");
    assert_eq!(
        again,
        ShadowComparisonSummary {
            campaign_id: campaign.id.clone(),
            compared: 2,
            equivalent: 1,
            not_equivalent: 0,
            incomplete: 1,
        }
    );

    let close = format!("/api/v1/shadow/campaigns/{}/close", campaign.id);
    let (status, body) = http(edge, "POST", &close, &rig.auth, "").await;
    assert_eq!(status, 200, "close campaign: {body}");
    let (status, body) = http(edge, "POST", &path, &rig.auth, "").await;
    assert_eq!(status, 409, "re-run on a closed campaign: {body}");
    let refused = rig.server.rerun_shadow_comparison(&campaign.id);
    assert!(
        matches!(refused, Err(EdgeError::Conflict(_))),
        "{refused:?}"
    );
    assert_eq!(
        rig.captures(&campaign.id),
        captures,
        "a refused re-run changes no verdict"
    );

    let (status, body) = http(
        edge,
        "POST",
        "/api/v1/shadow/campaigns/shc_missing/compare",
        &rig.auth,
        "",
    )
    .await;
    assert_eq!(status, 404, "re-run on an unknown campaign: {body}");
    handle.shutdown().await;
}

#[test]
fn raw_streams_are_purged_once_the_delay_after_closing_has_elapsed() {
    let rig = rig();
    let folder = rig.drop_folder();
    let campaign = rig.open_campaign_watching(&folder);
    fs::write(folder.join("a-box.zpl"), BOX_LABEL).expect("drop box");
    fs::write(folder.join("b-unknown.zpl"), UNKNOWN_COMMAND_LABEL).expect("drop unknown");
    assert_eq!(rig.scan_until_stable(), 2);
    let before = rig.captures(&campaign.id);
    let unknown_sha256 = before[1].sha256.clone();

    // A second campaign that stays open holds the same box stream.
    let still_open = rig.open_campaign();
    rig.record_without_verdict(&still_open.id, BOX_LABEL);

    assert_eq!(
        rig.server.purge_shadow_raw_streams().expect("purge"),
        [],
        "an open campaign is never purged"
    );
    let closed = rig
        .store
        .close_shadow_campaign(&campaign.id)
        .expect("close campaign");
    assert_eq!(closed.raw_purged_at, None);

    rig.clock.advance_ms(THIRTY_DAYS_MS - 1);
    assert_eq!(
        rig.server.purge_shadow_raw_streams().expect("purge"),
        [],
        "one millisecond before the delay nothing is deleted"
    );
    assert_eq!(
        rig.store
            .read_shadow_capture_stream(&unknown_sha256)
            .expect("stream still stored"),
        UNKNOWN_COMMAND_LABEL
    );

    rig.clock.advance_ms(1);
    let reports = rig.server.purge_shadow_raw_streams().expect("purge");
    assert_eq!(
        reports,
        [ShadowPurgeReport {
            campaign_id: campaign.id.clone(),
            purged_at: T0_PLUS_30_DAYS_RFC3339.to_owned(),
            deleted_streams: 1,
        }],
        "the box stream is still held by an open campaign"
    );
    let gone = rig.store.read_shadow_capture_stream(&unknown_sha256);
    assert!(matches!(gone, Err(EdgeError::NotFound(_))), "{gone:?}");
    assert_eq!(
        rig.store
            .read_shadow_capture_stream(BOX_LABEL_SHA256)
            .expect("stream of the open campaign"),
        BOX_LABEL
    );

    // Capture rows and verdicts survive the purge.
    let after = rig.captures(&campaign.id);
    assert_eq!(after, before);
    assert_eq!(
        after
            .iter()
            .map(|capture| capture.verdict.as_deref())
            .collect::<Vec<_>>(),
        [Some("EQUIVALENT"), Some("INCOMPLETE")]
    );
    let purged = rig
        .store
        .get_shadow_campaign(&campaign.id)
        .expect("campaign");
    assert_eq!(purged.status, ShadowCampaignStatus::Closed);
    assert_eq!(
        purged.raw_purged_at.as_deref(),
        Some(T0_PLUS_30_DAYS_RFC3339)
    );
    assert_eq!(purged.closed_at, closed.closed_at);
    assert_eq!(
        purged.captured_bytes,
        (BOX_LABEL.len() + UNKNOWN_COMMAND_LABEL.len()) as u64
    );

    assert_eq!(
        rig.server.purge_shadow_raw_streams().expect("purge"),
        [],
        "a campaign is purged once"
    );

    // Once the last campaign holding the box stream is due, the file goes too.
    rig.store
        .close_shadow_campaign(&still_open.id)
        .expect("close second campaign");
    rig.clock.advance_ms(THIRTY_DAYS_MS);
    let reports = rig.server.purge_shadow_raw_streams().expect("purge");
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0].deleted_streams, 1);
    let gone = rig.store.read_shadow_capture_stream(BOX_LABEL_SHA256);
    assert!(matches!(gone, Err(EdgeError::NotFound(_))), "{gone:?}");
    assert_eq!(
        fs::read_dir(rig.store.shadow_capture_dir())
            .expect("capture dir")
            .count(),
        0
    );
}

#[test]
fn purge_delay_is_configurable_and_defaults_to_30_days() {
    assert_eq!(
        DEFAULT_SHADOW_PURGE_DELAY,
        Duration::from_secs(30 * 24 * 60 * 60)
    );
    assert_eq!(
        EdgeServerConfig::default().shadow_purge_delay,
        DEFAULT_SHADOW_PURGE_DELAY
    );

    let rig = rig_with(true, |config| {
        config.shadow_purge_delay = Duration::from_secs(3_600);
    });
    let campaign = rig.open_campaign();
    let capture = rig.record_without_verdict(&campaign.id, BOX_LABEL);
    rig.store
        .close_shadow_campaign(&campaign.id)
        .expect("close campaign");

    rig.clock.advance_ms(3_599_999);
    assert_eq!(rig.server.purge_shadow_raw_streams().expect("purge"), []);
    rig.clock.advance_ms(1);
    let reports = rig.server.purge_shadow_raw_streams().expect("purge");
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert_eq!(reports[0].purged_at, "2026-12-09T01:00:00.000Z");
    let gone = rig.store.read_shadow_capture_stream(&capture.sha256);
    assert!(matches!(gone, Err(EdgeError::NotFound(_))), "{gone:?}");
}

#[tokio::test]
async fn running_edge_scans_the_watched_folder_and_purges_on_its_own() {
    let rig = rig_with(true, |config| {
        config.shadow_maintenance_interval = Duration::from_millis(20);
    });
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let campaign = rig.open_campaign();
    let folder = rig.drop_folder();

    let path = format!("/api/v1/shadow/campaigns/{}/watched-folder", campaign.id);
    let body = serde_json::json!({"path": folder.to_str()}).to_string();
    let (status, response) = http(edge, "PUT", &path, &rig.auth, &body).await;
    assert_eq!(status, 200, "set watched folder: {response}");
    let record: serde_json::Value = serde_json::from_str(&response).expect("JSON body");
    assert_eq!(record["watched_folder"], folder.to_str().expect("UTF-8"));
    assert!(record["raw_purged_at"].is_null(), "{response}");

    fs::write(folder.join("carton.zpl"), BOX_LABEL).expect("drop file");
    eventually("the dropped file to become a capture", || {
        rig.captures(&campaign.id).len() == 1
    })
    .await;
    assert_eq!(
        rig.captures(&campaign.id)[0].verdict.as_deref(),
        Some("EQUIVALENT")
    );

    rig.store
        .close_shadow_campaign(&campaign.id)
        .expect("close campaign");
    rig.clock.advance_ms(THIRTY_DAYS_MS);
    eventually("the raw streams to be purged", || {
        rig.store
            .get_shadow_campaign(&campaign.id)
            .expect("campaign")
            .raw_purged_at
            .is_some()
    })
    .await;
    let gone = rig.store.read_shadow_capture_stream(BOX_LABEL_SHA256);
    assert!(matches!(gone, Err(EdgeError::NotFound(_))), "{gone:?}");

    // `shutdown` returns once the maintenance task has ended, so nothing scans behind
    // the test anymore. A file is captured on the second scan that finds it unchanged:
    // had a background scan seen the file dropped afterward, the first explicit scan
    // would capture it.
    handle.shutdown().await;
    let later = rig.open_campaign_watching(&folder);
    fs::write(folder.join("after-stop.zpl"), BOX_LABEL).expect("drop file");
    assert_eq!(rig.server.scan_shadow_watched_folders().expect("scan"), 0);
    assert_eq!(rig.captures(&later.id).len(), 0);
    assert_eq!(rig.server.scan_shadow_watched_folders().expect("scan"), 1);
    assert_eq!(rig.captures(&later.id).len(), 1);
    assert!(!folder.join("after-stop.zpl").exists());
}

#[tokio::test]
async fn community_edition_refuses_the_campaign_additions_and_scans_nothing() {
    let rig = rig_with(false, |_| {});
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let folder = rig.drop_folder();
    let campaign = rig.open_campaign_watching(&folder);

    let folder_body = serde_json::json!({"path": folder.to_str()}).to_string();
    let requests = [
        (
            "PUT",
            format!("/api/v1/shadow/campaigns/{}/watched-folder", campaign.id),
            folder_body.as_str(),
        ),
        (
            "POST",
            format!("/api/v1/shadow/campaigns/{}/compare", campaign.id),
            "",
        ),
    ];
    for (method, path, body) in requests {
        let (status, response) = http(edge, method, &path, &rig.auth, body).await;
        assert_eq!(status, 403, "{method} {path}: {response}");
        assert!(
            response.contains("Enterprise"),
            "{method} {path} must name the required edition: {response}"
        );
    }

    fs::write(folder.join("carton.zpl"), BOX_LABEL).expect("drop file");
    assert_eq!(rig.scan_until_stable(), 0);
    assert_eq!(rig.captures(&campaign.id).len(), 0);
    assert!(folder.join("carton.zpl").exists());
    handle.shutdown().await;
}

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn shadow_campaign_public_types_are_send_and_sync() {
    assert_send_sync::<ShadowComparisonSummary>();
    assert_send_sync::<ShadowPurgeReport>();
    assert_send_sync::<ShadowVerdict>();
    assert_send_sync::<zetik_edge::SetShadowWatchedFolderInput>();
}
