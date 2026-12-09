//! Shadow sink, capture store, and shadow campaign lifecycle (issue #102).

// Rust guideline compliant 2026-12-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::sync::Arc;

use tempfile::tempdir;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    CreateShadowCampaignInput, CreateShadowSinkInput, EdgeError, EdgeStore, EdgeStoreConfig,
    ManualClock, NewShadowCapture, ShadowCampaignRecord, ShadowCampaignStatus,
    ShadowCaptureOutcome, ShadowLanguage, ShadowReplyMode, check_pg17_ddl_parity,
    expected_schema_tables,
};

/// 2026-12-09T00:00:00Z, the instant every test clock starts at.
const T0_MS: i64 = 1_796_774_400_000;

/// One 30-byte ZPL label followed by the 3-byte `~HS` probe the spooler appends.
const STREAM_001: &[u8] = b"^XA^FO20,20^FDSHADOW-001^FS^XZ~HS";
/// `printf '^XA^FO20,20^FDSHADOW-001^FS^XZ~HS' | sha256sum`
const STREAM_001_SHA256: &str = "8f437f5306664810efa600c84525fbb9668f7cbf12b3799a2bedc30724cae863";
const STREAM_002: &[u8] = b"^XA^FO20,20^FDSHADOW-002^FS^XZ~HS";
/// `printf '^XA^FO20,20^FDSHADOW-002^FS^XZ~HS' | sha256sum`
const STREAM_002_SHA256: &str = "5979e7fa38369a5a506de73ee3c2a5ec6072861aaad3f797c7830175b4c1b131";

const SHADOW_TABLES: [&str; 3] = ["shadow_campaigns", "shadow_sinks", "shadow_captures"];

fn open_store(dir: &tempfile::TempDir, clock: &Arc<ManualClock>) -> EdgeStore {
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[23_u8; 64]).expect("key");
    EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store")
}

#[test]
fn migration_v13_creates_shadow_campaign_sink_and_capture_tables() {
    check_pg17_ddl_parity().expect("PG17 DDL parity must hold after the shadow migration");
    for table in SHADOW_TABLES {
        assert!(
            expected_schema_tables().contains(&table),
            "expected_schema_tables() missing `{table}`"
        );
    }

    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let store = open_store(&dir, &clock);

    assert_eq!(store.schema_version().expect("schema version"), 14);
    let tables = store.list_tables().expect("list tables");
    for table in SHADOW_TABLES {
        assert!(
            tables.iter().any(|t| t == table),
            "SQLite database missing migrated table `{table}`"
        );
    }
}

fn open_campaign(store: &EdgeStore, size_cap_bytes: Option<u64>) -> ShadowCampaignRecord {
    store
        .create_shadow_campaign(&CreateShadowCampaignInput {
            name: "Line 4 homologation".to_owned(),
            site_id: "site-lyon".to_owned(),
            size_cap_bytes,
        })
        .expect("open campaign")
}

fn sink_input(tcp_port: u16, reply_mode: ShadowReplyMode) -> CreateShadowSinkInput {
    CreateShadowSinkInput {
        name: "legacy line 4".to_owned(),
        tcp_port,
        dpi: None,
        language: ShadowLanguage::Zpl,
        reply_mode,
    }
}

fn capture_of(campaign_id: &str, stream: &[u8], reply: &[u8]) -> NewShadowCapture {
    NewShadowCapture {
        campaign_id: campaign_id.to_owned(),
        sink_id: None,
        language: ShadowLanguage::Zpl,
        stream: stream.to_vec(),
        reply: reply.to_vec(),
    }
}

#[test]
fn campaign_opens_and_closes_on_the_controlled_clock() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let store = open_store(&dir, &clock);

    let opened = open_campaign(&store, None);
    assert_eq!(opened.status, ShadowCampaignStatus::Open);
    assert_eq!(opened.opened_at, "2026-12-09T00:00:00.000Z");
    assert_eq!(opened.closed_at, None);
    assert_eq!(opened.size_cap_bytes, 1_073_741_824);

    let sink = store
        .create_shadow_sink(&opened.id, &sink_input(9100, ShadowReplyMode::ReadyStatus))
        .expect("declare sink on open campaign");
    assert_eq!(sink.dpi, 203, "the spec fixes 203 dpi as the default");

    clock.advance_secs(90);
    let closed = store.close_shadow_campaign(&opened.id).expect("close");
    assert_eq!(closed.status, ShadowCampaignStatus::Closed);
    assert_eq!(
        closed.closed_at.as_deref(),
        Some("2026-12-09T00:01:30.000Z")
    );

    let refused =
        store.create_shadow_sink(&opened.id, &sink_input(9101, ShadowReplyMode::NeverReply));
    assert!(
        matches!(refused, Err(EdgeError::Conflict(_))),
        "a closed campaign must refuse new sinks, got {refused:?}"
    );
    let refused = store.record_shadow_capture(capture_of(&opened.id, STREAM_001, b""));
    assert!(
        matches!(refused, Err(EdgeError::Conflict(_))),
        "a closed campaign must refuse captures, got {refused:?}"
    );
}

