//! Controlled Reprint storage, RBAC authorization, and REST handlers for Zetik Station.
//!
//! Persists exact original station print job snapshots (`template_commit_id` and
//! variables/SSCC), enforces operator role permissions and inline supervisor
//! badge/PIN overrides, applies optional `max_reprints_per_job` caps, and seals
//! `LABEL_REPRINTED` audit entries into `print_ledger`.

// Rust guideline compliant 2026-10-09

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

use std::fmt::{Debug, Formatter};

use axum::extract::{Path, Query, State};
use axum::http::header::COOKIE;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{OptionalExtension as _, Row, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use zetik_spool::PayloadFormat;

use crate::auth::{ApiKeyScope, extract_station_session_cookie, generate_id};
use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::ledger::LABEL_REPRINTED_EVENT_TYPE;
use crate::print_pipeline::{
    DEFAULT_LABEL_GAP_UM, DEFAULT_LABEL_HEIGHT_UM, PrintAuditMetadata, PrintInput, PrintRequest,
};
use crate::server::{ApiResult, EdgeServer};
use crate::station::{StationOperatorPublic, StationOperatorRole, StationProfileRecord};
use crate::station_routes::authenticate_supervisor_override;
use crate::store::EdgeStore;

/// Default number of recent station jobs returned when no limit is specified.
///
/// Sized for gloved touch selection on 1024x768 shop-floor kiosks without scrolling fatigue.
const DEFAULT_RECENT_JOBS_LIMIT: usize = 20;

/// Hard upper bound for recent station job list queries.
///
/// Prevents unbounded SQLite reads on high-volume packaging lines.
const MAX_RECENT_JOBS_LIMIT: usize = 100;

/// Canonical reason code requiring a non-empty free-text operator note.
const OTHER_REPRINT_REASON: &str = "OTHER";

/// Persisted snapshot of an original Zetik Station print job for exact reprinting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationPrintJobRecord {
    /// Original print job identifier in `print_jobs`.
    pub job_id: String,
    /// Owning Zetik Station profile identifier.
    pub station_id: String,
    /// Printer pool identifier used for the original dispatch.
    pub pool_id: String,
    /// Exact immutable template commit identifier used originally.
    pub template_commit_id: Option<String>,
    /// Exact JSON variables (including any SSCC or weight) dispatched originally.
    pub variables: serde_json::Value,
    /// Original label quantity dispatched.
    pub quantity: u32,
    /// Optional Work Order identifier active at original print time.
    pub work_order_id: Option<String>,
    /// Optional Work Order (OF) barcode number active at original print time.
    pub of_number: Option<String>,
    /// Optional product SKU active at original print time.
    pub sku: Option<String>,
    /// Optional locked production lot active at original print time.
    pub locked_lot: Option<String>,
    /// Optional operator identifier who triggered the original print.
    pub operator_id: Option<String>,
    /// Number of authorized controlled reprints issued for this original job.
    pub reprint_count: i64,
    /// UTC RFC 3339 timestamp when the original job was recorded.
    pub created_at: String,
    /// UTC RFC 3339 timestamp when the reprint counter was last updated.
    pub updated_at: String,
}

/// Recent station print job summary returned to the kiosk Controlled Reprint modal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationPrintJobSummary {
    /// Original print job identifier.
    pub job_id: String,
    /// Owning Zetik Station profile identifier.
    pub station_id: String,
    /// Printer pool identifier.
    pub pool_id: String,
    /// Immutable template commit identifier used originally.
    pub template_commit_id: Option<String>,
    /// Original label quantity dispatched.
    pub quantity: u32,
    /// Optional Work Order identifier.
    pub work_order_id: Option<String>,
    /// Optional Work Order (OF) number.
    pub of_number: Option<String>,
    /// Optional product SKU.
    pub sku: Option<String>,
    /// Optional locked production lot.
    pub locked_lot: Option<String>,
    /// Optional GS1 SSCC captured in the original job variables.
    pub sscc: Option<String>,
    /// Optional operator identifier who originally printed the job.
    pub operator_id: Option<String>,
    /// Number of reprints already executed for this original job.
    pub reprint_count: i64,
    /// Optional maximum reprints allowed per original job on this station.
    pub max_reprints_per_job: Option<i64>,
    /// UTC RFC 3339 timestamp when the original job was printed.
    pub created_at: String,
}

