//! `os/scripts/package.sh` end to end on a stand-in mkosi output directory.
//!
//! Runs only where `bash`, `qemu-img`, `zstd`, and `sha256sum` are installed;
//! needs neither root nor KVM. `scripts/verify.sh` runners may lack
//! `qemu-img`, so the appliance-images workflow, which installs it, runs this
//! suite with `ZETIK_REQUIRE_IMAGE_TOOLS=1` to turn a skip into a failure.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-13

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_os::{OsArch, OsEdition, ZosLimits, ZosVerifier, verify_ova};

const SEED: [u8; 64] = [0x5A; 64];
const DISK_BYTES: u64 = 16 * 1024 * 1024;

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../os/scripts/package.sh")
}

fn check_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../os/scripts/check-artifacts.sh")
}

/// Whether the packaging tools are installed. With `ZETIK_REQUIRE_IMAGE_TOOLS`
/// set (the appliance-images workflow), a missing tool fails the test instead.
fn tools_present() -> bool {
    let present = [
        ("bash", "--version"),
        ("qemu-img", "--version"),
        ("zstd", "--version"),
        ("sha256sum", "--version"),
    ]
    .iter()
    .all(|(tool, flag)| {
        Command::new(tool)
            .arg(flag)
            .output()
            .is_ok_and(|o| o.status.success())
    });
    assert!(
        present || std::env::var_os("ZETIK_REQUIRE_IMAGE_TOOLS").is_none(),
        "ZETIK_REQUIRE_IMAGE_TOOLS is set but bash, qemu-img, zstd, or sha256sum is missing"
    );
    present
}

/// The files `os/scripts/build.sh` leaves in its mkosi output directory.
fn fake_mkosi_output(dir: &Path) {
    let mut disk = vec![0_u8; 4 * 1024 * 1024];
    disk[..4096].fill(0xEE);
    fs::write(dir.join("zetik-os.raw"), disk).expect("raw");
    fs::write(dir.join("zetik-os.root.raw"), [0x11; 5_000]).expect("rootfs");
    fs::write(dir.join("zetik-os.root-verity.raw"), [0x22; 700]).expect("verity");
    fs::write(dir.join("zetik-os.efi"), [0x33; 900]).expect("uki");
    fs::write(
        dir.join("zetik-os.roothash"),
        format!("{}\n", "cd".repeat(32)),
    )
    .expect("roothash");
}

fn package(image: &Path, seed: &Path, out: &Path, disk_size: &str) -> std::process::Output {
    package_edition(image, seed, out, disk_size, None)
}

fn package_edition(
    image: &Path,
    seed: &Path,
    out: &Path,
    disk_size: &str,
    edition: Option<&str>,
) -> std::process::Output {
    let mut cmd = Command::new("bash");
    cmd.arg(script()).args([
        "--arch",
        "x86_64",
        "--version",
        "2027.2.0",
        "--min-schema",
        "5",
    ]);
    if let Some(edition) = edition {
        cmd.args(["--edition", edition]);
    }
    cmd.arg("--image-dir")
        .arg(image)
        .arg("--seed-file")
        .arg(seed)
        .arg("--out")
        .arg(out)
        .args(["--disk-size", disk_size])
        .env("ZETIK_IMAGE", env!("CARGO_BIN_EXE_zetik-image"))
        .output()
        .expect("run package.sh")
}

#[test]
fn package_script_writes_ova_qcow2_img_zst_and_zos() {
    if !tools_present() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let image = dir.path().join("image");
    let out = dir.path().join("dist");
    fs::create_dir(&image).expect("image dir");
    fake_mkosi_output(&image);
    let seed = dir.path().join("cold-root.seed");
    fs::write(&seed, SEED).expect("seed");

    let output = package(&image, &seed, &out, "16M");
    assert!(output.status.success(), "{output:?}");

    let base = "zetik-os-community-2027.2.0-x86_64";
    let report = verify_ova(&out.join(format!("{base}.ova"))).expect("valid ova");
    assert_eq!(report.disk_capacity_bytes, DISK_BYTES);

    let qcow2 = fs::read(out.join(format!("{base}.qcow2"))).expect("qcow2");
    assert_eq!(&qcow2[..4], b"QFI\xfb");
    let vhdx_path = out.join(format!("{base}.vhdx"));
    let vhdx = fs::read(&vhdx_path).expect("vhdx");
    assert_eq!(&vhdx[..8], b"vhdxfile");
    let vhdx_info = Command::new("qemu-img")
        .args(["info", "--output=json"])
        .arg(&vhdx_path)
        .output()
        .expect("qemu-img info vhdx");
    assert!(vhdx_info.status.success(), "{vhdx_info:?}");
    let vhdx_info_json = String::from_utf8(vhdx_info.stdout).expect("utf8 vhdx info");
    assert!(vhdx_info_json.contains("\"format\": \"vhdx\""));
    assert!(vhdx_info_json.contains(&format!("\"virtual-size\": {DISK_BYTES},")));
    let vhdx_check = Command::new("qemu-img")
        .args(["check", "-f", "vhdx"])
        .arg(&vhdx_path)
        .output()
        .expect("qemu-img check vhdx");
    assert!(vhdx_check.status.success(), "{vhdx_check:?}");
    let zst = fs::read(out.join(format!("{base}.img.zst"))).expect("img.zst");
    assert_eq!(&zst[..4], [0x28, 0xB5, 0x2F, 0xFD]);

    let root = CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &SEED)
        .expect("key")
        .verifying_key();
    let limits = ZosLimits {
        rootfs_bytes: 64 * 1024,
        verity_bytes: 64 * 1024,
        uki_bytes: 64 * 1024,
    };
    let verified = ZosVerifier::new(root, OsArch::X86_64, limits)
        .verify(&out, Path::new(&format!("{base}.zos")))
        .expect("bundle verifies");
    assert_eq!(verified.manifest().edition, OsEdition::Community);
    assert_eq!(verified.manifest().verity_roothash, vec![0xCD; 32]);
    assert_eq!(verified.manifest().min_schema_version, 5);

    let sums = fs::read_to_string(out.join("SHA256SUMS")).expect("sums");
    let names: Vec<&str> = sums
        .lines()
        .map(|l| l.split_whitespace().last().expect("name"))
        .collect();
    assert_eq!(
        names,
        [
            format!("{base}.ova"),
            format!("{base}.qcow2"),
            format!("{base}.vhdx"),
            format!("{base}.img.zst"),
            format!("{base}.zos"),
        ]
    );
    // The signing seed stays where it was; nothing derived from it but the
    // public key lands next to the artifacts.
    assert!(!out.join("cold-root.seed").exists());
}

