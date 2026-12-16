//! `.zdr` DR Snapshot Archive: a compressed state bundle sealed to the DR public key.
//!
//! Wire layout, in order (ADR-0011, same framing as `.zdiag`):
//!
//! 1. Magic [`ZDR_MAGIC`] (8 bytes).
//! 2. Suite byte `0x12` (X25519 + ML-KEM-1024 + AES-256-GCM).
//! 3. Header length as a big-endian `u32`.
//! 4. Cleartext canonical CBOR header ([`ZdrHeader`]).
//! 5. `HybridEnvelope` bytes sealed under `Domain::Envelope`.
//!
//! Every byte before the envelope is the AEAD associated data. The plaintext is
//! the DEFLATE-compressed canonical CBOR map
//! `{"database": bytes, "files": {path: bytes}, "format": 1}`; the header carries
//! its SHA-512 and the uncompressed length, which bounds decompression.

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read as _;
use std::path::Path;

use zetik_crypto::cbor::{CborValue, DecodeLimits, decode_canonical, encode_canonical};
use zetik_crypto::{CONTENT_HASH_LEN, Domain, HybridEnvelope, compute_content_hash};

use super::error::DrError;
use super::key::{DR_SUITE, DrPublicKey, DrRecoveryKey};
use crate::error::{OsError, io_context};
use crate::paths::validate_file_name;

/// Magic bytes that open every `.zdr` archive.
pub const ZDR_MAGIC: [u8; 8] = *b"ZTK\x01DR\x00\x00";

/// Header schema version written by this crate.
pub const ZDR_SCHEMA_VERSION: u64 = 1;

/// Largest accepted cleartext header, in bytes.
pub const MAX_ZDR_HEADER_BYTES: usize = 4 * 1024;

/// Largest accepted uncompressed state bundle, in bytes.
pub const MAX_ZDR_BUNDLE_BYTES: u64 = 1024 * 1024 * 1024;

/// Largest accepted compressed payload: the bundle cap plus DEFLATE worst-case growth.
pub const MAX_ZDR_PAYLOAD_BYTES: u64 =
    MAX_ZDR_BUNDLE_BYTES + MAX_ZDR_BUNDLE_BYTES / 1024 + 1024 * 1024;

/// Bytes before the CBOR header: magic, suite, and the `u32` header length.
const PREAMBLE_LEN: usize = ZDR_MAGIC.len() + 1 + 4;

/// Envelope bytes around the AEAD plaintext for suite `0x12`.
const ENVELOPE_OVERHEAD: usize = 1 + 32 + 1_568 + 12 + 16;

/// Largest accepted `.zdr` archive, in bytes; checked before any parsing.
pub const MAX_ZDR_ARCHIVE_BYTES: u64 = PREAMBLE_LEN as u64
    + MAX_ZDR_HEADER_BYTES as u64
    + ENVELOPE_OVERHEAD as u64
    + MAX_ZDR_PAYLOAD_BYTES;

/// Most path components in one bundle file path.
pub const MAX_DR_PATH_COMPONENTS: usize = 8;

/// Bundle payload format number.
const BUNDLE_FORMAT: u64 = 1;

/// Number of fields in a valid header map.
const HEADER_FIELDS: usize = 6;

/// Header nesting: one map of scalars.
const HEADER_MAX_DEPTH: usize = 2;

/// Bundle nesting: map, files map, leaves.
const BUNDLE_MAX_DEPTH: usize = 3;

/// DEFLATE level used when sealing.
const COMPRESSION_LEVEL: u8 = 6;

/// Size caps applied when opening an archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrLimits {
    /// Largest accepted archive, in bytes.
    pub max_archive_bytes: u64,
    /// Largest accepted uncompressed bundle, in bytes.
    pub max_bundle_bytes: u64,
}

impl DrLimits {
    /// The production caps: [`MAX_ZDR_ARCHIVE_BYTES`] and [`MAX_ZDR_BUNDLE_BYTES`].
    pub const DEFAULT: Self = Self {
        max_archive_bytes: MAX_ZDR_ARCHIVE_BYTES,
        max_bundle_bytes: MAX_ZDR_BUNDLE_BYTES,
    };
}

impl Default for DrLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Appliance state carried by a `.zdr` archive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrBundle {
    /// `VACUUM INTO` snapshot of the `EdgeStore` SQLite database.
    pub database: Vec<u8>,
    /// Other state files, keyed by `/`-separated path relative to the state root.
    pub files: BTreeMap<String, Vec<u8>>,
}

