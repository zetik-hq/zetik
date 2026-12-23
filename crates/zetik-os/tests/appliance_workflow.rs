//! The `appliance-images.yml` workflow and the scripts it drives.
//!
//! The workflow builds and boots real images, which needs Docker, mkosi, and
//! QEMU, so it stays out of `scripts/verify.sh` (ADR-0002). These checks read
//! it as text and pin what each run must cover.

// Rust guideline compliant 2026-12-13

use std::fs;
use std::path::{Path, PathBuf};

use zetik_os::{ASSESSMENT_WINDOW, MIN_APPLIANCE_MEMORY_MIB};

fn repo_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(relative: &str) -> String {
    let path = repo_dir().join(relative);
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("reading {}: {err}", path.display()))
}

fn workflow() -> String {
    read(".github/workflows/appliance-images.yml")
}

#[test]
fn the_workflow_never_runs_on_pull_request_target() {
    let text = workflow();
    assert!(
        !text.contains("pull_request_target"),
        "pull_request_target is disallowed in .github/workflows/"
    );
    assert!(text.contains("pull_request:"));
    assert!(text.contains("workflow_dispatch:"));
}

#[test]
fn the_throwaway_cold_root_bundle_passes_manifest_validation() {
    // The verifier rejects a verity root hash outside 32..=64 bytes, so the
    // dummy bundle that exports the trust root must carry a full-size one.
    let text = workflow();
    let value = text
        .split("--roothash ")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .expect("workflow passes --roothash");
    assert!(
        value.len().is_multiple_of(2) && value.chars().all(|c| c.is_ascii_hexdigit()),
        "--roothash `{value}` is not even-length hex"
    );
    let bytes = value.len() / 2;
    assert!(
        (32..=64).contains(&bytes),
        "--roothash is {bytes} bytes; the manifest needs 32 to 64"
    );
}

fn has_enterprise_overlay() -> bool {
    repo_dir().join("os/mkosi/editions/enterprise").exists()
}

#[test]
fn both_architectures_and_editions_build_on_native_runners() {
    let text = workflow();
    let (runner, editions, edges) = if has_enterprise_overlay() {
        (
            "runs-on: [self-hosted, linux, x64, zetik]",
            "edition: [community, enterprise]",
            &[
                "-p zetik-edge --bin zetik-edge ",
                "-p zetik-edge-enterprise --bin zetik-edge-enterprise\n",
            ][..],
        )
    } else {
        (
            "runs-on: ubuntu-latest",
            "edition: [community]",
            &["-p zetik-edge --bin zetik-edge "][..],
        )
    };
    for needle in [
        editions,
        "'[\"x86_64\",\"aarch64\"]'",
        "TARGET: ${{ matrix.arch }}-unknown-linux-musl",
        "ovmf",
        "qemu-efi-aarch64",
        "--edition \"${EDITION}\"",
        "zetik-os-${EDITION}-${IMAGE_VERSION}-${ARCH}",
    ]
    .iter()
    .chain(edges)
    {
        assert!(text.contains(needle), "workflow lacks `{needle}`");
    }
    assert_eq!(text.matches("runs-on:").count(), 2);
    assert_eq!(text.matches(runner).count(), 2, "every job uses `{runner}`");
}

#[test]
fn each_run_builds_packages_validates_and_boots_in_order() {
    let text = workflow();
    let steps = [
        "os/scripts/build-in-container.sh",
        "os/scripts/package.sh",
        "os/scripts/check-artifacts.sh",
        "--test os_update --test boot_assessment --test boot_counting",
        "os/scripts/qemu-smoke.sh",
    ];
    let mut last = 0;
    for step in steps {
        let at = text
            .find(step)
            .unwrap_or_else(|| panic!("workflow never runs `{step}`"));
        assert!(at > last, "`{step}` runs out of order");
        last = at;
    }
}

#[test]
fn the_packaging_suite_runs_with_its_tools_required() {
    let text = workflow();
    let gate = text
        .find("ZETIK_REQUIRE_IMAGE_TOOLS: \"1\"")
        .expect("workflow never requires the image tools");
    let suite = text
        .find("--test package_script")
        .expect("workflow never runs the package_script suite");
    let install = text.find("qemu-utils zstd").expect("tool install");
    assert!(
        install < gate && gate < suite,
        "tools installed, then required, then run"
    );
}

#[test]
fn every_driven_script_exists_and_is_executable() {
    use std::os::unix::fs::PermissionsExt;

    for script in [
        "os/scripts/build-in-container.sh",
        "os/scripts/check-artifacts.sh",
        "os/scripts/qemu-smoke.sh",
        "os/scripts/local-smoke.sh",
    ] {
        let path = repo_dir().join(script);
        let mode = fs::metadata(&path)
            .unwrap_or_else(|err| panic!("{script}: {err}"))
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111, "{script} is not executable");
        assert!(
            read("scripts/check-os-recipes.sh").contains(script),
            "{script} is not linted by scripts/check-os-recipes.sh"
        );
    }
}

#[test]
fn the_artifact_check_caps_the_disk_under_two_gib_and_covers_every_format() {
    let text = read("os/scripts/check-artifacts.sh");
    assert!(text.contains("readonly MAX_DISK_BYTES=2147483648"));
    for needle in [
        "sha256sum --check --strict SHA256SUMS",
        "zstd -q -t",
        "\"format\": \"qcow2\"",
        "\"format\": \"vhdx\"",
        "\"dirty-flag\": true",
        "qemu-img check -f vhdx",
        "verify-ova",
        "for ext in ova qcow2 vhdx img.zst zos",
    ] {
        assert!(text.contains(needle), "check-artifacts.sh lacks `{needle}`");
    }
}

