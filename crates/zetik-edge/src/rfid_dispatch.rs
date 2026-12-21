//! Pipelined RFID dispatch with dead-chip voiding and same-serial re-issue.
//!
//! On ZPL2, the dispatcher keeps up to `pool.max_in_flight` labels with distinct
//! expected EPCs in flight over TCP 9100 and matches incoming `^HV` read-backs
//! asynchronously. A tag that fails verification is voided: the edge appends
//! one `VOID_RFID` ledger row, broadcasts an `rfid_voided` event, and re-issues
//! the same SSCC on the next physical label. Confirmed tags stay sorted in
//! logical sequence order with a contiguous SSCC range, no gap, and no
//! duplicate. A job that pauses returns only the unconfirmed suffix beyond its
//! highest confirmed sequence to its lease.
//!
//! After `max_consecutive_voids` dead chips in a row, the printer is faulted
//! and the job fails over to an RFID-capable backup that resumes at the first
//! unconfirmed serial. With no such backup online, the job pauses instead: no
//! label of an RFID job ever goes to a printer without an encoder.
//!
//! Missing read-backs are reconciled from the printer's `~RV` counters once the
//! window has drained (see [`crate::rfid_reconcile`]). When the counters
//! cannot explain the delta, the job pauses until an operator confirms or voids
//! each unresolved label.

// Rust guideline compliant 2026-12-09

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use zetik_spool::{
    BurstReport, FailoverRecord, LabelUnit, PayloadFormat, PrinterPoolSpooler, RfidCounters,
    RfidDrainReport, RfidHeadOutcome, RfidReadBack, SpoolError, WearAlert,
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

/// Unconfirmed in-flight attempt persisted across an operator reconciliation pause.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UnresolvedRfidAttempt {
    pub(crate) sequence: u64,
    pub(crate) physical_sequence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) sscc: Option<String>,
    pub(crate) intended_epc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) printer_id: Option<String>,
    pub(crate) attempt: u32,
    /// True when at least one verified tag sat before this label after the previous unresolved slot.
    #[serde(default)]
    pub(crate) reset_streak_before: bool,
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
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) attempts_by_sequence: BTreeMap<u64, u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) unresolved_in_flight: Vec<UnresolvedRfidAttempt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) tripped_streak: Option<VoidStreak>,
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
/// On ZPL2, up to `pool.max_in_flight` labels with distinct EPCs stay in
/// flight while `^HV` read-backs are matched asynchronously. The other thermal
/// languages cannot report a tag, so their labels go out as one burst and rely
/// on the printer's own retry and VOID.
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
    let mut state = LoopState::new(
        reservation.serials.len(),
        &outcome.tags,
        BTreeMap::new(),
        0,
        0,
        false,
    );
    dispatch_rfid_loop(ctx, job, &reservation, &mut outcome, &mut state).await?;
    Ok(outcome)
}

/// Mutable scheduling and counter state across pipelined RFID windows.
struct LoopState {
    pending: VecDeque<usize>,
    attempts_by_sequence: BTreeMap<u64, u32>,
    physical_sequence: u64,
    consecutive_voids: u32,
    detached_mode: bool,
}

impl LoopState {
    fn new(
        total_labels: usize,
        confirmed_tags: &[RfidTagRecord],
        attempts_by_sequence: BTreeMap<u64, u32>,
        physical_sequence: u64,
        consecutive_voids: u32,
        detached_mode: bool,
    ) -> Self {
        let confirmed = confirmed_sequence_set(confirmed_tags);
        let pending = (0..total_labels)
            .filter(|idx| {
                let seq = u64::try_from(*idx).unwrap_or(u64::MAX);
                !confirmed.contains(&seq)
            })
            .collect();
        Self {
            pending,
            attempts_by_sequence,
            physical_sequence,
            consecutive_voids,
            detached_mode,
        }
    }
}

/// One physical label sent in the current pipelined window.
struct SentAttempt {
    label: LabelUnit,
    plan: RfidLabelPlan,
    attempt: u32,
}

/// Pending hardware failover context carried from a faulted session to the next open session.
struct HardwareFailover {
    from_printer_id: String,
    reason: String,
    at_sequence: u64,
    started_at: Instant,
}

enum WindowResolution {
    Continue,
    Stop,
}

enum DrainedOutcome {
    Confirmed,
    Void(VoidCause),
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
    let mut attempts_by_sequence = continuation.attempts_by_sequence;
    let mut consecutive_voids = continuation.consecutive_voids;
    let mut tripped_streak = continuation.tripped_streak;
    let mut unresolved_in_flight: VecDeque<UnresolvedRfidAttempt> =
        continuation.unresolved_in_flight.into();

