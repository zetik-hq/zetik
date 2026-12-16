//! Optical equivalence certificate of a shadow campaign: issuance, PDF, storage (issue #104).
//!
//! Every socket is on loopback and every stored timestamp comes from a manual clock.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CreateShadowCampaignInput, EdgeCapability, EdgeError, EdgeServer,
    EdgeServerConfig, EdgeStore, EdgeStoreConfig, EntitlementProvider, ManualClock,
    NewShadowCapture, ShadowCampaignRecord, ShadowCaptureOutcome, ShadowLanguage,
    ShadowSampleImage,
};
use zetik_migrate::{Certificate, CertificateOutcome, Equivalence};

/// 2026-12-09T00:00:00Z, the instant every test clock starts at.
const T0_MS: i64 = 1_796_774_400_000;
const T0_RFC3339: &str = "2026-12-09T00:00:00.000Z";
const THIRTY_DAYS_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// A box the supported ZPL subset draws natively.
const BOX_LABEL: &[u8] = b"^XA^FO20,20^GB100,4,4^FS^XZ";
/// `printf '^XA^FO20,20^GB100,4,4^FS^XZ' | sha256sum`
const BOX_LABEL_SHA256: &str = "6027e161be584ab2b12a0aec8d87988cd2d5bcdfcf6e97d0d996b16af2922eb4";
/// Two boxes: another label structure than [`BOX_LABEL`].
const TWO_BOX_LABEL: &[u8] = b"^XA^FO20,20^GB100,4,4^FS^FO20,60^GB60,4,4^FS^XZ";
/// The box preceded by a command outside the supported subset: an incomplete capture.
const UNKNOWN_COMMAND_LABEL: &[u8] = b"^XA^ZZ1^FO20,20^GB100,4,4^FS^XZ";

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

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
    fn open_campaign(&self) -> ShadowCampaignRecord {
        self.store
            .create_shadow_campaign(&CreateShadowCampaignInput {
                name: "Line 4 homologation".to_owned(),
                site_id: "site-lyon".to_owned(),
                size_cap_bytes: None,
            })
            .expect("open campaign")
    }

    fn record(&self, campaign_id: &str, stream: &[u8]) -> String {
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
            ShadowCaptureOutcome::Stored(record) => record.sha256,
            ShadowCaptureOutcome::Stopped { .. } => panic!("capture refused by the size cap"),
        }
    }

    /// Records the streams, compares them and closes the campaign.
    fn closed_campaign(&self, streams: &[&[u8]]) -> ShadowCampaignRecord {
        let campaign = self.open_campaign();
        for stream in streams {
            self.record(&campaign.id, stream);
        }
        self.server
            .rerun_shadow_comparison(&campaign.id)
            .expect("compare");
        self.store
            .close_shadow_campaign(&campaign.id)
            .expect("close campaign")
    }
}

fn rig_with(enterprise: bool) -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[104_u8; 64]).expect("key");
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
    rig_with(true)
}

async fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    auth: &str,
    body: &str,
) -> (u16, Vec<u8>) {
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
    let split = find(&raw, b"\r\n\r\n").expect("HTTP delimiter");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("HTTP status");
    (status, raw[split + 4..].to_vec())
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn contains(pdf: &[u8], text: &str) -> bool {
    find(pdf, text.as_bytes()).is_some()
}

/// Counts the page objects of a PDF; the page tree is `/Type /Pages`.
fn page_count(pdf: &[u8]) -> usize {
    let needle = b"/Type /Page";
    pdf.windows(needle.len() + 1)
        .filter(|w| w.starts_with(needle) && w[needle.len()] != b's')
        .count()
}

fn says_certified(bytes: &[u8]) -> bool {
    String::from_utf8_lossy(bytes)
        .to_lowercase()
        .contains("certified")
}

#[test]
fn issuance_is_refused_below_enterprise_and_names_the_edition() {
    let rig = rig_with(false);
    let campaign = rig.closed_campaign_without_compare();

    let refusal = rig
        .server
        .issue_shadow_certificate(&campaign.id)
        .expect_err("Community must not issue a certificate");
    let EdgeError::Forbidden(message) = refusal else {
        panic!("expected a refusal, got {refusal:?}");
    };
    assert!(message.contains("Enterprise"), "{message}");
    assert!(
        !rig.dir
            .path()
            .join("data")
            .join("shadow-certificates")
            .exists(),
        "a refused issuance stores nothing"
    );
    assert!(matches!(
        rig.server.shadow_certificate_pdf(&campaign.id),
        Err(EdgeError::Forbidden(_))
    ));
}

impl Rig {
    /// Closes a one-capture campaign; the comparison needs Enterprise, so it is skipped.
    fn closed_campaign_without_compare(&self) -> ShadowCampaignRecord {
        let campaign = self.open_campaign();
        self.record(&campaign.id, BOX_LABEL);
        self.store
            .close_shadow_campaign(&campaign.id)
            .expect("close campaign")
    }
}

#[test]
fn open_campaign_gets_no_certificate() {
    let rig = rig();
    let campaign = rig.open_campaign();
    rig.record(&campaign.id, BOX_LABEL);

    assert!(matches!(
        rig.server.issue_shadow_certificate(&campaign.id),
        Err(EdgeError::Conflict(_))
    ));
    assert!(matches!(
        rig.server.shadow_certificate(&campaign.id),
        Err(EdgeError::NotFound(_))
    ));
}

#[test]
fn certificate_of_an_equivalent_campaign_is_certified_and_reports_the_campaign() {
    let rig = rig();
    rig.clock.advance_ms(60_000);
    let campaign = rig.closed_campaign(&[BOX_LABEL, TWO_BOX_LABEL]);
    rig.clock.advance_ms(60_000);

    let certificate = rig
        .server
        .issue_shadow_certificate(&campaign.id)
        .expect("issue");

    assert_eq!(certificate.outcome, CertificateOutcome::Certified);
    assert_eq!(certificate.scope.campaign_id, campaign.id);
    assert_eq!(certificate.scope.site, "site-lyon");
    assert_eq!(certificate.scope.opened_at, "2026-12-09T00:01:00.000Z");
    assert_eq!(certificate.scope.closed_at, "2026-12-09T00:01:00.000Z");
    assert_eq!(certificate.scope.issued_at, "2026-12-09T00:02:00.000Z");
    assert_eq!(certificate.dpi, [203]);
    assert_eq!(certificate.totals.captures, 2);
    assert_eq!(certificate.totals.label_structures, 2);
    assert_eq!(certificate.totals.equivalent, 2);
    assert_eq!(certificate.totals.not_equivalent, 0);
    assert_eq!(certificate.totals.incomplete, 0);
    assert_eq!(certificate.annex[0].sha256, BOX_LABEL_SHA256);
    for structure in &certificate.structures {
        assert_eq!(structure.sample_outcome, Equivalence::Equivalent);
        assert!(
            !structure.sample_layers.is_empty(),
            "the layer table of the sample is filled"
        );
        assert!(structure.sample_layers.iter().all(|layer| layer.passed));
    }
}

#[test]
fn pdf_has_the_header_the_totals_one_page_per_structure_and_the_annex() {
    let rig = rig();
    let campaign = rig.closed_campaign(&[BOX_LABEL, TWO_BOX_LABEL]);
    let certificate = rig
        .server
        .issue_shadow_certificate(&campaign.id)
        .expect("issue");
    let pdf = rig
        .server
        .shadow_certificate_pdf(&campaign.id)
        .expect("PDF");

    assert!(pdf.starts_with(b"%PDF-"), "not a PDF");
    for expected in [
        "Optical equivalence certificate",
        "CERTIFIED: every capture of this campaign is equivalent.",
        "Campaign: Line 4 homologation",
        "Site: site-lyon",
        &format!("Opened: {T0_RFC3339}"),
        &format!("Closed: {T0_RFC3339}"),
        &format!("Engine version: {}", certificate.engine_version),
        &format!(
            "Support matrix version: {}",
            certificate.support_matrix_version
        ),
        "Print density: 203 dpi",
        "Tolerances in dots: shapes 1, text bounding boxes 2",
        "Text rule: Text is compared by bounding box",
        "No physical printer output was measured.",
        "Captures: 2",
        "Label structures: 2",
        "Equivalent: 2",
        "Not equivalent: 0",
        "Incomplete: 0",
        "Shadow sinks",
        "Label structure 1 of 2",
        "Label structure 2 of 2",
        "Captures covered: 1 - equivalent 1, not equivalent 0, incomplete 0",
        "Reference raster",
        "Zetik raster",
        "Difference overlay",
        "Layer table of the sample capture",
        "Annex: SHA-256 of every capture",
        BOX_LABEL_SHA256,
        &certificate.annex[1].sha256,
    ] {
        assert!(contains(&pdf, expected), "PDF lacks `{expected}`");
    }
    assert_ne!(certificate.annex[1].sha256, BOX_LABEL_SHA256);
    // Summary page, one page per label structure, one annex page.
    assert_eq!(page_count(&pdf), 4);
    // Three images per label structure.
    assert_eq!(
        pdf.windows(15).filter(|w| w == b"/Subtype /Image").count(),
        6
    );
}

#[test]
fn annex_continues_on_new_pages_and_lists_every_capture() {
    let rig = rig();
    // 200 captures that differ only by the printed number.
    let streams: Vec<Vec<u8>> = (0_u32..200)
        .map(|number| format!("^XA^PW200^LL80^FO20,20^A0N,30,30^FD{number:03}^FS^XZ").into_bytes())
        .collect();
    let borrowed: Vec<&[u8]> = streams.iter().map(Vec::as_slice).collect();
    let campaign = rig.closed_campaign(&borrowed);

    let certificate = rig
        .server
        .issue_shadow_certificate(&campaign.id)
        .expect("issue");
    let pdf = rig
        .server
        .shadow_certificate_pdf(&campaign.id)
        .expect("PDF");

    assert_eq!(certificate.annex.len(), 200);
    for entry in &certificate.annex {
        assert!(contains(&pdf, &entry.sha256), "capture {}", entry.sha256);
    }
    // Summary, one page per label structure, and an annex of 200 lines on three pages.
    let structures = usize::try_from(certificate.totals.label_structures).expect("count");
    let pages = 1 + structures + 3;
    assert_eq!(page_count(&pdf), pages);
    assert!(contains(&pdf, &format!("page {pages} of {pages}")));
}

#[test]
fn difference_image_of_an_equivalent_capture_shows_only_shared_dots() {
    let rig = rig();
    let campaign = rig.closed_campaign(&[BOX_LABEL]);
    rig.server
        .issue_shadow_certificate(&campaign.id)
        .expect("issue");

    let image = rig
        .server
        .shadow_certificate_sample(&campaign.id, 1, ShadowSampleImage::Difference)
        .expect("difference image");

    let mut reader = png::Decoder::new(std::io::Cursor::new(image))
        .read_info()
        .expect("PNG header");
    assert_eq!(reader.info().color_type, png::ColorType::Indexed);
    assert_eq!(reader.info().bit_depth, png::BitDepth::Two);
    let mut packed = vec![0_u8; reader.output_buffer_size().expect("buffer size")];
    reader.next_frame(&mut packed).expect("PNG data");
    // Palette index per dot, two bits each: 0 blank, 1 both rasters, 2 reference
    // only, 3 Zetik only.
    let mut seen = [false; 4];
    for byte in packed {
        for shift in [6_u8, 4, 2, 0] {
            seen[usize::from((byte >> shift) & 0b11)] = true;
        }
    }
    assert_eq!(seen, [true, true, false, false]);
}

#[test]
fn one_incomplete_capture_removes_certified_from_the_document() {
    let rig = rig();
    let campaign = rig.closed_campaign(&[BOX_LABEL, TWO_BOX_LABEL, UNKNOWN_COMMAND_LABEL]);

    let certificate = rig
        .server
        .issue_shadow_certificate(&campaign.id)
        .expect("issue");
    let pdf = rig
        .server
        .shadow_certificate_pdf(&campaign.id)
        .expect("PDF");

    assert_eq!(certificate.outcome, CertificateOutcome::NotEstablished);
    assert_eq!(certificate.totals.equivalent, 2);
    assert_eq!(certificate.totals.incomplete, 1);
    assert!(!says_certified(&pdf), "the PDF must not say certified");
    assert!(contains(
        &pdf,
        "Equivalence is not established for every capture of this campaign."
    ));
    assert!(contains(&pdf, "Incomplete: 1"));
    let model = serde_json::to_vec(&certificate).expect("JSON");
    assert!(!says_certified(&model), "the model must not say certified");
}

#[test]
fn capture_without_a_verdict_counts_as_incomplete() {
    let rig = rig();
    let campaign = rig.open_campaign();
    rig.record(&campaign.id, BOX_LABEL);
    rig.store
        .close_shadow_campaign(&campaign.id)
        .expect("close campaign");

    let certificate = rig
        .server
        .issue_shadow_certificate(&campaign.id)
        .expect("issue");

    assert_eq!(certificate.totals.incomplete, 1);
    assert_eq!(certificate.outcome, CertificateOutcome::NotEstablished);
}

#[test]
fn certificate_and_sample_images_survive_the_purge_of_raw_captures() {
    let rig = rig();
    let campaign = rig.closed_campaign(&[BOX_LABEL]);
    let issued = rig
        .server
        .issue_shadow_certificate(&campaign.id)
        .expect("issue");
    let pdf = rig
        .server
        .shadow_certificate_pdf(&campaign.id)
        .expect("PDF");
    let images = [
        ShadowSampleImage::Reference,
        ShadowSampleImage::Zetik,
        ShadowSampleImage::Difference,
    ];
    let sample = |image| {
        rig.server
            .shadow_certificate_sample(&campaign.id, 1, image)
            .expect("sample image")
    };
    let before: Vec<Vec<u8>> = images.iter().map(|&image| sample(image)).collect();
    for png in &before {
        assert!(png.starts_with(PNG_SIGNATURE), "sample is not a PNG");
    }

    rig.clock.advance_ms(THIRTY_DAYS_MS);
    let reports = rig.server.purge_shadow_raw_streams().expect("purge");
    assert_eq!(reports.len(), 1, "the campaign is purged");
    assert!(
        matches!(
            rig.store.read_shadow_capture_stream(BOX_LABEL_SHA256),
            Err(EdgeError::NotFound(_))
        ),
        "the raw stream is gone"
    );

    let after: Vec<Vec<u8>> = images.iter().map(|&image| sample(image)).collect();
    assert_eq!(after, before);
    assert_eq!(
        rig.server
            .shadow_certificate_pdf(&campaign.id)
            .expect("PDF"),
        pdf
    );
    assert_eq!(
        rig.server
            .shadow_certificate(&campaign.id)
            .expect("stored model"),
        issued
    );
    // Issuing again returns the stored certificate: it needs no raw stream.
    assert_eq!(
        rig.server
            .issue_shadow_certificate(&campaign.id)
            .expect("issue again"),
        issued
    );
}

#[test]
fn certificate_is_issued_once_and_keeps_its_issue_date() {
    let rig = rig();
    let campaign = rig.closed_campaign(&[BOX_LABEL]);
    let first = rig
        .server
        .issue_shadow_certificate(&campaign.id)
        .expect("issue");
    rig.clock.advance_ms(86_400_000);

    let second = rig
        .server
        .issue_shadow_certificate(&campaign.id)
        .expect("issue again");

    assert_eq!(second, first);
    assert_eq!(second.scope.issued_at, T0_RFC3339);
}

#[test]
fn purge_issues_the_missing_certificate_before_it_deletes_the_raw_streams() {
    let rig = rig();
    // Closed in the store only, as by an edge stopped between closing and issuing.
    let campaign = rig.closed_campaign(&[BOX_LABEL]);
    rig.clock.advance_ms(THIRTY_DAYS_MS);

    let reports = rig.server.purge_shadow_raw_streams().expect("purge");

    assert_eq!(reports.len(), 1, "the campaign is purged");
    let certificate = rig
        .server
        .shadow_certificate(&campaign.id)
        .expect("the purge issued the certificate first");
    assert_eq!(certificate.outcome, CertificateOutcome::Certified);
    assert_eq!(certificate.totals.captures, 1);
    assert_eq!(
        rig.server
            .issue_shadow_certificate(&campaign.id)
            .expect("issue after the purge"),
        certificate
    );
}

#[test]
fn purge_keeps_the_raw_streams_while_the_certificate_cannot_be_issued() {
    let rig = rig();
    let kept = rig.closed_campaign(&[TWO_BOX_LABEL]);
    let campaign = rig.closed_campaign(&[BOX_LABEL, UNKNOWN_COMMAND_LABEL]);
    // One stream of the campaign is lost: its certificate cannot be built.
    fs::remove_file(rig.store.shadow_capture_dir().join(BOX_LABEL_SHA256)).expect("lose a stream");
    rig.clock.advance_ms(THIRTY_DAYS_MS);

    let reports = rig.server.purge_shadow_raw_streams().expect("purge");

    let purged: Vec<&str> = reports
        .iter()
        .map(|report| report.campaign_id.as_str())
        .collect();
    assert_eq!(purged, [kept.id.as_str()], "only the certified campaign");
    let campaign = rig
        .store
        .get_shadow_campaign(&campaign.id)
        .expect("campaign");
    assert_eq!(campaign.raw_purged_at, None);
    assert_eq!(
        rig.store
            .list_shadow_captures(&campaign.id)
            .expect("captures")
            .iter()
            .filter(|capture| rig
                .store
                .read_shadow_capture_stream(&capture.sha256)
                .is_ok())
            .count(),
        1,
        "the stream that is left is not deleted"
    );
}

#[test]
fn closing_a_campaign_through_the_server_issues_its_certificate() {
    let rig = rig();
    let campaign = rig.open_campaign();
    rig.record(&campaign.id, BOX_LABEL);
    rig.server
        .rerun_shadow_comparison(&campaign.id)
        .expect("compare");

    let closed = rig
        .server
        .close_shadow_campaign(&campaign.id)
        .expect("close");

    assert!(closed.closed_at.is_some());
    let certificate = rig
        .server
        .shadow_certificate(&campaign.id)
        .expect("certificate");
    assert_eq!(certificate.scope.issued_at, T0_RFC3339);
    assert_eq!(certificate.outcome, CertificateOutcome::Certified);
}

#[tokio::test]
async fn full_campaign_over_http_captures_compares_closes_and_certifies() {
    let rig = rig();
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let json = |body: &[u8]| -> serde_json::Value { serde_json::from_slice(body).expect("JSON") };

    // Open the campaign and point it at a folder of legacy files.
    let body = serde_json::json!({"name": "Line 4 homologation", "site_id": "site-lyon"});
    let (status, response) = http(
        edge,
        "POST",
        "/api/v1/shadow/campaigns",
        &rig.auth,
        &body.to_string(),
    )
    .await;
    assert_eq!(status, 200, "open campaign");
    let campaign_id = json(&response)["id"].as_str().expect("id").to_owned();
    let base = format!("/api/v1/shadow/campaigns/{campaign_id}");
    let folder = rig.dir.path().join("drop").join("legacy-drop");
    fs::create_dir_all(&folder).expect("create drop folder");
    let body = serde_json::json!({"path": folder.to_str()}).to_string();
    let (status, _) = http(
        edge,
        "PUT",
        &format!("{base}/watched-folder"),
        &rig.auth,
        &body,
    )
    .await;
    assert_eq!(status, 200, "set watched folder");

    // Capture: a file is taken once two scans in a row see it unchanged.
    fs::write(folder.join("carton.zpl"), BOX_LABEL).expect("drop file");
    fs::write(folder.join("pallet.zpl"), TWO_BOX_LABEL).expect("drop file");
    rig.server.scan_shadow_watched_folders().expect("scan");
    rig.server.scan_shadow_watched_folders().expect("scan");

    // No certificate while the campaign is open.
    let (status, _) = http(edge, "POST", &format!("{base}/certificate"), &rig.auth, "").await;
    assert_eq!(status, 409, "an open campaign has no certificate");

    // Compare, then close.
    let (status, response) = http(edge, "POST", &format!("{base}/compare"), &rig.auth, "").await;
    assert_eq!(status, 200, "compare");
    assert_eq!(json(&response)["equivalent"], 2);
    let (status, _) = http(edge, "POST", &format!("{base}/close"), &rig.auth, "").await;
    assert_eq!(status, 200, "close");

    // Closing issued the certificate.
    let (status, response) = http(edge, "GET", &format!("{base}/certificate"), &rig.auth, "").await;
    assert_eq!(status, 200, "closing the campaign issues its certificate");
    let issued: Certificate = serde_json::from_slice(&response).expect("certificate");
    assert_eq!(issued.outcome, CertificateOutcome::Certified);
    assert_eq!(issued.totals.captures, 2);
    assert_eq!(issued.totals.label_structures, 2);
    assert_eq!(issued.annex.len(), 2);

    // Asking for it again returns the same certificate.
    let (status, response) =
        http(edge, "POST", &format!("{base}/certificate"), &rig.auth, "").await;
    assert_eq!(status, 200, "issue certificate");
    assert_eq!(
        serde_json::from_slice::<Certificate>(&response).expect("certificate"),
        issued
    );
    let (status, pdf) = http(
        edge,
        "GET",
        &format!("{base}/certificate.pdf"),
        &rig.auth,
        "",
    )
    .await;
    assert_eq!(status, 200, "read PDF");
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(contains(&pdf, "CERTIFIED"));
    assert!(contains(&pdf, BOX_LABEL_SHA256));
    let (status, png) = http(
        edge,
        "GET",
        &format!("{base}/certificate/samples/2/difference"),
        &rig.auth,
        "",
    )
    .await;
    assert_eq!(status, 200, "read sample image");
    assert!(png.starts_with(PNG_SIGNATURE));
    let (status, _) = http(
        edge,
        "GET",
        &format!("{base}/certificate/samples/1/negative"),
        &rig.auth,
        "",
    )
    .await;
    assert_eq!(status, 400, "unknown sample image");
    let (status, _) = http(
        edge,
        "GET",
        &format!("{base}/certificate.pdf"),
        "Bearer wrong",
        "",
    )
    .await;
    assert_eq!(status, 401, "the PDF needs an administrator");
    handle.shutdown().await;
}

#[tokio::test]
async fn certificate_routes_are_refused_below_enterprise_with_the_edition_named() {
    let rig = rig_with(false);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let edge = handle.local_addr();
    let campaign = rig.closed_campaign_without_compare();
    let base = format!("/api/v1/shadow/campaigns/{}", campaign.id);

    for (method, path) in [
        ("POST", format!("{base}/certificate")),
        ("GET", format!("{base}/certificate")),
        ("GET", format!("{base}/certificate.pdf")),
        ("GET", format!("{base}/certificate/samples/1/reference")),
    ] {
        let (status, response) = http(edge, method, &path, &rig.auth, "").await;
        let response = String::from_utf8_lossy(&response);
        assert_eq!(status, 403, "{method} {path}: {response}");
        assert!(
            response.contains("Enterprise"),
            "{method} {path} must name the required edition: {response}"
        );
    }
    handle.shutdown().await;
}

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn shadow_certificate_public_types_are_send_and_sync() {
    assert_send_sync::<ShadowSampleImage>();
}
