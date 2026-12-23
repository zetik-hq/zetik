//! `os/scripts/build.sh` against a stand-in `mkosi` that records its arguments.
//!
//! Needs `bash` and an unprivileged user (the script refuses root), not mkosi.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-12-13

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../os/scripts/build.sh")
}

/// Start of an `x86_64` ELF file: all that `build.sh` reads from a binary.
const X86_64_ELF_HEADER: &str = "\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x02\0\x3e\0";

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn running_as_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "0")
}

#[test]
fn a_relative_out_dir_reaches_mkosi_as_an_absolute_path() {
    if running_as_root() {
        return;
    }
    // mkosi resolves --output-directory against --directory (os/mkosi), so a
    // relative --out would land the image under os/mkosi instead of the caller's
    // working directory, where package.sh looks for it.
    let work = tempfile::tempdir().expect("tempdir");
    let stub_dir = work.path().join("stub");
    let bin_dir = work.path().join("bin");
    fs::create_dir_all(&stub_dir).expect("stub dir");
    fs::create_dir_all(&bin_dir).expect("bin dir");
    let args_file = work.path().join("mkosi.args");
    write_executable(
        &stub_dir.join("mkosi"),
        &format!(
            "#!/bin/bash\nprintf '%s\\n' \"$@\" > '{}'\n",
            args_file.display()
        ),
    );
    for bin in ["zetik-edge", "zetik-os", "zetik-tui", "zetik-dr"] {
        write_executable(&bin_dir.join(bin), X86_64_ELF_HEADER);
    }
    fs::write(work.path().join("trust-root.pub"), b"key").expect("trust root");

    let path = format!(
        "{}:{}",
        stub_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let status = Command::new("bash")
        .arg(script())
        .args(["--arch", "x86_64", "--bin-dir", "bin"])
        .args(["--trust-root", "trust-root.pub", "--out", "out/mkosi"])
        .current_dir(work.path())
        .env("PATH", path)
        .status()
        .expect("run build.sh");
    assert!(status.success(), "build.sh failed: {status}");

    let args = fs::read_to_string(&args_file).expect("mkosi args");
    let lines: Vec<&str> = args.lines().collect();
    let at = lines
        .iter()
        .position(|l| *l == "--output-directory")
        .expect("--output-directory passed");
    let out = lines.get(at + 1).expect("--output-directory value");
    let expected = work
        .path()
        .join("out/mkosi")
        .canonicalize()
        .expect("out dir exists");
    assert_eq!(Path::new(out), expected);
}

struct StubBuildEnv {
    work: tempfile::TempDir,
    path: String,
    staged_listing: PathBuf,
    edition_copy: PathBuf,
    mkosi_args: PathBuf,
}

impl StubBuildEnv {
    fn new() -> Self {
        let work = tempfile::tempdir().expect("tempdir");
        let stub_dir = work.path().join("stub");
        let bin_dir = work.path().join("bin");
        fs::create_dir_all(&stub_dir).expect("stub dir");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        let staged_listing = work.path().join("staged.txt");
        let edition_copy = work.path().join("edition.txt");
        let mkosi_args = work.path().join("mkosi.args");
        write_executable(
            &stub_dir.join("mkosi"),
            &format!(
                "#!/bin/bash\nset -euo pipefail\nprintf '%s\\n' \"$@\" > '{}'\nstage=\"\"\nwhile [ \"$#\" -gt 0 ]; do\n  if [ \"$1\" = \"--extra-tree\" ]; then stage=\"$2\"; shift 2; else shift; fi\ndone\n(cd \"$stage\" && find . -type f | sort) > '{}'\ncp \"$stage/usr/lib/zetik/edition\" '{}'\n",
                mkosi_args.display(),
                staged_listing.display(),
                edition_copy.display(),
            ),
        );
        for bin in [
            "zetik-edge",
            "zetik-edge-enterprise",
            "zetik-os",
            "zetik-tui",
            "zetik-dr",
        ] {
            write_executable(&bin_dir.join(bin), X86_64_ELF_HEADER);
        }
        fs::write(work.path().join("trust-root.pub"), b"key").expect("trust root");
        let path = format!(
            "{}:{}",
            stub_dir.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        Self {
            work,
            path,
            staged_listing,
            edition_copy,
            mkosi_args,
        }
    }

    fn run(&self, extra_args: &[&str], out: &str) -> std::process::Output {
        let mut cmd = Command::new("bash");
        cmd.arg(script())
            .args(["--arch", "x86_64", "--bin-dir", "bin"])
            .args(["--trust-root", "trust-root.pub", "--out", out])
            .args(extra_args)
            .current_dir(self.work.path())
            .env("PATH", &self.path);
        cmd.output().expect("run build.sh")
    }
}

#[test]
fn mkosi_gets_a_package_cache_only_when_the_caller_names_one() {
    if running_as_root() {
        return;
    }
    let env = StubBuildEnv::new();

    // Release builds pass no cache, so every package comes from the archive.
    let out = env.run(&[], "out/uncached");
    assert!(out.status.success(), "{out:?}");
    let args = fs::read_to_string(&env.mkosi_args).expect("mkosi args");
    assert!(!args.contains("--package-cache-dir"), "{args}");

    // mkosi resolves a relative path against os/mkosi, so it needs an absolute one.
    let out = env.run(&["--package-cache", "cache/packages"], "out/cached");
    assert!(out.status.success(), "{out:?}");
    let args = fs::read_to_string(&env.mkosi_args).expect("mkosi args");
    let value = args
        .lines()
        .skip_while(|l| *l != "--package-cache-dir")
        .nth(1)
        .expect("--package-cache-dir value");
    let expected = env
        .work
        .path()
        .join("cache/packages")
        .canonicalize()
        .expect("package cache dir exists");
    assert_eq!(Path::new(value), expected);
}

#[test]
fn build_script_separates_community_and_enterprise_editions_with_zero_leakage() {
    if running_as_root() {
        return;
    }
    let env = StubBuildEnv::new();

    // Default (community) bundles zetik-edge only, never zetik-edge-enterprise or the enterprise drop-in.
    let out = env.run(&[], "out/community");
    assert!(out.status.success(), "{out:?}");
    let community_files = fs::read_to_string(&env.staged_listing).expect("staged community");
    assert!(
        community_files.contains("./usr/bin/zetik-edge\n"),
        "{community_files}"
    );
    assert!(
        !community_files.contains("zetik-edge-enterprise"),
        "community image must not contain zetik-edge-enterprise: {community_files}"
    );
    assert!(
        !community_files.contains("10-edition-enterprise.conf"),
        "community image must not contain enterprise drop-in: {community_files}"
    );
    assert_eq!(
        fs::read_to_string(&env.edition_copy)
            .expect("edition")
            .trim(),
        "community"
    );

    let has_enterprise_overlay = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../os/mkosi/editions/enterprise")
        .exists();
    if has_enterprise_overlay {
        // Enterprise bundles zetik-edge-enterprise and its systemd drop-in, never community zetik-edge.
        let out = env.run(&["--edition", "enterprise"], "out/enterprise");
        assert!(out.status.success(), "{out:?}");
        let enterprise_files = fs::read_to_string(&env.staged_listing).expect("staged enterprise");
        assert!(
            enterprise_files.contains("./usr/bin/zetik-edge-enterprise\n"),
            "{enterprise_files}"
        );
        assert!(
            !enterprise_files.contains("./usr/bin/zetik-edge\n"),
            "enterprise image must not contain community zetik-edge: {enterprise_files}"
        );
        assert!(
            enterprise_files.contains(
                "./usr/lib/systemd/system/zetik-edge.service.d/10-edition-enterprise.conf\n"
            ),
            "{enterprise_files}"
        );
        assert_eq!(
            fs::read_to_string(&env.edition_copy)
                .expect("edition")
                .trim(),
            "enterprise"
        );
    } else {
        // Standalone Community export (ADR-0019) refuses --edition enterprise.
        let refused = env.run(&["--edition", "enterprise"], "out/enterprise-refused");
        assert!(!refused.status.success(), "{refused:?}");
    }

    // Unknown edition is refused.
    let bad = env.run(&["--edition", "commercial"], "out/bad");
    assert!(!bad.status.success(), "{bad:?}");
}