    apply_detached_decision(
        ctx,
        pending,
        continuation.paused_physical_sequence,
        continuation.attempt,
        answer,
        &mut outcome,
        &mut attempts_by_sequence,
        &mut consecutive_voids,
        &mut tripped_streak,
    )?;
    sort_tags(&mut outcome.tags);

    if let Some(next) = unresolved_in_flight.pop_front() {
        if next.reset_streak_before {
            consecutive_voids = 0;
        }
        let remaining: Vec<UnresolvedRfidAttempt> = unresolved_in_flight.into_iter().collect();
        let snapshot = ContinuationSnapshot {
            job,
            reservation: &reservation,
            outcome: &outcome,
            consecutive_voids,
            next_physical_sequence: continuation.next_physical_sequence,
            detached_mode: true,
            attempts_by_sequence: &attempts_by_sequence,
            unresolved_in_flight: &remaining,
            tripped_streak: tripped_streak.as_ref(),
        };
        open_next_detached_decision(ctx, &next, pending, &snapshot)?;
        outcome.awaiting_decision = true;
        return Ok(outcome);
    }

    if let Some(streak) = tripped_streak {
        let Some(record) = fail_over_rfid(ctx, &streak).await? else {
            pause_on_void_streak(
                ctx,
                job,
                &reservation,
                &mut outcome,
                &streak,
                continuation.next_physical_sequence,
                &attempts_by_sequence,
            )?;
            return Ok(outcome);
        };
        outcome.rfid_failovers.push(record);
        consecutive_voids = 0;
    }

    let mut state = LoopState::new(
        reservation.serials.len(),
        &outcome.tags,
        attempts_by_sequence,
        continuation.next_physical_sequence,
        consecutive_voids,
        true,
    );
    dispatch_rfid_loop(ctx, job, &reservation, &mut outcome, &mut state).await?;
    Ok(outcome)
}