/// Request payload for executing a Controlled Reprint on a Zetik Station.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlledReprintRequest {
    /// Original station print job identifier to re-dispatch identically.
    pub original_job_id: String,
    /// Canonical reprint reason code from the station's configured catalog.
    pub reason: String,
    /// Optional free-text note (mandatory and non-empty when `reason` is `"OTHER"`).
    #[serde(default)]
    pub note: Option<String>,
    /// Optional inline `SUPERVISOR` badge scan for standard `OPERATOR` override.
    #[serde(default)]
    pub supervisor_badge: Option<String>,
    /// Optional inline `SUPERVISOR` keypad PIN for standard `OPERATOR` override.
    #[serde(default)]
    pub supervisor_pin: Option<String>,
    /// Optional supervisor operator identifier disambiguating a shared PIN.
    #[serde(default)]
    pub supervisor_operator_id: Option<String>,
    /// Optional caller-supplied idempotency key for network retry safety.
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

impl Debug for ControlledReprintRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ControlledReprintRequest")
            .field("original_job_id", &self.original_job_id)
            .field("reason", &self.reason)
            .field("note", &self.note)
            .field(
                "supervisor_badge",
                &self.supervisor_badge.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "supervisor_pin",
                &self.supervisor_pin.as_ref().map(|_| "[REDACTED]"),
            )
            .field("supervisor_operator_id", &self.supervisor_operator_id)
            .field("idempotency_key", &self.idempotency_key)
            .finish()
    }
}

/// Response returned after an authorized Controlled Reprint is dispatched and sealed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlledReprintResponse {
    /// Newly created reprint print job identifier.
    pub job_id: String,
    /// Original station print job identifier that was re-dispatched.
    pub original_job_id: String,
    /// Final print job status (`"COMPLETED"`).
    pub status: String,
    /// `true` when satisfied by idempotency replay without re-printing.
    pub deduplicated: bool,
    /// Total number of labels re-dispatched.
    pub total_labels: usize,
    /// Updated cumulative reprint count for `original_job_id`.
    pub reprint_count: i64,
    /// Optional station cap on reprints per original job.
    pub max_reprints_per_job: Option<i64>,
    /// Canonical reprint reason recorded in `print_ledger`.
    pub reprint_reason: String,
    /// Optional free-text note recorded in `print_ledger`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reprint_note: Option<String>,
    /// Operator identifier who requested the controlled reprint.
    pub reprint_operator: String,
    /// Optional supervisor identifier who approved an inline override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approver_operator: Option<String>,
    /// Cryptographic `SHA-512` ledger reference for the `LABEL_REPRINTED` entry.
    pub ledger_ref: Option<String>,
}

