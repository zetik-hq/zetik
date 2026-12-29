//! Transactional Watched Folders for CSV, XML, and TXT ERP drop files.

// Rust guideline compliant 2026-12-08

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher as _};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tracing::{Level, event};
use zetik_crypto::compute_content_hash;
use zetik_spool::PayloadFormat;

use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::models::{
    FieldMappingConfig, FixedWidthColumn, WatchedFileFormat, WatchedFolderRuleRecord,
};
use crate::print_pipeline::{
    DEFAULT_LABEL_GAP_UM, DEFAULT_LABEL_HEIGHT_UM, EdgePrintPipeline, MAX_PRINT_QUANTITY,
    PrintAuditMetadata, PrintInput, PrintRequest,
};

/// Default fallback directory scan interval (2 seconds) for SMB/CIFS and NFS shares.
///
/// Network filesystems often omit `inotify` events, so a periodic scan ensures drop files
/// are still ingested reliably without overloading the host filesystem.
pub const DEFAULT_FALLBACK_SCAN_INTERVAL: Duration = Duration::from_secs(2);

/// Default minimum stability window before moving a file from `incoming/` to `processing/`.
///
/// Requires both file size and modification timestamp to remain unchanged across this window
/// so slow legacy ERP writers finish flushing before ingestion begins.
pub const DEFAULT_STABILITY_WINDOW: Duration = Duration::from_millis(250);

/// Maximum number of parsed sample rows returned by [`preview_sample_file`].
///
/// Bounds HTTP response payload size for the Screen 4 visual field mapper.
const MAX_PREVIEW_ROWS: usize = 10;

/// Capacity of the internal watcher notification channel.
const WATCHER_EVENT_CHANNEL_CAPACITY: usize = 128;

/// Subdirectory names forming the transactional file-drop state machine.
const DIR_INCOMING: &str = "incoming";
const DIR_PROCESSING: &str = "processing";
const DIR_ARCHIVE: &str = "archive";
const DIR_ERROR: &str = "error";

/// Configuration for the hybrid `notify` and fallback-scan Watched Folder engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchedFolderConfig {
    /// Periodic fallback directory scan interval (default: 2 seconds).
    pub fallback_scan_interval: Duration,
    /// Minimum size/mtime stability window before atomic move to `processing/`.
    pub stability_window: Duration,
}

impl Default for WatchedFolderConfig {
    fn default() -> Self {
        Self {
            fallback_scan_interval: DEFAULT_FALLBACK_SCAN_INTERVAL,
            stability_window: DEFAULT_STABILITY_WINDOW,
        }
    }
}

/// Request payload for sample-file field extraction in the visual mapper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SamplePreviewRequest {
    /// Sample file format (`CSV`, `XML`, or `TXT`).
    pub file_format: WatchedFileFormat,
    /// UTF-8 text content of the uploaded sample file.
    pub sample_content: String,
    /// Optional delimiter character for CSV or delimited TXT samples.
    #[serde(default)]
    pub delimiter: Option<char>,
    /// Whether the first row contains column headers (default: `true`).
    #[serde(default = "default_preview_has_headers")]
    pub has_headers: bool,
    /// Optional slash-separated XML path to repeating record elements.
    #[serde(default)]
    pub xml_record_path: Option<String>,
    /// Optional fixed-width column definitions for positional TXT samples.
    #[serde(default)]
    pub fixed_widths: Vec<FixedWidthColumn>,
}

const fn default_preview_has_headers() -> bool {
    true
}

/// Parsed field summary returned for the Screen 4 no-code visual field mapper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SamplePreviewResult {
    /// Format used to parse the sample file.
    pub format: WatchedFileFormat,
    /// Sorted unique source field names or XML paths discovered in the sample.
    pub detected_fields: Vec<String>,
    /// Up to 10 parsed sample rows mapping source field name to extracted value.
    pub sample_rows: Vec<BTreeMap<String, String>>,
    /// Total number of data rows parsed from the sample file.
    pub total_rows: usize,
}