#[expect(
    clippy::too_many_arguments,
    reason = "applies one resolved operator decision onto detached continuation state"
)]
fn apply_detached_decision(
    ctx: &RfidDispatchContext<'_>,
    pending: &RfidPendingDecision,
    paused_physical_sequence: u64,
    attempt: u32,
    answer: RfidOperatorDecision,
    outcome: &mut RfidDispatchOutcome,
    attempts_by_sequence: &mut BTreeMap<u64, u32>,
    consecutive_voids: &mut u32,
    tripped_streak: &mut Option<VoidStreak>,
) -> Result<(), EdgeError> {
    match answer.decision {
        RfidDecision::Confirm => {
            outcome.tags.push(RfidTagRecord {
                sequence: pending.sequence,
                sscc: pending.sscc.clone(),
                epc_hex: pending.intended_epc.clone(),
                tid_hex: None,
                attempts: attempt,
                read_back: Some(RfidReadBackStatus::Missing),
            });
            attempts_by_sequence.remove(&pending.sequence);
            *consecutive_voids = 0;
        }
        RfidDecision::Void => {
            outcome.void_count += 1;
            *consecutive_voids += 1;
            attempts_by_sequence.insert(pending.sequence, attempt);
            record_void_fields(
                ctx,
                VoidFields {
                    sequence: pending.sequence,
                    physical_sequence: paused_physical_sequence,
                    sscc: pending.sscc.as_deref(),
                    intended_epc: &pending.intended_epc,
                    printer_id: pending.printer_id.as_deref(),
                    attempt,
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
            if *consecutive_voids >= max_consecutive_voids && tripped_streak.is_none() {
                *tripped_streak = Some(VoidStreak {
                    sequence: pending.sequence,
                    sscc: pending.sscc.clone(),
                    printer_id: pending.printer_id.clone(),
                    consecutive_voids: *consecutive_voids,
                });
            }
        }
    }
    Ok(())
}

fn open_next_detached_decision(
    ctx: &RfidDispatchContext<'_>,
    next: &UnresolvedRfidAttempt,
    previous: &RfidPendingDecision,
    snapshot: &ContinuationSnapshot<'_>,
) -> Result<(), EdgeError> {
    // Keep the original drained-window `expected`/`observed` snapshot so every
    // operator decision in this ambiguous batch shows the same counter delta.
    let next_pending = RfidPendingDecision {
        decision_id: generate_id("rfd")?,
        job_id: ctx.job_id.to_owned(),
        pool_id: ctx.pool_id.to_owned(),
        printer_id: next.printer_id.clone(),
        sequence: next.sequence,
        sscc: next.sscc.clone(),
        intended_epc: next.intended_epc.clone(),
        expected: previous.expected,
        observed: previous.observed,
    };
    let continuation_json =
        serialize_continuation(ctx, next.physical_sequence, next.attempt, snapshot)?;
    append_required_row_fields(ctx, next.physical_sequence, &next_pending)?;
    ctx.reconciler
        .open_detached(next_pending.clone(), continuation_json)?;
    let _ = ctx
        .events
        .send(EdgeEvent::RfidReconciliationRequired(next_pending));
    Ok(())
}

async fn dispatch_rfid_loop(
    ctx: &RfidDispatchContext<'_>,
    job: &RfidPrintJob,
    reservation: &SerialReservation,
    outcome: &mut RfidDispatchOutcome,
    state: &mut LoopState,
) -> Result<(), EdgeError> {
    let window_size = ctx.spooler.window_size().max(1);
    let mut pending_hw_failover: Option<HardwareFailover> = None;

    while !state.pending.is_empty() {
        let (mut session, open_failovers) = ctx.spooler.open_rfid_session().await?;
        let printer_id = session.printer_id().to_owned();
        if let Some(hw) = pending_hw_failover.take() {
            let latency_ms = u64::try_from(hw.started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
            outcome.report.failovers.push(FailoverRecord {
                from_printer_id: hw.from_printer_id,
                to_printer_id: printer_id.clone(),
                reason: hw.reason,
                at_sequence: hw.at_sequence,
                failover_latency_ms: latency_ms,
            });
        }
        outcome.report.failovers.extend(open_failovers);
        let calibration = ctx.calibration_of(Some(&printer_id));

        let in_flight = fill_and_slide_window(
            ctx,
            job,
            reservation,
            outcome,
            state,
            &mut session,
            &printer_id,
            &calibration,
            window_size,
            &mut pending_hw_failover,
        )
        .await?;
        if pending_hw_failover.is_some() && in_flight.is_empty() {
            continue;
        }

        let drained = session.drain().await?;
        let (printed_attempts, first_unprinted_phys) =
            partition_drained_attempts(in_flight, &drained, state)?;
        let faulted_reason = drained.faulted_reason.clone();
        record_drained_report(&mut outcome.report, drained);

        if let Some(reason) = faulted_reason {
            pending_hw_failover = Some(HardwareFailover {
                from_printer_id: printer_id.clone(),
                reason,
                at_sequence: first_unprinted_phys.unwrap_or(state.physical_sequence),
                started_at: Instant::now(),
            });
        }

        if matches!(
            settle_drained_window(
                ctx,
                job,
                reservation,
                outcome,
                state,
                &printer_id,
                &calibration,
                printed_attempts,
                &mut pending_hw_failover,
            )
            .await?,
            WindowResolution::Stop
        ) {
            return Ok(());
        }
    }

    sort_tags(&mut outcome.tags);
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "sliding window loop carries dispatch context, session, calibration, and failover state"
)]
async fn fill_and_slide_window(
    ctx: &RfidDispatchContext<'_>,
    job: &RfidPrintJob,
    reservation: &SerialReservation,
    outcome: &mut RfidDispatchOutcome,
    state: &mut LoopState,
    session: &mut zetik_spool::RfidPipelineSession,
    printer_id: &str,
    calibration: &PrinterRfidCalibration,
    window_size: usize,
    pending_hw_failover: &mut Option<HardwareFailover>,
) -> Result<VecDeque<SentAttempt>, EdgeError> {
    let mut in_flight: VecDeque<SentAttempt> = VecDeque::new();
    let mut in_flight_epcs: BTreeSet<String> = BTreeSet::new();

    loop {
        while in_flight.len() < window_size {
            let Some(&seq_idx) = state.pending.front() else {
                break;
            };
            let sequence = u64::try_from(seq_idx)
                .map_err(|_| EdgeError::BadRequest("RFID sequence out of range".to_owned()))?;
            let sscc = reservation.serials.get(seq_idx).cloned().flatten();
            let (label, plan) =
                job.compile_attempt(state.physical_sequence, sequence, sscc, calibration)?;
            let epc_upper = plan.epc_hex().to_ascii_uppercase();
            // Keep distinct expected EPCs inside one window so `^HV` replies stay attributable.
            if in_flight_epcs.contains(&epc_upper) {
                break;
            }
            state.pending.pop_front();
            let attempt = state
                .attempts_by_sequence
                .get(&sequence)
                .copied()
                .unwrap_or(0)
                .saturating_add(1);
            state.attempts_by_sequence.insert(sequence, attempt);

            if let Err(err) = session.send_label(&label, Some(&epc_upper)).await {
                if in_flight.is_empty() && ctx.spooler.next_printer_id(true).await.is_some() {
                    rollback_attempt(&mut state.attempts_by_sequence, sequence, attempt);
                    state.pending.push_front(seq_idx);
                    *pending_hw_failover = Some(HardwareFailover {
                        from_printer_id: printer_id.to_owned(),
                        reason: err.to_string(),
                        at_sequence: label.sequence,
                        started_at: Instant::now(),
                    });
                    break;
                }
                // Fail closed when earlier labels are already in flight so we never
                // re-issue an SSCC whose physical outcome cannot be confirmed.
                return Err(err.into());
            }

            state.physical_sequence += 1;
            in_flight_epcs.insert(epc_upper);
            in_flight.push_back(SentAttempt {
                label,
                plan,
                attempt,
            });
        }

        if pending_hw_failover.is_some()
            || window_size <= 1
            || state.pending.is_empty()
            || in_flight.len() < window_size
        {
            break;
        }

        match session.poll_head().await? {
            RfidHeadOutcome::Matched {
                sequence: phys_seq,
                read_back,
                wear_alerts,
            } => {
                let Some(sent) = in_flight.pop_front() else {
                    break;
                };
                in_flight_epcs.remove(&sent.plan.epc_hex().to_ascii_uppercase());
                record_physical_label(
                    &mut outcome.report,
                    printer_id,
                    phys_seq,
                    read_back.clone(),
                    wear_alerts,
                );
                match verify_tag(&sent.plan, Some(&read_back), sent.attempt) {
                    RfidTagOutcome::Verified(record) => {
                        ctx.reconciler.record_verified(printer_id)?;
                        outcome.tags.push(record);
                        state.attempts_by_sequence.remove(&sent.plan.sequence());
                        state.consecutive_voids = 0;
                    }
                    RfidTagOutcome::Unverified { .. } => {
                        // Defensive fallback: drain so the full window settles uniformly.
                        in_flight.push_front(sent);
                        break;
                    }
                }
            }
            _ => break,
        }
    }

    Ok(in_flight)
}

fn partition_drained_attempts(
    in_flight: VecDeque<SentAttempt>,
    drained: &RfidDrainReport,
    state: &mut LoopState,
) -> Result<(Vec<SentAttempt>, Option<u64>), EdgeError> {
    let printed_set: BTreeSet<u64> = drained.printed_sequences.iter().copied().collect();
    let mut printed_attempts = Vec::new();
    let mut unprinted_indices = Vec::new();
    let mut first_unprinted_phys = None;
    for sent in in_flight {
        if printed_set.contains(&sent.label.sequence) {
            printed_attempts.push(sent);
        } else {
            first_unprinted_phys.get_or_insert(sent.label.sequence);
            let seq_idx = usize::try_from(sent.plan.sequence())
                .map_err(|_| EdgeError::BadRequest("RFID sequence out of range".to_owned()))?;
            rollback_attempt(
                &mut state.attempts_by_sequence,
                sent.plan.sequence(),
                sent.attempt,
            );
            unprinted_indices.push(seq_idx);
        }
    }
    for seq_idx in unprinted_indices.into_iter().rev() {
        state.pending.push_front(seq_idx);
    }
    Ok((printed_attempts, first_unprinted_phys))
}

#[expect(
    clippy::too_many_arguments,
    reason = "window settlement requires dispatch context, reservation, state, printer, calibration, and drained attempts"
)]
async fn settle_drained_window(
    ctx: &RfidDispatchContext<'_>,
    job: &RfidPrintJob,
    reservation: &SerialReservation,
    outcome: &mut RfidDispatchOutcome,
    state: &mut LoopState,
    printer_id: &str,
    calibration: &PrinterRfidCalibration,
    printed_attempts: Vec<SentAttempt>,
    pending_hw_failover: &mut Option<HardwareFailover>,
) -> Result<WindowResolution, EdgeError> {
    if printed_attempts.is_empty() {
        return Ok(WindowResolution::Continue);
    }

    let (mut settled_slots, missing_slots) =
        classify_drained_attempts(ctx, outcome, state, printer_id, &printed_attempts)?;

    if !missing_slots.is_empty() {
        match ctx
            .reconciler
            .reconcile_missing_batch(ctx.spooler, Some(printer_id), missing_slots.len())
            .await?
        {
            Reconciliation::Confirmed => {
                for &idx in &missing_slots {
                    let sent = &printed_attempts[idx];
                    outcome.tags.push(sent.plan.record_missing(sent.attempt));
                    state.attempts_by_sequence.remove(&sent.plan.sequence());
                    settled_slots[idx] = Some(DrainedOutcome::Confirmed);
                }
                sort_tags(&mut outcome.tags);
            }
            Reconciliation::Voided => {
                for &idx in &missing_slots {
                    settled_slots[idx] = Some(DrainedOutcome::Void(VoidCause::system(None)));
                }
            }
            Reconciliation::Unexplained { expected, observed } => {
                if !resolve_unexplained_batch(
                    ctx,
                    job,
                    reservation,
                    outcome,
                    state,
                    printer_id,
                    &printed_attempts,
                    &missing_slots,
                    &mut settled_slots,
                    expected,
                    observed,
                )
                .await?
                {
                    outcome.awaiting_decision = true;
                    return Ok(WindowResolution::Stop);
                }
            }
        }
    }

    let tripped_streak = apply_drained_outcomes(
        ctx,
        outcome,
        state,
        printer_id,
        calibration.max_consecutive_voids,
        &printed_attempts,
        &mut settled_slots,
    )?;

    if let Some(streak) = tripped_streak {
        let Some(record) = fail_over_rfid(ctx, &streak).await? else {
            pause_on_void_streak(
                ctx,
                job,
                reservation,
                outcome,
                &streak,
                state.physical_sequence,
                &state.attempts_by_sequence,
            )?;
            return Ok(WindowResolution::Stop);
        };
        outcome.rfid_failovers.push(record);
        state.consecutive_voids = 0;
        *pending_hw_failover = None;
    }

    Ok(WindowResolution::Continue)
}

