//! SQLite persistence for RFID `~RV` counter baselines and pending decisions.

// Rust guideline compliant 2026-10-09

use rusqlite::{OptionalExtension as _, Row, TransactionBehavior, params};
use zetik_spool::RfidCounters;

use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::ports::DomainMutation;
use crate::rfid::PausedRfidJobSummary;
use crate::rfid_reconcile::{
    MAX_RFID_CONTINUATION_BYTES, RfidCounterBaselineRecord, RfidDecision, RfidDecisionStatus,
    RfidPendingDecision, RfidPendingDecisionRecord,
};
use crate::store::EdgeStore;

const DECISION_COLUMNS: &str = "decision_id, job_id, pool_id, printer_id, sequence, sscc, \
    intended_epc, expected_valid, expected_void, observed_valid, observed_void, \
    status, continuation_json, resolved_by, created_at, updated_at, resolved_at";

const PAUSED_JOB_COLUMNS: &str = "job_id, pool_id, printer_id, paused_sequence, total_labels, \
    confirmed_count, void_count, consecutive_voids, next_sscc, pause_reason, \
    serials_released, continuation_json, paused_at, updated_at";

/// Input payload for persisting a paused RFID job's continuation state.
#[derive(Debug, Clone)]
pub(crate) struct UpsertPausedRfidJobInput {
    pub(crate) job_id: String,
    pub(crate) pool_id: String,
    pub(crate) printer_id: Option<String>,
    pub(crate) paused_sequence: u64,
    pub(crate) total_labels: u64,
    pub(crate) confirmed_count: u64,
    pub(crate) void_count: u32,
    pub(crate) consecutive_voids: u32,
    pub(crate) next_sscc: Option<String>,
    pub(crate) pause_reason: String,
    pub(crate) serials_released: bool,
    pub(crate) continuation_json: String,
}

struct RawPausedJobRow {
    job_id: String,
    pool_id: String,
    printer_id: Option<String>,
    paused_sequence: i64,
    total_labels: i64,
    confirmed_count: i64,
    void_count: i64,
    consecutive_voids: i64,
    next_sscc: Option<String>,
    pause_reason: String,
    serials_released: i64,
    continuation_json: String,
    paused_at: String,
    updated_at: String,
}

