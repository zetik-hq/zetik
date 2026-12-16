//! Online SQLite snapshots and state-bundle collection for DR backups.

// Rust guideline compliant 2026-12-12

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};

use super::archive::{DrBundle, MAX_DR_PATH_COMPONENTS, validate_bundle_path};
use super::error::DrError;
use super::key::DR_PUBLIC_KEY_REL_PATH;
use crate::error::{OsError, io_context};
use crate::paths::{confine_path, read_bounded};

/// Largest single state file copied into a bundle, in bytes.
pub const MAX_DR_AUX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Most state files copied into one bundle, besides the database.
pub const MAX_DR_AUX_FILES: usize = 4_096;

/// How long a snapshot waits on a locked database before failing.
pub const DR_SNAPSHOT_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Temporary snapshot file, relative to the state root; removed after use.
const SNAPSHOT_TEMP_REL_PATH: &str = "dr/.snapshot-in-progress.db";

/// Result of [`snapshot_database`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrSnapshotInfo {
    /// Size of the snapshot file, in bytes.
    pub bytes: u64,
    /// Wall time the snapshot took.
    pub elapsed: Duration,
}

/// Which files under the state root a DR bundle carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrLayout {
    /// The `EdgeStore` database, relative to the state root.
    pub database: String,
    /// Extra files or directories to copy; missing entries are skipped.
    pub include: Vec<String>,
    /// Paths never copied, such as the per-machine node identity.
    pub exclude: Vec<String>,
}

impl DrLayout {
    /// The `/var/lib/zetik/` layout of a Zetik OS Appliance.
    ///
    /// Carries the database, its ledger signing key, the license, network
    /// drop-ins, and the DR public key. Excludes `license/node.seed` and
    /// `license/binding.cbor`, so a restored appliance mints a fresh
    /// Hardware Fingerprint.
    #[must_use]
    pub fn appliance_default() -> Self {
        Self {
            database: "zetik-edge.db".to_owned(),
            include: vec![
                "zetik-edge.db.key".to_owned(),
                "license".to_owned(),
                "network".to_owned(),
                DR_PUBLIC_KEY_REL_PATH.to_owned(),
            ],
            exclude: vec![
                LICENSE_NODE_SEED_REL_PATH.to_owned(),
                LICENSE_BINDING_REL_PATH.to_owned(),
            ],
        }
    }
}

/// Node identity seed of the license runtime, relative to the state root.
pub const LICENSE_NODE_SEED_REL_PATH: &str = "license/node.seed";

/// Hardware binding record of the license runtime, relative to the state root.
pub const LICENSE_BINDING_REL_PATH: &str = "license/binding.cbor";

/// Copies a live SQLite database to `dest` with `VACUUM INTO`, then checks it.
///
/// The source is opened read-only; in WAL mode the copy runs inside one read
/// transaction, so concurrent writers are not blocked and the copy is a
/// consistent point-in-time image. `dest` must not exist.
///
/// # Errors
///
/// Returns [`DrError::Refused`] when `dest` exists or is not UTF-8,
/// [`DrError::Database`] when SQLite fails, and [`DrError::IntegrityCheck`]
/// when the copy does not pass `PRAGMA integrity_check`.
pub fn snapshot_database(source: &Path, dest: &Path) -> Result<DrSnapshotInfo, DrError> {
    let started = Instant::now();
    if fs::symlink_metadata(dest).is_ok() {
        return Err(DrError::refused(format!(
            "snapshot destination {} already exists",
            dest.display()
        )));
    }
    let dest_text = dest
        .to_str()
        .ok_or_else(|| DrError::refused("snapshot destination path is not UTF-8"))?;
    let conn = open_read_only(source)?;
    conn.execute("VACUUM INTO ?1", [dest_text])
        .map_err(|err| DrError::database(format!("VACUUM INTO failed: {err}")))?;
    drop(conn);
    check_integrity(dest)?;
    let bytes = fs::metadata(dest)
        .map_err(io_context(format!("inspecting {}", dest.display())))?
        .len();
    Ok(DrSnapshotInfo {
        bytes,
        elapsed: started.elapsed(),
    })
}

/// Runs `PRAGMA integrity_check` on a database file opened read-only.
///
/// # Errors
///
/// Returns [`DrError::Database`] when the file cannot be opened, and
/// [`DrError::IntegrityCheck`] when SQLite reports anything but `ok`.
pub fn check_integrity(path: &Path) -> Result<(), DrError> {
    let conn = open_read_only(path)?;
    let verdict: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .map_err(|err| DrError::database(format!("integrity_check failed: {err}")))?;
    if verdict == "ok" {
        Ok(())
    } else {
        Err(DrError::IntegrityCheck { reason: verdict })
    }
}

