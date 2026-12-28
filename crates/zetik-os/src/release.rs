//! Offline Cold Root release sealing, manifest regeneration, and verification.
//!
//! Runs on an air-gapped signing workstation against a directory of CI release
//! artifacts and the offline `Ed25519 + SLH-DSA-SHA2-256s` Cold Root seed
//! (ADR-0005, ADR-0010). Signs `.zos` bundles, `CycloneDX` 1.6 SBOMs, and
//! `SHA512SUMS.sig` under [`Domain::ColdRelease`], exports the verifying key
//! and its canonical `SHA-512` fingerprint, and regenerates the Product-Led
//! Web Portal `release-manifest.json` with authentic sizes and digests.

// Rust guideline compliant 2026-12-16

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use zetik_crypto::{
    CONTENT_HASH_LEN, CompositeSignature, CompositeSigningKey, CompositeVerifyingKey, ContentHash,
    ContentHasher, Domain, SuiteId, compute_content_hash,
};

use crate::bundle::{
    MAX_ZOS_BUNDLE_BYTES, MAX_ZOS_UKI_BYTES, OsEdition, ZosLimits, ZosVerifier,
    inspect_zos_manifest, reseal_zos_file,
};
use crate::error::{OsError, io_context};
use crate::paths::{confine_path, read_bounded, validate_file_name, write_atomic};

/// Default Cold Root key identifier exported into release directories.
pub const DEFAULT_COLD_ROOT_KEY_ID: &str = "zetik-cold-root-2026-v2";

/// Human-readable composite suite label recorded in `release-manifest.json`.
pub const COLD_ROOT_SUITE_LABEL: &str = "Ed25519 + SLH-DSA-SHA2-256s";

/// Cryptographic standards label recorded in `release-manifest.json`.
pub const COLD_ROOT_STANDARD_LABEL: &str = "FIPS 205 + RFC 8032 (ANSSI / CNSA 2.0 Hybrid)";

/// File name of the canonical `SHA-512` checksum list.
pub const SHA512SUMS_FILE: &str = "SHA512SUMS";

/// File name of the detached Cold Root signature over `SHA512SUMS`.
pub const SHA512SUMS_SIG_FILE: &str = "SHA512SUMS.sig";

/// Schema version written into `release-manifest.json`.
pub const RELEASE_MANIFEST_VERSION: &str = "1.0";

/// Largest accepted `CycloneDX` SBOM file, in bytes (64 MiB).
pub const MAX_RELEASE_SBOM_BYTES: u64 = 64 * 1024 * 1024;

/// Largest accepted `SHA512SUMS` file, in bytes (4 MiB).
pub const MAX_RELEASE_CHECKSUMS_BYTES: u64 = 4 * 1024 * 1024;

/// Largest accepted detached Cold Root signature file, in bytes (64 KiB).
pub const MAX_RELEASE_SIGNATURE_BYTES: u64 = 64 * 1024;

/// Largest accepted `release-manifest.json` file, in bytes (4 MiB).
pub const MAX_RELEASE_MANIFEST_BYTES: u64 = 4 * 1024 * 1024;

/// Largest accepted exported Cold Root verifying key file, in bytes (64 KiB).
pub const MAX_RELEASE_KEY_BYTES: u64 = 64 * 1024;

/// Maximum number of top-level files accepted inside one release directory.
pub const MAX_RELEASE_FILES: usize = 512;

const HASH_CHUNK_BYTES: usize = 64 * 1024;
const COLD_ROOT_SUITE: SuiteId = SuiteId::Ed25519SlhDsaSha2_256s;

/// Configuration for [`seal_release`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseSealOptions {
    /// Directory holding the downloaded CI release artifacts.
    pub release_dir: PathBuf,
    /// Release version string (for example, `1.0.0-rc.1` or `1.0.0`).
    pub version: String,
    /// ISO-8601 calendar release date (`YYYY-MM-DD`).
    pub release_date: String,
    /// Cold Root key identifier used for `<key_id>.pub` and manifest metadata.
    pub key_id: String,
    /// Release channel (`community` or `enterprise`).
    pub channel: OsEdition,
    /// Root-relative air-gap URL prefix (for example, `/releases/v1.0.0`).
    pub url_prefix: String,
    /// Optional path where the regenerated `release-manifest.json` is written.
    pub manifest_out: Option<PathBuf>,
    /// Optional existing manifest whose `nis2ComplianceMatrix` is preserved.
    pub manifest_template: Option<PathBuf>,
}

/// Summary returned by [`seal_release`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseSealReport {
    /// Sealed release version.
    pub version: String,
    /// ISO-8601 release date.
    pub release_date: String,
    /// Release channel.
    pub channel: OsEdition,
    /// Cold Root key identifier.
    pub key_id: String,
    /// Exported Cold Root verifying key path inside `release_dir`.
    pub public_key_path: PathBuf,
    /// Canonical `SHA-512` fingerprint of the exported verifying key bytes.
    pub cold_root_fingerprint: ContentHash,
    /// `.zos` bundle filenames re-sealed under `Domain::ColdRelease`.
    pub sealed_zos: Vec<String>,
    /// `CycloneDX` SBOM filenames signed under `Domain::ColdRelease`.
    pub signed_sboms: Vec<String>,
    /// All filenames recorded in `SHA512SUMS`, sorted lexicographically.
    pub checksummed_files: Vec<String>,
    /// Path of the regenerated `release-manifest.json`, when requested.
    pub manifest_out: Option<PathBuf>,
    /// Number of cataloged artifacts written into `release-manifest.json`.
    pub manifest_artifact_count: usize,
}

/// Configuration for [`verify_release`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseVerifyOptions {
    /// Directory holding the sealed release artifacts and signatures.
    pub release_dir: PathBuf,
    /// Exported Cold Root verifying key file (`<key_id>.pub`).
    pub trust_root: PathBuf,
    /// Optional `release-manifest.json` to cross-verify against `SHA512SUMS`.
    pub manifest: Option<PathBuf>,
}

/// Summary returned by [`verify_release`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseVerifyReport {
    /// Canonical `SHA-512` fingerprint of the Cold Root verifying key.
    pub cold_root_fingerprint: ContentHash,
    /// Number of files verified against `SHA512SUMS`.
    pub verified_checksums: usize,
    /// `.zos` bundle filenames cryptographically verified.
    pub verified_zos: Vec<String>,
    /// `CycloneDX` SBOM filenames cryptographically verified.
    pub verified_sboms: Vec<String>,
    /// Number of `release-manifest.json` artifacts verified, when checked.
    pub verified_manifest_artifacts: Option<usize>,
}

