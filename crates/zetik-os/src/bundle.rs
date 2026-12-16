//! Cold Root signed `.zos` OS Update Bundles: wire codec and fail-closed verifier.
//!
//! Wire form, all integers big-endian:
//!
//! ```text
//! magic (8) | suite_id (1) | manifest_len (u32) | manifest_cbor
//!           | signature_len (u32) | composite_signature
//!           | rootfs_len (u64) | rootfs_zstd
//!           | verity_len (u64) | verity_zstd
//!           | uki_len (u64) | uki_zstd
//! ```
//!
//! The composite `Ed25519 + SLH-DSA-SHA2-256s` signature covers
//! `magic || suite_id || manifest_cbor` under [`Domain::ColdRelease`]. The
//! manifest pins the `SHA-512` of every decompressed payload, so the signature
//! transitively covers the rootfs image, the `dm-verity` hash tree, and the UKI.
//! A format 2 manifest, the one [`seal_zos`] writes, also pins the `SHA-512` of
//! every compressed stream, so the signature covers every byte of the file and
//! a re-encoded or padded stream fails even when it decodes to the same image.
//! Format 1 manifests, without those digests, still verify.

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use ruzstd::decoding::StreamingDecoder;
use ruzstd::encoding::{CompressionLevel, compress_to_vec};
use zetik_crypto::cbor::{CborValue, DecodeLimits, decode_canonical, encode_canonical};
use zetik_crypto::{
    CONTENT_HASH_LEN, CompositeSignature, CompositeSigningKey, CompositeVerifyingKey, ContentHash,
    ContentHasher, Domain, SuiteId, compute_content_hash,
};

use crate::error::{OsError, io_context};
use crate::paths::confine_path;

/// Eight-byte magic header that opens every `.zos` bundle.
pub const ZOS_MAGIC: [u8; 8] = *b"ZTK\x01OS\x00\x00";

/// Product name every `.zos` manifest must carry.
pub const ZOS_PRODUCT: &str = "zetik-os";

/// Largest accepted `.zos` file, in bytes (2 GiB), checked before reading.
pub const MAX_ZOS_BUNDLE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Largest accepted canonical CBOR manifest, in bytes.
pub const MAX_ZOS_MANIFEST_BYTES: u32 = 16 * 1024;

/// Largest accepted composite signature field, in bytes.
pub const MAX_ZOS_SIGNATURE_BYTES: u32 = 64 * 1024;

/// Largest accepted decompressed Unified Kernel Image, in bytes (256 MiB).
pub const MAX_ZOS_UKI_BYTES: u64 = 256 * 1024 * 1024;

/// Largest Zstandard window the decoder allocates, in bytes (32 MiB).
pub const MAX_ZOS_WINDOW_BYTES: u64 = 32 * 1024 * 1024;

const ZOS_SUITE: SuiteId = SuiteId::Ed25519SlhDsaSha2_256s;
const MAX_VERSION_BYTES: usize = 64;
const MIN_VERITY_ROOTHASH_BYTES: usize = 32;
const MAX_VERITY_ROOTHASH_BYTES: usize = 64;
const COPY_CHUNK: usize = 64 * 1024;
const MANIFEST_FIELDS: [&str; 10] = [
    "arch",
    "edition",
    "min_schema_version",
    "product",
    "rootfs_sha512",
    "uki_sha512",
    "verity_roothash",
    "verity_sha512",
    "version",
    "zos_format",
];
/// Fields a format 2 manifest adds, in [`ZosPayload::ALL`] order.
const ZSTD_DIGEST_FIELDS: [&str; 3] = [
    "rootfs_zstd_sha512",
    "verity_zstd_sha512",
    "uki_zstd_sha512",
];
/// Format without compressed-stream digests.
const ZOS_FORMAT_V1: u64 = 1;
/// Format whose manifest also pins every compressed stream.
const ZOS_FORMAT_V2: u64 = 2;

/// CPU architecture an OS image is built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OsArch {
    /// 64-bit x86 with UEFI firmware.
    X86_64,
    /// 64-bit Arm with EBBR firmware.
    Aarch64,
}

impl OsArch {
    /// Returns the stable token written in manifests.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::X86_64 => "x86_64",
            Self::Aarch64 => "aarch64",
        }
    }

    /// Parses a token produced by [`OsArch::as_str`].
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "x86_64" => Some(Self::X86_64),
            "aarch64" => Some(Self::Aarch64),
            _ => None,
        }
    }

    /// Returns the architecture this binary was compiled for, if supported.
    #[must_use]
    pub const fn current() -> Option<Self> {
        if cfg!(target_arch = "x86_64") {
            Some(Self::X86_64)
        } else if cfg!(target_arch = "aarch64") {
            Some(Self::Aarch64)
        } else {
            None
        }
    }
}

impl fmt::Display for OsArch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Appliance software edition bundled in an OS image.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OsEdition {
    /// Community edition (`AGPL-3.0-only`) bundling `zetik-edge`.
    #[default]
    Community,
    /// Enterprise edition (Commercial) bundling `zetik-edge-enterprise`.
    Enterprise,
}

