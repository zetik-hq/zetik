//! The `zetik-os` binary: `update`, `slot-status`, `boot-prepare`, `boot-assess`.

// Rust guideline compliant 2026-12-12

#![expect(
    clippy::expect_used,
    reason = "integration test helpers assert via expect"
)]

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use rusqlite::Connection;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_os::{
    ApplianceHost, BootEntry, EDGE_DATABASE_FILE, FileApplianceHost, FileHostConfig, OsArch,
    OsUpdateManifest, SlotId, ZosPayloads, seal_zos,
};

const VERSION: &str = "2027.1.0";

fn zetik_os(machine: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_zetik-os"))
        .arg("--machine")
        .arg(machine)
        .args(args)
        .output()
        .expect("run zetik-os")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn update_then_status_prepare_and_assess_before_the_reboot() {
    let Some(arch) = OsArch::current() else {
        return;
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let machine = dir.path().join("machine");
    let host = FileApplianceHost::create(&machine, FileHostConfig::default()).expect("host");
    host.write_boot_entry(&BootEntry::new(SlotId::A, "2026.12.0").expect("entry"))
        .expect("entry a");
    Connection::open(host.state_root().join(EDGE_DATABASE_FILE))
        .expect("db")
        .execute_batch(
            "CREATE TABLE schema_migrations (
                 version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at_ms INTEGER NOT NULL);
             INSERT INTO schema_migrations VALUES (5, 'test', 0);",
        )
        .expect("schema");

    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0x5A; 64])
        .expect("cold root");
    let payloads = ZosPayloads {
        rootfs: &[0x11; 4_000],
        verity: &[0x22; 500],
        uki: &[0x33; 1_000],
    };
    let manifest = OsUpdateManifest::for_payloads(VERSION, arch, vec![0xAB; 32], 3, &payloads)
        .expect("manifest");
    let inbox = dir.path().join("inbox");
    fs::create_dir(&inbox).expect("inbox");
    fs::write(
        inbox.join("update.zos"),
        seal_zos(&manifest, &payloads, &key).expect("seal"),
    )
    .expect("bundle");
    let trust_root = dir.path().join("cold-root.pub");
    fs::write(&trust_root, key.verifying_key().to_bytes()).expect("trust root");

    let staged = zetik_os(
        &machine,
        &[
            "update",
            "--trust-root",
            trust_root.to_str().expect("utf-8"),
            "--inbox",
            inbox.to_str().expect("utf-8"),
            "update.zos",
        ],
    );
    assert!(staged.status.success(), "{staged:?}");
    assert!(stdout(&staged).contains("staged 2027.1.0 into slot B"));

    let status = zetik_os(&machine, &["slot-status"]);
    assert!(status.status.success(), "{status:?}");
    let report = stdout(&status);
    assert!(report.contains("active: A"), "{report}");
    assert!(
        report.contains("slot A: 2026.12.0 (blessed) [running]"),
        "{report}"
    );
    assert!(
        report.contains("slot B: 2027.1.0 (on trial, 1 tries left)"),
        "{report}"
    );
    assert!(report.contains("pending: 2027.1.0 on slot B"), "{report}");

    let prepared = zetik_os(&machine, &["boot-prepare"]);
    assert!(prepared.status.success(), "{prepared:?}");
    assert_eq!(stdout(&prepared).trim(), "nothing to prepare");

    let assessed = zetik_os(&machine, &["boot-assess"]);
    assert!(
        !assessed.status.success(),
        "no edge token yet: {assessed:?}"
    );
    fs::write(host.state_root().join("edge-admin.token"), "token").expect("token");
    let assessed = zetik_os(&machine, &["boot-assess"]);
    assert!(assessed.status.success(), "{assessed:?}");
    assert!(stdout(&assessed).contains("waiting for the reboot"));
    assert!(
        host.boot_entries()
            .expect("entries")
            .iter()
            .any(|entry| entry.slot() == SlotId::B)
    );
}

#[test]
fn bad_arguments_print_usage_and_fail() {
    let dir = tempfile::tempdir().expect("tempdir");
    for args in [&["frobnicate"][..], &["update"][..], &[][..]] {
        let output = zetik_os(dir.path(), args);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("usage: zetik-os"));
    }
    let output = Command::new(env!("CARGO_BIN_EXE_zetik-os"))
        .arg("slot-status")
        .output()
        .expect("run zetik-os");
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn slot_status_and_assess_with_nothing_pending() {
    let dir = tempfile::tempdir().expect("tempdir");
    let machine = dir.path().join("machine");
    let assessed = zetik_os(&machine, &["boot-assess"]);
    assert!(assessed.status.success(), "{assessed:?}");
    assert_eq!(stdout(&assessed).trim(), "no update pending");
    let status = zetik_os(&machine, &["slot-status"]);
    assert!(status.status.success(), "{status:?}");
    assert_eq!(
        stdout(&status),
        "active: A\nslot A: no boot entry [running]\nslot B: no boot entry\npending: none\n"
    );
}
