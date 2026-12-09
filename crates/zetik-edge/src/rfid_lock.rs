//! Per-tag RFID access password derivation for `lock_epc` labels.
//!
//! The edge keeps one 32-byte lock secret on disk next to its database.
//! Each tag's Gen2 access password is `HMAC-SHA256(secret, domain || EPC)`,
//! truncated to its first nonzero 32-bit big-endian word, so two tags with
//! different EPCs get different passwords while the same EPC and secret always
//! give the same one. The secret never leaves the edge: it is not serialized,
//! not sent to the cloud, and its `Debug` output is redacted.

// Rust guideline compliant 2026-12-09

use std::fmt;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use zetik_backends::RfidAccessPassword;
use zetik_crypto::compute_hmac_sha256;
use zetik_gs1::RawEpc;

use crate::error::EdgeError;

/// Length in bytes of an RFID lock secret.
pub const RFID_LOCK_SECRET_LEN: usize = 32;

/// Domain separation tag prefixed to the EPC before hashing.
const ACCESS_PASSWORD_DOMAIN: &[u8] = b"zetik/rfid-access/v1\0";

/// Edge-local secret used to derive per-tag RFID access passwords.
///
/// Losing this secret makes every tag it locked impossible to rewrite, so the
/// key file must be backed up with the edge database. See
/// `docs/ops/rfid-lock-key.md`. The type has no equality on purpose: comparing
/// secrets byte by byte would leak timing.
#[derive(Clone)]
pub struct RfidLockSecret([u8; RFID_LOCK_SECRET_LEN]);

impl RfidLockSecret {
    /// Wraps raw secret bytes read from the edge keystore.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; RFID_LOCK_SECRET_LEN]) -> Self {
        Self(bytes)
    }

    /// Loads the lock secret at `path`, creating a fresh random one on first start.
    ///
    /// The key derives every tag access password, so it is written once with
    /// owner-only permissions (`0600` on Unix) and must be backed up with the
    /// database.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::InvalidConfig`] when an existing key file does not
    /// hold exactly [`RFID_LOCK_SECRET_LEN`] bytes or the CSPRNG fails, and
    /// [`EdgeError::Io`] when the key file cannot be read or written.
    pub fn load_or_create(path: &Path) -> Result<Self, EdgeError> {
        if path.exists() {
            let bytes = std::fs::read(path)?;
            let secret: [u8; RFID_LOCK_SECRET_LEN] = bytes.try_into().map_err(|v: Vec<u8>| {
                EdgeError::InvalidConfig(format!(
                    "invalid RFID lock key length in {}: expected {RFID_LOCK_SECRET_LEN} bytes, found {}",
                    path.display(),
                    v.len()
                ))
            })?;
            return Ok(Self(secret));
        }

        let mut secret = [0_u8; RFID_LOCK_SECRET_LEN];
        getrandom::fill(&mut secret)
            .map_err(|err| EdgeError::InvalidConfig(format!("CSPRNG seed failure: {err}")))?;

        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }

        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut file = opts.open(path)?;
        file.write_all(&secret)?;
        file.sync_all()?;
        Ok(Self(secret))
    }

    /// Derives the Gen2 access password for one EPC.
    ///
    /// The EPC is decoded from hex before hashing, so uppercase and lowercase
    /// spellings of one EPC give the same password.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when `epc_hex` is not 1 to 31 whole
    /// 16-bit words of hex digits.
    pub fn access_password(&self, epc_hex: &str) -> Result<RfidAccessPassword, EdgeError> {
        let epc = epc_hex
            .parse::<RawEpc>()
            .map_err(|err| EdgeError::BadRequest(format!("invalid EPC: {err}")))?
            .to_bytes();
        let mut message = Vec::with_capacity(ACCESS_PASSWORD_DOMAIN.len() + epc.len());
        message.extend_from_slice(ACCESS_PASSWORD_DOMAIN);
        message.extend_from_slice(&epc);
        let digest = compute_hmac_sha256(&self.0, &message);
        // Gen2 treats an all-zero access password as "no password", so skip
        // zero words; a digest of eight zero words is not a practical case.
        let (words, _) = digest.as_chunks::<4>();
        let password = words
            .iter()
            .find_map(|word| RfidAccessPassword::new(u32::from_be_bytes(*word)))
            .or_else(|| RfidAccessPassword::new(1));
        password.ok_or_else(|| EdgeError::BadRequest("RFID access password is zero".to_owned()))
    }
}

/// Returns the default lock key path: the database path plus `.rfid-lock.key`.
#[must_use]
pub fn default_rfid_lock_key_path(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(".rfid-lock.key");
    PathBuf::from(os)
}

impl fmt::Debug for RfidLockSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RfidLockSecret([REDACTED])")
    }
}
