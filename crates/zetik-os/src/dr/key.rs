//! DR Recovery Keypair: public key on the appliance, private seed exported offline.

// Rust guideline compliant 2026-12-12

use std::fmt::{self, Debug, Formatter};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use zetik_crypto::{
    HybridDecapsulationKey, HybridEncapsulationKey, SecretBytes, SecretString, SuiteId,
    SymmetricKey, compute_sha256,
};

use super::error::DrError;
use super::{hex_decode, hex_encode};
use crate::error::io_context;
use crate::paths::{confine_path, read_bounded, write_atomic};

/// Hybrid KEM suite of every DR Recovery Keypair and `.zdr` archive.
pub const DR_SUITE: SuiteId = SuiteId::X25519MlKem1024Aes256Gcm;

/// Length of the private recovery seed, in bytes.
pub const DR_RECOVERY_SEED_LEN: usize = 64;

/// Location of the public encapsulation key, relative to the state root.
pub const DR_PUBLIC_KEY_REL_PATH: &str = "dr/recovery.ek";

/// Largest accepted public encapsulation key file, in bytes.
pub const MAX_DR_PUBLIC_KEY_BYTES: u64 = 4 * 1024;

/// Largest accepted offline recovery key export, in bytes.
pub const MAX_DR_RECOVERY_KEY_EXPORT_BYTES: u64 = 1024;

const EXPORT_HEADER: &str = "ZETIK-DR-RECOVERY-KEY-V1";
const CHECK_CONTEXT: &[u8] = b"zetik-dr-recovery-key-check-v1";
const KEY_ID_PREFIX: &str = "dr-";
const KEY_ID_HASH_BYTES: usize = 8;
const CHECK_BYTES: usize = 8;

/// Public half of the DR Recovery Keypair, stored on the appliance.
#[derive(Clone, PartialEq, Eq)]
pub struct DrPublicKey {
    key: HybridEncapsulationKey,
    key_id: String,
}

impl Debug for DrPublicKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("DrPublicKey")
            .field("key_id", &self.key_id)
            .finish_non_exhaustive()
    }
}

impl DrPublicKey {
    /// Parses a serialized encapsulation key of suite [`DR_SUITE`].
    ///
    /// # Errors
    ///
    /// Returns [`DrError::RecoveryKey`] for malformed bytes or another suite.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DrError> {
        let key = HybridEncapsulationKey::from_bytes(bytes)
            .map_err(|err| DrError::recovery_key(format!("invalid public key: {err}")))?;
        if key.suite() != DR_SUITE {
            return Err(DrError::recovery_key(format!(
                "public key suite {} is not {DR_SUITE}",
                key.suite()
            )));
        }
        Ok(Self::from_key(key))
    }

    fn from_key(key: HybridEncapsulationKey) -> Self {
        let digest = compute_sha256(key.to_bytes());
        let key_id = format!(
            "{KEY_ID_PREFIX}{}",
            hex_encode(&digest[..KEY_ID_HASH_BYTES])
        );
        Self { key, key_id }
    }

    /// Serializes the encapsulation key (suite byte first).
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        self.key.to_bytes()
    }

    /// Returns the short identifier recorded in `.zdr` headers.
    #[must_use]
    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub(crate) fn encapsulation_key(&self) -> &HybridEncapsulationKey {
        &self.key
    }
}

/// Private half of the DR Recovery Keypair, held offline by the customer.
pub struct DrRecoveryKey {
    seed: SecretBytes,
    key: HybridDecapsulationKey,
    public: DrPublicKey,
}

