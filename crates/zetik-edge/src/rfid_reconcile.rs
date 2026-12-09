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

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use zetik_spool::{PrinterPoolSpooler, RfidCounters};

use crate::auth::ApiKeyScope;
use crate::error::EdgeError;
use crate::server::{ApiResult, EdgeServer};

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

struct PendingDecision {
    summary: RfidPendingDecision,
    reply: oneshot::Sender<RfidOperatorDecision>,
}

/// Per-printer book of `~RV` counters and the decisions waiting on operators.
#[derive(Default)]
pub(crate) struct RfidReconciler {
    book: Mutex<BTreeMap<String, RfidCounters>>,
    pending: Mutex<BTreeMap<String, PendingDecision>>,
}

impl std::fmt::Debug for RfidReconciler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RfidReconciler").finish_non_exhaustive()
    }
}

impl RfidReconciler {
    /// Reads `~RV` for every printer of the pool missing from the book.
    ///
    /// A printer that does not answer stays out of the book, so a later lost
    /// read-back on it pauses for the operator.
    pub(crate) async fn baseline(&self, spooler: &PrinterPoolSpooler) {
        let printers: Vec<String> = spooler
            .snapshots()
            .await
            .into_iter()
            .map(|snapshot| snapshot.id)
            .filter(|id| !self.book().contains_key(id))
            .collect();
        for printer_id in printers {
            if let Ok(counters) = spooler.read_rfid_counters(&printer_id).await {
                self.book().insert(printer_id, counters);
            }
        }
    }

    /// Accounts for one tag the edge verified on `printer_id`.
    pub(crate) fn record_verified(&self, printer_id: &str) {
        if let Some(counters) = self.book().get_mut(printer_id) {
            counters.valid = counters.valid.saturating_add(1);
        }
    }

    /// Accounts for one label the printer voided on `printer_id`.
    pub(crate) fn record_voided(&self, printer_id: &str) {
        if let Some(counters) = self.book().get_mut(printer_id) {
            counters.void = counters.void.saturating_add(1);
        }
    }

    /// Compares fresh `~RV` counters with the book after a lost read-back.
    pub(crate) async fn reconcile_missing(
        &self,
        spooler: &PrinterPoolSpooler,
        printer_id: Option<&str>,
    ) -> Reconciliation {
        let Some(printer_id) = printer_id else {
            return Reconciliation::Unexplained {
                expected: None,
                observed: None,
            };
        };
        let observed = spooler.read_rfid_counters(printer_id).await.ok();
        let mut book = self.book();
        let expected = book.get(printer_id).copied();
        let outcome = match (expected, observed) {
            (Some(before), Some(after)) => classify(before, after),
            _ => None,
        };
        match (outcome, observed) {
            (Some(outcome), Some(after)) => {
                book.insert(printer_id.to_owned(), after);
                outcome
            }
            _ => Reconciliation::Unexplained { expected, observed },
        }
    }

    /// Replaces the book entry of `printer_id` with a fresh reading.
    ///
    /// `None` drops the entry, so the next job takes a new baseline.
    pub(crate) fn resync(&self, printer_id: &str, observed: Option<RfidCounters>) {
        let mut book = self.book();
        match observed {
            Some(counters) => {
                book.insert(printer_id.to_owned(), counters);
            }
            None => {
                book.remove(printer_id);
            }
        }
    }