impl OsEdition {
    /// Returns the stable token written in manifests and artifact names.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Community => "community",
            Self::Enterprise => "enterprise",
        }
    }

    /// Parses a token produced by [`OsEdition::as_str`].
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "community" => Some(Self::Community),
            "enterprise" => Some(Self::Enterprise),
            _ => None,
        }
    }

    /// Returns the edge daemon binary name bundled in this edition.
    #[must_use]
    pub const fn edge_binary(self) -> &'static str {
        match self {
            Self::Community => "zetik-edge",
            Self::Enterprise => "zetik-edge-enterprise",
        }
    }
}

impl fmt::Display for OsEdition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One of the three payload streams of a `.zos` bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ZosPayload {
    /// The read-only root filesystem image.
    Rootfs,
    /// The `dm-verity` hash tree of the root filesystem.
    Verity,
    /// The Unified Kernel Image booted from the ESP.
    Uki,
}

impl ZosPayload {
    /// Every payload, in wire order.
    pub const ALL: [Self; 3] = [Self::Rootfs, Self::Verity, Self::Uki];

    /// Returns the stable payload name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rootfs => "rootfs",
            Self::Verity => "verity",
            Self::Uki => "uki",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Rootfs => 0,
            Self::Verity => 1,
            Self::Uki => 2,
        }
    }
}

impl fmt::Display for ZosPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why an OS Update Bundle was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum BundleRejection {
    /// The file does not start with [`ZOS_MAGIC`].
    BadMagic,
    /// The suite byte is not `Ed25519SlhDsaSha2_256s` (`0x03`).
    UnsupportedSuite(u8),
    /// The trusted root key is not a Cold Root `Ed25519SlhDsaSha2_256s` key.
    RootKeySuite,
    /// The path does not name a regular file.
    NotRegularFile,
    /// Lengths or trailing bytes do not match the wire layout.
    Framing(String),
    /// A signature component failed, or the wrong domain or key signed it.
    Signature,
    /// The manifest is not the canonical CBOR this verifier expects.
    Manifest(String),
    /// The manifest names another product.
    WrongProduct(String),
    /// The image targets another CPU architecture.
    ArchMismatch {
        /// Architecture of this appliance.
        expected: OsArch,
        /// Architecture named by the manifest.
        found: OsArch,
    },
    /// The image targets another appliance edition.
    EditionMismatch {
        /// Edition of this appliance.
        expected: OsEdition,
        /// Edition named by the manifest.
        found: OsEdition,
    },
    /// A payload, compressed or decompressed, does not match its manifest `SHA-512`.
    PayloadDigest(ZosPayload),
    /// A payload stream is not a single valid Zstandard frame.
    PayloadCorrupt {
        /// The payload that failed to decode.
        payload: ZosPayload,
        /// Decoder diagnostic.
        reason: String,
    },
    /// The appliance database is older than the release supports.
    SchemaTooOld {
        /// Minimum schema version named by the manifest.
        required: u32,
        /// Schema version of the appliance database.
        found: u32,
    },
    /// The release is not newer than the running one (downgrade or replay).
    NotNewer {
        /// Version of the running release.
        running: String,
        /// Version named by the manifest.
        offered: String,
    },
}

impl fmt::Display for BundleRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadMagic => f.write_str("bad magic header"),
            Self::UnsupportedSuite(byte) => write!(f, "unsupported signature suite 0x{byte:02x}"),
            Self::RootKeySuite => f.write_str("trusted root key is not a Cold Root key"),
            Self::NotRegularFile => f.write_str("bundle path is not a regular file"),
            Self::Framing(reason) => write!(f, "malformed framing: {reason}"),
            Self::Signature => f.write_str("Cold Root signature verification failed"),
            Self::Manifest(reason) => write!(f, "malformed manifest: {reason}"),
            Self::WrongProduct(product) => write!(f, "manifest names product `{product}`"),
            Self::ArchMismatch { expected, found } => {
                write!(f, "image targets {found}, appliance is {expected}")
            }
            Self::EditionMismatch { expected, found } => {
                write!(f, "image targets {found} edition, appliance is {expected}")
            }
            Self::PayloadDigest(payload) => write!(f, "{payload} SHA-512 mismatch"),
            Self::PayloadCorrupt { payload, reason } => {
                write!(f, "{payload} stream is corrupt: {reason}")
            }
            Self::SchemaTooOld { required, found } => write!(
                f,
                "database schema {found} is older than the required {required}"
            ),
            Self::NotNewer { running, offered } => write!(
                f,
                "release {offered} is not newer than the running {running}"
            ),
        }
    }
}

/// Signed description of one OS release carried by a `.zos` bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsUpdateManifest {
    /// Product name; always [`ZOS_PRODUCT`].
    pub product: String,
    /// Release version, also used in the boot entry name.
    pub version: String,
    /// Target CPU architecture.
    pub arch: OsArch,
    /// Target appliance edition (`community` or `enterprise`).
    pub edition: OsEdition,
    /// `SHA-512` of the decompressed root filesystem image.
    pub rootfs_sha512: ContentHash,
    /// `dm-verity` root hash passed to the kernel command line.
    pub verity_roothash: Vec<u8>,
    /// `SHA-512` of the decompressed `dm-verity` hash tree.
    pub verity_sha512: ContentHash,
    /// `SHA-512` of the decompressed Unified Kernel Image.
    pub uki_sha512: ContentHash,
    /// Oldest `zetik-edge` database schema this release can migrate from.
    pub min_schema_version: u32,
    /// `SHA-512` of each Zstandard stream as framed, in [`ZosPayload::ALL`] order.
    ///
    /// [`seal_zos`] fills it in and writes a format 2 manifest. `None` is a
    /// format 1 manifest, whose compressed bytes the signature does not cover.
    pub zstd_sha512: Option<[ContentHash; 3]>,
}

