//! Boot assessment after a `.zos` update: bless the new slot, or roll back.
//!
//! The edge runs as a real loopback `EdgeServer`; firmware is the
//! `FileApplianceHost` emulation, so no root or UEFI is needed.

// Rust guideline compliant 2026-12-12

#![expect(
    clippy::expect_used,
    reason = "integration test helpers assert via expect"
)]

use std::collections::BTreeMap;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rusqlite::Connection;
use tempfile::TempDir;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, EdgeServer, EdgeServerConfig, EdgeServerHandle, EdgeStore, EdgeStoreConfig,
    LedgerEntry, LedgerEventInput, SystemClock, cbor_to_json, decode_deterministic_cbor,
};
use zetik_os::{
    ASSESSMENT_WINDOW, ApplianceHost, AssessmentClock, AssessmentOutcome, AssessmentProbe,
    BootAssessor, BootEntry, BootPreparation, EDGE_DATABASE_FILE, EDGE_TOKEN_FILE, EdgeEndpoint,
    EdgeUpdateLedger, FileApplianceHost, FileHostConfig, OperatorRollback, OsArch,
    OsUpdateManifest, OsUpdater, PendingUpdate, RebootReason, SNAPSHOT_DIR, SlotId, ZosPayloads,
    prepare_boot, request_operator_rollback, seal_zos,
};

const ROOTFS: &[u8] = &[0x11; 9_000];
const VERITY: &[u8] = &[0x22; 1_500];
const UKI: &[u8] = &[0x33; 3_000];
const VERSION: &str = "2027.1.0";
const RUNNING: &str = "2026.12.0";
const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn cold_root() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| {
        CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0x5A; 64])
            .expect("cold root key")
    })
}

/// Sealed once per test binary: SLH-DSA signing takes seconds.
fn bundle() -> Vec<u8> {
    static CELL: OnceLock<Vec<u8>> = OnceLock::new();
    CELL.get_or_init(|| {
        let payloads = ZosPayloads {
            rootfs: ROOTFS,
            verity: VERITY,
            uki: UKI,
        };
        let manifest =
            OsUpdateManifest::for_payloads(VERSION, OsArch::X86_64, vec![0xAB; 32], 3, &payloads)
                .expect("manifest");
        seal_zos(&manifest, &payloads, cold_root()).expect("seal")
    })
    .clone()
}

/// An appliance running `RUNNING` from slot A with a real edge database.
struct Appliance {
    dir: TempDir,
    host: FileApplianceHost,
}

impl Appliance {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let host = open_host(dir.path(), EdgeEndpoint::default());
        host.write_boot_entry(&BootEntry::new(SlotId::A, RUNNING).expect("entry"))
            .expect("entry a");
        host.write_boot_entry(&BootEntry::new(SlotId::B, "2026.11.0").expect("entry"))
            .expect("entry b");
        let store = open_store(&host);
        let admin = store
            .create_api_key("boot-assessor", ApiKeyScope::Admin, None, "test-bootstrap")
            .expect("admin key");
        drop(store);
        let token = host
            .state_path(Path::new(EDGE_TOKEN_FILE))
            .expect("token path");
        fs::write(token, format!("{}\n", admin.api_key)).expect("token file");
        Self { dir, host }
    }

    fn database(&self) -> PathBuf {
        self.host.state_root().join(EDGE_DATABASE_FILE)
    }

    /// Stages the release into slot B and reboots into it.
    fn stage_and_reboot(&self) {
        let inbox = self.dir.path().join("inbox");
        fs::create_dir_all(&inbox).expect("inbox");
        fs::write(inbox.join("update.zos"), bundle()).expect("bundle");
        let _ = OsUpdater::new(&self.host, cold_root().verifying_key(), OsArch::X86_64)
            .stage(&inbox, Path::new("update.zos"))
            .expect("stage");
        assert_eq!(self.host.simulate_reboot().expect("reboot"), SlotId::B);
    }

    /// Starts the edge on the live database and points the host at it.
    async fn start_edge(&mut self) -> (EdgeStore, EdgeServerHandle) {
        let store = open_store(&self.host);
        let handle = EdgeServer::new(
            store.clone(),
            Arc::new(SystemClock),
            EdgeServerConfig::default(),
        )
        .expect("server")
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
        let endpoint = EdgeEndpoint::new(handle.local_addr()).expect("endpoint");
        self.host = open_host(self.dir.path(), endpoint);
        (store, handle)
    }

    fn entry(&self, slot: SlotId) -> Option<BootEntry> {
        self.host
            .boot_entries()
            .expect("entries")
            .into_iter()
            .find(|entry| entry.slot() == slot)
    }
}