fn classify_drained_attempts(
    ctx: &RfidDispatchContext<'_>,
    outcome: &mut RfidDispatchOutcome,
    state: &mut LoopState,
    printer_id: &str,
    printed_attempts: &[SentAttempt],
) -> Result<(Vec<Option<DrainedOutcome>>, Vec<usize>), EdgeError> {
    let mut settled_slots: Vec<Option<DrainedOutcome>> =
        (0..printed_attempts.len()).map(|_| None).collect();
    let mut missing_slots = Vec::new();
    for (idx, sent) in printed_attempts.iter().enumerate() {
        let read_back = outcome.report.rfid_read_backs.get(&sent.label.sequence);
        match verify_tag(&sent.plan, read_back, sent.attempt) {
            RfidTagOutcome::Verified(record) => {
                ctx.reconciler.record_verified(printer_id)?;
                outcome.tags.push(record);
                state.attempts_by_sequence.remove(&sent.plan.sequence());
                settled_slots[idx] = Some(DrainedOutcome::Confirmed);
            }
            RfidTagOutcome::Unverified {
                read_back_epc_hex: Some(epc),
                ..
            } => {
                ctx.reconciler.record_voided(printer_id)?;
                settled_slots[idx] = Some(DrainedOutcome::Void(VoidCause::system(Some(epc))));
            }
            RfidTagOutcome::Unverified {
                read_back_epc_hex: None,
                ..
            } => missing_slots.push(idx),
        }
    }
    sort_tags(&mut outcome.tags);
    Ok((settled_slots, missing_slots))
}

