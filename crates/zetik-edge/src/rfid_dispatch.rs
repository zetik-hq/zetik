//! Per-label RFID dispatch with dead-chip voiding and same-serial re-issue.
//!
//! On ZPL2, each label goes to the printer on its own so the
//! edge can check its read-back before it spends the next serial. A tag that
//! fails verification is voided: the edge appends one `VOID_RFID` ledger row,
//! broadcasts an `rfid_voided` event, and re-issues the same SSCC on the next
//! physical label. The serial cursor only advances on a confirmed tag, so a job
//! keeps a contiguous SSCC range with no gap and no duplicate. A job that pauses
//! returns the serials it did not print to their lease.
//!
//! After `max_consecutive_voids` dead chips in a row, the printer is faulted
//! and the job fails over to an RFID-capable backup that resumes at the
//! serial cursor. With no such backup online, the job pauses instead: no
//! label of an RFID job ever goes to a printer without an encoder.
//!
//! A label whose read-back is lost is reconciled from the printer's `~RV`
//! counters (see [`crate::rfid_reconcile`]). When the counters cannot explain
//! it, the job pauses until an operator confirms or voids the label.

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;
use std::time::Duration;

use tokio::sync::broadcast;
use zetik_spool::{
    BurstReport, FailoverRecord, LabelUnit, PrinterPoolSpooler, RfidCounters, SpoolError,
};

use crate::auth::generate_id;
use crate::cbor::CborValue;
use crate::error::EdgeError;
use crate::events::EdgeEvent;
use crate::ledger::{
    LedgerEventInput, RFID_RECONCILIATION_DECIDED_EVENT_TYPE,
    RFID_RECONCILIATION_REQUIRED_EVENT_TYPE, VOID_RFID_EVENT_TYPE,
};
use crate::models::PrinterRfidCalibration;
use crate::rfid::{
    RfidLabelPlan, RfidPrintJob, RfidTagOutcome, RfidTagRecord, RfidVoidReason,
    require_all_verified, verify_read_backs, verify_tag,
};
use crate::rfid_reconcile::{
    Reconciliation, RfidDecision, RfidOperatorDecision, RfidPendingDecision, RfidReconciler,
};
use crate::store::EdgeStore;

/// Actor recorded on edge-generated RFID ledger rows.
const SYSTEM_ACTOR_ID: &str = "system:zetik-edge";

/// Ledger event type sealed when a job moves to another printer.
const FAILOVER_TRIGGERED_EVENT_TYPE: &str = "FAILOVER_TRIGGERED";

/// Failover reason recorded after `max_consecutive_voids` dead chips in a row.
const RFID_FAILOVER_REASON: &str = "rfid_consecutive_voids";

/// Where an RFID job runs and reports.
pub(crate) struct RfidDispatchContext<'a> {
    pub(crate) store: &'a EdgeStore,
    pub(crate) events: &'a broadcast::Sender<EdgeEvent>,
    pub(crate) spooler: &'a PrinterPoolSpooler,
    pub(crate) job_id: &'a str,
    pub(crate) pool_id: &'a str,
    pub(crate) edge_node_id: &'a str,
    pub(crate) reconciler: &'a RfidReconciler,
    /// RFID calibration of each pool printer, keyed by printer id.
    pub(crate) calibrations: &'a BTreeMap<String, PrinterRfidCalibration>,
}

impl RfidDispatchContext<'_> {
    /// Calibration of `printer_id`, or the defaults for an unknown printer.
    fn calibration_of(&self, printer_id: Option<&str>) -> PrinterRfidCalibration {
        printer_id
            .and_then(|id| self.calibrations.get(id))
            .cloned()
            .unwrap_or_default()
    }

    /// Calibration of the printer the next dispatch would pick.
    async fn next_calibration(&self, needs_rfid: bool) -> PrinterRfidCalibration {
        let printer_id = self.spooler.next_printer_id(needs_rfid).await;
        self.calibration_of(printer_id.as_deref())
    }
}