fn open_host(dir: &Path, edge_endpoint: EdgeEndpoint) -> FileApplianceHost {
    FileApplianceHost::create(
        dir.join("machine"),
        FileHostConfig {
            slot_capacity_bytes: 64 * 1024,
            edge_endpoint,
        },
    )
    .expect("host")
}

fn open_store(host: &FileApplianceHost) -> EdgeStore {
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[158_u8; 64]).expect("key");
    EdgeStore::open(
        &EdgeStoreConfig::new(host.state_root().join(EDGE_DATABASE_FILE)),
        key,
        Arc::new(SystemClock),
    )
    .expect("edge store")
}

fn update_events(store: &EdgeStore) -> Vec<LedgerEntry> {
    store
        .read_ledger_entries(1, 100)
        .expect("ledger")
        .into_iter()
        .filter(|entry| entry.event_type.starts_with("SYSTEM_UPDATE_"))
        .collect()
}

fn schema_version(path: &Path) -> u32 {
    Connection::open(path)
        .expect("db")
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |row| {
            row.get(0)
        })
        .expect("schema")
}

/// Clock that only moves when the assessor pauses or a probe spends time.
#[derive(Debug, Clone, Default)]
struct FakeClock(Arc<Mutex<Duration>>);

impl FakeClock {
    fn advance(&self, by: Duration) {
        let mut now = self.0.lock().expect("clock");
        *now += by;
    }
}

impl AssessmentClock for FakeClock {
    fn now(&self) -> Duration {
        *self.0.lock().expect("clock")
    }

    fn pause(&self, duration: Duration) {
        self.advance(duration);
    }
}

/// Probe that always fails with a fixed reason.
#[derive(Debug)]
struct FailingProbe;

impl AssessmentProbe for FailingProbe {
    fn name(&self) -> &'static str {
        "spooler-self-test"
    }

    fn check(&self, _remaining: Duration) -> Result<(), String> {
        Err("pool-1 has no live spooler".to_owned())
    }
}

/// Probe that passes, but only after spending `cost` on the clock.
#[derive(Debug)]
struct SlowProbe {
    clock: FakeClock,
    cost: Duration,
}

impl AssessmentProbe for SlowProbe {
    fn name(&self) -> &'static str {
        "edge-healthz"
    }

    fn check(&self, _remaining: Duration) -> Result<(), String> {
        self.clock.advance(self.cost);
        Ok(())
    }
}

/// Ledger that must not be called.
#[derive(Debug)]
struct UnreachableLedger;

impl zetik_os::UpdateLedger for UnreachableLedger {
    fn record(&self, event: &zetik_os::UpdateEvent) -> Result<(), zetik_os::OsError> {
        panic!("no outcome may be recorded yet, got {event:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_healthy_new_slot_is_blessed_within_the_window_and_audited() {
    let mut appliance = Appliance::new();
    appliance.stage_and_reboot();
    let (store, handle) = appliance.start_edge().await;

    let host = appliance.host.clone();
    let clock = FakeClock::default();
    let assessor_clock = clock.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        BootAssessor::for_edge(&host)
            .expect("assessor")
            .with_clock(Box::new(assessor_clock))
            .assess()
            .expect("assess")
    })
    .await
    .expect("join");

