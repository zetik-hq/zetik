//! Watched folder capture, capture comparison, and raw stream purge of shadow campaigns.
//!
//! A watched folder is the second capture source of a campaign, next to its TCP
//! sinks. Every capture is compared when it is recorded: the legacy stream is
//! interpreted into a reference raster and checked against the Zetik rendering of
//! its import. The comparison can be run again on the stored streams while the
//! campaign is open. Once a campaign has been closed for the configured delay, its
//! raw streams are deleted and only metadata and verdicts remain.

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;
use tracing::{Level, event};
use zetik_crypto::compute_sha256;
use zetik_ir::DocumentId;
use zetik_migrate::{
    Equivalence, ImportOptions, LegacyLanguage, LegacyStream, detect_language, import, parse_tspl,
    parse_zpl, split_labels,
};
use zetik_render::ThermalHeadProfile;

use crate::entitlement::EdgeCapability;
use crate::error::EdgeError;
use crate::legacy_import::read_bounded;
use crate::server::EdgeServer;
use crate::shadow::{
    NewShadowCapture, ShadowCampaignRecord, ShadowCampaignStatus, ShadowCaptureOutcome,
    ShadowComparisonSummary, ShadowLanguage, ShadowPurgeReport, ShadowVerdict,
};

/// ZPL host status probe a sender appends to a label; it prints nothing.
const HOST_STATUS_QUERY: &[u8] = b"~HS";

/// Largest dropped file that becomes a capture, in bytes.
///
/// The same bound as the bytes a sink session buffers for one capture.
const MAX_DROPPED_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Largest count of labels compared in one capture.
const MAX_COMPARED_LABELS: usize = 4096;

/// Largest total of command bytes compared in one capture, over all its labels.
///
/// Each label is compared together with the printer state earlier labels left, so
/// the total can exceed the size of the capture. Eight times the largest capture
/// leaves room for a downloaded graphic that many labels recall.
const MAX_COMPARED_BYTES: usize = 8 * 16 * 1024 * 1024;

/// Shortest interval the maintenance task accepts between two passes.
const MIN_MAINTENANCE_INTERVAL: Duration = Duration::from_millis(10);

/// What a scan saw of one dropped file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SeenFile {
    len: u64,
    modified: Option<SystemTime>,
    /// True once this exact file content was dealt with and stays in the folder: it
    /// became a capture but could not be removed, it is too large to be one, or it
    /// is in no language the comparison reads.
    captured: bool,
}

/// What became of one stable dropped file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DroppedFile {
    /// The file became a capture and left the folder.
    CapturedAndRemoved,
    /// The file became a capture but could not be removed from the folder.
    CapturedAndKept,
    /// The file is not a capture yet: it changed, vanished, or capture is stopped.
    NotCaptured,
    /// The file names no language and its content holds neither ZPL II nor TSPL.
    NotALabelStream,
}

/// Dropped files seen by the previous scan, keyed by path.
pub(crate) type SeenFiles = BTreeMap<PathBuf, SeenFile>;

