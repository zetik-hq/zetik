//! Persistent record of a staged OS update awaiting boot assessment.
//!
//! `zetik-os update` writes the journal after the passive slot and its
//! single-shot boot entry are in place. `boot-prepare` and `boot-assess` read
//! it on the next boot to decide between bless and rollback, then clear it.

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use zetik_crypto::cbor::{CborValue, DecodeLimits, decode_canonical, encode_canonical};

use crate::error::{OsError, io_context};
use crate::host::ApplianceHost;
use crate::paths::{read_bounded, write_atomic};
use crate::slot::SlotId;

/// Edge database file name under the appliance state root.
pub const EDGE_DATABASE_FILE: &str = "zetik-edge.db";

/// Directory under the state root holding pre-update database snapshots.
pub const SNAPSHOT_DIR: &str = "snapshots";

/// Pending-update journal path under the state root.
pub const UPDATE_JOURNAL_FILE: &str = "update/pending.cbor";

/// State-root file holding the edge Admin API key for the assessor.
pub const EDGE_TOKEN_FILE: &str = "edge-admin.token";

/// Largest accepted journal file.
const MAX_JOURNAL_BYTES: u64 = 4096;

/// Longest assessment failure reason kept in the journal.
pub(crate) const MAX_FAILURE_CHARS: usize = 256;

/// Journal wire format version.
const JOURNAL_FORMAT: u64 = 1;

const JOURNAL_FIELDS: [&str; 12] = [
    "journal_format",
    "slot",
    "previous_slot",
    "version",
    "previous_version",
    "snapshot",
    "snapshot_schema",
    "verity_roothash",
    "restored",
    "failure",
    "dropped_ledger_rows",
    "dropped_ledger_head",
];

/// Prefix of the file keeping the database a snapshot restore replaced.
pub(crate) const DISCARDED_DATABASE_PREFIX: &str = "discarded-";

/// A staged update waiting for the boot assessment of its slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingUpdate {
    /// Slot holding the new release.
    pub slot: SlotId,
    /// Slot that ran when the update was staged; the rollback target.
    pub previous_slot: SlotId,
    /// Version of the new release.
    pub version: String,
    /// Version of the release that staged the update, when it had a boot entry.
    pub previous_version: Option<String>,
    /// Snapshot file name under [`SNAPSHOT_DIR`].
    pub snapshot: String,
    /// Edge schema version captured in the snapshot.
    pub snapshot_schema: u32,
    /// `dm-verity` root hash of the new release.
    pub verity_roothash: Vec<u8>,
    /// `true` once a fallback boot restored the snapshot over the live database.
    pub restored: bool,
    /// Why the new slot failed its boot assessment, once it has.
    pub failure: Option<String>,
    /// Ledger rows the snapshot restore dropped, when it could count them.
    ///
    /// Written only by the fallback boot. The replaced database stays under
    /// [`SNAPSHOT_DIR`] as `discarded-<version>.sqlite`.
    pub dropped_ledger_rows: Option<u64>,
    /// `entry_hash` of the newest ledger row the snapshot restore dropped.
    pub dropped_ledger_head: Option<Vec<u8>>,
}

impl PendingUpdate {
    /// Reads the journal of `host`, if an update is pending.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidValue`] for a corrupt journal, or
    /// [`OsError::Io`] when it cannot be read.
    pub fn load(host: &dyn ApplianceHost) -> Result<Option<Self>, OsError> {
        let path = journal_path(host)?;
        match fs::symlink_metadata(&path) {
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(io_context(format!("reading {}", path.display()))(err)),
        }
        let raw = read_bounded(&path, MAX_JOURNAL_BYTES, "update journal")?;
        Self::from_cbor(&raw).map(Some)
    }

    /// Writes this record as the journal of `host`, atomically.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] when the journal cannot be written.
    pub(crate) fn store(&self, host: &dyn ApplianceHost) -> Result<(), OsError> {
        let path = journal_path(host)?;
        ensure_parent(&path)?;
        write_atomic(&path, &self.to_cbor())
    }