/// Structured `.err.json` diagnostic sidecar written beside failed files in `error/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedFolderErrorSidecar {
    /// Identifier of the Watched Folder rule that processed the file.
    pub rule_id: String,
    /// Human-readable name of the Watched Folder rule.
    pub rule_name: String,
    /// Basename of the failed drop file.
    pub file_name: String,
    /// Lowercase hexadecimal `SHA-512` digest of the drop file bytes.
    pub file_sha512: String,
    /// Configured input format (`CSV`, `XML`, or `TXT`).
    pub file_format: WatchedFileFormat,
    /// Pipeline stage where the failure occurred (`parse`, `mapping`, or `print`).
    pub stage: String,
    /// Optional zero-based data row index where the failure occurred.
    pub row_index: Option<usize>,
    /// Machine-readable error code classifying the failure.
    pub error_code: String,
    /// Human-readable diagnostic explanation of the failure.
    pub message: String,
    /// UTC RFC 3339 timestamp when the failure was recorded.
    pub occurred_at: String,
}

/// Handle to a running background Watched Folder engine.
#[derive(Debug)]
pub struct WatchedFolderHandle {
    shutdown_tx: Option<oneshot::Sender<()>>,
    join_handle: JoinHandle<()>,
}

impl WatchedFolderHandle {
    /// Gracefully stops the background watcher and awaits task completion.
    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join_handle.await;
    }
}

/// Derives a deterministic row idempotency key from `SHA-512(file_bytes)` and `row_index`.
///
/// Reprocessing the same file after a mid-file daemon crash or re-drop produces
/// identical row keys, ensuring already-printed rows are deduplicated without reprinting.
#[must_use]
pub fn derive_row_idempotency_key(file_bytes: &[u8], row_index: usize) -> String {
    let file_hash = compute_content_hash(file_bytes);
    format!("wf:{file_hash}:{row_index}")
}

/// Parses an uploaded sample CSV, XML, or TXT file to extract mappable fields.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if the sample file is empty or malformed.
pub fn preview_sample_file(req: &SamplePreviewRequest) -> Result<SamplePreviewResult, EdgeError> {
    let config = FieldMappingConfig {
        mappings: BTreeMap::new(),
        delimiter: req.delimiter,
        has_headers: req.has_headers,
        xml_record_path: req.xml_record_path.clone(),
        fixed_widths: req.fixed_widths.clone(),
        quantity_field: None,
        height_um: None,
        gap_um: None,
        format: None,
    };
    let rows = parse_rows(req.file_format, req.sample_content.as_bytes(), &config)
        .map_err(|err| EdgeError::BadRequest(err.message))?;

    let mut fields_set = BTreeSet::new();
    for row in &rows {
        for key in row.keys() {
            fields_set.insert(key.clone());
        }
    }

    let total_rows = rows.len();
    let sample_rows = rows.into_iter().take(MAX_PREVIEW_ROWS).collect();

    Ok(SamplePreviewResult {
        format: req.file_format,
        detected_fields: fields_set.into_iter().collect(),
        sample_rows,
        total_rows,
    })
}