/// Compares every label of one legacy stream against the Zetik rendering of its import.
///
/// The verdict of the stream is the worst verdict of its labels: one label that is not
/// equivalent makes the stream [`ShadowVerdict::NotEquivalent`], and otherwise one label
/// that cannot be interpreted in full makes it [`ShadowVerdict::Incomplete`]. A stream
/// without a label, or with more labels than the comparison accepts
/// ([`MAX_COMPARED_LABELS`], [`MAX_COMPARED_BYTES`]), is incomplete, never equivalent.
pub(crate) fn compare_shadow_stream(
    language: ShadowLanguage,
    dpi: u32,
    stream: &[u8],
) -> ShadowVerdict {
    let Some(profile) = shadow_head_profile(dpi) else {
        return ShadowVerdict::Incomplete;
    };
    let parsed = parse_shadow_stream(language, stream);
    let options = shadow_import_options(stream, profile);
    let mut worst: Option<ShadowVerdict> = None;
    let mut compared_bytes = 0_usize;
    for (index, label) in split_labels(&parsed).enumerate() {
        compared_bytes = label
            .commands
            .iter()
            .map(|command| command.name.len() + command.params.len())
            .fold(compared_bytes, usize::saturating_add);
        if index >= MAX_COMPARED_LABELS || compared_bytes > MAX_COMPARED_BYTES {
            // The labels left are not compared: what was proven so far is not enough.
            return match worst {
                Some(ShadowVerdict::NotEquivalent) => ShadowVerdict::NotEquivalent,
                _ => ShadowVerdict::Incomplete,
            };
        }
        let outcome = import(&label, &options)
            .ok()
            .and_then(|imported| imported.report.verdict)
            .map(|verdict| verdict.outcome);
        match outcome {
            // A proven difference is final, whatever the other labels are.
            Some(Equivalence::NotEquivalent) => return ShadowVerdict::NotEquivalent,
            Some(Equivalence::Equivalent) => {
                worst.get_or_insert(ShadowVerdict::Equivalent);
            }
            Some(Equivalence::Incomplete) | None => worst = Some(ShadowVerdict::Incomplete),
        }
    }
    worst.unwrap_or(ShadowVerdict::Incomplete)
}

/// Returns the thermal head profile of a print density the comparison supports.
pub(crate) fn shadow_head_profile(dpi: u32) -> Option<ThermalHeadProfile> {
    match dpi {
        203 => Some(ThermalHeadProfile::Dpi203),
        300 => Some(ThermalHeadProfile::Dpi300),
        600 => Some(ThermalHeadProfile::Dpi600),
        _ => None,
    }
}

/// Parses a captured stream the way the comparison reads it.
pub(crate) fn parse_shadow_stream(language: ShadowLanguage, stream: &[u8]) -> LegacyStream {
    match language {
        ShadowLanguage::Zpl => parse_zpl(&without_host_status_queries(stream)),
        ShadowLanguage::Tspl => parse_tspl(stream),
    }
}

/// Returns the import options of a captured stream.
///
/// The document identifier is derived from the stream so a re-run is repeatable.
pub(crate) fn shadow_import_options(stream: &[u8], profile: ThermalHeadProfile) -> ImportOptions {
    let digest = compute_sha256(stream);
    let mut id = [0_u8; 16];
    id.copy_from_slice(&digest[..16]);
    ImportOptions::new(DocumentId::from_bytes(id)).with_profile(profile)
}

/// Returns `stream` without its `~HS` probes, in either letter case.
fn without_host_status_queries(stream: &[u8]) -> Vec<u8> {
    let mut label = Vec::with_capacity(stream.len());
    let mut rest = stream;
    while !rest.is_empty() {
        if rest.len() >= HOST_STATUS_QUERY.len()
            && rest[..HOST_STATUS_QUERY.len()].eq_ignore_ascii_case(HOST_STATUS_QUERY)
        {
            rest = &rest[HOST_STATUS_QUERY.len()..];
        } else {
            label.push(rest[0]);
            rest = &rest[1..];
        }
    }
    label
}

/// Names the printer language of a dropped file from its extension, then its content.
///
/// A `.zpl` or `.tspl` extension is the sender's own statement and wins. Any other
/// file is read the way the import reads it ([`detect_language`]); `None` means the
/// content holds no marker of either language, so the file is not a label stream.
fn dropped_file_language(path: &Path, stream: &[u8]) -> Option<ShadowLanguage> {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("zpl") => Some(ShadowLanguage::Zpl),
        Some("tspl") => Some(ShadowLanguage::Tspl),
        _ => detect_language(stream).map(|language| match language {
            LegacyLanguage::Zpl => ShadowLanguage::Zpl,
            LegacyLanguage::Tspl => ShadowLanguage::Tspl,
        }),
    }
}

