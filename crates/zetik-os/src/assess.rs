//! `zetik-boot-assess`: bless the freshly updated slot, or roll back to the old one.
//!
//! [`prepare_boot`] runs before `zetik-edge` starts. On a fallback boot it puts
//! the pre-update database snapshot back when the failed release changed the
//! schema or left the database unreadable. [`BootAssessor::assess`] runs once
//! the edge is up. On the new slot it runs every probe within a five-second
//! window: a pass blesses the boot entry and records `SYSTEM_UPDATE_BLESSED`,
//! a failure or timeout asks for a reboot so firmware falls back. On the
//! fallback slot it records `SYSTEM_UPDATE_ROLLBACK` and drops the bad entry.

// Rust guideline compliant 2026-12-12

use std::fmt::{self, Write as _};
use std::path::Path;
use std::time::{Duration, Instant};

use crate::dr::hex_encode;
use crate::edge::{EdgeClient, EdgeEndpoint};
use crate::edge_db;
use crate::error::OsError;
use crate::host::{ApplianceHost, RebootReason};
use crate::journal::{
    DISCARDED_DATABASE_PREFIX, EDGE_DATABASE_FILE, EDGE_TOKEN_FILE, MAX_FAILURE_CHARS,
    PendingUpdate, SNAPSHOT_DIR, truncate,
};
use crate::paths::read_bounded;
use crate::slot::SlotId;

/// Time the new slot has to pass every probe.
pub const ASSESSMENT_WINDOW: Duration = Duration::from_secs(5);

/// Pause between two attempts of a failing probe.
pub const PROBE_RETRY_INTERVAL: Duration = Duration::from_millis(100);

/// Edge route answering `200` once the HTTP server is up.
pub const EDGE_HEALTHZ_PATH: &str = "/healthz";

/// Edge route checking the spoolers and SQLite integrity.
pub const EDGE_SELF_TEST_PATH: &str = "/api/v1/system/self-test";

/// Edge route appending an update outcome to `print_ledger`.
pub const EDGE_UPDATE_EVENTS_PATH: &str = "/api/v1/system/update-events";

/// Largest accepted edge token file.
const MAX_TOKEN_BYTES: u64 = 1024;

/// One health check the new slot must pass.
pub trait AssessmentProbe: Send + Sync + fmt::Debug {
    /// Returns the stable name quoted in failure reasons.
    fn name(&self) -> &str;

    /// Runs the check once, within at most `remaining`.
    ///
    /// # Errors
    ///
    /// Returns a human-readable reason when the check fails.
    fn check(&self, remaining: Duration) -> Result<(), String>;
}

/// Monotonic time source of an assessment.
pub trait AssessmentClock: Send + Sync + fmt::Debug {
    /// Returns the time elapsed since an arbitrary fixed origin.
    fn now(&self) -> Duration;

    /// Waits for `duration` before the next probe attempt.
    fn pause(&self, duration: Duration);
}

/// Wall-clock [`AssessmentClock`] backed by [`Instant`].
#[derive(Debug, Clone, Copy)]
pub struct SystemAssessmentClock {
    origin: Instant,
}

impl SystemAssessmentClock {
    /// Creates a clock whose origin is now.
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl Default for SystemAssessmentClock {
    fn default() -> Self {
        Self::new()
    }
}

impl AssessmentClock for SystemAssessmentClock {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }

    fn pause(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// Outcome recorded in the audit ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UpdateEventKind {
    /// The new slot passed its assessment and was blessed.
    Blessed,
    /// The appliance fell back to the previous slot.
    Rollback,
}

impl UpdateEventKind {
    /// Returns the `print_ledger` event type.
    #[must_use]
    pub const fn event_type(self) -> &'static str {
        match self {
            Self::Blessed => "SYSTEM_UPDATE_BLESSED",
            Self::Rollback => "SYSTEM_UPDATE_ROLLBACK",
        }
    }
}