/// Spawns the hybrid `notify` + fallback-scan background task for all enabled rules.
pub(crate) fn spawn_watched_folder_engine(
    pipeline: EdgePrintPipeline,
    config: WatchedFolderConfig,
    mut reload_rx: mpsc::Receiver<()>,
) -> WatchedFolderHandle {
    let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

    let join_handle = tokio::spawn(async move {
        let (fs_tx, mut fs_rx) = mpsc::channel::<()>(WATCHER_EVENT_CHANNEL_CAPACITY);
        let mut state = WatcherRuntimeState::new(fs_tx);

        if let Err(err) = state.sync_watches(&pipeline) {
            event!(
                name: "watched_folder.watch_sync.error",
                Level::WARN,
                error = %err,
                "failed initial watched folder watch sync"
            );
        }
        // Perform an immediate startup scan to recover any orphaned files in `processing/`
        // or already-dropped files in `incoming/`.
        state
            .scan_all_rules(&pipeline, config.stability_window)
            .await;

        let mut ticker = tokio::time::interval(config.fallback_scan_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = &mut shutdown_rx => {
                    event!(
                        name: "watched_folder.engine.shutdown",
                        Level::INFO,
                        "watched folder engine shutting down"
                    );
                    break;
                }
                Some(()) = reload_rx.recv() => {
                    while reload_rx.try_recv().is_ok() {}
                    if let Err(err) = state.sync_watches(&pipeline) {
                        event!(
                            name: "watched_folder.watch_sync.error",
                            Level::WARN,
                            error = %err,
                            "failed watched folder watch sync after rule change"
                        );
                    }
                    state.scan_all_rules(&pipeline, config.stability_window).await;
                }
                Some(()) = fs_rx.recv() => {
                    while fs_rx.try_recv().is_ok() {}
                    state.scan_all_rules(&pipeline, config.stability_window).await;
                }
                _ = ticker.tick() => {
                    if let Err(err) = state.sync_watches(&pipeline) {
                        event!(
                            name: "watched_folder.watch_sync.error",
                            Level::WARN,
                            error = %err,
                            "failed periodic watched folder watch sync"
                        );
                    }
                    state.scan_all_rules(&pipeline, config.stability_window).await;
                }
            }
        }
    });

    WatchedFolderHandle {
        shutdown_tx: Some(shutdown_tx),
        join_handle,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileObservation {
    size: u64,
    modified: Option<SystemTime>,
    first_stable_at: Instant,
}

struct WatcherRuntimeState {
    watcher: Option<RecommendedWatcher>,
    watched_dirs: BTreeSet<PathBuf>,
    stability: BTreeMap<PathBuf, FileObservation>,
}

impl WatcherRuntimeState {
    fn new(fs_tx: mpsc::Sender<()>) -> Self {
        let watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if res.is_ok() {
                let _ = fs_tx.try_send(());
            }
        })
        .ok();
        Self {
            watcher,
            watched_dirs: BTreeSet::new(),
            stability: BTreeMap::new(),
        }
    }

    fn sync_watches(&mut self, pipeline: &EdgePrintPipeline) -> Result<(), EdgeError> {
        let rules = pipeline.store().list_watched_folder_rules()?;
        let mut desired = BTreeSet::new();
        for rule in rules {
            if !rule.enabled {
                continue;
            }
            let base = PathBuf::from(&rule.directory_path);
            if ensure_lifecycle_dirs(&base).is_ok() {
                desired.insert(base.join(DIR_INCOMING));
            }
        }

        if let Some(watcher) = self.watcher.as_mut() {
            let to_remove: Vec<PathBuf> = self.watched_dirs.difference(&desired).cloned().collect();
            for path in to_remove {
                let _ = watcher.unwatch(&path);
                self.watched_dirs.remove(&path);
            }

            let to_add: Vec<PathBuf> = desired.difference(&self.watched_dirs).cloned().collect();
            for path in to_add {
                if watcher.watch(&path, RecursiveMode::NonRecursive).is_ok() {
                    self.watched_dirs.insert(path);
                }
            }
        }

        Ok(())
    }

    async fn scan_all_rules(&mut self, pipeline: &EdgePrintPipeline, stability_window: Duration) {
        let rules = match pipeline.store().list_watched_folder_rules() {
            Ok(rules) => rules,
            Err(err) => {
                event!(
                    name: "watched_folder.scan.list_error",
                    Level::WARN,
                    error = %err,
                    "failed to load watched folder rules during scan"
                );
                return;
            }
        };

        for rule in rules {
            if !rule.enabled {
                continue;
            }
            self.process_rule_directory(pipeline, &rule, stability_window)
                .await;
        }
    }

    async fn process_rule_directory(
        &mut self,
        pipeline: &EdgePrintPipeline,
        rule: &WatchedFolderRuleRecord,
        stability_window: Duration,
    ) {
        let base_dir = PathBuf::from(&rule.directory_path);
        if let Err(err) = ensure_lifecycle_dirs(&base_dir) {
            event!(
                name: "watched_folder.dirs.error",
                Level::WARN,
                rule_id = %rule.id,
                error = %err,
                "failed to create watched folder lifecycle directories"
            );
            return;
        }

        let processing_dir = base_dir.join(DIR_PROCESSING);
        let incoming_dir = base_dir.join(DIR_INCOMING);

        // 1. Recover any orphaned files left in `processing/` from a previous crash/restart.
        if let Ok(orphans) = list_candidate_files(&processing_dir) {
            for proc_path in orphans {
                process_claimed_file(pipeline, rule, &base_dir, &proc_path).await;
            }
        }

        // 2. Scan `incoming/`, ignore `.tmp`/`.part`, check size/mtime stability, then claim.
        let Ok(candidates) = list_candidate_files(&incoming_dir) else {
            return;
        };

        let now = Instant::now();
        let active_set: BTreeSet<PathBuf> = candidates.iter().cloned().collect();
        self.stability
            .retain(|p, _| !p.starts_with(&incoming_dir) || active_set.contains(p));

        for incoming_path in candidates {
            let Ok(meta) = fs::metadata(&incoming_path) else {
                continue;
            };
            let size = meta.len();
            let modified = meta.modified().ok();

            let is_stable = match self.stability.get_mut(&incoming_path) {
                Some(obs) if obs.size == size && obs.modified == modified => {
                    now.duration_since(obs.first_stable_at) >= stability_window
                }
                Some(obs) => {
                    obs.size = size;
                    obs.modified = modified;
                    obs.first_stable_at = now;
                    false
                }
                None => {
                    self.stability.insert(
                        incoming_path.clone(),
                        FileObservation {
                            size,
                            modified,
                            first_stable_at: now,
                        },
                    );
                    false
                }
            };

            if !is_stable {
                continue;
            }

            let Some(file_name) = incoming_path.file_name() else {
                continue;
            };
            let proc_path = processing_dir.join(file_name);
            if let Err(err) = fs::rename(&incoming_path, &proc_path) {
                event!(
                    name: "watched_folder.claim.error",
                    Level::WARN,
                    rule_id = %rule.id,
                    path = %incoming_path.display(),
                    error = %err,
                    "failed atomic rename from incoming to processing"
                );
                continue;
            }
            self.stability.remove(&incoming_path);
            process_claimed_file(pipeline, rule, &base_dir, &proc_path).await;
        }
    }
}

