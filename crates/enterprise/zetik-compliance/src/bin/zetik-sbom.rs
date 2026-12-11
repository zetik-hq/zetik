//! Build-time generator of the embedded `CycloneDX` 1.6 SBOM.
//!
//! Reads `Cargo.lock` and `pnpm-lock.yaml`, gathers SPDX licenses from
//! `cargo metadata` and the installed `node_modules/.pnpm` store, and writes the
//! canonical SBOM that `zetik-compliance` embeds with `include_bytes!`.
//!
//! ```text
//! zetik-sbom [--workspace DIR] [--node-modules DIR] [--output FILE] [--check]
//! ```
//!
//! `--check` compares instead of writing and exits with status 1 on drift.

// Rust guideline compliant 2026-12-10

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use serde_json::Value;
use zetik_compliance::{
    COMMERCIAL_LICENSE_REF, COMMUNITY_LICENSE_ID, Ecosystem, FirstPartyNpmPackage, SbomSources,
    generate_cyclonedx_sbom, package_url, parse_pnpm_lock,
};

const OUTPUT: &str = "crates/enterprise/zetik-compliance/sbom/zetik.cdx.json";
const COMMERCIAL_LICENSE_FILE: &str = "LICENSE-COMMERCIAL";

struct Args {
    workspace: PathBuf,
    node_modules: Option<PathBuf>,
    output: Option<PathBuf>,
    check: bool,
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(message) => {
            eprintln!("zetik-sbom: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode, String> {
    let args = parse_args()?;
    let workspace = args.workspace;
    let node_modules = args
        .node_modules
        .unwrap_or_else(|| workspace.join("node_modules"));
    let output = args.output.unwrap_or_else(|| workspace.join(OUTPUT));

    let cargo_lock = read(&workspace.join("Cargo.lock"))?;
    let pnpm_lock = read(&workspace.join("pnpm-lock.yaml"))?;

    let mut licenses = cargo_licenses(&workspace)?;
    let mut missing = Vec::new();
    for package in parse_pnpm_lock(&pnpm_lock).map_err(|err| err.to_string())? {
        if package.platform_specific {
            // A host installs only its own platform's binary; reading licenses from
            // the store would make the SBOM depend on the build host.
            continue;
        }
        let purl = package.purl();
        match npm_store_license(&node_modules, &package.name, &package.version) {
            Some(license) => {
                licenses.insert(purl, license);
            }
            None => missing.push(purl),
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "no license found in {} for {} npm package(s): {}; run `pnpm install --frozen-lockfile` first",
            node_modules.display(),
            missing.len(),
            missing.join(" ")
        ));
    }

    let mut first_party_npm = Vec::new();
    for importer in pnpm_importers(&pnpm_lock) {
        let manifest = read_json(&workspace.join(&importer).join("package.json"))?;
        let (Some(name), Some(version)) = (
            manifest.get("name").and_then(Value::as_str),
            manifest.get("version").and_then(Value::as_str),
        ) else {
            // The private monorepo root has no version and is not a shipped package.
            continue;
        };
        let license = license_of(&manifest).unwrap_or_else(|| COMMUNITY_LICENSE_ID.to_owned());
        licenses.insert(package_url(Ecosystem::Npm, name, version), license);
        first_party_npm.push(FirstPartyNpmPackage {
            name: name.to_owned(),
            version: version.to_owned(),
        });
    }

    let sources = SbomSources {
        product_name: "zetik".to_owned(),
        product_version: env!("CARGO_PKG_VERSION").to_owned(),
        cargo_lock,
        pnpm_lock,
        first_party_npm,
        licenses,
    };
    let sbom = generate_cyclonedx_sbom(&sources).map_err(|err| err.to_string())?;

    if args.check {
        let current = std::fs::read(&output).unwrap_or_default();
        if current == sbom {
            println!("{} is up to date", output.display());
            return Ok(ExitCode::SUCCESS);
        }
        eprintln!(
            "{} is out of date; run `bash scripts/generate-sbom.sh`",
            output.display()
        );
        return Ok(ExitCode::FAILURE);
    }
    std::fs::write(&output, &sbom)
        .map_err(|err| format!("cannot write {}: {err}", output.display()))?;
    println!("wrote {} ({} bytes)", output.display(), sbom.len());
    Ok(ExitCode::SUCCESS)
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        workspace: std::env::current_dir().map_err(|err| err.to_string())?,
        node_modules: None,
        output: None,
        check: false,
    };
    let mut raw = std::env::args().skip(1);
    while let Some(flag) = raw.next() {
        let mut value = || raw.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--workspace" => args.workspace = PathBuf::from(value()?),
            "--node-modules" => args.node_modules = Some(PathBuf::from(value()?)),
            "--output" => args.output = Some(PathBuf::from(value()?)),
            "--check" => args.check = true,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(args)
}

fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|err| format!("cannot read {}: {err}", path.display()))
}