/// One A/B update outcome for the audit ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateEvent {
    /// Blessed or rolled back.
    pub kind: UpdateEventKind,
    /// Slot that holds the assessed release.
    pub slot: SlotId,
    /// Version of the assessed release.
    pub version: String,
    /// Version that ran before the update, when known.
    pub previous_version: Option<String>,
    /// Why the release failed, for a rollback.
    pub reason: Option<String>,
    /// For a rollback: whether the database snapshot was restored.
    pub restored: Option<bool>,
    /// For a restore: ledger rows the failed release wrote and the restore dropped.
    pub dropped_ledger_rows: Option<u64>,
    /// For a restore: lowercase hex `entry_hash` of the newest dropped row.
    pub dropped_ledger_head: Option<String>,
}

/// Sink for update outcomes, normally the edge ledger.
pub trait UpdateLedger: Send + Sync + fmt::Debug {
    /// Appends `event` durably.
    ///
    /// # Errors
    ///
    /// Returns the failure when the event could not be recorded.
    fn record(&self, event: &UpdateEvent) -> Result<(), OsError>;
}

/// Result of [`BootAssessor::assess`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssessmentOutcome {
    /// No update is pending; nothing was done.
    NothingPending,
    /// An update is staged but its slot has not booted yet; nothing was done.
    AwaitingReboot,
    /// The new slot passed and is now blessed.
    Blessed {
        /// Blessed slot.
        slot: SlotId,
        /// Blessed version.
        version: String,
    },
    /// A probe failed or the window ran out; a reboot was requested.
    RollbackRequested {
        /// Why the assessment failed.
        reason: String,
    },
    /// The appliance runs the previous slot again and recorded the rollback.
    RolledBack {
        /// Slot that failed.
        failed_slot: SlotId,
        /// Whether the database snapshot was restored.
        restored: bool,
    },
}

/// Runs the boot assessment of a pending update.
pub struct BootAssessor<'h> {
    host: &'h dyn ApplianceHost,
    ledger: Box<dyn UpdateLedger + 'h>,
    probes: Vec<Box<dyn AssessmentProbe + 'h>>,
    clock: Box<dyn AssessmentClock + 'h>,
    window: Duration,
}

impl fmt::Debug for BootAssessor<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BootAssessor")
            .field("ledger", &self.ledger)
            .field("probes", &self.probes)
            .field("clock", &self.clock)
            .field("window", &self.window)
            .finish_non_exhaustive()
    }
}

impl<'h> BootAssessor<'h> {
    /// Creates an assessor with no probe, the system clock, and a five-second window.
    #[must_use]
    pub fn new(host: &'h dyn ApplianceHost, ledger: Box<dyn UpdateLedger + 'h>) -> Self {
        Self {
            host,
            ledger,
            probes: Vec::new(),
            clock: Box::new(SystemAssessmentClock::new()),
            window: ASSESSMENT_WINDOW,
        }
    }

    /// Creates an assessor wired to the host's edge: health, self-test, and ledger.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] or [`OsError::InvalidValue`] when the edge
    /// token file under the state root is missing or unreadable.
    pub fn for_edge(host: &'h dyn ApplianceHost) -> Result<Self, OsError> {
        let token = read_edge_token(host)?;
        let endpoint = host.edge_endpoint();
        Ok(Self::new(
            host,
            Box::new(EdgeUpdateLedger::new(endpoint, token.clone())),
        )
        .with_probe(Box::new(EdgeHealthProbe::new(endpoint)))
        .with_probe(Box::new(EdgeSelfTestProbe::new(endpoint, token))))
    }

    /// Adds a probe; probes run in insertion order.
    #[must_use]
    pub fn with_probe(mut self, probe: Box<dyn AssessmentProbe + 'h>) -> Self {
        self.probes.push(probe);
        self
    }

    /// Replaces the clock.
    #[must_use]
    pub fn with_clock(mut self, clock: Box<dyn AssessmentClock + 'h>) -> Self {
        self.clock = clock;
        self
    }

    /// Replaces the assessment window.
    #[must_use]
    pub fn with_window(mut self, window: Duration) -> Self {
        self.window = window;
        self
    }