fn ensure_lifecycle_dirs(base_dir: &Path) -> Result<(), std::io::Error> {
    fs::create_dir_all(base_dir.join(DIR_INCOMING))?;
    fs::create_dir_all(base_dir.join(DIR_PROCESSING))?;
    fs::create_dir_all(base_dir.join(DIR_ARCHIVE))?;
    fs::create_dir_all(base_dir.join(DIR_ERROR))?;
    Ok(())
}

fn is_ignored_filename(name: &str) -> bool {
    if name.starts_with('.') {
        return true;
    }
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp") || ext.eq_ignore_ascii_case("part"))
}

fn list_candidate_files(dir: &Path) -> Result<Vec<PathBuf>, std::io::Error> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_ignored_filename(name) {
            continue;
        }
        files.push(path);
    }
    files.sort();
    Ok(files)
}

struct PipelineFailure {
    stage: &'static str,
    row_index: Option<usize>,
    error_code: &'static str,
    message: String,
}

async fn process_claimed_file(
    pipeline: &EdgePrintPipeline,
    rule: &WatchedFolderRuleRecord,
    base_dir: &Path,
    proc_path: &Path,
) {
    let file_name = proc_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("unknown")
        .to_owned();

    let file_bytes = match fs::read(proc_path) {
        Ok(bytes) => bytes,
        Err(err) => {
            move_to_error_with_sidecar(
                pipeline,
                rule,
                base_dir,
                proc_path,
                &file_name,
                &[],
                &PipelineFailure {
                    stage: "parse",
                    row_index: None,
                    error_code: "FILE_READ_ERROR",
                    message: format!("failed to read claimed file: {err}"),
                },
            );
            return;
        }
    };

    if let Err(failure) = execute_file_rows(pipeline, rule, &file_bytes).await {
        move_to_error_with_sidecar(
            pipeline,
            rule,
            base_dir,
            proc_path,
            &file_name,
            &file_bytes,
            &failure,
        );
        return;
    }

    let archive_path = base_dir.join(DIR_ARCHIVE).join(&file_name);
    if let Err(err) = fs::rename(proc_path, &archive_path) {
        event!(
            name: "watched_folder.archive.error",
            Level::ERROR,
            rule_id = %rule.id,
            file_name = %file_name,
            error = %err,
            "failed atomic rename from processing to archive"
        );
    } else {
        event!(
            name: "watched_folder.file.archived",
            Level::INFO,
            rule_id = %rule.id,
            file_name = %file_name,
            "watched folder file archived after successful dispatch"
        );
    }
}

