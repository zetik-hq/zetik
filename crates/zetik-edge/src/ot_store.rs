//! SQLite persistence of OT Bridge profiles, vision cameras, escalation policies and coders.
//!
//! Inline coders are `printer_endpoints` rows whose protocol starts with
//! [`CODER_PROTOCOL_PREFIX`](crate::ot::CODER_PROTOCOL_PREFIX).

// Rust guideline compliant 2026-12-14

use std::num::NonZeroU8;

use rusqlite::{OptionalExtension as _, Row, TransactionBehavior, params};

use crate::auth::generate_id;
use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::models::{CreatePrinterEndpointInput, PrinterEndpointRecord};
use crate::ot::{
    CreateOtVisionCameraInput, OtEscalationPolicyRecord, OtIdempotencyStateRecord,
    OtPlcProfileInput, OtPlcProfileRecord, OtVisionCameraRecord, UpsertOtIdempotencyStateInput,
    VisionEscalationPolicy, is_coder_protocol,
};
use crate::ports::DomainMutation;
use crate::store::EdgeStore;

const PROFILE_COLUMNS: &str =
    "id, line_id, protocol, endpoint_url, pool_id, profile_json, enabled, created_at, updated_at";

const CAMERA_COLUMNS: &str =
    "id, line_id, name, vendor, host, port, printer_endpoint_id, enabled, created_at, updated_at";

/// Maps a constraint violation to [`EdgeError::Conflict`], anything else to storage.
fn map_ot_sqlite_err(context: &str, err: &rusqlite::Error) -> EdgeError {
    if let rusqlite::Error::SqliteFailure(code, _) = err
        && code.code == rusqlite::ErrorCode::ConstraintViolation
    {
        return EdgeError::Conflict(format!("{context}: {err}"));
    }
    EdgeError::Storage(format!("{context}: {err}"))
}

/// Raw profile row, decoded outside the `rusqlite` closure.
type ProfileRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    bool,
    String,
    String,
);

fn read_profile_row(row: &Row<'_>) -> rusqlite::Result<ProfileRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
    ))
}

fn decode_profile(row: ProfileRow) -> Result<OtPlcProfileRecord, EdgeError> {
    let (id, line_id, protocol, endpoint_url, pool_id, json, enabled, created_at, updated_at) = row;
    let profile = serde_json::from_str(&json).map_err(|err| {
        EdgeError::Storage(format!("corrupt profile_json for line `{line_id}`: {err}"))
    })?;
    Ok(OtPlcProfileRecord {
        id,
        line_id,
        protocol: protocol.parse()?,
        endpoint_url,
        pool_id,
        profile,
        enabled,
        created_at,
        updated_at,
    })
}

/// Raw camera row, decoded outside the `rusqlite` closure.
type CameraRow = (
    String,
    String,
    String,
    String,
    String,
    i64,
    Option<String>,
    bool,
    String,
    String,
);

fn read_camera_row(row: &Row<'_>) -> rusqlite::Result<CameraRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
    ))
}

fn decode_camera(row: CameraRow) -> Result<OtVisionCameraRecord, EdgeError> {
    let (id, line_id, name, vendor, host, port, printer, enabled, created_at, updated_at) = row;
    Ok(OtVisionCameraRecord {
        id,
        line_id,
        name,
        vendor: vendor.parse()?,
        host,
        port: u16::try_from(port)
            .map_err(|_| EdgeError::Storage(format!("camera port {port} out of range")))?,
        printer_endpoint_id: printer,
        enabled,
        created_at,
        updated_at,
    })
}

fn config_mutation(kind: &str, id: &str) -> DomainMutation {
    DomainMutation::ConfigUpdated {
        resource_kind: kind.to_owned(),
        resource_id: id.to_owned(),
    }
}

