//! Lost read-back reconciliation from the printer's `~RV` RFID counters.
//!
//! A Zebra RFID printer counts every tag it encoded (`valid`) and every label
//! it voided (`void`). When a label's `^HV` read-back is lost, the edge reads
//! the counters again and compares them with its own book of the last reading:
//!
//! - `valid` grew by one: the tag is good. The serial is confirmed and the print
//!   event records the tag with `read_back = missing` and no TID.
//! - `void` grew by one: the printer voided the label. The edge records a
//!   `VOID_RFID` row and re-issues the same serial.
//! - Anything else: the job pauses and the Station operator decides, through
//!   `POST /api/v1/rfid/decisions/{decision_id}`, whether to confirm or void.
//!
//! No branch spends a serial twice or skips one.

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use zetik_spool::{PrinterPoolSpooler, RfidCounters};

use crate::error::EdgeError;
use crate::store::EdgeStore;

/// Maximum serialized byte size of a persisted RFID job continuation snapshot.
///
/// Covers multi-label SSCC-96 jobs with per-label JSON variables while bounding
/// SQLite row growth on untrusted inputs.
pub const MAX_RFID_CONTINUATION_BYTES: usize = 512 * 1024;

/// A paused RFID label waiting for the operator to confirm or void it.
///
/// Broadcast in the `rfid_reconciliation_required` event and listed by
/// `GET /api/v1/rfid/decisions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RfidPendingDecision {
    /// Identifier the operator answers with.
    pub decision_id: String,
    /// Paused print job identifier.
    pub job_id: String,
    /// Printer pool the job runs on.
    pub pool_id: String,
    /// Printer that fed the label, when the spooler reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer_id: Option<String>,
    /// Zero-based logical label sequence within the job.
    pub sequence: u64,
    /// 18-digit SSCC of the label, for `sscc_96` labels only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sscc: Option<String>,
    /// EPC the edge asked the printer to write, as uppercase hex.
    pub intended_epc: String,
    /// Counters the edge expected before this label, when it had a reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<RfidCounters>,
    /// Counters the printer reported after this label, when it answered `~RV`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<RfidCounters>,
}

/// Operator answer to a paused RFID label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RfidDecision {
    /// The tag is good: confirm the serial without a read-back.
    Confirm,
    /// The tag is bad: void the label and re-issue the serial.
    Void,
}

impl RfidDecision {
    /// Wire name used in events and ledger payloads.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Confirm => "confirm",
            Self::Void => "void",
        }
    }
}

/// Lifecycle state of a persisted RFID lost-read-back reconciliation decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RfidDecisionStatus {
    /// Waiting for an operator Confirm or Void answer.
    Pending,
    /// Operator confirmed the tag as valid.
    Confirmed,
    /// Operator voided the tag and requested re-issue of the same serial.
    Voided,
}

impl RfidDecisionStatus {
    /// Canonical SQLite and wire representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Confirmed => "CONFIRMED",
            Self::Voided => "VOIDED",
        }
    }

    /// Parses a stored status string into an [`RfidDecisionStatus`].
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "PENDING" => Some(Self::Pending),
            "CONFIRMED" => Some(Self::Confirmed),
            "VOIDED" => Some(Self::Voided),
            _ => None,
        }
    }
}

/// Persisted per-printer `~RV` RFID counter baseline row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RfidCounterBaselineRecord {
    /// Printer endpoint identifier.
    pub printer_id: String,
    /// Last known cumulative `~RV` counters.
    pub counters: RfidCounters,
    /// RFC 3339 timestamp of the last update.
    pub updated_at: String,
}

/// Persisted RFID reconciliation decision row with audit metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RfidPendingDecisionRecord {
    /// Public pending decision summary served on HTTP and SSE.
    pub decision: RfidPendingDecision,
    /// Lifecycle state (`PENDING`, `CONFIRMED`, or `VOIDED`).
    pub status: RfidDecisionStatus,
    /// Operator actor identifier who resolved the decision, when resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by: Option<String>,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last-update timestamp.
    pub updated_at: String,
    /// RFC 3339 resolution timestamp, when resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<String>,
}

/// Operator decision together with the actor who made it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RfidOperatorDecision {
    pub(crate) decision: RfidDecision,
    pub(crate) actor_id: String,
}

/// What the `~RV` counters say about a label whose read-back was lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reconciliation {
    /// `valid` grew by exactly one.
    Confirmed,
    /// `void` grew by exactly one.
    Voided,
    /// Any other difference, or no reading to compare.
    Unexplained {
        expected: Option<RfidCounters>,
        observed: Option<RfidCounters>,
    },
}

