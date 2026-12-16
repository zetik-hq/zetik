//! `var-setup.sh`, the first-boot `/var` provisioning script, run against a
//! fake `/dev` and `/sys` tree with fake `systemd-repart`, `udevadm` and
//! `systemd-cryptsetup` programs that only record their argv. The fake
//! `udevadm info` answers a partition's GPT label from `udev-labels/`.

#![cfg(target_os = "linux")]
#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-13

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use tempfile::{TempDir, tempdir};

/// EFI variable in which systemd-boot reports the partition it booted from.
const LOADER_PART_UUID: &str =
    "sys/firmware/efi/efivars/LoaderDevicePartUUID-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f";
/// Partition UUID of the boot disk's ESP, as the firmware reports it.
const ESP_PARTUUID: &str = "6E3F0C52-1B7D-4F43-9A0B-2C5D8E1F7A90";

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../os/mkosi/mkosi.extra/usr/lib/zetik/var-setup.sh")
}

/// Directory of fake programs, written once before any test runs one, so no
/// test executes a file another thread still holds open for writing.
fn fake_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let bin = Path::new(env!("CARGO_TARGET_TMPDIR")).join("var-setup-fake-bin");
        fs::create_dir_all(&bin).expect("fake bin dir");
        let record =
            "{ printf '%s' \"${0##*/}\"; printf ' %s' \"$@\"; echo; } >> \"$ZETIK_FAKE_LOG\"\n";
        for name in ["systemd-repart", "udevadm", "systemd-cryptsetup"] {
            let path = bin.join(name);
            let body = if name == "udevadm" {
                // `udevadm info ... --value DEVICE` prints the label recorded
                // for DEVICE; other subcommands are only recorded.
                format!(
                    "#!/bin/sh\nif [ \"$1\" = info ]; then\n  for dev; do :; done\n  \
                     cat \"$ZETIK_VAR_SETUP_ROOT/udev-labels/${{dev##*/}}\" 2>/dev/null\n  \
                     exit 0\nfi\n{record}"
                )
            } else {
                format!("#!/bin/sh\n{record}")
            };
            fs::write(&path, body).expect("fake program");
            let mut perms = fs::metadata(&path).expect("metadata").permissions();
            std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
            fs::set_permissions(&path, perms).expect("chmod");
        }
        bin
    })
}

/// Fake host: boot disk `vda` whose first partition is the ESP.
struct Host {
    dir: TempDir,
}