    assert!(clock.now() < ASSESSMENT_WINDOW);
    assert_eq!(
        outcome,
        AssessmentOutcome::Blessed {
            slot: SlotId::B,
            version: VERSION.to_owned()
        }
    );
    let entry = appliance.entry(SlotId::B).expect("entry b");
    assert!(entry.is_blessed());
    assert_eq!(PendingUpdate::load(&appliance.host).expect("journal"), None);
    let events = update_events(&store);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, "SYSTEM_UPDATE_BLESSED");
    let payload = cbor_to_json(&decode_deterministic_cbor(&events[0].payload_cbor).expect("cbor"));
    assert_eq!(payload["slot"], "b");
    assert_eq!(payload["version"], VERSION);
    assert_eq!(payload["previous_version"], RUNNING);
    store.verify_ledger(None).expect("ledger chain");
    assert!(appliance.host.reboot_requests().expect("reboots").len() <= 1);
    assert_eq!(appliance.host.simulate_reboot().expect("reboot"), SlotId::B);
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failing_slot_rolls_back_and_the_fallback_restores_and_audits() {
    let mut appliance = Appliance::new();
    let snapshot_schema = schema_version(&appliance.database());
    appliance.stage_and_reboot();
    // The failed release migrates the live database past the snapshot schema.
    Connection::open(appliance.database())
        .expect("db")
        .execute(
            "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, 'future', 0)",
            [snapshot_schema + 1000],
        )
        .expect("future migration");

    let clock = FakeClock::default();
    let outcome = BootAssessor::new(&appliance.host, Box::new(UnreachableLedger))
        .with_probe(Box::new(FailingProbe))
        .with_clock(Box::new(clock.clone()))
        .assess()
        .expect("assess");
    let AssessmentOutcome::RollbackRequested { reason } = outcome else {
        panic!("expected a rollback request, got {outcome:?}");
    };
    assert!(reason.contains("spooler-self-test"), "{reason}");
    assert!(clock.now() <= ASSESSMENT_WINDOW);
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots").last(),
        Some(&RebootReason::AssessmentFailed)
    );
    assert!(!appliance.entry(SlotId::B).expect("entry b").is_blessed());

    assert_eq!(appliance.host.simulate_reboot().expect("reboot"), SlotId::A);
    assert_eq!(
        prepare_boot(&appliance.host).expect("prepare"),
        BootPreparation::RestoredSnapshot
    );
    assert_eq!(schema_version(&appliance.database()), snapshot_schema);
    assert_eq!(
        prepare_boot(&appliance.host).expect("prepare again"),
        BootPreparation::RestoredSnapshot
    );

    let (store, handle) = appliance.start_edge().await;
    let host = appliance.host.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        BootAssessor::for_edge(&host)
            .expect("assessor")
            .assess()
            .expect("assess")
    })
    .await
    .expect("join");
    assert_eq!(
        outcome,
        AssessmentOutcome::RolledBack {
            failed_slot: SlotId::B,
            restored: true
        }
    );
    let events = update_events(&store);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, "SYSTEM_UPDATE_ROLLBACK");
    let payload = cbor_to_json(&decode_deterministic_cbor(&events[0].payload_cbor).expect("cbor"));
    assert_eq!(payload["slot"], "b");
    assert_eq!(payload["version"], VERSION);
    assert_eq!(payload["restored"], true);
    assert!(
        payload["reason"]
            .as_str()
            .expect("reason")
            .contains("no live spooler")
    );
    store.verify_ledger(None).expect("ledger chain");
    assert_eq!(appliance.entry(SlotId::B), None);
    assert_eq!(PendingUpdate::load(&appliance.host).expect("journal"), None);
    assert_eq!(appliance.host.simulate_reboot().expect("reboot"), SlotId::A);
    handle.shutdown().await;
}

