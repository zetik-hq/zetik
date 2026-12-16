//! The `os/` image recipes: `mkosi` configuration, `systemd-repart` layout,
//! first-boot `/var` provisioning, and the appliance systemd units.
//!
//! These checks read the declarative files as text, so they run without
//! `mkosi`, root, or KVM. Booting the built image is covered by the
//! containerized QEMU workflow, not here.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-13

use std::fs;
use std::path::{Path, PathBuf};

use zetik_os::{ASSESSMENT_WINDOW, MIN_APPLIANCE_MEMORY_MIB};

/// Largest disk the appliance image may need, ESP and both slots included.
const DISK_BUDGET_BYTES: u64 = 2_000_000_000;

fn os_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../os")
}

fn mkosi_dir() -> PathBuf {
    os_dir().join("mkosi")
}

fn unit_dir() -> PathBuf {
    mkosi_dir().join("mkosi.extra/usr/lib/systemd/system")
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|err| panic!("reading {}: {err}", path.display()))
}

/// One `key=value` line of an INI-style systemd or `mkosi` file.
#[derive(Debug, Clone)]
struct Entry {
    section: String,
    key: String,
    value: String,
}

/// Parsed INI-style file: sections, keys, and repeated values in order.
#[derive(Debug)]
struct Ini {
    name: String,
    entries: Vec<Entry>,
}

impl Ini {
    fn load(path: &Path) -> Self {
        let mut section = String::new();
        let mut entries: Vec<Entry> = Vec::new();
        for raw in read(path).lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            // mkosi list continuation: an indented line extends the last value.
            if raw.starts_with(char::is_whitespace) {
                let last = entries
                    .last_mut()
                    .unwrap_or_else(|| panic!("{}: stray continuation", path.display()));
                last.value.push(' ');
                last.value.push_str(line);
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                name.clone_into(&mut section);
                continue;
            }
            let (key, value) = line
                .split_once('=')
                .unwrap_or_else(|| panic!("{}: not a key=value line: {line}", path.display()));
            entries.push(Entry {
                section: section.clone(),
                key: key.trim().to_owned(),
                value: value.trim().to_owned(),
            });
        }
        Self {
            name: path.display().to_string(),
            entries,
        }
    }

    fn unit(name: &str) -> Self {
        Self::load(&unit_dir().join(name))
    }

    /// Every value of `key` in `section`, space-separated lists split apart.
    fn values(&self, section: &str, key: &str) -> Vec<String> {
        self.entries
            .iter()
            .filter(|e| e.section == section && e.key == key)
            .flat_map(|e| e.value.split_whitespace().map(str::to_owned))
            .collect()
    }

    /// The single raw value of `key` in `section`.
    fn get(&self, section: &str, key: &str) -> String {
        let found: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| e.section == section && e.key == key)
            .collect();
        assert_eq!(found.len(), 1, "{}: [{section}] {key}= once", self.name);
        found[0].value.clone()
    }

    fn try_get(&self, section: &str, key: &str) -> Option<String> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.section == section && e.key == key)
            .map(|e| e.value.clone())
    }

    fn has(&self, section: &str, key: &str, value: &str) -> bool {
        self.values(section, key).iter().any(|v| v == value)
    }
}

/// Parses a `systemd-repart` size such as `512M` or `1G` (base 1024).
fn repart_size(value: &str) -> u64 {
    let (digits, unit) = value.split_at(value.trim_end_matches(char::is_alphabetic).len());
    let n: u64 = digits.parse().expect("size digits");
    let shift = match unit {
        "" => 0,
        "K" => 10,
        "M" => 20,
        "G" => 30,
        other => panic!("unsupported size suffix {other}"),
    };
    n << shift
}

fn conf_files(dir: &Path) -> Vec<Ini> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("listing {}: {err}", dir.display()))
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "conf"))
        .collect();
    paths.sort();
    paths.iter().map(|p| Ini::load(p)).collect()
}

fn seconds(value: &str) -> u64 {
    value
        .strip_suffix('s')
        .unwrap_or(value)
        .parse()
        .expect("whole seconds")
}

