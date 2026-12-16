//! A DR export run seals the state, exports it, and records the DR status.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-12

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use tempfile::{TempDir, tempdir};
use zetik_os::{
    DR_STATUS_REL_PATH, DrError, DrExportLocation, DrExportTarget, DrHealth, DrLayout, DrStatus,
    MAX_DR_STATUS_BYTES, MAX_DR_STATUS_ERROR_CHARS, OsError, dr_backup, dr_keygen, load_dr_status,
    open_zdr, read_recovery_key_file, read_zdr_file, save_dr_status,
};

/// 2026-12-12T10:00:00.000Z
const NOW_MS: i64 = 1_797_069_600_000;
/// One day later.
const LATER_MS: i64 = NOW_MS + 86_400_000;

struct Fixture {
    _dir: TempDir,
    state: PathBuf,
    exports: PathBuf,
    key_file: PathBuf,
}

fn fixture(with_key: bool) -> Fixture {
    let dir = tempdir().expect("tempdir");
    let state = dir.path().join("state");
    let exports = dir.path().join("exports");
    fs::create_dir_all(state.join("license")).expect("state");
    fs::create_dir_all(&exports).expect("exports");
    let conn = Connection::open(state.join("zetik-edge.db")).expect("db");
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         CREATE TABLE t (v TEXT NOT NULL);
         INSERT INTO t (v) VALUES ('alpha'), ('beta');",
    )
    .expect("seed");
    drop(conn);
    fs::write(state.join("license/license.zlic"), b"license-bytes").expect("license");
    let key_file = dir.path().join("offline.key");
    if with_key {
        dr_keygen(&state, &key_file).expect("keygen");
    }
    Fixture {
        _dir: dir,
        state,
        exports,
        key_file,
    }
}

fn status_file(state: &Path) -> PathBuf {
    state.join(DR_STATUS_REL_PATH)
}