impl EdgeStore {
    /// Lists every PLC Handshake Profile, ordered by line.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or a corrupt profile.
    pub fn list_ot_plc_profiles(&self) -> Result<Vec<OtPlcProfileRecord>, EdgeError> {
        let rows = self.run_read(|conn| {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT {PROFILE_COLUMNS} FROM ot_plc_handshake_profiles ORDER BY line_id"
                ))
                .map_err(|err| map_ot_sqlite_err("failed to prepare OT profile list", &err))?;
            stmt.query_map([], read_profile_row)
                .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                .map_err(|err| map_ot_sqlite_err("failed to list OT profiles", &err))
        })?;
        rows.into_iter().map(decode_profile).collect()
    }

    /// Returns the PLC Handshake Profile of a line, if one exists.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or a corrupt profile.
    pub fn get_ot_plc_profile(
        &self,
        line_id: &str,
    ) -> Result<Option<OtPlcProfileRecord>, EdgeError> {
        let line = line_id.to_owned();
        let row = self.run_read(move |conn| {
            conn.query_row(
                &format!(
                    "SELECT {PROFILE_COLUMNS} FROM ot_plc_handshake_profiles WHERE line_id = ?1"
                ),
                params![line],
                read_profile_row,
            )
            .optional()
            .map_err(|err| map_ot_sqlite_err("failed to read OT profile", &err))
        })?;
        row.map(decode_profile).transpose()
    }

    /// Creates the PLC Handshake Profile of a new line.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on an invalid profile and
    /// [`EdgeError::Conflict`] when the line already has one or the pool is unknown.
    pub fn create_ot_plc_profile(
        &self,
        input: OtPlcProfileInput,
    ) -> Result<OtPlcProfileRecord, EdgeError> {
        input.validate()?;
        let json = serde_json::to_string(&input.profile)
            .map_err(|err| EdgeError::Internal(format!("profile serialization: {err}")))?;
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let id = generate_id("otp")?;
            let now = format_unix_ms_rfc3339(now_ms);
            let mutation = config_mutation("ot_plc_profile", &input.profile.line_id);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_ot_sqlite_err("failed to begin OT profile tx", &err))?;
            tx.execute(
                "INSERT INTO ot_plc_handshake_profiles
                    (id, line_id, protocol, endpoint_url, pool_id, profile_json, enabled,
                     created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                params![
                    id,
                    input.profile.line_id,
                    input.profile.protocol.as_str(),
                    input.endpoint_url,
                    input.pool_id,
                    json,
                    input.enabled,
                    now
                ],
            )
            .map_err(|err| map_ot_sqlite_err("failed to insert OT profile", &err))?;
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_ot_sqlite_err("failed to commit OT profile", &err))?;
            hook.after_mutation(&mutation);
            Ok(OtPlcProfileRecord {
                id,
                line_id: input.profile.line_id.clone(),
                protocol: input.profile.protocol,
                endpoint_url: input.endpoint_url,
                pool_id: input.pool_id,
                profile: input.profile,
                enabled: input.enabled,
                created_at: now.clone(),
                updated_at: now,
            })
        })
    }

    /// Replaces the PLC Handshake Profile of an existing line.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on an invalid profile or a line mismatch,
    /// and [`EdgeError::NotFound`] when the line has no profile.
    pub fn update_ot_plc_profile(
        &self,
        line_id: &str,
        input: OtPlcProfileInput,
    ) -> Result<OtPlcProfileRecord, EdgeError> {
        input.validate()?;
        if input.profile.line_id != line_id {
            return Err(EdgeError::BadRequest(
                "profile.line_id must match the line in the path".to_owned(),
            ));
        }
        let json = serde_json::to_string(&input.profile)
            .map_err(|err| EdgeError::Internal(format!("profile serialization: {err}")))?;
        let hook = self.mutation_hook();
        let line = line_id.to_owned();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now = format_unix_ms_rfc3339(now_ms);
            let mutation = config_mutation("ot_plc_profile", &line);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_ot_sqlite_err("failed to begin OT profile tx", &err))?;
            let changed = tx
                .execute(
                    "UPDATE ot_plc_handshake_profiles
                     SET protocol = ?2, endpoint_url = ?3, pool_id = ?4, profile_json = ?5,
                         enabled = ?6, updated_at = ?7
                     WHERE line_id = ?1",
                    params![
                        line,
                        input.profile.protocol.as_str(),
                        input.endpoint_url,
                        input.pool_id,
                        json,
                        input.enabled,
                        now
                    ],
                )
                .map_err(|err| map_ot_sqlite_err("failed to update OT profile", &err))?;
            if changed == 0 {
                return Err(EdgeError::NotFound(format!(
                    "OT line `{line}` has no handshake profile"
                )));
            }
            let row = tx
                .query_row(
                    &format!(
                        "SELECT {PROFILE_COLUMNS} FROM ot_plc_handshake_profiles WHERE line_id = ?1"
                    ),
                    params![line],
                    read_profile_row,
                )
                .map_err(|err| map_ot_sqlite_err("failed to reread OT profile", &err))?;
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_ot_sqlite_err("failed to commit OT profile", &err))?;
            hook.after_mutation(&mutation);
            decode_profile(row)
        })
    }

    /// Deletes the PLC Handshake Profile of a line.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] when the line has no profile.
    pub fn delete_ot_plc_profile(&self, line_id: &str) -> Result<(), EdgeError> {
        self.delete_ot_row(
            "DELETE FROM ot_plc_handshake_profiles WHERE line_id = ?1",
            "ot_plc_profile",
            line_id,
        )
    }

    /// Lists vision cameras, optionally only those of one line.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure.
    pub fn list_ot_vision_cameras(
        &self,
        line_id: Option<&str>,
    ) -> Result<Vec<OtVisionCameraRecord>, EdgeError> {
        let line = line_id.map(ToOwned::to_owned);
        let rows = self.run_read(move |conn| {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT {CAMERA_COLUMNS} FROM ot_vision_camera_endpoints
                     WHERE ?1 IS NULL OR line_id = ?1 ORDER BY line_id, name"
                ))
                .map_err(|err| map_ot_sqlite_err("failed to prepare camera list", &err))?;
            stmt.query_map(params![line], read_camera_row)
                .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                .map_err(|err| map_ot_sqlite_err("failed to list cameras", &err))
        })?;
        rows.into_iter().map(decode_camera).collect()
    }

    /// Registers a vision camera on a line.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid fields and [`EdgeError::Conflict`]
    /// on a duplicate name or an unknown printer endpoint.
    pub fn create_ot_vision_camera(
        &self,
        input: CreateOtVisionCameraInput,
    ) -> Result<OtVisionCameraRecord, EdgeError> {
        input.validate()?;
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let id = match input.id {
                Some(explicit) if !explicit.trim().is_empty() => explicit,
                _ => generate_id("cam")?,
            };
            let now = format_unix_ms_rfc3339(now_ms);
            let mutation = config_mutation("ot_vision_camera", &id);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_ot_sqlite_err("failed to begin camera tx", &err))?;
            tx.execute(
                "INSERT INTO ot_vision_camera_endpoints
                    (id, line_id, name, vendor, host, port, printer_endpoint_id, enabled,
                     created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![
                    id,
                    input.line_id,
                    input.name,
                    input.vendor.as_str(),
                    input.host,
                    i64::from(input.port),
                    input.printer_endpoint_id,
                    input.enabled,
                    now
                ],
            )
            .map_err(|err| map_ot_sqlite_err("failed to insert camera", &err))?;
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_ot_sqlite_err("failed to commit camera", &err))?;
            hook.after_mutation(&mutation);
            Ok(OtVisionCameraRecord {
                id,
                line_id: input.line_id,
                name: input.name,
                vendor: input.vendor,
                host: input.host,
                port: input.port,
                printer_endpoint_id: input.printer_endpoint_id,
                enabled: input.enabled,
                created_at: now.clone(),
                updated_at: now,
            })
        })
    }

    /// Deletes a vision camera.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] when no camera has this identifier.
    pub fn delete_ot_vision_camera(&self, camera_id: &str) -> Result<(), EdgeError> {
        self.delete_ot_row(
            "DELETE FROM ot_vision_camera_endpoints WHERE id = ?1",
            "ot_vision_camera",
            camera_id,
        )
    }

    /// Returns the escalation policy of a line, or the default when none is stored.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or a corrupt row.
    pub fn get_ot_escalation_policy(
        &self,
        line_id: &str,
    ) -> Result<OtEscalationPolicyRecord, EdgeError> {
        let line = line_id.to_owned();
        let row: Option<(String, bool, i64, String)> = self.run_read(move |conn| {
            conn.query_row(
                "SELECT grade_c_action, diverter_enabled, failover_after_consecutive_failures,
                        updated_at
                 FROM ot_vision_escalation_policies WHERE line_id = ?1",
                params![line],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|err| map_ot_sqlite_err("failed to read escalation policy", &err))
        })?;
        let Some((action, diverter, threshold, updated_at)) = row else {
            return Ok(OtEscalationPolicyRecord {
                line_id: line_id.to_owned(),
                policy: VisionEscalationPolicy::default(),
                updated_at: None,
            });
        };
        let threshold = u8::try_from(threshold)
            .ok()
            .and_then(NonZeroU8::new)
            .ok_or_else(|| {
                EdgeError::Storage(format!("escalation threshold {threshold} out of range"))
            })?;
        Ok(OtEscalationPolicyRecord {
            line_id: line_id.to_owned(),
            policy: VisionEscalationPolicy {
                grade_c_action: action.parse()?,
                diverter_enabled: diverter,
                failover_after_consecutive_failures: threshold,
            },
            updated_at: Some(updated_at),
        })
    }

    /// Stores the escalation policy of a line, replacing any previous one.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on an invalid line identifier.
    pub fn put_ot_escalation_policy(
        &self,
        line_id: &str,
        policy: VisionEscalationPolicy,
    ) -> Result<OtEscalationPolicyRecord, EdgeError> {
        crate::ot::check_line_id(line_id)?;
        let hook = self.mutation_hook();
        let line = line_id.to_owned();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now = format_unix_ms_rfc3339(now_ms);
            let mutation = config_mutation("ot_escalation_policy", &line);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_ot_sqlite_err("failed to begin policy tx", &err))?;
            tx.execute(
                "INSERT INTO ot_vision_escalation_policies
                    (line_id, grade_c_action, diverter_enabled,
                     failover_after_consecutive_failures, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?5)
                 ON CONFLICT(line_id) DO UPDATE SET
                    grade_c_action = excluded.grade_c_action,
                    diverter_enabled = excluded.diverter_enabled,
                    failover_after_consecutive_failures =
                        excluded.failover_after_consecutive_failures,
                    updated_at = excluded.updated_at",
                params![
                    line,
                    policy.grade_c_action.as_str(),
                    policy.diverter_enabled,
                    i64::from(policy.failover_after_consecutive_failures.get()),
                    now
                ],
            )
            .map_err(|err| map_ot_sqlite_err("failed to store escalation policy", &err))?;
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_ot_sqlite_err("failed to commit escalation policy", &err))?;
            hook.after_mutation(&mutation);
            Ok(OtEscalationPolicyRecord {
                line_id: line,
                policy,
                updated_at: Some(now),
            })
        })
    }

    /// Lists every inline coder endpoint.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure.
    pub fn list_coder_endpoints(&self) -> Result<Vec<PrinterEndpointRecord>, EdgeError> {
        Ok(self
            .list_printer_endpoints(None)?
            .into_iter()
            .filter(|ep| is_coder_protocol(&ep.protocol))
            .collect())
    }

    /// Registers an inline coder endpoint in a pool.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when the protocol is not a `CODER_*` one
    /// or the host is not an IP address.
    pub fn create_coder_endpoint(
        &self,
        input: CreatePrinterEndpointInput,
    ) -> Result<PrinterEndpointRecord, EdgeError> {
        if !is_coder_protocol(&input.protocol) {
            return Err(EdgeError::BadRequest(
                "coder protocol must be CODER_DOMINO, CODER_MARKEM or CODER_VIDEOJET".to_owned(),
            ));
        }
        self.create_printer_endpoint(input)
    }

    /// Deletes an inline coder endpoint no print job or camera references.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] when no coder has this identifier and
    /// [`EdgeError::Conflict`] while a job or camera references it.
    pub fn delete_coder_endpoint(&self, endpoint_id: &str) -> Result<(), EdgeError> {
        self.delete_ot_row(
            "DELETE FROM printer_endpoints WHERE id = ?1 AND protocol LIKE 'CODER\\_%' ESCAPE '\\'",
            "coder_endpoint",
            endpoint_id,
        )
    }

    /// Deletes the single row `sql` selects by `id`, or reports it missing.
    fn delete_ot_row(
        &self,
        sql: &'static str,
        kind: &'static str,
        id: &str,
    ) -> Result<(), EdgeError> {
        let hook = self.mutation_hook();
        let key = id.to_owned();
        self.run_write(move |conn, _, _, _, _, _| {
            let mutation = config_mutation(kind, &key);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_ot_sqlite_err("failed to begin OT delete tx", &err))?;
            let removed = tx
                .execute(sql, params![key])
                .map_err(|err| map_ot_sqlite_err("failed to delete OT row", &err))?;
            if removed == 0 {
                return Err(EdgeError::NotFound(format!("{kind} `{key}` not found")));
            }
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_ot_sqlite_err("failed to commit OT delete", &err))?;
            hook.after_mutation(&mutation);
            Ok(())
        })
    }

    /// Reads the persisted OT idempotency replay state for `line_id`, if any.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt integer fields.
    pub fn get_ot_idempotency_state(
        &self,
        line_id: &str,
    ) -> Result<Option<OtIdempotencyStateRecord>, EdgeError> {
        let line = line_id.to_owned();
        let row = self.run_read(move |conn| {
            conn.query_row(
                "SELECT line_id, session_epoch, last_trigger_seq, pending_trigger_seq,
                        last_outcome_json, updated_at
                 FROM ot_idempotency_state WHERE line_id = ?1",
                params![line],
                read_idempotency_row,
            )
            .optional()
            .map_err(|err| map_ot_sqlite_err("failed to read OT idempotency state", &err))
        })?;
        row.map(decode_idempotency_row).transpose()
    }

    /// Lists all persisted OT idempotency replay state rows ordered by `line_id`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt integer fields.
    pub fn list_ot_idempotency_states(&self) -> Result<Vec<OtIdempotencyStateRecord>, EdgeError> {
        let rows = self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT line_id, session_epoch, last_trigger_seq, pending_trigger_seq,
                            last_outcome_json, updated_at
                     FROM ot_idempotency_state ORDER BY line_id",
                )
                .map_err(|err| {
                    map_ot_sqlite_err("failed to prepare OT idempotency state list", &err)
                })?;
            stmt.query_map([], read_idempotency_row)
                .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                .map_err(|err| map_ot_sqlite_err("failed to list OT idempotency states", &err))
        })?;
        rows.into_iter().map(decode_idempotency_row).collect()
    }

    /// Atomically persists per-line OT idempotency replay state.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid input, [`EdgeError::ServiceUnavailable`]
    /// if rejected by an HA mutation guard, or [`EdgeError::Storage`] on SQLite failure.
    pub fn upsert_ot_idempotency_state(
        &self,
        input: UpsertOtIdempotencyStateInput,
    ) -> Result<OtIdempotencyStateRecord, EdgeError> {
        input.validate()?;
        let epoch = i64::try_from(input.session_epoch)
            .map_err(|_| EdgeError::BadRequest("session_epoch out of range".to_owned()))?;
        let last_seq = input
            .last_trigger_seq
            .map(|seq| {
                i64::try_from(seq)
                    .map_err(|_| EdgeError::BadRequest("last_trigger_seq out of range".to_owned()))
            })
            .transpose()?;
        let pending_seq = input
            .pending_trigger_seq
            .map(|seq| {
                i64::try_from(seq).map_err(|_| {
                    EdgeError::BadRequest("pending_trigger_seq out of range".to_owned())
                })
            })
            .transpose()?;
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now = format_unix_ms_rfc3339(now_ms);
            let mutation = config_mutation("ot_idempotency_state", &input.line_id);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_ot_sqlite_err("failed to begin OT idempotency tx", &err))?;
            tx.execute(
                "INSERT INTO ot_idempotency_state
                    (line_id, session_epoch, last_trigger_seq, pending_trigger_seq,
                     last_outcome_json, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(line_id) DO UPDATE SET
                    session_epoch = excluded.session_epoch,
                    last_trigger_seq = excluded.last_trigger_seq,
                    pending_trigger_seq = excluded.pending_trigger_seq,
                    last_outcome_json = excluded.last_outcome_json,
                    updated_at = excluded.updated_at",
                params![
                    input.line_id,
                    epoch,
                    last_seq,
                    pending_seq,
                    input.last_outcome_json,
                    now
                ],
            )
            .map_err(|err| map_ot_sqlite_err("failed to upsert OT idempotency state", &err))?;
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_ot_sqlite_err("failed to commit OT idempotency state", &err))?;
            hook.after_mutation(&mutation);
            Ok(OtIdempotencyStateRecord {
                line_id: input.line_id,
                session_epoch: input.session_epoch,
                last_trigger_seq: input.last_trigger_seq,
                pending_trigger_seq: input.pending_trigger_seq,
                last_outcome_json: input.last_outcome_json,
                updated_at: now,
            })
        })
    }
}

