//! `.zdr` restore onto a clean state directory recovers the appliance and verifies it.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::Connection;
use tempfile::{TempDir, tempdir};
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::ledger::{LedgerEventInput, SealReason};
use zetik_edge::models::{CreatePrinterPoolInput, CreateTemplateCommitInput, CreateTemplateInput};
use zetik_edge::{EdgeStore, EdgeStoreConfig, ManualClock};
use zetik_os::{
    DrBundle, DrError, DrLayout, DrRecoveryKey, LICENSE_NODE_SEED_LEN, OsError,
    RESTORE_STAGING_SUFFIX, RestoreSwapFs, collect_dr_bundle, dr_keygen, load_dr_public_key,
    read_recovery_key_file, restore_zdr, restore_zdr_bytes, restore_zdr_bytes_with, seal_zdr,
};

/// 2026-12-12T10:00:00.000Z
const NOW_MS: i64 = 1_797_069_600_000;
const OLD_NODE_SEED: [u8; 32] = [0xAB; 32];

/// A populated appliance state directory plus its sealed backup.
struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    state: PathBuf,
    archive: PathBuf,
    key: DrRecoveryKey,
}

fn open_store(path: &Path) -> EdgeStore {
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[7_u8; 64]).expect("key");
    EdgeStore::open(
        &EdgeStoreConfig::new(path),
        key,
        Arc::new(ManualClock::new(NOW_MS)),
    )
    .expect("store")
}

fn populate(state: &Path) {
    let store = open_store(&state.join("zetik-edge.db"));
    let template = store
        .create_template(CreateTemplateInput {
            id: Some("tpl-1".to_owned()),
            tenant_id: "tenant-a".to_owned(),
            slug: "pallet-label".to_owned(),
            name: "Pallet label".to_owned(),
            description: String::new(),
        })
        .expect("template");
    for (n, parent) in [(1, None), (2, Some("cmt-1".to_owned()))] {
        store
            .create_template_commit(CreateTemplateCommitInput {
                id: Some(format!("cmt-{n}")),
                template_id: template.id.clone(),
                parent_commit_id: parent,
                ir_payload: format!("ir-v{n}").into_bytes(),
                author_id: "alice".to_owned(),
                commit_message: format!("revision {n}"),
                activate: true,
            })
            .expect("commit");
    }
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-1".to_owned()),
            site_id: "site-a".to_owned(),
            name: "Line 1".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 2,
        })
        .expect("pool");
    for n in 0..40_u64 {
        store
            .append_ledger_event(LedgerEventInput {
                event_id: format!("evt-{n:04}"),
                event_type: "PRINT_COMPLETED".to_owned(),
                job_id: Some(format!("job-{n}")),
                actor_id: "dr-test".to_owned(),
                payload: BTreeMap::new(),
            })
            .expect("event");
    }
    store.seal_ledger(SealReason::Manual).expect("seal");
    drop(store);

    let conn = Connection::open(state.join("zetik-edge.db")).expect("raw conn");
    conn.execute(
        "INSERT INTO compliance_approvals (id, template_commit_id, approver_id, approver_role,
             decision, reason, suite_id, signature, verifying_key, signed_at)
         VALUES ('apr-1', 'cmt-2', 'bob', 'QA', 'APPROVED', 'ok', 3, x'0102', x'0304',
             '2026-12-12T10:00:00.000Z')",
        [],
    )
    .expect("approval");
    conn.execute(
        "INSERT INTO serial_pools (id, tenant_id, name, scheme, next_value, max_value,
             created_at, updated_at)
         VALUES ('sp-1', 'tenant-a', 'SSCC', 'SSCC', 4242, 999999,
             '2026-12-12T10:00:00.000Z', '2026-12-12T10:00:00.000Z')",
        [],
    )
    .expect("serial pool");
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, bytes).expect("write");
}

