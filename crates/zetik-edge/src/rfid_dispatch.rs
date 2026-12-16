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

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use zetik_spool::{
    BurstReport, FailoverRecord, LabelUnit, PayloadFormat, PrinterPoolSpooler, RfidCounters,
    SpoolError,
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
    RfidLabelPlan, RfidPrintJob, RfidReadBackStatus, RfidTagOutcome, RfidTagRecord, RfidVoidReason,
    SerialReservation, require_all_verified, verify_read_backs, verify_tag,
};
use crate::rfid_reconcile::{
    Reconciliation, RfidDecision, RfidOperatorDecision, RfidPendingDecision, RfidReconciler,
};
use crate::rfid_store::UpsertPausedRfidJobInput;
use crate::store::EdgeStore;

/// Actor recorded on edge-generated RFID ledger rows.
const SYSTEM_ACTOR_ID: &str = "system:zetik-edge";

/// Ledger event type sealed when a job moves to another printer.
const FAILOVER_TRIGGERED_EVENT_TYPE: &str = "FAILOVER_TRIGGERED";

/// Failover reason recorded after `max_consecutive_voids` dead chips in a row.
const RFID_FAILOVER_REASON: &str = "rfid_consecutive_voids";

/// Serializable scale metadata preserved across an Edge restart.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PersistedScaleMetadata {
    pub(crate) scale_id: String,
    pub(crate) weight_mg: i64,
    pub(crate) tare_mg: i64,
}

/// Serializable reprint metadata preserved across an Edge restart.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PersistedReprintMetadata {
    #[serde(default)]
    pub(crate) is_label_reprint: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) station_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) original_job_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) operator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) approver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scale: Option<PersistedScaleMetadata>,
}

/// Print-job metadata needed to seal `PRINT_COMPLETED` after an Edge restart.
#[derive(Debug, Clone)]
pub(crate) struct RfidJobMetadata {
    pub(crate) actor_id: String,
    pub(crate) idempotency_key: String,
    pub(crate) template_commit_id: Option<String>,
    pub(crate) vars_sha512_hex: String,
    pub(crate) reprint: PersistedReprintMetadata,
}

/// Persisted RFID job state used to finish reconciliation cleanly after restart.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RfidContinuationState {
    pub(crate) job_actor_id: String,
    pub(crate) idempotency_key: String,
    pub(crate) template_commit_id: String,
    pub(crate) vars_sha512_hex: String,
    pub(crate) items: Vec<serde_json::Value>,
    pub(crate) format: PayloadFormat,
    pub(crate) dpi: u32,
    pub(crate) serials: Vec<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) lease: Option<(String, i64)>,
    #[serde(default)]
    pub(crate) confirmed_tags: Vec<RfidTagRecord>,
    pub(crate) total_physical_labels: usize,
    #[serde(default)]
    pub(crate) printed_by_printer: BTreeMap<String, usize>,
    pub(crate) void_count: u32,
    pub(crate) consecutive_voids: u32,
    pub(crate) next_physical_sequence: u64,
    pub(crate) paused_physical_sequence: u64,
    pub(crate) attempt: u32,
    #[serde(default)]
    pub(crate) reprint: PersistedReprintMetadata,
}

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
    /// Print-job metadata persisted if the job pauses for an operator decision.
    pub(crate) job_meta: &'a RfidJobMetadata,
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