impl Debug for DrRecoveryKey {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("DrRecoveryKey")
            .field("key_id", &self.public.key_id)
            .field("seed", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl DrRecoveryKey {
    /// Generates a fresh keypair from the system random source.
    ///
    /// # Errors
    ///
    /// Returns [`DrError::Crypto`] when the random source or key derivation fails.
    pub fn generate() -> Result<Self, DrError> {
        let mut seed = SecretBytes::zeroed(DR_RECOVERY_SEED_LEN);
        let half = DR_RECOVERY_SEED_LEN / 2;
        for chunk in seed.as_mut_slice().chunks_mut(half) {
            let random = SymmetricKey::generate().map_err(|err| DrError::Crypto {
                reason: format!("random source failed: {err}"),
            })?;
            chunk.copy_from_slice(random.as_bytes());
        }
        Self::from_seed(seed_array(&seed)?)
    }

    /// Derives the keypair from a 64-byte seed.
    ///
    /// # Errors
    ///
    /// Returns [`DrError::Crypto`] when key derivation fails.
    pub fn from_seed(seed: &[u8; DR_RECOVERY_SEED_LEN]) -> Result<Self, DrError> {
        let key =
            HybridDecapsulationKey::from_seed(DR_SUITE, seed).map_err(|err| DrError::Crypto {
                reason: format!("key derivation failed: {err}"),
            })?;
        let public = DrPublicKey::from_key(key.encapsulation_key());
        Ok(Self {
            seed: SecretBytes::new(seed.to_vec()),
            key,
            public,
        })
    }

    /// Returns the matching public key.
    #[must_use]
    pub fn public_key(&self) -> &DrPublicKey {
        &self.public
    }

    /// Renders the offline export: header, key id, seed, and check digits.
    #[must_use]
    pub fn export_text(&self) -> DrRecoveryKeyText {
        let seed_hex = SecretString::new(hex_encode(self.seed.as_slice()));
        let check = check_digits(self.seed.as_slice());
        DrRecoveryKeyText(SecretString::new(format!(
            "{EXPORT_HEADER}\nkey-id: {}\nseed: {}\ncheck: {check}\n",
            self.public.key_id,
            seed_hex.as_str()
        )))
    }

    /// Parses an offline export and checks its check digits and key id.
    ///
    /// # Errors
    ///
    /// Returns [`DrError::RecoveryKey`] for a wrong header, a malformed or mistyped
    /// seed, or a key id that does not match the seed.
    pub fn from_export_text(text: &str) -> Result<Self, DrError> {
        let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
        if lines.next() != Some(EXPORT_HEADER) {
            return Err(DrError::recovery_key(format!(
                "export must start with {EXPORT_HEADER}"
            )));
        }
        let mut key_id = None;
        let mut seed_hex = None;
        let mut check = None;
        for line in lines {
            let Some((name, value)) = line.split_once(": ") else {
                return Err(DrError::recovery_key("malformed export line"));
            };
            let slot = match name {
                "key-id" => &mut key_id,
                "seed" => &mut seed_hex,
                "check" => &mut check,
                _ => return Err(DrError::recovery_key("unknown export field")),
            };
            if slot.replace(value).is_some() {
                return Err(DrError::recovery_key("duplicate export field"));
            }
        }
        let (Some(key_id), Some(seed_hex), Some(check)) = (key_id, seed_hex, check) else {
            return Err(DrError::recovery_key("export is missing a field"));
        };
        let seed = SecretBytes::new(
            hex_decode(seed_hex).ok_or_else(|| DrError::recovery_key("seed is not hex"))?,
        );
        let seed = seed_array(&seed)?;
        if check_digits(seed) != check {
            return Err(DrError::recovery_key(
                "check digits do not match the seed (typo in the recovery key?)",
            ));
        }
        let key = Self::from_seed(seed)?;
        if key.public.key_id != key_id {
            return Err(DrError::recovery_key("key id does not match the seed"));
        }
        Ok(key)
    }

    pub(crate) fn decapsulation_key(&self) -> &HybridDecapsulationKey {
        &self.key
    }
}

/// Offline recovery key export text, wiped from memory on drop.
pub struct DrRecoveryKeyText(SecretString);

impl DrRecoveryKeyText {
    /// Borrows the export text, to write it to offline media.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl Debug for DrRecoveryKeyText {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("DrRecoveryKeyText([REDACTED])")
    }
}

fn seed_array(seed: &SecretBytes) -> Result<&[u8; DR_RECOVERY_SEED_LEN], DrError> {
    seed.as_slice()
        .try_into()
        .map_err(|_| DrError::recovery_key(format!("seed must be {DR_RECOVERY_SEED_LEN} bytes")))
}

fn check_digits(seed: &[u8]) -> String {
    let mut input = SecretBytes::zeroed(CHECK_CONTEXT.len() + seed.len());
    let (context, rest) = input.as_mut_slice().split_at_mut(CHECK_CONTEXT.len());
    context.copy_from_slice(CHECK_CONTEXT);
    rest.copy_from_slice(seed);
    hex_encode(&compute_sha256(input.as_slice())[..CHECK_BYTES])
}

/// Result of [`dr_keygen`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrKeygenOutcome {
    /// The public key now installed on the appliance.
    pub public_key: DrPublicKey,
    /// Where the public key was written.
    pub public_key_path: PathBuf,
    /// Where the offline private key export was written.
    pub export_path: PathBuf,
}