async fn execute_file_rows(
    pipeline: &EdgePrintPipeline,
    rule: &WatchedFolderRuleRecord,
    file_bytes: &[u8],
) -> Result<(), PipelineFailure> {
    let parsed_rows = parse_rows(rule.file_format, file_bytes, &rule.field_mapping)?;
    if parsed_rows.is_empty() {
        return Err(PipelineFailure {
            stage: "parse",
            row_index: None,
            error_code: "EMPTY_DATA_ROWS",
            message: "drop file contained zero data rows".to_owned(),
        });
    }

    let mut mapped_rows = Vec::with_capacity(parsed_rows.len());
    for (row_index, raw_row) in parsed_rows.iter().enumerate() {
        let (variables, quantity) = apply_field_mapping(raw_row, &rule.field_mapping, row_index)?;
        mapped_rows.push((row_index, variables, quantity));
    }

    let template_commit_id = pipeline
        .store()
        .resolve_template_active_commit(&rule.template_id)
        .map_err(|err| PipelineFailure {
            stage: "print",
            row_index: None,
            error_code: "TEMPLATE_LOOKUP_ERROR",
            message: err.to_string(),
        })?;

    let format = rule.field_mapping.format.unwrap_or(PayloadFormat::Zpl2);
    let height_um = rule
        .field_mapping
        .height_um
        .unwrap_or(DEFAULT_LABEL_HEIGHT_UM);
    let gap_um = rule.field_mapping.gap_um.unwrap_or(DEFAULT_LABEL_GAP_UM);

    for (row_index, variables, quantity) in mapped_rows {
        let idem_key = derive_row_idempotency_key(file_bytes, row_index);
        pipeline
            .dispatch(PrintRequest {
                pool_id: rule.pool_id.clone(),
                idempotency_key: idem_key,
                input: PrintInput::Template {
                    template_commit_id: template_commit_id.clone(),
                    variables: serde_json::Value::Object(variables),
                    quantity,
                },
                format,
                height_um,
                gap_um,
                source: "WATCHED_FOLDER".to_owned(),
                actor_id: format!("watched_folder:{}", rule.id),
                audit: PrintAuditMetadata::default(),
                fingerprint_tag: Some("watched_folder".to_owned()),
            })
            .await
            .map_err(|err| PipelineFailure {
                stage: "print",
                row_index: Some(row_index),
                error_code: "PRINT_DISPATCH_ERROR",
                message: err.to_string(),
            })?;
    }

    Ok(())
}

