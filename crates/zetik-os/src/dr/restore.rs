//! Restore of a `.zdr` archive onto a clean appliance state directory.

// Rust guideline compliant 2026-12-12

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use zetik_crypto::SymmetricKey;
use zetik_edge::ledger::verify_ledger_file;

use super::archive::{ZdrHeader, open_zdr, read_zdr_file, validate_bundle_path};
use super::error::DrError;
use super::key::DrRecoveryKey;
use super::snapshot::{
    DrLayout, LICENSE_BINDING_REL_PATH, LICENSE_NODE_SEED_REL_PATH, check_integrity,
};
use crate::error::{OsError, io_context};
use crate::paths::confine_path;

/// Length of the fresh license node seed written on restore, in bytes.
pub const LICENSE_NODE_SEED_LEN: usize = 32;

/// Suffix of the directory that keeps a non-empty previous state after restore.
pub const PRE_RESTORE_SUFFIX: &str = ".pre-restore";

/// Suffix of the staging directory a restore is assembled in.
pub const RESTORE_STAGING_SUFFIX: &str = ".restore-staging";

/// Directory renames performed by the final restore swap.
///
/// The swap is two renames (target aside, staging into place). This seam lets
/// tests fail one of them and observe the rollback; production code uses
/// [`StdRestoreSwapFs`].
pub trait RestoreSwapFs {
    /// Renames `from` to `to`, like [`std::fs::rename`].
    ///
    /// # Errors
    ///
    /// Returns the underlying I/O error.
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()>;
}

/// [`RestoreSwapFs`] over [`std::fs::rename`].
#[derive(Debug, Clone, Copy, Default)]
pub struct StdRestoreSwapFs;

impl RestoreSwapFs for StdRestoreSwapFs {
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        fs::rename(from, to)
    }
}

/// Outcome of a successful restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrRestoreReport {
    /// Header of the restored archive.
    pub header: ZdrHeader,
    /// Entries in the restored `print_ledger`, all hash-chain verified.
    pub ledger_entries: u64,
    /// Entries carrying a verified PQC seal.
    pub sealed_entries: u64,
    /// State files restored next to the database.
    pub restored_files: usize,
    /// Where a non-empty previous state directory was moved, if any.
    pub previous_state: Option<PathBuf>,
    /// Wall-clock duration of the whole restore.
    pub elapsed: Duration,
}

/// Reads, decrypts, verifies, and installs the `.zdr` archive at `archive_path`.
///
/// # Errors
///
/// See [`read_zdr_file`] and [`restore_zdr_bytes`].
pub fn restore_zdr(
    archive_path: &Path,
    key: &DrRecoveryKey,
    target_state_root: &Path,
    layout: &DrLayout,
) -> Result<DrRestoreReport, DrError> {
    let started = Instant::now();
    let archive = read_zdr_file(archive_path)?;
    let mut report = restore_zdr_bytes(&archive, key, target_state_root, layout)?;
    report.elapsed = started.elapsed();
    Ok(report)
}

/// Decrypts and verifies `archive`, then installs it as `target_state_root`.
///
/// The bundle is written to a sibling staging directory and checked there
/// (`PRAGMA integrity_check` and the `print_ledger` hash chain). A fresh
/// license node seed is written and any license binding is dropped, so the
/// restored node derives a new Hardware Fingerprint. Only then is the staging
/// directory renamed into place. An empty target is replaced; a non-empty one
/// is first moved aside to `<target>.pre-restore`.
///
/// # Errors
///
/// Returns every error of [`open_zdr`], [`DrError::Refused`] when the target is
/// not a directory, is a symbolic link, or a staging or pre-restore directory
/// already exists, [`DrError::IntegrityCheck`] or [`DrError::LedgerVerification`]
/// when the restored database fails verification, and [`DrError::Os`] for I/O
/// failures. On any error before the final rename, the target is untouched; if
/// the final rename fails, the previous state is put back (see
/// [`restore_zdr_bytes_with`]).
pub fn restore_zdr_bytes(
    archive: &[u8],
    key: &DrRecoveryKey,
    target_state_root: &Path,
    layout: &DrLayout,
) -> Result<DrRestoreReport, DrError> {
    restore_zdr_bytes_with(archive, key, target_state_root, layout, &StdRestoreSwapFs)
}

/// [`restore_zdr_bytes`] with the swap renames going through `swap_fs`.
///
/// When installing the staging directory fails after a non-empty target was
/// moved to `<target>.pre-restore`, the previous directory is renamed back;
/// an empty target that was removed is recreated. The staging directory is
/// removed either way, so the restore can be retried.
///
/// # Errors
///
/// As [`restore_zdr_bytes`]. A failed install is reported as
/// [`DrError::Os`] with [`OsError::Io`] whose context says whether the previous
/// state was put back.
pub fn restore_zdr_bytes_with(
    archive: &[u8],
    key: &DrRecoveryKey,
    target_state_root: &Path,
    layout: &DrLayout,
    swap_fs: &dyn RestoreSwapFs,
) -> Result<DrRestoreReport, DrError> {
    let started = Instant::now();
    let plan = RestorePlan::new(target_state_root)?;
    let contents = open_zdr(archive, key)?;

    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder
        .create(&plan.staging)
        .map_err(io_context(format!("creating {}", plan.staging.display())))?;
    let staged = stage(&plan.staging, &contents.bundle, layout);
    let verified = staged.and_then(|files| {
        let database = confine_path(&plan.staging, Path::new(&layout.database))?;
        check_integrity(&database)?;
        let ledger =
            verify_ledger_file(&database, None).map_err(|err| DrError::LedgerVerification {
                reason: err.to_string(),
            })?;
        write_fresh_identity(&plan.staging)?;
        Ok((files, ledger))
    });
    let (restored_files, ledger) = match verified {
        Ok(ok) => ok,
        Err(err) => {
            let _ = fs::remove_dir_all(&plan.staging);
            return Err(err);
        }
    };

    let previous_state = plan.swap(swap_fs)?;
    Ok(DrRestoreReport {
        header: contents.header,
        ledger_entries: ledger.total_entries,
        sealed_entries: ledger.sealed_entries,
        restored_files,
        previous_state,
        elapsed: started.elapsed(),
    })
}

