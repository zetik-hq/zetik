//! Hardware Fingerprint: node seed, host signals, binding, and administrator re-bind.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use zetik_crypto::cbor::{CborValue, DecodeLimits, decode_canonical, encode_canonical};
use zetik_crypto::{CONTENT_HASH_LEN, compute_content_hash};

use crate::error::LicenseError;
use crate::wire::{FieldReader, validate_id};

/// Length of a node seed, in bytes.
pub const NODE_SEED_LEN: usize = 32;

/// Largest host signal file read, in bytes (machine-id and DMI UUIDs are far shorter).
pub const MAX_HOST_SIGNAL_BYTES: u64 = 256;

/// Largest accepted serialized [`FingerprintBinding`], in bytes.
pub const MAX_BINDING_BYTES: usize = 512;

/// Default systemd machine-id path.
pub const MACHINE_ID_PATH: &str = "/etc/machine-id";

/// Default DMI product UUID path.
pub const DMI_PRODUCT_UUID_PATH: &str = "/sys/class/dmi/id/product_uuid";

const FINGERPRINT_DOMAIN: &[u8] = b"zetik.license.hardware-fingerprint.v1\x00";
const SIGNALS_DOMAIN: &[u8] = b"zetik.license.host-signals.v1\x00";
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const FINGERPRINT_SYMBOLS: usize = 12;

/// Random per-node secret that anchors the Hardware Fingerprint across restarts.
///
/// `Debug` never prints the bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct NodeSeed([u8; NODE_SEED_LEN]);

impl fmt::Debug for NodeSeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NodeSeed(<redacted>)")
    }
}

impl NodeSeed {
    /// Generates a fresh seed from the platform random source.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::RngFailure`] if the random source fails.
    pub fn generate() -> Result<Self, LicenseError> {
        let mut bytes = [0_u8; NODE_SEED_LEN];
        getrandom::fill(&mut bytes).map_err(|_| LicenseError::RngFailure)?;
        Ok(Self(bytes))
    }