/// A ledger row the failed release appends.
fn failed_release_row(event_id: &str) -> LedgerEventInput {
    LedgerEventInput {
        event_id: event_id.to_owned(),
        event_type: "PRINT_COMPLETED".to_owned(),
        job_id: None,
        actor_id: "failed-release".to_owned(),
        payload: BTreeMap::new(),
    }
}

fn lower_hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
        out
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_snapshot_restore_keeps_the_discarded_ledger_rows_and_audits_them() {
    let mut appliance = Appliance::new();
    let snapshot_schema = schema_version(&appliance.database());
    appliance.stage_and_reboot();
    // The failed release appends two ledger rows, then migrates the schema.
    let store = open_store(&appliance.host);
    let _ = store
        .append_ledger_event(failed_release_row("evt-failed-1"))
        .expect("row 1");
    let _ = store
        .append_ledger_event(failed_release_row("evt-failed-2"))
        .expect("row 2");
    drop(store);
    Connection::open(appliance.database())
        .expect("db")
        .execute(
            "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, 'future', 0)",
            [snapshot_schema + 1000],
        )
        .expect("future migration");
    let _ = BootAssessor::new(&appliance.host, Box::new(UnreachableLedger))
        .with_probe(Box::new(FailingProbe))
        .with_clock(Box::new(FakeClock::default()))
        .assess()
        .expect("assess");
    assert_eq!(appliance.host.simulate_reboot().expect("reboot"), SlotId::A);

    assert_eq!(
        prepare_boot(&appliance.host).expect("prepare"),
        BootPreparation::RestoredSnapshot
    );
    let discarded = appliance
        .host
        .state_root()
        .join(SNAPSHOT_DIR)
        .join(format!("discarded-{VERSION}.sqlite"));
    let conn = Connection::open(&discarded).expect("discarded database");
    let mut rows = conn
        .prepare(
            "SELECT event_id FROM print_ledger WHERE actor_id = 'failed-release' ORDER BY seq_no",
        )
        .expect("query");
    let kept: Vec<String> = rows
        .query_map([], |row| row.get(0))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("event ids");
    assert_eq!(kept, ["evt-failed-1", "evt-failed-2"]);
    // Closing the store seals the chain, so the newest discarded row is a seal.
    let (newest_type, newest_hash): (String, Vec<u8>) = conn
        .query_row(
            "SELECT event_type, entry_hash FROM print_ledger ORDER BY seq_no DESC LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("newest discarded row");
    assert_eq!(newest_type, "PERIODIC_PQC_SEAL");

    let (store, handle) = appliance.start_edge().await;
    let host = appliance.host.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        BootAssessor::for_edge(&host)
            .expect("assessor")
            .assess()
            .expect("assess")
    })
    .await
    .expect("join");
    assert_eq!(
        outcome,
        AssessmentOutcome::RolledBack {
            failed_slot: SlotId::B,
            restored: true
        }
    );
    let events = update_events(&store);
    assert_eq!(events.len(), 1);
    let payload = cbor_to_json(&decode_deterministic_cbor(&events[0].payload_cbor).expect("cbor"));
    // The two appended rows plus the seal written when the store closed.
    assert_eq!(payload["dropped_ledger_rows"], 3);
    assert_eq!(payload["dropped_ledger_head"], lower_hex(&newest_hash));
    assert!(
        store
            .read_ledger_entries(1, 100)
            .expect("ledger")
            .iter()
            .all(|entry| entry.actor_id != "failed-release"),
        "the live ledger is the snapshot's"
    );
    store.verify_ledger(None).expect("ledger chain");
    handle.shutdown().await;
}