fn move_to_error_with_sidecar(
    pipeline: &EdgePrintPipeline,
    rule: &WatchedFolderRuleRecord,
    base_dir: &Path,
    proc_path: &Path,
    file_name: &str,
    file_bytes: &[u8],
    failure: &PipelineFailure,
) {
    let error_dir = base_dir.join(DIR_ERROR);
    let dest_path = error_dir.join(file_name);
    if let Err(err) = fs::rename(proc_path, &dest_path) {
        event!(
            name: "watched_folder.error_move.failed",
            Level::ERROR,
            rule_id = %rule.id,
            file_name = %file_name,
            error = %err,
            "failed atomic rename from processing to error"
        );
    }

    let sidecar = WatchedFolderErrorSidecar {
        rule_id: rule.id.clone(),
        rule_name: rule.name.clone(),
        file_name: file_name.to_owned(),
        file_sha512: compute_content_hash(file_bytes).to_string(),
        file_format: rule.file_format,
        stage: failure.stage.to_owned(),
        row_index: failure.row_index,
        error_code: failure.error_code.to_owned(),
        message: failure.message.clone(),
        occurred_at: format_unix_ms_rfc3339(pipeline.clock_unix_ms()),
    };

    let sidecar_name = format!("{file_name}.err.json");
    let sidecar_tmp = error_dir.join(format!(".{sidecar_name}.tmp"));
    let sidecar_path = error_dir.join(&sidecar_name);

    if let Ok(json_bytes) = serde_json::to_vec_pretty(&sidecar)
        && fs::write(&sidecar_tmp, json_bytes).is_ok()
    {
        let _ = fs::rename(&sidecar_tmp, &sidecar_path);
    }

    event!(
        name: "watched_folder.file.errored",
        Level::WARN,
        rule_id = %rule.id,
        file_name = %file_name,
        stage = %failure.stage,
        error_code = %failure.error_code,
        "watched folder file moved to error directory with sidecar"
    );
}

fn apply_field_mapping(
    raw_row: &BTreeMap<String, String>,
    mapping: &FieldMappingConfig,
    row_index: usize,
) -> Result<(serde_json::Map<String, serde_json::Value>, u32), PipelineFailure> {
    let mut vars = serde_json::Map::new();
    if mapping.mappings.is_empty() {
        for (k, v) in raw_row {
            vars.insert(k.clone(), serde_json::Value::String(v.clone()));
        }
    } else {
        for (target_var, source_field) in &mapping.mappings {
            let Some(val) = raw_row.get(source_field) else {
                return Err(PipelineFailure {
                    stage: "mapping",
                    row_index: Some(row_index),
                    error_code: "MISSING_MAPPED_FIELD",
                    message: format!(
                        "row {row_index} missing required source field `{source_field}` for template variable `{target_var}`"
                    ),
                });
            };
            vars.insert(target_var.clone(), serde_json::Value::String(val.clone()));
        }
    }

    let quantity = if let Some(qty_field) = &mapping.quantity_field {
        let Some(raw_qty) = raw_row.get(qty_field) else {
            return Err(PipelineFailure {
                stage: "mapping",
                row_index: Some(row_index),
                error_code: "MISSING_QUANTITY_FIELD",
                message: format!("row {row_index} missing quantity field `{qty_field}`"),
            });
        };
        let parsed = raw_qty.trim().parse::<u32>().map_err(|_| PipelineFailure {
            stage: "mapping",
            row_index: Some(row_index),
            error_code: "INVALID_QUANTITY",
            message: format!(
                "row {row_index} has invalid integer quantity `{raw_qty}` in field `{qty_field}`"
            ),
        })?;
        if parsed == 0 {
            return Err(PipelineFailure {
                stage: "mapping",
                row_index: Some(row_index),
                error_code: "INVALID_QUANTITY",
                message: format!("row {row_index} quantity must be at least 1"),
            });
        }
        // Checked while mapping, so that no earlier row of the file prints first.
        if parsed > MAX_PRINT_QUANTITY {
            return Err(PipelineFailure {
                stage: "mapping",
                row_index: Some(row_index),
                error_code: "INVALID_QUANTITY",
                message: format!("row {row_index} quantity must be at most {MAX_PRINT_QUANTITY}"),
            });
        }
        parsed
    } else {
        1
    };

    Ok((vars, quantity))
}

fn parse_rows(
    format: WatchedFileFormat,
    bytes: &[u8],
    config: &FieldMappingConfig,
) -> Result<Vec<BTreeMap<String, String>>, PipelineFailure> {
    match format {
        WatchedFileFormat::Csv => parse_csv_rows(bytes, config),
        WatchedFileFormat::Xml => parse_xml_rows(bytes, config),
        WatchedFileFormat::Txt => parse_txt_rows(bytes, config),
    }
}