/// Result of an RFID job that completed, paused, or parked on a persisted decision.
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
    /// True when the job parked on a persisted operator reconciliation decision
    /// (e.g. during graceful shutdown or a nested detached read-back loss).
    pub(crate) awaiting_decision: bool,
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
            awaiting_decision: false,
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
        ctx.reconciler.forget(report.printed_by_printer.keys())?;
        let tags = require_all_verified(verify_read_backs(&plans, &report.rfid_read_backs, false))
            .map_err(EdgeError::Conflict)?;
        return Ok(RfidDispatchOutcome {
            tags,
            ..RfidDispatchOutcome::plain(report)
        });
    }

    let reservation = job.allocate_serials(ctx.store, ctx.edge_node_id)?;
    ctx.reconciler.baseline(ctx.spooler).await?;
    let mut outcome = RfidDispatchOutcome {
        tags: Vec::with_capacity(job.label_count()),
        ..RfidDispatchOutcome::plain(empty_report(ctx.pool_id))
    };
    let mut cursor = LoopCursor {
        start_sequence: 0,
        initial_attempt: 0,
        physical_sequence: 0,
        consecutive_voids: 0,
        detached_mode: false,
    };
    dispatch_rfid_loop(ctx, job, &reservation, &mut outcome, &mut cursor).await?;
    Ok(outcome)
}

/// Cursor where [`dispatch_rfid_loop`] starts or resumes printing.
struct LoopCursor {
    start_sequence: usize,
    initial_attempt: u32,
    physical_sequence: u64,
    consecutive_voids: u32,
    detached_mode: bool,
}

/// Completes reconciliation for a pending decision resolved after an Edge restart.
///
/// The caller must already have sealed `RFID_RECONCILIATION_DECIDED`, resynced
/// `~RV`, broadcast `RfidReconciliationResolved`, and marked the decision row
/// resolved in SQLite.
///
/// # Errors
///
/// Returns [`EdgeError`] if label compilation, printer dispatch, or ledger
/// persistence fails.
pub(crate) async fn resume_detached_rfid_decision(
    ctx: &RfidDispatchContext<'_>,
    job: &RfidPrintJob,
    pending: &RfidPendingDecision,
    continuation: RfidContinuationState,
    answer: RfidOperatorDecision,
) -> Result<RfidDispatchOutcome, EdgeError> {
    let mut report = empty_report(ctx.pool_id);
    report.total_labels = continuation.total_physical_labels;
    report.printed_by_printer = continuation.printed_by_printer;
    let mut outcome = RfidDispatchOutcome {
        report,
        tags: continuation.confirmed_tags,
        void_count: continuation.void_count,
        rfid_failovers: Vec::new(),
        pause_reason: None,
        awaiting_decision: false,
    };
    let reservation = SerialReservation::from_parts(continuation.serials, continuation.lease);
    let paused_seq_idx = usize::try_from(pending.sequence)
        .map_err(|_| EdgeError::BadRequest("RFID sequence out of range".to_owned()))?;
    let mut consecutive_voids = continuation.consecutive_voids;

    let cursor = match answer.decision {
        RfidDecision::Confirm => {
            outcome.tags.push(RfidTagRecord {
                sequence: pending.sequence,
                sscc: pending.sscc.clone(),
                epc_hex: pending.intended_epc.clone(),
                tid_hex: None,
                attempts: continuation.attempt,
                read_back: Some(RfidReadBackStatus::Missing),
            });
            LoopCursor {
                start_sequence: paused_seq_idx + 1,
                initial_attempt: 0,
                physical_sequence: continuation.next_physical_sequence,
                consecutive_voids: 0,
                detached_mode: true,
            }
        }
        RfidDecision::Void => {
            outcome.void_count += 1;
            consecutive_voids += 1;
            record_void_fields(
                ctx,
                VoidFields {
                    sequence: pending.sequence,
                    physical_sequence: continuation.paused_physical_sequence,
                    sscc: pending.sscc.as_deref(),
                    intended_epc: &pending.intended_epc,
                    printer_id: pending.printer_id.as_deref(),
                    attempt: continuation.attempt,
                },
                VoidCause {
                    reason: RfidVoidReason::OperatorVoid,
                    actor_id: answer.actor_id,
                    read_back_epc_hex: None,
                },
                outcome.void_count,
            )?;
            let max_consecutive_voids = ctx
                .calibration_of(pending.printer_id.as_deref())
                .max_consecutive_voids;
            if consecutive_voids >= max_consecutive_voids {
                let streak = VoidStreak {
                    sequence: pending.sequence,
                    sscc: pending.sscc.clone(),
                    printer_id: pending.printer_id.clone(),
                    consecutive_voids,
                };
                let Some(record) = fail_over_rfid(ctx, &streak).await? else {
                    pause_on_void_streak(
                        ctx,
                        job,
                        &reservation,
                        &mut outcome,
                        &streak,
                        continuation.next_physical_sequence,
                    )?;
                    return Ok(outcome);
                };
                outcome.rfid_failovers.push(record);
                consecutive_voids = 0;
            }
            LoopCursor {
                start_sequence: paused_seq_idx,
                initial_attempt: continuation.attempt,
                physical_sequence: continuation.next_physical_sequence,
                consecutive_voids,
                detached_mode: true,
            }
        }
    };

    let mut cursor = cursor;
    dispatch_rfid_loop(ctx, job, &reservation, &mut outcome, &mut cursor).await?;
    Ok(outcome)
}