/// Result of an RFID job that completed or paused.
#[derive(Debug)]
pub(crate) struct RfidDispatchOutcome {
    /// Aggregate of every physical label fed, voided ones included.
    pub(crate) report: BurstReport,
    /// Confirmed tags in logical label order.
    pub(crate) tags: Vec<RfidTagRecord>,
    /// Labels voided by failed read-after-write or by the operator.
    pub(crate) void_count: u32,
    /// Failovers to an RFID-capable backup, already sealed in the ledger.
    pub(crate) rfid_failovers: Vec<FailoverRecord>,
    /// Why the job paused before its last label, when no RFID backup was left.
    pub(crate) pause_reason: Option<String>,
}

impl RfidDispatchOutcome {
    /// Wraps a plain burst that carries no RFID tag.
    pub(crate) const fn plain(report: BurstReport) -> Self {
        Self {
            report,
            tags: Vec::new(),
            void_count: 0,
            rfid_failovers: Vec::new(),
            pause_reason: None,
        }
    }
}

/// Prints an RFID job and returns its confirmed tags and VOID counter.
///
/// On ZPL2, labels go out one at a time and every tag is read back. The other
/// thermal languages cannot report a tag, so their labels go out as one burst
/// and rely on the printer's own retry and VOID.
///
/// A run of `max_consecutive_voids` dead chips fails the job over to an
/// RFID-capable backup, or ends it early with `pause_reason` set and the
/// unprinted serials returned to their lease.
///
/// # Errors
///
/// Returns [`EdgeError::Spool`] on a printer failure, or another
/// [`EdgeError`] when allocation, compilation or a ledger write fails.
pub(crate) async fn dispatch_rfid_job(
    ctx: &RfidDispatchContext<'_>,
    job: &RfidPrintJob,
) -> Result<RfidDispatchOutcome, EdgeError> {
    if !job.verifies() {
        let calibration = ctx.next_calibration(false).await;
        let (labels, plans) = job.encode(ctx.store, ctx.edge_node_id, &calibration)?;
        let report = ctx.spooler.dispatch_burst(&labels).await?;
        // Unverified tags move the `~RV` counters without the book seeing them.
        ctx.reconciler.forget(report.printed_by_printer.keys());
        let tags = require_all_verified(verify_read_backs(&plans, &report.rfid_read_backs, false))
            .map_err(EdgeError::Conflict)?;
        return Ok(RfidDispatchOutcome {
            tags,
            ..RfidDispatchOutcome::plain(report)
        });
    }

    let reservation = job.allocate_serials(ctx.store, ctx.edge_node_id)?;
    let serials = reservation.serials.iter().cloned();
    ctx.reconciler.baseline(ctx.spooler).await;
    let mut outcome = RfidDispatchOutcome {
        tags: Vec::with_capacity(job.label_count()),
        ..RfidDispatchOutcome::plain(empty_report(ctx.pool_id))
    };
    let mut physical_sequence = 0_u64;
    // Voided tags since the last verified tag or failover, across serials.
    let mut consecutive_voids = 0_u32;
    for (sequence, sscc) in (0_u64..).zip(serials) {
        let mut attempt = 0_u32;
        loop {
            attempt += 1;
            // Compiled for the printer that will encode it, a backup after failover.
            let calibration = ctx.next_calibration(true).await;
            let (label, plan) =
                job.compile_attempt(physical_sequence, sequence, sscc.clone(), &calibration)?;
            let burst = ctx
                .spooler
                .dispatch_burst(std::slice::from_ref(&label))
                .await?;
            let read_back = burst.rfid_read_backs.get(&physical_sequence).cloned();
            let printer_id = burst.printed_by_printer.keys().next().cloned();
            merge_report(&mut outcome.report, burst);
            physical_sequence += 1;

            let printed = PrintedAttempt {
                label: &label,
                plan: &plan,
                attempt,
                printer_id,
            };
            let cause = match settle_attempt(ctx, &printed, read_back.as_ref()).await? {
                Settled::Confirmed(record) => {
                    outcome.tags.push(record);
                    consecutive_voids = 0;
                    break;
                }
                Settled::Void(cause) => cause,
            };
            outcome.void_count += 1;
            consecutive_voids += 1;
            record_void(ctx, &printed, cause, outcome.void_count)?;
            let max_consecutive_voids = printed
                .printer_id
                .as_deref()
                .map_or(calibration.max_consecutive_voids, |id| {
                    ctx.calibration_of(Some(id)).max_consecutive_voids
                });
            if consecutive_voids < max_consecutive_voids {
                continue;
            }
            let streak = VoidStreak {
                plan: &plan,
                printer_id: printed.printer_id,
                consecutive_voids,
            };
            let Some(record) = fail_over_rfid(ctx, streak).await? else {
                let serial = sscc
                    .as_deref()
                    .map_or_else(String::new, |sscc| format!(" on SSCC {sscc}"));
                outcome.pause_reason = Some(format!(
                    "RFID label {sequence} voided {consecutive_voids} times in a row{serial}; \
                     no RFID-capable backup printer is online"
                ));
                // Every tag of the current serial is voided, so it and the
                // serials after it are on no valid tag.
                reservation.release_unused(ctx.store, outcome.tags.len())?;
                return Ok(outcome);
            };
            outcome.rfid_failovers.push(record);
            consecutive_voids = 0;
        }
    }
    Ok(outcome)
}