    /// Blesses or rolls back the pending update, if any.
    ///
    /// # Errors
    ///
    /// Returns host and ledger errors. A ledger error keeps the journal, so a
    /// later run records the outcome again.
    pub fn assess(&self) -> Result<AssessmentOutcome, OsError> {
        let Some(mut pending) = PendingUpdate::load(self.host)? else {
            return Ok(AssessmentOutcome::NothingPending);
        };
        let active = self.host.active_slot()?;
        if active != pending.slot {
            if awaits_first_boot(self.host, &pending)? {
                return Ok(AssessmentOutcome::AwaitingReboot);
            }
            return self.record_rollback(&pending);
        }
        let already_blessed = self
            .host
            .boot_entries()?
            .iter()
            .any(|entry| entry.slot() == active && entry.is_blessed());
        if !already_blessed {
            if let Err(reason) = self.run_probes() {
                pending.failure = Some(truncate(&reason, MAX_FAILURE_CHARS));
                pending.store(self.host)?;
                self.host.request_reboot(RebootReason::AssessmentFailed)?;
                return Ok(AssessmentOutcome::RollbackRequested { reason });
            }
            self.host.bless_boot(active)?;
        }
        self.ledger.record(&UpdateEvent {
            kind: UpdateEventKind::Blessed,
            slot: active,
            version: pending.version.clone(),
            previous_version: pending.previous_version.clone(),
            reason: None,
            restored: None,
            dropped_ledger_rows: None,
            dropped_ledger_head: None,
        })?;
        PendingUpdate::clear(self.host)?;
        Ok(AssessmentOutcome::Blessed {
            slot: active,
            version: pending.version,
        })
    }

    fn record_rollback(&self, pending: &PendingUpdate) -> Result<AssessmentOutcome, OsError> {
        let reason = pending
            .failure
            .clone()
            .unwrap_or_else(|| "the new slot did not finish its boot assessment".to_owned());
        self.ledger.record(&UpdateEvent {
            kind: UpdateEventKind::Rollback,
            slot: pending.slot,
            version: pending.version.clone(),
            previous_version: pending.previous_version.clone(),
            reason: Some(reason),
            restored: Some(pending.restored),
            dropped_ledger_rows: pending.dropped_ledger_rows,
            dropped_ledger_head: pending.dropped_ledger_head.as_deref().map(hex_encode),
        })?;
        self.host.remove_boot_entry(pending.slot)?;
        PendingUpdate::clear(self.host)?;
        Ok(AssessmentOutcome::RolledBack {
            failed_slot: pending.slot,
            restored: pending.restored,
        })
    }

    /// Retries each probe until it passes or the window closes.
    fn run_probes(&self) -> Result<(), String> {
        let deadline = self.clock.now().saturating_add(self.window);
        for probe in &self.probes {
            loop {
                let remaining = deadline.saturating_sub(self.clock.now());
                if remaining.is_zero() {
                    return Err(format!(
                        "{}: no pass within the {}s assessment window",
                        probe.name(),
                        self.window.as_secs_f32()
                    ));
                }
                match probe.check(remaining) {
                    Ok(()) => break,
                    Err(reason) => {
                        let remaining = deadline.saturating_sub(self.clock.now());
                        if remaining <= PROBE_RETRY_INTERVAL {
                            return Err(format!("{}: {reason}", probe.name()));
                        }
                        self.clock.pause(PROBE_RETRY_INTERVAL);
                    }
                }
            }
        }
        if self.clock.now() > deadline {
            return Err(format!(
                "probes passed after the {}s assessment window",
                self.window.as_secs_f32()
            ));
        }
        Ok(())
    }
}

/// Result of [`prepare_boot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BootPreparation {
    /// No fallback boot to prepare.
    NothingToDo,
    /// Fallback boot: the live database is readable and on the old schema.
    KeptDatabase,
    /// Fallback boot: the pre-update snapshot replaced the live database.
    RestoredSnapshot,
}