impl DrBundle {
    fn to_cbor_bytes(&self) -> Result<Vec<u8>, DrError> {
        let mut files = BTreeMap::new();
        for (path, bytes) in &self.files {
            validate_bundle_path(path)?;
            files.insert(path.clone(), CborValue::Bytes(bytes.clone()));
        }
        let mut map = BTreeMap::new();
        map.insert(
            "database".to_owned(),
            CborValue::Bytes(self.database.clone()),
        );
        map.insert("files".to_owned(), CborValue::Map(files));
        map.insert("format".to_owned(), CborValue::Unsigned(BUNDLE_FORMAT));
        Ok(encode_canonical(&CborValue::Map(map)))
    }

    fn from_cbor_bytes(bytes: &[u8]) -> Result<Self, DrError> {
        let limits = DecodeLimits::new(bytes.len(), BUNDLE_MAX_DEPTH);
        let value = decode_canonical(bytes, &limits)
            .map_err(|_| DrError::malformed("bundle is not canonical CBOR"))?;
        let map = value
            .as_map()
            .ok_or_else(|| DrError::malformed("bundle is not a CBOR map"))?;
        if map.len() != 3 || map.get("format").and_then(CborValue::as_u64) != Some(BUNDLE_FORMAT) {
            return Err(DrError::malformed("unsupported bundle format"));
        }
        let database = map
            .get("database")
            .and_then(CborValue::as_bytes)
            .ok_or_else(|| DrError::malformed("bundle database is missing"))?
            .to_vec();
        let entries = map
            .get("files")
            .and_then(CborValue::as_map)
            .ok_or_else(|| DrError::malformed("bundle files map is missing"))?;
        let mut files = BTreeMap::new();
        for (path, value) in entries {
            validate_bundle_path(path)?;
            let bytes = value
                .as_bytes()
                .ok_or_else(|| DrError::malformed("bundle file is not a byte string"))?;
            files.insert(path.clone(), bytes.to_vec());
        }
        Ok(Self { database, files })
    }
}

/// Checks a bundle path: 1 to [`MAX_DR_PATH_COMPONENTS`] allowlisted file names.
///
/// # Errors
///
/// Returns [`DrError::Os`] with [`OsError::InvalidName`] or
/// [`OsError::PathEscape`] when a component is empty, hidden, or not allowlisted.
pub fn validate_bundle_path(path: &str) -> Result<(), DrError> {
    let components: Vec<&str> = path.split('/').collect();
    if components.len() > MAX_DR_PATH_COMPONENTS {
        return Err(OsError::PathEscape {
            path: path.to_owned(),
        }
        .into());
    }
    for component in components {
        validate_file_name(component, &[])?;
    }
    Ok(())
}

/// Cleartext `.zdr` header, bound into the envelope as associated data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZdrHeader {
    /// Header schema version; [`ZDR_SCHEMA_VERSION`] for archives written here.
    pub schema_version: u64,
    /// Snapshot instant as an RFC 3339 UTC timestamp.
    pub created_at_utc: String,
    /// Zetik version of the appliance that took the snapshot.
    pub source_version: String,
    /// Key id of the DR public key the archive is sealed to.
    pub recovery_key_id: String,
    /// Length of the uncompressed bundle, in bytes.
    pub bundle_len: u64,
    /// SHA-512 of the compressed payload.
    pub payload_sha512: [u8; CONTENT_HASH_LEN],
}

impl ZdrHeader {
    fn to_cbor_bytes(&self) -> Vec<u8> {
        let mut map = BTreeMap::new();
        map.insert(
            "schema_version".to_owned(),
            CborValue::Unsigned(self.schema_version),
        );
        map.insert(
            "created_at_utc".to_owned(),
            CborValue::Text(self.created_at_utc.clone()),
        );
        map.insert(
            "source_version".to_owned(),
            CborValue::Text(self.source_version.clone()),
        );
        map.insert(
            "recovery_key_id".to_owned(),
            CborValue::Text(self.recovery_key_id.clone()),
        );
        map.insert(
            "bundle_len".to_owned(),
            CborValue::Unsigned(self.bundle_len),
        );
        map.insert(
            "payload_sha512".to_owned(),
            CborValue::Bytes(self.payload_sha512.to_vec()),
        );
        encode_canonical(&CborValue::Map(map))
    }