/// Raw `ot_idempotency_state` row, decoded outside the `rusqlite` closure.
type IdempotencyRow = (
    String,
    i64,
    Option<i64>,
    Option<i64>,
    Option<String>,
    String,
);

fn read_idempotency_row(row: &Row<'_>) -> rusqlite::Result<IdempotencyRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
    ))
}

fn decode_idempotency_row(row: IdempotencyRow) -> Result<OtIdempotencyStateRecord, EdgeError> {
    let (line_id, epoch, last_seq, pending_seq, last_outcome_json, updated_at) = row;
    let session_epoch = u64::try_from(epoch).map_err(|_| {
        EdgeError::Storage(format!(
            "negative session_epoch {epoch} for line `{line_id}`"
        ))
    })?;
    let last_trigger_seq = last_seq
        .map(|seq| {
            u64::try_from(seq).map_err(|_| {
                EdgeError::Storage(format!(
                    "negative last_trigger_seq {seq} for line `{line_id}`"
                ))
            })
        })
        .transpose()?;
    let pending_trigger_seq = pending_seq
        .map(|seq| {
            u64::try_from(seq).map_err(|_| {
                EdgeError::Storage(format!(
                    "negative pending_trigger_seq {seq} for line `{line_id}`"
                ))
            })
        })
        .transpose()?;
    Ok(OtIdempotencyStateRecord {
        line_id,
        session_epoch,
        last_trigger_seq,
        pending_trigger_seq,
        last_outcome_json,
        updated_at,
    })
}