#[test]
fn boot_prepare_runs_before_the_edge_daemon() {
    let prepare = Ini::unit("zetik-boot-prepare.service");
    assert_eq!(prepare.get("Service", "Type"), "oneshot");
    assert!(
        prepare
            .get("Service", "ExecStart")
            .contains(" boot-prepare")
    );
    assert!(prepare.has("Unit", "Before", "zetik-edge.service"));
    assert!(prepare.has("Unit", "After", "var.mount"));

    let edge = Ini::unit("zetik-edge.service");
    assert!(edge.has("Unit", "After", "zetik-boot-prepare.service"));
    assert!(edge.has("Unit", "Requires", "zetik-boot-prepare.service"));
    assert!(
        edge.get("Service", "ExecStart")
            .starts_with("/usr/bin/zetik-edge ")
    );
    assert_eq!(edge.get("Service", "Restart"), "on-failure");
}

#[test]
fn enterprise_edition_dropin_overrides_edge_service_cleanly() {
    let dropin_path = mkosi_dir().join(
        "editions/enterprise/usr/lib/systemd/system/zetik-edge.service.d/10-edition-enterprise.conf",
    );
    if !dropin_path.exists() {
        // Standalone Community export (ADR-0019) excludes os/mkosi/editions/enterprise/.
        return;
    }
    let dropin = Ini::load(&dropin_path);
    let execs: Vec<&str> = dropin
        .entries
        .iter()
        .filter(|e| e.section == "Service" && e.key == "ExecStart")
        .map(|e| e.value.as_str())
        .collect();
    assert_eq!(execs.len(), 2, "must reset ExecStart= before replacing it");
    assert!(execs[0].is_empty(), "first ExecStart must be empty reset");
    assert!(
        execs[1].starts_with("/usr/bin/zetik-edge-enterprise serve "),
        "{}",
        execs[1]
    );
    for required_arg in [
        "--db /var/lib/zetik/zetik-edge.db",
        "--root /var/lib/zetik",
        "--license-dir /var/lib/zetik/license",
        "--license-cold-root-file /usr/lib/zetik/trust-root.pub",
        "--zfix-cold-root-file /usr/lib/zetik/trust-root.pub",
    ] {
        assert!(
            execs[1].contains(required_arg),
            "enterprise ExecStart misses `{required_arg}`: {}",
            execs[1]
        );
    }
    // Must sort before the console proxy drop-in so both compose cleanly.
    assert!("10-edition-enterprise.conf" < zetik_os::PROXY_DROPIN_NAME);
}

#[test]
fn boot_assessment_gates_boot_complete_and_reboots_on_failure() {
    let assess = Ini::unit("zetik-boot-assess.service");
    assert_eq!(assess.get("Service", "Type"), "oneshot");
    assert!(assess.get("Service", "ExecStart").contains(" boot-assess"));
    assert!(assess.has("Unit", "After", "zetik-edge.service"));
    assert!(assess.has("Unit", "Before", "boot-complete.target"));
    assert!(assess.has("Install", "RequiredBy", "boot-complete.target"));
    // A failed assessment reboots without blessing: systemd-bless-boot then
    // leaves the tries counter down and systemd-boot falls back.
    assert!(assess.has("Unit", "OnFailure", "reboot.target"));
    assert_eq!(
        assess.get("Unit", "OnFailureJobMode"),
        "replace-irreversibly"
    );
    // The in-process window is the deadline; the unit timeout is a backstop
    // that never cuts the window short.
    let timeout = seconds(&assess.get("Service", "TimeoutStartSec"));
    assert!(timeout > ASSESSMENT_WINDOW.as_secs());
    assert!(timeout <= 2 * ASSESSMENT_WINDOW.as_secs());
}