fn open_read_only(path: &Path) -> Result<Connection, DrError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| DrError::database(format!("opening {}: {err}", path.display())))?;
    conn.busy_timeout(DR_SNAPSHOT_BUSY_TIMEOUT)
        .map_err(|err| DrError::database(format!("setting busy_timeout: {err}")))?;
    Ok(conn)
}

/// Snapshots the database and reads the layout's state files into a bundle.
///
/// Hidden files (leading `.`) are skipped. Symbolic links anywhere in the
/// layout are refused rather than followed.
///
/// # Errors
///
/// Returns [`DrError::Os`] for a symbolic link, an unsafe name, a file over
/// [`MAX_DR_AUX_FILE_BYTES`], or more than [`MAX_DR_AUX_FILES`] files, and
/// every error of [`snapshot_database`].
pub fn collect_dr_bundle(state_root: &Path, layout: &DrLayout) -> Result<DrBundle, DrError> {
    let mut files = BTreeMap::new();
    for include in &layout.include {
        validate_bundle_path(include)?;
        let path = confine_path(state_root, Path::new(include))?;
        collect_path(&path, include, layout, &mut files)?;
    }

    validate_bundle_path(&layout.database)?;
    let database_path = confine_path(state_root, Path::new(&layout.database))?;
    let temp = confine_path(state_root, Path::new(SNAPSHOT_TEMP_REL_PATH))?;
    if let Some(parent) = temp.parent() {
        fs::create_dir_all(parent).map_err(io_context(format!("creating {}", parent.display())))?;
    }
    remove_if_present(&temp)?;
    let result = snapshot_database(&database_path, &temp).and_then(|_| {
        fs::read(&temp)
            .map_err(io_context(format!("reading {}", temp.display())))
            .map_err(DrError::from)
    });
    remove_if_present(&temp)?;
    Ok(DrBundle {
        database: result?,
        files,
    })
}

fn remove_if_present(path: &PathBuf) -> Result<(), DrError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(io_context(format!("removing {}", path.display()))(err).into()),
    }
}

fn collect_path(
    path: &Path,
    rel: &str,
    layout: &DrLayout,
    files: &mut BTreeMap<String, Vec<u8>>,
) -> Result<(), DrError> {
    if layout.exclude.iter().any(|excluded| excluded == rel) {
        return Ok(());
    }
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(io_context(format!("inspecting {}", path.display()))(err).into()),
    };
    if meta.file_type().is_symlink() {
        return Err(OsError::SymlinkRefused {
            path: path.to_string_lossy().into_owned(),
        }
        .into());
    }
    if meta.is_dir() {
        if rel.split('/').count() >= MAX_DR_PATH_COMPONENTS {
            return Err(OsError::PathEscape {
                path: rel.to_owned(),
            }
            .into());
        }
        let entries =
            fs::read_dir(path).map_err(io_context(format!("listing {}", path.display())))?;
        for entry in entries {
            let entry = entry.map_err(io_context(format!("listing {}", path.display())))?;
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(|| OsError::InvalidName {
                name: name.to_string_lossy().into_owned(),
                reason: "must be UTF-8",
            })?;
            if name.starts_with('.') {
                continue;
            }
            collect_path(&entry.path(), &format!("{rel}/{name}"), layout, files)?;
        }
        return Ok(());
    }
    if !meta.is_file() {
        return Err(OsError::InvalidValue {
            what: "DR state file",
            reason: format!("{} is not a regular file", path.display()),
        }
        .into());
    }
    validate_bundle_path(rel)?;
    if meta.len() > MAX_DR_AUX_FILE_BYTES {
        return Err(OsError::InputTooLarge {
            what: "DR state file",
            limit: MAX_DR_AUX_FILE_BYTES,
        }
        .into());
    }
    if files.len() >= MAX_DR_AUX_FILES {
        return Err(OsError::InputTooLarge {
            what: "DR state file count",
            limit: u64::try_from(MAX_DR_AUX_FILES).unwrap_or(u64::MAX),
        }
        .into());
    }
    let bytes = read_bounded(path, MAX_DR_AUX_FILE_BYTES, "DR state file")?;
    files.insert(rel.to_owned(), bytes);
    Ok(())
}
