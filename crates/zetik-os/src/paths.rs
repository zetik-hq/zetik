//! Symlink-safe path confinement, name validation, and atomic writes.

// Rust guideline compliant 2026-12-12

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::error::{OsError, io_context};

/// Joins `relative` under `root`, refusing escapes and symbolic links.
///
/// The relative path must be non-empty and made only of normal components:
/// absolute paths, `..`, `.`, and drive prefixes are rejected with
/// [`OsError::PathEscape`]. Every component that already exists under `root`,
/// including the final one, is checked with `symlink_metadata`; a symbolic link
/// anywhere below `root` yields [`OsError::SymlinkRefused`]. The root itself is
/// trusted as configured.
///
/// # Errors
///
/// Returns [`OsError::PathEscape`], [`OsError::SymlinkRefused`], or
/// [`OsError::Io`] when a component cannot be inspected.
pub fn confine_path(root: &Path, relative: &Path) -> Result<PathBuf, OsError> {
    let escape = || OsError::PathEscape {
        path: relative.to_string_lossy().into_owned(),
    };
    let mut joined = root.to_path_buf();
    let mut components = 0_usize;
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err(escape());
        };
        joined.push(part);
        components += 1;
        match fs::symlink_metadata(&joined) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(OsError::SymlinkRefused {
                    path: joined.to_string_lossy().into_owned(),
                });
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(io_context(format!("inspecting {}", joined.display()))(err));
            }
        }
    }
    if components == 0 {
        return Err(escape());
    }
    Ok(joined)
}

/// Checks that `name` is a single allowlisted file name ending in one of `suffixes`.
///
/// Allowed bytes are ASCII letters, digits, `.`, `_`, and `-`; the name must not
/// start with `.`, must be at most 128 bytes, and must end with one of the given
/// suffixes (any suffix when `suffixes` is empty).
///
/// # Errors
///
/// Returns [`OsError::InvalidName`] describing the first rule that failed.
pub fn validate_file_name(name: &str, suffixes: &[&str]) -> Result<(), OsError> {
    let invalid = |reason: &'static str| OsError::InvalidName {
        name: name.to_owned(),
        reason,
    };
    if name.is_empty() || name.len() > 128 {
        return Err(invalid("must be between 1 and 128 bytes"));
    }
    if name.starts_with('.') {
        return Err(invalid("must not start with a dot"));
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(invalid(
            "only ASCII letters, digits, '.', '_' and '-' are allowed",
        ));
    }
    if !suffixes.is_empty() && !suffixes.iter().any(|suffix| name.ends_with(suffix)) {
        return Err(invalid("unsupported file extension"));
    }
    Ok(())
}

/// Writes `bytes` to `path` through a synced temporary file and a rename.
///
/// The temporary file lives next to `path`, so the rename is atomic on POSIX
/// filesystems; readers see either the old or the new content, never a mix.
/// A stale temporary entry is unlinked first and the new one is created
/// exclusively, so a planted symbolic link is never followed.
///
/// # Errors
///
/// Returns [`OsError::Io`] when the parent directory is missing or a write,
/// sync, or rename fails.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), OsError> {
    let file_name = path
        .file_name()
        .ok_or_else(|| OsError::PathEscape {
            path: path.to_string_lossy().into_owned(),
        })?
        .to_string_lossy();
    let temp = path.with_file_name(format!(".{file_name}.tmp"));
    let context = || format!("writing {}", path.display());
    match fs::remove_file(&temp) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(io_context(context())(err)),
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(io_context(context()))?;
    file.write_all(bytes).map_err(io_context(context()))?;
    file.sync_all().map_err(io_context(context()))?;
    drop(file);
    fs::rename(&temp, path).map_err(io_context(context()))
}

/// Reads `path` into memory, refusing content longer than `limit` bytes.
///
/// # Errors
///
/// Returns [`OsError::InputTooLarge`] when the file holds more than `limit`
/// bytes, or [`OsError::Io`] when it cannot be read.
pub fn read_bounded(path: &Path, limit: u64, what: &'static str) -> Result<Vec<u8>, OsError> {
    let context = || format!("reading {}", path.display());
    let file = File::open(path).map_err(io_context(context()))?;
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_context(context()))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(OsError::InputTooLarge { what, limit });
    }
    Ok(bytes)
}
