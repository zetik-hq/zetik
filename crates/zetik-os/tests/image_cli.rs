//! The `zetik-image` packager binary: `ova`, `verify-ova`, and `zos`.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-13

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use zetik_crypto::{CompositeSigningKey, CompositeVerifyingKey, SuiteId};
use zetik_os::{OsArch, OsEdition, ZosLimits, ZosVerifier, verify_ova};

const SECTOR: usize = 512;
const CAPACITY_SECTORS: u64 = 8192;
const SEED: [u8; 64] = [0x5A; 64];

fn zetik_image(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_zetik-image"))
        .args(args)
        .output()
        .expect("run zetik-image")
}

fn path(p: &Path) -> &str {
    p.to_str().expect("utf-8 path")
}

/// A streamOptimized VMDK as `qemu-img convert -O vmdk -o subformat=streamOptimized` lays it out.
fn write_vmdk(at: &Path) {
    let mut out = vec![0_u8; SECTOR * 4];
    out[0..4].copy_from_slice(b"KDMV");
    out[4..8].copy_from_slice(&3_u32.to_le_bytes());
    out[8..12].copy_from_slice(&0x0003_0001_u32.to_le_bytes());
    out[12..20].copy_from_slice(&CAPACITY_SECTORS.to_le_bytes());
    out[20..28].copy_from_slice(&128_u64.to_le_bytes());
    out[28..36].copy_from_slice(&1_u64.to_le_bytes());
    out[36..44].copy_from_slice(&1_u64.to_le_bytes());
    out[73..77].copy_from_slice(b"\n \r\n");
    out[77..79].copy_from_slice(&1_u16.to_le_bytes());
    let descriptor = "# Disk DescriptorFile\nversion=1\ncreateType=\"streamOptimized\"\n";
    out[SECTOR..SECTOR + descriptor.len()].copy_from_slice(descriptor.as_bytes());
    out.extend(std::iter::repeat_n(0x42, 1500));
    fs::write(at, out).expect("vmdk");
}

#[test]
fn ova_writes_an_archive_that_verify_ova_accepts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let vmdk = dir.path().join("disk.vmdk");
    let ova = dir.path().join("zetik-os.ova");
    write_vmdk(&vmdk);

    let output = zetik_image(&[
        "ova",
        "--version",
        "2027.1.0",
        "--arch",
        "aarch64",
        "--cpus",
        "2",
        "--memory-mib",
        "1024",
        "--vmdk",
        path(&vmdk),
        "--out",
        path(&ova),
    ]);
    assert!(output.status.success(), "{output:?}");

    let report = verify_ova(&ova).expect("valid ova");
    assert_eq!(
        report.entries,
        [
            "zetik-os-2027.1.0-aarch64.ovf",
            "zetik-os-2027.1.0-aarch64.mf",
            "zetik-os-2027.1.0-aarch64.vmdk",
        ]
    );
    assert_eq!(report.disk_capacity_bytes, CAPACITY_SECTORS * 512);

    let checked = zetik_image(&["verify-ova", path(&ova)]);
    assert!(checked.status.success(), "{checked:?}");
    let stdout = String::from_utf8_lossy(&checked.stdout);
    assert!(
        stdout.contains("zetik-os-2027.1.0-aarch64.vmdk"),
        "{stdout}"
    );
}

#[test]
fn ova_refuses_too_little_memory_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let vmdk = dir.path().join("disk.vmdk");
    let ova = dir.path().join("zetik-os.ova");
    write_vmdk(&vmdk);

    let output = zetik_image(&[
        "ova",
        "--version",
        "2027.1.0",
        "--arch",
        "x86_64",
        "--memory-mib",
        "256",
        "--vmdk",
        path(&vmdk),
        "--out",
        path(&ova),
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(!ova.exists());
}

#[test]
fn verify_ova_fails_on_a_tampered_archive() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ova = dir.path().join("broken.ova");
    fs::write(&ova, vec![0x41; 4096]).expect("write");
    let output = zetik_image(&["verify-ova", path(&ova)]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
}

#[test]
fn zos_seals_a_bundle_the_appliance_verifier_accepts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let inbox = dir.path().join("inbox");
    fs::create_dir(&inbox).expect("inbox");
    let rootfs = dir.path().join("root.raw");
    let verity = dir.path().join("root.verity");
    let uki = dir.path().join("zetik.efi");
    let seed = dir.path().join("cold-root.seed");
    let public = dir.path().join("cold-root.pub");
    fs::write(&rootfs, [0x11; 5_000]).expect("rootfs");
    fs::write(&verity, [0x22; 700]).expect("verity");
    fs::write(&uki, [0x33; 900]).expect("uki");
    fs::write(&seed, SEED).expect("seed");
    let roothash = "ab".repeat(32);
    let out = inbox.join("zetik-os-2027.1.0-x86_64.zos");

    let output = zetik_image(&[
        "zos",
        "--version",
        "2027.1.0",
        "--arch",
        "x86_64",
        "--min-schema",
        "4",
        "--roothash",
        &roothash,
        "--rootfs",
        path(&rootfs),
        "--verity",
        path(&verity),
        "--uki",
        path(&uki),
        "--seed-file",
        path(&seed),
        "--public-key-out",
        path(&public),
        "--out",
        path(&out),
    ]);
    assert!(output.status.success(), "{output:?}");

    let expected = CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &SEED)
        .expect("key")
        .verifying_key();
    let written = CompositeVerifyingKey::from_bytes(fs::read(&public).expect("public key"))
        .expect("parse public key");
    assert_eq!(written.to_bytes(), expected.to_bytes());

    let limits = ZosLimits {
        rootfs_bytes: 64 * 1024,
        verity_bytes: 64 * 1024,
        uki_bytes: 64 * 1024,
    };
    let verified = ZosVerifier::new(written, OsArch::X86_64, limits)
        .verify(&inbox, Path::new("zetik-os-2027.1.0-x86_64.zos"))
        .expect("bundle verifies");
    let manifest = verified.manifest();
    assert_eq!(manifest.version, "2027.1.0");
    assert_eq!(manifest.min_schema_version, 4);
    assert_eq!(manifest.verity_roothash, vec![0xAB; 32]);
}