fn apply_drained_outcomes(
    ctx: &RfidDispatchContext<'_>,
    outcome: &mut RfidDispatchOutcome,
    state: &mut LoopState,
    printer_id: &str,
    max_consecutive_voids: u32,
    printed_attempts: &[SentAttempt],
    settled_slots: &mut [Option<DrainedOutcome>],
) -> Result<Option<VoidStreak>, EdgeError> {
    let mut voided_indices = Vec::new();
    let mut tripped_streak = None;
    for (idx, sent) in printed_attempts.iter().enumerate() {
        match settled_slots[idx].take() {
            Some(DrainedOutcome::Confirmed) => {
                state.consecutive_voids = 0;
            }
            Some(DrainedOutcome::Void(cause)) => {
                outcome.void_count += 1;
                state.consecutive_voids += 1;
                let printed = PrintedAttempt {
                    label: &sent.label,
                    plan: &sent.plan,
                    attempt: sent.attempt,
                    printer_id: Some(printer_id.to_owned()),
                };
                record_void(ctx, &printed, cause, outcome.void_count)?;
                let seq_idx = usize::try_from(sent.plan.sequence())
                    .map_err(|_| EdgeError::BadRequest("RFID sequence out of range".to_owned()))?;
                voided_indices.push(seq_idx);
                if state.consecutive_voids >= max_consecutive_voids && tripped_streak.is_none() {
                    tripped_streak = Some(VoidStreak {
                        sequence: sent.plan.sequence(),
                        sscc: sent.plan.sscc().map(str::to_owned),
                        printer_id: Some(printer_id.to_owned()),
                        consecutive_voids: state.consecutive_voids,
                    });
                }
            }
            None => {}
        }
    }
    voided_indices.sort_unstable();
    voided_indices.dedup();
    for seq_idx in voided_indices.into_iter().rev() {
        state.pending.push_front(seq_idx);
    }
    Ok(tripped_streak)
}