/// Seals a release directory offline with the Cold Root `key`.
///
/// Re-seals every `.zos` bundle, signs every `CycloneDX` `*.cdx.json` SBOM,
/// exports `<key_id>.pub`, writes `SHA512SUMS` and `SHA512SUMS.sig` under
/// [`Domain::ColdRelease`], and optionally regenerates `release-manifest.json`.
///
/// # Errors
///
/// Returns [`OsError::InvalidValue`] for invalid options, wrong key suite, or
/// missing/malformed SBOMs; [`OsError::PathEscape`] or
/// [`OsError::SymlinkRefused`] for unsafe entries; [`OsError::BundleRejected`]
/// when a `.zos` payload fails verification; or [`OsError::Io`] on I/O errors.
pub fn seal_release(
    opts: &ReleaseSealOptions,
    key: &CompositeSigningKey,
) -> Result<ReleaseSealReport, OsError> {
    validate_seal_options(opts, key)?;

    let entries = scan_release_dir(&opts.release_dir)?;
    let zos_names: Vec<String> = entries
        .iter()
        .filter(|name| has_ext(name, "zos"))
        .cloned()
        .collect();
    let sbom_names: Vec<String> = entries
        .iter()
        .filter(|name| name.ends_with(".cdx.json"))
        .cloned()
        .collect();

    if sbom_names.is_empty() {
        return Err(OsError::InvalidValue {
            what: "release directory",
            reason: "at least one CycloneDX SBOM (*.cdx.json) is required".to_owned(),
        });
    }

    // Validate every CycloneDX SBOM before mutating anything on disk.
    let mut sbom_payloads: Vec<(String, Vec<u8>)> = Vec::with_capacity(sbom_names.len());
    for name in &sbom_names {
        let path = confine_path(&opts.release_dir, Path::new(name))?;
        let bytes = read_bounded(&path, MAX_RELEASE_SBOM_BYTES, "CycloneDX SBOM")?;
        validate_cyclonedx_json(name, &bytes)?;
        sbom_payloads.push((name.clone(), bytes));
    }

    // 1. Re-seal every .zos bundle (verifies every payload digest before signing).
    let limits = default_zos_limits();
    for name in &zos_names {
        let _ = reseal_zos_file(&opts.release_dir, Path::new(name), key, limits)?;
    }

    // 2. Sign every CycloneDX SBOM under Domain::ColdRelease.
    for (name, bytes) in &sbom_payloads {
        let sig_name = format!("{name}.sig");
        let sig_path = confine_path(&opts.release_dir, Path::new(&sig_name))?;
        let sig = sign_cold_release(key, bytes)?;
        write_atomic(&sig_path, &sig.to_bytes())?;
    }

    // 3. Export the Cold Root verifying key and compute its canonical SHA-512 fingerprint.
    let pub_name = format!("{}.pub", opts.key_id);
    let public_key_path = confine_path(&opts.release_dir, Path::new(&pub_name))?;
    let vk_bytes = key.verifying_key().to_bytes();
    let cold_root_fingerprint = compute_content_hash(&vk_bytes);
    write_atomic(&public_key_path, &vk_bytes)?;

    // 4. Re-scan and hash every non-signature, non-checksum regular file.
    let final_entries = scan_release_dir(&opts.release_dir)?;
    let mut checksums: BTreeMap<String, (u64, ContentHash)> = BTreeMap::new();
    for name in &final_entries {
        if is_checksum_or_sig(name) {
            continue;
        }
        let path = confine_path(&opts.release_dir, Path::new(name))?;
        let (size, digest) = hash_regular_file(&path)?;
        let _ = checksums.insert(name.clone(), (size, digest));
    }

    let mut sums_text = String::new();
    for (name, (_size, digest)) in &checksums {
        let _ = writeln!(sums_text, "{digest}  {name}");
    }
    let sums_path = confine_path(&opts.release_dir, Path::new(SHA512SUMS_FILE))?;
    let sums_sig_path = confine_path(&opts.release_dir, Path::new(SHA512SUMS_SIG_FILE))?;
    write_atomic(&sums_path, sums_text.as_bytes())?;
    let sums_sig = sign_cold_release(key, sums_text.as_bytes())?;
    write_atomic(&sums_sig_path, &sums_sig.to_bytes())?;

    // 5. Regenerate the Product-Led Web Portal release-manifest.json if requested.
    let mut manifest_artifact_count = 0_usize;
    if let Some(manifest_out) = &opts.manifest_out {
        let nis2_matrix = load_nis2_matrix(opts.manifest_template.as_deref())?;
        let (manifest_json, count) = build_web_portal_manifest(
            opts,
            &pub_name,
            cold_root_fingerprint,
            &checksums,
            nis2_matrix,
        )?;
        manifest_artifact_count = count;
        let mut rendered =
            serde_json::to_string_pretty(&manifest_json).map_err(|err| OsError::InvalidValue {
                what: "release manifest",
                reason: err.to_string(),
            })?;
        rendered.push('\n');
        write_atomic(manifest_out, rendered.as_bytes())?;
    }

    Ok(ReleaseSealReport {
        version: opts.version.clone(),
        release_date: opts.release_date.clone(),
        channel: opts.channel,
        key_id: opts.key_id.clone(),
        public_key_path,
        cold_root_fingerprint,
        sealed_zos: zos_names,
        signed_sboms: sbom_names,
        checksummed_files: checksums.into_keys().collect(),
        manifest_out: opts.manifest_out.clone(),
        manifest_artifact_count,
    })
}