fn read_json(path: &Path) -> Result<Value, String> {
    serde_json::from_str(&read(path)?).map_err(|err| format!("{}: {err}", path.display()))
}

/// Collects the license of every crate resolved by `cargo metadata`, keyed by `purl`.
fn cargo_licenses(workspace: &Path) -> Result<BTreeMap<String, String>, String> {
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--all-features",
        ])
        .arg("--manifest-path")
        .arg(workspace.join("Cargo.toml"))
        .output()
        .map_err(|err| format!("cannot run cargo metadata: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("cargo metadata output: {err}"))?;
    let mut licenses = BTreeMap::new();
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let (Some(name), Some(version)) = (package["name"].as_str(), package["version"].as_str())
        else {
            continue;
        };
        let license = match (
            package["license"].as_str(),
            package["license_file"].as_str(),
        ) {
            (Some(license), _) => license.to_owned(),
            (None, Some(file))
                if Path::new(file)
                    .file_name()
                    .is_some_and(|f| f == COMMERCIAL_LICENSE_FILE) =>
            {
                COMMERCIAL_LICENSE_REF.to_owned()
            }
            _ => continue,
        };
        licenses.insert(package_url(Ecosystem::Cargo, name, version), license);
    }
    Ok(licenses)
}

/// Reads the license of an npm package from the pnpm content-addressed store layout
/// `.pnpm/<name with + for />@<version>[_peers]/node_modules/<name>/package.json`.
fn npm_store_license(node_modules: &Path, name: &str, version: &str) -> Option<String> {
    let store = node_modules.join(".pnpm");
    let prefix = format!("{}@{version}", name.replace('/', "+"));
    let mut candidates: Vec<PathBuf> = std::fs::read_dir(&store)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| {
            let dir = entry.file_name();
            let dir = dir.to_string_lossy();
            dir == prefix
                || dir
                    .strip_prefix(&prefix)
                    .is_some_and(|rest| rest.starts_with('_'))
        })
        .map(|entry| entry.path())
        .collect();
    candidates.sort();
    candidates.into_iter().find_map(|dir| {
        let manifest = read_json(&dir.join("node_modules").join(name).join("package.json")).ok()?;
        license_of(&manifest)
    })
}

/// Extracts an SPDX expression from a `package.json` `license` or legacy `licenses` field.
fn license_of(manifest: &Value) -> Option<String> {
    match manifest.get("license") {
        Some(Value::String(license)) => return Some(license.clone()),
        Some(Value::Object(object)) => {
            if let Some(kind) = object.get("type").and_then(Value::as_str) {
                return Some(kind.to_owned());
            }
        }
        _ => {}
    }
    let legacy: Vec<&str> = manifest
        .get("licenses")?
        .as_array()?
        .iter()
        .filter_map(|entry| entry.get("type").and_then(Value::as_str))
        .collect();
    match legacy.as_slice() {
        [] => None,
        [single] => Some((*single).to_owned()),
        many => Some(format!("({})", many.join(" OR "))),
    }
}

/// Lists the workspace importer paths of a `pnpm-lock.yaml` (`.`, `apps/hub-ui`, ...).
fn pnpm_importers(lock: &str) -> Vec<String> {
    let mut importers = Vec::new();
    let mut inside = false;
    for line in lock.lines() {
        if !line.starts_with(' ') && !line.is_empty() {
            inside = line == "importers:";
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(path) = line
            .strip_prefix("  ")
            .filter(|rest| !rest.starts_with(' '))
            .and_then(|rest| rest.strip_suffix(':'))
        {
            importers.push(path.trim_matches('\'').to_owned());
        }
    }
    importers
}