/// A run of dead chips that reached the printer's `max_consecutive_voids`.
struct VoidStreak<'a> {
    plan: &'a RfidLabelPlan,
    printer_id: Option<String>,
    consecutive_voids: u32,
}

/// Moves the job to an RFID-capable backup, or pauses it when none is online.
///
/// On failover, appends one `FAILOVER_TRIGGERED` row naming the source,
/// the target and the logical cursor, then broadcasts `rfid_failover`.
/// Without a backup, broadcasts `rfid_paused` and returns `None`.
async fn fail_over_rfid(
    ctx: &RfidDispatchContext<'_>,
    streak: VoidStreak<'_>,
) -> Result<Option<FailoverRecord>, EdgeError> {
    let sequence = streak.plan.sequence();
    let sscc = streak.plan.sscc().map(str::to_owned);
    let failover = match &streak.printer_id {
        Some(printer_id) => {
            ctx.spooler
                .trigger_rfid_failover(printer_id, RFID_FAILOVER_REASON, sequence)
                .await
        }
        None => Err(SpoolError::PoolExhausted {
            pool_id: ctx.pool_id.to_owned(),
        }),
    };
    let record = match failover {
        Ok(record) => record,
        Err(SpoolError::PoolExhausted { .. }) => {
            let _ = ctx.events.send(EdgeEvent::RfidPaused {
                job_id: ctx.job_id.to_owned(),
                pool_id: ctx.pool_id.to_owned(),
                printer_id: streak.printer_id,
                sequence,
                sscc,
                consecutive_voids: streak.consecutive_voids,
            });
            return Ok(None);
        }
        Err(err) => return Err(err.into()),
    };

    let mut payload = BTreeMap::new();
    payload.insert(
        "pool_id".to_owned(),
        CborValue::Text(ctx.pool_id.to_owned()),
    );
    payload.insert(
        "from_printer_id".to_owned(),
        CborValue::Text(record.from_printer_id.clone()),
    );
    payload.insert(
        "to_printer_id".to_owned(),
        CborValue::Text(record.to_printer_id.clone()),
    );
    payload.insert("reason".to_owned(), CborValue::Text(record.reason.clone()));
    payload.insert(
        "at_sequence".to_owned(),
        CborValue::Unsigned(record.at_sequence),
    );
    payload.insert(
        "consecutive_voids".to_owned(),
        CborValue::Unsigned(u64::from(streak.consecutive_voids)),
    );
    payload.insert(
        "failover_latency_ms".to_owned(),
        CborValue::Unsigned(record.failover_latency_ms),
    );
    if let Some(sscc) = &sscc {
        payload.insert("sscc".to_owned(), CborValue::Text(sscc.clone()));
    }
    ctx.store.append_ledger_event(LedgerEventInput {
        event_id: generate_id("evt")?,
        event_type: FAILOVER_TRIGGERED_EVENT_TYPE.to_owned(),
        job_id: Some(ctx.job_id.to_owned()),
        actor_id: SYSTEM_ACTOR_ID.to_owned(),
        payload,
    })?;
    let _ = ctx.events.send(EdgeEvent::RfidFailover {
        job_id: ctx.job_id.to_owned(),
        pool_id: ctx.pool_id.to_owned(),
        sscc,
        consecutive_voids: streak.consecutive_voids,
        record: record.clone(),
    });
    Ok(Some(record))
}