/// Detached pending decision claimed after a restart or waiter disconnect.
#[derive(Debug, Clone)]
pub(crate) struct DetachedPendingDecision {
    pub(crate) summary: RfidPendingDecision,
    pub(crate) continuation_json: Option<String>,
}

/// Result of claiming an open RFID reconciliation decision for resolution.
#[derive(Debug)]
pub(crate) enum ResolveClaim {
    /// Delivered directly to the live in-process print job waiter.
    LiveDelivered,
    /// No live waiter exists; caller must execute detached reconciliation.
    Detached(Box<DetachedPendingDecision>),
}

struct PendingDecision {
    summary: RfidPendingDecision,
    continuation_json: Option<String>,
    reply: Option<oneshot::Sender<RfidOperatorDecision>>,
    resolving: bool,
}

/// Per-printer book of `~RV` counters and the decisions waiting on operators.
pub(crate) struct RfidReconciler {
    store: EdgeStore,
    book: Mutex<BTreeMap<String, RfidCounters>>,
    pending: Mutex<BTreeMap<String, PendingDecision>>,
}

impl std::fmt::Debug for RfidReconciler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RfidReconciler").finish_non_exhaustive()
    }
}

impl RfidReconciler {
    /// Hydrates `~RV` baselines and open pending decisions from `store`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if reading persisted rows from SQLite fails.
    pub(crate) fn hydrate(store: EdgeStore) -> Result<Self, EdgeError> {
        let mut book = BTreeMap::new();
        for baseline in store.list_rfid_counter_baselines()? {
            book.insert(baseline.printer_id, baseline.counters);
        }
        let mut pending = BTreeMap::new();
        for (summary, continuation_json) in
            store.list_open_rfid_pending_decisions_with_continuation()?
        {
            pending.insert(
                summary.decision_id.clone(),
                PendingDecision {
                    summary,
                    continuation_json,
                    reply: None,
                    resolving: false,
                },
            );
        }
        Ok(Self {
            store,
            book: Mutex::new(book),
            pending: Mutex::new(pending),
        })
    }

    /// Reads `~RV` for every printer of the pool missing from the book.
    ///
    /// A printer that does not answer stays out of the book, so a later lost
    /// read-back on it pauses for the operator.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if persisting a new baseline to SQLite fails.
    pub(crate) async fn baseline(&self, spooler: &PrinterPoolSpooler) -> Result<(), EdgeError> {
        let printers: Vec<String> = spooler
            .snapshots()
            .await
            .into_iter()
            .map(|snapshot| snapshot.id)
            .filter(|id| !self.book().contains_key(id))
            .collect();
        for printer_id in printers {
            if let Ok(counters) = spooler.read_rfid_counters(&printer_id).await {
                self.store
                    .upsert_rfid_counter_baseline(&printer_id, counters)?;
                self.book().insert(printer_id, counters);
            }
        }
        Ok(())
    }

    /// Accounts for one tag the edge verified on `printer_id`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if persisting the updated baseline fails.
    pub(crate) fn record_verified(&self, printer_id: &str) -> Result<(), EdgeError> {
        let updated = {
            let mut book = self.book();
            book.get_mut(printer_id).map(|counters| {
                counters.valid = counters.valid.saturating_add(1);
                *counters
            })
        };
        if let Some(counters) = updated {
            self.store
                .upsert_rfid_counter_baseline(printer_id, counters)?;
        }
        Ok(())
    }

    /// Accounts for one label the printer voided on `printer_id`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if persisting the updated baseline fails.
    pub(crate) fn record_voided(&self, printer_id: &str) -> Result<(), EdgeError> {
        let updated = {
            let mut book = self.book();
            book.get_mut(printer_id).map(|counters| {
                counters.void = counters.void.saturating_add(1);
                *counters
            })
        };
        if let Some(counters) = updated {
            self.store
                .upsert_rfid_counter_baseline(printer_id, counters)?;
        }
        Ok(())
    }

    /// Compares fresh `~RV` counters with the book for `count` missing read-backs.
    ///
    /// When all `count` labels either succeeded (`valid +count, void +0`) or
    /// voided (`valid +0, void +count`), the baseline advances and that outcome
    /// applies to the whole batch. Mixed or unexpected deltas stay unexplained.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if persisting a reconciled baseline update fails.
    pub(crate) async fn reconcile_missing_batch(
        &self,
        spooler: &PrinterPoolSpooler,
        printer_id: Option<&str>,
        count: usize,
    ) -> Result<Reconciliation, EdgeError> {
        let Some(printer_id) = printer_id else {
            return Ok(Reconciliation::Unexplained {
                expected: None,
                observed: None,
            });
        };
        let count_u64 = u64::try_from(count).unwrap_or(u64::MAX);
        let observed = spooler.read_rfid_counters(printer_id).await.ok();
        let (expected, outcome) = {
            let book = self.book();
            let expected = book.get(printer_id).copied();
            let outcome = match (expected, observed) {
                (Some(before), Some(after)) => classify_batch(before, after, count_u64),
                _ => None,
            };
            (expected, outcome)
        };
        match (outcome, observed) {
            (Some(outcome), Some(after)) => {
                self.store.upsert_rfid_counter_baseline(printer_id, after)?;
                self.book().insert(printer_id.to_owned(), after);
                Ok(outcome)
            }
            _ => Ok(Reconciliation::Unexplained { expected, observed }),
        }
    }