async fn dispatch_rfid_loop(
    ctx: &RfidDispatchContext<'_>,
    job: &RfidPrintJob,
    reservation: &SerialReservation,
    outcome: &mut RfidDispatchOutcome,
    cursor: &mut LoopCursor,
) -> Result<(), EdgeError> {
    let mut first_label = true;

    for (seq_idx, sscc) in reservation
        .serials
        .iter()
        .enumerate()
        .skip(cursor.start_sequence)
    {
        let sequence = u64::try_from(seq_idx)
            .map_err(|_| EdgeError::BadRequest("RFID sequence out of range".to_owned()))?;
        let mut attempt = if first_label {
            first_label = false;
            cursor.initial_attempt
        } else {
            0_u32
        };
        loop {
            attempt += 1;
            // Compiled for the printer that will encode it, a backup after failover.
            let calibration = ctx.next_calibration(true).await;
            let (label, plan) = job.compile_attempt(
                cursor.physical_sequence,
                sequence,
                sscc.clone(),
                &calibration,
            )?;
            let burst = ctx
                .spooler
                .dispatch_burst(std::slice::from_ref(&label))
                .await?;
            let read_back = burst
                .rfid_read_backs
                .get(&cursor.physical_sequence)
                .cloned();
            let printer_id = burst.printed_by_printer.keys().next().cloned();
            merge_report(&mut outcome.report, burst);
            cursor.physical_sequence += 1;

            let printed = PrintedAttempt {
                label: &label,
                plan: &plan,
                attempt,
                printer_id,
            };
            let snapshot = ContinuationSnapshot {
                job,
                reservation,
                outcome,
                consecutive_voids: cursor.consecutive_voids,
                next_physical_sequence: cursor.physical_sequence,
                detached_mode: cursor.detached_mode,
            };
            let cause = match settle_attempt(ctx, &printed, read_back.as_ref(), &snapshot).await? {
                Settled::Confirmed(record) => {
                    outcome.tags.push(record);
                    cursor.consecutive_voids = 0;
                    break;
                }
                Settled::Void(cause) => cause,
                Settled::AwaitingDecision => {
                    outcome.awaiting_decision = true;
                    return Ok(());
                }
            };
            outcome.void_count += 1;
            cursor.consecutive_voids += 1;
            record_void(ctx, &printed, cause, outcome.void_count)?;
            let max_consecutive_voids = printed
                .printer_id
                .as_deref()
                .map_or(calibration.max_consecutive_voids, |id| {
                    ctx.calibration_of(Some(id)).max_consecutive_voids
                });
            if cursor.consecutive_voids < max_consecutive_voids {
                continue;
            }
            let streak = VoidStreak {
                sequence: plan.sequence(),
                sscc: plan.sscc().map(str::to_owned),
                printer_id: printed.printer_id,
                consecutive_voids: cursor.consecutive_voids,
            };
            let Some(record) = fail_over_rfid(ctx, &streak).await? else {
                // Every tag of the current serial is voided, so it and the
                // serials after it are on no valid tag.
                pause_on_void_streak(
                    ctx,
                    job,
                    reservation,
                    outcome,
                    &streak,
                    cursor.physical_sequence,
                )?;
                return Ok(());
            };
            outcome.rfid_failovers.push(record);
            cursor.consecutive_voids = 0;
        }
    }
    Ok(())
}