fn parse_csv_rows(
    bytes: &[u8],
    config: &FieldMappingConfig,
) -> Result<Vec<BTreeMap<String, String>>, PipelineFailure> {
    let delimiter_char = config.delimiter.unwrap_or(',');
    let delimiter_byte = u8::try_from(u32::from(delimiter_char)).map_err(|_| PipelineFailure {
        stage: "parse",
        row_index: None,
        error_code: "INVALID_DELIMITER",
        message: format!("CSV delimiter `{delimiter_char}` must be a single ASCII byte"),
    })?;

    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter_byte)
        .has_headers(config.has_headers)
        .flexible(false)
        .from_reader(bytes);

    let headers: Vec<String> = if config.has_headers {
        reader
            .headers()
            .map_err(|err| PipelineFailure {
                stage: "parse",
                row_index: None,
                error_code: "CSV_HEADER_ERROR",
                message: format!("failed to parse CSV headers: {err}"),
            })?
            .iter()
            .map(|h| h.trim().to_owned())
            .collect()
    } else {
        Vec::new()
    };

    let mut out = Vec::new();
    for (idx, record_res) in reader.records().enumerate() {
        let record = record_res.map_err(|err| PipelineFailure {
            stage: "parse",
            row_index: Some(idx),
            error_code: "CSV_PARSE_ERROR",
            message: format!("malformed CSV at row {idx}: {err}"),
        })?;
        let mut map = BTreeMap::new();
        for (col_idx, value) in record.iter().enumerate() {
            let key = if config.has_headers {
                headers
                    .get(col_idx)
                    .cloned()
                    .unwrap_or_else(|| format!("col_{col_idx}"))
            } else {
                format!("col_{col_idx}")
            };
            map.insert(key, value.trim().to_owned());
        }
        out.push(map);
    }

    Ok(out)
}

fn parse_xml_rows(
    bytes: &[u8],
    config: &FieldMappingConfig,
) -> Result<Vec<BTreeMap<String, String>>, PipelineFailure> {
    let text = std::str::from_utf8(bytes).map_err(|err| PipelineFailure {
        stage: "parse",
        row_index: None,
        error_code: "XML_UTF8_ERROR",
        message: format!("XML drop file is not valid UTF-8: {err}"),
    })?;

    let doc = roxmltree::Document::parse(text).map_err(|err| PipelineFailure {
        stage: "parse",
        row_index: None,
        error_code: "XML_PARSE_ERROR",
        message: format!("malformed XML document: {err}"),
    })?;

    let root = doc.root_element();
    let record_nodes: Vec<roxmltree::Node<'_, '_>> = if let Some(path) = &config.xml_record_path {
        let segments: Vec<&str> = path
            .split('/')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if segments.is_empty() {
            vec![root]
        } else {
            find_xml_record_nodes(root, &segments)
        }
    } else {
        let element_children: Vec<roxmltree::Node<'_, '_>> = root
            .children()
            .filter(roxmltree::Node::is_element)
            .collect();
        let has_repeating_children = element_children.len() > 1
            && element_children.first().is_some_and(|first| {
                let tag = first.tag_name().name();
                element_children
                    .iter()
                    .all(|child| child.tag_name().name() == tag)
            });
        if has_repeating_children {
            element_children
        } else {
            vec![root]
        }
    };

    let mut out = Vec::with_capacity(record_nodes.len());
    for node in record_nodes {
        let mut fields = BTreeMap::new();
        collect_xml_node_fields(node, "", &mut fields);
        out.push(fields);
    }

    Ok(out)
}

fn find_xml_record_nodes<'a, 'input>(
    root: roxmltree::Node<'a, 'input>,
    segments: &[&str],
) -> Vec<roxmltree::Node<'a, 'input>> {
    // Support both paths starting with root tag (e.g. "orders/order") and relative tags ("order").
    if segments.first() == Some(&root.tag_name().name()) {
        if segments.len() == 1 {
            return vec![root];
        }
        walk_xml_segments(vec![root], &segments[1..])
    } else {
        walk_xml_segments(vec![root], segments)
    }
}

fn walk_xml_segments<'a, 'input>(
    mut current: Vec<roxmltree::Node<'a, 'input>>,
    segments: &[&str],
) -> Vec<roxmltree::Node<'a, 'input>> {
    for &segment in segments {
        let mut next = Vec::new();
        for node in current {
            for child in node.children() {
                if child.is_element() && child.tag_name().name() == segment {
                    next.push(child);
                }
            }
        }
        current = next;
    }
    current
}