/// One physical label fed for a logical label.
struct PrintedAttempt<'a> {
    label: &'a LabelUnit,
    plan: &'a RfidLabelPlan,
    attempt: u32,
    printer_id: Option<String>,
}

/// Why a label is voided and who voided it.
struct VoidCause {
    reason: RfidVoidReason,
    actor_id: String,
    read_back_epc_hex: Option<String>,
}

impl VoidCause {
    fn system(read_back_epc_hex: Option<String>) -> Self {
        Self {
            reason: RfidVoidReason::from_read_back(read_back_epc_hex.as_deref()),
            actor_id: SYSTEM_ACTOR_ID.to_owned(),
            read_back_epc_hex,
        }
    }
}

/// Final state of one physical label.
enum Settled {
    /// The serial is spent on this tag.
    Confirmed(RfidTagRecord),
    /// The label is voided and the serial goes on the next one.
    Void(VoidCause),
}

/// Decides whether a printed label confirms its serial or is voided.
///
/// A lost read-back is reconciled from `~RV`, then from the operator.
async fn settle_attempt(
    ctx: &RfidDispatchContext<'_>,
    printed: &PrintedAttempt<'_>,
    read_back: Option<&zetik_spool::RfidReadBack>,
) -> Result<Settled, EdgeError> {
    let printer_id = printed.printer_id.as_deref();
    match verify_tag(printed.plan, read_back, printed.attempt) {
        RfidTagOutcome::Verified(record) => {
            if let Some(printer_id) = printer_id {
                ctx.reconciler.record_verified(printer_id);
            }
            Ok(Settled::Confirmed(record))
        }
        RfidTagOutcome::Unverified {
            read_back_epc_hex: Some(epc),
            ..
        } => {
            if let Some(printer_id) = printer_id {
                ctx.reconciler.record_voided(printer_id);
            }
            Ok(Settled::Void(VoidCause::system(Some(epc))))
        }
        RfidTagOutcome::Unverified {
            read_back_epc_hex: None,
            ..
        } => match ctx
            .reconciler
            .reconcile_missing(ctx.spooler, printer_id)
            .await
        {
            Reconciliation::Confirmed => Ok(Settled::Confirmed(
                printed.plan.record_missing(printed.attempt),
            )),
            Reconciliation::Voided => Ok(Settled::Void(VoidCause::system(None))),
            Reconciliation::Unexplained { expected, observed } => {
                let answer = await_operator(ctx, printed, expected, observed).await?;
                Ok(match answer.decision {
                    RfidDecision::Confirm => {
                        Settled::Confirmed(printed.plan.record_missing(printed.attempt))
                    }
                    RfidDecision::Void => Settled::Void(VoidCause {
                        reason: RfidVoidReason::OperatorVoid,
                        actor_id: answer.actor_id,
                        read_back_epc_hex: None,
                    }),
                })
            }
        },
    }
}