/// Paths of one restore: the target, its staging sibling, and its backup sibling.
struct RestorePlan {
    target: PathBuf,
    staging: PathBuf,
    previous: PathBuf,
    target_is_empty: Option<bool>,
}

impl RestorePlan {
    fn new(target: &Path) -> Result<Self, DrError> {
        let name = target
            .file_name()
            .ok_or_else(|| DrError::refused("restore target has no directory name"))?;
        let parent = match target.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let sibling = |prefix: &str, suffix: &str| {
            let mut file_name = OsString::from(prefix);
            file_name.push(name);
            file_name.push(suffix);
            parent.join(file_name)
        };
        let staging = sibling(".", RESTORE_STAGING_SUFFIX);
        let previous = sibling("", PRE_RESTORE_SUFFIX);
        let target_is_empty = match fs::symlink_metadata(target) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(OsError::SymlinkRefused {
                    path: target.to_string_lossy().into_owned(),
                }
                .into());
            }
            Ok(meta) if !meta.is_dir() => {
                return Err(DrError::refused(format!(
                    "restore target {} is not a directory",
                    target.display()
                )));
            }
            Ok(_) => Some(
                fs::read_dir(target)
                    .map_err(io_context(format!("listing {}", target.display())))?
                    .next()
                    .is_none(),
            ),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => {
                return Err(io_context(format!("inspecting {}", target.display()))(err).into());
            }
        };
        for (what, path) in [("staging", &staging), ("pre-restore", &previous)] {
            if fs::symlink_metadata(path).is_ok() {
                return Err(DrError::refused(format!(
                    "{what} directory {} already exists; remove it first",
                    path.display()
                )));
            }
        }
        Ok(Self {
            target: target.to_path_buf(),
            staging,
            previous,
            target_is_empty,
        })
    }

    /// Moves the verified staging directory into place; two renames, not one.
    ///
    /// If the install rename fails, the previous state is put back.
    fn swap(&self, swap_fs: &dyn RestoreSwapFs) -> Result<Option<PathBuf>, DrError> {
        let aside = |err| {
            let _ = fs::remove_dir_all(&self.staging);
            io_context(format!("moving {} aside", self.target.display()))(err)
        };
        let moved = match self.target_is_empty {
            Some(true) => {
                fs::remove_dir(&self.target).map_err(aside)?;
                None
            }
            Some(false) => {
                swap_fs
                    .rename(&self.target, &self.previous)
                    .map_err(aside)?;
                Some(self.previous.clone())
            }
            None => None,
        };
        if let Err(err) = swap_fs.rename(&self.staging, &self.target) {
            let rollback = match (&moved, self.target_is_empty) {
                (Some(previous), _) => swap_fs.rename(previous, &self.target),
                (None, Some(true)) => fs::create_dir(&self.target),
                (None, _) => Ok(()),
            };
            let _ = fs::remove_dir_all(&self.staging);
            let outcome = match rollback {
                Ok(()) => "previous state put back".to_owned(),
                Err(rollback_err) => format!(
                    "previous state NOT put back ({rollback_err}); it is kept at {}",
                    self.previous.display()
                ),
            };
            return Err(
                io_context(format!("installing {}; {outcome}", self.target.display()))(err).into(),
            );
        }
        Ok(moved)
    }
}

fn stage(
    staging: &Path,
    bundle: &super::archive::DrBundle,
    layout: &DrLayout,
) -> Result<usize, DrError> {
    validate_bundle_path(&layout.database)?;
    write_new(
        &confine_path(staging, Path::new(&layout.database))?,
        &bundle.database,
    )?;
    let mut restored = 0_usize;
    for (rel, bytes) in &bundle.files {
        validate_bundle_path(rel)?;
        let identity = rel == LICENSE_NODE_SEED_REL_PATH || rel == LICENSE_BINDING_REL_PATH;
        if identity
            || layout.exclude.iter().any(|excluded| excluded == rel)
            || *rel == layout.database
        {
            continue;
        }
        let path = confine_path(staging, Path::new(rel))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(io_context(format!("creating {}", parent.display())))?;
        }
        write_new(&path, bytes)?;
        restored += 1;
    }
    Ok(restored)
}

/// Writes a fresh random license node seed so the node gets a new fingerprint.
fn write_fresh_identity(staging: &Path) -> Result<(), DrError> {
    let path = confine_path(staging, Path::new(LICENSE_NODE_SEED_REL_PATH))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_context(format!("creating {}", parent.display())))?;
    }
    let random = SymmetricKey::generate().map_err(|err| DrError::Crypto {
        reason: format!("random source failed: {err}"),
    })?;
    write_new(&path, &random.as_bytes()[..LICENSE_NODE_SEED_LEN])
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), DrError> {
    let context = || format!("restoring {}", path.display());
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(io_context(context()))?;
    file.write_all(bytes).map_err(io_context(context()))?;
    file.sync_all().map_err(io_context(context()))?;
    Ok(())
}