/// True for names a sender uses while it is still writing the file.
fn is_transient_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return true;
    };
    name.starts_with('.')
        || path.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("tmp") || extension.eq_ignore_ascii_case("part")
        })
}

impl EdgeServer {
    /// Sets or clears the watched folder of an open campaign.
    ///
    /// Files dropped in the folder become captures of the campaign and are then
    /// deleted, so the folder must be an existing directory under the configured
    /// [`shadow_drop_root`](crate::EdgeServerConfig::shadow_drop_root) and outside
    /// the edge data directory. The folder is stored under its canonical path, with
    /// symbolic links resolved. Two open campaigns cannot watch the same folder.
    ///
    /// A dropped file does not declare its print density, so `dpi` does, for every
    /// file of the folder: its captures are compared and certified at this density.
    /// The campaign keeps its current density, 203 dpi at first, when `dpi` is
    /// `None`. A density other than 203, 300 or 600 dpi is stored, and its captures
    /// are [`ShadowVerdict::Incomplete`].
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if no drop root is configured, the path is
    /// not an absolute path of a directory under it, or `dpi` is zero,
    /// [`EdgeError::NotFound`] if the campaign does not exist, and
    /// [`EdgeError::Conflict`] if it is closed or another open campaign already
    /// watches this folder.
    pub fn set_shadow_watched_folder(
        &self,
        campaign_id: &str,
        path: Option<&str>,
        dpi: Option<u32>,
    ) -> Result<ShadowCampaignRecord, EdgeError> {
        let Some(requested) = path.map(str::trim).filter(|path| !path.is_empty()) else {
            return self
                .store()
                .set_shadow_watched_folder(campaign_id, None, dpi);
        };
        let folder = self.resolve_shadow_drop_folder(Path::new(requested))?;
        let Some(folder) = folder.to_str() else {
            return Err(EdgeError::BadRequest(
                "shadow watched folder path must be valid UTF-8".to_owned(),
            ));
        };
        self.store()
            .set_shadow_watched_folder(campaign_id, Some(folder), dpi)
    }

    /// Resolves a watched folder to its canonical path and checks where it sits.
    fn resolve_shadow_drop_folder(&self, requested: &Path) -> Result<PathBuf, EdgeError> {
        let Some(root) = self.shadow_drop_root() else {
            return Err(EdgeError::BadRequest(
                "no shadow drop root is configured on this edge, so no folder can be watched"
                    .to_owned(),
            ));
        };
        if !requested.is_absolute() {
            return Err(EdgeError::BadRequest(
                "shadow watched folder must be an absolute path".to_owned(),
            ));
        }
        let root = fs::canonicalize(root).map_err(|err| {
            EdgeError::BadRequest(format!("the shadow drop root cannot be resolved: {err}"))
        })?;
        let folder = fs::canonicalize(requested).map_err(|err| {
            EdgeError::BadRequest(format!("shadow watched folder cannot be resolved: {err}"))
        })?;
        if !folder.is_dir() {
            return Err(EdgeError::BadRequest(
                "shadow watched folder must be a directory".to_owned(),
            ));
        }
        if !folder.starts_with(&root) {
            return Err(EdgeError::BadRequest(
                "shadow watched folder must sit under the shadow drop root".to_owned(),
            ));
        }
        let data_dir = self
            .store()
            .shadow_capture_dir()
            .parent()
            .and_then(|dir| fs::canonicalize(dir).ok());
        if let Some(data_dir) = data_dir
            && (folder.starts_with(&data_dir) || data_dir.starts_with(&folder))
        {
            return Err(EdgeError::BadRequest(
                "shadow watched folder must not hold or sit in the edge data directory".to_owned(),
            ));
        }
        Ok(folder)
    }