impl Host {
    fn new() -> Self {
        let host = Self {
            dir: tempdir().expect("tempdir"),
        };
        fs::create_dir_all(host.root().join("dev")).expect("dev");
        let efivar = host.root().join(LOADER_PART_UUID);
        fs::create_dir_all(efivar.parent().expect("efivars")).expect("efivars dir");
        let mut value = vec![0x07, 0, 0, 0];
        for unit in ESP_PARTUUID.encode_utf16().chain([0]) {
            value.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&efivar, value).expect("efivar");
        host.partition_with_uuid(
            "vda",
            1,
            "EFI System Partition",
            &ESP_PARTUUID.to_lowercase(),
        );
        host
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    /// Adds partition `<disk><n>` labeled `label`.
    fn partition(&self, disk: &str, n: u32, label: &str) {
        let uuid = format!("00000000-0000-4000-8000-{n:06}{:06}", disk.len());
        self.partition_with_uuid(disk, n, label, &uuid);
    }

    fn partition_with_uuid(&self, disk: &str, n: u32, label: &str, partuuid: &str) {
        let name = format!("{disk}{n}");
        let part = self.root().join("sys/block").join(disk).join(&name);
        fs::create_dir_all(&part).expect("partition dir");
        fs::write(
            part.join("uevent"),
            format!("MAJOR=253\nMINOR={n}\nDEVNAME={name}\nDEVTYPE=partition\nPARTN={n}\n"),
        )
        .expect("uevent");
        fs::write(self.root().join("dev").join(&name), b"").expect("device node");
        let labels = self.root().join("udev-labels");
        fs::create_dir_all(&labels).expect("udev labels dir");
        fs::write(labels.join(&name), label).expect("udev label");
        let by_partuuid = self.root().join("dev/disk/by-partuuid");
        fs::create_dir_all(&by_partuuid).expect("by-partuuid dir");
        symlink(format!("../../{name}"), by_partuuid.join(partuuid)).expect("by-partuuid link");
    }

    fn with_tpm(self) -> Self {
        // A real character device, as `[ -c ]` requires.
        symlink("/dev/null", self.root().join("dev/tpmrm0")).expect("tpmrm0");
        self
    }

    fn run(&self) -> (Output, String) {
        let log = self.root().join("calls.log");
        fs::write(&log, b"").expect("log");
        let output = Command::new("bash")
            .arg(script())
            .env_clear()
            .env("ZETIK_VAR_SETUP_ROOT", self.root())
            .env("ZETIK_FAKE_LOG", &log)
            .env("PATH", format!("{}:/usr/bin:/bin", fake_bin().display()))
            .output()
            .expect("run var-setup.sh");
        (output, fs::read_to_string(&log).expect("read log"))
    }

    fn var_link(&self) -> Option<PathBuf> {
        fs::read_link(self.root().join("dev/zetik/var")).ok()
    }

    fn dev(&self, name: &str) -> PathBuf {
        self.root().join("dev").join(name)
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_plain_var_on_the_boot_disk_is_linked_for_var_mount() {
    let host = Host::new();
    host.partition("vda", 4, "zetik-var");

    let (output, calls) = host.run();

    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(host.var_link(), Some(host.dev("vda4")));
    assert!(!calls.contains("systemd-repart"), "{calls}");
}

#[test]
fn udev_owns_the_var_link_so_systemd_sees_the_device() {
    // A symlink udev does not know about never becomes dev-zetik-var.device,
    // so var.mount would time out waiting for it.
    let host = Host::new();
    host.partition("vda", 4, "zetik-var");

    let (output, calls) = host.run();

    assert!(output.status.success(), "{}", stderr(&output));
    let rule = fs::read_to_string(host.root().join("run/udev/rules.d/90-zetik-var.rules"))
        .expect("udev rule");
    assert_eq!(
        rule,
        "SUBSYSTEM==\"block\", KERNEL==\"vda4\", SYMLINK+=\"zetik/var\"\n"
    );
    assert!(calls.contains("udevadm control --reload"), "{calls}");
    assert!(
        calls.contains(&format!(
            "udevadm trigger --settle --action=change {}",
            host.dev("vda4").display()
        )),
        "{calls}"
    );
}

#[test]
fn the_boot_partition_report_is_piped_since_efivarfs_refuses_to_seek() {
    // `tail -c +5 FILE` seeks, which efivarfs answers with ESPIPE; the fake
    // tree's regular file cannot reproduce that, so check the source.
    let source = fs::read_to_string(script()).expect("read var-setup.sh");
    assert!(
        source.contains(r#"cat "${LOADER_PART_UUID}" | tail -c +5"#),
        "LoaderDevicePartUUID must reach tail through a pipe"
    );
    assert!(!source.contains(r#"tail -c +5 "${LOADER_PART_UUID}""#));
}

#[test]
fn a_var_label_on_another_disk_is_ignored() {
    let host = Host::new().with_tpm();
    host.partition("vda", 4, "zetik-var");
    host.partition("vdb", 1, "zetik-var-luks");

    let (output, calls) = host.run();

    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(host.var_link(), Some(host.dev("vda4")));
    assert!(!calls.contains("systemd-cryptsetup"), "{calls}");
}

#[test]
fn first_boot_provisions_the_boot_disk_when_only_another_disk_has_a_var_label() {
    let host = Host::new();
    host.partition("vdb", 1, "zetik-var");

    let (output, calls) = host.run();

    let repart = calls
        .lines()
        .find(|line| line.starts_with("systemd-repart "))
        .unwrap_or_else(|| panic!("systemd-repart not run: {calls}"));
    assert!(repart.contains("/repart.d/plain"), "{repart}");
    assert!(
        repart.ends_with(&format!(" {}", host.dev("vda").display())),
        "{repart}"
    );
    // The fake systemd-repart creates nothing, so no volume shows up.
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("no /var volume"),
        "{}",
        stderr(&output)
    );
    assert_eq!(host.var_link(), None);
}

#[test]
fn a_tpm2_luks_var_on_the_boot_disk_is_attached_and_linked() {
    let host = Host::new().with_tpm();
    host.partition("vda", 4, "zetik-var-luks");

    let (output, calls) = host.run();

    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        calls.contains(&format!(
            "systemd-cryptsetup attach zetik-var {} - tpm2-device=auto",
            host.dev("vda4").display()
        )),
        "{calls}"
    );
    assert_eq!(host.var_link(), Some(host.dev("mapper/zetik-var")));
}

#[test]
fn without_the_boot_partition_report_the_script_fails_closed() {
    let host = Host::new();
    host.partition("vda", 4, "zetik-var");
    fs::remove_file(host.root().join(LOADER_PART_UUID)).expect("remove efivar");

    let (output, calls) = host.run();

    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("boot partition"),
        "{}",
        stderr(&output)
    );
    assert!(calls.is_empty(), "{calls}");
    assert_eq!(host.var_link(), None);
}
