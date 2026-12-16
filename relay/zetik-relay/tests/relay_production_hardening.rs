//! Integration tests for `zetik-relay` `ZETIK_ENV=production` fail-closed startup guards.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests assert relay fail-closed rejections with expect"
)]

use std::process::Command;

fn run_relay_bin(args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zetik-relay"));
    cmd.env_clear();
    cmd.env("ZETIK_ENV", "production");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.args(args);
    cmd.output().expect("spawn zetik-relay binary")
}

#[test]
fn relay_binary_fails_closed_in_production_for_self_signed_dev_and_weak_tokens() {
    // 1. --self-signed-dev is forbidden in production.
    let out = run_relay_bin(&["--self-signed-dev"], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--self-signed-dev"));

    // 2. Weak node tunnel token is forbidden in production.
    let out = run_relay_bin(&["--node-token", "node-1=short"], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("node-1"));

    // 3. Invalid ZETIK_ENV value fails closed.
    let out = run_relay_bin(&["--self-signed-dev"], &[("ZETIK_ENV", "producton")]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ZETIK_ENV"));
}