    /// Captures the files dropped in the watched folders of open campaigns.
    ///
    /// A file becomes a capture once two scans in a row see it with the same size
    /// and modification time, so a file still being written is left alone. A
    /// captured file is removed from the folder. Hidden files, `.tmp` and `.part`
    /// files, empty files and directories are ignored. A file over 16 MiB is never
    /// read: it is logged once and left in the folder. Returns the number of
    /// captures stored. Does nothing when the license policy does not enable
    /// shadow campaigns.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] if the campaigns cannot be listed. A folder
    /// or file that cannot be read is logged and skipped.
    pub fn scan_shadow_watched_folders(&self) -> Result<u64, EdgeError> {
        if !self.has_capability(EdgeCapability::ShadowCampaigns) {
            return Ok(0);
        }
        let campaigns = self.store().list_shadow_watching_campaigns()?;
        let mut seen = self
            .shadow_seen_files()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut now_seen = SeenFiles::new();
        let mut stored = 0_u64;
        for campaign in &campaigns {
            if campaign.capture_stopped_at.is_some() {
                continue;
            }
            let Some(folder) = campaign.watched_folder.as_deref() else {
                continue;
            };
            // The folder was resolved when it was set; it must still resolve to itself.
            let folder = Path::new(folder);
            match self.resolve_shadow_drop_folder(folder) {
                Ok(resolved) if resolved == folder => {
                    stored += self.scan_one_shadow_folder(campaign, folder, &seen, &mut now_seen);
                }
                Ok(_) => {
                    event!(
                        Level::WARN,
                        campaign_id = %campaign.id,
                        "shadow watched folder now resolves elsewhere and is not scanned"
                    );
                }
                Err(err) => {
                    event!(
                        Level::WARN,
                        campaign_id = %campaign.id,
                        error = %err,
                        "shadow watched folder is not scanned"
                    );
                }
            }
        }
        *seen = now_seen;
        Ok(stored)
    }

    fn scan_one_shadow_folder(
        &self,
        campaign: &ShadowCampaignRecord,
        folder: &Path,
        seen: &SeenFiles,
        now_seen: &mut SeenFiles,
    ) -> u64 {
        let mut files: Vec<PathBuf> = match fs::read_dir(folder) {
            Ok(entries) => entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| !is_transient_name(path))
                .collect(),
            Err(err) => {
                event!(
                    Level::WARN,
                    campaign_id = %campaign.id,
                    error = %err,
                    "shadow watched folder cannot be read"
                );
                return 0;
            }
        };
        files.sort();