    /// Drops the book entries of printers that encoded tags outside the book.
    pub(crate) fn forget<'a>(&self, printer_ids: impl IntoIterator<Item = &'a String>) {
        let mut book = self.book();
        for printer_id in printer_ids {
            book.remove(printer_id);
        }
    }

    /// Opens a decision and returns the receiver its answer arrives on.
    ///
    /// The returned guard withdraws the decision when the waiting job ends.
    pub(crate) fn open(
        &self,
        summary: RfidPendingDecision,
    ) -> (oneshot::Receiver<RfidOperatorDecision>, PendingGuard<'_>) {
        let (reply, receiver) = oneshot::channel();
        let decision_id = summary.decision_id.clone();
        self.pending_map()
            .insert(decision_id.clone(), PendingDecision { summary, reply });
        (
            receiver,
            PendingGuard {
                reconciler: self,
                decision_id,
            },
        )
    }

    /// Lists open decisions in identifier order.
    pub(crate) fn pending(&self) -> Vec<RfidPendingDecision> {
        self.pending_map()
            .values()
            .map(|pending| pending.summary.clone())
            .collect()
    }

    /// Delivers the operator's answer to the paused job.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] for an unknown or already answered
    /// decision, and [`EdgeError::Conflict`] when the job stopped waiting.
    pub(crate) fn resolve(
        &self,
        decision_id: &str,
        decision: RfidOperatorDecision,
    ) -> Result<(), EdgeError> {
        let pending = self.pending_map().remove(decision_id).ok_or_else(|| {
            EdgeError::NotFound(format!("RFID decision `{decision_id}` not found"))
        })?;
        pending.reply.send(decision).map_err(|_| {
            EdgeError::Conflict(format!(
                "RFID decision `{decision_id}` is no longer awaited"
            ))
        })
    }

    fn book(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, RfidCounters>> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn pending_map(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, PendingDecision>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Withdraws an open decision when the job waiting on it goes away.
pub(crate) struct PendingGuard<'a> {
    reconciler: &'a RfidReconciler,
    decision_id: String,
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        self.reconciler.pending_map().remove(&self.decision_id);
    }
}

/// Maps a counter difference to a confirmed or voided tag, if it is exactly one.
fn classify(before: RfidCounters, after: RfidCounters) -> Option<Reconciliation> {
    let valid = after.valid.checked_sub(before.valid)?;
    let void = after.void.checked_sub(before.void)?;
    match (valid, void) {
        (1, 0) => Some(Reconciliation::Confirmed),
        (0, 1) => Some(Reconciliation::Voided),
        _ => None,
    }
}

/// Operator answer posted to `POST /api/v1/rfid/decisions/{decision_id}`.
#[derive(Debug, Clone, Copy, Deserialize)]
struct RfidDecisionRequest {
    decision: RfidDecision,
}

/// Acknowledgement returned once the paused job received the answer.
#[derive(Debug, Clone, Serialize)]
struct RfidDecisionResponse {
    decision_id: String,
    decision: RfidDecision,
    actor_id: String,
}

/// Attaches the RFID decision routes used by the Station prompt.
pub(crate) fn with_rfid_decision_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router
        .route("/api/v1/rfid/decisions", get(list_rfid_decisions_handler))
        .route(
            "/api/v1/rfid/decisions/{decision_id}",
            post(resolve_rfid_decision_handler),
        )
}

const DECISION_SCOPES: [ApiKeyScope; 3] = [
    ApiKeyScope::Station,
    ApiKeyScope::Supervise,
    ApiKeyScope::Admin,
];

async fn list_rfid_decisions_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<RfidPendingDecision>>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&DECISION_SCOPES)?;
    Ok(Json(server.rfid_reconciler().pending()))
}

async fn resolve_rfid_decision_handler(
    State(server): State<EdgeServer>,
    Path(decision_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<RfidDecisionRequest>,
) -> ApiResult<Json<RfidDecisionResponse>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&DECISION_SCOPES)?;
    server.rfid_reconciler().resolve(
        &decision_id,
        RfidOperatorDecision {
            decision: req.decision,
            actor_id: principal.actor_id.clone(),
        },
    )?;
    Ok(Json(RfidDecisionResponse {
        decision_id,
        decision: req.decision,
        actor_id: principal.actor_id,
    }))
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
    fn unknown_decision_is_not_found() {
        let reconciler = RfidReconciler::default();
        let answer = RfidOperatorDecision {
            decision: RfidDecision::Confirm,
            actor_id: "apikey:station-1".to_owned(),
        };
        assert!(matches!(
            reconciler.resolve("rfd-missing", answer),
            Err(EdgeError::NotFound(_))
        ));
    }
}
