//! Line-based readers for `Cargo.lock` (v3/v4) and `pnpm-lock.yaml` (v9).
//!
//! Both formats are machine-written with a stable layout, so a strict line reader is
//! enough and keeps the SBOM generator free of TOML and YAML dependencies.

// Rust guideline compliant 2026-12-10

use crate::error::ComplianceError;
use crate::hex;

/// Package ecosystem a locked component comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Ecosystem {
    /// Rust crate locked in `Cargo.lock`.
    Cargo,
    /// TypeScript or JavaScript package locked in `pnpm-lock.yaml`.
    Npm,
}

impl Ecosystem {
    /// Returns the `purl` type and SBOM property label, such as `cargo`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cargo => "cargo",
            Self::Npm => "npm",
        }
    }
}

/// Digest algorithm of a locked package archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HashAlgorithm {
    /// Legacy `SHA-1` npm integrity.
    Sha1,
    /// `SHA-256` (crates.io `checksum`).
    Sha256,
    /// `SHA-384` npm integrity.
    Sha384,
    /// `SHA-512` npm integrity.
    Sha512,
}

impl HashAlgorithm {
    /// Returns the `CycloneDX` `hash-alg` label, such as `SHA-512`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sha1 => "SHA-1",
            Self::Sha256 => "SHA-256",
            Self::Sha384 => "SHA-384",
            Self::Sha512 => "SHA-512",
        }
    }
}

/// Archive digest recorded by a lockfile, as lowercase hexadecimal.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentHash {
    /// Digest algorithm.
    pub algorithm: HashAlgorithm,
    /// Lowercase hexadecimal digest.
    pub hex: String,
}

/// One package pinned by a lockfile.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LockedPackage {
    /// Source ecosystem.
    pub ecosystem: Ecosystem,
    /// Package name, including the npm scope (`@babel/core`).
    pub name: String,
    /// Exact locked version.
    pub version: String,
    /// `true` for workspace members built from this repository.
    pub first_party: bool,
    /// `true` for an npm binary restricted to some `os`, `cpu`, or `libc`, which a
    /// given host installs only for its own platform.
    pub platform_specific: bool,
    /// Archive digest recorded by the lockfile, if any.
    pub hash: Option<ComponentHash>,
}

impl LockedPackage {
    /// Returns the package URL (`purl`) of this package.
    #[must_use]
    pub fn purl(&self) -> String {
        package_url(self.ecosystem, &self.name, &self.version)
    }
}

/// Builds a package URL such as `pkg:cargo/serde@1.0.219` or `pkg:npm/%40babel/core@7.29.17`.
///
/// Every name segment and the version are percent-encoded outside the `purl`
/// unreserved set, so an npm scope `@` becomes `%40` and build metadata `+` becomes `%2B`.
#[must_use]
pub fn package_url(ecosystem: Ecosystem, name: &str, version: &str) -> String {
    let path = name
        .split('/')
        .map(percent_encode)
        .collect::<Vec<_>>()
        .join("/");
    format!(
        "pkg:{}/{path}@{}",
        ecosystem.as_str(),
        percent_encode(version)
    )
}

fn percent_encode(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push_str(&hex::encode(&[byte]).to_ascii_uppercase());
        }
    }
    out
}

/// Reads every `[[package]]` entry of a `Cargo.lock`.
///
/// Packages without a `source` are workspace path members and are marked first-party.
///
/// # Errors
/// Returns [`ComplianceError::InvalidSbom`] when an entry lacks `name` or `version`
/// or carries a malformed `checksum`.
pub fn parse_cargo_lock(text: &str) -> Result<Vec<LockedPackage>, ComplianceError> {
    let mut packages = Vec::new();
    let mut current: Option<CargoEntry> = None;
    for line in text.lines() {
        let line = line.trim_end();
        if line.starts_with('[') {
            if let Some(entry) = current.take() {
                packages.push(entry.finish()?);
            }
            if line == "[[package]]" {
                current = Some(CargoEntry::default());
            }
            continue;
        }
        let Some(entry) = current.as_mut() else {
            continue;
        };
        let Some((key, value)) = line.split_once(" = ") else {
            continue;
        };
        let Some(value) = value
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
        else {
            continue;
        };
        match key {
            "name" => entry.name = Some(value.to_owned()),
            "version" => entry.version = Some(value.to_owned()),
            "source" => entry.source = Some(value.to_owned()),
            "checksum" => entry.checksum = Some(value.to_owned()),
            _ => {}
        }
    }
    if let Some(entry) = current.take() {
        packages.push(entry.finish()?);
    }
    Ok(packages)
}

#[derive(Default)]
struct CargoEntry {
    name: Option<String>,
    version: Option<String>,
    source: Option<String>,
    checksum: Option<String>,
}