#[expect(
    clippy::too_many_arguments,
    reason = "operator batch reconciliation carries window context, unresolved slots, and counter snapshot"
)]
async fn resolve_unexplained_batch(
    ctx: &RfidDispatchContext<'_>,
    job: &RfidPrintJob,
    reservation: &SerialReservation,
    outcome: &mut RfidDispatchOutcome,
    state: &mut LoopState,
    printer_id: &str,
    printed_attempts: &[SentAttempt],
    missing_slots: &[usize],
    settled_slots: &mut [Option<DrainedOutcome>],
    expected: Option<RfidCounters>,
    observed: Option<RfidCounters>,
) -> Result<bool, EdgeError> {
    for (pos, &slot_idx) in missing_slots.iter().enumerate() {
        let sent = &printed_attempts[slot_idx];
        let remaining_unresolved: Vec<UnresolvedRfidAttempt> = missing_slots[pos + 1..]
            .iter()
            .enumerate()
            .map(|(rem_pos, &rem_idx)| {
                let prev_idx = missing_slots[pos + rem_pos];
                let reset_streak_before = settled_slots[prev_idx + 1..rem_idx]
                    .iter()
                    .any(|slot| matches!(slot, Some(DrainedOutcome::Confirmed)));
                let rem = &printed_attempts[rem_idx];
                UnresolvedRfidAttempt {
                    sequence: rem.plan.sequence(),
                    physical_sequence: rem.label.sequence,
                    sscc: rem.plan.sscc().map(str::to_owned),
                    intended_epc: rem.plan.epc_hex().to_owned(),
                    printer_id: Some(printer_id.to_owned()),
                    attempt: rem.attempt,
                    reset_streak_before,
                }
            })
            .collect();
        let printed = PrintedAttempt {
            label: &sent.label,
            plan: &sent.plan,
            attempt: sent.attempt,
            printer_id: Some(printer_id.to_owned()),
        };
        let snapshot = ContinuationSnapshot {
            job,
            reservation,
            outcome,
            consecutive_voids: state.consecutive_voids,
            next_physical_sequence: state.physical_sequence,
            detached_mode: state.detached_mode,
            attempts_by_sequence: &state.attempts_by_sequence,
            unresolved_in_flight: &remaining_unresolved,
            tripped_streak: None,
        };
        let Some(answer) = await_operator(ctx, &printed, expected, observed, &snapshot).await?
        else {
            return Ok(false);
        };
        match answer.decision {
            RfidDecision::Confirm => {
                outcome.tags.push(sent.plan.record_missing(sent.attempt));
                state.attempts_by_sequence.remove(&sent.plan.sequence());
                sort_tags(&mut outcome.tags);
                settled_slots[slot_idx] = Some(DrainedOutcome::Confirmed);
            }
            RfidDecision::Void => {
                settled_slots[slot_idx] = Some(DrainedOutcome::Void(VoidCause {
                    reason: RfidVoidReason::OperatorVoid,
                    actor_id: answer.actor_id,
                    read_back_epc_hex: None,
                }));
            }
        }
    }
    Ok(true)
}

/// Prepared serial reservation and sequence boundary for resuming a paused RFID job.
pub(crate) struct ResumedRfidPlan {
    pub(crate) reservation: SerialReservation,
    pub(crate) resumed_from_sequence: u64,
    pub(crate) resumed_from_sscc: Option<String>,
    pub(crate) remaining_labels: u64,
    pub(crate) reserved_prefix_len: usize,
}

/// Re-establishes the SSCC reservation for a paused RFID job without gaps or duplicates.
///
/// When the pause released the unused tail back to its SSCC lease, preserves
/// every serial up to the highest confirmed sequence (including any unconfirmed
/// gap) and allocates fresh serials only for the released suffix.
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
    let total_labels = job.label_count();
    let keep_len =
        reserved_prefix_len(&continuation.confirmed_tags).min(continuation.serials.len());
    let first_unconfirmed = first_unconfirmed_index(total_labels, &continuation.confirmed_tags);
    let remaining = total_labels.saturating_sub(continuation.confirmed_tags.len());
    let reservation = if serials_released {
        let reserved_prefix = &continuation.serials[..keep_len];
        job.allocate_serials_from(store, edge_node_id, reserved_prefix)?
    } else {
        SerialReservation::from_resumed_parts(continuation.serials.clone(), None, keep_len)
    };
    let resumed_from_sequence = u64::try_from(first_unconfirmed)
        .map_err(|_| EdgeError::BadRequest("RFID sequence out of range".to_owned()))?;
    let remaining_labels = u64::try_from(remaining)
        .map_err(|_| EdgeError::BadRequest("RFID remaining count out of range".to_owned()))?;
    let resumed_from_sscc = reservation
        .serials
        .get(first_unconfirmed)
        .cloned()
        .flatten();
    Ok(ResumedRfidPlan {
        reservation,
        resumed_from_sequence,
        resumed_from_sscc,
        remaining_labels,
        reserved_prefix_len: keep_len,
    })
}

/// Error returned by [`dispatch_resumed_rfid_job`], preserving any labels confirmed mid-loop.
pub(crate) struct ResumedRfidDispatchError {
    pub(crate) error: EdgeError,
    pub(crate) confirmed_count: usize,
    pub(crate) progress_persisted: bool,
}

