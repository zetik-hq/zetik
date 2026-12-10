//! Monotonic sync cursor persistence surviving Edge restarts and multi-day WAN outages.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::credentials::{resolve_confined_path, write_atomic_secret_file};
use crate::error::EdgeEnterpriseError;

/// Maximum accepted cursor state file size in bytes (64 KiB).
pub const MAX_CURSOR_FILE_BYTES: usize = 64 * 1024;

/// Persisted monotonic Hub-to-Edge synchronization cursors.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncCursorState {
    /// Highest applied `template_sync_log.sync_seq` from Hub.
    pub template_cursor: u64,
    /// Highest applied `lease_sync_log.sync_seq` from Hub.
    pub lease_cursor: u64,
    /// Highest Edge `print_ledger.seq_no` acknowledged by Hub.
    pub ledger_acked_seq_no: u64,
    /// Standalone serial pool identifiers already migrated to Hub control.
    pub migrated_pools: BTreeSet<String>,
}

/// Atomic file-backed store for [`SyncCursorState`] confined under a root directory.
#[derive(Debug, Clone)]
pub struct CursorStore {
    root: PathBuf,
    path: PathBuf,
}

impl CursorStore {
    /// Creates a [`CursorStore`] targeting `path` confined inside `confined_root`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError::InvalidInput`] if `path` escapes `confined_root`.
    pub fn new(
        confined_root: impl AsRef<Path>,
        path: impl AsRef<Path>,
    ) -> Result<Self, EdgeEnterpriseError> {
        let resolved = resolve_confined_path(confined_root.as_ref(), path.as_ref())?;
        Ok(Self {
            root: confined_root.as_ref().to_path_buf(),
            path: resolved,
        })
    }

    /// Loads the persisted [`SyncCursorState`], returning defaults if the file does not exist.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError::InvalidInput`] if the file is a symlink or exceeds
    /// [`MAX_CURSOR_FILE_BYTES`], or [`EdgeEnterpriseError::Io`] on read or parse failure.
    pub fn load(&self) -> Result<SyncCursorState, EdgeEnterpriseError> {
        let target = resolve_confined_path(&self.root, &self.path)?;
        if !target.exists() {
            return Ok(SyncCursorState::default());
        }
        let meta = fs::symlink_metadata(&target)
            .map_err(|err| EdgeEnterpriseError::Io(format!("stat cursor file: {err}")))?;
        if meta.file_type().is_symlink() {
            return Err(EdgeEnterpriseError::InvalidInput(
                "cursor file must not be a symlink".to_owned(),
            ));
        }
        let len = usize::try_from(meta.len()).unwrap_or(usize::MAX);
        if len > MAX_CURSOR_FILE_BYTES {
            return Err(EdgeEnterpriseError::InvalidInput(format!(
                "cursor file exceeds {MAX_CURSOR_FILE_BYTES} bytes"
            )));
        }
        let bytes = fs::read(&target)
            .map_err(|err| EdgeEnterpriseError::Io(format!("read cursor file: {err}")))?;
        serde_json::from_slice(&bytes)
            .map_err(|err| EdgeEnterpriseError::Io(format!("parse cursor JSON: {err}")))
    }

    /// Atomically persists `state` to disk.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError::InvalidInput`] if the path escapes root, or
    /// [`EdgeEnterpriseError::Io`] on serialization or filesystem failure.
    pub fn save(&self, state: &SyncCursorState) -> Result<(), EdgeEnterpriseError> {
        let target = resolve_confined_path(&self.root, &self.path)?;
        let json = serde_json::to_vec_pretty(state)
            .map_err(|err| EdgeEnterpriseError::Io(format!("serialize cursor state: {err}")))?;
        write_atomic_secret_file(&target, &json)
    }
}