impl CargoEntry {
    fn finish(self) -> Result<LockedPackage, ComplianceError> {
        let name = self.name.ok_or_else(|| {
            ComplianceError::InvalidSbom("Cargo.lock package without name".to_owned())
        })?;
        let version = self.version.ok_or_else(|| {
            ComplianceError::InvalidSbom(format!("Cargo.lock package {name} without version"))
        })?;
        let hash = match self.checksum {
            None => None,
            Some(checksum) => {
                let valid = checksum.len() == 64
                    && checksum
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
                if !valid {
                    return Err(ComplianceError::InvalidSbom(format!(
                        "Cargo.lock checksum of {name} {version} is not SHA-256 hex"
                    )));
                }
                Some(ComponentHash {
                    algorithm: HashAlgorithm::Sha256,
                    hex: checksum,
                })
            }
        };
        Ok(LockedPackage {
            ecosystem: Ecosystem::Cargo,
            name,
            version,
            first_party: self.source.is_none(),
            platform_specific: false,
            hash,
        })
    }
}

/// Reads the `packages:` section of a `pnpm-lock.yaml` with `lockfileVersion: '9.0'`.
///
/// Every returned package is third-party: workspace importers are not listed in
/// the `packages:` section.
///
/// # Errors
/// Returns [`ComplianceError::InvalidSbom`] for another lockfile version, a malformed
/// package key, or a malformed `integrity` value.
pub fn parse_pnpm_lock(text: &str) -> Result<Vec<LockedPackage>, ComplianceError> {
    let version_line = text.lines().find(|line| !line.trim().is_empty());
    if version_line.map(str::trim_end) != Some("lockfileVersion: '9.0'") {
        return Err(ComplianceError::InvalidSbom(
            "pnpm-lock.yaml must use lockfileVersion '9.0'".to_owned(),
        ));
    }
    let mut packages = Vec::new();
    let mut in_packages = false;
    let mut current: Option<LockedPackage> = None;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        if !line.starts_with(' ') {
            in_packages = line == "packages:";
            packages.extend(current.take());
            continue;
        }
        if !in_packages {
            continue;
        }
        if let Some(key) = line.strip_prefix("  ")
            && !key.starts_with(' ')
        {
            packages.extend(current.take());
            current = Some(npm_package_from_key(key)?);
            continue;
        }
        let Some(package) = current.as_mut() else {
            continue;
        };
        let field = line.trim_start();
        if let Some(rest) = field.strip_prefix("resolution:") {
            package.hash = integrity_hash(rest, &package.name)?;
        } else if ["os:", "cpu:", "libc:"]
            .iter()
            .any(|key| field.starts_with(key))
        {
            package.platform_specific = true;
        }
    }
    packages.extend(current.take());
    Ok(packages)
}

fn npm_package_from_key(key: &str) -> Result<LockedPackage, ComplianceError> {
    let malformed = || ComplianceError::InvalidSbom(format!("malformed pnpm package key {key}"));
    let key = key.strip_suffix(':').ok_or_else(malformed)?;
    let key = key
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
        .unwrap_or(key);
    let search_from = usize::from(key.starts_with('@'));
    let at = key[search_from..]
        .find('@')
        .map(|offset| offset + search_from)
        .ok_or_else(malformed)?;
    let name = &key[..at];
    let version = key[at + 1..]
        .split_once('(')
        .map_or(&key[at + 1..], |(version, _)| version);
    if name.is_empty() || version.is_empty() {
        return Err(malformed());
    }
    Ok(LockedPackage {
        ecosystem: Ecosystem::Npm,
        name: name.to_owned(),
        version: version.to_owned(),
        first_party: false,
        platform_specific: false,
        hash: None,
    })
}

fn integrity_hash(resolution: &str, name: &str) -> Result<Option<ComponentHash>, ComplianceError> {
    let Some((_, after)) = resolution.split_once("integrity: ") else {
        return Ok(None);
    };
    let value = after.split([',', '}']).next().unwrap_or(after).trim();
    let malformed = || ComplianceError::InvalidSbom(format!("malformed integrity of {name}"));
    let (alg, encoded) = value.split_once('-').ok_or_else(malformed)?;
    let algorithm = match alg {
        "sha1" => HashAlgorithm::Sha1,
        "sha256" => HashAlgorithm::Sha256,
        "sha384" => HashAlgorithm::Sha384,
        "sha512" => HashAlgorithm::Sha512,
        _ => return Err(malformed()),
    };
    let digest = decode_base64(encoded).ok_or_else(malformed)?;
    Ok(Some(ComponentHash {
        algorithm,
        hex: hex::encode(&digest),
    }))
}

/// Decodes standard padded base64.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let raw = text.as_bytes();
    if raw.is_empty() || !raw.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(raw.len() / 4 * 3);
    let (chunks, _) = raw.as_chunks::<4>();
    let last = chunks.len() - 1;
    for (index, chunk) in chunks.iter().enumerate() {
        let padding = chunk.iter().rev().take_while(|&&b| b == b'=').count();
        if padding > 2 || (padding > 0 && index != last) {
            return None;
        }
        let mut acc: u32 = 0;
        for &byte in &chunk[..4 - padding] {
            acc = (acc << 6) | u32::from(sextet(byte)?);
        }
        acc <<= 6 * u32::try_from(padding).ok()?;
        let bytes = acc.to_be_bytes();
        out.extend_from_slice(&bytes[1..4 - padding]);
    }
    Some(out)
}

const fn sextet(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}