/// Input parameters for recording a new original station print job snapshot.
pub(crate) struct RecordStationPrintJobInput {
    pub(crate) job_id: String,
    pub(crate) station_id: String,
    pub(crate) pool_id: String,
    pub(crate) template_commit_id: Option<String>,
    pub(crate) variables: serde_json::Value,
    pub(crate) quantity: u32,
    pub(crate) work_order_id: Option<String>,
    pub(crate) of_number: Option<String>,
    pub(crate) sku: Option<String>,
    pub(crate) locked_lot: Option<String>,
    pub(crate) operator_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RecentJobsQuery {
    #[serde(default = "default_recent_jobs_limit")]
    limit: usize,
}

const fn default_recent_jobs_limit() -> usize {
    DEFAULT_RECENT_JOBS_LIMIT
}

fn map_reprint_sqlite_err(context: &str, err: &rusqlite::Error) -> EdgeError {
    EdgeError::Storage(format!("{context}: {err}"))
}

fn row_to_station_print_job(row: &Row<'_>) -> Result<StationPrintJobRecord, EdgeError> {
    let vars_raw: String = row
        .get(4)
        .map_err(|err| map_reprint_sqlite_err("read station job variables_json", &err))?;
    let variables: serde_json::Value = serde_json::from_str(&vars_raw)
        .map_err(|err| EdgeError::Storage(format!("corrupt station job variables_json: {err}")))?;
    let qty_i64: i64 = row
        .get(5)
        .map_err(|err| map_reprint_sqlite_err("read station job quantity", &err))?;
    let quantity = u32::try_from(qty_i64).unwrap_or(1);

    Ok(StationPrintJobRecord {
        job_id: row
            .get(0)
            .map_err(|err| map_reprint_sqlite_err("read station job_id", &err))?,
        station_id: row
            .get(1)
            .map_err(|err| map_reprint_sqlite_err("read station_id", &err))?,
        pool_id: row
            .get(2)
            .map_err(|err| map_reprint_sqlite_err("read pool_id", &err))?,
        template_commit_id: row
            .get(3)
            .map_err(|err| map_reprint_sqlite_err("read template_commit_id", &err))?,
        variables,
        quantity,
        work_order_id: row
            .get(6)
            .map_err(|err| map_reprint_sqlite_err("read work_order_id", &err))?,
        of_number: row
            .get(7)
            .map_err(|err| map_reprint_sqlite_err("read of_number", &err))?,
        sku: row
            .get(8)
            .map_err(|err| map_reprint_sqlite_err("read sku", &err))?,
        locked_lot: row
            .get(9)
            .map_err(|err| map_reprint_sqlite_err("read locked_lot", &err))?,
        operator_id: row
            .get(10)
            .map_err(|err| map_reprint_sqlite_err("read operator_id", &err))?,
        reprint_count: row
            .get(11)
            .map_err(|err| map_reprint_sqlite_err("read reprint_count", &err))?,
        created_at: row
            .get(12)
            .map_err(|err| map_reprint_sqlite_err("read created_at", &err))?,
        updated_at: row
            .get(13)
            .map_err(|err| map_reprint_sqlite_err("read updated_at", &err))?,
    })
}

fn extract_sscc(variables: &serde_json::Value) -> Option<String> {
    variables
        .as_object()
        .and_then(|obj| obj.get("sscc"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

impl EdgeStore {
    /// Persists an original station print job snapshot for later controlled reprinting.
    pub(crate) fn record_station_print_job(
        &self,
        input: RecordStationPrintJobInput,
    ) -> Result<(), EdgeError> {
        let variables_json = serde_json::to_string(&input.variables)
            .map_err(|err| EdgeError::Storage(format!("serialize station job variables: {err}")))?;
        let quantity_i64 = i64::from(input.quantity.max(1));

        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_reprint_sqlite_err("begin record station job tx", &err))?;
            tx.execute(
                "INSERT INTO station_print_jobs (
                    job_id, station_id, pool_id, template_commit_id, variables_json,
                    quantity, work_order_id, of_number, sku, locked_lot, operator_id,
                    reprint_count, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12, ?12)",
                params![
                    input.job_id,
                    input.station_id,
                    input.pool_id,
                    input.template_commit_id,
                    variables_json,
                    quantity_i64,
                    input.work_order_id,
                    input.of_number,
                    input.sku,
                    input.locked_lot,
                    input.operator_id,
                    now,
                ],
            )
            .map_err(|err| map_reprint_sqlite_err("insert station_print_jobs", &err))?;
            tx.commit()
                .map_err(|err| map_reprint_sqlite_err("commit station_print_jobs", &err))?;
            Ok(())
        })
    }