/// Continues RFID dispatch for a paused job across every unconfirmed sequence.
///
/// The caller must already have appended `PRINT_RESUMED` to `print_ledger` and
/// verified that an RFID-capable printer is online in the pool. If a failure
/// occurs after confirming additional labels mid-loop, only serials strictly
/// after the highest confirmed sequence are released and the updated paused
/// continuation is persisted.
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
    let start_confirmed = continuation.confirmed_tags.len();
    if let Err(error) = ctx.reconciler.baseline(ctx.spooler).await {
        return Err(ResumedRfidDispatchError {
            error,
            confirmed_count: start_confirmed,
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
    let mut state = LoopState::new(
        reservation.serials.len(),
        &outcome.tags,
        continuation.attempts_by_sequence,
        continuation.next_physical_sequence,
        0,
        false,
    );
    if let Err(error) = dispatch_rfid_loop(ctx, job, reservation, &mut outcome, &mut state).await {
        let confirmed_count = outcome.tags.len();
        if confirmed_count > start_confirmed {
            let keep_len = reserved_prefix_len(&outcome.tags);
            let first_unconfirmed = first_unconfirmed_index(job.label_count(), &outcome.tags);
            let serials_released = reservation
                .release_unused(ctx.store, keep_len)
                .unwrap_or(false);
            let reason = error.to_string();
            let streak = VoidStreak {
                sequence: u64::try_from(first_unconfirmed).unwrap_or(u64::MAX),
                sscc: reservation
                    .serials
                    .get(first_unconfirmed)
                    .cloned()
                    .flatten(),
                printer_id: None,
                consecutive_voids: state.consecutive_voids,
            };
            let progress_persisted = persist_paused_rfid_job(
                ctx,
                &PausedJobSnapshot {
                    job,
                    reservation,
                    outcome: &outcome,
                    streak: &streak,
                    next_physical_sequence: state.physical_sequence,
                    serials_released,
                    pause_reason: &reason,
                    attempts_by_sequence: &state.attempts_by_sequence,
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
            confirmed_count: start_confirmed,
            progress_persisted: false,
        });
    }
    Ok(outcome)
}

/// Releases unconfirmed suffix serials and persists the paused RFID job state.
fn pause_on_void_streak(
    ctx: &RfidDispatchContext<'_>,
    job: &RfidPrintJob,
    reservation: &SerialReservation,
    outcome: &mut RfidDispatchOutcome,
    streak: &VoidStreak,
    next_physical_sequence: u64,
    attempts_by_sequence: &BTreeMap<u64, u32>,
) -> Result<(), EdgeError> {
    let first_unconfirmed = first_unconfirmed_index(job.label_count(), &outcome.tags);
    let pause_sscc = reservation
        .serials
        .get(first_unconfirmed)
        .cloned()
        .flatten()
        .or_else(|| streak.sscc.clone());
    let pause_sequence = u64::try_from(first_unconfirmed).unwrap_or(streak.sequence);
    let serial = pause_sscc
        .as_deref()
        .map_or_else(String::new, |sscc| format!(" on SSCC {sscc}"));
    let reason = format!(
        "RFID label {pause_sequence} voided {} times in a row{serial}; \
         no RFID-capable backup printer is online",
        streak.consecutive_voids
    );
    let keep_len = reserved_prefix_len(&outcome.tags);
    let serials_released = reservation.release_unused(ctx.store, keep_len)?;
    let pause_streak = VoidStreak {
        sequence: pause_sequence,
        sscc: pause_sscc,
        printer_id: streak.printer_id.clone(),
        consecutive_voids: streak.consecutive_voids,
    };
    persist_paused_rfid_job(
        ctx,
        &PausedJobSnapshot {
            job,
            reservation,
            outcome,
            streak: &pause_streak,
            next_physical_sequence,
            serials_released,
            pause_reason: &reason,
            attempts_by_sequence,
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
    attempts_by_sequence: &'a BTreeMap<u64, u32>,
}

fn persist_paused_rfid_job(
    ctx: &RfidDispatchContext<'_>,
    snap: &PausedJobSnapshot<'_>,
) -> Result<(), EdgeError> {
    let Some(template_commit_id) = ctx.job_meta.template_commit_id.clone() else {
        return Ok(());
    };
    let mut confirmed_tags = snap.outcome.tags.clone();
    sort_tags(&mut confirmed_tags);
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
        confirmed_tags,
        total_physical_labels: snap.outcome.report.total_labels,
        printed_by_printer: snap.outcome.report.printed_by_printer.clone(),
        void_count: snap.outcome.void_count,
        consecutive_voids: snap.streak.consecutive_voids,
        next_physical_sequence: snap.next_physical_sequence,
        paused_physical_sequence: snap.next_physical_sequence.saturating_sub(1),
        attempt: 0,
        reprint: ctx.job_meta.reprint.clone(),
        attempts_by_sequence: snap.attempts_by_sequence.clone(),
        unresolved_in_flight: Vec::new(),
        tripped_streak: None,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct VoidStreak {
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
    attempts_by_sequence: &'a BTreeMap<u64, u32>,
    unresolved_in_flight: &'a [UnresolvedRfidAttempt],
    tripped_streak: Option<&'a VoidStreak>,
}

fn serialize_continuation(
    ctx: &RfidDispatchContext<'_>,
    paused_physical_sequence: u64,
    attempt: u32,
    snapshot: &ContinuationSnapshot<'_>,
) -> Result<Option<String>, EdgeError> {
    let Some(template_commit_id) = ctx.job_meta.template_commit_id.clone() else {
        return Ok(None);
    };
    let mut confirmed_tags = snapshot.outcome.tags.clone();
    sort_tags(&mut confirmed_tags);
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
        confirmed_tags,
        total_physical_labels: snapshot.outcome.report.total_labels,
        printed_by_printer: snapshot.outcome.report.printed_by_printer.clone(),
        void_count: snapshot.outcome.void_count,
        consecutive_voids: snapshot.consecutive_voids,
        next_physical_sequence: snapshot.next_physical_sequence,
        paused_physical_sequence,
        attempt,
        reprint: ctx.job_meta.reprint.clone(),
        attempts_by_sequence: snapshot.attempts_by_sequence.clone(),
        unresolved_in_flight: snapshot.unresolved_in_flight.to_vec(),
        tripped_streak: snapshot.tripped_streak.cloned(),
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
    let continuation_json =
        serialize_continuation(ctx, printed.label.sequence, printed.attempt, snapshot)?;
    append_required_row_fields(ctx, printed.label.sequence, &pending)?;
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
fn append_required_row_fields(
    ctx: &RfidDispatchContext<'_>,
    physical_sequence: u64,
    pending: &RfidPendingDecision,
) -> Result<(), EdgeError> {
    let mut payload = label_context_payload(LabelContext {
        pool_id: &pending.pool_id,
        sequence: pending.sequence,
        physical_sequence,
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

fn record_physical_label(
    total: &mut BurstReport,
    printer_id: &str,
    physical_sequence: u64,
    read_back: RfidReadBack,
    wear_alerts: Vec<WearAlert>,
) {
    total.total_labels += 1;
    *total
        .printed_by_printer
        .entry(printer_id.to_owned())
        .or_default() += 1;
    total.wear_alerts.extend(wear_alerts);
    total.rfid_read_backs.insert(physical_sequence, read_back);
}

fn record_drained_report(total: &mut BurstReport, drained: RfidDrainReport) {
    let count = drained.printed_sequences.len();
    total.total_labels += count;
    if count > 0 {
        *total
            .printed_by_printer
            .entry(drained.printer_id)
            .or_default() += count;
    }
    total.wear_alerts.extend(drained.wear_alerts);
    total.rfid_read_backs.extend(drained.read_backs);
    total.elapsed += drained.elapsed;
}

fn rollback_attempt(attempts: &mut BTreeMap<u64, u32>, sequence: u64, attempt: u32) {
    let prev = attempt.saturating_sub(1);
    if prev == 0 {
        attempts.remove(&sequence);
    } else {
        attempts.insert(sequence, prev);
    }
}

fn confirmed_sequence_set(tags: &[RfidTagRecord]) -> BTreeSet<u64> {
    tags.iter().map(|tag| tag.sequence).collect()
}

fn reserved_prefix_len(tags: &[RfidTagRecord]) -> usize {
    tags.iter()
        .map(|tag| usize::try_from(tag.sequence).unwrap_or(0).saturating_add(1))
        .max()
        .unwrap_or(0)
}

fn first_unconfirmed_index(total_labels: usize, tags: &[RfidTagRecord]) -> usize {
    let confirmed = confirmed_sequence_set(tags);
    (0..total_labels)
        .find(|idx| !confirmed.contains(&u64::try_from(*idx).unwrap_or(u64::MAX)))
        .unwrap_or(total_labels)
}

fn sort_tags(tags: &mut [RfidTagRecord]) {
    tags.sort_by_key(|tag| tag.sequence);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(sequence: u64) -> RfidTagRecord {
        RfidTagRecord {
            sequence,
            sscc: None,
            epc_hex: format!("3154257BF4000000{sequence:02}000000"),
            tid_hex: None,
            attempts: 1,
            read_back: None,
        }
    }

    #[test]
    fn reserved_prefix_and_first_unconfirmed_preserve_gaps() {
        let tags = vec![tag(0), tag(2)];
        assert_eq!(reserved_prefix_len(&tags), 3);
        assert_eq!(first_unconfirmed_index(5, &tags), 1);
    }
}
