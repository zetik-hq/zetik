//! Persisted DR export status and the target health derived from it.

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use zetik_crypto::cbor::{CborValue, DecodeLimits, decode_canonical, encode_canonical};

use super::error::DrError;
use crate::paths::{confine_path, read_bounded, write_atomic};

/// Path of the DR status record, relative to the state root.
pub const DR_STATUS_REL_PATH: &str = "dr/status.cbor";

/// Largest DR status record read back, in bytes.
pub const MAX_DR_STATUS_BYTES: u64 = 16 * 1024;

/// Longest error text kept in the status record, in characters.
pub const MAX_DR_STATUS_ERROR_CHARS: usize = 512;

const STATUS_FORMAT: u64 = 1;
const STATUS_MAX_DEPTH: usize = 2;

/// Outcome history of DR exports, stored in [`DR_STATUS_REL_PATH`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrStatus {
    /// Unix time, in milliseconds, of the latest export attempt.
    pub last_attempt_unix_ms: Option<i64>,
    /// Unix time, in milliseconds, of the latest verified export.
    pub last_success_unix_ms: Option<i64>,
    /// Label of the target of the latest attempt (no credentials).
    pub last_target: Option<String>,
    /// File name of the latest verified archive.
    pub last_archive: Option<String>,
    /// Lowercase hex SHA-512 of the latest verified archive.
    pub last_archive_sha512: Option<String>,
    /// Error of the latest attempt; `None` when it succeeded.
    pub last_error: Option<String>,
    /// Recovery key id the latest archive was sealed to.
    pub public_key_id: Option<String>,
}

/// Health of the DR export target, as the latest attempt saw it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DrHealth {
    /// The latest export was written and verified.
    Healthy,
    /// The latest attempt failed, but an earlier export succeeded.
    Degraded {
        /// Error of the latest attempt.
        reason: String,
    },
    /// No export has ever succeeded, and the latest attempt failed.
    Failing {
        /// Error of the latest attempt.
        reason: String,
    },
    /// No DR export has been attempted yet.
    NotConfigured,
}

impl DrStatus {
    /// Returns the target health implied by this record.
    #[must_use]
    pub fn health(&self) -> DrHealth {
        match (
            &self.last_error,
            self.last_success_unix_ms,
            self.last_attempt_unix_ms,
        ) {
            (_, _, None) => DrHealth::NotConfigured,
            (None, _, Some(_)) => DrHealth::Healthy,
            (Some(reason), Some(_), Some(_)) => DrHealth::Degraded {
                reason: reason.clone(),
            },
            (Some(reason), None, Some(_)) => DrHealth::Failing {
                reason: reason.clone(),
            },
        }
    }

    /// Returns the latest verified export time in Unix seconds, for freshness probes.
    #[must_use]
    pub fn last_verified_export_unix_secs(&self) -> Option<i64> {
        self.last_success_unix_ms.map(|ms| ms.div_euclid(1_000))
    }

    /// Records a verified export of `archive` to `target` at `now_unix_ms`.
    pub fn record_success(
        &mut self,
        now_unix_ms: i64,
        target: &str,
        archive: &str,
        archive_sha512: &str,
        key_id: &str,
    ) {
        self.last_attempt_unix_ms = Some(now_unix_ms);
        self.last_success_unix_ms = Some(now_unix_ms);
        self.last_target = Some(target.to_owned());
        self.last_archive = Some(archive.to_owned());
        self.last_archive_sha512 = Some(archive_sha512.to_owned());
        self.last_error = None;
        self.public_key_id = Some(key_id.to_owned());
    }

    /// Records a failed attempt to `target` at `now_unix_ms`.
    pub fn record_failure(&mut self, now_unix_ms: i64, target: &str, error: &str) {
        self.last_attempt_unix_ms = Some(now_unix_ms);
        self.last_target = Some(target.to_owned());
        self.last_error = Some(error.chars().take(MAX_DR_STATUS_ERROR_CHARS).collect());
    }