/// Readies the edge database before `zetik-edge` starts.
///
/// On a fallback boot (a pending update whose slot is not the active one), the
/// pre-update snapshot replaces the live database when the failed release
/// migrated it past the snapshot schema or left it unreadable.
///
/// A restore drops the ledger rows the failed release wrote from the live
/// chain. The replaced database is kept under [`SNAPSHOT_DIR`] as
/// `discarded-<version>.sqlite`, and the journal records how many rows were
/// dropped and the newest dropped `entry_hash`, so the `SYSTEM_UPDATE_ROLLBACK`
/// event names them.
///
/// # Errors
///
/// Returns host, journal, and database errors, including an unreadable snapshot.
pub fn prepare_boot(host: &dyn ApplianceHost) -> Result<BootPreparation, OsError> {
    let Some(mut pending) = PendingUpdate::load(host)? else {
        return Ok(BootPreparation::NothingToDo);
    };
    if host.active_slot()? == pending.slot || awaits_first_boot(host, &pending)? {
        return Ok(BootPreparation::NothingToDo);
    }
    if pending.restored {
        return Ok(BootPreparation::RestoredSnapshot);
    }
    let live = host.state_path(Path::new(EDGE_DATABASE_FILE))?;
    let live_is_usable = edge_db::quick_check(&live).is_ok()
        && edge_db::schema_version(&live).is_ok_and(|schema| schema <= pending.snapshot_schema);
    if live_is_usable {
        return Ok(BootPreparation::KeptDatabase);
    }
    let snapshot = host.state_path(&Path::new(SNAPSHOT_DIR).join(&pending.snapshot))?;
    let discarded = host.state_path(&Path::new(SNAPSHOT_DIR).join(format!(
        "{DISCARDED_DATABASE_PREFIX}{}.sqlite",
        pending.version
    )))?;
    edge_db::preserve(&live, &discarded)?;
    // An unreadable live database cannot be counted; the copy above keeps it.
    let tail = edge_db::ledger_tail(&live, &snapshot).ok();
    edge_db::restore(&snapshot, &live)?;
    pending.restored = true;
    pending.dropped_ledger_rows = tail.as_ref().map(|tail| tail.rows);
    pending.dropped_ledger_head = tail.and_then(|tail| tail.head);
    pending.store(host)?;
    Ok(BootPreparation::RestoredSnapshot)
}

/// Reports whether the staged slot's single-shot entry is still untried.
///
/// Firmware consumes the try when it boots the entry, so an untouched
/// `+1-0` counter means the reboot into the new slot has not happened yet.
fn awaits_first_boot(host: &dyn ApplianceHost, pending: &PendingUpdate) -> Result<bool, OsError> {
    Ok(host.boot_entries()?.iter().any(|entry| {
        entry.slot() == pending.slot
            && entry
                .counter()
                .is_some_and(|counter| counter.tries_left > 0 && counter.tries_done == 0)
    }))
}

/// Reads the edge Admin API key from [`EDGE_TOKEN_FILE`] under the state root.
pub(crate) fn read_edge_token(host: &dyn ApplianceHost) -> Result<String, OsError> {
    let path = host.state_path(Path::new(EDGE_TOKEN_FILE))?;
    let raw = read_bounded(&path, MAX_TOKEN_BYTES, "edge token")?;
    let token = String::from_utf8(raw)
        .map_err(|_| OsError::InvalidValue {
            what: "edge token",
            reason: "not UTF-8".to_owned(),
        })?
        .trim()
        .to_owned();
    if token.is_empty() {
        return Err(OsError::InvalidValue {
            what: "edge token",
            reason: "file is empty".to_owned(),
        });
    }
    Ok(token)
}

/// Probe passing once the edge answers `GET /healthz` with `200`.
#[derive(Debug, Clone)]
pub struct EdgeHealthProbe {
    endpoint: EdgeEndpoint,
}

impl EdgeHealthProbe {
    /// Creates the probe for `endpoint`.
    #[must_use]
    pub fn new(endpoint: EdgeEndpoint) -> Self {
        Self { endpoint }
    }
}