/// Pauses the job on an unexplained lost read-back until the operator answers.
///
/// Seals the request and the answer in the ledger, then re-reads `~RV` so the
/// next label compares against the printer's real counters.
async fn await_operator(
    ctx: &RfidDispatchContext<'_>,
    printed: &PrintedAttempt<'_>,
    expected: Option<RfidCounters>,
    observed: Option<RfidCounters>,
) -> Result<RfidOperatorDecision, EdgeError> {
    let pending = RfidPendingDecision {
        decision_id: generate_id("rfd")?,
        job_id: ctx.job_id.to_owned(),
        pool_id: ctx.pool_id.to_owned(),
        printer_id: printed.printer_id.clone(),
        sequence: printed.plan.sequence(),
        sscc: printed.plan.sscc().map(str::to_owned),
        intended_epc: printed.plan.epc_hex().to_owned(),
        expected,
        observed,
    };
    append_required_row(ctx, printed.label, &pending)?;
    let (receiver, _guard) = ctx.reconciler.open(pending.clone());
    let _ = ctx
        .events
        .send(EdgeEvent::RfidReconciliationRequired(pending.clone()));
    let answer = receiver.await.map_err(|_| {
        EdgeError::Conflict(format!(
            "RFID decision `{}` was withdrawn",
            pending.decision_id
        ))
    })?;

    let mut payload = BTreeMap::new();
    payload.insert(
        "decision_id".to_owned(),
        CborValue::Text(pending.decision_id.clone()),
    );
    payload.insert(
        "decision".to_owned(),
        CborValue::Text(answer.decision.as_str().to_owned()),
    );
    payload.insert("sequence".to_owned(), CborValue::Unsigned(pending.sequence));
    if let Some(sscc) = &pending.sscc {
        payload.insert("sscc".to_owned(), CborValue::Text(sscc.clone()));
    }
    ctx.store.append_ledger_event(LedgerEventInput {
        event_id: generate_id("evt")?,
        event_type: RFID_RECONCILIATION_DECIDED_EVENT_TYPE.to_owned(),
        job_id: Some(ctx.job_id.to_owned()),
        actor_id: answer.actor_id.clone(),
        payload,
    })?;

    if let Some(printer_id) = &pending.printer_id {
        let fresh = ctx.spooler.read_rfid_counters(printer_id).await.ok();
        ctx.reconciler.resync(printer_id, fresh);
    }
    let _ = ctx.events.send(EdgeEvent::RfidReconciliationResolved {
        decision_id: pending.decision_id,
        job_id: pending.job_id,
        pool_id: pending.pool_id,
        decision: answer.decision,
        actor_id: answer.actor_id.clone(),
    });
    Ok(answer)
}

/// Appends the `RFID_RECONCILIATION_REQUIRED` row for a paused label.
fn append_required_row(
    ctx: &RfidDispatchContext<'_>,
    label: &LabelUnit,
    pending: &RfidPendingDecision,
) -> Result<(), EdgeError> {
    let mut payload = label_context_payload(LabelContext {
        pool_id: &pending.pool_id,
        sequence: pending.sequence,
        physical_sequence: label.sequence,
        sscc: pending.sscc.as_deref(),
        intended_epc: &pending.intended_epc,
        printer_id: pending.printer_id.as_deref(),
    });
    payload.insert(
        "decision_id".to_owned(),
        CborValue::Text(pending.decision_id.clone()),
    );
    if let Some(expected) = pending.expected {
        payload.insert("expected".to_owned(), counters_to_cbor(expected));
    }
    if let Some(observed) = pending.observed {
        payload.insert("observed".to_owned(), counters_to_cbor(observed));
    }
    ctx.store
        .append_ledger_event(LedgerEventInput {
            event_id: generate_id("evt")?,
            event_type: RFID_RECONCILIATION_REQUIRED_EVENT_TYPE.to_owned(),
            job_id: Some(ctx.job_id.to_owned()),
            actor_id: SYSTEM_ACTOR_ID.to_owned(),
            payload,
        })
        .map(drop)
}

/// Identifies one physical label in the RFID ledger rows that name it.
#[derive(Clone, Copy)]
struct LabelContext<'a> {
    pool_id: &'a str,
    sequence: u64,
    physical_sequence: u64,
    sscc: Option<&'a str>,
    intended_epc: &'a str,
    printer_id: Option<&'a str>,
}

/// Builds the ledger payload keys shared by `VOID_RFID` and reconciliation rows.
fn label_context_payload(label: LabelContext<'_>) -> BTreeMap<String, CborValue> {
    let mut payload = BTreeMap::new();
    payload.insert(
        "pool_id".to_owned(),
        CborValue::Text(label.pool_id.to_owned()),
    );
    payload.insert("sequence".to_owned(), CborValue::Unsigned(label.sequence));
    payload.insert(
        "physical_sequence".to_owned(),
        CborValue::Unsigned(label.physical_sequence),
    );
    if let Some(sscc) = label.sscc {
        payload.insert("sscc".to_owned(), CborValue::Text(sscc.to_owned()));
    }
    payload.insert(
        "intended_epc".to_owned(),
        CborValue::Text(label.intended_epc.to_owned()),
    );
    if let Some(printer_id) = label.printer_id {
        payload.insert(
            "printer_id".to_owned(),
            CborValue::Text(printer_id.to_owned()),
        );
    }
    payload
}