    fn from_cbor_bytes(bytes: &[u8]) -> Result<Self, DrError> {
        let limits = DecodeLimits::new(MAX_ZDR_HEADER_BYTES, HEADER_MAX_DEPTH);
        let value = decode_canonical(bytes, &limits)
            .map_err(|_| DrError::malformed("header is not canonical CBOR"))?;
        let map = value
            .as_map()
            .ok_or_else(|| DrError::malformed("header is not a CBOR map"))?;
        if map.len() != HEADER_FIELDS {
            return Err(DrError::malformed("header has unexpected fields"));
        }
        let unsigned = |key: &str| {
            map.get(key)
                .and_then(CborValue::as_u64)
                .ok_or_else(|| DrError::malformed(format!("header {key} is missing")))
        };
        let text = |key: &str| {
            map.get(key)
                .and_then(CborValue::as_text)
                .map(str::to_owned)
                .ok_or_else(|| DrError::malformed(format!("header {key} is missing")))
        };
        let schema_version = unsigned("schema_version")?;
        if schema_version != ZDR_SCHEMA_VERSION {
            return Err(DrError::malformed(format!(
                "unsupported schema version {schema_version}"
            )));
        }
        let payload_sha512 = map
            .get("payload_sha512")
            .and_then(CborValue::as_bytes)
            .and_then(|bytes| <[u8; CONTENT_HASH_LEN]>::try_from(bytes).ok())
            .ok_or_else(|| DrError::malformed("header payload_sha512 is not 64 bytes"))?;
        Ok(Self {
            schema_version,
            created_at_utc: text("created_at_utc")?,
            source_version: text("source_version")?,
            recovery_key_id: text("recovery_key_id")?,
            bundle_len: unsigned("bundle_len")?,
            payload_sha512,
        })
    }
}

/// Decrypted archive: its authenticated header and the state bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZdrContents {
    /// Authenticated header.
    pub header: ZdrHeader,
    /// Restored appliance state.
    pub bundle: DrBundle,
}

/// Compresses `bundle` and seals it into a `.zdr` archive for `public_key`.
///
/// # Errors
///
/// Returns [`DrError::Os`] for an unsafe bundle path or a bundle over
/// [`MAX_ZDR_BUNDLE_BYTES`], [`DrError::MalformedArchive`] when the header
/// exceeds its cap, and [`DrError::Crypto`] when sealing fails.
pub fn seal_zdr(
    bundle: &DrBundle,
    public_key: &DrPublicKey,
    created_at_unix_ms: i64,
    source_version: &str,
) -> Result<Vec<u8>, DrError> {
    let plain = bundle.to_cbor_bytes()?;
    let bundle_len = u64::try_from(plain.len()).unwrap_or(u64::MAX);
    if bundle_len > MAX_ZDR_BUNDLE_BYTES {
        return Err(too_large("DR state bundle", MAX_ZDR_BUNDLE_BYTES));
    }
    let payload = miniz_oxide::deflate::compress_to_vec(&plain, COMPRESSION_LEVEL);
    drop(plain);
    let header = ZdrHeader {
        schema_version: ZDR_SCHEMA_VERSION,
        created_at_utc: zetik_edge::format_unix_ms_rfc3339(created_at_unix_ms),
        source_version: source_version.to_owned(),
        recovery_key_id: public_key.key_id().to_owned(),
        bundle_len,
        payload_sha512: *compute_content_hash(&payload).as_bytes(),
    };
    let header_bytes = header.to_cbor_bytes();
    let header_len = u32::try_from(header_bytes.len())
        .ok()
        .filter(|_| header_bytes.len() <= MAX_ZDR_HEADER_BYTES)
        .ok_or_else(|| DrError::malformed("header exceeds its size cap"))?;
    let mut archive =
        Vec::with_capacity(PREAMBLE_LEN + header_bytes.len() + ENVELOPE_OVERHEAD + payload.len());
    archive.extend_from_slice(&ZDR_MAGIC);
    archive.push(DR_SUITE as u8);
    archive.extend_from_slice(&header_len.to_be_bytes());
    archive.extend_from_slice(&header_bytes);
    let envelope = public_key
        .encapsulation_key()
        .seal(Domain::Envelope, &archive, &payload)
        .map_err(|err| DrError::Crypto {
            reason: format!("sealing failed: {err}"),
        })?;
    archive.extend_from_slice(&envelope.to_bytes());
    Ok(archive)
}

/// Reads the cleartext header without decrypting the archive.
///
/// The header is not authenticated until [`open_zdr`] succeeds.
///
/// # Errors
///
/// Returns [`DrError::Os`] for an archive over [`MAX_ZDR_ARCHIVE_BYTES`], and
/// [`DrError::MalformedArchive`] when the framing or header is invalid.
pub fn read_zdr_header(archive: &[u8]) -> Result<ZdrHeader, DrError> {
    split_archive(archive, &DrLimits::DEFAULT).map(|(header, _)| header)
}

/// Decrypts and verifies an archive with the production [`DrLimits`].
///
/// # Errors
///
/// See [`open_zdr_with_limits`].
pub fn open_zdr(archive: &[u8], key: &DrRecoveryKey) -> Result<ZdrContents, DrError> {
    open_zdr_with_limits(archive, key, &DrLimits::DEFAULT)
}