#[test]
fn package_script_never_shrinks_the_disk_below_the_image() {
    if !tools_present() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let image = dir.path().join("image");
    let out = dir.path().join("dist");
    fs::create_dir(&image).expect("image dir");
    fake_mkosi_output(&image);
    let seed = dir.path().join("cold-root.seed");
    fs::write(&seed, SEED).expect("seed");

    let output = package(&image, &seed, &out, "1M");
    assert!(!output.status.success(), "{output:?}");
    assert!(!out.join("zetik-os-community-2027.2.0-x86_64.ova").exists());
}

#[test]
fn package_and_check_scripts_support_enterprise_edition_and_reject_mismatches() {
    if !tools_present() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let image = dir.path().join("image");
    let out = dir.path().join("dist");
    fs::create_dir(&image).expect("image dir");
    fake_mkosi_output(&image);
    let seed = dir.path().join("cold-root.seed");
    fs::write(&seed, SEED).expect("seed");

    let output = package_edition(&image, &seed, &out, "16M", Some("enterprise"));
    assert!(output.status.success(), "{output:?}");

    let base = "zetik-os-enterprise-2027.2.0-x86_64";
    let report = verify_ova(&out.join(format!("{base}.ova"))).expect("valid enterprise ova");
    assert_eq!(
        report.entries,
        [
            format!("{base}.ovf"),
            format!("{base}.mf"),
            format!("{base}.vmdk"),
        ]
    );

    let root = CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &SEED)
        .expect("key")
        .verifying_key();
    let limits = ZosLimits {
        rootfs_bytes: 64 * 1024,
        verity_bytes: 64 * 1024,
        uki_bytes: 64 * 1024,
    };
    let verified = ZosVerifier::new(root, OsArch::X86_64, limits)
        .with_edition(OsEdition::Enterprise)
        .verify(&out, Path::new(&format!("{base}.zos")))
        .expect("enterprise bundle verifies");
    assert_eq!(verified.manifest().edition, OsEdition::Enterprise);

    let ok = Command::new("bash")
        .arg(check_script())
        .args(["--dir"])
        .arg(&out)
        .args(["--base", base, "--edition", "enterprise"])
        .env("ZETIK_IMAGE", env!("CARGO_BIN_EXE_zetik-image"))
        .output()
        .expect("run check-artifacts.sh enterprise");
    assert!(ok.status.success(), "{ok:?}");

    let mismatch = Command::new("bash")
        .arg(check_script())
        .args(["--dir"])
        .arg(&out)
        .args(["--base", base, "--edition", "community"])
        .env("ZETIK_IMAGE", env!("CARGO_BIN_EXE_zetik-image"))
        .output()
        .expect("run check-artifacts.sh mismatch");
    assert!(!mismatch.status.success(), "{mismatch:?}");

    // A corrupt .vhdx fails check-artifacts.sh even if SHA256SUMS is updated.
    let vhdx_path = out.join(format!("{base}.vhdx"));
    let mut vhdx_bytes = fs::read(&vhdx_path).expect("read vhdx");
    vhdx_bytes[..4].copy_from_slice(&[0x00, 0x00, 0x00, 0x00]);
    fs::write(&vhdx_path, vhdx_bytes).expect("write corrupt vhdx");
    let recomputed = Command::new("bash")
        .args([
            "-c",
            "cd \"$1\" && sha256sum \"$2.ova\" \"$2.qcow2\" \"$2.vhdx\" \"$2.img.zst\" \"$2.zos\" >SHA256SUMS",
            "--",
        ])
        .arg(&out)
        .arg(base)
        .output()
        .expect("recompute SHA256SUMS");
    assert!(recomputed.status.success(), "{recomputed:?}");
    let corrupt = Command::new("bash")
        .arg(check_script())
        .args(["--dir"])
        .arg(&out)
        .args(["--base", base, "--edition", "enterprise"])
        .env("ZETIK_IMAGE", env!("CARGO_BIN_EXE_zetik-image"))
        .output()
        .expect("run check-artifacts.sh corrupt vhdx");
    assert!(!corrupt.status.success(), "{corrupt:?}");
}

#[test]
fn package_script_refuses_missing_mkosi_artifacts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let image = dir.path().join("image");
    fs::create_dir(&image).expect("image dir");
    let seed = dir.path().join("cold-root.seed");
    fs::write(&seed, SEED).expect("seed");

    let output = package(&image, &seed, &dir.path().join("dist"), "16M");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
}