    /// Returns a persisted original station print job snapshot by station and job ID.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_station_print_job(
        &self,
        station_id: &str,
        job_id: &str,
    ) -> Result<Option<StationPrintJobRecord>, EdgeError> {
        let station_id_owned = station_id.to_owned();
        let job_id_owned = job_id.to_owned();
        self.run_read(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT job_id, station_id, pool_id, template_commit_id, variables_json,
                            quantity, work_order_id, of_number, sku, locked_lot, operator_id,
                            reprint_count, created_at, updated_at
                     FROM station_print_jobs
                     WHERE station_id = ?1 AND job_id = ?2",
                )
                .map_err(|err| map_reprint_sqlite_err("prepare get_station_print_job", &err))?;
            let found = stmt
                .query_row(params![station_id_owned, job_id_owned], |row| {
                    Ok(row_to_station_print_job(row))
                })
                .optional()
                .map_err(|err| map_reprint_sqlite_err("query get_station_print_job", &err))?;
            match found {
                Some(Ok(rec)) => Ok(Some(rec)),
                Some(Err(err)) => Err(err),
                None => Ok(None),
            }
        })
    }

    /// Lists recent original print jobs for `station_id` ordered newest first.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_station_print_jobs(
        &self,
        station_id: &str,
        limit: usize,
        max_reprints_per_job: Option<i64>,
    ) -> Result<Vec<StationPrintJobSummary>, EdgeError> {
        let station_id_owned = station_id.to_owned();
        let bounded = i64::try_from(limit.clamp(1, MAX_RECENT_JOBS_LIMIT)).unwrap_or(20);
        self.run_read(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT job_id, station_id, pool_id, template_commit_id, variables_json,
                            quantity, work_order_id, of_number, sku, locked_lot, operator_id,
                            reprint_count, created_at, updated_at
                     FROM station_print_jobs
                     WHERE station_id = ?1
                     ORDER BY created_at DESC, rowid DESC
                     LIMIT ?2",
                )
                .map_err(|err| map_reprint_sqlite_err("prepare list_station_print_jobs", &err))?;
            let rows = stmt
                .query_map(params![station_id_owned, bounded], |row| {
                    Ok(row_to_station_print_job(row))
                })
                .map_err(|err| map_reprint_sqlite_err("query list_station_print_jobs", &err))?;
            let mut out = Vec::new();
            for item in rows {
                let rec = item
                    .map_err(|err| map_reprint_sqlite_err("read station print job row", &err))??;
                let sscc = extract_sscc(&rec.variables);
                out.push(StationPrintJobSummary {
                    job_id: rec.job_id,
                    station_id: rec.station_id,
                    pool_id: rec.pool_id,
                    template_commit_id: rec.template_commit_id,
                    quantity: rec.quantity,
                    work_order_id: rec.work_order_id,
                    of_number: rec.of_number,
                    sku: rec.sku,
                    locked_lot: rec.locked_lot,
                    sscc,
                    operator_id: rec.operator_id,
                    reprint_count: rec.reprint_count,
                    max_reprints_per_job,
                    created_at: rec.created_at,
                });
            }
            Ok(out)
        })
    }

    /// Atomically checks `max_reprints_per_job` and increments `reprint_count` by 1.
    ///
    /// Returns the updated `reprint_count` on success.
    pub(crate) fn reserve_station_job_reprint_slot(
        &self,
        station_id: &str,
        original_job_id: &str,
        max_reprints_per_job: Option<i64>,
    ) -> Result<i64, EdgeError> {
        let station_id_owned = station_id.to_owned();
        let job_id_owned = original_job_id.to_owned();
        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_reprint_sqlite_err("begin reserve reprint slot tx", &err))?;
            let current: Option<i64> = tx
                .query_row(
                    "SELECT reprint_count FROM station_print_jobs
                     WHERE station_id = ?1 AND job_id = ?2",
                    params![station_id_owned, job_id_owned],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|err| map_reprint_sqlite_err("read reprint_count", &err))?;

            let Some(count) = current else {
                return Err(EdgeError::NotFound(format!(
                    "original print job `{job_id_owned}` not found on station `{station_id_owned}`"
                )));
            };

            if let Some(cap) = max_reprints_per_job
                && (cap <= 0 || count >= cap)
            {
                return Err(EdgeError::Conflict(format!(
                    "reprint cap reached for job `{job_id_owned}` ({count}/{cap})"
                )));
            }

            let next_count = count.saturating_add(1);
            tx.execute(
                "UPDATE station_print_jobs
                 SET reprint_count = ?1, updated_at = ?2
                 WHERE station_id = ?3 AND job_id = ?4",
                params![next_count, now, station_id_owned, job_id_owned],
            )
            .map_err(|err| map_reprint_sqlite_err("increment reprint_count", &err))?;
            tx.commit()
                .map_err(|err| map_reprint_sqlite_err("commit reserve reprint slot tx", &err))?;
            Ok(next_count)
        })
    }

    /// Rolls back a reserved reprint slot if printer spooling fails or request deduplicates.
    pub(crate) fn release_station_job_reprint_slot(
        &self,
        station_id: &str,
        original_job_id: &str,
    ) -> Result<(), EdgeError> {
        let station_id_owned = station_id.to_owned();
        let job_id_owned = original_job_id.to_owned();
        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_reprint_sqlite_err("begin release reprint slot tx", &err))?;
            tx.execute(
                "UPDATE station_print_jobs
                 SET reprint_count = CASE WHEN reprint_count > 0 THEN reprint_count - 1 ELSE 0 END,
                     updated_at = ?1
                 WHERE station_id = ?2 AND job_id = ?3",
                params![now, station_id_owned, job_id_owned],
            )
            .map_err(|err| map_reprint_sqlite_err("decrement reprint_count", &err))?;
            tx.commit()
                .map_err(|err| map_reprint_sqlite_err("commit release reprint slot tx", &err))?;
            Ok(())
        })
    }
}