    fn to_cbor(&self) -> Vec<u8> {
        let mut map = BTreeMap::new();
        map.insert("format".to_owned(), CborValue::Unsigned(STATUS_FORMAT));
        let times = [
            ("last_attempt_unix_ms", self.last_attempt_unix_ms),
            ("last_success_unix_ms", self.last_success_unix_ms),
        ];
        for (key, value) in times {
            if let Some(ms) = value.and_then(|ms| u64::try_from(ms).ok()) {
                map.insert(key.to_owned(), CborValue::Unsigned(ms));
            }
        }
        let texts = [
            ("last_target", &self.last_target),
            ("last_archive", &self.last_archive),
            ("last_archive_sha512", &self.last_archive_sha512),
            ("last_error", &self.last_error),
            ("public_key_id", &self.public_key_id),
        ];
        for (key, value) in texts {
            if let Some(text) = value {
                map.insert(key.to_owned(), CborValue::Text(text.clone()));
            }
        }
        encode_canonical(&CborValue::Map(map))
    }

    fn from_cbor(bytes: &[u8]) -> Result<Self, DrError> {
        let limits = DecodeLimits::new(bytes.len(), STATUS_MAX_DEPTH);
        let value = decode_canonical(bytes, &limits)
            .map_err(|err| DrError::malformed(format!("DR status is not canonical CBOR: {err}")))?;
        let map = value
            .as_map()
            .ok_or_else(|| DrError::malformed("DR status is not a map"))?;
        if map.get("format").and_then(CborValue::as_u64) != Some(STATUS_FORMAT) {
            return Err(DrError::malformed("DR status has an unknown format"));
        }
        let time = |key: &str| -> Result<Option<i64>, DrError> {
            map.get(key)
                .map(|v| {
                    v.as_u64()
                        .and_then(|ms| i64::try_from(ms).ok())
                        .ok_or_else(|| DrError::malformed(format!("DR status {key} is invalid")))
                })
                .transpose()
        };
        let text = |key: &str| -> Result<Option<String>, DrError> {
            map.get(key)
                .map(|v| {
                    v.as_text()
                        .map(str::to_owned)
                        .ok_or_else(|| DrError::malformed(format!("DR status {key} is invalid")))
                })
                .transpose()
        };
        Ok(Self {
            last_attempt_unix_ms: time("last_attempt_unix_ms")?,
            last_success_unix_ms: time("last_success_unix_ms")?,
            last_target: text("last_target")?,
            last_archive: text("last_archive")?,
            last_archive_sha512: text("last_archive_sha512")?,
            last_error: text("last_error")?,
            public_key_id: text("public_key_id")?,
        })
    }
}

/// Loads the DR status record; a missing record yields the default.
///
/// # Errors
///
/// Returns [`DrError::Os`] for a symlinked, oversized, or unreadable record,
/// and [`DrError::MalformedArchive`] for undecodable content.
pub fn load_dr_status(state_root: &Path) -> Result<DrStatus, DrError> {
    let path = confine_path(state_root, Path::new(DR_STATUS_REL_PATH))?;
    match fs::symlink_metadata(&path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(DrStatus::default()),
        _ => {}
    }
    let bytes = read_bounded(&path, MAX_DR_STATUS_BYTES, "DR status record")?;
    DrStatus::from_cbor(&bytes)
}

/// Writes the DR status record atomically.
///
/// # Errors
///
/// Returns [`DrError::Os`] when the path is unsafe or a write fails.
pub fn save_dr_status(state_root: &Path, status: &DrStatus) -> Result<(), DrError> {
    let path = confine_path(state_root, Path::new(DR_STATUS_REL_PATH))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(crate::error::io_context(format!(
            "creating {}",
            parent.display()
        )))?;
    }
    write_atomic(&path, &status.to_cbor())?;
    Ok(())
}
