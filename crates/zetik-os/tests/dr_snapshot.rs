//! `VACUUM INTO` snapshots an active WAL `EdgeStore` under concurrent writes.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use tempfile::tempdir;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::ledger::{LedgerEventInput, SealReason, verify_ledger_file};
use zetik_edge::{EdgeStore, EdgeStoreConfig, ManualClock};
use zetik_os::{
    DrError, DrLayout, MAX_DR_AUX_FILE_BYTES, OsError, collect_dr_bundle, snapshot_database,
};

const CLOCK_START_MS: i64 = 1_797_069_600_000;

fn open_store(path: &std::path::Path) -> EdgeStore {
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[7_u8; 64]).expect("key");
    EdgeStore::open(
        &EdgeStoreConfig::new(path),
        key,
        Arc::new(ManualClock::new(CLOCK_START_MS)),
    )
    .expect("store")
}

fn event(n: u64) -> LedgerEventInput {
    LedgerEventInput {
        event_id: format!("evt-{n:08}"),
        event_type: "PRINT_COMPLETED".to_owned(),
        job_id: Some(format!("job-{n}")),
        actor_id: "dr-test".to_owned(),
        payload: BTreeMap::new(),
    }
}

#[test]
fn snapshot_is_consistent_while_writers_keep_appending() {
    let dir = tempdir().expect("dir");
    let db = dir.path().join("zetik-edge.db");
    let store = open_store(&db);
    for n in 0..50 {
        store.append_ledger_event(event(n)).expect("seed event");
    }
    store.seal_ledger(SealReason::Manual).expect("seal");

    let stop = Arc::new(AtomicBool::new(false));
    let written = Arc::new(AtomicU64::new(50));
    let writer = {
        let store = store.clone();
        let stop = Arc::clone(&stop);
        let written = Arc::clone(&written);
        thread::spawn(move || {
            let mut n = 50;
            while !stop.load(Ordering::Relaxed) {
                store
                    .append_ledger_event(event(n))
                    .expect("concurrent append");
                n += 1;
                written.store(n, Ordering::Relaxed);
                thread::yield_now();
            }
        })
    };

    let mut snapshot_counts = Vec::new();
    for round in 0..5 {
        let before = written.load(Ordering::Relaxed);
        let dest = dir.path().join(format!("snap-{round}.db"));
        let started = Instant::now();
        let info = snapshot_database(&db, &dest).expect("snapshot");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "snapshot blocked"
        );
        assert_eq!(info.bytes, fs::metadata(&dest).expect("meta").len());
        let report = verify_ledger_file(&dest, None).expect("snapshot ledger verifies");
        assert!(
            report.total_entries >= before,
            "{} < {before}",
            report.total_entries
        );
        assert!(report.sealed_entries >= 1);
        snapshot_counts.push(report.total_entries);
    }
    let after_snapshots = written.load(Ordering::Relaxed);
    stop.store(true, Ordering::Relaxed);
    writer.join().expect("writer thread");

    assert!(
        after_snapshots > 50,
        "the writer made no progress during snapshots"
    );
    let live = store
        .verify_ledger(None)
        .expect("live ledger still verifies");
    assert!(live.total_entries >= *snapshot_counts.last().expect("count"));
    store
        .append_ledger_event(event(1_000_000))
        .expect("live db still writable");
}

#[test]
fn snapshot_refuses_an_existing_destination() {
    let dir = tempdir().expect("dir");
    let db = dir.path().join("zetik-edge.db");
    let store = open_store(&db);
    store.append_ledger_event(event(1)).expect("event");
    let dest = dir.path().join("taken.db");
    fs::write(&dest, b"keep me").expect("write");
    assert!(snapshot_database(&db, &dest).is_err());
    assert_eq!(fs::read(&dest).expect("read"), b"keep me");
}

#[test]
fn snapshot_of_a_missing_database_fails() {
    let dir = tempdir().expect("dir");
    let err = snapshot_database(&dir.path().join("absent.db"), &dir.path().join("out.db"))
        .expect_err("missing db");
    assert!(matches!(err, DrError::Database { .. }), "{err:?}");
}

#[test]
fn bundle_collects_state_but_never_the_node_identity() {
    let state = tempdir().expect("state");
    let store = open_store(&state.path().join("zetik-edge.db"));
    store.append_ledger_event(event(1)).expect("event");
    fs::write(state.path().join("zetik-edge.db.key"), b"signing-key").expect("key");
    fs::create_dir_all(state.path().join("license")).expect("license dir");
    fs::write(state.path().join("license/license.zlic"), b"zlic").expect("zlic");
    fs::write(state.path().join("license/node.seed"), [9_u8; 32]).expect("seed");
    fs::write(state.path().join("license/binding.cbor"), b"binding").expect("binding");
    fs::create_dir_all(state.path().join("network")).expect("network dir");
    fs::write(state.path().join("network/10-eth0.network"), b"[Match]").expect("net");

    let bundle = collect_dr_bundle(state.path(), &DrLayout::appliance_default()).expect("bundle");

    assert!(bundle.database.starts_with(b"SQLite format 3\0"));
    let names: Vec<&str> = bundle.files.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        vec![
            "license/license.zlic",
            "network/10-eth0.network",
            "zetik-edge.db.key"
        ]
    );
    let leftovers: Vec<_> = fs::read_dir(state.path().join("dr"))
        .map(|dir| dir.map(|e| e.expect("entry").file_name()).collect())
        .unwrap_or_default();
    assert!(
        leftovers.is_empty(),
        "temp snapshot left behind: {leftovers:?}"
    );
}

#[cfg(unix)]
#[test]
fn bundle_refuses_symlinked_state_files() {
    let state = tempdir().expect("state");
    let outside = tempdir().expect("outside");
    let store = open_store(&state.path().join("zetik-edge.db"));
    store.append_ledger_event(event(1)).expect("event");
    fs::write(outside.path().join("secret"), b"host secret").expect("secret");
    fs::create_dir_all(state.path().join("network")).expect("network");
    std::os::unix::fs::symlink(
        outside.path().join("secret"),
        state.path().join("network/evil.network"),
    )
    .expect("link");
    let err = collect_dr_bundle(state.path(), &DrLayout::appliance_default()).expect_err("link");
    assert!(
        matches!(err, DrError::Os(OsError::SymlinkRefused { .. })),
        "{err:?}"
    );
}

#[test]
fn bundle_refuses_an_oversized_state_file() {
    let state = tempdir().expect("state");
    let store = open_store(&state.path().join("zetik-edge.db"));
    store.append_ledger_event(event(1)).expect("event");
    let file = fs::File::create(state.path().join("zetik-edge.db.key")).expect("create");
    file.set_len(MAX_DR_AUX_FILE_BYTES + 1).expect("sparse");
    drop(file);
    let err = collect_dr_bundle(state.path(), &DrLayout::appliance_default()).expect_err("big");
    assert!(
        matches!(err, DrError::Os(OsError::InputTooLarge { .. })),
        "{err:?}"
    );
}