/// Verifies a sealed release directory offline against an exported Cold Root key.
///
/// Fails closed on any 1-bit tamper in an artifact, `SHA512SUMS`,
/// `SHA512SUMS.sig`, `CycloneDX` SBOM, SBOM signature, `.zos` bundle, or
/// optional `release-manifest.json`.
///
/// # Errors
///
/// Returns [`OsError::InvalidValue`] for signature, checksum, SBOM, or
/// manifest mismatches; [`OsError::BundleRejected`] for invalid `.zos`
/// bundles; [`OsError::PathEscape`] or [`OsError::SymlinkRefused`] for unsafe
/// paths; or [`OsError::Io`] on I/O failures.
pub fn verify_release(opts: &ReleaseVerifyOptions) -> Result<ReleaseVerifyReport, OsError> {
    let raw_key = read_bounded(&opts.trust_root, MAX_RELEASE_KEY_BYTES, "Cold Root key")?;
    let root =
        CompositeVerifyingKey::from_bytes(&raw_key).map_err(|err| OsError::InvalidValue {
            what: "Cold Root key",
            reason: err.to_string(),
        })?;
    if root.suite() != COLD_ROOT_SUITE {
        return Err(OsError::InvalidValue {
            what: "Cold Root key",
            reason: format!(
                "expected {COLD_ROOT_SUITE_LABEL}, got {}",
                root.suite().as_byte()
            ),
        });
    }
    let cold_root_fingerprint = compute_content_hash(&raw_key);

    // 1. Verify SHA512SUMS signature under Domain::ColdRelease.
    let sums_path = confine_path(&opts.release_dir, Path::new(SHA512SUMS_FILE))?;
    let sums_sig_path = confine_path(&opts.release_dir, Path::new(SHA512SUMS_SIG_FILE))?;
    let sums_bytes = read_bounded(&sums_path, MAX_RELEASE_CHECKSUMS_BYTES, SHA512SUMS_FILE)?;
    let sums_sig_bytes = read_bounded(
        &sums_sig_path,
        MAX_RELEASE_SIGNATURE_BYTES,
        SHA512SUMS_SIG_FILE,
    )?;
    verify_cold_release(&root, &sums_bytes, &sums_sig_bytes, SHA512SUMS_SIG_FILE)?;

    let sums_text = std::str::from_utf8(&sums_bytes).map_err(|err| OsError::InvalidValue {
        what: SHA512SUMS_FILE,
        reason: format!("not valid UTF-8: {err}"),
    })?;
    let expected_checksums = parse_sha512sums(sums_text)?;

    // 2. Stream-verify every file listed in SHA512SUMS.
    for (name, expected_digest) in &expected_checksums {
        let path = confine_path(&opts.release_dir, Path::new(name))?;
        let (_size, actual_digest) = hash_regular_file(&path)?;
        if actual_digest.as_bytes() != expected_digest.as_bytes() {
            return Err(OsError::InvalidValue {
                what: "artifact checksum",
                reason: format!(
                    "SHA-512 mismatch for `{name}`: expected {expected_digest}, got {actual_digest}"
                ),
            });
        }
    }

    // 3. Verify every CycloneDX SBOM and its detached Cold Root signature.
    let entries = scan_release_dir(&opts.release_dir)?;
    let sbom_names = verify_release_sboms(&opts.release_dir, &root, &entries, &expected_checksums)?;

    // 4. Verify every .zos bundle against the Cold Root key.
    let zos_names = verify_release_zos(&opts.release_dir, &root, &entries, &expected_checksums)?;

    // 5. Cross-verify optional web-portal release-manifest.json.
    let verified_manifest_artifacts = if let Some(manifest_path) = &opts.manifest {
        let count =
            verify_web_portal_manifest(manifest_path, cold_root_fingerprint, &expected_checksums)?;
        Some(count)
    } else {
        None
    };

    Ok(ReleaseVerifyReport {
        cold_root_fingerprint,
        verified_checksums: expected_checksums.len(),
        verified_zos: zos_names,
        verified_sboms: sbom_names,
        verified_manifest_artifacts,
    })
}

fn verify_release_sboms(
    release_dir: &Path,
    root: &CompositeVerifyingKey,
    entries: &[String],
    expected_checksums: &BTreeMap<String, ContentHash>,
) -> Result<Vec<String>, OsError> {
    let sbom_names: Vec<String> = entries
        .iter()
        .filter(|name| name.ends_with(".cdx.json"))
        .cloned()
        .collect();
    if sbom_names.is_empty() {
        return Err(OsError::InvalidValue {
            what: "release directory",
            reason: "no CycloneDX SBOM (*.cdx.json) found".to_owned(),
        });
    }
    for name in &sbom_names {
        if !expected_checksums.contains_key(name) {
            return Err(OsError::InvalidValue {
                what: SHA512SUMS_FILE,
                reason: format!("CycloneDX SBOM `{name}` is missing from {SHA512SUMS_FILE}"),
            });
        }
        let path = confine_path(release_dir, Path::new(name))?;
        let sbom_bytes = read_bounded(&path, MAX_RELEASE_SBOM_BYTES, "CycloneDX SBOM")?;
        validate_cyclonedx_json(name, &sbom_bytes)?;
        let sig_name = format!("{name}.sig");
        let sig_path = confine_path(release_dir, Path::new(&sig_name))?;
        let sig_bytes = read_bounded(&sig_path, MAX_RELEASE_SIGNATURE_BYTES, "SBOM signature")?;
        verify_cold_release(root, &sbom_bytes, &sig_bytes, &sig_name)?;
    }
    Ok(sbom_names)
}

fn verify_release_zos(
    release_dir: &Path,
    root: &CompositeVerifyingKey,
    entries: &[String],
    expected_checksums: &BTreeMap<String, ContentHash>,
) -> Result<Vec<String>, OsError> {
    let zos_names: Vec<String> = entries
        .iter()
        .filter(|name| has_ext(name, "zos"))
        .cloned()
        .collect();
    let limits = default_zos_limits();
    for name in &zos_names {
        if !expected_checksums.contains_key(name) {
            return Err(OsError::InvalidValue {
                what: SHA512SUMS_FILE,
                reason: format!(".zos bundle `{name}` is missing from {SHA512SUMS_FILE}"),
            });
        }
        let inspected = inspect_zos_manifest(release_dir, Path::new(name))?;
        let _ = ZosVerifier::new(root.clone(), inspected.arch, limits)
            .with_edition(inspected.edition)
            .verify(release_dir, Path::new(name))?;
    }
    Ok(zos_names)
}

/// Parses a GNU-format `SHA512SUMS` text into a deterministic filename map.
///
/// Every non-empty line must follow `<128 lowercase hex>  <filename>` with no
/// duplicate filenames, path separators, or leading dots.
///
/// # Errors
///
/// Returns [`OsError::InvalidValue`] or [`OsError::InvalidName`] when the list
/// is empty, malformed, or contains duplicate entries.
pub fn parse_sha512sums(contents: &str) -> Result<BTreeMap<String, ContentHash>, OsError> {
    let mut map = BTreeMap::new();
    for (idx, raw_line) in contents.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            continue;
        }
        let Some((hex_part, file_name)) = line.split_once("  ") else {
            return Err(OsError::InvalidValue {
                what: SHA512SUMS_FILE,
                reason: format!("line {line_no} is missing two-space separator"),
            });
        };
        let digest = parse_sha512_hex(hex_part).ok_or_else(|| OsError::InvalidValue {
            what: SHA512SUMS_FILE,
            reason: format!("line {line_no} has invalid 128-hex SHA-512 digest"),
        })?;
        validate_file_name(file_name, &[])?;
        if map.insert(file_name.to_owned(), digest).is_some() {
            return Err(OsError::InvalidValue {
                what: SHA512SUMS_FILE,
                reason: format!("duplicate entry `{file_name}` on line {line_no}"),
            });
        }
    }
    if map.is_empty() {
        return Err(OsError::InvalidValue {
            what: SHA512SUMS_FILE,
            reason: "checksum list is empty".to_owned(),
        });
    }
    Ok(map)
}