/// Attaches Zetik Station Controlled Reprint REST routes to the Axum router.
pub(crate) fn with_station_reprint_routes(router: Router<EdgeServer>) -> Router<EdgeServer> {
    router
        .route(
            "/api/v1/stations/{station_id}/jobs",
            get(list_station_jobs_handler),
        )
        .route(
            "/api/v1/stations/{station_id}/reprint",
            post(station_controlled_reprint_handler),
        )
}

async fn list_station_jobs_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    Query(query): Query<RecentJobsQuery>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<StationPrintJobSummary>>> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Station,
        ApiKeyScope::Supervise,
        ApiKeyScope::Admin,
    ])?;

    let Some(profile) = server.store().get_station_profile(&station_id)? else {
        return Err(EdgeError::NotFound(format!("station `{station_id}` not found")).into());
    };

    let jobs = server.store().list_station_print_jobs(
        &station_id,
        query.limit,
        profile.max_reprints_per_job,
    )?;
    Ok(Json(jobs))
}

fn resolve_requesting_operator(
    server: &EdgeServer,
    station_id: &str,
    headers: &HeaderMap,
    principal: &crate::auth::AuthPrincipal,
) -> Result<(String, StationOperatorRole), EdgeError> {
    if let Some(raw_token) = headers
        .get(COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(extract_station_session_cookie)
        && let Some(session) = server
            .station_manager()
            .validate_session(raw_token, server.now_unix_ms())
    {
        if session.station_id != station_id {
            return Err(EdgeError::Forbidden(format!(
                "station session is bound to `{}` and cannot reprint on `{station_id}`",
                session.station_id
            )));
        }
        return Ok((session.operator.id, session.operator.role));
    }

    if principal.scope.allows(ApiKeyScope::Admin) {
        return Ok((principal.actor_id.clone(), StationOperatorRole::Supervisor));
    }

    let runtime = server.station_manager().get_runtime(station_id);
    if let Some(StationOperatorPublic { id, role, .. }) = runtime.active_operator {
        return Ok((id, role));
    }

    Err(EdgeError::Unauthorized(
        "an active station operator session is required to execute controlled reprints".to_owned(),
    ))
}

fn authorize_reprint_actor(
    server: &EdgeServer,
    operator_role: StationOperatorRole,
    req: &ControlledReprintRequest,
) -> Result<Option<String>, EdgeError> {
    match operator_role {
        StationOperatorRole::OperatorReprint | StationOperatorRole::Supervisor => Ok(None),
        StationOperatorRole::Operator => {
            let supervisor = authenticate_supervisor_override(
                server,
                req.supervisor_badge.as_deref(),
                req.supervisor_pin.as_deref(),
                req.supervisor_operator_id.as_deref(),
                EdgeError::Forbidden(
                    "operator role `OPERATOR` requires inline SUPERVISOR badge or PIN override to reprint"
                        .to_owned(),
                ),
                |_| "override credentials must belong to an active SUPERVISOR".to_owned(),
            )?;

            Ok(Some(supervisor.id))
        }
    }
}

fn validate_reprint_reason_and_note(
    profile: &StationProfileRecord,
    raw_reason: &str,
    raw_note: Option<&str>,
) -> Result<(String, Option<String>), EdgeError> {
    let reason = raw_reason.trim().to_owned();
    if reason.is_empty() {
        return Err(EdgeError::BadRequest(
            "reprint `reason` must not be empty".to_owned(),
        ));
    }
    if !profile.reprint_reasons.iter().any(|r| r == &reason) {
        return Err(EdgeError::BadRequest(format!(
            "reprint reason `{reason}` is not configured for station `{}`",
            profile.id
        )));
    }
    let note = raw_note
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if reason == OTHER_REPRINT_REASON && note.is_none() {
        return Err(EdgeError::BadRequest(
            "reprint reason `OTHER` requires a non-empty `note`".to_owned(),
        ));
    }
    Ok((reason, note))
}

async fn station_controlled_reprint_handler(
    State(server): State<EdgeServer>,
    Path(station_id): Path<String>,
    headers: HeaderMap,
    Json(req): Json<ControlledReprintRequest>,
) -> ApiResult<(StatusCode, Json<ControlledReprintResponse>)> {
    let principal = server.authenticate_request(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Station, ApiKeyScope::Admin])?;

    let Some(profile) = server.store().get_station_profile(&station_id)? else {
        return Err(EdgeError::NotFound(format!("station `{station_id}` not found")).into());
    };

    let snapshot = server.build_station_state_snapshot(&station_id)?;
    if snapshot.match_verify_locked {
        return Err(EdgeError::Conflict(
            "station is locked by Match & Verify until supervisor unlock".to_owned(),
        )
        .into());
    }

    let (reprint_operator, operator_role) =
        resolve_requesting_operator(&server, &station_id, &headers, &principal)?;
    let approver_operator = authorize_reprint_actor(&server, operator_role, &req)?;

    let (reprint_reason, reprint_note) =
        validate_reprint_reason_and_note(&profile, &req.reason, req.note.as_deref())?;

    let original_job_id = req.original_job_id.trim().to_owned();
    if original_job_id.is_empty() {
        return Err(EdgeError::BadRequest("`original_job_id` must not be empty".to_owned()).into());
    }

    let Some(original_job) = server
        .store()
        .get_station_print_job(&station_id, &original_job_id)?
    else {
        return Err(EdgeError::NotFound(format!(
            "original print job `{original_job_id}` not found on station `{station_id}`"
        ))
        .into());
    };

    let next_reprint_count = server.store().reserve_station_job_reprint_slot(
        &station_id,
        &original_job_id,
        profile.max_reprints_per_job,
    )?;

    let idem_key = match req.idempotency_key {
        Some(ref key) if !key.trim().is_empty() => key.trim().to_owned(),
        _ => generate_id("streprint")?,
    };

    let reprint_req = build_station_reprint_request(
        original_job,
        idem_key,
        principal.actor_id,
        &station_id,
        &original_job_id,
        &reprint_reason,
        reprint_note.clone(),
        &reprint_operator,
        approver_operator.clone(),
    );
    let dispatch_result = server.print_pipeline().dispatch(reprint_req).await;

    let job_resp = match dispatch_result {
        Ok(ok) => ok,
        Err(err) => {
            let _ = server
                .store()
                .release_station_job_reprint_slot(&station_id, &original_job_id);
            return Err(err.into());
        }
    };
    let status = if job_resp.deduplicated {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };

    let effective_reprint_count = if job_resp.deduplicated {
        let _ = server
            .store()
            .release_station_job_reprint_slot(&station_id, &original_job_id);
        next_reprint_count.saturating_sub(1)
    } else {
        next_reprint_count
    };

    Ok((
        status,
        Json(ControlledReprintResponse {
            job_id: job_resp.job_id,
            original_job_id,
            status: job_resp.status,
            deduplicated: job_resp.deduplicated,
            total_labels: job_resp.total_labels,
            reprint_count: effective_reprint_count,
            max_reprints_per_job: profile.max_reprints_per_job,
            reprint_reason,
            reprint_note,
            reprint_operator,
            approver_operator,
            ledger_ref: job_resp.ledger_ref,
        }),
    ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal reprint request builder maps validated station audit fields into PrintRequest"
)]
fn build_station_reprint_request(
    original_job: StationPrintJobRecord,
    idempotency_key: String,
    actor_id: String,
    station_id: &str,
    original_job_id: &str,
    reprint_reason: &str,
    reprint_note: Option<String>,
    reprint_operator: &str,
    approver_operator: Option<String>,
) -> PrintRequest {
    PrintRequest {
        pool_id: original_job.pool_id,
        idempotency_key,
        input: PrintInput::Template {
            template_commit_id: original_job.template_commit_id,
            variables: original_job.variables,
            quantity: original_job.quantity,
        },
        format: PayloadFormat::Zpl2,
        height_um: DEFAULT_LABEL_HEIGHT_UM,
        gap_um: DEFAULT_LABEL_GAP_UM,
        source: "UI".to_owned(),
        actor_id,
        audit: PrintAuditMetadata {
            event_type: Some(LABEL_REPRINTED_EVENT_TYPE.to_owned()),
            station_id: Some(station_id.to_owned()),
            original_job_id: Some(original_job_id.to_owned()),
            reprint_reason: Some(reprint_reason.to_owned()),
            reprint_note,
            reprint_operator: Some(reprint_operator.to_owned()),
            approver_operator,
            scale: None,
        },
        fingerprint_tag: Some(format!("station-reprint|{station_id}|{original_job_id}")),
    }
}