/// Decrypts, verifies, and decompresses an archive under explicit size caps.
///
/// # Errors
///
/// Returns [`DrError::Os`] when the archive or its bundle exceeds `limits`,
/// [`DrError::MalformedArchive`] for bad framing, [`DrError::AuthenticationFailed`]
/// for a wrong key, wrong domain, or any changed byte, and
/// [`DrError::PayloadDigestMismatch`] when the payload does not match its header.
pub fn open_zdr_with_limits(
    archive: &[u8],
    key: &DrRecoveryKey,
    limits: &DrLimits,
) -> Result<ZdrContents, DrError> {
    let (header, envelope_start) = split_archive(archive, limits)?;
    if header.bundle_len > limits.max_bundle_bytes {
        return Err(too_large("DR state bundle", limits.max_bundle_bytes));
    }
    let (aad, envelope_bytes) = archive.split_at(envelope_start);
    let envelope = HybridEnvelope::from_bytes(envelope_bytes)
        .map_err(|_| DrError::malformed("envelope is not a valid hybrid envelope"))?;
    if envelope.suite() != DR_SUITE {
        return Err(DrError::malformed("envelope suite is not 0x12"));
    }
    let payload = key
        .decapsulation_key()
        .open(Domain::Envelope, aad, &envelope)
        .map_err(|_| DrError::AuthenticationFailed)?;
    if *compute_content_hash(&payload).as_bytes() != header.payload_sha512 {
        return Err(DrError::PayloadDigestMismatch);
    }
    let max = usize::try_from(header.bundle_len)
        .map_err(|_| too_large("DR state bundle", limits.max_bundle_bytes))?;
    let plain = miniz_oxide::inflate::decompress_to_vec_with_limit(&payload, max)
        .map_err(|_| DrError::malformed("payload does not inflate to its declared length"))?;
    drop(payload);
    if plain.len() != max {
        return Err(DrError::malformed(
            "payload does not inflate to its declared length",
        ));
    }
    let bundle = DrBundle::from_cbor_bytes(&plain)?;
    Ok(ZdrContents { header, bundle })
}

/// Reads a `.zdr` file, refusing symbolic links and files over the cap.
///
/// The size is checked from metadata before any byte is read.
///
/// # Errors
///
/// Returns [`DrError::Os`] with [`OsError::SymlinkRefused`],
/// [`OsError::InputTooLarge`], [`OsError::InvalidValue`] for a non-regular
/// file, or [`OsError::Io`] when the file cannot be read.
pub fn read_zdr_file(path: &Path) -> Result<Vec<u8>, DrError> {
    let context = || format!("reading {}", path.display());
    let meta = std::fs::symlink_metadata(path).map_err(io_context(context()))?;
    if meta.file_type().is_symlink() {
        return Err(OsError::SymlinkRefused {
            path: path.to_string_lossy().into_owned(),
        }
        .into());
    }
    if !meta.is_file() {
        return Err(OsError::InvalidValue {
            what: "DR archive",
            reason: format!("{} is not a regular file", path.display()),
        }
        .into());
    }
    if meta.len() > MAX_ZDR_ARCHIVE_BYTES {
        return Err(too_large("DR .zdr archive", MAX_ZDR_ARCHIVE_BYTES));
    }
    let file = File::open(path).map_err(io_context(context()))?;
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.take(MAX_ZDR_ARCHIVE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_context(context()))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_ZDR_ARCHIVE_BYTES {
        return Err(too_large("DR .zdr archive", MAX_ZDR_ARCHIVE_BYTES));
    }
    Ok(bytes)
}

fn too_large(what: &'static str, limit: u64) -> DrError {
    OsError::InputTooLarge { what, limit }.into()
}

/// Checks the framing and decodes the header; returns it with the envelope offset.
fn split_archive(archive: &[u8], limits: &DrLimits) -> Result<(ZdrHeader, usize), DrError> {
    if u64::try_from(archive.len()).unwrap_or(u64::MAX) > limits.max_archive_bytes {
        return Err(too_large("DR .zdr archive", limits.max_archive_bytes));
    }
    let Some((preamble, rest)) = archive.split_first_chunk::<PREAMBLE_LEN>() else {
        return Err(DrError::malformed("archive is shorter than its preamble"));
    };
    if preamble[..ZDR_MAGIC.len()] != ZDR_MAGIC {
        return Err(DrError::malformed("bad magic"));
    }
    if preamble[ZDR_MAGIC.len()] != DR_SUITE as u8 {
        return Err(DrError::malformed("suite byte is not 0x12"));
    }
    let declared = u32::from_be_bytes([preamble[9], preamble[10], preamble[11], preamble[12]]);
    let header_len = usize::try_from(declared)
        .ok()
        .filter(|len| *len <= MAX_ZDR_HEADER_BYTES)
        .ok_or_else(|| DrError::malformed("declared header length exceeds its cap"))?;
    let header_bytes = rest
        .get(..header_len)
        .ok_or_else(|| DrError::malformed("archive ends inside its header"))?;
    let header = ZdrHeader::from_cbor_bytes(header_bytes)?;
    Ok((header, PREAMBLE_LEN + header_len))
}