#[test]
fn backup_exports_an_openable_archive_and_records_success() {
    let fx = fixture(true);
    let target = DrExportTarget::Directory(fx.exports.clone());
    let report = dr_backup(
        &fx.state,
        &DrLayout::appliance_default(),
        &target,
        NOW_MS,
        "1.4.0",
    )
    .expect("backup");

    assert_eq!(report.archive_name, "zetik-dr-20261212T100000Z.zdr");
    let written = fx.exports.join("zetik-dr-20261212T100000Z.zdr");
    assert_eq!(
        report.receipt.location,
        DrExportLocation::File(written.clone())
    );
    assert_eq!(report.header.source_version, "1.4.0");

    let key = read_recovery_key_file(&fx.key_file).expect("key");
    let contents = open_zdr(&read_zdr_file(&written).expect("read"), &key).expect("open");
    assert_eq!(
        contents
            .bundle
            .files
            .get("license/license.zlic")
            .map(Vec::as_slice),
        Some(&b"license-bytes"[..])
    );
    let restored_db = fx.exports.join("check.db");
    fs::write(&restored_db, &contents.bundle.database).expect("db copy");
    let rows: Vec<String> = Connection::open(&restored_db)
        .expect("open copy")
        .prepare("SELECT v FROM t ORDER BY v")
        .expect("prepare")
        .query_map([], |r| r.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows");
    assert_eq!(rows, ["alpha", "beta"]);

    let status = load_dr_status(&fx.state).expect("status");
    assert_eq!(status.health(), DrHealth::Healthy);
    assert_eq!(status.last_success_unix_ms, Some(NOW_MS));
    assert_eq!(status.last_attempt_unix_ms, Some(NOW_MS));
    assert_eq!(status.last_verified_export_unix_secs(), Some(1_797_069_600));
    assert_eq!(
        status.last_archive.as_deref(),
        Some("zetik-dr-20261212T100000Z.zdr")
    );
    assert_eq!(
        status.public_key_id.as_deref(),
        Some(report.header.recovery_key_id.as_str())
    );
    assert_eq!(status.last_error, None);
    let file_digest: String =
        zetik_crypto::compute_content_hash(fs::read(&written).expect("archive"))
            .as_bytes()
            .iter()
            .fold(String::new(), |mut out, b| {
                use std::fmt::Write as _;
                let _ = write!(out, "{b:02x}");
                out
            });
    assert_eq!(file_digest.len(), 128);
    assert_eq!(report.archive_sha512, file_digest);
    assert_eq!(
        status.last_archive_sha512.as_deref(),
        Some(file_digest.as_str())
    );
    // The status record is not carried in the next archive.
    assert!(!contents.bundle.files.contains_key(DR_STATUS_REL_PATH));
}

#[test]
fn backup_without_a_recovery_key_fails_and_records_failing() {
    let fx = fixture(false);
    let target = DrExportTarget::Directory(fx.exports.clone());
    let err = dr_backup(
        &fx.state,
        &DrLayout::appliance_default(),
        &target,
        NOW_MS,
        "1.4.0",
    )
    .expect_err("no key");
    assert!(matches!(err, DrError::Os(OsError::Io { .. })), "{err:?}");
    assert_eq!(fs::read_dir(&fx.exports).expect("ls").count(), 0);

    let status = load_dr_status(&fx.state).expect("status");
    assert!(
        matches!(status.health(), DrHealth::Failing { .. }),
        "{status:?}"
    );
    assert_eq!(status.last_success_unix_ms, None);
    assert_eq!(status.last_verified_export_unix_secs(), None);
}

#[test]
fn a_failure_after_a_success_is_degraded_and_keeps_the_last_success() {
    let fx = fixture(true);
    let target = DrExportTarget::Directory(fx.exports.clone());
    dr_backup(
        &fx.state,
        &DrLayout::appliance_default(),
        &target,
        NOW_MS,
        "1.4.0",
    )
    .expect("first backup");
    let gone = DrExportTarget::Directory(fx.exports.join("unmounted"));
    dr_backup(
        &fx.state,
        &DrLayout::appliance_default(),
        &gone,
        LATER_MS,
        "1.4.0",
    )
    .expect_err("missing share");

    let status = load_dr_status(&fx.state).expect("status");
    let DrHealth::Degraded { reason } = status.health() else {
        panic!("expected degraded: {status:?}");
    };
    assert!(reason.contains("unmounted"), "{reason}");
    assert_eq!(status.last_success_unix_ms, Some(NOW_MS));
    assert_eq!(status.last_attempt_unix_ms, Some(LATER_MS));
}

#[test]
fn status_defaults_to_not_configured_and_round_trips() {
    let fx = fixture(false);
    assert_eq!(
        load_dr_status(&fx.state).expect("empty").health(),
        DrHealth::NotConfigured
    );

    let mut status = DrStatus::default();
    status.record_failure(
        NOW_MS,
        "dir:/mnt/dr",
        &"x".repeat(MAX_DR_STATUS_ERROR_CHARS + 10),
    );
    assert_eq!(
        status.last_error.as_deref().map(str::len),
        Some(MAX_DR_STATUS_ERROR_CHARS)
    );
    save_dr_status(&fx.state, &status).expect("save");
    assert_eq!(load_dr_status(&fx.state).expect("load"), status);
}

#[test]
fn status_refuses_garbage_oversized_and_symlinked_records() {
    let fx = fixture(false);
    let path = status_file(&fx.state);
    fs::create_dir_all(path.parent().expect("parent")).expect("dir");

    fs::write(&path, b"\xff\x00not cbor").expect("garbage");
    let err = load_dr_status(&fx.state).expect_err("garbage");
    assert!(matches!(err, DrError::MalformedArchive { .. }), "{err:?}");

    let cap = usize::try_from(MAX_DR_STATUS_BYTES).expect("cap");
    fs::write(&path, vec![0_u8; cap + 1]).expect("oversized");
    let err = load_dr_status(&fx.state).expect_err("oversized");
    assert!(
        matches!(err, DrError::Os(OsError::InputTooLarge { .. })),
        "{err:?}"
    );

    fs::remove_file(&path).expect("rm");
    let victim = fx.exports.join("victim");
    fs::write(&victim, b"keep").expect("victim");
    std::os::unix::fs::symlink(&victim, &path).expect("symlink");
    let err = load_dr_status(&fx.state).expect_err("symlink");
    assert!(
        matches!(err, DrError::Os(OsError::SymlinkRefused { .. })),
        "{err:?}"
    );
    let err = save_dr_status(&fx.state, &DrStatus::default()).expect_err("symlink save");
    assert!(
        matches!(err, DrError::Os(OsError::SymlinkRefused { .. })),
        "{err:?}"
    );
    assert_eq!(fs::read(&victim).expect("victim"), b"keep");
}