#[test]
fn probes_that_pass_only_after_the_window_request_a_rollback() {
    let appliance = Appliance::new();
    appliance.stage_and_reboot();

    let clock = FakeClock::default();
    let outcome = BootAssessor::new(&appliance.host, Box::new(UnreachableLedger))
        .with_probe(Box::new(SlowProbe {
            clock: clock.clone(),
            cost: ASSESSMENT_WINDOW + Duration::from_secs(1),
        }))
        .with_clock(Box::new(clock))
        .assess()
        .expect("assess");

    let AssessmentOutcome::RollbackRequested { reason } = outcome else {
        panic!("expected a rollback request, got {outcome:?}");
    };
    assert!(reason.contains("window"), "{reason}");
    assert!(!appliance.entry(SlotId::B).expect("entry b").is_blessed());
    let pending = PendingUpdate::load(&appliance.host)
        .expect("journal")
        .expect("pending");
    assert_eq!(pending.failure.as_deref(), Some(reason.as_str()));
    assert_eq!(appliance.host.simulate_reboot().expect("reboot"), SlotId::A);
}

#[test]
fn a_fallback_with_an_intact_database_keeps_it_and_records_the_reason() {
    let appliance = Appliance::new();
    appliance.stage_and_reboot();
    let _ = BootAssessor::new(&appliance.host, Box::new(UnreachableLedger))
        .with_probe(Box::new(FailingProbe))
        .with_clock(Box::new(FakeClock::default()))
        .assess()
        .expect("assess");
    assert_eq!(appliance.host.simulate_reboot().expect("reboot"), SlotId::A);

    assert_eq!(
        prepare_boot(&appliance.host).expect("prepare"),
        BootPreparation::KeptDatabase
    );
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let outcome = BootAssessor::new(
        &appliance.host,
        Box::new(RecordingLedger(Arc::clone(&recorded))),
    )
    .assess()
    .expect("assess");
    assert_eq!(
        outcome,
        AssessmentOutcome::RolledBack {
            failed_slot: SlotId::B,
            restored: false
        }
    );
    let events = recorded.lock().expect("events");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, zetik_os::UpdateEventKind::Rollback);
    assert_eq!(events[0].restored, Some(false));
    assert!(
        events[0]
            .reason
            .as_deref()
            .expect("reason")
            .contains("pool-1 has no live spooler")
    );
}

#[test]
fn nothing_pending_means_nothing_to_assess() {
    let appliance = Appliance::new();
    assert_eq!(
        prepare_boot(&appliance.host).expect("prepare"),
        BootPreparation::NothingToDo
    );
    let outcome = BootAssessor::new(&appliance.host, Box::new(UnreachableLedger))
        .with_probe(Box::new(FailingProbe))
        .assess()
        .expect("assess");
    assert_eq!(outcome, AssessmentOutcome::NothingPending);
}

#[test]
fn a_failed_ledger_write_keeps_the_journal_for_the_next_run() {
    let appliance = Appliance::new();
    appliance.stage_and_reboot();
    // Nothing listens on the default edge port of this host.
    let ledger = EdgeUpdateLedger::new(
        EdgeEndpoint::new(SocketAddr::new(LOOPBACK, 1)).expect("endpoint"),
        "unused".to_owned(),
    );
    let result = BootAssessor::new(&appliance.host, Box::new(ledger))
        .with_clock(Box::new(FakeClock::default()))
        .assess();
    assert!(result.is_err());
    assert!(appliance.entry(SlotId::B).expect("entry b").is_blessed());
    assert!(
        PendingUpdate::load(&appliance.host)
            .expect("journal")
            .is_some()
    );
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let outcome = BootAssessor::new(
        &appliance.host,
        Box::new(RecordingLedger(Arc::clone(&recorded))),
    )
    .with_probe(Box::new(FailingProbe))
    .assess()
    .expect("retry");
    assert_eq!(
        outcome,
        AssessmentOutcome::Blessed {
            slot: SlotId::B,
            version: VERSION.to_owned()
        }
    );
    assert_eq!(recorded.lock().expect("events").len(), 1);
}