#[test]
fn console_owns_tty1_with_no_shell_or_login_fallback() {
    let tui = Ini::unit("zetik-tui.service");
    assert_eq!(tui.get("Service", "TTYPath"), "/dev/tty1");
    assert_eq!(tui.get("Service", "StandardInput"), "tty");
    assert_eq!(tui.get("Service", "Restart"), "always");
    assert!(tui.has("Unit", "Conflicts", "getty@tty1.service"));
    let exec = tui.get("Service", "ExecStart");
    assert!(exec.starts_with("/usr/bin/zetik-tui "), "{exec}");
    for shell in ["sh", "bash", "login", "agetty"] {
        assert!(
            !exec
                .split_whitespace()
                .any(|w| w.ends_with(&format!("/{shell}"))),
            "{exec}"
        );
    }

    let postinst = read(&mkosi_dir().join("mkosi.postinst.chroot"));
    for unit in [
        "getty@.service",
        "serial-getty@.service",
        "autovt@.service",
        "console-getty.service",
        "debug-shell.service",
        "rescue.service",
        "emergency.service",
    ] {
        assert!(
            postinst
                .lines()
                .any(|l| l.contains("systemctl mask") && l.contains(unit)),
            "{unit} is not masked"
        );
    }
    let conf = Ini::load(&mkosi_dir().join("mkosi.conf"));
    assert_eq!(conf.get("Content", "RootShell"), "/usr/sbin/nologin");
    assert_eq!(conf.get("Content", "Autologin"), "no");
    // systemd-firstboot refuses a root shell the image does not contain, and
    // Debian ships /usr/sbin/nologin in `login`, which is not essential.
    assert!(
        conf.has("Content", "Packages", "login"),
        "mkosi.conf does not install the package that ships /usr/sbin/nologin"
    );
}

#[test]
fn the_kernel_modules_initrd_carries_the_boot_storage_modules() {
    // mkosi v26 puts only listed modules in the kernel-modules initrd; without
    // `default` the initrd cannot find or verify the erofs root partition.
    let conf = Ini::load(&mkosi_dir().join("mkosi.conf"));
    assert_eq!(conf.get("Content", "KernelInitrdModules"), "default");
}

#[test]
fn mkosi_builds_the_uki_instead_of_looking_for_a_prebuilt_one() {
    // Since mkosi v26 `UnifiedKernelImages=yes` means `signed`: it expects a
    // prebuilt signed UKI under /usr/lib/modules, which Debian kernels lack.
    let conf = Ini::load(&mkosi_dir().join("mkosi.conf"));
    assert_eq!(conf.get("Content", "UnifiedKernelImages"), "unsigned");
}

#[test]
fn the_esp_uses_the_disks_512_byte_sectors_so_uefi_can_read_it() {
    // Left unset, systemd-repart formats the ESP with 4096-byte FAT sectors on
    // a 512-byte-sector disk; OVMF and AAVMF then find no boot loader.
    let conf = Ini::load(&mkosi_dir().join("mkosi.conf"));
    assert_eq!(conf.get("Output", "SectorSize"), "512");
}

#[test]
fn mkosi_runs_the_build_containers_programs_without_a_tools_tree() {
    // The default Debian tools tree pulls packages its release dropped, and
    // build-in-container.sh already installs what mkosi runs.
    let conf = Ini::load(&mkosi_dir().join("mkosi.conf"));
    assert_eq!(conf.get("Build", "ToolsTree"), "no");
}

#[test]
fn dr_export_timer_writes_a_zdr_archive_daily() {
    let timer = Ini::unit("zetik-dr-backup.timer");
    assert_eq!(timer.get("Timer", "OnCalendar"), "daily");
    assert_eq!(timer.get("Timer", "Persistent"), "true");
    assert_eq!(timer.get("Timer", "Unit"), "zetik-dr-backup.service");
    assert!(timer.has("Install", "WantedBy", "timers.target"));

    let backup = Ini::unit("zetik-dr-backup.service");
    assert_eq!(backup.get("Service", "Type"), "oneshot");
    assert!(
        backup
            .get("Service", "ExecStart")
            .starts_with("/usr/bin/zetik-dr backup --to ")
    );
    // No DR Recovery Keypair yet means nothing to seal the archive with.
    assert!(backup.has(
        "Unit",
        "ConditionPathExists",
        "/var/lib/zetik/dr/recovery.ek"
    ));
}