fn fixture() -> Fixture {
    let dir = tempdir().expect("dir");
    let root = dir.path().to_path_buf();
    let state = root.join("source-state");
    fs::create_dir(&state).expect("state");
    populate(&state);
    write(&state.join("license/license.zlic"), b"license-bytes");
    write(&state.join("license/node.seed"), &OLD_NODE_SEED);
    write(&state.join("license/binding.cbor"), b"old-binding");
    write(
        &state.join("network/10-eth0.network"),
        b"[Match]\nName=eth0\n",
    );

    let export = root.join("recovery-key.txt");
    dr_keygen(&state, &export).expect("keygen");
    let key = read_recovery_key_file(&export).expect("recovery key");
    let bundle = collect_dr_bundle(&state, &DrLayout::appliance_default()).expect("bundle");
    let archive_bytes = seal_zdr(
        &bundle,
        &load_dr_public_key(&state).expect("public key"),
        NOW_MS,
        "1.4.0",
    )
    .expect("seal");
    let archive = root.join("backup.zdr");
    fs::write(&archive, archive_bytes).expect("archive");
    Fixture {
        _dir: dir,
        root,
        state,
        archive,
        key,
    }
}

fn rows(db: &Path, sql: &str) -> Vec<String> {
    let conn = Connection::open(db).expect("open");
    let mut stmt = conn.prepare(sql).expect("prepare");
    stmt.query_map([], |row| row.get::<_, String>(0))
        .expect("query")
        .map(|r| r.expect("row"))
        .collect()
}