impl OsUpdateManifest {
    /// Builds a manifest whose digests match `payloads`.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::BundleRejected`] when the version or root hash is invalid.
    pub fn for_payloads(
        version: impl Into<String>,
        arch: OsArch,
        verity_roothash: Vec<u8>,
        min_schema_version: u32,
        payloads: &ZosPayloads<'_>,
    ) -> Result<Self, OsError> {
        let manifest = Self {
            product: ZOS_PRODUCT.to_owned(),
            version: version.into(),
            arch,
            edition: OsEdition::Community,
            rootfs_sha512: compute_content_hash(payloads.rootfs),
            verity_roothash,
            verity_sha512: compute_content_hash(payloads.verity),
            uki_sha512: compute_content_hash(payloads.uki),
            min_schema_version,
            zstd_sha512: None,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    /// Sets the appliance edition recorded in this manifest.
    #[must_use]
    pub const fn with_edition(mut self, edition: OsEdition) -> Self {
        self.edition = edition;
        self
    }

    /// Returns the `SHA-512` the manifest pins for `payload`.
    #[must_use]
    pub fn digest(&self, payload: ZosPayload) -> &ContentHash {
        match payload {
            ZosPayload::Rootfs => &self.rootfs_sha512,
            ZosPayload::Verity => &self.verity_sha512,
            ZosPayload::Uki => &self.uki_sha512,
        }
    }

    /// Returns the `SHA-512` pinned for the compressed `payload` stream, if any.
    #[must_use]
    pub fn zstd_digest(&self, payload: ZosPayload) -> Option<&ContentHash> {
        self.zstd_sha512
            .as_ref()
            .map(|digests| &digests[payload.index()])
    }

    /// Encodes the manifest as canonical RFC 8949 CBOR.
    ///
    /// A manifest with [`OsUpdateManifest::zstd_sha512`] set encodes as format
    /// 2; one without encodes as format 1.
    #[must_use]
    pub fn to_cbor(&self) -> Vec<u8> {
        let mut map = BTreeMap::new();
        let format = if self.zstd_sha512.is_some() {
            ZOS_FORMAT_V2
        } else {
            ZOS_FORMAT_V1
        };
        let _ = map.insert("zos_format".to_owned(), CborValue::Unsigned(format));
        if let Some(digests) = &self.zstd_sha512 {
            for (key, digest) in ZSTD_DIGEST_FIELDS.iter().zip(digests) {
                let _ = map.insert(
                    (*key).to_owned(),
                    CborValue::Bytes(digest.as_bytes().to_vec()),
                );
            }
        }
        let _ = map.insert("product".to_owned(), CborValue::Text(self.product.clone()));
        let _ = map.insert("version".to_owned(), CborValue::Text(self.version.clone()));
        let _ = map.insert(
            "arch".to_owned(),
            CborValue::Text(self.arch.as_str().to_owned()),
        );
        let _ = map.insert(
            "edition".to_owned(),
            CborValue::Text(self.edition.as_str().to_owned()),
        );
        let _ = map.insert(
            "rootfs_sha512".to_owned(),
            CborValue::Bytes(self.rootfs_sha512.as_bytes().to_vec()),
        );
        let _ = map.insert(
            "verity_roothash".to_owned(),
            CborValue::Bytes(self.verity_roothash.clone()),
        );
        let _ = map.insert(
            "verity_sha512".to_owned(),
            CborValue::Bytes(self.verity_sha512.as_bytes().to_vec()),
        );
        let _ = map.insert(
            "uki_sha512".to_owned(),
            CborValue::Bytes(self.uki_sha512.as_bytes().to_vec()),
        );
        let _ = map.insert(
            "min_schema_version".to_owned(),
            CborValue::Unsigned(u64::from(self.min_schema_version)),
        );
        encode_canonical(&CborValue::Map(map))
    }

    /// Decodes and validates a canonical CBOR manifest.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::BundleRejected`] for non-canonical CBOR, unknown or
    /// missing fields, or out-of-range values.
    pub fn from_cbor(bytes: &[u8]) -> Result<Self, OsError> {
        let limits = DecodeLimits::new(
            usize::try_from(MAX_ZOS_MANIFEST_BYTES).unwrap_or(usize::MAX),
            4,
        );
        let value = decode_canonical(bytes, &limits)
            .map_err(|err| manifest_error(format!("not canonical CBOR: {err}")))?;
        let map = value
            .as_map()
            .ok_or_else(|| manifest_error("top level is not a map".to_owned()))?;
        let format = unsigned(map, "zos_format")?;
        let known = |key: &str| {
            MANIFEST_FIELDS.contains(&key)
                || (format == ZOS_FORMAT_V2 && ZSTD_DIGEST_FIELDS.contains(&key))
        };
        if let Some(unknown) = map.keys().find(|k| !known(k.as_str())) {
            return Err(manifest_error(format!("unknown field `{unknown}`")));
        }
        let zstd_sha512 = match format {
            ZOS_FORMAT_V1 => None,
            ZOS_FORMAT_V2 => Some([
                digest(map, ZSTD_DIGEST_FIELDS[0])?,
                digest(map, ZSTD_DIGEST_FIELDS[1])?,
                digest(map, ZSTD_DIGEST_FIELDS[2])?,
            ]),
            other => return Err(manifest_error(format!("unsupported zos_format {other}"))),
        };
        let arch_token = text(map, "arch")?;
        let arch = OsArch::parse(arch_token)
            .ok_or_else(|| manifest_error(format!("unknown arch `{arch_token}`")))?;
        let edition = if map.contains_key("edition") {
            let edition_token = text(map, "edition")?;
            OsEdition::parse(edition_token)
                .ok_or_else(|| manifest_error(format!("unknown edition `{edition_token}`")))?
        } else {
            OsEdition::Community
        };
        let manifest = Self {
            product: text(map, "product")?.to_owned(),
            version: text(map, "version")?.to_owned(),
            arch,
            edition,
            rootfs_sha512: digest(map, "rootfs_sha512")?,
            verity_roothash: bytes_field(map, "verity_roothash")?.to_vec(),
            verity_sha512: digest(map, "verity_sha512")?,
            uki_sha512: digest(map, "uki_sha512")?,
            min_schema_version: u32::try_from(unsigned(map, "min_schema_version")?)
                .map_err(|_| manifest_error("min_schema_version out of range".to_owned()))?,
            zstd_sha512,
        };
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<(), OsError> {
        if self.product != ZOS_PRODUCT {
            return Err(OsError::BundleRejected {
                reason: BundleRejection::WrongProduct(self.product.clone()),
            });
        }
        let version_ok = !self.version.is_empty()
            && self.version.len() <= MAX_VERSION_BYTES
            && self
                .version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        if !version_ok {
            return Err(manifest_error(format!(
                "version `{}` must be 1-64 bytes of [A-Za-z0-9._-]",
                self.version
            )));
        }
        if !(MIN_VERITY_ROOTHASH_BYTES..=MAX_VERITY_ROOTHASH_BYTES)
            .contains(&self.verity_roothash.len())
        {
            return Err(manifest_error(
                "verity_roothash must be 32 to 64 bytes".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Decompressed payloads handed to [`seal_zos`].
#[derive(Debug, Clone, Copy)]
pub struct ZosPayloads<'a> {
    /// Root filesystem image.
    pub rootfs: &'a [u8],
    /// `dm-verity` hash tree.
    pub verity: &'a [u8],
    /// Unified Kernel Image.
    pub uki: &'a [u8],
}

/// Signs `manifest` with the Cold Root `key` and frames it with `payloads`.
///
/// The decompressed digests are signed as given, without checking them against
/// `payloads`; build the manifest with [`OsUpdateManifest::for_payloads`] for a
/// consistent bundle. The compressed-stream digests are always computed here
/// and replace any [`OsUpdateManifest::zstd_sha512`] given, so the bundle is
/// format 2.
///
/// # Errors
///
/// Returns [`OsError::BundleRejected`] when `key` is not a Cold Root key or
/// signing fails.
pub fn seal_zos(
    manifest: &OsUpdateManifest,
    payloads: &ZosPayloads<'_>,
    key: &CompositeSigningKey,
) -> Result<Vec<u8>, OsError> {
    if key.suite() != ZOS_SUITE {
        return Err(OsError::BundleRejected {
            reason: BundleRejection::RootKeySuite,
        });
    }
    let streams = [payloads.rootfs, payloads.verity, payloads.uki]
        .map(|raw| compress_to_vec(raw, CompressionLevel::Fastest));
    let mut manifest = manifest.clone();
    manifest.zstd_sha512 = Some([
        compute_content_hash(&streams[0]),
        compute_content_hash(&streams[1]),
        compute_content_hash(&streams[2]),
    ]);
    let manifest_cbor = manifest.to_cbor();
    let signature = key
        .sign(Domain::ColdRelease, signed_message(&manifest_cbor))
        .map_err(|_| OsError::BundleRejected {
            reason: BundleRejection::Signature,
        })?
        .to_bytes();
    let mut out = Vec::new();
    out.extend_from_slice(&ZOS_MAGIC);
    out.push(ZOS_SUITE.as_byte());
    out.extend_from_slice(&len_u32(manifest_cbor.len())?.to_be_bytes());
    out.extend_from_slice(&manifest_cbor);
    out.extend_from_slice(&len_u32(signature.len())?.to_be_bytes());
    out.extend_from_slice(&signature);
    for compressed in &streams {
        let len = u64::try_from(compressed.len()).unwrap_or(u64::MAX);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(compressed);
    }
    Ok(out)
}

/// Decompressed size caps applied while a bundle is verified and written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZosLimits {
    /// Largest root filesystem image, usually the slot partition capacity.
    pub rootfs_bytes: u64,
    /// Largest `dm-verity` hash tree, usually the verity partition capacity.
    pub verity_bytes: u64,
    /// Largest Unified Kernel Image.
    pub uki_bytes: u64,
}

impl ZosLimits {
    fn cap(&self, payload: ZosPayload) -> u64 {
        match payload {
            ZosPayload::Rootfs => self.rootfs_bytes,
            ZosPayload::Verity => self.verity_bytes,
            ZosPayload::Uki => self.uki_bytes,
        }
    }
}

/// Fail-closed `.zos` verifier pinned to a Cold Root key, architecture, and edition.
#[derive(Debug, Clone)]
pub struct ZosVerifier {
    root: CompositeVerifyingKey,
    arch: OsArch,
    edition: OsEdition,
    limits: ZosLimits,
}

impl ZosVerifier {
    /// Creates a verifier trusting `root` for appliances of `arch`.
    #[must_use]
    pub fn new(root: CompositeVerifyingKey, arch: OsArch, limits: ZosLimits) -> Self {
        Self {
            root,
            arch,
            edition: OsEdition::Community,
            limits,
        }
    }

    /// Pins the verifier to accept bundles for `edition` only.
    #[must_use]
    pub const fn with_edition(mut self, edition: OsEdition) -> Self {
        self.edition = edition;
        self
    }

    /// Opens `name` under `inbox` and verifies the whole bundle.
    ///
    /// Checks, in order: the confined path and regular-file type, the file size
    /// cap, magic, suite, framing, both signature components under
    /// [`Domain::ColdRelease`], the manifest, the architecture, and then the
    /// `SHA-512` of every decompressed payload within [`ZosLimits`]. Nothing
    /// is written anywhere.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::PathEscape`] or [`OsError::SymlinkRefused`] for an
    /// unsafe path, [`OsError::InputTooLarge`] past a byte cap,
    /// [`OsError::BundleRejected`] for any verification failure, or
    /// [`OsError::Io`] when the file cannot be read.
    pub fn verify(&self, inbox: &Path, name: &Path) -> Result<VerifiedZos, OsError> {
        let path = confine_path(inbox, name)?;
        let (mut file, file_len) = open_bundle_file(&path)?;
        let (manifest, spans) = self.read_header(&mut file, file_len)?;
        let mut verified = VerifiedZos {
            file,
            manifest,
            spans,
            limits: self.limits,
        };
        for payload in ZosPayload::ALL {
            verified.write_payload(payload, &mut io::sink())?;
        }
        Ok(verified)
    }

    fn read_header(
        &self,
        file: &mut File,
        file_len: u64,
    ) -> Result<(OsUpdateManifest, [PayloadSpan; 3]), OsError> {
        let mut magic = [0_u8; 9];
        read_exact(file, &mut magic, "header")?;
        if magic[..8] != ZOS_MAGIC {
            return Err(rejected(BundleRejection::BadMagic));
        }
        if magic[8] != ZOS_SUITE.as_byte() {
            return Err(rejected(BundleRejection::UnsupportedSuite(magic[8])));
        }
        if self.root.suite() != ZOS_SUITE {
            return Err(rejected(BundleRejection::RootKeySuite));
        }
        let manifest_len = read_u32(file, "manifest length")?;
        if manifest_len > MAX_ZOS_MANIFEST_BYTES {
            return Err(OsError::InputTooLarge {
                what: ".zos manifest",
                limit: u64::from(MAX_ZOS_MANIFEST_BYTES),
            });
        }
        let mut manifest_cbor = vec![0_u8; usize::try_from(manifest_len).unwrap_or(0)];
        read_exact(file, &mut manifest_cbor, "manifest")?;
        let signature_len = read_u32(file, "signature length")?;
        if signature_len > MAX_ZOS_SIGNATURE_BYTES {
            return Err(OsError::InputTooLarge {
                what: ".zos signature",
                limit: u64::from(MAX_ZOS_SIGNATURE_BYTES),
            });
        }
        let mut signature = vec![0_u8; usize::try_from(signature_len).unwrap_or(0)];
        read_exact(file, &mut signature, "signature")?;
        let signature = CompositeSignature::from_bytes(&signature)
            .map_err(|_| rejected(BundleRejection::Signature))?;
        self.root
            .verify(
                Domain::ColdRelease,
                signed_message(&manifest_cbor),
                &signature,
            )
            .map_err(|_| rejected(BundleRejection::Signature))?;

        let manifest = OsUpdateManifest::from_cbor(&manifest_cbor)?;
        if manifest.arch != self.arch {
            return Err(rejected(BundleRejection::ArchMismatch {
                expected: self.arch,
                found: manifest.arch,
            }));
        }
        if manifest.edition != self.edition {
            return Err(rejected(BundleRejection::EditionMismatch {
                expected: self.edition,
                found: manifest.edition,
            }));
        }

        let mut offset = 9 + 4 + u64::from(manifest_len) + 4 + u64::from(signature_len);
        let mut spans = [PayloadSpan::default(); 3];
        for span in &mut spans {
            let len = read_u64(file, "payload length")?;
            let start = offset + 8;
            let end = start
                .checked_add(len)
                .filter(|end| *end <= file_len)
                .ok_or_else(|| framing("payload runs past the end of the file"))?;
            *span = PayloadSpan { start, len };
            offset = end;
            let _ = file
                .seek(SeekFrom::Start(end))
                .map_err(io_context("seeking .zos payload"))?;
        }
        if offset != file_len {
            return Err(framing("trailing bytes after the UKI payload"));
        }
        Ok((manifest, spans))
    }
}

/// Parses the unverified manifest header of a `.zos` bundle under `inbox`.
///
/// Use this only to discover a bundle's declared architecture and edition
/// before running [`ZosVerifier::verify`]; the signature is not checked.
///
/// # Errors
///
/// Returns [`OsError::PathEscape`] or [`OsError::SymlinkRefused`] for an
/// unsafe path, [`OsError::InputTooLarge`] past a byte cap,
/// [`OsError::BundleRejected`] for malformed headers, or [`OsError::Io`] on
/// read failure.
pub fn inspect_zos_manifest(inbox: &Path, name: &Path) -> Result<OsUpdateManifest, OsError> {
    let path = confine_path(inbox, name)?;
    let (mut file, _file_len) = open_bundle_file(&path)?;
    let manifest_cbor = read_unverified_manifest_cbor(&mut file)?;
    OsUpdateManifest::from_cbor(&manifest_cbor)
}

/// Verifies every payload digest in a `.zos` bundle and re-signs it with `key`.
///
/// Every decompressed and compressed payload stream is checked against the
/// canonical CBOR manifest before signing, so corrupted payloads are never
/// blind-signed. The re-sealed bundle is streamed to a sibling temporary file
/// and atomically renamed into place.
///
/// # Errors
///
/// Returns [`OsError::PathEscape`] or [`OsError::SymlinkRefused`] for an
/// unsafe path, [`OsError::InputTooLarge`] past a byte cap,
/// [`OsError::BundleRejected`] for wrong key suite, framing, or payload digest
/// mismatch, or [`OsError::Io`] on read/write failure.
pub fn reseal_zos_file(
    inbox: &Path,
    name: &Path,
    key: &CompositeSigningKey,
    limits: ZosLimits,
) -> Result<OsUpdateManifest, OsError> {
    if key.suite() != ZOS_SUITE {
        return Err(OsError::BundleRejected {
            reason: BundleRejection::RootKeySuite,
        });
    }
    let path = confine_path(inbox, name)?;
    let (mut file, file_len) = open_bundle_file(&path)?;
    let manifest_cbor = read_unverified_manifest_cbor(&mut file)?;
    let signature_len = read_u32(&mut file, "signature length")?;
    if signature_len > MAX_ZOS_SIGNATURE_BYTES {
        return Err(OsError::InputTooLarge {
            what: ".zos signature",
            limit: u64::from(MAX_ZOS_SIGNATURE_BYTES),
        });
    }
    let _ = file
        .seek(SeekFrom::Current(i64::from(signature_len)))
        .map_err(io_context("seeking past existing .zos signature"))?;

    let manifest = OsUpdateManifest::from_cbor(&manifest_cbor)?;
    let mut offset = 9
        + 4
        + u64::try_from(manifest_cbor.len()).unwrap_or(u64::MAX)
        + 4
        + u64::from(signature_len);
    let mut spans = [PayloadSpan::default(); 3];
    for span in &mut spans {
        let len = read_u64(&mut file, "payload length")?;
        let start = offset + 8;
        let end = start
            .checked_add(len)
            .filter(|end| *end <= file_len)
            .ok_or_else(|| framing("payload runs past the end of the file"))?;
        *span = PayloadSpan { start, len };
        offset = end;
        let _ = file
            .seek(SeekFrom::Start(end))
            .map_err(io_context("seeking .zos payload"))?;
    }
    if offset != file_len {
        return Err(framing("trailing bytes after the UKI payload"));
    }

    let mut verified = VerifiedZos {
        file,
        manifest: manifest.clone(),
        spans,
        limits,
    };
    for payload in ZosPayload::ALL {
        verified.write_payload(payload, &mut io::sink())?;
    }

    let new_signature = key
        .sign(Domain::ColdRelease, signed_message(&manifest_cbor))
        .map_err(|_| OsError::BundleRejected {
            reason: BundleRejection::Signature,
        })?
        .to_bytes();

    write_resealed_zos(&path, &manifest_cbor, &new_signature, spans, &mut verified)?;
    Ok(manifest)
}

fn write_resealed_zos(
    path: &Path,
    manifest_cbor: &[u8],
    new_signature: &[u8],
    spans: [PayloadSpan; 3],
    verified: &mut VerifiedZos,
) -> Result<(), OsError> {
    let file_name = path
        .file_name()
        .ok_or_else(|| OsError::PathEscape {
            path: path.to_string_lossy().into_owned(),
        })?
        .to_string_lossy();
    let temp = path.with_file_name(format!(".{file_name}.reseal.tmp"));
    let write_ctx = || format!("writing re-sealed {}", path.display());
    match std::fs::remove_file(&temp) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(io_context(write_ctx())(err)),
    }
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(io_context(write_ctx()))?;

    let write_result: Result<(), OsError> = (|| {
        out.write_all(&ZOS_MAGIC).map_err(io_context(write_ctx()))?;
        out.write_all(&[ZOS_SUITE.as_byte()])
            .map_err(io_context(write_ctx()))?;
        out.write_all(&len_u32(manifest_cbor.len())?.to_be_bytes())
            .map_err(io_context(write_ctx()))?;
        out.write_all(manifest_cbor)
            .map_err(io_context(write_ctx()))?;
        out.write_all(&len_u32(new_signature.len())?.to_be_bytes())
            .map_err(io_context(write_ctx()))?;
        out.write_all(new_signature)
            .map_err(io_context(write_ctx()))?;
        for span in spans {
            out.write_all(&span.len.to_be_bytes())
                .map_err(io_context(write_ctx()))?;
            let _ = verified
                .file
                .seek(SeekFrom::Start(span.start))
                .map_err(io_context("seeking .zos payload for copy"))?;
            let copied = io::copy(&mut (&verified.file).take(span.len), &mut out)
                .map_err(io_context(write_ctx()))?;
            if copied != span.len {
                return Err(framing("short read while copying .zos payload"));
            }
        }
        out.sync_all().map_err(io_context(write_ctx()))?;
        Ok(())
    })();

    if let Err(err) = write_result {
        drop(out);
        let _ = std::fs::remove_file(&temp);
        return Err(err);
    }
    drop(out);
    std::fs::rename(&temp, path).map_err(io_context(write_ctx()))?;
    Ok(())
}

fn read_unverified_manifest_cbor(file: &mut File) -> Result<Vec<u8>, OsError> {
    let mut magic = [0_u8; 9];
    read_exact(file, &mut magic, "header")?;
    if magic[..8] != ZOS_MAGIC {
        return Err(rejected(BundleRejection::BadMagic));
    }
    if magic[8] != ZOS_SUITE.as_byte() {
        return Err(rejected(BundleRejection::UnsupportedSuite(magic[8])));
    }
    let manifest_len = read_u32(file, "manifest length")?;
    if manifest_len > MAX_ZOS_MANIFEST_BYTES {
        return Err(OsError::InputTooLarge {
            what: ".zos manifest",
            limit: u64::from(MAX_ZOS_MANIFEST_BYTES),
        });
    }
    let mut manifest_cbor = vec![0_u8; usize::try_from(manifest_len).unwrap_or(0)];
    read_exact(file, &mut manifest_cbor, "manifest")?;
    Ok(manifest_cbor)
}

#[derive(Debug, Clone, Copy, Default)]
struct PayloadSpan {
    start: u64,
    len: u64,
}

/// A `.zos` bundle whose signature, manifest, and payload digests all verified.
///
/// The bundle file stays open. [`VerifiedZos::write_payload`] decompresses a
/// payload again and re-checks its digest while writing, so a file changed on
/// disk after verification still fails closed.
#[derive(Debug)]
pub struct VerifiedZos {
    file: File,
    manifest: OsUpdateManifest,
    spans: [PayloadSpan; 3],
    limits: ZosLimits,
}

impl VerifiedZos {
    /// Returns the verified manifest.
    #[must_use]
    pub fn manifest(&self) -> &OsUpdateManifest {
        &self.manifest
    }

    /// Streams the decompressed `payload` into `sink` and re-checks its digest.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InputTooLarge`] past the payload cap,
    /// [`OsError::BundleRejected`] for a corrupt stream or digest mismatch, or
    /// the sink's write failure.
    pub fn write_payload(
        &mut self,
        payload: ZosPayload,
        sink: &mut dyn Write,
    ) -> Result<u64, OsError> {
        let span = self.spans[payload.index()];
        let cap = self.limits.cap(payload);
        let _ = self
            .file
            .seek(SeekFrom::Start(span.start))
            .map_err(io_context("seeking .zos payload"))?;
        let mut compressed = HashingReader {
            inner: (&self.file).take(span.len),
            hasher: ContentHasher::new(),
        };
        let corrupt =
            |reason: String| rejected(BundleRejection::PayloadCorrupt { payload, reason });
        let mut decoder =
            StreamingDecoder::new_with_max_window_size(&mut compressed, MAX_ZOS_WINDOW_BYTES)
                .map_err(|err| corrupt(err.to_string()))?;
        let mut hasher = ContentHasher::new();
        let mut total = 0_u64;
        let mut chunk = vec![0_u8; COPY_CHUNK];
        loop {
            let n = decoder
                .read(&mut chunk)
                .map_err(|err| corrupt(err.to_string()))?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
            if total > cap {
                return Err(OsError::InputTooLarge {
                    what: match payload {
                        ZosPayload::Rootfs => ".zos rootfs payload",
                        ZosPayload::Verity => ".zos verity payload",
                        ZosPayload::Uki => ".zos UKI payload",
                    },
                    limit: cap,
                });
            }
            hasher.update(&chunk[..n]);
            sink.write_all(&chunk[..n])
                .map_err(|err| OsError::from_io(format!("writing {payload} payload"), err))?;
        }
        drop(decoder);
        if compressed.inner.limit() != 0 {
            return Err(corrupt("bytes left after the Zstandard frame".to_owned()));
        }
        if let Some(expected) = self.manifest.zstd_digest(payload)
            && compressed.hasher.finalize().as_bytes() != expected.as_bytes()
        {
            return Err(rejected(BundleRejection::PayloadDigest(payload)));
        }
        if hasher.finalize().as_bytes() != self.manifest.digest(payload).as_bytes() {
            return Err(rejected(BundleRejection::PayloadDigest(payload)));
        }
        Ok(total)
    }
}

/// Reader that hashes every compressed byte the decoder consumes.
struct HashingReader<R> {
    inner: R,
    hasher: ContentHasher,
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }
}

/// `O_NOFOLLOW | O_NONBLOCK` for the targets the appliance ships on.
///
/// The `libc` crate is not a dependency, so the Linux values are spelled out;
/// `arm` and `aarch64` use their own `O_NOFOLLOW` value.
#[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
const OPEN_NOFOLLOW_NONBLOCK: i32 = 0x8000 | 0x800;
#[cfg(all(
    target_os = "linux",
    not(any(target_arch = "aarch64", target_arch = "arm"))
))]
const OPEN_NOFOLLOW_NONBLOCK: i32 = 0x2_0000 | 0x800;
#[cfg(target_os = "macos")]
const OPEN_NOFOLLOW_NONBLOCK: i32 = 0x100 | 0x4;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
const OPEN_NOFOLLOW_NONBLOCK: i32 = 0;

/// `ELOOP`, returned when `O_NOFOLLOW` meets a symbolic link.
#[cfg(target_os = "linux")]
const ELOOP: i32 = 40;
#[cfg(not(target_os = "linux"))]
const ELOOP: i32 = 62;

/// Opens the bundle once and checks type and size on the opened handle.
///
/// The final component is opened with `O_NOFOLLOW`, so a symbolic link swapped
/// in after [`confine_path`] fails instead of being followed, and with
/// `O_NONBLOCK`, so a FIFO cannot stall the open. Type and size come from the
/// handle's own metadata: there is no window between the check and the use.
fn open_bundle_file(path: &Path) -> Result<(File, u64), OsError> {
    let context = || format!("reading {}", path.display());
    let mut options = std::fs::OpenOptions::new();
    let _ = options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        let _ = options.custom_flags(OPEN_NOFOLLOW_NONBLOCK);
    }
    let file = options.open(path).map_err(|err| {
        if err.raw_os_error() == Some(ELOOP) {
            OsError::SymlinkRefused {
                path: path.to_string_lossy().into_owned(),
            }
        } else {
            io_context(context())(err)
        }
    })?;
    let meta = file.metadata().map_err(io_context(context()))?;
    if !meta.file_type().is_file() {
        return Err(rejected(BundleRejection::NotRegularFile));
    }
    if meta.len() > MAX_ZOS_BUNDLE_BYTES {
        return Err(OsError::InputTooLarge {
            what: ".zos bundle",
            limit: MAX_ZOS_BUNDLE_BYTES,
        });
    }
    Ok((file, meta.len()))
}