#[test]
fn the_boot_smoke_uses_uefi_at_the_minimum_memory_and_checks_var_and_healthz() {
    let text = read("os/scripts/qemu-smoke.sh");
    assert!(text.contains(&format!("readonly MEMORY_MB={MIN_APPLIANCE_MEMORY_MIB}")));
    for needle in [
        "OVMF_CODE_4M.fd",
        "AAVMF_CODE.fd",
        "if=pflash",
        // fw_cfg caps file names at 55 characters: the probe unit rides SMBIOS.
        "io.systemd.credential.binary:systemd.extra-unit.",
        // UEFI needs no iPXE option ROM, which aarch64 runners lack.
        "virtio-net-pci,netdev=net0,romfile=",
        "systemd-repart",
        "findmnt -n -o SOURCE /var",
        "GET /healthz",
        "zetik-ci: healthz=HTTP/1\\.[01] 200",
    ] {
        assert!(text.contains(needle), "qemu-smoke.sh lacks `{needle}`");
    }
}

#[test]
fn the_local_smoke_builds_the_same_binaries_and_boots_through_the_ci_scripts() {
    let local = read("os/scripts/local-smoke.sh");
    let ci = workflow();
    let base_bins = "-p zetik-os --bin zetik-os --bin zetik-tui --bin zetik-dr --bin zetik-image";
    assert!(
        ci.contains(base_bins),
        "the CI job no longer builds `{base_bins}`"
    );
    assert!(
        local.contains(base_bins),
        "local-smoke.sh must build `{base_bins}` as CI does"
    );
    if has_enterprise_overlay() {
        assert!(
            ci.contains("zetik-edge-enterprise"),
            "the CI job no longer builds `zetik-edge-enterprise`"
        );
        assert!(
            local.contains("zetik-edge-enterprise"),
            "local-smoke.sh must build `zetik-edge-enterprise` as CI does"
        );
    }
    assert!(
        local.contains("-p \"${edge_pkg}\" --bin \"${edge_bin}\""),
        "local-smoke.sh must parameterize the edition edge binary"
    );
    assert!(
        read("os/scripts/package.sh").contains("disk_size=\"1900M\"")
            && local.contains("\"${disk}\" 1900M"),
        "local-smoke.sh must grow the disk to package.sh's virtual size"
    );
    let mut last = 0;
    for step in [
        "os/scripts/build-in-container.sh",
        "phase \"qcow2 (1900 MiB)\" to_qcow2",
        "os/scripts/qemu-smoke.sh",
    ] {
        let at = local
            .find(step)
            .unwrap_or_else(|| panic!("local-smoke.sh never runs `{step}`"));
        assert!(at > last, "`{step}` runs out of order in local-smoke.sh");
        last = at;
    }
}

#[test]
fn the_ab_gate_name_matches_the_assessment_window() {
    let seconds = ASSESSMENT_WINDOW.as_secs();
    assert!(
        workflow().contains(&format!("blessed on slot B within {seconds} s")),
        "the A/B gate step must name the {seconds} s assessment window"
    );
}

#[test]
fn the_build_container_runs_a_pinned_mkosi_from_upstream() {
    // os/mkosi/mkosi.conf uses SplitArtifacts=roothash, which mkosi accepts
    // from v26; Debian trixie ships v25, so the distribution package alone
    // fails the build before it starts.
    let script = read("os/scripts/build-in-container.sh");
    let commit = script
        .lines()
        .find_map(|l| l.strip_prefix("readonly MKOSI_COMMIT="))
        .expect("build-in-container.sh pins MKOSI_COMMIT");
    assert!(
        commit.len() == 40 && commit.chars().all(|c| c.is_ascii_hexdigit()),
        "MKOSI_COMMIT `{commit}` is not a full commit id"
    );
    for needle in [
        "https://github.com/systemd/mkosi \"${MKOSI_COMMIT}\"",
        "ln -sf \"/opt/mkosi/bin/${tool}\" \"/usr/local/bin/${tool}\"",
        "--env MKOSI_COMMIT=\"${MKOSI_COMMIT}\"",
    ] {
        assert!(
            script.contains(needle),
            "build-in-container.sh lacks `{needle}`"
        );
    }
}

#[test]
fn rootless_mkosi_gets_user_namespaces_before_the_build() {
    // Ubuntu's AppArmor restriction leaves the mkosi sandbox without
    // capabilities in its user namespace, so prctl fails with EPERM.
    let text = workflow();
    let lift = text
        .find("kernel.apparmor_restrict_unprivileged_userns=0")
        .expect("workflow never lifts the AppArmor user namespace restriction");
    let build = text
        .find("os/scripts/build-in-container.sh")
        .expect("workflow never builds the image");
    assert!(
        lift < build,
        "the restriction must be lifted before the build"
    );
}

#[test]
fn the_workflow_uploads_vhdx_alongside_other_appliance_images() {
    let text = workflow();
    for needle in [
        "${{ env.DIST_DIR }}/*.ova",
        "${{ env.DIST_DIR }}/*.qcow2",
        "${{ env.DIST_DIR }}/*.vhdx",
        "${{ env.DIST_DIR }}/*.img.zst",
        "${{ env.DIST_DIR }}/*.zos",
    ] {
        assert!(text.contains(needle), "workflow lacks `{needle}`");
    }
}