#[test]
fn wired_interfaces_default_to_dhcp_below_the_consoles_dropins() {
    // Without a .network file systemd-networkd leaves the NIC unmanaged, the
    // appliance gets no address, and wait-online stalls zetik-edge for 120 s.
    let name = "80-zetik-dhcp.network";
    let dhcp = Ini::load(
        &mkosi_dir()
            .join("mkosi.extra/usr/lib/systemd/network")
            .join(name),
    );
    assert_eq!(dhcp.get("Match", "Type"), "ether");
    assert_eq!(dhcp.get("Network", "DHCP"), "yes");
    // networkd uses the first matching file by name: the console's drop-in
    // must sort before the default.
    let console = zetik_os::network_dropin_name("enp0s2").expect("drop-in name");
    assert!(console.as_str() < name, "{console} must sort before {name}");

    let wait =
        Ini::load(&unit_dir().join("systemd-networkd-wait-online.service.d/10-zetik-any.conf"));
    assert!(
        wait.values("Service", "ExecStart")
            .iter()
            .any(|v| v == "--any"),
        "wait-online must accept any one configured interface"
    );
}

#[test]
fn every_appliance_unit_is_enabled_by_the_preset() {
    let preset =
        read(&mkosi_dir().join("mkosi.extra/usr/lib/systemd/system-preset/10-zetik.preset"));
    for unit in [
        "zetik-var-setup.service",
        "zetik-boot-prepare.service",
        "zetik-edge.service",
        "zetik-boot-assess.service",
        "zetik-tui.service",
        "zetik-dr-backup.timer",
        "systemd-bless-boot.service",
    ] {
        assert!(
            preset.lines().any(|l| l.trim() == format!("enable {unit}")),
            "{unit} is not enabled"
        );
        assert!(unit_dir().join(unit).exists() || unit.starts_with("systemd-"));
    }
}

#[test]
fn recipes_target_x86_64_uefi_and_aarch64_ebbr() {
    let mut arches: Vec<String> = conf_files(&mkosi_dir().join("mkosi.conf.d"))
        .iter()
        .filter_map(|c| c.try_get("Match", "Architecture"))
        .collect();
    arches.sort();
    assert_eq!(arches, ["arm64", "x86-64"]);

    let conf = Ini::load(&mkosi_dir().join("mkosi.conf"));
    assert_eq!(conf.get("Output", "Format"), "disk");
    assert_eq!(conf.get("Content", "Bootable"), "yes");
    assert_eq!(conf.get("Content", "Bootloader"), "systemd-boot");
    let split = conf.get("Output", "SplitArtifacts");
    for artifact in ["uki", "partitions", "roothash"] {
        assert!(split.split(',').any(|a| a == artifact), "{split}");
    }
}

#[test]
fn disk_layout_has_esp_a_verity_slot_a_and_an_empty_slot_b_under_two_gb() {
    let parts = conf_files(&mkosi_dir().join("mkosi.repart"));
    let of_type = |t: &str| -> Vec<&Ini> {
        parts
            .iter()
            .filter(|p| p.get("Partition", "Type") == t)
            .collect()
    };

    let esp = of_type("esp");
    assert_eq!(esp.len(), 1);
    assert_eq!(esp[0].get("Partition", "Format"), "vfat");

    let roots = of_type("root");
    let hashes = of_type("root-verity");
    assert_eq!(roots.len(), 2, "slot A and slot B");
    assert_eq!(hashes.len(), 2, "one verity hash partition per slot");

    let (slot_a, slot_b): (Vec<&Ini>, Vec<&Ini>) = roots
        .iter()
        .partition(|p| p.get("Partition", "Label") != "_empty");
    assert_eq!(slot_a.len(), 1);
    assert_eq!(slot_b.len(), 1);
    let a = slot_a[0];
    assert_eq!(a.get("Partition", "Verity"), "data");
    assert_eq!(a.get("Partition", "Format"), "erofs");
    assert_eq!(a.get("Partition", "CopyFiles"), "/");
    assert!(a.has("Partition", "ExcludeFilesTarget", "/var/"));
    let key = a.get("Partition", "VerityMatchKey");
    let a_hash: Vec<&&Ini> = hashes
        .iter()
        .filter(|h| h.try_get("Partition", "VerityMatchKey").as_deref() == Some(key.as_str()))
        .collect();
    assert_eq!(a_hash.len(), 1);
    assert_eq!(a_hash[0].get("Partition", "Verity"), "hash");

    let b = slot_b[0];
    assert_eq!(b.try_get("Partition", "CopyFiles"), None);
    assert_eq!(b.try_get("Partition", "Verity"), None);
    assert!(
        hashes
            .iter()
            .any(|h| h.get("Partition", "Label") == "_empty"
                && h.try_get("Partition", "Verity").is_none())
    );

    // Slot B must hold any image slot A can, so both slots are fixed and equal.
    for (filled, empty) in [
        (a, b),
        (
            a_hash[0],
            *hashes
                .iter()
                .find(|h| h.get("Partition", "Label") == "_empty")
                .expect("empty hash"),
        ),
    ] {
        for key in ["SizeMinBytes", "SizeMaxBytes"] {
            assert_eq!(filled.get("Partition", key), empty.get("Partition", key));
        }
    }

    let total: u64 = parts
        .iter()
        .map(|p| repart_size(&p.get("Partition", "SizeMaxBytes")))
        .sum();
    assert!(total < DISK_BUDGET_BYTES, "{total} bytes");
    assert!(
        parts
            .iter()
            .all(|p| p.try_get("Partition", "Type").as_deref() != Some("var")),
        "/var is created on first boot, not in the image"
    );
}