/// Formats a byte count as a deterministic binary-unit label (`B`, `KiB`, `MiB`, `GiB`).
///
/// Uses integer arithmetic only (zero floating-point operations).
#[must_use]
pub fn format_size_label(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * 1024 * 1024;

    if bytes < KIB {
        return format!("{bytes} B");
    }
    if bytes < MIB {
        let kib = (bytes + KIB / 2) / KIB;
        return format!("{kib} KiB");
    }
    if bytes < GIB {
        let tenths = bytes.saturating_mul(10).saturating_add(MIB / 2) / MIB;
        let whole = tenths / 10;
        let frac = tenths % 10;
        if whole >= 100 || frac == 0 {
            return format!("{whole} MiB");
        }
        return format!("{whole}.{frac} MiB");
    }
    let tenths = bytes.saturating_mul(10).saturating_add(GIB / 2) / GIB;
    let whole = tenths / 10;
    let frac = tenths % 10;
    if frac == 0 {
        format!("{whole} GiB")
    } else {
        format!("{whole}.{frac} GiB")
    }
}

fn default_zos_limits() -> ZosLimits {
    ZosLimits {
        rootfs_bytes: MAX_ZOS_BUNDLE_BYTES,
        verity_bytes: MAX_ZOS_BUNDLE_BYTES,
        uki_bytes: MAX_ZOS_UKI_BYTES,
    }
}

fn validate_seal_options(
    opts: &ReleaseSealOptions,
    key: &CompositeSigningKey,
) -> Result<(), OsError> {
    if key.suite() != COLD_ROOT_SUITE {
        return Err(OsError::InvalidValue {
            what: "Cold Root key",
            reason: format!(
                "expected {COLD_ROOT_SUITE_LABEL}, got {}",
                key.suite().as_byte()
            ),
        });
    }
    if opts.version.is_empty()
        || opts.version.len() > 64
        || !opts
            .version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
    {
        return Err(OsError::InvalidValue {
            what: "version",
            reason: "must be 1..=64 ASCII version characters".to_owned(),
        });
    }
    if !is_iso_date(&opts.release_date) {
        return Err(OsError::InvalidValue {
            what: "release date",
            reason: "must match YYYY-MM-DD".to_owned(),
        });
    }
    validate_file_name(&format!("{}.pub", opts.key_id), &[".pub"])?;
    validate_airgap_path("url_prefix", &opts.url_prefix)?;
    Ok(())
}

fn is_iso_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
}

fn validate_airgap_path(what: &'static str, path: &str) -> Result<(), OsError> {
    let lower = path.to_ascii_lowercase();
    if !path.starts_with('/')
        || path.starts_with("//")
        || lower.contains("http://")
        || lower.contains("https://")
        || path.contains("..")
        || path.bytes().any(|b| b.is_ascii_whitespace())
    {
        return Err(OsError::InvalidValue {
            what,
            reason: format!("`{path}` must be a root-relative air-gap path"),
        });
    }
    Ok(())
}

fn scan_release_dir(dir: &Path) -> Result<Vec<String>, OsError> {
    let mut names = Vec::new();
    let entries =
        fs::read_dir(dir).map_err(io_context(format!("reading release dir {}", dir.display())))?;
    for entry in entries {
        let entry = entry.map_err(io_context(format!("listing {}", dir.display())))?;
        let raw_name = entry.file_name();
        let name = raw_name
            .to_str()
            .ok_or_else(|| OsError::InvalidName {
                name: raw_name.to_string_lossy().into_owned(),
                reason: "file name is not valid UTF-8",
            })?
            .to_owned();
        // Skip hidden staging temp files left from interrupted writes, if any.
        if name.starts_with('.') {
            continue;
        }
        let path = confine_path(dir, Path::new(&name))?;
        let meta = fs::symlink_metadata(&path)
            .map_err(io_context(format!("inspecting {}", path.display())))?;
        if meta.file_type().is_symlink() {
            return Err(OsError::SymlinkRefused {
                path: path.to_string_lossy().into_owned(),
            });
        }
        if !meta.file_type().is_file() {
            continue;
        }
        validate_file_name(&name, &[])?;
        names.push(name);
        if names.len() > MAX_RELEASE_FILES {
            return Err(OsError::InputTooLarge {
                what: "release directory file count",
                limit: u64::try_from(MAX_RELEASE_FILES).unwrap_or(u64::MAX),
            });
        }
    }
    names.sort();
    Ok(names)
}

fn has_ext(name: &str, ext: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|found| found.eq_ignore_ascii_case(ext))
}

fn is_checksum_or_sig(name: &str) -> bool {
    name == SHA512SUMS_FILE || name == SHA512SUMS_SIG_FILE || has_ext(name, "sig")
}

fn hash_regular_file(path: &Path) -> Result<(u64, ContentHash), OsError> {
    let meta =
        fs::symlink_metadata(path).map_err(io_context(format!("inspecting {}", path.display())))?;
    if meta.file_type().is_symlink() {
        return Err(OsError::SymlinkRefused {
            path: path.to_string_lossy().into_owned(),
        });
    }
    if !meta.file_type().is_file() {
        return Err(OsError::InvalidValue {
            what: "release artifact",
            reason: format!("`{}` is not a regular file", path.display()),
        });
    }
    let mut file = File::open(path).map_err(io_context(format!("opening {}", path.display())))?;
    let mut hasher = ContentHasher::new();
    let mut buf = vec![0_u8; HASH_CHUNK_BYTES];
    let mut total = 0_u64;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(io_context(format!("hashing {}", path.display())))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
    }
    Ok((total, hasher.finalize()))
}

fn sign_cold_release(
    key: &CompositeSigningKey,
    payload: &[u8],
) -> Result<CompositeSignature, OsError> {
    key.sign(Domain::ColdRelease, payload)
        .map_err(|err| OsError::InvalidValue {
            what: "Cold Root signature",
            reason: err.to_string(),
        })
}

fn verify_cold_release(
    root: &CompositeVerifyingKey,
    payload: &[u8],
    sig_bytes: &[u8],
    label: &str,
) -> Result<(), OsError> {
    let sig = CompositeSignature::from_bytes(sig_bytes).map_err(|err| OsError::InvalidValue {
        what: "Cold Root signature",
        reason: format!("{label}: {err}"),
    })?;
    root.verify(Domain::ColdRelease, payload, &sig)
        .map_err(|_| OsError::InvalidValue {
            what: "Cold Root signature",
            reason: format!("{label}: verification failed under Domain::ColdRelease"),
        })
}

fn validate_cyclonedx_json(name: &str, bytes: &[u8]) -> Result<(), OsError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|err| OsError::InvalidValue {
        what: "CycloneDX SBOM",
        reason: format!("{name}: invalid JSON: {err}"),
    })?;
    let bom_format = value.get("bomFormat").and_then(Value::as_str);
    if bom_format != Some("CycloneDX") {
        return Err(OsError::InvalidValue {
            what: "CycloneDX SBOM",
            reason: format!("{name}: expected bomFormat=\"CycloneDX\""),
        });
    }
    Ok(())
}

