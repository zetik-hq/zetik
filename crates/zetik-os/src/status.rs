//! `slot-status`: which A/B Root Slot runs, what each holds, and any pending update.

// Rust guideline compliant 2026-12-12

use std::fmt::Write as _;

use crate::boot::BootEntry;
use crate::error::OsError;
use crate::host::ApplianceHost;
use crate::journal::PendingUpdate;
use crate::slot::SlotId;

/// State of one A/B Root Slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotReport {
    /// The slot.
    pub slot: SlotId,
    /// Whether the running system booted from this slot.
    pub active: bool,
    /// Boot entry of the slot, when it has one.
    pub entry: Option<BootEntry>,
}

/// Snapshot of both slots and the update journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotStatus {
    /// Slot the running system booted from.
    pub active: SlotId,
    /// Slot A, then slot B.
    pub slots: [SlotReport; 2],
    /// Update awaiting boot assessment or rollback audit, if any.
    pub pending: Option<PendingUpdate>,
}

impl SlotStatus {
    /// Reads the slot state from `host`.
    ///
    /// # Errors
    ///
    /// Returns host errors, or [`OsError::InvalidValue`] for a corrupt journal.
    pub fn read(host: &dyn ApplianceHost) -> Result<Self, OsError> {
        let active = host.active_slot()?;
        let entries = host.boot_entries()?;
        let report = |slot: SlotId| SlotReport {
            slot,
            active: slot == active,
            entry: entries.iter().find(|entry| entry.slot() == slot).cloned(),
        };
        Ok(Self {
            active,
            slots: [report(SlotId::A), report(SlotId::B)],
            pending: PendingUpdate::load(host)?,
        })
    }

    /// Renders the status as stable `key: value` lines for consoles and logs.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "active: {}", self.active);
        for report in &self.slots {
            let state = match &report.entry {
                None => "no boot entry".to_owned(),
                Some(entry) => {
                    let health = match entry.counter() {
                        None => "blessed".to_owned(),
                        Some(_) if entry.is_bad() => "bad".to_owned(),
                        Some(counter) => format!("on trial, {} tries left", counter.tries_left),
                    };
                    format!("{} ({health})", entry.version())
                }
            };
            let marker = if report.active { " [running]" } else { "" };
            let _ = writeln!(out, "slot {}: {state}{marker}", report.slot);
        }
        match &self.pending {
            None => {
                let _ = writeln!(out, "pending: none");
            }
            Some(pending) => {
                let _ = writeln!(
                    out,
                    "pending: {} on slot {} (snapshot {}, schema {})",
                    pending.version, pending.slot, pending.snapshot, pending.snapshot_schema
                );
                if let Some(failure) = &pending.failure {
                    let _ = writeln!(out, "failure: {failure}");
                }
            }
        }
        out
    }
}