fn signed_message(manifest_cbor: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(ZOS_MAGIC.len() + 1 + manifest_cbor.len());
    message.extend_from_slice(&ZOS_MAGIC);
    message.push(ZOS_SUITE.as_byte());
    message.extend_from_slice(manifest_cbor);
    message
}

fn rejected(reason: BundleRejection) -> OsError {
    OsError::BundleRejected { reason }
}

fn framing(reason: &str) -> OsError {
    rejected(BundleRejection::Framing(reason.to_owned()))
}

fn manifest_error(reason: String) -> OsError {
    rejected(BundleRejection::Manifest(reason))
}

fn len_u32(len: usize) -> Result<u32, OsError> {
    u32::try_from(len).map_err(|_| framing("field longer than 4 GiB"))
}

fn read_exact(file: &mut File, buf: &mut [u8], what: &str) -> Result<(), OsError> {
    file.read_exact(buf).map_err(|err| {
        if err.kind() == io::ErrorKind::UnexpectedEof {
            framing(&format!("truncated {what}"))
        } else {
            OsError::from_io(format!("reading .zos {what}"), err)
        }
    })
}

fn read_u32(file: &mut File, what: &str) -> Result<u32, OsError> {
    let mut buf = [0_u8; 4];
    read_exact(file, &mut buf, what)?;
    Ok(u32::from_be_bytes(buf))
}