/// Stages the release into slot B, boots it, and blesses it.
fn bless_update(appliance: &Appliance) {
    appliance.stage_and_reboot();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let outcome = BootAssessor::new(&appliance.host, Box::new(RecordingLedger(recorded)))
        .assess()
        .expect("bless");
    assert!(
        matches!(outcome, AssessmentOutcome::Blessed { .. }),
        "{outcome:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_operator_rollback_restores_the_pre_update_database_and_audits() {
    let mut appliance = Appliance::new();
    let snapshot_schema = schema_version(&appliance.database());
    bless_update(&appliance);
    // The blessed release migrated the live database past the snapshot schema.
    Connection::open(appliance.database())
        .expect("db")
        .execute(
            "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, 'future', 0)",
            [snapshot_schema + 1000],
        )
        .expect("future migration");

    let rollback = request_operator_rollback(&appliance.host).expect("rollback");
    assert_eq!(
        rollback,
        OperatorRollback {
            from_slot: SlotId::B,
            to_slot: SlotId::A
        }
    );
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots").last(),
        Some(&RebootReason::Operator)
    );
    assert_eq!(appliance.host.simulate_reboot().expect("reboot"), SlotId::A);
    assert_eq!(
        prepare_boot(&appliance.host).expect("prepare"),
        BootPreparation::RestoredSnapshot
    );
    assert_eq!(schema_version(&appliance.database()), snapshot_schema);

    let (store, handle) = appliance.start_edge().await;
    let host = appliance.host.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        BootAssessor::for_edge(&host)
            .expect("assessor")
            .assess()
            .expect("assess")
    })
    .await
    .expect("join");
    assert_eq!(
        outcome,
        AssessmentOutcome::RolledBack {
            failed_slot: SlotId::B,
            restored: true
        }
    );
    let events = update_events(&store);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, "SYSTEM_UPDATE_ROLLBACK");
    let payload = cbor_to_json(&decode_deterministic_cbor(&events[0].payload_cbor).expect("cbor"));
    assert_eq!(payload["slot"], "b");
    assert_eq!(payload["version"], VERSION);
    assert_eq!(payload["previous_version"], RUNNING);
    assert_eq!(payload["restored"], true);
    assert!(
        payload["reason"]
            .as_str()
            .expect("reason")
            .contains("operator"),
        "{payload}"
    );
    assert_eq!(appliance.entry(SlotId::B), None);
    assert_eq!(PendingUpdate::load(&appliance.host).expect("journal"), None);
    handle.shutdown().await;
}

#[test]
fn an_operator_rollback_is_refused_while_an_update_awaits_assessment() {
    let appliance = Appliance::new();
    appliance.stage_and_reboot();
    let before = appliance.host.boot_entries().expect("entries");
    let reboots = appliance.host.reboot_requests().expect("reboots").len();

    assert!(request_operator_rollback(&appliance.host).is_err());
    assert_eq!(appliance.host.boot_entries().expect("entries"), before);
    assert_eq!(
        appliance.host.reboot_requests().expect("reboots").len(),
        reboots
    );
}

#[test]
fn an_operator_rollback_is_refused_without_a_pre_update_snapshot() {
    // Slot A runs a release that never came through an update: no snapshot.
    let appliance = Appliance::new();
    let before = appliance.host.boot_entries().expect("entries");

    let err = request_operator_rollback(&appliance.host).expect_err("refused");
    assert!(err.to_string().contains("snapshot"), "{err}");
    assert_eq!(appliance.host.boot_entries().expect("entries"), before);
    assert_eq!(appliance.host.reboot_requests().expect("reboots"), []);
    assert_eq!(PendingUpdate::load(&appliance.host).expect("journal"), None);
}

/// Ledger that keeps every event in memory.
#[derive(Debug)]
struct RecordingLedger(Arc<Mutex<Vec<zetik_os::UpdateEvent>>>);

impl zetik_os::UpdateLedger for RecordingLedger {
    fn record(&self, event: &zetik_os::UpdateEvent) -> Result<(), zetik_os::OsError> {
        self.0.lock().expect("events").push(event.clone());
        Ok(())
    }
}
