//! Integration tests for the `zetik-printer-sim` standalone CLI binary.

use std::process::Command;

#[test]
fn cli_binary_prints_help_and_exits_zero() {
    let exe = env!("CARGO_BIN_EXE_zetik-printer-sim");
    let output = Command::new(exe)
        .arg("--help")
        .output()
        .expect("run zetik-printer-sim --help");

    assert!(output.status.success(), "expected exit code 0");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("zetik-printer-sim"));
    assert!(stdout.contains("--tcp-addr"));
    assert!(stdout.contains("--snmp-addr"));
    assert!(stdout.contains("--http-addr"));
    assert!(stdout.contains("--fault-kind"));
    assert!(stdout.contains("--fault-at"));
}

#[test]
fn cli_binary_rejects_fault_at_without_fault_kind() {
    let exe = env!("CARGO_BIN_EXE_zetik-printer-sim");
    let output = Command::new(exe)
        .args(["--fault-at", "250"])
        .output()
        .expect("run zetik-printer-sim with invalid args");

    assert!(!output.status.success(), "expected non-zero exit code");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--fault-at requires --fault-kind"));
}