#[test]
fn restore_onto_a_clean_directory_recovers_the_appliance() {
    let fx = fixture();
    let target = fx.root.join("restored");
    let report = restore_zdr(
        &fx.archive,
        &fx.key,
        &target,
        &DrLayout::appliance_default(),
    )
    .expect("restore");

    assert!(
        report.elapsed < Duration::from_secs(60),
        "{:?}",
        report.elapsed
    );
    // 40 print events plus the entry written by the manual seal.
    assert_eq!(report.ledger_entries, 41);
    assert_eq!(report.sealed_entries, 1);
    assert_eq!(report.header.source_version, "1.4.0");
    assert_eq!(report.previous_state, None);

    let db = target.join("zetik-edge.db");
    assert_eq!(rows(&db, "SELECT slug FROM templates"), ["pallet-label"]);
    assert_eq!(
        rows(
            &db,
            "SELECT commit_message FROM template_commits ORDER BY id"
        ),
        ["revision 1", "revision 2"]
    );
    assert_eq!(
        rows(
            &db,
            "SELECT approver_id || ':' || decision FROM compliance_approvals"
        ),
        ["bob:APPROVED"]
    );
    assert_eq!(
        rows(&db, "SELECT CAST(next_value AS TEXT) FROM serial_pools"),
        ["4242"]
    );
    assert_eq!(rows(&db, "SELECT name FROM printer_pools"), ["Line 1"]);

    assert_eq!(
        fs::read(target.join("license/license.zlic")).expect("license"),
        b"license-bytes"
    );
    assert_eq!(
        fs::read(target.join("network/10-eth0.network")).expect("network"),
        b"[Match]\nName=eth0\n"
    );
    assert_eq!(
        fs::read(target.join("dr/recovery.ek")).expect("ek"),
        fs::read(fx.state.join("dr/recovery.ek")).expect("source ek")
    );
    assert_eq!(
        target.join("zetik-edge.db.key").exists(),
        fx.state.join("zetik-edge.db.key").exists()
    );

    let seed = fs::read(target.join("license/node.seed")).expect("fresh seed");
    assert_eq!(seed.len(), LICENSE_NODE_SEED_LEN);
    assert_ne!(seed, OLD_NODE_SEED, "restore must mint a new node identity");
    assert!(!target.join("license/binding.cbor").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(target.join("license/node.seed"))
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert!(!fx.root.join(".restored.restore-staging").exists());
}

#[test]
fn restore_replaces_an_empty_target_and_moves_a_populated_one_aside() {
    let fx = fixture();
    let layout = DrLayout::appliance_default();
    let empty = fx.root.join("empty");
    fs::create_dir(&empty).expect("empty");
    let report = restore_zdr(&fx.archive, &fx.key, &empty, &layout).expect("restore");
    assert_eq!(report.previous_state, None);
    assert!(empty.join("zetik-edge.db").is_file());

    let busy = fx.root.join("busy");
    write(&busy.join("old.txt"), b"previous");
    let report = restore_zdr(&fx.archive, &fx.key, &busy, &layout).expect("restore");
    let previous = fx.root.join("busy.pre-restore");
    assert_eq!(report.previous_state, Some(previous.clone()));
    assert_eq!(
        fs::read(previous.join("old.txt")).expect("kept"),
        b"previous"
    );
    assert!(!busy.join("old.txt").exists());
    assert!(busy.join("zetik-edge.db").is_file());

    write(&busy.join("again.txt"), b"x");
    let err = restore_zdr(&fx.archive, &fx.key, &busy, &layout).expect_err("pre-restore exists");
    assert!(matches!(err, DrError::Refused { .. }), "{err:?}");
}

#[test]
fn restore_with_the_wrong_key_leaves_the_target_untouched() {
    let fx = fixture();
    let wrong = DrRecoveryKey::from_seed(&[0x55; 64]).expect("wrong key");
    let target = fx.root.join("restored");
    let err = restore_zdr(&fx.archive, &wrong, &target, &DrLayout::appliance_default())
        .expect_err("wrong key");
    assert!(matches!(err, DrError::AuthenticationFailed), "{err:?}");
    assert!(!target.exists());
    assert!(!fx.root.join(".restored.restore-staging").exists());
}

fn sealed_with_database(fx: &Fixture, database: Vec<u8>) -> Vec<u8> {
    let bundle = DrBundle {
        database,
        files: BTreeMap::new(),
    };
    seal_zdr(&bundle, fx.key.public_key(), NOW_MS, "1.4.0").expect("seal")
}

#[test]
fn restore_refuses_a_corrupt_database() {
    let fx = fixture();
    let archive = sealed_with_database(&fx, b"definitely not sqlite".repeat(200));
    let target = fx.root.join("restored");
    let err = restore_zdr_bytes(&archive, &fx.key, &target, &DrLayout::appliance_default())
        .expect_err("corrupt db");
    assert!(
        matches!(
            err,
            DrError::Database { .. } | DrError::IntegrityCheck { .. }
        ),
        "{err:?}"
    );
    assert!(!target.exists());
    assert!(!fx.root.join(".restored.restore-staging").exists());
}

#[test]
fn restore_refuses_a_broken_ledger_hash_chain() {
    let fx = fixture();
    let copy = fx.root.join("tampered.db");
    let bundle = collect_dr_bundle(&fx.state, &DrLayout::appliance_default()).expect("bundle");
    fs::write(&copy, &bundle.database).expect("copy");
    let conn = Connection::open(&copy).expect("open copy");
    conn.execute_batch("DROP TRIGGER trg_print_ledger_no_update;")
        .expect("drop trigger");
    let changed = conn
        .execute(
            "UPDATE print_ledger SET payload_cbor = x'a161616162' WHERE seq_no = 7",
            [],
        )
        .expect("tamper");
    assert_eq!(changed, 1);
    let stored: Vec<u8> = conn
        .query_row(
            "SELECT payload_cbor FROM print_ledger WHERE seq_no = 7",
            [],
            |r| r.get(0),
        )
        .expect("read back");
    assert_eq!(stored, [0xa1, 0x61, 0x61, 0x61, 0x62]);
    drop(conn);
    assert!(
        !fx.root.join("tampered.db-wal").exists(),
        "tamper must be checkpointed into the main file"
    );
    assert!(
        zetik_edge::ledger::verify_ledger_file(&copy, None).is_err(),
        "precondition"
    );
    let archive = sealed_with_database(&fx, fs::read(&copy).expect("read copy"));
    let target = fx.root.join("restored");
    let err = restore_zdr_bytes(&archive, &fx.key, &target, &DrLayout::appliance_default())
        .expect_err("broken chain");
    assert!(matches!(err, DrError::LedgerVerification { .. }), "{err:?}");
    assert!(!target.exists());
}

/// Fails every rename out of the staging directory: the install step of the swap.
struct FailInstall;

impl RestoreSwapFs for FailInstall {
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        let staging = from
            .file_name()
            .is_some_and(|name| name.to_string_lossy().ends_with(RESTORE_STAGING_SUFFIX));
        if staging {
            return Err(std::io::Error::other("injected install failure"));
        }
        fs::rename(from, to)
    }
}