#[test]
fn first_boot_var_is_tpm2_luks_when_a_tpm_is_present_else_plain() {
    let repart = mkosi_dir().join("mkosi.extra/usr/lib/zetik/repart.d");
    let tpm2 = conf_files(&repart.join("tpm2"));
    let plain = conf_files(&repart.join("plain"));
    assert_eq!(tpm2.len(), 1);
    assert_eq!(plain.len(), 1);
    assert_eq!(tpm2[0].get("Partition", "Encrypt"), "tpm2");
    assert_eq!(tpm2[0].get("Partition", "Label"), "zetik-var-luks");
    assert_eq!(plain[0].try_get("Partition", "Encrypt"), None);
    assert_eq!(plain[0].get("Partition", "Label"), "zetik-var");
    for def in [&tpm2[0], &plain[0]] {
        // Not Type=var: gpt-auto must leave the mount to var.mount.
        assert_eq!(def.get("Partition", "Type"), "linux-generic");
        assert_eq!(def.get("Partition", "Format"), "ext4");
    }

    let setup = Ini::unit("zetik-var-setup.service");
    assert_eq!(setup.get("Unit", "DefaultDependencies"), "no");
    assert!(setup.has("Unit", "Before", "var.mount"));
    // systemd-tpm2-generator pulls tpm2.target in when the firmware reports a
    // TPM2, so ordering after it keeps a slow TPM driver from making the first
    // boot pick a plain volume. Pulling it in unconditionally would wait 90 s
    // for a /dev/tpmrm0 that never comes on a machine without a TPM, and the
    // /dev/zetik/var device job would time out meanwhile.
    assert!(setup.has("Unit", "After", "tpm2.target"));
    assert!(!setup.has("Unit", "Wants", "tpm2.target"));
    assert_eq!(setup.get("Service", "RemainAfterExit"), "yes");
    let script = read(&mkosi_dir().join("mkosi.extra/usr/lib/zetik/var-setup.sh"));
    assert!(script.contains("/dev/tpmrm0"));
    assert!(script.contains("systemd-repart"));
    assert!(script.contains("systemd-cryptsetup attach"));

    let var = Ini::unit("var.mount");
    assert_eq!(var.get("Mount", "Where"), "/var");
    assert_eq!(var.get("Mount", "What"), "/dev/zetik/var");
    assert!(var.has("Unit", "Requires", "zetik-var-setup.service"));
}

#[test]
fn readme_documents_the_targets_and_the_assessment_window() {
    let readme = read(&os_dir().join("README.md"));
    for needle in [
        "< 2 GB",
        &format!("{MIN_APPLIANCE_MEMORY_MIB} MB"),
        "EBBR",
        "POST",
        "ADR-0002",
        "rootless",
    ] {
        assert!(readme.contains(needle), "README misses {needle:?}");
    }
}