/// Prepared serial reservation and sequence boundary for resuming a paused RFID job.
pub(crate) struct ResumedRfidPlan {
    pub(crate) reservation: SerialReservation,
    pub(crate) resumed_from_sequence: u64,
    pub(crate) resumed_from_sscc: Option<String>,
    pub(crate) remaining_labels: u64,
}

/// Re-establishes the SSCC reservation for a paused RFID job without gaps or duplicates.
///
/// When the pause released the unused tail back to its SSCC lease, allocates
/// fresh serials for the remaining labels from the lease cursor. Otherwise
/// reuses the still-reserved tail stored in the continuation snapshot.
///
/// # Errors
///
/// Returns [`EdgeError`] if SSCC allocation fails or sequence indices overflow.
pub(crate) fn prepare_resumed_rfid_plan(
    store: &EdgeStore,
    edge_node_id: &str,
    job: &RfidPrintJob,
    continuation: &RfidContinuationState,
    serials_released: bool,
) -> Result<ResumedRfidPlan, EdgeError> {
    let start_sequence = continuation.confirmed_tags.len();
    let total_labels = job.label_count();
    let remaining = total_labels.saturating_sub(start_sequence);
    let reservation = if serials_released {
        let confirmed_prefix: Vec<Option<String>> = continuation
            .confirmed_tags
            .iter()
            .map(|tag| tag.sscc.clone())
            .collect();
        job.allocate_serials_from(store, edge_node_id, &confirmed_prefix)?
    } else {
        SerialReservation::from_resumed_parts(continuation.serials.clone(), None, start_sequence)
    };
    let resumed_from_sequence = u64::try_from(start_sequence)
        .map_err(|_| EdgeError::BadRequest("RFID sequence out of range".to_owned()))?;
    let remaining_labels = u64::try_from(remaining)
        .map_err(|_| EdgeError::BadRequest("RFID remaining count out of range".to_owned()))?;
    let resumed_from_sscc = reservation.serials.get(start_sequence).cloned().flatten();
    Ok(ResumedRfidPlan {
        reservation,
        resumed_from_sequence,
        resumed_from_sscc,
        remaining_labels,
    })
}

/// Error returned by [`dispatch_resumed_rfid_job`], preserving any labels confirmed mid-loop.
pub(crate) struct ResumedRfidDispatchError {
    pub(crate) error: EdgeError,
    pub(crate) confirmed_count: usize,
    pub(crate) progress_persisted: bool,
}