/// Generates a DR Recovery Keypair and installs only its public key.
///
/// The private seed goes to `export_path` (created new, mode `0600`), which
/// must lie outside `state_root`. The export is read back and verified before
/// the public key is written to [`DR_PUBLIC_KEY_REL_PATH`].
///
/// # Errors
///
/// Returns [`DrError::Refused`] when `export_path` is inside `state_root`,
/// [`DrError::Os`] when the export already exists or a write fails, and
/// [`DrError::RecoveryKey`] when the read-back export does not verify.
pub fn dr_keygen(state_root: &Path, export_path: &Path) -> Result<DrKeygenOutcome, DrError> {
    ensure_outside_state_root(state_root, export_path)?;
    let public_key_path = confine_path(state_root, Path::new(DR_PUBLIC_KEY_REL_PATH))?;
    let key = DrRecoveryKey::generate()?;
    write_private_export(export_path, &key.export_text())?;

    let read_back = read_bounded(
        export_path,
        MAX_DR_RECOVERY_KEY_EXPORT_BYTES,
        "DR recovery key export",
    )?;
    let text = SecretString::new(
        String::from_utf8(read_back)
            .map_err(|_| DrError::recovery_key("export read back is not UTF-8"))?,
    );
    let verified = DrRecoveryKey::from_export_text(text.as_str())?;
    if verified.public_key() != key.public_key() {
        return Err(DrError::recovery_key(
            "export read back does not match the generated key",
        ));
    }

    if let Some(parent) = public_key_path.parent() {
        fs::create_dir_all(parent).map_err(io_context(format!("creating {}", parent.display())))?;
    }
    write_atomic(&public_key_path, &key.public_key().to_bytes())?;
    Ok(DrKeygenOutcome {
        public_key: key.public_key().clone(),
        public_key_path,
        export_path: export_path.to_path_buf(),
    })
}

/// Loads the installed public key from [`DR_PUBLIC_KEY_REL_PATH`].
///
/// # Errors
///
/// Returns [`DrError::Os`] for a missing, symlinked, or oversized file, and
/// [`DrError::RecoveryKey`] for unusable key bytes.
pub fn load_dr_public_key(state_root: &Path) -> Result<DrPublicKey, DrError> {
    let path = confine_path(state_root, Path::new(DR_PUBLIC_KEY_REL_PATH))?;
    let bytes = read_bounded(&path, MAX_DR_PUBLIC_KEY_BYTES, "DR public key")?;
    DrPublicKey::from_bytes(&bytes)
}

/// Checks an offline export against the public key installed under `state_root`.
///
/// # Errors
///
/// Returns [`DrError::Os`] when a file cannot be read or is oversized, and
/// [`DrError::RecoveryKey`] when the export is invalid or belongs to another key.
pub fn verify_recovery_key_export(
    state_root: &Path,
    export_path: &Path,
) -> Result<DrPublicKey, DrError> {
    let bytes = read_bounded(
        export_path,
        MAX_DR_RECOVERY_KEY_EXPORT_BYTES,
        "DR recovery key export",
    )?;
    let text = SecretString::new(
        String::from_utf8(bytes).map_err(|_| DrError::recovery_key("export is not UTF-8"))?,
    );
    let key = DrRecoveryKey::from_export_text(text.as_str())?;
    let installed = load_dr_public_key(state_root)?;
    if key.public_key() != &installed {
        return Err(DrError::recovery_key(format!(
            "export {} does not match installed key {}",
            key.public_key().key_id(),
            installed.key_id()
        )));
    }
    Ok(installed)
}

/// Reads an offline export file into a recovery key.
///
/// # Errors
///
/// Returns [`DrError::Os`] when the file cannot be read or is oversized, and
/// [`DrError::RecoveryKey`] when the export is invalid.
pub fn read_recovery_key_file(path: &Path) -> Result<DrRecoveryKey, DrError> {
    let bytes = read_bounded(
        path,
        MAX_DR_RECOVERY_KEY_EXPORT_BYTES,
        "DR recovery key export",
    )?;
    let text = SecretString::new(
        String::from_utf8(bytes).map_err(|_| DrError::recovery_key("export is not UTF-8"))?,
    );
    DrRecoveryKey::from_export_text(text.as_str())
}

fn ensure_outside_state_root(state_root: &Path, export_path: &Path) -> Result<(), DrError> {
    let parent = export_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent =
        fs::canonicalize(parent).map_err(io_context(format!("resolving {}", parent.display())))?;
    let root = fs::canonicalize(state_root)
        .map_err(io_context(format!("resolving {}", state_root.display())))?;
    if parent.starts_with(&root) {
        return Err(DrError::refused(
            "the private recovery key must never be written under the appliance state root",
        ));
    }
    Ok(())
}

fn write_private_export(path: &Path, text: &DrRecoveryKeyText) -> Result<(), DrError> {
    let context = || format!("writing recovery key export {}", path.display());
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(io_context(context()))?;
    file.write_all(text.as_str().as_bytes())
        .map_err(io_context(context()))?;
    file.sync_all().map_err(io_context(context()))?;
    Ok(())
}