fn parse_sha512_hex(hex: &str) -> Option<ContentHash> {
    if hex.len() != CONTENT_HASH_LEN * 2 {
        return None;
    }
    let (chunks, remainder) = hex.as_bytes().as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let mut out = [0_u8; CONTENT_HASH_LEN];
    for (slot, pair) in out.iter_mut().zip(chunks) {
        let hi = hex_nibble_lower(pair[0])?;
        let lo = hex_nibble_lower(pair[1])?;
        *slot = (hi << 4) | lo;
    }
    Some(ContentHash::from_bytes(out))
}

fn hex_nibble_lower(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

struct ArtifactMeta {
    sort_rank: u16,
    id: String,
    category: &'static str,
    name: String,
    name_fr: String,
    format: &'static str,
    arch: &'static str,
    license: &'static str,
    target_summary: &'static str,
    target_summary_fr: &'static str,
}

fn classify_artifact(file_name: &str, channel: OsEdition) -> Option<ArtifactMeta> {
    if file_name.starts_with("zetik-os-") {
        return classify_appliance(file_name, channel);
    }
    if file_name.ends_with("-unknown-linux-musl.tar.zst") {
        return classify_musl_binary(file_name);
    }
    if let Some(meta) = classify_documentation(file_name, channel) {
        return Some(meta);
    }
    classify_erp_addon(file_name)
}

fn classify_documentation(file_name: &str, channel: OsEdition) -> Option<ArtifactMeta> {
    if channel != OsEdition::Community {
        return None;
    }
    let version = file_name
        .strip_prefix("zetik-docs-")?
        .strip_suffix(".tar.gz")?;
    if !is_strict_semver(version) {
        return None;
    }
    Some(ArtifactMeta {
        // Place offline documentation last, after appliances (10..=41),
        // edge binaries (100..=191), and ERP addons (200..=220).
        sort_rank: 300,
        id: "zetik-docs-offline".to_owned(),
        category: "documentation",
        name: "Zetik Offline Documentation (EN / FR + Pagefind)".to_owned(),
        name_fr: "Documentation hors-ligne Zetik (EN / FR + Pagefind)".to_owned(),
        format: ".tar.gz",
        arch: "noarch",
        license: "AGPL-3.0-only",
        target_summary: "Self-contained bilingual EN/FR documentation with offline Pagefind search and local fonts",
        target_summary_fr: "Documentation bilingue EN/FR autonome avec recherche Pagefind hors-ligne et polices locales",
    })
}

fn is_strict_semver(version: &str) -> bool {
    let (core, prerelease) = match version.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (version, None),
    };
    let mut parts = core.split('.');
    let (Some(major), Some(minor), Some(patch), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if ![major, minor, patch].into_iter().all(is_semver_numeric_id) {
        return false;
    }
    if let Some(pre) = prerelease {
        if pre.is_empty() {
            return false;
        }
        return pre.split('.').all(|ident| {
            !ident.is_empty()
                && ident
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    }
    true
}

fn is_semver_numeric_id(ident: &str) -> bool {
    if ident.is_empty() || !ident.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    ident.len() == 1 || !ident.starts_with('0')
}

fn classify_appliance(file_name: &str, channel: OsEdition) -> Option<ArtifactMeta> {
    let (expected_prefix, core_license) = match channel {
        OsEdition::Community => ("zetik-os-community-", "AGPL-3.0-only"),
        OsEdition::Enterprise => ("zetik-os-enterprise-", "Commercial"),
    };
    if !file_name.starts_with(expected_prefix) {
        return None;
    }
    let arch = detect_arch(file_name)?;
    let arch_slug = if arch == "ARM64" { "arm64" } else { "x86_64" };
    if has_ext(file_name, "ova") {
        return Some(ArtifactMeta {
            sort_rank: if arch == "x86_64" { 10 } else { 11 },
            id: format!("zetik-os-ova-{arch_slug}"),
            category: "appliance",
            name: format!("Zetik OS Appliance — VMware / XCP-ng / VirtualBox ({arch})"),
            name_fr: format!("Appliance Zetik OS — VMware / XCP-ng / VirtualBox ({arch})"),
            format: ".ova",
            arch,
            license: core_license,
            target_summary: "Pre-hardened OVA image (< 2 GB disk, 512 MB min RAM)",
            target_summary_fr: "Image OVA durcie (< 2 Go disque, 512 Mo RAM min.)",
        });
    }
    if has_ext(file_name, "qcow2") {
        return Some(ArtifactMeta {
            sort_rank: if arch == "x86_64" { 20 } else { 21 },
            id: format!("zetik-os-qcow2-{arch_slug}"),
            category: "appliance",
            name: format!("Zetik OS Appliance — KVM / Proxmox VE ({arch})"),
            name_fr: format!("Appliance Zetik OS — KVM / Proxmox VE ({arch})"),
            format: ".qcow2",
            arch,
            license: core_license,
            target_summary: "QEMU/KVM & Proxmox VE sparse disk image with A/B atomic root",
            target_summary_fr: "Image disque QEMU/KVM & Proxmox VE avec partition racine A/B atomique",
        });
    }
    if has_ext(file_name, "vhdx") {
        return Some(ArtifactMeta {
            sort_rank: if arch == "x86_64" { 25 } else { 26 },
            id: format!("zetik-os-vhdx-{arch_slug}"),
            category: "appliance",
            name: format!("Zetik OS Appliance — Hyper-V Gen2 ({arch})"),
            name_fr: format!("Appliance Zetik OS — Hyper-V Gen2 ({arch})"),
            format: ".vhdx",
            arch,
            license: core_license,
            target_summary: "Dynamic VHDX disk image for Hyper-V Gen2 UEFI with A/B atomic root",
            target_summary_fr: "Image disque VHDX dynamique pour Hyper-V Gen2 UEFI avec partition racine A/B atomique",
        });
    }
    if file_name.ends_with(".img.zst") {
        return Some(ArtifactMeta {
            sort_rank: if arch == "x86_64" { 30 } else { 31 },
            id: format!("zetik-os-img-zst-{arch_slug}"),
            category: "appliance",
            name: format!("Zetik OS Appliance — Bare-Metal / DIN-Rail Box ({arch})"),
            name_fr: format!("Appliance Zetik OS — Bare-Metal / Boîtier Rail DIN ({arch})"),
            format: ".img.zst",
            arch,
            license: core_license,
            target_summary: "Zstandard-compressed raw disk image for fanless industrial gateways",
            target_summary_fr: "Image disque brute compressée Zstandard pour passerelles industrielles fanless",
        });
    }
    if has_ext(file_name, "zos") {
        return Some(ArtifactMeta {
            sort_rank: if arch == "x86_64" { 40 } else { 41 },
            id: format!("zetik-os-zos-{arch_slug}"),
            category: "appliance",
            name: format!("Zetik OS Atomic Update Bundle ({arch})"),
            name_fr: format!("Bundle de mise à jour atomique Zetik OS ({arch})"),
            format: ".zos",
            arch,
            license: core_license,
            target_summary: "Cold Root signed A/B slot update bundle (dm-verity + UKI)",
            target_summary_fr: "Bundle de mise à jour A/B signé Cold Root (dm-verity + UKI)",
        });
    }
    None
}

fn classify_musl_binary(file_name: &str) -> Option<ArtifactMeta> {
    let arch = detect_arch(file_name)?;
    let arch_slug = if arch == "ARM64" { "aarch64" } else { "x86_64" };
    if file_name.starts_with("zetik-edge-enterprise-") {
        return Some(ArtifactMeta {
            sort_rank: if arch == "x86_64" { 100 } else { 101 },
            id: format!("zetik-edge-enterprise-linux-{arch_slug}-musl"),
            category: "edge_binary",
            name: format!("zetik-edge-enterprise Static Linux Binary ({arch} musl)"),
            name_fr: format!("Binaire Linux statique zetik-edge-enterprise ({arch} musl)"),
            format: ".tar.zst",
            arch,
            license: "Commercial",
            target_summary: "Zero-dependency static Rust musl enterprise edge daemon",
            target_summary_fr: "Démon Rust musl statique enterprise sans dépendance",
        });
    }
    if file_name.starts_with("zetik-edge-") {
        return Some(ArtifactMeta {
            sort_rank: if arch == "x86_64" { 110 } else { 111 },
            id: format!("zetik-edge-linux-{arch_slug}-musl"),
            category: "edge_binary",
            name: format!("zetik-edge Static Linux Binary ({arch} musl)"),
            name_fr: format!("Binaire Linux statique zetik-edge ({arch} musl)"),
            format: ".tar.zst",
            arch,
            license: "AGPL-3.0-only",
            target_summary: "Zero-dependency static Rust musl daemon (includes REST API, spooler & Studio)",
            target_summary_fr: "Démon Rust musl statique sans dépendance (API REST, spooler & Studio inclus)",
        });
    }
    if file_name.starts_with("zetik-printer-sim-") {
        return Some(ArtifactMeta {
            // A test tool, so it comes after every binary that runs in production.
            sort_rank: if arch == "x86_64" { 190 } else { 191 },
            id: format!("zetik-printer-sim-linux-{arch_slug}-musl"),
            category: "edge_binary",
            name: format!("zetik-printer-sim Static Linux Binary ({arch} musl)"),
            name_fr: format!("Binaire Linux statique zetik-printer-sim ({arch} musl)"),
            format: ".tar.zst",
            arch,
            license: "AGPL-3.0-only",
            target_summary: "Virtual thermal printer to try Zetik without printer hardware",
            target_summary_fr: "Imprimante thermique virtuelle pour essayer Zetik sans matériel",
        });
    }
    let (bin_name, is_enterprise, rank_base) = match_other_musl_bin(file_name)?;
    Some(ArtifactMeta {
        sort_rank: rank_base + u16::from(arch == "ARM64"),
        id: format!("{bin_name}-linux-{arch_slug}-musl"),
        category: "edge_binary",
        name: format!("{bin_name} Static Linux Binary ({arch} musl)"),
        name_fr: format!("Binaire Linux statique {bin_name} ({arch} musl)"),
        format: ".tar.zst",
        arch,
        license: if is_enterprise {
            "Commercial"
        } else {
            "AGPL-3.0-only"
        },
        target_summary: "Zero-dependency static Rust musl binary",
        target_summary_fr: "Binaire Rust musl statique sans dépendance",
    })
}

fn classify_erp_addon(file_name: &str) -> Option<ArtifactMeta> {
    if file_name.starts_with("odoo_zetik_print-") && has_ext(file_name, "zip") {
        return Some(ArtifactMeta {
            sort_rank: 200,
            id: "erp-addon-odoo".to_owned(),
            category: "erp_addon",
            name: "Odoo External ERP Addon".to_owned(),
            name_fr: "Addon ERP externe Odoo".to_owned(),
            format: ".zip",
            arch: "noarch",
            license: "LGPL-3",
            target_summary: "Contextual delivery, MRP, and barcode printing with Chatter audit trail",
            target_summary_fr: "Impression contextuelle expéditions, MRP et codes-barres avec journal Chatter",
        });
    }
    if file_name.starts_with("erpnext_zetik_print-") && file_name.ends_with(".tar.gz") {
        return Some(ArtifactMeta {
            sort_rank: 210,
            id: "erp-addon-erpnext".to_owned(),
            category: "erp_addon",
            name: "ERPNext External ERP Addon (Frappe v14 / v15)".to_owned(),
            name_fr: "Addon ERP externe ERPNext (Frappe v14 / v15)".to_owned(),
            format: ".tar.gz",
            arch: "noarch",
            license: "GPL-3.0-or-later",
            target_summary: "Native Frappe app for Stock Entry, Delivery Note, and Work Order thermal labels",
            target_summary_fr: "Application Frappe native pour Stock Entry, Delivery Note et Work Order",
        });
    }
    if file_name.starts_with("module_zetikprint-") && has_ext(file_name, "zip") {
        return Some(ArtifactMeta {
            sort_rank: 220,
            id: "erp-addon-dolibarr".to_owned(),
            category: "erp_addon",
            name: "Dolibarr External ERP Addon (Dolibarr 18–20)".to_owned(),
            name_fr: "Addon ERP externe Dolibarr (Dolibarr 18–20)".to_owned(),
            format: ".zip",
            arch: "noarch",
            license: "GPL-3.0-or-later",
            target_summary: "Label printing from shipments, orders, products, and manufacturing orders in Dolibarr ERP/CRM",
            target_summary_fr: "Impression d'étiquettes depuis les expéditions, commandes, produits et ordres de fabrication de Dolibarr ERP/CRM",
        });
    }
    None
}

fn match_other_musl_bin(file_name: &str) -> Option<(&'static str, bool, u16)> {
    const BINS: [(&str, bool, u16); 7] = [
        ("zetik-relay", false, 120),
        ("zetik-os", false, 130),
        ("zetik-tui", false, 140),
        ("zetik-dr", false, 150),
        ("zetik-image", false, 160),
        ("zetik-hub", true, 170),
        ("zetik-portal", true, 180),
    ];
    for (bin, is_enterprise, rank) in BINS {
        if file_name.starts_with(&format!("{bin}-")) {
            return Some((bin, is_enterprise, rank));
        }
    }
    None
}

fn detect_arch(file_name: &str) -> Option<&'static str> {
    if file_name.contains("x86_64") {
        Some("x86_64")
    } else if file_name.contains("aarch64") || file_name.contains("arm64") {
        Some("ARM64")
    } else {
        None
    }
}

fn build_web_portal_manifest(
    opts: &ReleaseSealOptions,
    pub_name: &str,
    cold_root_fingerprint: ContentHash,
    checksums: &BTreeMap<String, (u64, ContentHash)>,
    nis2_matrix: Value,
) -> Result<(Value, usize), OsError> {
    let prefix = opts.url_prefix.trim_end_matches('/');
    let mut rows: Vec<(u16, String, Value)> = Vec::new();
    for (file_name, (size, digest)) in checksums {
        let Some(meta) = classify_artifact(file_name, opts.channel) else {
            continue;
        };
        let mut obj = Map::new();
        let _ = obj.insert("id".to_owned(), Value::String(meta.id));
        let _ = obj.insert(
            "category".to_owned(),
            Value::String(meta.category.to_owned()),
        );
        let _ = obj.insert("name".to_owned(), Value::String(meta.name));
        let _ = obj.insert("nameFr".to_owned(), Value::String(meta.name_fr));
        let _ = obj.insert("fileName".to_owned(), Value::String(file_name.clone()));
        let _ = obj.insert("format".to_owned(), Value::String(meta.format.to_owned()));
        let _ = obj.insert("arch".to_owned(), Value::String(meta.arch.to_owned()));
        let _ = obj.insert(
            "sizeLabel".to_owned(),
            Value::String(format_size_label(*size)),
        );
        let _ = obj.insert("license".to_owned(), Value::String(meta.license.to_owned()));
        let _ = obj.insert(
            "targetSummary".to_owned(),
            Value::String(meta.target_summary.to_owned()),
        );
        let _ = obj.insert(
            "targetSummaryFr".to_owned(),
            Value::String(meta.target_summary_fr.to_owned()),
        );
        let _ = obj.insert(
            "downloadPath".to_owned(),
            Value::String(format!("{prefix}/{file_name}")),
        );
        let _ = obj.insert("sha512".to_owned(), Value::String(digest.to_string()));
        rows.push((meta.sort_rank, file_name.clone(), Value::Object(obj)));
    }
    if rows.is_empty() {
        return Err(OsError::InvalidValue {
            what: "release directory",
            reason: "no recognized distribution artifacts found for release-manifest.json"
                .to_owned(),
        });
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let artifacts: Vec<Value> = rows.into_iter().map(|(_, _, val)| val).collect();
    let artifact_count = artifacts.len();

    let mut cold_root = Map::new();
    let _ = cold_root.insert("keyId".to_owned(), Value::String(opts.key_id.clone()));
    let _ = cold_root.insert(
        "suite".to_owned(),
        Value::String(COLD_ROOT_SUITE_LABEL.to_owned()),
    );
    let _ = cold_root.insert(
        "standard".to_owned(),
        Value::String(COLD_ROOT_STANDARD_LABEL.to_owned()),
    );
    let _ = cold_root.insert(
        "sha512Fingerprint".to_owned(),
        Value::String(cold_root_fingerprint.to_string()),
    );
    let _ = cold_root.insert(
        "publicKeyPath".to_owned(),
        Value::String(format!("{prefix}/{pub_name}")),
    );

    let mut root = Map::new();
    let _ = root.insert(
        "manifestVersion".to_owned(),
        Value::String(RELEASE_MANIFEST_VERSION.to_owned()),
    );
    let _ = root.insert(
        "releaseVersion".to_owned(),
        Value::String(opts.version.clone()),
    );
    let _ = root.insert(
        "releaseDate".to_owned(),
        Value::String(opts.release_date.clone()),
    );
    let _ = root.insert(
        "channel".to_owned(),
        Value::String(opts.channel.as_str().to_owned()),
    );
    let _ = root.insert("coldRoot".to_owned(), Value::Object(cold_root));
    let _ = root.insert("artifacts".to_owned(), Value::Array(artifacts));
    let _ = root.insert("nis2ComplianceMatrix".to_owned(), nis2_matrix);
    Ok((Value::Object(root), artifact_count))
}

fn verify_web_portal_manifest(
    manifest_path: &Path,
    expected_fingerprint: ContentHash,
    expected_checksums: &BTreeMap<String, ContentHash>,
) -> Result<usize, OsError> {
    let raw = read_bounded(
        manifest_path,
        MAX_RELEASE_MANIFEST_BYTES,
        "release manifest",
    )?;
    let value: Value = serde_json::from_slice(&raw).map_err(|err| OsError::InvalidValue {
        what: "release manifest",
        reason: format!("invalid JSON: {err}"),
    })?;
    let cold_root = value
        .get("coldRoot")
        .and_then(Value::as_object)
        .ok_or_else(|| OsError::InvalidValue {
            what: "release manifest",
            reason: "missing coldRoot object".to_owned(),
        })?;
    let fp = cold_root
        .get("sha512Fingerprint")
        .and_then(Value::as_str)
        .ok_or_else(|| OsError::InvalidValue {
            what: "release manifest",
            reason: "missing coldRoot.sha512Fingerprint".to_owned(),
        })?;
    if fp != expected_fingerprint.to_string() {
        return Err(OsError::InvalidValue {
            what: "release manifest",
            reason: format!(
                "coldRoot.sha512Fingerprint mismatch: manifest has {fp}, trust root has {expected_fingerprint}"
            ),
        });
    }
    let pk_path = cold_root
        .get("publicKeyPath")
        .and_then(Value::as_str)
        .ok_or_else(|| OsError::InvalidValue {
            what: "release manifest",
            reason: "missing coldRoot.publicKeyPath".to_owned(),
        })?;
    validate_airgap_path("coldRoot.publicKeyPath", pk_path)?;

    let artifacts = value
        .get("artifacts")
        .and_then(Value::as_array)
        .ok_or_else(|| OsError::InvalidValue {
            what: "release manifest",
            reason: "missing artifacts array".to_owned(),
        })?;
    if artifacts.is_empty() {
        return Err(OsError::InvalidValue {
            what: "release manifest",
            reason: "artifacts array is empty".to_owned(),
        });
    }
    for artifact in artifacts {
        verify_manifest_artifact(artifact, expected_checksums)?;
    }

    let nis2 = value
        .get("nis2ComplianceMatrix")
        .and_then(Value::as_array)
        .ok_or_else(|| OsError::InvalidValue {
            what: "release manifest",
            reason: "missing nis2ComplianceMatrix array".to_owned(),
        })?;
    if nis2.is_empty() {
        return Err(OsError::InvalidValue {
            what: "release manifest",
            reason: "nis2ComplianceMatrix must contain at least one row".to_owned(),
        });
    }

    Ok(artifacts.len())
}

fn verify_manifest_artifact(
    artifact: &Value,
    expected_checksums: &BTreeMap<String, ContentHash>,
) -> Result<(), OsError> {
    let obj = artifact.as_object().ok_or_else(|| OsError::InvalidValue {
        what: "release manifest",
        reason: "artifact entry must be an object".to_owned(),
    })?;
    let file_name =
        obj.get("fileName")
            .and_then(Value::as_str)
            .ok_or_else(|| OsError::InvalidValue {
                what: "release manifest",
                reason: "artifact missing fileName".to_owned(),
            })?;
    let sha512 =
        obj.get("sha512")
            .and_then(Value::as_str)
            .ok_or_else(|| OsError::InvalidValue {
                what: "release manifest",
                reason: format!("artifact `{file_name}` missing sha512"),
            })?;
    let download_path = obj
        .get("downloadPath")
        .and_then(Value::as_str)
        .ok_or_else(|| OsError::InvalidValue {
            what: "release manifest",
            reason: format!("artifact `{file_name}` missing downloadPath"),
        })?;
    validate_airgap_path("artifact.downloadPath", download_path)?;
    if !download_path.ends_with(&format!("/{file_name}")) {
        return Err(OsError::InvalidValue {
            what: "release manifest",
            reason: format!(
                "artifact `{file_name}` downloadPath `{download_path}` does not end with `/{file_name}`"
            ),
        });
    }
    let expected = expected_checksums
        .get(file_name)
        .ok_or_else(|| OsError::InvalidValue {
            what: "release manifest",
            reason: format!("artifact `{file_name}` is absent from {SHA512SUMS_FILE}"),
        })?;
    if sha512 != expected.to_string() {
        return Err(OsError::InvalidValue {
            what: "release manifest",
            reason: format!("artifact `{file_name}` sha512 mismatch against {SHA512SUMS_FILE}"),
        });
    }
    Ok(())
}

fn load_nis2_matrix(template_path: Option<&Path>) -> Result<Value, OsError> {
    if let Some(path) = template_path {
        let raw = read_bounded(path, MAX_RELEASE_MANIFEST_BYTES, "manifest template")?;
        let parsed: Value = serde_json::from_slice(&raw).map_err(|err| OsError::InvalidValue {
            what: "manifest template",
            reason: format!("invalid JSON: {err}"),
        })?;
        let matrix = parsed
            .get("nis2ComplianceMatrix")
            .filter(|v| v.as_array().is_some_and(|arr| !arr.is_empty()))
            .cloned()
            .ok_or_else(|| OsError::InvalidValue {
                what: "manifest template",
                reason: "missing non-empty nis2ComplianceMatrix array".to_owned(),
            })?;
        return Ok(matrix);
    }
    Ok(default_nis2_matrix())
}

fn default_nis2_matrix() -> Value {
    let rows = [
        (
            "vendor-access",
            "Vendor & subcontractor access control",
            "Contrôle des accès prestataires et éditeur",
            "zetik-assist inactive by default, outbound HTTPS 443 only, zero SSH, 3 isolated roles, client Kill Switch.",
            "zetik-assist inactif par défaut, HTTPS 443 sortant uniquement, zéro SSH, 3 niveaux de droits, Kill Switch client.",
            "Immutable local audit log of every support session with duration and accessed resources.",
            "Journalisation locale immuable de chaque session avec durée et ressources consultées.",
        ),
        (
            "pqc-transition",
            "Post-Quantum Cryptography transition (ANSSI / CNSA 2.0)",
            "Transition cryptographie post-quantique (ANSSI / CNSA 2.0)",
            "Hybrid TLS 1.3 (ML-KEM), composite signatures (Ed25519 + ML-DSA-65), and cold-root updates (Ed25519 + SLH-DSA-SHA2-256s).",
            "Hybridation TLS 1.3 (ML-KEM), signatures composites (Ed25519 + ML-DSA-65) et mises à jour (Ed25519 + SLH-DSA-SHA2-256s).",
            "Auditable cryptographic suite headers and automated 30-second IQ verification report.",
            "En-têtes de suites cryptographiques auditables et rapport automatique IQ en 30 secondes.",
        ),
        (
            "wan-continuity",
            "Business continuity during cyber incident / WAN outage",
            "Continuité d'activité en cas d'incident cyber / coupure WAN",
            "100% offline-autonomous zetik-edge nodes with local serial leases and Active/Passive HA cluster (< 500 ms failover).",
            "Nœuds zetik-edge 100 % autonomes hors-ligne avec baux de sérialisation locaux et cluster HA (< 500 ms).",
            "Physical WAN cable disconnection test with zero label loss on production lines.",
            "Test physique de débranchement fibre WAN sans aucune perte d'étiquette sur ligne.",
        ),
        (
            "it-ot-segmentation",
            "IT / OT network segmentation (IEC 62443)",
            "Segmentation réseau IT / OT (IEC 62443)",
            "Deployed in a buffer zone between the ERP VLAN and the shop-floor printer / PLC VLAN.",
            "Déploiement en zone tampon entre le VLAN ERP et le VLAN imprimantes / automates atelier.",
            "Zero direct network path required between the Internet, ERP, and thermal printers.",
            "Aucune communication directe requise entre Internet, ERP et imprimantes thermiques.",
        ),
        (
            "log-integrity",
            "Log traceability & cryptographic integrity",
            "Traçabilité et intégrité cryptographique des journaux",
            "Strict append-only SHA-512 chained print_ledger with real-time SIEM export (Syslog TLS / OpenTelemetry).",
            "Registre print_ledger append-only chaîné en SHA-512, exportable en temps réel vers le SIEM (Syslog TLS / OpenTelemetry).",
            "Built-in mathematical verifier proving zero deleted or altered rows.",
            "Vérificateur mathématique intégré prouvant l'absence de suppression ou d'altération.",
        ),
        (
            "supply-chain",
            "Software supply chain transparency",
            "Transparence de la chaîne d'approvisionnement logicielle",
            "Signed CycloneDX SBOM shipped with every release and auditable AGPL-3.0-only core.",
            "Livraison systématique d'un SBOM CycloneDX signé à chaque version et cœur AGPL-3.0-only auditable.",
            "Full source auditability, zero hidden cloud binaries, and offline SHA-512 + Cold Root verification.",
            "Auditabilité complète du code source, zéro binaire cloud opaque et vérification hors-ligne SHA-512 + Cold Root.",
        ),
    ];

    Value::Array(
        rows.into_iter()
            .map(
                |(id, req_en, req_fr, resp_en, resp_fr, proof_en, proof_fr)| {
                    let mut map = Map::new();
                    let _ = map.insert("id".to_owned(), Value::String(id.to_owned()));
                    let _ =
                        map.insert("requirementEn".to_owned(), Value::String(req_en.to_owned()));
                    let _ =
                        map.insert("requirementFr".to_owned(), Value::String(req_fr.to_owned()));
                    let _ = map.insert("responseEn".to_owned(), Value::String(resp_en.to_owned()));
                    let _ = map.insert("responseFr".to_owned(), Value::String(resp_fr.to_owned()));
                    let _ = map.insert("proofEn".to_owned(), Value::String(proof_en.to_owned()));
                    let _ = map.insert("proofFr".to_owned(), Value::String(proof_fr.to_owned()));
                    Value::Object(map)
                },
            )
            .collect(),
    )
}