/// Continues RFID dispatch for a paused job from its next unconfirmed sequence.
///
/// The caller must already have appended `PRINT_RESUMED` to `print_ledger` and
/// verified that an RFID-capable printer is online in the pool. If a failure
/// occurs after confirming additional labels mid-loop, unused serials from the
/// updated cursor are released and the updated paused continuation is persisted
/// so rollback never reverts past already-confirmed labels.
///
/// # Errors
///
/// Returns [`ResumedRfidDispatchError`] if `~RV` baselining, label compilation,
/// printer dispatch, or ledger persistence fails.
pub(crate) async fn dispatch_resumed_rfid_job(
    ctx: &RfidDispatchContext<'_>,
    job: &RfidPrintJob,
    continuation: RfidContinuationState,
    reservation: &SerialReservation,
) -> Result<RfidDispatchOutcome, ResumedRfidDispatchError> {
    let start_sequence = continuation.confirmed_tags.len();
    if let Err(error) = ctx.reconciler.baseline(ctx.spooler).await {
        return Err(ResumedRfidDispatchError {
            error,
            confirmed_count: start_sequence,
            progress_persisted: false,
        });
    }
    let mut report = empty_report(ctx.pool_id);
    report.total_labels = continuation.total_physical_labels;
    report.printed_by_printer = continuation.printed_by_printer;
    let mut outcome = RfidDispatchOutcome {
        report,
        tags: continuation.confirmed_tags,
        void_count: continuation.void_count,
        rfid_failovers: Vec::new(),
        pause_reason: None,
        awaiting_decision: false,
    };
    let mut cursor = LoopCursor {
        start_sequence,
        initial_attempt: 0,
        physical_sequence: continuation.next_physical_sequence,
        consecutive_voids: 0,
        detached_mode: false,
    };
    if let Err(error) = dispatch_rfid_loop(ctx, job, reservation, &mut outcome, &mut cursor).await {
        let confirmed_count = outcome.tags.len();
        if confirmed_count > start_sequence {
            let serials_released = reservation
                .release_unused(ctx.store, confirmed_count)
                .unwrap_or(false);
            let reason = error.to_string();
            let streak = VoidStreak {
                sequence: u64::try_from(confirmed_count).unwrap_or(u64::MAX),
                sscc: reservation.serials.get(confirmed_count).cloned().flatten(),
                printer_id: None,
                consecutive_voids: cursor.consecutive_voids,
            };
            let progress_persisted = persist_paused_rfid_job(
                ctx,
                &PausedJobSnapshot {
                    job,
                    reservation,
                    outcome: &outcome,
                    streak: &streak,
                    next_physical_sequence: cursor.physical_sequence,
                    serials_released,
                    pause_reason: &reason,
                },
            )
            .is_ok();
            return Err(ResumedRfidDispatchError {
                error,
                confirmed_count,
                progress_persisted,
            });
        }
        return Err(ResumedRfidDispatchError {
            error,
            confirmed_count: start_sequence,
            progress_persisted: false,
        });
    }
    Ok(outcome)
}

/// Releases unused serials and persists the paused RFID job continuation state.
fn pause_on_void_streak(
    ctx: &RfidDispatchContext<'_>,
    job: &RfidPrintJob,
    reservation: &SerialReservation,
    outcome: &mut RfidDispatchOutcome,
    streak: &VoidStreak,
    next_physical_sequence: u64,
) -> Result<(), EdgeError> {
    let serial = streak
        .sscc
        .as_deref()
        .map_or_else(String::new, |sscc| format!(" on SSCC {sscc}"));
    let reason = format!(
        "RFID label {} voided {} times in a row{serial}; \
         no RFID-capable backup printer is online",
        streak.sequence, streak.consecutive_voids
    );
    let serials_released = reservation.release_unused(ctx.store, outcome.tags.len())?;
    persist_paused_rfid_job(
        ctx,
        &PausedJobSnapshot {
            job,
            reservation,
            outcome,
            streak,
            next_physical_sequence,
            serials_released,
            pause_reason: &reason,
        },
    )?;
    outcome.pause_reason = Some(reason);
    Ok(())
}

/// Borrowed state needed to persist a paused RFID job in SQLite.
struct PausedJobSnapshot<'a> {
    job: &'a RfidPrintJob,
    reservation: &'a SerialReservation,
    outcome: &'a RfidDispatchOutcome,
    streak: &'a VoidStreak,
    next_physical_sequence: u64,
    serials_released: bool,
    pause_reason: &'a str,
}