fn read_paused_job_row(row: &Row<'_>) -> rusqlite::Result<RawPausedJobRow> {
    Ok(RawPausedJobRow {
        job_id: row.get(0)?,
        pool_id: row.get(1)?,
        printer_id: row.get(2)?,
        paused_sequence: row.get(3)?,
        total_labels: row.get(4)?,
        confirmed_count: row.get(5)?,
        void_count: row.get(6)?,
        consecutive_voids: row.get(7)?,
        next_sscc: row.get(8)?,
        pause_reason: row.get(9)?,
        serials_released: row.get(10)?,
        continuation_json: row.get(11)?,
        paused_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

fn i64_to_u32(value: i64, field: &str) -> Result<u32, EdgeError> {
    u32::try_from(value)
        .map_err(|_| EdgeError::Storage(format!("corrupt {field} in rfid_paused_jobs")))
}

fn decode_paused_job_row(
    raw: RawPausedJobRow,
) -> Result<(PausedRfidJobSummary, bool, String), EdgeError> {
    let paused_sequence = i64_to_u64(raw.paused_sequence, "paused_sequence")?;
    let total_labels = i64_to_u64(raw.total_labels, "total_labels")?;
    let confirmed_count = i64_to_u64(raw.confirmed_count, "confirmed_count")?;
    let void_count = i64_to_u32(raw.void_count, "void_count")?;
    let consecutive_voids = i64_to_u32(raw.consecutive_voids, "consecutive_voids")?;
    let serials_released = match raw.serials_released {
        0 => false,
        1 => true,
        other => {
            return Err(EdgeError::Storage(format!(
                "corrupt serials_released `{other}` in rfid_paused_jobs"
            )));
        }
    };
    let summary = PausedRfidJobSummary {
        job_id: raw.job_id,
        pool_id: raw.pool_id,
        printer_id: raw.printer_id,
        paused_sequence,
        total_labels,
        confirmed_count,
        remaining_labels: total_labels.saturating_sub(confirmed_count),
        void_count,
        consecutive_voids,
        next_sscc: raw.next_sscc,
        pause_reason: raw.pause_reason,
        paused_at: raw.paused_at,
        updated_at: raw.updated_at,
    };
    Ok((summary, serials_released, raw.continuation_json))
}

fn map_rfid_sqlite_err(context: &str, err: &rusqlite::Error) -> EdgeError {
    if let rusqlite::Error::SqliteFailure(code, _) = err
        && code.code == rusqlite::ErrorCode::ConstraintViolation
    {
        return EdgeError::Conflict(format!("{context}: {err}"));
    }
    EdgeError::Storage(format!("{context}: {err}"))
}

fn config_mutation(table: &str, key: &str) -> DomainMutation {
    DomainMutation::ConfigUpdated {
        resource_kind: table.to_owned(),
        resource_id: key.to_owned(),
    }
}

fn u64_to_i64(value: u64, field: &str) -> Result<i64, EdgeError> {
    i64::try_from(value).map_err(|_| EdgeError::BadRequest(format!("{field} out of range")))
}

fn i64_to_u64(value: i64, field: &str) -> Result<u64, EdgeError> {
    u64::try_from(value)
        .map_err(|_| EdgeError::Storage(format!("corrupt {field} in RFID reconciliation table")))
}

fn decode_optional_counters(
    valid: Option<i64>,
    void: Option<i64>,
    field: &str,
) -> Result<Option<RfidCounters>, EdgeError> {
    match (valid, void) {
        (None, None) => Ok(None),
        (Some(valid), Some(void)) => Ok(Some(RfidCounters {
            valid: i64_to_u64(valid, field)?,
            void: i64_to_u64(void, field)?,
        })),
        _ => Err(EdgeError::Storage(format!(
            "corrupt partial {field} counters in rfid_pending_decisions"
        ))),
    }
}

type BaselineRow = (String, i64, i64, String);

fn read_baseline_row(row: &Row<'_>) -> rusqlite::Result<BaselineRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
}

fn decode_baseline_row(
    (printer_id, valid_count, void_count, updated_at): BaselineRow,
) -> Result<RfidCounterBaselineRecord, EdgeError> {
    Ok(RfidCounterBaselineRecord {
        printer_id,
        counters: RfidCounters {
            valid: i64_to_u64(valid_count, "valid_count")?,
            void: i64_to_u64(void_count, "void_count")?,
        },
        updated_at,
    })
}

struct RawDecisionRow {
    decision_id: String,
    job_id: String,
    pool_id: String,
    printer_id: Option<String>,
    sequence: i64,
    sscc: Option<String>,
    intended_epc: String,
    expected_valid: Option<i64>,
    expected_void: Option<i64>,
    observed_valid: Option<i64>,
    observed_void: Option<i64>,
    status: String,
    continuation_json: Option<String>,
    resolved_by: Option<String>,
    created_at: String,
    updated_at: String,
    resolved_at: Option<String>,
}

fn read_decision_row(row: &Row<'_>) -> rusqlite::Result<RawDecisionRow> {
    Ok(RawDecisionRow {
        decision_id: row.get(0)?,
        job_id: row.get(1)?,
        pool_id: row.get(2)?,
        printer_id: row.get(3)?,
        sequence: row.get(4)?,
        sscc: row.get(5)?,
        intended_epc: row.get(6)?,
        expected_valid: row.get(7)?,
        expected_void: row.get(8)?,
        observed_valid: row.get(9)?,
        observed_void: row.get(10)?,
        status: row.get(11)?,
        continuation_json: row.get(12)?,
        resolved_by: row.get(13)?,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
        resolved_at: row.get(16)?,
    })
}

fn decode_decision_row(
    raw: RawDecisionRow,
) -> Result<(RfidPendingDecisionRecord, Option<String>), EdgeError> {
    let status = RfidDecisionStatus::parse(&raw.status).ok_or_else(|| {
        EdgeError::Storage(format!(
            "corrupt status `{}` in rfid_pending_decisions",
            raw.status
        ))
    })?;
    let decision = RfidPendingDecision {
        decision_id: raw.decision_id,
        job_id: raw.job_id,
        pool_id: raw.pool_id,
        printer_id: raw.printer_id,
        sequence: i64_to_u64(raw.sequence, "sequence")?,
        sscc: raw.sscc,
        intended_epc: raw.intended_epc,
        expected: decode_optional_counters(raw.expected_valid, raw.expected_void, "expected")?,
        observed: decode_optional_counters(raw.observed_valid, raw.observed_void, "observed")?,
    };
    let record = RfidPendingDecisionRecord {
        decision,
        status,
        resolved_by: raw.resolved_by,
        created_at: raw.created_at,
        updated_at: raw.updated_at,
        resolved_at: raw.resolved_at,
    };
    Ok((record, raw.continuation_json))
}

impl EdgeStore {
    /// Reads the persisted `~RV` counter baseline for one printer.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt counter values.
    pub fn get_rfid_counter_baseline(
        &self,
        printer_id: &str,
    ) -> Result<Option<RfidCounterBaselineRecord>, EdgeError> {
        let pid = printer_id.to_owned();
        let row = self.run_read(move |conn| {
            conn.query_row(
                "SELECT printer_id, valid_count, void_count, updated_at
                 FROM rfid_counter_baselines WHERE printer_id = ?1",
                params![pid],
                read_baseline_row,
            )
            .optional()
            .map_err(|err| map_rfid_sqlite_err("failed to read RFID counter baseline", &err))
        })?;
        row.map(decode_baseline_row).transpose()
    }

    /// Lists all persisted `~RV` counter baselines ordered by `printer_id`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt counter values.
    pub fn list_rfid_counter_baselines(&self) -> Result<Vec<RfidCounterBaselineRecord>, EdgeError> {
        let rows = self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT printer_id, valid_count, void_count, updated_at
                     FROM rfid_counter_baselines ORDER BY printer_id",
                )
                .map_err(|err| {
                    map_rfid_sqlite_err("failed to prepare RFID counter baseline list", &err)
                })?;
            stmt.query_map([], read_baseline_row)
                .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                .map_err(|err| map_rfid_sqlite_err("failed to list RFID counter baselines", &err))
        })?;
        rows.into_iter().map(decode_baseline_row).collect()
    }

    /// Atomically persists a printer's `~RV` counter baseline.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid input, [`EdgeError::ServiceUnavailable`]
    /// if rejected by an HA mutation guard, or [`EdgeError::Storage`] on SQLite failure.
    pub fn upsert_rfid_counter_baseline(
        &self,
        printer_id: &str,
        counters: RfidCounters,
    ) -> Result<RfidCounterBaselineRecord, EdgeError> {
        let pid = printer_id.trim().to_owned();
        if pid.is_empty() {
            return Err(EdgeError::BadRequest(
                "printer_id must not be empty".to_owned(),
            ));
        }
        let valid_count = u64_to_i64(counters.valid, "valid_count")?;
        let void_count = u64_to_i64(counters.void, "void_count")?;
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now = format_unix_ms_rfc3339(now_ms);
            let mutation = config_mutation("rfid_counter_baselines", &pid);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_rfid_sqlite_err("failed to begin RFID baseline upsert tx", &err)
                })?;
            tx.execute(
                "INSERT INTO rfid_counter_baselines (printer_id, valid_count, void_count, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(printer_id) DO UPDATE SET
                     valid_count = excluded.valid_count,
                     void_count = excluded.void_count,
                     updated_at = excluded.updated_at",
                params![pid, valid_count, void_count, now],
            )
            .map_err(|err| map_rfid_sqlite_err("failed to upsert RFID counter baseline", &err))?;
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_rfid_sqlite_err("failed to commit RFID baseline upsert", &err))?;
            hook.after_mutation(&mutation);
            Ok(RfidCounterBaselineRecord {
                printer_id: pid,
                counters,
                updated_at: now,
            })
        })
    }

    /// Removes the persisted `~RV` counter baseline for one printer.
    ///
    /// Returns `true` if a row existed and was deleted.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ServiceUnavailable`] if rejected by an HA mutation guard,
    /// or [`EdgeError::Storage`] on SQLite failure.
    pub fn delete_rfid_counter_baseline(&self, printer_id: &str) -> Result<bool, EdgeError> {
        let pid = printer_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, _, _, _, _| {
            let mutation = config_mutation("rfid_counter_baselines", &pid);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_rfid_sqlite_err("failed to begin RFID baseline delete tx", &err)
                })?;
            let deleted = tx
                .execute(
                    "DELETE FROM rfid_counter_baselines WHERE printer_id = ?1",
                    params![pid],
                )
                .map_err(|err| {
                    map_rfid_sqlite_err("failed to delete RFID counter baseline", &err)
                })?;
            hook.before_mutation(&mutation)?;
            tx.commit().map_err(|err| {
                map_rfid_sqlite_err("failed to commit RFID baseline delete", &err)
            })?;
            hook.after_mutation(&mutation);
            Ok(deleted > 0)
        })
    }

    /// Reads one persisted RFID reconciliation decision by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt columns.
    pub fn get_rfid_pending_decision(
        &self,
        decision_id: &str,
    ) -> Result<Option<RfidPendingDecisionRecord>, EdgeError> {
        let id = decision_id.to_owned();
        let row = self.run_read(move |conn| {
            let sql = format!(
                "SELECT {DECISION_COLUMNS} FROM rfid_pending_decisions WHERE decision_id = ?1"
            );
            conn.query_row(&sql, params![id], read_decision_row)
                .optional()
                .map_err(|err| map_rfid_sqlite_err("failed to read RFID pending decision", &err))
        })?;
        row.map(|raw| decode_decision_row(raw).map(|(record, _)| record))
            .transpose()
    }

    /// Lists persisted RFID reconciliation decisions, optionally filtered by status.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt columns.
    pub fn list_rfid_pending_decisions(
        &self,
        status: Option<RfidDecisionStatus>,
    ) -> Result<Vec<RfidPendingDecisionRecord>, EdgeError> {
        let status_filter = status.map(|s| s.as_str().to_owned());
        let rows = self.run_read(move |conn| {
            if let Some(status_str) = status_filter {
                let sql = format!(
                    "SELECT {DECISION_COLUMNS} FROM rfid_pending_decisions
                     WHERE status = ?1 ORDER BY decision_id"
                );
                let mut stmt = conn.prepare(&sql).map_err(|err| {
                    map_rfid_sqlite_err("failed to prepare filtered RFID decision list", &err)
                })?;
                stmt.query_map(params![status_str], read_decision_row)
                    .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                    .map_err(|err| {
                        map_rfid_sqlite_err("failed to list filtered RFID decisions", &err)
                    })
            } else {
                let sql = format!(
                    "SELECT {DECISION_COLUMNS} FROM rfid_pending_decisions ORDER BY decision_id"
                );
                let mut stmt = conn.prepare(&sql).map_err(|err| {
                    map_rfid_sqlite_err("failed to prepare RFID decision list", &err)
                })?;
                stmt.query_map([], read_decision_row)
                    .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                    .map_err(|err| map_rfid_sqlite_err("failed to list RFID decisions", &err))
            }
        })?;
        rows.into_iter()
            .map(|raw| decode_decision_row(raw).map(|(record, _)| record))
            .collect()
    }

    /// Lists open (`PENDING`) decisions together with their persisted continuation state.
    pub(crate) fn list_open_rfid_pending_decisions_with_continuation(
        &self,
    ) -> Result<Vec<(RfidPendingDecision, Option<String>)>, EdgeError> {
        let rows = self.run_read(|conn| {
            let sql = format!(
                "SELECT {DECISION_COLUMNS} FROM rfid_pending_decisions
                 WHERE status = 'PENDING' ORDER BY decision_id"
            );
            let mut stmt = conn.prepare(&sql).map_err(|err| {
                map_rfid_sqlite_err("failed to prepare open RFID decision hydration", &err)
            })?;
            stmt.query_map([], read_decision_row)
                .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                .map_err(|err| map_rfid_sqlite_err("failed to hydrate open RFID decisions", &err))
        })?;
        rows.into_iter()
            .map(|raw| decode_decision_row(raw).map(|(record, cont)| (record.decision, cont)))
            .collect()
    }

    /// Persists a new open RFID reconciliation decision with `status = 'PENDING'`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid fields, [`EdgeError::Conflict`] if
    /// `decision_id` already exists, [`EdgeError::ServiceUnavailable`] if rejected by an
    /// HA mutation guard, or [`EdgeError::Storage`] on SQLite failure.
    pub fn insert_rfid_pending_decision(
        &self,
        decision: &RfidPendingDecision,
    ) -> Result<RfidPendingDecisionRecord, EdgeError> {
        self.insert_rfid_pending_decision_with_continuation(decision, None)
    }

    /// Persists a new open RFID reconciliation decision and optional continuation snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid fields or oversized continuation JSON,
    /// [`EdgeError::Conflict`] on duplicate `decision_id`, or [`EdgeError::Storage`] on
    /// SQLite failure.
    pub fn insert_rfid_pending_decision_with_continuation(
        &self,
        decision: &RfidPendingDecision,
        continuation_json: Option<&str>,
    ) -> Result<RfidPendingDecisionRecord, EdgeError> {
        if decision.decision_id.trim().is_empty()
            || decision.job_id.trim().is_empty()
            || decision.pool_id.trim().is_empty()
            || decision.intended_epc.trim().is_empty()
        {
            return Err(EdgeError::BadRequest(
                "decision_id, job_id, pool_id, and intended_epc must not be empty".to_owned(),
            ));
        }
        if let Some(json) = continuation_json
            && json.len() > MAX_RFID_CONTINUATION_BYTES
        {
            return Err(EdgeError::BadRequest(format!(
                "RFID continuation snapshot exceeds {MAX_RFID_CONTINUATION_BYTES} bytes"
            )));
        }
        let sequence = u64_to_i64(decision.sequence, "sequence")?;
        let expected_valid = decision
            .expected
            .map(|c| u64_to_i64(c.valid, "expected_valid"))
            .transpose()?;
        let expected_void = decision
            .expected
            .map(|c| u64_to_i64(c.void, "expected_void"))
            .transpose()?;
        let observed_valid = decision
            .observed
            .map(|c| u64_to_i64(c.valid, "observed_valid"))
            .transpose()?;
        let observed_void = decision
            .observed
            .map(|c| u64_to_i64(c.void, "observed_void"))
            .transpose()?;

        let summary = decision.clone();
        let cont = continuation_json.map(ToOwned::to_owned);
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now = format_unix_ms_rfc3339(now_ms);
            let mutation = config_mutation("rfid_pending_decisions", &summary.decision_id);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_rfid_sqlite_err("failed to begin RFID decision insert tx", &err)
                })?;
            tx.execute(
                "INSERT INTO rfid_pending_decisions (
                    decision_id, job_id, pool_id, printer_id, sequence, sscc,
                    intended_epc, expected_valid, expected_void, observed_valid, observed_void,
                    status, continuation_json, resolved_by, created_at, updated_at, resolved_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 'PENDING', ?12, NULL, ?13, ?13, NULL)",
                params![
                    summary.decision_id,
                    summary.job_id,
                    summary.pool_id,
                    summary.printer_id,
                    sequence,
                    summary.sscc,
                    summary.intended_epc,
                    expected_valid,
                    expected_void,
                    observed_valid,
                    observed_void,
                    cont,
                    now,
                ],
            )
            .map_err(|err| map_rfid_sqlite_err("failed to insert RFID pending decision", &err))?;
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_rfid_sqlite_err("failed to commit RFID decision insert", &err))?;
            hook.after_mutation(&mutation);
            Ok(RfidPendingDecisionRecord {
                decision: summary,
                status: RfidDecisionStatus::Pending,
                resolved_by: None,
                created_at: now.clone(),
                updated_at: now,
                resolved_at: None,
            })
        })
    }

    /// Transitions a `PENDING` RFID reconciliation decision to `CONFIRMED` or `VOIDED`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if `actor_id` is empty, [`EdgeError::NotFound`]
    /// if `decision_id` does not exist, [`EdgeError::Conflict`] if already resolved,
    /// [`EdgeError::ServiceUnavailable`] if rejected by an HA mutation guard, or
    /// [`EdgeError::Storage`] on SQLite failure.
    pub fn resolve_rfid_pending_decision(
        &self,
        decision_id: &str,
        decision: RfidDecision,
        actor_id: &str,
    ) -> Result<RfidPendingDecisionRecord, EdgeError> {
        let actor = actor_id.trim().to_owned();
        if actor.is_empty() {
            return Err(EdgeError::BadRequest(
                "actor_id must not be empty".to_owned(),
            ));
        }
        let target_status = match decision {
            RfidDecision::Confirm => RfidDecisionStatus::Confirmed,
            RfidDecision::Void => RfidDecisionStatus::Voided,
        };
        let id = decision_id.to_owned();
        let hook = self.mutation_hook();
        let raw = self.run_write(move |conn, _, now_ms, _, _, _| {
            let now = format_unix_ms_rfc3339(now_ms);
            let mutation = config_mutation("rfid_pending_decisions", &id);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_rfid_sqlite_err("failed to begin RFID decision resolve tx", &err)
                })?;
            let current_status: Option<String> = tx
                .query_row(
                    "SELECT status FROM rfid_pending_decisions WHERE decision_id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|err| map_rfid_sqlite_err("failed to check RFID decision status", &err))?;
            match current_status.as_deref() {
                None => {
                    return Err(EdgeError::NotFound(format!(
                        "RFID decision `{id}` not found"
                    )));
                }
                Some("PENDING") => {}
                Some(other) => {
                    return Err(EdgeError::Conflict(format!(
                        "RFID decision `{id}` is already {other}"
                    )));
                }
            }
            tx.execute(
                "UPDATE rfid_pending_decisions
                 SET status = ?1, resolved_by = ?2, updated_at = ?3, resolved_at = ?3,
                     continuation_json = NULL
                 WHERE decision_id = ?4 AND status = 'PENDING'",
                params![target_status.as_str(), actor, now, id],
            )
            .map_err(|err| map_rfid_sqlite_err("failed to resolve RFID pending decision", &err))?;
            let select_sql = format!(
                "SELECT {DECISION_COLUMNS} FROM rfid_pending_decisions WHERE decision_id = ?1"
            );
            let updated = tx
                .query_row(&select_sql, params![id], read_decision_row)
                .map_err(|err| {
                    map_rfid_sqlite_err("failed to reload resolved RFID decision", &err)
                })?;
            hook.before_mutation(&mutation)?;
            tx.commit().map_err(|err| {
                map_rfid_sqlite_err("failed to commit RFID decision resolve", &err)
            })?;
            hook.after_mutation(&mutation);
            Ok(updated)
        })?;
        decode_decision_row(raw).map(|(record, _)| record)
    }

    /// Persists or updates a paused RFID job and its continuation snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid fields or oversized continuation JSON,
    /// [`EdgeError::ServiceUnavailable`] if rejected by an HA mutation guard, or
    /// [`EdgeError::Storage`] on SQLite failure.
    pub(crate) fn upsert_paused_rfid_job(
        &self,
        input: &UpsertPausedRfidJobInput,
    ) -> Result<PausedRfidJobSummary, EdgeError> {
        if input.job_id.trim().is_empty()
            || input.pool_id.trim().is_empty()
            || input.pause_reason.trim().is_empty()
        {
            return Err(EdgeError::BadRequest(
                "job_id, pool_id, and pause_reason must not be empty".to_owned(),
            ));
        }
        if input.continuation_json.len() > MAX_RFID_CONTINUATION_BYTES {
            return Err(EdgeError::BadRequest(format!(
                "RFID continuation snapshot exceeds {MAX_RFID_CONTINUATION_BYTES} bytes"
            )));
        }
        let paused_sequence = u64_to_i64(input.paused_sequence, "paused_sequence")?;
        let total_labels = u64_to_i64(input.total_labels, "total_labels")?;
        let confirmed_count = u64_to_i64(input.confirmed_count, "confirmed_count")?;
        let void_count = i64::from(input.void_count);
        let consecutive_voids = i64::from(input.consecutive_voids);
        let serials_released = i64::from(input.serials_released);
        let data = input.clone();
        let hook = self.mutation_hook();
        let raw = self.run_write(move |conn, _, now_ms, _, _, _| {
            let now = format_unix_ms_rfc3339(now_ms);
            let mutation = config_mutation("rfid_paused_jobs", &data.job_id);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_rfid_sqlite_err("failed to begin paused RFID job upsert tx", &err)
                })?;
            tx.execute(
                "INSERT INTO rfid_paused_jobs (
                    job_id, pool_id, printer_id, paused_sequence, total_labels,
                    confirmed_count, void_count, consecutive_voids, next_sscc, pause_reason,
                    serials_released, continuation_json, paused_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)
                 ON CONFLICT(job_id) DO UPDATE SET
                     pool_id = excluded.pool_id,
                     printer_id = excluded.printer_id,
                     paused_sequence = excluded.paused_sequence,
                     total_labels = excluded.total_labels,
                     confirmed_count = excluded.confirmed_count,
                     void_count = excluded.void_count,
                     consecutive_voids = excluded.consecutive_voids,
                     next_sscc = excluded.next_sscc,
                     pause_reason = excluded.pause_reason,
                     serials_released = excluded.serials_released,
                     continuation_json = excluded.continuation_json,
                     updated_at = excluded.updated_at",
                params![
                    data.job_id,
                    data.pool_id,
                    data.printer_id,
                    paused_sequence,
                    total_labels,
                    confirmed_count,
                    void_count,
                    consecutive_voids,
                    data.next_sscc,
                    data.pause_reason,
                    serials_released,
                    data.continuation_json,
                    now,
                ],
            )
            .map_err(|err| map_rfid_sqlite_err("failed to upsert paused RFID job", &err))?;
            let select_sql =
                format!("SELECT {PAUSED_JOB_COLUMNS} FROM rfid_paused_jobs WHERE job_id = ?1");
            let saved = tx
                .query_row(&select_sql, params![data.job_id], read_paused_job_row)
                .map_err(|err| map_rfid_sqlite_err("failed to reload paused RFID job", &err))?;
            hook.before_mutation(&mutation)?;
            tx.commit().map_err(|err| {
                map_rfid_sqlite_err("failed to commit paused RFID job upsert", &err)
            })?;
            hook.after_mutation(&mutation);
            Ok(saved)
        })?;
        decode_paused_job_row(raw).map(|(summary, _, _)| summary)
    }

    /// Reads one persisted paused RFID job summary by job identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt columns.
    pub fn get_paused_rfid_job(
        &self,
        job_id: &str,
    ) -> Result<Option<PausedRfidJobSummary>, EdgeError> {
        self.get_paused_rfid_job_with_continuation(job_id)
            .map(|opt| opt.map(|(summary, _, _)| summary))
    }

    /// Reads one persisted paused RFID job together with its continuation snapshot.
    pub(crate) fn get_paused_rfid_job_with_continuation(
        &self,
        job_id: &str,
    ) -> Result<Option<(PausedRfidJobSummary, bool, String)>, EdgeError> {
        let jid = job_id.to_owned();
        let row = self.run_read(move |conn| {
            let sql =
                format!("SELECT {PAUSED_JOB_COLUMNS} FROM rfid_paused_jobs WHERE job_id = ?1");
            conn.query_row(&sql, params![jid], read_paused_job_row)
                .optional()
                .map_err(|err| map_rfid_sqlite_err("failed to read paused RFID job", &err))
        })?;
        row.map(decode_paused_job_row).transpose()
    }

    /// Lists all persisted paused RFID jobs, optionally filtered by printer pool.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt columns.
    pub fn list_paused_rfid_jobs(
        &self,
        pool_id: Option<&str>,
    ) -> Result<Vec<PausedRfidJobSummary>, EdgeError> {
        let pool_filter = pool_id.map(ToOwned::to_owned);
        let rows = self.run_read(move |conn| {
            if let Some(pid) = pool_filter {
                let sql = format!(
                    "SELECT {PAUSED_JOB_COLUMNS} FROM rfid_paused_jobs
                     WHERE pool_id = ?1 ORDER BY paused_at ASC, job_id ASC"
                );
                let mut stmt = conn.prepare(&sql).map_err(|err| {
                    map_rfid_sqlite_err("failed to prepare filtered paused RFID jobs", &err)
                })?;
                stmt.query_map(params![pid], read_paused_job_row)
                    .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                    .map_err(|err| {
                        map_rfid_sqlite_err("failed to list filtered paused RFID jobs", &err)
                    })
            } else {
                let sql = format!(
                    "SELECT {PAUSED_JOB_COLUMNS} FROM rfid_paused_jobs
                     ORDER BY paused_at ASC, job_id ASC"
                );
                let mut stmt = conn.prepare(&sql).map_err(|err| {
                    map_rfid_sqlite_err("failed to prepare paused RFID jobs list", &err)
                })?;
                stmt.query_map([], read_paused_job_row)
                    .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                    .map_err(|err| map_rfid_sqlite_err("failed to list paused RFID jobs", &err))
            }
        })?;
        rows.into_iter()
            .map(|raw| decode_paused_job_row(raw).map(|(summary, _, _)| summary))
            .collect()
    }

    /// Deletes a persisted paused RFID job row once resumed or cancelled.
    ///
    /// Returns `true` if a row existed and was deleted.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ServiceUnavailable`] if rejected by an HA mutation guard,
    /// or [`EdgeError::Storage`] on SQLite failure.
    pub fn delete_paused_rfid_job(&self, job_id: &str) -> Result<bool, EdgeError> {
        let jid = job_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, _, _, _, _| {
            let mutation = config_mutation("rfid_paused_jobs", &jid);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_rfid_sqlite_err("failed to begin paused RFID job delete tx", &err)
                })?;
            let deleted = tx
                .execute(
                    "DELETE FROM rfid_paused_jobs WHERE job_id = ?1",
                    params![jid],
                )
                .map_err(|err| map_rfid_sqlite_err("failed to delete paused RFID job", &err))?;
            hook.before_mutation(&mutation)?;
            tx.commit().map_err(|err| {
                map_rfid_sqlite_err("failed to commit paused RFID job delete", &err)
            })?;
            hook.after_mutation(&mutation);
            Ok(deleted > 0)
        })
    }
}
