//! One DR export run: snapshot, seal, export, verify, and record the status.

// Rust guideline compliant 2026-12-12

use std::path::Path;

use zetik_crypto::compute_content_hash;

use super::archive::{ZdrHeader, read_zdr_header, seal_zdr};
use super::error::DrError;
use super::export::{DrExportReceipt, DrExportTarget, export_zdr, zdr_archive_name};
use super::hex_encode;
use super::key::load_dr_public_key;
use super::snapshot::{DrLayout, collect_dr_bundle};
use super::status::{load_dr_status, save_dr_status};

/// Result of a successful [`dr_backup`] run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrBackupReport {
    /// File name of the exported archive.
    pub archive_name: String,
    /// Cleartext header of the exported archive.
    pub header: ZdrHeader,
    /// Lowercase hex SHA-512 of the whole archive file.
    pub archive_sha512: String,
    /// Where the archive was written.
    pub receipt: DrExportReceipt,
}

/// Snapshots `state_root`, seals it to the installed DR public key, and exports it.
///
/// Every run, successful or not, updates the DR status record so
/// [`super::status::DrStatus::health`] reflects the latest attempt.
///
/// # Errors
///
/// Returns the first [`DrError`] raised by the snapshot, the key load, the
/// sealing, or the export. A failure to write the status record is returned
/// only when the run itself succeeded.
pub fn dr_backup(
    state_root: &Path,
    layout: &DrLayout,
    target: &DrExportTarget,
    now_unix_ms: i64,
    source_version: &str,
) -> Result<DrBackupReport, DrError> {
    let label = target.label();
    let outcome = run(state_root, layout, target, now_unix_ms, source_version);
    let mut status = load_dr_status(state_root).unwrap_or_default();
    match &outcome {
        Ok(report) => {
            status.record_success(
                now_unix_ms,
                &label,
                &report.archive_name,
                &report.archive_sha512,
                &report.header.recovery_key_id,
            );
            save_dr_status(state_root, &status)?;
        }
        Err(err) => {
            status.record_failure(now_unix_ms, &label, &err.to_string());
            // The run error matters more than a failed status write.
            let _ = save_dr_status(state_root, &status);
        }
    }
    outcome
}

fn run(
    state_root: &Path,
    layout: &DrLayout,
    target: &DrExportTarget,
    now_unix_ms: i64,
    source_version: &str,
) -> Result<DrBackupReport, DrError> {
    let public_key = load_dr_public_key(state_root)?;
    let bundle = collect_dr_bundle(state_root, layout)?;
    let archive = seal_zdr(&bundle, &public_key, now_unix_ms, source_version)?;
    drop(bundle);
    let header = read_zdr_header(&archive)?;
    let archive_sha512 = hex_encode(compute_content_hash(&archive).as_bytes());
    let archive_name = zdr_archive_name(now_unix_ms);
    let receipt = export_zdr(target, &archive_name, &archive, now_unix_ms)?;
    Ok(DrBackupReport {
        archive_name,
        header,
        archive_sha512,
        receipt,
    })
}