        let mut stored = 0_u64;
        for path in files {
            // A symbolic link is never followed: its target may sit outside the folder.
            let Ok(metadata) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !metadata.is_file() || metadata.len() == 0 {
                continue;
            }
            let mut observed = SeenFile {
                len: metadata.len(),
                modified: metadata.modified().ok(),
                captured: false,
            };
            let previous = seen.get(&path);
            let unchanged =
                previous.is_some_and(|p| p.len == observed.len && p.modified == observed.modified);
            if unchanged && previous.is_some_and(|p| p.captured) {
                observed.captured = true;
                now_seen.insert(path, observed);
                continue;
            }
            if !unchanged {
                now_seen.insert(path, observed);
                continue;
            }
            if observed.len > MAX_DROPPED_FILE_BYTES {
                event!(
                    Level::WARN,
                    campaign_id = %campaign.id,
                    size_bytes = observed.len,
                    max_bytes = MAX_DROPPED_FILE_BYTES,
                    "dropped file is too large to be a capture and is left in the folder"
                );
                observed.captured = true;
                now_seen.insert(path, observed);
                continue;
            }
            match self.capture_dropped_file(campaign, &path, observed.len) {
                Ok(DroppedFile::CapturedAndRemoved) => stored += 1,
                Ok(DroppedFile::CapturedAndKept) => {
                    stored += 1;
                    observed.captured = true;
                    now_seen.insert(path, observed);
                }
                Ok(DroppedFile::NotCaptured) => {
                    now_seen.insert(path, observed);
                }
                Ok(DroppedFile::NotALabelStream) => {
                    event!(
                        Level::WARN,
                        campaign_id = %campaign.id,
                        file = %path.display(),
                        "dropped file is neither ZPL II nor TSPL (no `^XA`, no TSPL command \
                         line): it is not captured and is left in the folder; name it `.zpl` \
                         or `.tspl` to state its language"
                    );
                    observed.captured = true;
                    now_seen.insert(path, observed);
                }
                Err(err) => {
                    event!(
                        Level::WARN,
                        campaign_id = %campaign.id,
                        error = %err,
                        "dropped file was not captured"
                    );
                    now_seen.insert(path, observed);
                }
            }
        }
        stored
    }

    /// Captures one stable dropped file.
    fn capture_dropped_file(
        &self,
        campaign: &ShadowCampaignRecord,
        path: &Path,
        expected_len: u64,
    ) -> Result<DroppedFile, EdgeError> {
        // The read stops at the size the scan saw, so a file that grew is not loaded.
        let stream = match read_bounded(path, expected_len) {
            Ok(Some(stream)) => stream,
            Ok(None) => return Ok(DroppedFile::NotCaptured),
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(DroppedFile::NotCaptured),
            Err(err) => return Err(err.into()),
        };
        if stream.len() as u64 != expected_len {
            // Still changing: the next scans decide.
            return Ok(DroppedFile::NotCaptured);
        }
        let Some(language) = dropped_file_language(path, &stream) else {
            return Ok(DroppedFile::NotALabelStream);
        };
        let capture = NewShadowCapture {
            campaign_id: campaign.id.clone(),
            sink_id: None,
            language,
            stream,
            reply: Vec::new(),
        };
        match self.ingest_shadow_capture(capture, campaign.watched_folder_dpi)? {
            ShadowCaptureOutcome::Stored(_) => match fs::remove_file(path) {
                Ok(()) => Ok(DroppedFile::CapturedAndRemoved),
                Err(err) => {
                    event!(
                        Level::WARN,
                        campaign_id = %campaign.id,
                        error = %err,
                        "captured file could not be removed from the shadow watched folder"
                    );
                    Ok(DroppedFile::CapturedAndKept)
                }
            },
            ShadowCaptureOutcome::Stopped { .. } => Ok(DroppedFile::NotCaptured),
        }
    }

    /// Runs the comparison again on the stored captures of an open campaign.
    ///
    /// Nothing is captured: each stored stream is read, compared, and its verdict
    /// rewritten. A capture whose stream file is missing keeps its verdict and is
    /// not counted.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the campaign does not exist and
    /// [`EdgeError::Conflict`] if it is closed: the verdicts of a closed campaign
    /// are final.
    pub fn rerun_shadow_comparison(
        &self,
        campaign_id: &str,
    ) -> Result<ShadowComparisonSummary, EdgeError> {
        let store = self.store();
        let campaign = store.get_shadow_campaign(campaign_id)?;
        if campaign.status != ShadowCampaignStatus::Open {
            return Err(EdgeError::Conflict(format!(
                "shadow campaign `{}` is closed; its verdicts are final",
                campaign.id
            )));
        }
        let folder_dpi = campaign.watched_folder_dpi;
        let sink_dpi: BTreeMap<String, u32> = store
            .list_shadow_sinks(campaign_id)?
            .into_iter()
            .map(|sink| (sink.id, sink.dpi))
            .collect();

        let mut summary = ShadowComparisonSummary {
            campaign_id: campaign.id,
            compared: 0,
            equivalent: 0,
            not_equivalent: 0,
            incomplete: 0,
        };
        let mut verdicts = Vec::new();
        for capture in store.list_shadow_captures(campaign_id)? {
            let stream = match store.read_shadow_capture_stream(&capture.sha256) {
                Ok(stream) => stream,
                Err(EdgeError::NotFound(_)) => continue,
                Err(err) => return Err(err),
            };
            // A capture without a sink came from the watched folder.
            let dpi = capture
                .sink_id
                .as_ref()
                .and_then(|sink_id| sink_dpi.get(sink_id).copied())
                .unwrap_or(folder_dpi);
            let verdict = compare_shadow_stream(capture.language, dpi, &stream);
            summary.compared += 1;
            match verdict {
                ShadowVerdict::Equivalent => summary.equivalent += 1,
                ShadowVerdict::NotEquivalent => summary.not_equivalent += 1,
                ShadowVerdict::Incomplete => summary.incomplete += 1,
            }
            verdicts.push((capture.id, verdict));
        }
        store.update_shadow_capture_verdicts(campaign_id, verdicts)?;
        Ok(summary)
    }

    /// Deletes the raw streams of campaigns closed for the configured purge delay.
    ///
    /// The delay is [`EdgeServerConfig::shadow_purge_delay`](crate::EdgeServerConfig).
    /// Capture rows and verdicts are kept. The purge runs whatever the license
    /// policy says, because it removes data the edge must not keep.
    ///
    /// A campaign is purged only once its certificate is stored, because the
    /// certificate cannot be built without the raw streams. A campaign closed
    /// without one gets it here first; if that fails the campaign is skipped, its
    /// raw streams are kept, and the next purge check tries again.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Io`] if a stream file cannot be deleted and
    /// [`EdgeError::Storage`] if the write fails.
    pub fn purge_shadow_raw_streams(&self) -> Result<Vec<ShadowPurgeReport>, EdgeError> {
        let store = self.store();
        let delay = self.shadow_purge_delay();
        let mut certified = Vec::new();
        for campaign in store.list_shadow_campaigns_due_for_purge(delay)? {
            match self.ensure_shadow_certificate(&campaign) {
                Ok(_) => certified.push(campaign.id),
                Err(err) => event!(
                    Level::WARN,
                    campaign_id = %campaign.id,
                    error = %err,
                    "raw streams of a shadow campaign are kept: its certificate cannot be issued"
                ),
            }
        }
        let reports = store.purge_shadow_raw_streams(delay, certified)?;
        for report in &reports {
            event!(
                Level::INFO,
                campaign_id = %report.campaign_id,
                deleted_streams = report.deleted_streams,
                "raw streams of a closed shadow campaign were purged"
            );
        }
        Ok(reports)
    }

    /// Runs one watched folder scan and one purge check.
    fn run_shadow_maintenance(&self) {
        if let Err(err) = self.scan_shadow_watched_folders() {
            event!(Level::WARN, error = %err, "shadow watched folder scan failed");
        }
        if let Err(err) = self.purge_shadow_raw_streams() {
            event!(Level::WARN, error = %err, "shadow raw stream purge failed");
        }
    }
}

/// Handle to the task that scans watched folders and purges raw streams.
#[derive(Debug)]
pub(crate) struct ShadowMaintenanceHandle {
    shutdown_tx: Option<oneshot::Sender<()>>,
    join_handle: JoinHandle<()>,
}

impl ShadowMaintenanceHandle {
    /// Spawns the task; it runs one pass immediately, then one per `interval`.
    pub(crate) fn spawn(server: EdgeServer, interval: Duration) -> Self {
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
        let join_handle = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(interval.max(MIN_MAINTENANCE_INTERVAL));
            ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    _ = ticker.tick() => {
                        let server = server.clone();
                        let pass = tokio::task::spawn_blocking(move || {
                            server.run_shadow_maintenance();
                        });
                        if let Err(err) = pass.await {
                            event!(Level::WARN, error = %err, "shadow maintenance pass panicked");
                        }
                    }
                }
            }
        });
        Self {
            shutdown_tx: Some(shutdown_tx),
            join_handle,
        }
    }

    /// Stops the task after its current pass.
    pub(crate) async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join_handle.await;
    }
}