fn read_u64(file: &mut File, what: &str) -> Result<u64, OsError> {
    let mut buf = [0_u8; 8];
    read_exact(file, &mut buf, what)?;
    Ok(u64::from_be_bytes(buf))
}

fn field<'a>(map: &'a BTreeMap<String, CborValue>, key: &str) -> Result<&'a CborValue, OsError> {
    map.get(key)
        .ok_or_else(|| manifest_error(format!("missing field `{key}`")))
}

fn text<'a>(map: &'a BTreeMap<String, CborValue>, key: &str) -> Result<&'a str, OsError> {
    field(map, key)?
        .as_text()
        .ok_or_else(|| manifest_error(format!("`{key}` is not text")))
}

fn unsigned(map: &BTreeMap<String, CborValue>, key: &str) -> Result<u64, OsError> {
    field(map, key)?
        .as_u64()
        .ok_or_else(|| manifest_error(format!("`{key}` is not an unsigned integer")))
}

fn bytes_field<'a>(map: &'a BTreeMap<String, CborValue>, key: &str) -> Result<&'a [u8], OsError> {
    field(map, key)?
        .as_bytes()
        .ok_or_else(|| manifest_error(format!("`{key}` is not a byte string")))
}

fn digest(map: &BTreeMap<String, CborValue>, key: &str) -> Result<ContentHash, OsError> {
    let raw: [u8; CONTENT_HASH_LEN] = bytes_field(map, key)?
        .try_into()
        .map_err(|_| manifest_error(format!("`{key}` is not a 64-byte SHA-512")))?;
    Ok(ContentHash::from_bytes(raw))
}
