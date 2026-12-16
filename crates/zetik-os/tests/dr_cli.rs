//! The `zetik-dr` binary runs keygen, backup, status, and restore end to end.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-12

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use std::sync::Arc;

use rusqlite::Connection;
use tempfile::tempdir;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{EdgeStore, EdgeStoreConfig, ManualClock};

fn zetik_dr(state: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_zetik-dr"))
        .arg("--state-root")
        .arg(state)
        .args(args)
        .env_remove("ZETIK_DR_S3_SECRET_ACCESS_KEY")
        .output()
        .expect("spawn zetik-dr")
}

fn zetik_dr_with_s3_secret(state: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_zetik-dr"))
        .arg("--state-root")
        .arg(state)
        .args(args)
        .env("ZETIK_DR_S3_SECRET_ACCESS_KEY", "test-only-secret")
        .output()
        .expect("spawn zetik-dr")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn keygen_backup_status_and_restore_through_the_cli() {
    let dir = tempdir().expect("tempdir");
    let state = dir.path().join("state");
    let exports = dir.path().join("exports");
    fs::create_dir_all(&state).expect("state");
    fs::create_dir_all(&exports).expect("exports");
    let db = state.join("zetik-edge.db");
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[7_u8; 64]).expect("key");
    let clock = Arc::new(ManualClock::new(1_797_069_600_000));
    drop(EdgeStore::open(&EdgeStoreConfig::new(&db), key, clock).expect("store"));
    let conn = Connection::open(&db).expect("db");
    conn.execute_batch("CREATE TABLE t (v TEXT); INSERT INTO t VALUES ('kept');")
        .expect("seed");
    drop(conn);

    let status = zetik_dr(&state, &["status"]);
    assert!(status.status.success(), "{}", stderr(&status));
    assert!(
        stdout(&status).contains("health: not configured"),
        "{}",
        stdout(&status)
    );

    let key = dir.path().join("offline.key");
    let key_arg = key.to_str().expect("utf-8");
    let out = zetik_dr(&state, &["keygen", "--export", key_arg]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("recovery key id: dr-"),
        "{}",
        stdout(&out)
    );
    let out = zetik_dr(&state, &["verify-key", "--key", key_arg]);
    assert!(out.status.success(), "{}", stderr(&out));

    let out = zetik_dr(
        &state,
        &[
            "backup",
            "--to",
            exports.to_str().expect("utf-8"),
            "--source-version",
            "9.9.9",
        ],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    let archives: Vec<_> = fs::read_dir(&exports)
        .expect("ls")
        .map(|e| e.expect("entry").path())
        .collect();
    assert_eq!(archives.len(), 1);
    let archive = archives[0].to_str().expect("utf-8").to_owned();
    assert!(
        archives[0].extension().is_some_and(|ext| ext == "zdr"),
        "{archive}"
    );

    let status = zetik_dr(&state, &["status"]);
    assert!(
        stdout(&status).contains("health: healthy"),
        "{}",
        stdout(&status)
    );

    let target = dir.path().join("restored");
    let out = zetik_dr(
        &state,
        &[
            "restore",
            "--archive",
            &archive,
            "--key",
            key_arg,
            "--target",
            target.to_str().expect("utf-8"),
        ],
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("fresh node identity written"),
        "{}",
        stdout(&out)
    );
    let restored: String = Connection::open(target.join("zetik-edge.db"))
        .expect("open restored")
        .query_row("SELECT v FROM t", [], |r| r.get(0))
        .expect("row");
    assert_eq!(restored, "kept");
}

#[test]
fn the_cli_rejects_bad_arguments_and_a_missing_s3_secret() {
    let dir = tempdir().expect("tempdir");
    let state = dir.path();

    let out = zetik_dr(state, &[]);
    assert_eq!(out.status.code(), Some(2));
    let out = zetik_dr(state, &["status", "--bogus", "x"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("unknown option --bogus"),
        "{}",
        stderr(&out)
    );

    let out = zetik_dr(
        state,
        &[
            "backup",
            "--s3-endpoint",
            "http://127.0.0.1:9000",
            "--s3-bucket",
            "zetik-dr",
            "--s3-region",
            "eu-west-3",
            "--s3-access-key-id",
            "AKIDEXAMPLE",
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("ZETIK_DR_S3_SECRET_ACCESS_KEY"),
        "{}",
        stderr(&out)
    );

    let out = zetik_dr(
        state,
        &["backup", "--to", "/nonexistent", "--interval-secs", "5"],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("--interval-secs"), "{}", stderr(&out));
}

#[test]
fn an_s3_backup_over_plain_http_needs_the_insecure_flag() {
    let dir = tempdir().expect("tempdir");
    let s3 = [
        "backup",
        "--s3-endpoint",
        "http://127.0.0.1:9",
        "--s3-bucket",
        "zetik-dr",
        "--s3-region",
        "eu-west-3",
        "--s3-access-key-id",
        "AKIDEXAMPLE",
    ];

    let out = zetik_dr_with_s3_secret(dir.path(), &s3);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr(&out).contains("--s3-insecure-http"),
        "{}",
        stderr(&out)
    );

    let mut opted_in = s3.to_vec();
    opted_in.insert(1, "--s3-insecure-http");
    let out = zetik_dr_with_s3_secret(dir.path(), &opted_in);
    assert!(
        !stderr(&out).contains("--s3-insecure-http"),
        "{}",
        stderr(&out)
    );
    assert!(!stderr(&out).contains("unknown option"), "{}", stderr(&out));
}