fn persist_paused_rfid_job(
    ctx: &RfidDispatchContext<'_>,
    snap: &PausedJobSnapshot<'_>,
) -> Result<(), EdgeError> {
    let Some(template_commit_id) = ctx.job_meta.template_commit_id.clone() else {
        return Ok(());
    };
    let state = RfidContinuationState {
        job_actor_id: ctx.job_meta.actor_id.clone(),
        idempotency_key: ctx.job_meta.idempotency_key.clone(),
        template_commit_id,
        vars_sha512_hex: ctx.job_meta.vars_sha512_hex.clone(),
        items: snap.job.items().to_vec(),
        format: snap.job.format(),
        dpi: snap.job.dpi(),
        serials: snap.reservation.serials.clone(),
        lease: snap.reservation.lease(),
        confirmed_tags: snap.outcome.tags.clone(),
        total_physical_labels: snap.outcome.report.total_labels,
        printed_by_printer: snap.outcome.report.printed_by_printer.clone(),
        void_count: snap.outcome.void_count,
        consecutive_voids: snap.streak.consecutive_voids,
        next_physical_sequence: snap.next_physical_sequence,
        paused_physical_sequence: snap.next_physical_sequence.saturating_sub(1),
        attempt: 0,
        reprint: ctx.job_meta.reprint.clone(),
    };
    let continuation_json = serde_json::to_string(&state).map_err(|err| {
        EdgeError::Internal(format!(
            "failed to serialize paused RFID continuation: {err}"
        ))
    })?;
    let total_labels = u64::try_from(snap.job.label_count())
        .map_err(|_| EdgeError::BadRequest("RFID job label count out of range".to_owned()))?;
    let confirmed_count = u64::try_from(snap.outcome.tags.len())
        .map_err(|_| EdgeError::BadRequest("RFID confirmed count out of range".to_owned()))?;
    ctx.store
        .upsert_paused_rfid_job(&UpsertPausedRfidJobInput {
            job_id: ctx.job_id.to_owned(),
            pool_id: ctx.pool_id.to_owned(),
            printer_id: snap.streak.printer_id.clone(),
            paused_sequence: snap.streak.sequence,
            total_labels,
            confirmed_count,
            void_count: snap.outcome.void_count,
            consecutive_voids: snap.streak.consecutive_voids,
            next_sscc: snap.streak.sscc.clone(),
            pause_reason: snap.pause_reason.to_owned(),
            serials_released: snap.serials_released,
            continuation_json,
        })?;
    Ok(())
}

/// A run of dead chips that reached the printer's `max_consecutive_voids`.
struct VoidStreak {
    sequence: u64,
    sscc: Option<String>,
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
    streak: &VoidStreak,
) -> Result<Option<FailoverRecord>, EdgeError> {
    let sequence = streak.sequence;
    let sscc = streak.sscc.clone();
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
                printer_id: streak.printer_id.clone(),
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

/// Borrowed job state used to build a continuation snapshot if the job pauses.
struct ContinuationSnapshot<'a> {
    job: &'a RfidPrintJob,
    reservation: &'a SerialReservation,
    outcome: &'a RfidDispatchOutcome,
    consecutive_voids: u32,
    next_physical_sequence: u64,
    detached_mode: bool,
}

/// Final state of one physical label.
enum Settled {
    /// The serial is spent on this tag.
    Confirmed(RfidTagRecord),
    /// The label is voided and the serial goes on the next one.
    Void(VoidCause),
    /// The job parked on a persisted operator reconciliation decision.
    AwaitingDecision,
}