impl AssessmentProbe for EdgeHealthProbe {
    fn name(&self) -> &'static str {
        "edge-healthz"
    }

    fn check(&self, remaining: Duration) -> Result<(), String> {
        expect_success(
            EdgeClient::new(self.endpoint)
                .with_timeout(remaining)
                .get(EDGE_HEALTHZ_PATH, None),
        )
    }
}

/// Probe passing once the edge spooler and SQLite self-test answers `200`.
pub struct EdgeSelfTestProbe {
    endpoint: EdgeEndpoint,
    token: String,
}

impl fmt::Debug for EdgeSelfTestProbe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EdgeSelfTestProbe")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl EdgeSelfTestProbe {
    /// Creates the probe for `endpoint`, authenticated with the Admin key `token`.
    #[must_use]
    pub fn new(endpoint: EdgeEndpoint, token: String) -> Self {
        Self { endpoint, token }
    }
}

impl AssessmentProbe for EdgeSelfTestProbe {
    fn name(&self) -> &'static str {
        "edge-self-test"
    }

    fn check(&self, remaining: Duration) -> Result<(), String> {
        expect_success(
            EdgeClient::new(self.endpoint)
                .with_timeout(remaining)
                .get(EDGE_SELF_TEST_PATH, Some(&self.token)),
        )
    }
}

/// [`UpdateLedger`] posting to the edge's update-event route.
pub struct EdgeUpdateLedger {
    endpoint: EdgeEndpoint,
    token: String,
}

impl fmt::Debug for EdgeUpdateLedger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EdgeUpdateLedger")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl EdgeUpdateLedger {
    /// Creates the ledger for `endpoint`, authenticated with the Admin key `token`.
    #[must_use]
    pub fn new(endpoint: EdgeEndpoint, token: String) -> Self {
        Self { endpoint, token }
    }
}

impl UpdateLedger for EdgeUpdateLedger {
    fn record(&self, event: &UpdateEvent) -> Result<(), OsError> {
        let body = event_json(event);
        let response = EdgeClient::new(self.endpoint).post(
            EDGE_UPDATE_EVENTS_PATH,
            "application/json",
            body.as_bytes(),
            Some(&self.token),
        )?;
        if response.is_success() {
            Ok(())
        } else {
            Err(OsError::EdgeProtocol {
                reason: format!(
                    "recording {} failed with HTTP {}: {}",
                    event.kind.event_type(),
                    response.status,
                    String::from_utf8_lossy(&response.body)
                ),
            })
        }
    }
}

fn expect_success(response: Result<crate::edge::EdgeResponse, OsError>) -> Result<(), String> {
    match response {
        Ok(response) if response.is_success() => Ok(()),
        Ok(response) => Err(format!(
            "HTTP {}: {}",
            response.status,
            truncate(&String::from_utf8_lossy(&response.body), 200)
        )),
        Err(err) => Err(err.to_string()),
    }
}

/// Renders `event` as the JSON body of the update-event route.
fn event_json(event: &UpdateEvent) -> String {
    let mut fields = vec![
        format!("\"event_type\":{}", json_string(event.kind.event_type())),
        format!("\"slot\":{}", json_string(event.slot.as_str())),
        format!("\"version\":{}", json_string(&event.version)),
    ];
    if let Some(previous) = &event.previous_version {
        fields.push(format!("\"previous_version\":{}", json_string(previous)));
    }
    if let Some(reason) = &event.reason {
        fields.push(format!("\"reason\":{}", json_string(reason)));
    }
    if let Some(restored) = event.restored {
        fields.push(format!("\"restored\":{restored}"));
    }
    if let Some(rows) = event.dropped_ledger_rows {
        fields.push(format!("\"dropped_ledger_rows\":{rows}"));
    }
    if let Some(head) = &event.dropped_ledger_head {
        fields.push(format!("\"dropped_ledger_head\":{}", json_string(head)));
    }
    format!("{{{}}}", fields.join(","))
}

/// Encodes `text` as a JSON string literal.
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
