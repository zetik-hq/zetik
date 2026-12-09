//! Per-label RFID dispatch with dead-chip voiding and same-serial re-issue.
//!
//! With `verify_after_write`, each label goes to the printer on its own so the
//! edge can check its read-back before it spends the next serial. A tag that
//! fails verification is voided: the edge appends one `VOID_RFID` ledger row,
//! broadcasts an `rfid_voided` event, and re-issues the same SSCC on the next
//! physical label. The serial cursor only advances on a verified tag, so a job
//! keeps a contiguous SSCC range with no gap and no duplicate.
//!
//! After `max_consecutive_voids` dead chips in a row, the printer is faulted
//! and the job fails over to an RFID-capable backup that resumes at the
//! serial cursor. With no such backup online, the job pauses instead: no
//! label of an RFID job ever goes to a printer without an encoder.

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;
use std::time::Duration;

use tokio::sync::broadcast;
use zetik_spool::{BurstReport, FailoverRecord, LabelUnit, PrinterPoolSpooler, SpoolError};

use crate::auth::generate_id;
use crate::cbor::CborValue;
use crate::error::EdgeError;
use crate::events::EdgeEvent;
use crate::ledger::{LedgerEventInput, VOID_RFID_EVENT_TYPE};
use crate::rfid::{
    RfidLabelPlan, RfidPrintJob, RfidTagOutcome, RfidTagRecord, require_all_verified,
    verify_read_backs, verify_tag, void_reason,
};
use crate::store::EdgeStore;

/// Actor recorded on `VOID_RFID` and RFID `FAILOVER_TRIGGERED` ledger rows.
const VOID_ACTOR_ID: &str = "system:zetik-edge";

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
}

/// Result of an RFID job that completed or paused.
#[derive(Debug)]
pub(crate) struct RfidDispatchOutcome {
    /// Aggregate of every physical label fed, voided ones included.
    pub(crate) report: BurstReport,
    /// Verified tags in logical label order.
    pub(crate) tags: Vec<RfidTagRecord>,
    /// Labels voided by failed read-after-write.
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

/// Prints an RFID job and returns its verified tags and VOID counter.
///
/// Without `verify_after_write`, the labels go out as one burst and every tag
/// is recorded unverified-by-design. With it, labels go out one at a time.
///
/// A run of `max_consecutive_voids` dead chips fails the job over to an
/// RFID-capable backup, or ends it early with `pause_reason` set.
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
        let (labels, plans) = job.encode(ctx.store, ctx.edge_node_id)?;
        let report = ctx.spooler.dispatch_burst(&labels).await?;
        let tags = require_all_verified(verify_read_backs(&plans, &report.rfid_read_backs, false))
            .map_err(EdgeError::Conflict)?;
        return Ok(RfidDispatchOutcome {
            tags,
            ..RfidDispatchOutcome::plain(report)
        });
    }

    let serials = job.allocate_serials(ctx.store, ctx.edge_node_id)?;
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
            let (label, plan) = job.compile_attempt(physical_sequence, sequence, sscc.clone())?;
            let burst = ctx
                .spooler
                .dispatch_burst(std::slice::from_ref(&label))
                .await?;
            let read_back = burst.rfid_read_backs.get(&physical_sequence).cloned();
            let printer_id = burst.printed_by_printer.keys().next().cloned();
            merge_report(&mut outcome.report, burst);
            physical_sequence += 1;

            match verify_tag(&plan, read_back.as_ref(), attempt) {
                RfidTagOutcome::Verified(record) => {
                    outcome.tags.push(record);
                    consecutive_voids = 0;
                    break;
                }
                RfidTagOutcome::Unverified {
                    intended_epc_hex,
                    read_back_epc_hex,
                    ..
                } => {
                    outcome.void_count += 1;
                    consecutive_voids += 1;
                    let void = VoidedAttempt {
                        plan: &plan,
                        attempt,
                        intended_epc_hex,
                        read_back_epc_hex,
                        printer_id: printer_id.clone(),
                        void_count: outcome.void_count,
                    };
                    record_void(ctx, &label, void)?;
                    if consecutive_voids < job.max_consecutive_voids() {
                        continue;
                    }
                    let streak = VoidStreak {
                        plan: &plan,
                        printer_id,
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
                        return Ok(outcome);
                    };
                    outcome.rfid_failovers.push(record);
                    consecutive_voids = 0;
                }
            }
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
        actor_id: VOID_ACTOR_ID.to_owned(),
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

/// One dead attempt to seal in the ledger and broadcast.
struct VoidedAttempt<'a> {
    plan: &'a RfidLabelPlan,
    attempt: u32,
    intended_epc_hex: String,
    read_back_epc_hex: Option<String>,
    printer_id: Option<String>,
    void_count: u32,
}

/// Appends the `VOID_RFID` row and broadcasts the `rfid_voided` event.
fn record_void(
    ctx: &RfidDispatchContext<'_>,
    label: &LabelUnit,
    void: VoidedAttempt<'_>,
) -> Result<(), EdgeError> {
    let reason = void_reason(void.read_back_epc_hex.as_deref());
    let mut payload = BTreeMap::new();
    payload.insert(
        "pool_id".to_owned(),
        CborValue::Text(ctx.pool_id.to_owned()),
    );
    payload.insert(
        "sequence".to_owned(),
        CborValue::Unsigned(void.plan.sequence()),
    );
    payload.insert(
        "physical_sequence".to_owned(),
        CborValue::Unsigned(label.sequence),
    );
    if let Some(sscc) = void.plan.sscc() {
        payload.insert("sscc".to_owned(), CborValue::Text(sscc.to_owned()));
    }
    payload.insert(
        "attempt".to_owned(),
        CborValue::Unsigned(u64::from(void.attempt)),
    );
    payload.insert(
        "intended_epc".to_owned(),
        CborValue::Text(void.intended_epc_hex.clone()),
    );
    payload.insert("reason".to_owned(), CborValue::Text(reason.to_owned()));
    if let Some(read_back) = &void.read_back_epc_hex {
        payload.insert(
            "read_back_epc".to_owned(),
            CborValue::Text(read_back.clone()),
        );
    }
    if let Some(printer_id) = &void.printer_id {
        payload.insert("printer_id".to_owned(), CborValue::Text(printer_id.clone()));
    }
    ctx.store.append_ledger_event(LedgerEventInput {
        event_id: generate_id("evt")?,
        event_type: VOID_RFID_EVENT_TYPE.to_owned(),
        job_id: Some(ctx.job_id.to_owned()),
        actor_id: VOID_ACTOR_ID.to_owned(),
        payload,
    })?;
    let _ = ctx.events.send(EdgeEvent::RfidVoided {
        job_id: ctx.job_id.to_owned(),
        pool_id: ctx.pool_id.to_owned(),
        sequence: void.plan.sequence(),
        sscc: void.plan.sscc().map(str::to_owned),
        attempt: void.attempt,
        reason: reason.to_owned(),
        intended_epc: void.intended_epc_hex,
        read_back_epc: void.read_back_epc_hex,
        void_count: void.void_count,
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