fn collect_xml_node_fields(
    node: roxmltree::Node<'_, '_>,
    prefix: &str,
    out: &mut BTreeMap<String, String>,
) {
    for attr in node.attributes() {
        let key = if prefix.is_empty() {
            format!("@{}", attr.name())
        } else {
            format!("{prefix}/@{}", attr.name())
        };
        out.insert(key, attr.value().trim().to_owned());
    }

    let mut has_element_child = false;
    for child in node.children() {
        if child.is_element() {
            has_element_child = true;
            let child_name = child.tag_name().name();
            let child_prefix = if prefix.is_empty() {
                child_name.to_owned()
            } else {
                format!("{prefix}/{child_name}")
            };
            collect_xml_node_fields(child, &child_prefix, out);
        }
    }

    if !has_element_child && !prefix.is_empty() {
        let text = node.text().unwrap_or("").trim().to_owned();
        out.insert(prefix.to_owned(), text);
    }
}

fn parse_txt_rows(
    bytes: &[u8],
    config: &FieldMappingConfig,
) -> Result<Vec<BTreeMap<String, String>>, PipelineFailure> {
    let text = std::str::from_utf8(bytes).map_err(|err| PipelineFailure {
        stage: "parse",
        row_index: None,
        error_code: "TXT_UTF8_ERROR",
        message: format!("TXT drop file is not valid UTF-8: {err}"),
    })?;

    let non_empty_lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if non_empty_lines.is_empty() {
        return Ok(Vec::new());
    }

    if !config.fixed_widths.is_empty() {
        return parse_fixed_width_txt(&non_empty_lines, &config.fixed_widths);
    }

    let delimiter = config.delimiter.unwrap_or('|');
    let mut lines_iter = non_empty_lines.into_iter();
    let headers: Vec<String> = if config.has_headers {
        let Some(first) = lines_iter.next() else {
            return Ok(Vec::new());
        };
        first
            .split(delimiter)
            .map(|h| h.trim().to_owned())
            .collect()
    } else {
        Vec::new()
    };

    let mut out = Vec::new();
    for (row_index, line) in lines_iter.enumerate() {
        let parts: Vec<&str> = line.split(delimiter).collect();
        if config.has_headers && parts.len() != headers.len() {
            return Err(PipelineFailure {
                stage: "parse",
                row_index: Some(row_index),
                error_code: "TXT_COLUMN_MISMATCH",
                message: format!(
                    "row {row_index} has {} columns, expected {}",
                    parts.len(),
                    headers.len()
                ),
            });
        }
        let mut map = BTreeMap::new();
        for (col_idx, value) in parts.into_iter().enumerate() {
            let key = if config.has_headers {
                headers
                    .get(col_idx)
                    .cloned()
                    .unwrap_or_else(|| format!("col_{col_idx}"))
            } else {
                format!("col_{col_idx}")
            };
            map.insert(key, value.trim().to_owned());
        }
        out.push(map);
    }

    Ok(out)
}

fn parse_fixed_width_txt(
    lines: &[&str],
    columns: &[FixedWidthColumn],
) -> Result<Vec<BTreeMap<String, String>>, PipelineFailure> {
    let mut out = Vec::with_capacity(lines.len());
    for (row_index, line) in lines.iter().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let mut map = BTreeMap::new();
        for col in columns {
            let end = col.start.saturating_add(col.len);
            if end > chars.len() {
                return Err(PipelineFailure {
                    stage: "parse",
                    row_index: Some(row_index),
                    error_code: "TXT_FIXED_WIDTH_TRUNCATED",
                    message: format!(
                        "row {row_index} length {} is shorter than column `{}` range {}..{}",
                        chars.len(),
                        col.name,
                        col.start,
                        end
                    ),
                });
            }
            let slice: String = chars[col.start..end].iter().collect();
            map.insert(col.name.clone(), slice.trim().to_owned());
        }
        out.push(map);
    }
    Ok(out)
}