#[test]
fn a_failed_install_rename_puts_the_previous_state_back() {
    let fx = fixture();
    let layout = DrLayout::appliance_default();
    let busy = fx.root.join("busy");
    write(&busy.join("old.txt"), b"previous");

    let err = restore_zdr_bytes_with(
        &fs::read(&fx.archive).expect("archive"),
        &fx.key,
        &busy,
        &layout,
        &FailInstall,
    )
    .expect_err("install fails");
    assert!(matches!(err, DrError::Os(OsError::Io { .. })), "{err:?}");
    assert!(err.to_string().contains("previous state put back"), "{err}");
    assert_eq!(
        fs::read(busy.join("old.txt")).expect("original state is back"),
        b"previous"
    );
    assert!(!busy.join("zetik-edge.db").exists());
    assert!(!fx.root.join("busy.pre-restore").exists());
    assert!(!fx.root.join(".busy.restore-staging").exists());

    // A retry with the real filesystem then succeeds.
    restore_zdr(&fx.archive, &fx.key, &busy, &layout).expect("retry");
    assert!(busy.join("zetik-edge.db").is_file());
}

#[test]
fn a_failed_install_rename_recreates_an_empty_target() {
    let fx = fixture();
    let empty = fx.root.join("empty");
    fs::create_dir(&empty).expect("empty");
    restore_zdr_bytes_with(
        &fs::read(&fx.archive).expect("archive"),
        &fx.key,
        &empty,
        &DrLayout::appliance_default(),
        &FailInstall,
    )
    .expect_err("install fails");
    assert!(empty.is_dir());
    assert_eq!(fs::read_dir(&empty).expect("list").count(), 0);
    assert!(!fx.root.join(".empty.restore-staging").exists());
}

#[test]
fn restore_refuses_unsafe_targets() {
    let fx = fixture();
    let layout = DrLayout::appliance_default();
    let file = fx.root.join("plain-file");
    fs::write(&file, b"x").expect("file");
    let err = restore_zdr(&fx.archive, &fx.key, &file, &layout).expect_err("file target");
    assert!(matches!(err, DrError::Refused { .. }), "{err:?}");

    fs::create_dir(fx.root.join(".restored.restore-staging")).expect("stale staging");
    let err = restore_zdr(&fx.archive, &fx.key, &fx.root.join("restored"), &layout)
        .expect_err("stale staging");
    assert!(matches!(err, DrError::Refused { .. }), "{err:?}");

    #[cfg(unix)]
    {
        let elsewhere = fx.root.join("elsewhere");
        fs::create_dir(&elsewhere).expect("elsewhere");
        let link = fx.root.join("linked");
        std::os::unix::fs::symlink(&elsewhere, &link).expect("symlink");
        let err = restore_zdr(&fx.archive, &fx.key, &link, &layout).expect_err("symlink target");
        assert!(
            matches!(err, DrError::Os(OsError::SymlinkRefused { .. })),
            "{err:?}"
        );
        assert_eq!(fs::read_dir(&elsewhere).expect("list").count(), 0);
    }
}