#[test]
fn zos_refuses_a_short_seed_file_and_writes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let payload = dir.path().join("payload");
    let seed = dir.path().join("short.seed");
    fs::write(&payload, [0x11; 64]).expect("payload");
    fs::write(&seed, [0x5A; 32]).expect("seed");
    let out = dir.path().join("out.zos");
    let roothash = "ab".repeat(32);

    let output = zetik_image(&[
        "zos",
        "--version",
        "2027.1.0",
        "--arch",
        "x86_64",
        "--min-schema",
        "1",
        "--roothash",
        &roothash,
        "--rootfs",
        path(&payload),
        "--verity",
        path(&payload),
        "--uki",
        path(&payload),
        "--seed-file",
        path(&seed),
        "--out",
        path(&out),
    ]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("seed"));
    assert!(!out.exists());
}

#[test]
fn unknown_commands_print_usage() {
    let output = zetik_image(&["frobnicate"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("usage: zetik-image"));
}

/// Runs only where `qemu-img` is installed: the header checks must accept real
/// `qemu-img` output, not only the hand-built fixture.
#[test]
fn ova_accepts_a_vmdk_produced_by_qemu_img() {
    let Ok(probe) = Command::new("qemu-img").arg("--version").output() else {
        return;
    };
    if !probe.status.success() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let raw = dir.path().join("disk.raw");
    let vmdk = dir.path().join("disk.vmdk");
    let ova = dir.path().join("zetik-os.ova");
    let mut disk = vec![0_u8; 4 * 1024 * 1024];
    disk[..4096].fill(0xEE);
    fs::write(&raw, disk).expect("raw");
    let converted = Command::new("qemu-img")
        .args([
            "convert",
            "-f",
            "raw",
            "-O",
            "vmdk",
            "-o",
            "subformat=streamOptimized",
        ])
        .arg(&raw)
        .arg(&vmdk)
        .output()
        .expect("qemu-img convert");
    assert!(converted.status.success(), "{converted:?}");

    let output = zetik_image(&[
        "ova",
        "--version",
        "2027.1.0",
        "--arch",
        "x86_64",
        "--vmdk",
        path(&vmdk),
        "--out",
        path(&ova),
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        verify_ova(&ova).expect("valid ova").disk_capacity_bytes,
        4 * 1024 * 1024
    );
}

#[test]
fn zos_records_enterprise_edition_and_verify_zos_enforces_edition() {
    let dir = tempfile::tempdir().expect("tempdir");
    let inbox = dir.path().join("inbox");
    fs::create_dir(&inbox).expect("inbox");
    let rootfs = dir.path().join("root.raw");
    let verity = dir.path().join("root.verity");
    let uki = dir.path().join("zetik.efi");
    let seed = dir.path().join("cold-root.seed");
    let public = dir.path().join("cold-root.pub");
    fs::write(&rootfs, [0x11; 5_000]).expect("rootfs");
    fs::write(&verity, [0x22; 700]).expect("verity");
    fs::write(&uki, [0x33; 900]).expect("uki");
    fs::write(&seed, SEED).expect("seed");
    let roothash = "ab".repeat(32);
    let out = inbox.join("zetik-os-enterprise-1.0.0-x86_64.zos");

    let output = zetik_image(&[
        "zos",
        "--version",
        "1.0.0",
        "--arch",
        "x86_64",
        "--edition",
        "enterprise",
        "--min-schema",
        "22",
        "--roothash",
        &roothash,
        "--rootfs",
        path(&rootfs),
        "--verity",
        path(&verity),
        "--uki",
        path(&uki),
        "--seed-file",
        path(&seed),
        "--public-key-out",
        path(&public),
        "--out",
        path(&out),
    ]);
    assert!(output.status.success(), "{output:?}");

    let written = CompositeVerifyingKey::from_bytes(fs::read(&public).expect("public key"))
        .expect("parse public key");
    let limits = ZosLimits {
        rootfs_bytes: 64 * 1024,
        verity_bytes: 64 * 1024,
        uki_bytes: 64 * 1024,
    };
    let verified = ZosVerifier::new(written, OsArch::X86_64, limits)
        .with_edition(OsEdition::Enterprise)
        .verify(&inbox, Path::new("zetik-os-enterprise-1.0.0-x86_64.zos"))
        .expect("enterprise bundle verifies");
    assert_eq!(verified.manifest().edition, OsEdition::Enterprise);

    let ok = zetik_image(&[
        "verify-zos",
        "--trust-root",
        path(&public),
        "--arch",
        "x86_64",
        "--edition",
        "enterprise",
        "--zos",
        path(&out),
    ]);
    assert!(ok.status.success(), "{ok:?}");
    let stdout = String::from_utf8_lossy(&ok.stdout);
    assert!(stdout.contains("edition=enterprise"), "{stdout}");

    let wrong_edition = zetik_image(&[
        "verify-zos",
        "--trust-root",
        path(&public),
        "--arch",
        "x86_64",
        "--edition",
        "community",
        "--zos",
        path(&out),
    ]);
    assert_eq!(wrong_edition.status.code(), Some(1), "{wrong_edition:?}");
}

fn write_ci_zos(scratch: &Path, out: &Path) {
    let rootfs = scratch.join("rootfs.img");
    let verity = scratch.join("verity.img");
    let uki = scratch.join("uki.efi");
    let ci_seed = scratch.join("ci.seed");
    fs::write(&rootfs, vec![0x11; 4096]).expect("rootfs");
    fs::write(&verity, vec![0x22; 1024]).expect("verity");
    fs::write(&uki, vec![0x33; 2048]).expect("uki");
    fs::write(&ci_seed, [0x11_u8; 64]).expect("ci seed");
    let zos_out = zetik_image(&[
        "zos",
        "--version",
        "1.0.0",
        "--arch",
        "x86_64",
        "--edition",
        "community",
        "--min-schema",
        "1",
        "--roothash",
        &"ab".repeat(32),
        "--rootfs",
        path(&rootfs),
        "--verity",
        path(&verity),
        "--uki",
        path(&uki),
        "--seed-file",
        path(&ci_seed),
        "--out",
        path(out),
    ]);
    assert!(zos_out.status.success(), "{zos_out:?}");
}

#[test]
fn seal_release_and_verify_release_cli_round_trip_and_reject_tamper() {
    let dir = tempfile::tempdir().expect("tempdir");
    let release_dir = dir.path().join("release");
    fs::create_dir(&release_dir).expect("mkdir");

    let cold_seed = dir.path().join("cold.seed");
    fs::write(&cold_seed, SEED).expect("cold seed");
    let zos_path = release_dir.join("zetik-os-community-1.0.0-x86_64.zos");
    write_ci_zos(dir.path(), &zos_path);

    fs::write(
        release_dir.join("zetik-edge-1.0.0-x86_64-unknown-linux-musl.tar.zst"),
        vec![0x44; 2048],
    )
    .expect("edge bin");
    fs::write(
        release_dir.join("zetik.cdx.json"),
        br#"{"bomFormat":"CycloneDX","specVersion":"1.6","version":1,"components":[]}"#,
    )
    .expect("sbom");

    let manifest_out = dir.path().join("release-manifest.json");
    let sealed = zetik_image(&[
        "seal-release",
        "--release-dir",
        path(&release_dir),
        "--seed-file",
        path(&cold_seed),
        "--version",
        "1.0.0",
        "--date",
        "2026-12-16",
        "--key-id",
        "zetik-cold-root-2026-v1",
        "--manifest-out",
        path(&manifest_out),
    ]);
    assert!(sealed.status.success(), "{sealed:?}");
    let sealed_stdout = String::from_utf8_lossy(&sealed.stdout);
    assert!(
        sealed_stdout.contains("sealed release 1.0.0:"),
        "{sealed_stdout}"
    );
    assert!(sealed_stdout.contains("zos=1 sboms=1"), "{sealed_stdout}");

    let trust_root = release_dir.join("zetik-cold-root-2026-v1.pub");
    let verified = zetik_image(&[
        "verify-release",
        "--release-dir",
        path(&release_dir),
        "--trust-root",
        path(&trust_root),
        "--manifest",
        path(&manifest_out),
    ]);
    assert!(verified.status.success(), "{verified:?}");
    let verified_stdout = String::from_utf8_lossy(&verified.stdout);
    assert!(
        verified_stdout.contains("manifest_artifacts=2"),
        "{verified_stdout}"
    );

    // Flip 1 bit in the edge binary and confirm verify-release exits 1.
    let bin_path = release_dir.join("zetik-edge-1.0.0-x86_64-unknown-linux-musl.tar.zst");
    let mut bytes = fs::read(&bin_path).expect("read bin");
    bytes[0] ^= 0x01;
    fs::write(&bin_path, bytes).expect("write tampered bin");

    let failed = zetik_image(&[
        "verify-release",
        "--release-dir",
        path(&release_dir),
        "--trust-root",
        path(&trust_root),
        "--manifest",
        path(&manifest_out),
    ]);
    assert_eq!(failed.status.code(), Some(1), "{failed:?}");
}