    /// Wraps existing seed bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; NODE_SEED_LEN]) -> Self {
        Self(bytes)
    }

    /// Returns the seed bytes, for persistence.
    #[must_use]
    pub const fn to_bytes(&self) -> [u8; NODE_SEED_LEN] {
        self.0
    }

    /// Loads the seed at `path`, or creates it with mode `0600` when absent.
    ///
    /// The caller confines `path`; this function refuses a symlink at `path` and any
    /// file whose length is not exactly [`NODE_SEED_LEN`].
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::InvalidState`] for a symlink or wrong-length file, or
    /// [`LicenseError::Io`] on a filesystem failure.
    pub fn load_or_create(path: &Path) -> Result<Self, LicenseError> {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_symlink() => Err(LicenseError::InvalidState(
                "node seed path must not be a symlink",
            )),
            Ok(meta) if !meta.is_file() => Err(LicenseError::InvalidState(
                "node seed path is not a regular file",
            )),
            Ok(_) => Self::load(path),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let seed = Self::generate()?;
                write_new_secret_file(path, &seed.0)?;
                Ok(seed)
            }
            Err(err) => Err(io_error("stat node seed", &err)),
        }
    }

    fn load(path: &Path) -> Result<Self, LicenseError> {
        let file = File::open(path).map_err(|err| io_error("open node seed", &err))?;
        let mut buf = Vec::with_capacity(NODE_SEED_LEN + 1);
        file.take(NODE_SEED_LEN as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|err| io_error("read node seed", &err))?;
        let bytes: [u8; NODE_SEED_LEN] = buf
            .try_into()
            .map_err(|_| LicenseError::InvalidState("node seed file must be exactly 32 bytes"))?;
        Ok(Self(bytes))
    }
}

/// Host identity signals mixed into the fingerprint and watched for drift.
///
/// Values are trimmed and lowercased; absent or unreadable signals are `None`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostSignals {
    /// systemd machine-id.
    pub machine_id: Option<String>,
    /// SMBIOS/DMI product UUID.
    pub dmi_product_uuid: Option<String>,
}

impl HostSignals {
    /// Builds signals from raw values, normalizing each one.
    #[must_use]
    pub fn new(machine_id: Option<&str>, dmi_product_uuid: Option<&str>) -> Self {
        Self {
            machine_id: machine_id.and_then(normalize_signal),
            dmi_product_uuid: dmi_product_uuid.and_then(normalize_signal),
        }
    }

    /// Reads signals from the standard Linux paths.
    #[must_use]
    pub fn read_system() -> Self {
        Self::read_from(Path::new(MACHINE_ID_PATH), Path::new(DMI_PRODUCT_UUID_PATH))
    }

    /// Reads signals from explicit paths, each capped at [`MAX_HOST_SIGNAL_BYTES`].
    #[must_use]
    pub fn read_from(machine_id_path: &Path, dmi_product_uuid_path: &Path) -> Self {
        Self::new(
            read_signal_file(machine_id_path).as_deref(),
            read_signal_file(dmi_product_uuid_path).as_deref(),
        )
    }

    /// Returns the SHA-512 digest of the normalized signals.
    #[must_use]
    pub fn digest(&self) -> [u8; CONTENT_HASH_LEN] {
        let mut input = SIGNALS_DOMAIN.to_vec();
        for value in [&self.machine_id, &self.dmi_product_uuid] {
            let bytes = value.as_deref().unwrap_or("").as_bytes();
            input.extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
            input.extend_from_slice(bytes);
        }
        compute_content_hash(input).into_bytes()
    }
}

/// Human-readable node identifier in the form `NODE-XXXX-XXXX-XXXX` (Crockford base32).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HardwareFingerprint(String);

impl HardwareFingerprint {
    /// Derives the fingerprint from the node seed and host signals with SHA-512.
    #[must_use]
    pub fn derive(seed: &NodeSeed, signals: &HostSignals) -> Self {
        let mut input = FINGERPRINT_DOMAIN.to_vec();
        input.extend_from_slice(&seed.0);
        input.extend_from_slice(&signals.digest());
        let hash = compute_content_hash(input);
        let mut acc = 0_u64;
        for byte in &hash.as_bytes()[..8] {
            acc = (acc << 8) | u64::from(*byte);
        }
        let mut symbols = String::with_capacity(FINGERPRINT_SYMBOLS);
        for i in 0..FINGERPRINT_SYMBOLS {
            let shift = 59 - 5 * i;
            let index = usize::try_from((acc >> shift) & 0x1F).unwrap_or(0);
            symbols.push(char::from(CROCKFORD[index]));
        }
        Self(format!(
            "NODE-{}-{}-{}",
            &symbols[0..4],
            &symbols[4..8],
            &symbols[8..12]
        ))
    }

    /// Parses `NODE-XXXX-XXXX-XXXX`, accepting lowercase and normalizing to uppercase.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::InvalidFingerprint`] for any other shape or for
    /// characters outside the Crockford base32 alphabet.
    pub fn parse(text: &str) -> Result<Self, LicenseError> {
        let upper = text.to_ascii_uppercase();
        let bytes = upper.as_bytes();
        let well_formed = bytes.len() == 19
            && upper.starts_with("NODE-")
            && bytes[9] == b'-'
            && bytes[14] == b'-'
            && bytes
                .iter()
                .enumerate()
                .filter(|(i, _)| *i >= 5 && *i != 9 && *i != 14)
                .all(|(_, b)| CROCKFORD.contains(b));
        if well_formed {
            Ok(Self(upper))
        } else {
            Err(LicenseError::InvalidFingerprint)
        }
    }

    /// Returns the canonical text form.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HardwareFingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Outcome of comparing current host signals with a [`FingerprintBinding`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingCheck {
    /// The host signals match the bound ones.
    Match,
    /// The host signals changed since binding (hardware swap or reinstall).
    HostDrift,
}

/// Audit record emitted when an administrator re-binds the node to new hardware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RebindRecord {
    /// The fingerprint identity kept across the re-bind.
    pub fingerprint: HardwareFingerprint,
    /// Administrator who approved the re-bind.
    pub admin_id: String,
    /// SHA-512 of the previous host signals.
    pub previous_signals_digest: [u8; CONTENT_HASH_LEN],
    /// SHA-512 of the new host signals.
    pub new_signals_digest: [u8; CONTENT_HASH_LEN],
}