#[test]
fn same_stream_received_twice_is_stored_once_with_two_capture_rows() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let store = open_store(&dir, &clock);
    let campaign = open_campaign(&store, None);

    let first = store
        .record_shadow_capture(capture_of(&campaign.id, STREAM_001, b"READY"))
        .expect("first capture");
    clock.advance_ms(1_500);
    let second = store
        .record_shadow_capture(capture_of(&campaign.id, STREAM_001, b""))
        .expect("second capture");
    assert!(matches!(first, ShadowCaptureOutcome::Stored(_)));
    assert!(matches!(second, ShadowCaptureOutcome::Stored(_)));

    let rows = store.list_shadow_captures(&campaign.id).expect("list");
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].id, rows[1].id);
    for row in &rows {
        assert_eq!(row.sha256, STREAM_001_SHA256);
        assert_eq!(row.size_bytes, 33);
        assert_eq!(row.language, ShadowLanguage::Zpl);
        assert_eq!(
            row.verdict, None,
            "recording at the store seam runs no comparison"
        );
    }
    assert_eq!(rows[0].captured_at, "2026-12-09T00:00:00.000Z");
    assert_eq!(rows[1].captured_at, "2026-12-09T00:00:01.500Z");
    assert_eq!(
        rows[0].reply, b"READY",
        "the reply is stored with its capture"
    );
    assert_eq!(rows[1].reply, b"");

    let files: Vec<String> = std::fs::read_dir(store.shadow_capture_dir())
        .expect("capture dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(
        files,
        [STREAM_001_SHA256],
        "one file for two identical streams"
    );
    assert_eq!(
        store.shadow_capture_dir().parent(),
        Some(dir.path()),
        "streams live in the edge data directory"
    );
    assert_eq!(
        store
            .read_shadow_capture_stream(STREAM_001_SHA256)
            .expect("read stream"),
        STREAM_001
    );
    assert_eq!(
        store
            .get_shadow_campaign(&campaign.id)
            .expect("campaign")
            .captured_bytes,
        66
    );
}

#[test]
fn reaching_the_size_cap_stops_capture() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let store = open_store(&dir, &clock);
    // Room for exactly two 33-byte streams.
    let campaign = open_campaign(&store, Some(66));

    for stream in [STREAM_001, STREAM_002] {
        let outcome = store
            .record_shadow_capture(capture_of(&campaign.id, stream, b""))
            .expect("capture under the cap");
        assert!(matches!(outcome, ShadowCaptureOutcome::Stored(_)));
    }

    clock.advance_secs(5);
    let over = store
        .record_shadow_capture(capture_of(&campaign.id, STREAM_001, b""))
        .expect("capture over the cap");
    let ShadowCaptureOutcome::Stopped {
        campaign: stopped,
        newly_stopped,
    } = over
    else {
        panic!("the third stream must be refused, got {over:?}");
    };
    assert!(newly_stopped);
    assert_eq!(
        stopped.capture_stopped_at.as_deref(),
        Some("2026-12-09T00:00:05.000Z")
    );
    assert_eq!(stopped.captured_bytes, 66);

    clock.advance_secs(5);
    let later = store
        .record_shadow_capture(capture_of(&campaign.id, b"~HS", b""))
        .expect("capture after the stop");
    assert!(
        matches!(
            later,
            ShadowCaptureOutcome::Stopped {
                newly_stopped: false,
                ..
            }
        ),
        "capture stays stopped even for a stream that would fit, got {later:?}"
    );

    let rows = store.list_shadow_captures(&campaign.id).expect("list");
    assert_eq!(
        rows.iter().map(|r| r.sha256.as_str()).collect::<Vec<_>>(),
        [STREAM_001_SHA256, STREAM_002_SHA256]
    );
    assert_eq!(
        store
            .get_shadow_campaign(&campaign.id)
            .expect("campaign")
            .capture_stopped_at
            .as_deref(),
        Some("2026-12-09T00:00:05.000Z")
    );
}

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn shadow_public_types_are_send_and_sync() {
    assert_send_sync::<CreateShadowCampaignInput>();
    assert_send_sync::<CreateShadowSinkInput>();
    assert_send_sync::<NewShadowCapture>();
    assert_send_sync::<ShadowCampaignRecord>();
    assert_send_sync::<ShadowCampaignStatus>();
    assert_send_sync::<ShadowCaptureOutcome>();
    assert_send_sync::<zetik_edge::ShadowCaptureRecord>();
    assert_send_sync::<ShadowLanguage>();
    assert_send_sync::<ShadowReplyMode>();
    assert_send_sync::<zetik_edge::ShadowSinkRecord>();
}
