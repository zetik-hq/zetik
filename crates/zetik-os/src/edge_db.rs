//! Offline operations on the `zetik-edge` SQLite database file.
//!
//! The OS updater snapshots the live database before it touches the passive
//! slot, and a fallback boot restores that snapshot before `zetik-edge`
//! starts. Every connection opened here refuses to create a missing file.

// Rust guideline compliant 2026-12-12

use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::error::{OsError, io_context};

/// How long a connection waits for a lock held by the running edge.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Opens `path` read-write without creating it.
fn open_existing(path: &Path) -> Result<Connection, OsError> {
    if !path.is_file() {
        return Err(OsError::InvalidValue {
            what: "edge database",
            reason: format!("{} does not exist", path.display()),
        });
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|err| sqlite("opening", path, &err))?;
    conn.busy_timeout(BUSY_TIMEOUT)
        .map_err(|err| sqlite("configuring", path, &err))?;
    Ok(conn)
}

/// Returns the highest applied `zetik-edge` schema migration in `path`.
pub(crate) fn schema_version(path: &Path) -> Result<u32, OsError> {
    let conn = open_existing(path)?;
    conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )
    .map_err(|err| sqlite("reading the schema version of", path, &err))
}

/// Runs `PRAGMA quick_check` on `path`; `Ok(())` only when SQLite reports `ok`.
pub(crate) fn quick_check(path: &Path) -> Result<(), OsError> {
    let conn = open_existing(path)?;
    let verdict: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .map_err(|err| sqlite("checking", path, &err))?;
    if verdict == "ok" {
        Ok(())
    } else {
        Err(OsError::InvalidValue {
            what: "edge database",
            reason: format!("quick_check reported `{verdict}`"),
        })
    }
}

/// Writes a consistent copy of the live database `live` to `dest`.
///
/// `VACUUM INTO` reads one transaction-consistent view, so the edge may keep
/// running. Any stale file at `dest` is replaced, and the copy is checked.
pub(crate) fn snapshot(live: &Path, dest: &Path) -> Result<(), OsError> {
    let conn = open_existing(live)?;
    remove_if_exists(dest)?;
    let dest_text = dest.to_str().ok_or_else(|| OsError::InvalidValue {
        what: "snapshot path",
        reason: "path is not valid UTF-8".to_owned(),
    })?;
    conn.execute("VACUUM INTO ?1", [dest_text])
        .map_err(|err| sqlite("snapshotting", live, &err))?;
    drop(conn);
    quick_check(dest)
}

/// Replaces the live database `live` with a copy of `snapshot`.
///
/// Must run while `zetik-edge` is stopped. The copy is fsynced, the stale WAL
/// and shared-memory files are removed, and the copy is renamed into place.
pub(crate) fn restore(snapshot: &Path, live: &Path) -> Result<(), OsError> {
    quick_check(snapshot)?;
    let staged = live.with_extension("db.restore");
    let _ = fs::copy(snapshot, &staged).map_err(io_context(format!(
        "copying {} to {}",
        snapshot.display(),
        staged.display()
    )))?;
    fs::File::open(&staged)
        .and_then(|file| file.sync_all())
        .map_err(io_context(format!("syncing {}", staged.display())))?;
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = live.as_os_str().to_owned();
        sidecar.push(suffix);
        remove_if_exists(Path::new(&sidecar))?;
    }
    fs::rename(&staged, live).map_err(io_context(format!(
        "renaming {} to {}",
        staged.display(),
        live.display()
    )))
}

/// `print_ledger` rows of a live database that a snapshot does not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LedgerTail {
    /// Number of rows past the newest snapshot row.
    pub(crate) rows: u64,
    /// `entry_hash` of the newest of those rows, when there is one.
    pub(crate) head: Option<Vec<u8>>,
}

/// Measures the `print_ledger` rows of `live` newer than every row of `snapshot`.
pub(crate) fn ledger_tail(live: &Path, snapshot: &Path) -> Result<LedgerTail, OsError> {
    let base: i64 = open_existing(snapshot)?
        .query_row(
            "SELECT COALESCE(MAX(seq_no), 0) FROM print_ledger",
            [],
            |row| row.get(0),
        )
        .map_err(|err| sqlite("reading the ledger of", snapshot, &err))?;
    let conn = open_existing(live)?;
    let rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM print_ledger WHERE seq_no > ?1",
            [base],
            |row| row.get(0),
        )
        .map_err(|err| sqlite("reading the ledger of", live, &err))?;
    let head = if rows > 0 {
        Some(
            conn.query_row(
                "SELECT entry_hash FROM print_ledger ORDER BY seq_no DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .map_err(|err| sqlite("reading the ledger head of", live, &err))?,
        )
    } else {
        None
    };
    Ok(LedgerTail {
        rows: u64::try_from(rows).unwrap_or(0),
        head,
    })
}

/// Keeps a copy of `live` at `dest` before a restore replaces it.
///
/// A readable database is copied with [`snapshot`]; an unreadable one is
/// copied byte for byte. A missing `live` file leaves `dest` untouched.
pub(crate) fn preserve(live: &Path, dest: &Path) -> Result<(), OsError> {
    if !live.is_file() || snapshot(live, dest).is_ok() {
        return Ok(());
    }
    remove_if_exists(dest)?;
    let _ = fs::copy(live, dest).map_err(io_context(format!(
        "copying {} to {}",
        live.display(),
        dest.display()
    )))?;
    Ok(())
}

fn remove_if_exists(path: &Path) -> Result<(), OsError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(io_context(format!("removing {}", path.display()))(err)),
    }
}

fn sqlite(action: &str, path: &Path, err: &rusqlite::Error) -> OsError {
    OsError::InvalidValue {
        what: "edge database",
        reason: format!("{action} {}: {err}", path.display()),
    }
}