    /// Replaces the book entry of `printer_id` with a fresh reading.
    ///
    /// `None` drops the entry, so the next job takes a new baseline.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if persisting or deleting the baseline in SQLite fails.
    pub(crate) fn resync(
        &self,
        printer_id: &str,
        observed: Option<RfidCounters>,
    ) -> Result<(), EdgeError> {
        if let Some(counters) = observed {
            self.store
                .upsert_rfid_counter_baseline(printer_id, counters)?;
            self.book().insert(printer_id.to_owned(), counters);
        } else {
            let _ = self.store.delete_rfid_counter_baseline(printer_id)?;
            self.book().remove(printer_id);
        }
        Ok(())
    }

    /// Drops the book entries of printers that encoded tags outside the book.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if deleting persisted baselines fails.
    pub(crate) fn forget<'a>(
        &self,
        printer_ids: impl IntoIterator<Item = &'a String>,
    ) -> Result<(), EdgeError> {
        let ids: Vec<String> = printer_ids.into_iter().cloned().collect();
        for printer_id in &ids {
            let _ = self.store.delete_rfid_counter_baseline(printer_id)?;
        }
        let mut book = self.book();
        for printer_id in &ids {
            book.remove(printer_id);
        }
        Ok(())
    }

    /// Persists and opens a decision, returning the receiver its live answer arrives on.
    ///
    /// The returned guard detaches only the in-memory waiter when the waiting job
    /// ends; the persisted pending decision remains open across restarts until an
    /// operator resolves it.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if persisting the pending decision fails.
    pub(crate) fn open(
        &self,
        summary: RfidPendingDecision,
        continuation_json: Option<String>,
    ) -> Result<(oneshot::Receiver<RfidOperatorDecision>, PendingGuard<'_>), EdgeError> {
        self.store.insert_rfid_pending_decision_with_continuation(
            &summary,
            continuation_json.as_deref(),
        )?;
        let (reply, receiver) = oneshot::channel();
        let decision_id = summary.decision_id.clone();
        self.pending_map().insert(
            decision_id.clone(),
            PendingDecision {
                summary,
                continuation_json,
                reply: Some(reply),
                resolving: false,
            },
        );
        Ok((
            receiver,
            PendingGuard {
                reconciler: self,
                decision_id,
            },
        ))
    }

    /// Persists and opens a detached decision without an active in-memory waiter.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if persisting the pending decision fails.
    pub(crate) fn open_detached(
        &self,
        summary: RfidPendingDecision,
        continuation_json: Option<String>,
    ) -> Result<(), EdgeError> {
        self.store.insert_rfid_pending_decision_with_continuation(
            &summary,
            continuation_json.as_deref(),
        )?;
        let decision_id = summary.decision_id.clone();
        self.pending_map().insert(
            decision_id,
            PendingDecision {
                summary,
                continuation_json,
                reply: None,
                resolving: false,
            },
        );
        Ok(())
    }

    /// Detaches all live in-memory waiters so graceful server shutdown completes
    /// immediately while keeping every open decision persisted in SQLite.
    pub(crate) fn detach_live_waiters(&self) {
        let mut map = self.pending_map();
        for entry in map.values_mut() {
            entry.reply = None;
        }
    }

    /// Lists open decisions in identifier order.
    pub(crate) fn pending(&self) -> Vec<RfidPendingDecision> {
        self.pending_map()
            .values()
            .map(|pending| pending.summary.clone())
            .collect()
    }

    /// Claims an open decision for operator resolution.
    ///
    /// If a live print job is awaiting the decision, delivers the answer directly
    /// and persists the terminal status in SQLite. Otherwise marks the decision as
    /// resolving and returns [`ResolveClaim::Detached`] so the caller completes
    /// post-restart reconciliation.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] for an unknown or already resolved decision,
    /// [`EdgeError::Conflict`] if another resolution is currently in flight, or
    /// [`EdgeError::Storage`] if persisting the status transition fails.
    pub(crate) fn claim_resolve(
        &self,
        decision_id: &str,
        decision: &RfidOperatorDecision,
    ) -> Result<ResolveClaim, EdgeError> {
        let mut live_delivered = false;
        let detached = {
            let mut map = self.pending_map();
            let entry = map.get_mut(decision_id).ok_or_else(|| {
                EdgeError::NotFound(format!("RFID decision `{decision_id}` not found"))
            })?;
            if entry.resolving {
                return Err(EdgeError::Conflict(format!(
                    "RFID decision `{decision_id}` is already being resolved"
                )));
            }
            if let Some(reply) = entry.reply.take() {
                if reply.send(decision.clone()).is_ok() {
                    map.remove(decision_id);
                    live_delivered = true;
                    None
                } else {
                    entry.resolving = true;
                    Some(DetachedPendingDecision {
                        summary: entry.summary.clone(),
                        continuation_json: entry.continuation_json.clone(),
                    })
                }
            } else {
                entry.resolving = true;
                Some(DetachedPendingDecision {
                    summary: entry.summary.clone(),
                    continuation_json: entry.continuation_json.clone(),
                })
            }
        };

        if live_delivered {
            self.store.resolve_rfid_pending_decision(
                decision_id,
                decision.decision,
                &decision.actor_id,
            )?;
            return Ok(ResolveClaim::LiveDelivered);
        }

        let detached = detached.ok_or_else(|| {
            EdgeError::NotFound(format!("RFID decision `{decision_id}` not found"))
        })?;
        Ok(ResolveClaim::Detached(Box::new(detached)))
    }

    /// Persists the terminal status of a detached decision and removes it from memory.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if updating SQLite fails.
    pub(crate) fn finish_detached_resolve(
        &self,
        decision_id: &str,
        decision: RfidDecision,
        actor_id: &str,
    ) -> Result<(), EdgeError> {
        self.store
            .resolve_rfid_pending_decision(decision_id, decision, actor_id)?;
        self.pending_map().remove(decision_id);
        Ok(())
    }

    /// Releases the in-flight lock on a detached decision if pre-side-effect setup failed.
    pub(crate) fn abort_detached_resolve(&self, decision_id: &str) {
        if let Some(entry) = self.pending_map().get_mut(decision_id) {
            entry.resolving = false;
        }
    }

    fn book(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, RfidCounters>> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn pending_map(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, PendingDecision>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Detaches the in-memory waiter when the live print job stops waiting.
pub(crate) struct PendingGuard<'a> {
    reconciler: &'a RfidReconciler,
    decision_id: String,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        if let Some(entry) = self.reconciler.pending_map().get_mut(&self.decision_id) {
            entry.reply = None;
        }
    }
}