    /// Removes the journal of `host`, if any.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] when the journal cannot be removed.
    pub(crate) fn clear(host: &dyn ApplianceHost) -> Result<(), OsError> {
        let path = journal_path(host)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(io_context(format!("removing {}", path.display()))(err)),
        }
    }

    fn to_cbor(&self) -> Vec<u8> {
        let mut map = BTreeMap::new();
        let _ = map.insert(
            "journal_format".to_owned(),
            CborValue::Unsigned(JOURNAL_FORMAT),
        );
        let _ = map.insert(
            "slot".to_owned(),
            CborValue::Text(self.slot.as_str().to_owned()),
        );
        let _ = map.insert(
            "previous_slot".to_owned(),
            CborValue::Text(self.previous_slot.as_str().to_owned()),
        );
        let _ = map.insert("version".to_owned(), CborValue::Text(self.version.clone()));
        let _ = map.insert(
            "previous_version".to_owned(),
            self.previous_version
                .clone()
                .map_or(CborValue::Null, CborValue::Text),
        );
        let _ = map.insert(
            "snapshot".to_owned(),
            CborValue::Text(self.snapshot.clone()),
        );
        let _ = map.insert(
            "snapshot_schema".to_owned(),
            CborValue::Unsigned(u64::from(self.snapshot_schema)),
        );
        let _ = map.insert(
            "verity_roothash".to_owned(),
            CborValue::Bytes(self.verity_roothash.clone()),
        );
        let _ = map.insert("restored".to_owned(), CborValue::Bool(self.restored));
        let _ = map.insert(
            "failure".to_owned(),
            self.failure.as_deref().map_or(CborValue::Null, |reason| {
                CborValue::Text(truncate(reason, MAX_FAILURE_CHARS))
            }),
        );
        // Optional fields stay absent when unset, so an older release can
        // still read a journal it wrote itself.
        if let Some(rows) = self.dropped_ledger_rows {
            let _ = map.insert("dropped_ledger_rows".to_owned(), CborValue::Unsigned(rows));
        }
        if let Some(head) = &self.dropped_ledger_head {
            let _ = map.insert(
                "dropped_ledger_head".to_owned(),
                CborValue::Bytes(head.clone()),
            );
        }
        encode_canonical(&CborValue::Map(map))
    }

    fn from_cbor(raw: &[u8]) -> Result<Self, OsError> {
        let limits = DecodeLimits::new(usize::try_from(MAX_JOURNAL_BYTES).unwrap_or(4096), 2);
        let value = decode_canonical(raw, &limits)
            .map_err(|err| corrupt(format!("not canonical CBOR: {err}")))?;
        let map = value
            .as_map()
            .ok_or_else(|| corrupt("top level is not a map".to_owned()))?;
        if let Some(unknown) = map.keys().find(|k| !JOURNAL_FIELDS.contains(&k.as_str())) {
            return Err(corrupt(format!("unknown field `{unknown}`")));
        }
        let field = |key: &str| {
            map.get(key)
                .ok_or_else(|| corrupt(format!("missing field `{key}`")))
        };
        let text = |key: &str| {
            field(key)?
                .as_text()
                .map(ToOwned::to_owned)
                .ok_or_else(|| corrupt(format!("`{key}` is not text")))
        };
        let slot = |key: &str| {
            let token = text(key)?;
            SlotId::parse(&token).ok_or_else(|| corrupt(format!("`{key}` is not a slot")))
        };
        if field("journal_format")?.as_u64() != Some(JOURNAL_FORMAT) {
            return Err(corrupt("unsupported journal_format".to_owned()));
        }
        let previous_version = match field("previous_version")? {
            CborValue::Null => None,
            CborValue::Text(version) => Some(version.clone()),
            _ => return Err(corrupt("`previous_version` is not text".to_owned())),
        };
        let failure = match field("failure")? {
            CborValue::Null => None,
            CborValue::Text(reason) => Some(reason.clone()),
            _ => return Err(corrupt("`failure` is not text".to_owned())),
        };
        let snapshot = text("snapshot")?;
        if snapshot.is_empty()
            || !snapshot
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            || snapshot.starts_with('.')
        {
            return Err(corrupt("`snapshot` is not a plain file name".to_owned()));
        }
        Ok(Self {
            slot: slot("slot")?,
            previous_slot: slot("previous_slot")?,
            version: text("version")?,
            previous_version,
            snapshot,
            snapshot_schema: field("snapshot_schema")?
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| corrupt("`snapshot_schema` out of range".to_owned()))?,
            verity_roothash: field("verity_roothash")?
                .as_bytes()
                .ok_or_else(|| corrupt("`verity_roothash` is not bytes".to_owned()))?
                .to_vec(),
            restored: field("restored")?
                .as_bool()
                .ok_or_else(|| corrupt("`restored` is not a boolean".to_owned()))?,
            failure,
            dropped_ledger_rows: map
                .get("dropped_ledger_rows")
                .map(|value| {
                    value
                        .as_u64()
                        .ok_or_else(|| corrupt("`dropped_ledger_rows` is not a count".to_owned()))
                })
                .transpose()?,
            dropped_ledger_head: map
                .get("dropped_ledger_head")
                .map(|value| {
                    value
                        .as_bytes()
                        .map(<[u8]>::to_vec)
                        .ok_or_else(|| corrupt("`dropped_ledger_head` is not bytes".to_owned()))
                })
                .transpose()?,
        })
    }
}

/// Keeps the first `max` characters of `text`.
pub(crate) fn truncate(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Resolves the pending-update journal path of `host`.
fn journal_path(host: &dyn ApplianceHost) -> Result<PathBuf, OsError> {
    host.state_path(Path::new(UPDATE_JOURNAL_FILE))
}

/// Creates the parent directory of a confined state `path`.
pub(crate) fn ensure_parent(path: &Path) -> Result<(), OsError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_context(format!("creating {}", parent.display())))?;
    }
    Ok(())
}

fn corrupt(reason: String) -> OsError {
    OsError::InvalidValue {
        what: "update journal",
        reason,
    }
}