/// Persisted link between the node's fingerprint and the host signals it was bound on.
///
/// The fingerprint never changes after the first bind, so an installed `.zlic` keeps
/// matching after an approved hardware swap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FingerprintBinding {
    fingerprint: HardwareFingerprint,
    signals_digest: [u8; CONTENT_HASH_LEN],
}

impl FingerprintBinding {
    /// Derives the fingerprint and binds it to the current host signals.
    #[must_use]
    pub fn bind(seed: &NodeSeed, signals: &HostSignals) -> Self {
        Self {
            fingerprint: HardwareFingerprint::derive(seed, signals),
            signals_digest: signals.digest(),
        }
    }

    /// Returns the bound fingerprint.
    #[must_use]
    pub const fn fingerprint(&self) -> &HardwareFingerprint {
        &self.fingerprint
    }

    /// Compares `current` signals with the bound ones.
    #[must_use]
    pub fn check(&self, current: &HostSignals) -> BindingCheck {
        if current.digest() == self.signals_digest {
            BindingCheck::Match
        } else {
            BindingCheck::HostDrift
        }
    }

    /// Accepts `current` signals as the new baseline, keeping the fingerprint.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::InvalidField`] for a malformed `admin_id`.
    pub fn rebind(
        &mut self,
        current: &HostSignals,
        admin_id: &str,
    ) -> Result<RebindRecord, LicenseError> {
        validate_id("admin_id", admin_id)?;
        let previous_signals_digest = self.signals_digest;
        self.signals_digest = current.digest();
        Ok(RebindRecord {
            fingerprint: self.fingerprint.clone(),
            admin_id: admin_id.to_owned(),
            previous_signals_digest,
            new_signals_digest: self.signals_digest,
        })
    }

    /// Serializes the binding as canonical CBOR for persistence.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut map = BTreeMap::new();
        map.insert(
            "fingerprint".to_owned(),
            CborValue::Text(self.fingerprint.as_str().to_owned()),
        );
        map.insert(
            "signals_digest".to_owned(),
            CborValue::Bytes(self.signals_digest.to_vec()),
        );
        encode_canonical(&CborValue::Map(map))
    }

    /// Restores a binding from [`FingerprintBinding::to_bytes`] output.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::InputTooLarge`] above [`MAX_BINDING_BYTES`], or a CBOR,
    /// schema, or fingerprint error for malformed input.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LicenseError> {
        if bytes.len() > MAX_BINDING_BYTES {
            return Err(LicenseError::InputTooLarge {
                len: bytes.len(),
                max: MAX_BINDING_BYTES,
            });
        }
        let CborValue::Map(map) =
            decode_canonical(bytes, &DecodeLimits::new(MAX_BINDING_BYTES, 2))?
        else {
            return Err(LicenseError::InvalidState("binding must be a CBOR map"));
        };
        let reader = FieldReader::new(map, &["fingerprint", "signals_digest"])?;
        let fingerprint = HardwareFingerprint::parse(reader.text("fingerprint")?)?;
        let signals_digest: [u8; CONTENT_HASH_LEN] = reader
            .bytes("signals_digest")?
            .try_into()
            .map_err(|_| LicenseError::InvalidState("signals digest must be 64 bytes"))?;
        Ok(Self {
            fingerprint,
            signals_digest,
        })
    }
}

fn normalize_signal(raw: &str) -> Option<String> {
    let value = raw.trim().to_ascii_lowercase();
    let printable = value.bytes().all(|b| b.is_ascii_graphic());
    (!value.is_empty() && printable).then_some(value)
}

fn read_signal_file(path: &Path) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_HOST_SIGNAL_BYTES)
        .read_to_end(&mut buf)
        .ok()?;
    String::from_utf8(buf).ok()
}

fn io_error(context: &str, err: &std::io::Error) -> LicenseError {
    LicenseError::Io(format!("{context}: {err}"))
}

fn write_new_secret_file(path: &Path, data: &[u8]) -> Result<(), LicenseError> {
    let mut tmp_name = path.as_os_str().to_os_string();
    tmp_name.push(format!(".tmp-{}", std::process::id()));
    let tmp = PathBuf::from(tmp_name);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = options
        .open(&tmp)
        .and_then(|mut file| {
            file.write_all(data)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&tmp, path));
    if let Err(err) = result {
        let _ = fs::remove_file(&tmp);
        return Err(io_error("write node seed", &err));
    }
    Ok(())
}
