//! Export of sealed `.zdr` archives to a mounted directory or an S3 Object Lock bucket.

// Rust guideline compliant 2026-12-12

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use zetik_crypto::compute_content_hash;

use super::archive::MAX_ZDR_ARCHIVE_BYTES;
use super::error::DrError;
use super::s3::S3ObjectLockTarget;
use crate::error::{OsError, io_context};
use crate::paths::{confine_path, read_bounded, validate_file_name};

/// File extension of a DR snapshot archive.
pub const ZDR_EXTENSION: &str = ".zdr";

/// Where a sealed `.zdr` archive is exported.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum DrExportTarget {
    /// A local or mounted (SMB/NFS) directory.
    Directory(PathBuf),
    /// An S3 bucket with Object Lock enabled.
    S3(S3ObjectLockTarget),
}

impl DrExportTarget {
    /// Returns a short human-readable label, without credentials.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Directory(dir) => format!("dir:{}", dir.display()),
            Self::S3(target) => format!("s3:{}", target.bucket()),
        }
    }
}

/// Where an archive landed after a successful export.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DrExportLocation {
    /// Absolute path of the written file.
    File(PathBuf),
    /// Bucket and object key holding the archive.
    S3Object {
        /// Bucket name.
        bucket: String,
        /// Object key.
        key: String,
        /// Object Lock retain-until date (RFC 3339).
        retain_until: String,
    },
}

/// Outcome of a successful [`export_zdr`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrExportReceipt {
    /// Where the archive was written.
    pub location: DrExportLocation,
    /// Archive size, in bytes.
    pub bytes: u64,
}

/// Returns the canonical archive file name for a snapshot taken at `created_at_unix_ms`.
#[must_use]
pub fn zdr_archive_name(created_at_unix_ms: i64) -> String {
    let rfc = zetik_edge::format_unix_ms_rfc3339(created_at_unix_ms);
    let compact: String = rfc.chars().take(19).filter(char::is_ascii_digit).collect();
    let (date, time) = compact.split_at(compact.len().min(8));
    format!("zetik-dr-{date}T{time}Z{ZDR_EXTENSION}")
}

/// Exports `archive` as `name` to `target`.
///
/// # Errors
///
/// See [`export_zdr_to_dir`] and [`S3ObjectLockTarget::put_object_locked`].
pub fn export_zdr(
    target: &DrExportTarget,
    name: &str,
    archive: &[u8],
    now_unix_ms: i64,
) -> Result<DrExportReceipt, DrError> {
    match target {
        DrExportTarget::Directory(dir) => export_zdr_to_dir(dir, name, archive),
        DrExportTarget::S3(s3) => {
            validate_file_name(name, &[ZDR_EXTENSION])?;
            let receipt = s3.put_object_locked(name, archive, now_unix_ms)?;
            Ok(DrExportReceipt {
                location: DrExportLocation::S3Object {
                    bucket: s3.bucket().to_owned(),
                    key: receipt.object_key,
                    retain_until: receipt.retain_until,
                },
                bytes: u64::try_from(archive.len()).unwrap_or(u64::MAX),
            })
        }
    }
}

/// Writes `archive` as `dir/name`, then reads it back and compares digests.
///
/// The directory itself must not be a symbolic link, the name must be an
/// allowlisted `.zdr` file name, and an existing file is never replaced.
///
/// # Errors
///
/// Returns [`DrError::Os`] for a symlinked or missing directory, an invalid
/// name, an existing destination, or an I/O failure, and
/// [`DrError::Refused`] when the read-back digest differs.
pub fn export_zdr_to_dir(
    dir: &Path,
    name: &str,
    archive: &[u8],
) -> Result<DrExportReceipt, DrError> {
    validate_file_name(name, &[ZDR_EXTENSION])?;
    let meta =
        fs::symlink_metadata(dir).map_err(io_context(format!("inspecting {}", dir.display())))?;
    if meta.file_type().is_symlink() {
        return Err(OsError::SymlinkRefused {
            path: dir.to_string_lossy().into_owned(),
        }
        .into());
    }
    if !meta.is_dir() {
        return Err(DrError::refused(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    let dest = confine_path(dir, Path::new(name))?;
    let temp = confine_path(dir, Path::new(&format!("{name}.partial")))?;
    let context = || format!("exporting {}", dest.display());
    if fs::symlink_metadata(&dest).is_ok() {
        return Err(DrError::refused(format!(
            "{} already exists",
            dest.display()
        )));
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(io_context(context()))?;
    let written = file
        .write_all(archive)
        .and_then(|()| file.sync_all())
        .map_err(io_context(context()));
    drop(file);
    if let Err(err) = written {
        let _ = fs::remove_file(&temp);
        return Err(err.into());
    }
    if fs::symlink_metadata(&dest).is_ok() {
        let _ = fs::remove_file(&temp);
        return Err(DrError::refused(format!(
            "{} already exists",
            dest.display()
        )));
    }
    fs::rename(&temp, &dest).map_err(io_context(context()))?;
    let back = read_bounded(&dest, MAX_ZDR_ARCHIVE_BYTES, "exported .zdr archive")?;
    if compute_content_hash(&back) != compute_content_hash(archive) {
        return Err(DrError::refused(format!(
            "read-back of {} does not match the sealed archive",
            dest.display()
        )));
    }
    Ok(DrExportReceipt {
        location: DrExportLocation::File(dest),
        bytes: u64::try_from(archive.len()).unwrap_or(u64::MAX),
    })
}