/// Decides whether a printed label confirms its serial or is voided.
///
/// A lost read-back is reconciled from `~RV`, then from the operator.
async fn settle_attempt(
    ctx: &RfidDispatchContext<'_>,
    printed: &PrintedAttempt<'_>,
    read_back: Option<&zetik_spool::RfidReadBack>,
    snapshot: &ContinuationSnapshot<'_>,
) -> Result<Settled, EdgeError> {
    let printer_id = printed.printer_id.as_deref();
    match verify_tag(printed.plan, read_back, printed.attempt) {
        RfidTagOutcome::Verified(record) => {
            if let Some(printer_id) = printer_id {
                ctx.reconciler.record_verified(printer_id)?;
            }
            Ok(Settled::Confirmed(record))
        }
        RfidTagOutcome::Unverified {
            read_back_epc_hex: Some(epc),
            ..
        } => {
            if let Some(printer_id) = printer_id {
                ctx.reconciler.record_voided(printer_id)?;
            }
            Ok(Settled::Void(VoidCause::system(Some(epc))))
        }
        RfidTagOutcome::Unverified {
            read_back_epc_hex: None,
            ..
        } => match ctx
            .reconciler
            .reconcile_missing(ctx.spooler, printer_id)
            .await?
        {
            Reconciliation::Confirmed => Ok(Settled::Confirmed(
                printed.plan.record_missing(printed.attempt),
            )),
            Reconciliation::Voided => Ok(Settled::Void(VoidCause::system(None))),
            Reconciliation::Unexplained { expected, observed } => {
                let Some(answer) =
                    await_operator(ctx, printed, expected, observed, snapshot).await?
                else {
                    return Ok(Settled::AwaitingDecision);
                };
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

fn serialize_continuation(
    ctx: &RfidDispatchContext<'_>,
    printed: &PrintedAttempt<'_>,
    snapshot: &ContinuationSnapshot<'_>,
) -> Result<Option<String>, EdgeError> {
    let Some(template_commit_id) = ctx.job_meta.template_commit_id.clone() else {
        return Ok(None);
    };
    let state = RfidContinuationState {
        job_actor_id: ctx.job_meta.actor_id.clone(),
        idempotency_key: ctx.job_meta.idempotency_key.clone(),
        template_commit_id,
        vars_sha512_hex: ctx.job_meta.vars_sha512_hex.clone(),
        items: snapshot.job.items().to_vec(),
        format: snapshot.job.format(),
        dpi: snapshot.job.dpi(),
        serials: snapshot.reservation.serials.clone(),
        lease: snapshot.reservation.lease(),
        confirmed_tags: snapshot.outcome.tags.clone(),
        total_physical_labels: snapshot.outcome.report.total_labels,
        printed_by_printer: snapshot.outcome.report.printed_by_printer.clone(),
        void_count: snapshot.outcome.void_count,
        consecutive_voids: snapshot.consecutive_voids,
        next_physical_sequence: snapshot.next_physical_sequence,
        paused_physical_sequence: printed.label.sequence,
        attempt: printed.attempt,
        reprint: ctx.job_meta.reprint.clone(),
    };
    serde_json::to_string(&state)
        .map(Some)
        .map_err(|err| EdgeError::Internal(format!("failed to serialize RFID continuation: {err}")))
}

/// Pauses the job on an unexplained lost read-back until the operator answers.
///
/// Persists the pending decision and job continuation state to SQLite before
/// awaiting the operator. Returns `Ok(None)` if the live waiter is detached
/// during graceful shutdown or if running in detached continuation mode.
async fn await_operator(
    ctx: &RfidDispatchContext<'_>,
    printed: &PrintedAttempt<'_>,
    expected: Option<RfidCounters>,
    observed: Option<RfidCounters>,
    snapshot: &ContinuationSnapshot<'_>,
) -> Result<Option<RfidOperatorDecision>, EdgeError> {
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
    let continuation_json = serialize_continuation(ctx, printed, snapshot)?;
    append_required_row(ctx, printed.label, &pending)?;
    if snapshot.detached_mode {
        ctx.reconciler
            .open_detached(pending.clone(), continuation_json)?;
        let _ = ctx
            .events
            .send(EdgeEvent::RfidReconciliationRequired(pending));
        return Ok(None);
    }

    let (receiver, _guard) = ctx.reconciler.open(pending.clone(), continuation_json)?;
    let _ = ctx
        .events
        .send(EdgeEvent::RfidReconciliationRequired(pending.clone()));
    let Ok(answer) = receiver.await else {
        return Ok(None);
    };

    append_decided_row(ctx.store, &pending, &answer)?;

    if let Some(printer_id) = &pending.printer_id {
        let fresh = ctx.spooler.read_rfid_counters(printer_id).await.ok();
        ctx.reconciler.resync(printer_id, fresh)?;
    }
    let _ = ctx.events.send(EdgeEvent::RfidReconciliationResolved {
        decision_id: pending.decision_id,
        job_id: pending.job_id,
        pool_id: pending.pool_id,
        decision: answer.decision,
        actor_id: answer.actor_id.clone(),
    });
    Ok(Some(answer))
}

/// Appends the `RFID_RECONCILIATION_DECIDED` ledger row for an operator answer.
pub(crate) fn append_decided_row(
    store: &EdgeStore,
    pending: &RfidPendingDecision,
    answer: &RfidOperatorDecision,
) -> Result<(), EdgeError> {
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
    store
        .append_ledger_event(LedgerEventInput {
            event_id: generate_id("evt")?,
            event_type: RFID_RECONCILIATION_DECIDED_EVENT_TYPE.to_owned(),
            job_id: Some(pending.job_id.clone()),
            actor_id: answer.actor_id.clone(),
            payload,
        })
        .map(drop)
}

/// Appends an operator `VOID_RFID` row when a pending decision has no job continuation.
pub(crate) fn record_operator_void_without_continuation(
    store: &EdgeStore,
    events: &broadcast::Sender<EdgeEvent>,
    pending: &RfidPendingDecision,
    actor_id: &str,
) -> Result<(), EdgeError> {
    let mut payload = label_context_payload(LabelContext {
        pool_id: &pending.pool_id,
        sequence: pending.sequence,
        physical_sequence: pending.sequence,
        sscc: pending.sscc.as_deref(),
        intended_epc: &pending.intended_epc,
        printer_id: pending.printer_id.as_deref(),
    });
    payload.insert("attempt".to_owned(), CborValue::Unsigned(1));
    payload.insert(
        "reason".to_owned(),
        CborValue::Text(RfidVoidReason::OperatorVoid.as_str().to_owned()),
    );
    store.append_ledger_event(LedgerEventInput {
        event_id: generate_id("evt")?,
        event_type: VOID_RFID_EVENT_TYPE.to_owned(),
        job_id: Some(pending.job_id.clone()),
        actor_id: actor_id.to_owned(),
        payload,
    })?;
    let _ = events.send(EdgeEvent::RfidVoided {
        job_id: pending.job_id.clone(),
        pool_id: pending.pool_id.clone(),
        sequence: pending.sequence,
        sscc: pending.sscc.clone(),
        attempt: 1,
        reason: RfidVoidReason::OperatorVoid,
        intended_epc: pending.intended_epc.clone(),
        read_back_epc: None,
        void_count: 1,
    });
    Ok(())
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

#[derive(Clone, Copy)]
struct VoidFields<'a> {
    sequence: u64,
    physical_sequence: u64,
    sscc: Option<&'a str>,
    intended_epc: &'a str,
    printer_id: Option<&'a str>,
    attempt: u32,
}

/// Appends the `VOID_RFID` row and broadcasts the `rfid_voided` event.
fn record_void(
    ctx: &RfidDispatchContext<'_>,
    printed: &PrintedAttempt<'_>,
    cause: VoidCause,
    void_count: u32,
) -> Result<(), EdgeError> {
    let plan = printed.plan;
    record_void_fields(
        ctx,
        VoidFields {
            sequence: plan.sequence(),
            physical_sequence: printed.label.sequence,
            sscc: plan.sscc(),
            intended_epc: plan.epc_hex(),
            printer_id: printed.printer_id.as_deref(),
            attempt: printed.attempt,
        },
        cause,
        void_count,
    )
}

fn record_void_fields(
    ctx: &RfidDispatchContext<'_>,
    fields: VoidFields<'_>,
    cause: VoidCause,
    void_count: u32,
) -> Result<(), EdgeError> {
    let mut payload = label_context_payload(LabelContext {
        pool_id: ctx.pool_id,
        sequence: fields.sequence,
        physical_sequence: fields.physical_sequence,
        sscc: fields.sscc,
        intended_epc: fields.intended_epc,
        printer_id: fields.printer_id,
    });
    payload.insert(
        "attempt".to_owned(),
        CborValue::Unsigned(u64::from(fields.attempt)),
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
        sequence: fields.sequence,
        sscc: fields.sscc.map(str::to_owned),
        attempt: fields.attempt,
        reason: cause.reason,
        intended_epc: fields.intended_epc.to_owned(),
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