fn counters_to_cbor(counters: RfidCounters) -> CborValue {
    let mut map = BTreeMap::new();
    map.insert("valid".to_owned(), CborValue::Unsigned(counters.valid));
    map.insert("void".to_owned(), CborValue::Unsigned(counters.void));
    CborValue::Map(map)
}

/// Appends the `VOID_RFID` row and broadcasts the `rfid_voided` event.
fn record_void(
    ctx: &RfidDispatchContext<'_>,
    printed: &PrintedAttempt<'_>,
    cause: VoidCause,
    void_count: u32,
) -> Result<(), EdgeError> {
    let plan = printed.plan;
    let mut payload = label_context_payload(LabelContext {
        pool_id: ctx.pool_id,
        sequence: plan.sequence(),
        physical_sequence: printed.label.sequence,
        sscc: plan.sscc(),
        intended_epc: plan.epc_hex(),
        printer_id: printed.printer_id.as_deref(),
    });
    payload.insert(
        "attempt".to_owned(),
        CborValue::Unsigned(u64::from(printed.attempt)),
    );
    payload.insert(
        "reason".to_owned(),
        CborValue::Text(cause.reason.as_str().to_owned()),
    );
    if let Some(read_back) = &cause.read_back_epc_hex {
        payload.insert(
            "read_back_epc".to_owned(),
            CborValue::Text(read_back.clone()),
        );
    }
    ctx.store.append_ledger_event(LedgerEventInput {
        event_id: generate_id("evt")?,
        event_type: VOID_RFID_EVENT_TYPE.to_owned(),
        job_id: Some(ctx.job_id.to_owned()),
        actor_id: cause.actor_id,
        payload,
    })?;
    let _ = ctx.events.send(EdgeEvent::RfidVoided {
        job_id: ctx.job_id.to_owned(),
        pool_id: ctx.pool_id.to_owned(),
        sequence: plan.sequence(),
        sscc: plan.sscc().map(str::to_owned),
        attempt: printed.attempt,
        reason: cause.reason,
        intended_epc: plan.epc_hex().to_owned(),
        read_back_epc: cause.read_back_epc_hex,
        void_count,
    });
    Ok(())
}

fn empty_report(pool_id: &str) -> BurstReport {
    BurstReport {
        pool_id: pool_id.to_owned(),
        total_labels: 0,
        printed_by_printer: BTreeMap::new(),
        failovers: Vec::new(),
        wear_alerts: Vec::new(),
        rfid_read_backs: BTreeMap::new(),
        elapsed: Duration::ZERO,
    }
}

/// Folds one single-label burst into the job's aggregate report.
fn merge_report(total: &mut BurstReport, burst: BurstReport) {
    total.total_labels += burst.total_labels;
    for (printer_id, count) in burst.printed_by_printer {
        *total.printed_by_printer.entry(printer_id).or_default() += count;
    }
    total.failovers.extend(burst.failovers);
    total.wear_alerts.extend(burst.wear_alerts);
    total.rfid_read_backs.extend(burst.rfid_read_backs);
    total.elapsed += burst.elapsed;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn burst(printer: &str, labels: usize) -> BurstReport {
        let mut report = empty_report("pool-a");
        report.total_labels = labels;
        report.printed_by_printer.insert(printer.to_owned(), labels);
        report.elapsed = Duration::from_millis(10);
        report
    }

    #[test]
    fn merge_report_sums_labels_per_printer() {
        let mut total = empty_report("pool-a");
        merge_report(&mut total, burst("p1", 1));
        merge_report(&mut total, burst("p1", 1));
        merge_report(&mut total, burst("p2", 1));
        assert_eq!(total.total_labels, 3);
        assert_eq!(total.printed_by_printer.get("p1"), Some(&2));
        assert_eq!(total.printed_by_printer.get("p2"), Some(&1));
        assert_eq!(total.elapsed, Duration::from_millis(30));
    }
}