/// Maps a counter difference to a confirmed or voided batch when unanimous.
fn classify_batch(before: RfidCounters, after: RfidCounters, count: u64) -> Option<Reconciliation> {
    if count == 0 {
        return None;
    }
    let valid = after.valid.checked_sub(before.valid)?;
    let void = after.void.checked_sub(before.void)?;
    match (valid, void) {
        (v, 0) if v == count => Some(Reconciliation::Confirmed),
        (0, w) if w == count => Some(Reconciliation::Voided),
        _ => None,
    }
}

#[cfg(test)]
fn classify(before: RfidCounters, after: RfidCounters) -> Option<Reconciliation> {
    classify_batch(before, after, 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn counters(valid: u64, void: u64) -> RfidCounters {
        RfidCounters { valid, void }
    }

    #[test]
    fn one_more_valid_tag_confirms() {
        assert_eq!(
            classify(counters(3, 1), counters(4, 1)),
            Some(Reconciliation::Confirmed)
        );
    }

    #[test]
    fn one_more_void_label_voids() {
        assert_eq!(
            classify(counters(3, 1), counters(3, 2)),
            Some(Reconciliation::Voided)
        );
    }

    #[test]
    fn other_differences_stay_unexplained() {
        assert_eq!(classify(counters(3, 0), counters(5, 0)), None);
        assert_eq!(classify(counters(3, 0), counters(3, 0)), None);
        assert_eq!(classify(counters(3, 0), counters(4, 1)), None);
        assert_eq!(classify(counters(3, 0), counters(0, 0)), None);
    }

    #[test]
    fn batch_classification_requires_unanimous_delta() {
        assert_eq!(
            classify_batch(counters(2, 1), counters(5, 1), 3),
            Some(Reconciliation::Confirmed)
        );
        assert_eq!(
            classify_batch(counters(2, 1), counters(2, 4), 3),
            Some(Reconciliation::Voided)
        );
        assert_eq!(classify_batch(counters(2, 1), counters(4, 2), 3), None);
        assert_eq!(classify_batch(counters(2, 1), counters(2, 1), 0), None);
    }

    // An unknown decision answering 404 is public behavior, covered over HTTP
    // in tests/rfid_read_back_lost.rs.
}
