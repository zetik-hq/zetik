//! SQLite persistence for ERP Bridge connector profiles, mappings, subscriptions, and dedup.
//!
//! All tables are strictly non-secret; credentials are resolved outside SQLite from
//! environment variables or secret files via `secret_env_ref` and `client_state_ref`.

// Rust guideline compliant 2026-12-14

use rusqlite::{OptionalExtension as _, Row, TransactionBehavior, params};

use crate::auth::generate_id;
use crate::clock::format_unix_ms_rfc3339;
use crate::erp::{
    ErpConnectorProfileInput, ErpConnectorProfileRecord, ErpDedupRecord, ErpDedupReservation,
    ErpFieldMappingInput, ErpFieldMappingRecord, ErpFieldMappingRule, ErpSubscriptionStateInput,
    ErpSubscriptionStateRecord, MAX_ERP_DEDUP_KEY_LEN,
};
use crate::error::EdgeError;
use crate::ports::DomainMutation;
use crate::store::EdgeStore;

const PROFILE_COLUMNS: &str = "id, name, connector_kind, transport_mode, endpoint_url, callback_url, secret_env_ref, options_json, enabled, created_at, updated_at";
const MAPPING_COLUMNS: &str = "id, profile_id, document_type, template_commit_id, pool_id, rules_json, enabled, created_at, updated_at";
const SUBSCRIPTION_COLUMNS: &str = "id, profile_id, subscription_id, resource, notification_url, client_state_ref, expiration_date_time, last_renewed_at, last_renewal_status, last_error, created_at, updated_at";
const DEDUP_COLUMNS: &str = "profile_id, dedup_key, job_id, external_ref, created_at";

fn map_erp_sqlite_err(context: &str, err: &rusqlite::Error) -> EdgeError {
    if let rusqlite::Error::SqliteFailure(code, _) = err
        && code.code == rusqlite::ErrorCode::ConstraintViolation
    {
        return EdgeError::Conflict(format!("{context}: {err}"));
    }
    EdgeError::Storage(format!("{context}: {err}"))
}

fn config_mutation(kind: &str, id: &str) -> DomainMutation {
    DomainMutation::ConfigUpdated {
        resource_kind: kind.to_owned(),
        resource_id: id.to_owned(),
    }
}

type ProfileRow = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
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
        row.get(9)?,
        row.get(10)?,
    ))
}

fn decode_profile(row: ProfileRow) -> Result<ErpConnectorProfileRecord, EdgeError> {
    let (
        id,
        name,
        connector_kind,
        transport_mode,
        endpoint_url,
        callback_url,
        secret_env_ref,
        options_json,
        enabled,
        created_at,
        updated_at,
    ) = row;
    Ok(ErpConnectorProfileRecord {
        id,
        name,
        connector_kind: connector_kind.parse()?,
        transport_mode: transport_mode.parse()?,
        endpoint_url,
        callback_url,
        secret_env_ref,
        options_json,
        enabled,
        created_at,
        updated_at,
    })
}

type MappingRow = (
    String,
    String,
    String,
    Option<String>,
    String,
    String,
    bool,
    String,
    String,
);

fn read_mapping_row(row: &Row<'_>) -> rusqlite::Result<MappingRow> {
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

fn decode_mapping(row: MappingRow) -> Result<ErpFieldMappingRecord, EdgeError> {
    let (
        id,
        profile_id,
        document_type,
        template_commit_id,
        pool_id,
        rules_json,
        enabled,
        created_at,
        updated_at,
    ) = row;
    let rules: Vec<ErpFieldMappingRule> = serde_json::from_str(&rules_json).map_err(|err| {
        EdgeError::Storage(format!("corrupt rules_json for ERP mapping `{id}`: {err}"))
    })?;
    Ok(ErpFieldMappingRecord {
        id,
        profile_id,
        document_type,
        template_commit_id,
        pool_id,
        rules,
        enabled,
        created_at,
        updated_at,
    })
}

type SubscriptionRow = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    String,
    Option<String>,
    String,
    String,
);

fn read_subscription_row(row: &Row<'_>) -> rusqlite::Result<SubscriptionRow> {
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
        row.get(10)?,
        row.get(11)?,
    ))
}

fn decode_subscription(row: SubscriptionRow) -> Result<ErpSubscriptionStateRecord, EdgeError> {
    let (
        id,
        profile_id,
        subscription_id,
        resource,
        notification_url,
        client_state_ref,
        expiration_date_time,
        last_renewed_at,
        last_renewal_status,
        last_error,
        created_at,
        updated_at,
    ) = row;
    Ok(ErpSubscriptionStateRecord {
        id,
        profile_id,
        subscription_id,
        resource,
        notification_url,
        client_state_ref,
        expiration_date_time,
        last_renewed_at,
        last_renewal_status: last_renewal_status.parse()?,
        last_error,
        created_at,
        updated_at,
    })
}

fn read_dedup_row(row: &Row<'_>) -> rusqlite::Result<ErpDedupRecord> {
    Ok(ErpDedupRecord {
        profile_id: row.get(0)?,
        dedup_key: row.get(1)?,
        job_id: row.get(2)?,
        external_ref: row.get(3)?,
        created_at: row.get(4)?,
    })
}

impl EdgeStore {
    /// Lists every ERP connector profile, ordered by name.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt enum values.
    pub fn list_erp_connector_profiles(&self) -> Result<Vec<ErpConnectorProfileRecord>, EdgeError> {
        let rows = self.run_read(|conn| {
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT {PROFILE_COLUMNS} FROM erp_connector_profiles ORDER BY name"
                ))
                .map_err(|err| map_erp_sqlite_err("failed to prepare ERP profile list", &err))?;
            stmt.query_map([], read_profile_row)
                .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                .map_err(|err| map_erp_sqlite_err("failed to list ERP profiles", &err))
        })?;
        rows.into_iter().map(decode_profile).collect()
    }

    /// Returns one ERP connector profile by identifier, if present.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt enum values.
    pub fn get_erp_connector_profile(
        &self,
        profile_id: &str,
    ) -> Result<Option<ErpConnectorProfileRecord>, EdgeError> {
        let id = profile_id.to_owned();
        let row = self.run_read(move |conn| {
            conn.query_row(
                &format!("SELECT {PROFILE_COLUMNS} FROM erp_connector_profiles WHERE id = ?1"),
                params![id],
                read_profile_row,
            )
            .optional()
            .map_err(|err| map_erp_sqlite_err("failed to read ERP profile", &err))
        })?;
        row.map(decode_profile).transpose()
    }

    /// Returns one ERP connector profile by unique name, if present.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt enum values.
    pub fn get_erp_connector_profile_by_name(
        &self,
        name: &str,
    ) -> Result<Option<ErpConnectorProfileRecord>, EdgeError> {
        let name = name.to_owned();
        let row = self.run_read(move |conn| {
            conn.query_row(
                &format!("SELECT {PROFILE_COLUMNS} FROM erp_connector_profiles WHERE name = ?1"),
                params![name],
                read_profile_row,
            )
            .optional()
            .map_err(|err| map_erp_sqlite_err("failed to read ERP profile by name", &err))
        })?;
        row.map(decode_profile).transpose()
    }

    /// Creates a new non-secret ERP connector profile.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid input and [`EdgeError::Conflict`]
    /// when a profile with the same name already exists.
    pub fn create_erp_connector_profile(
        &self,
        input: ErpConnectorProfileInput,
    ) -> Result<ErpConnectorProfileRecord, EdgeError> {
        input.validate()?;
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let id = generate_id("erp")?;
            let now = format_unix_ms_rfc3339(now_ms);
            let mutation = config_mutation("erp_connector_profile", &id);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_erp_sqlite_err("failed to start ERP profile tx", &err))?;
            tx.execute(
                "INSERT INTO erp_connector_profiles (
                    id, name, connector_kind, transport_mode, endpoint_url, callback_url,
                    secret_env_ref, options_json, enabled, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    input.name,
                    input.connector_kind.as_str(),
                    input.transport_mode.as_str(),
                    input.endpoint_url,
                    input.callback_url,
                    input.secret_env_ref,
                    input.options_json,
                    input.enabled,
                    now,
                    now,
                ],
            )
            .map_err(|err| map_erp_sqlite_err("failed to insert ERP profile", &err))?;
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_erp_sqlite_err("failed to commit ERP profile", &err))?;
            hook.after_mutation(&mutation);
            Ok(ErpConnectorProfileRecord {
                id,
                name: input.name,
                connector_kind: input.connector_kind,
                transport_mode: input.transport_mode,
                endpoint_url: input.endpoint_url,
                callback_url: input.callback_url,
                secret_env_ref: input.secret_env_ref,
                options_json: input.options_json,
                enabled: input.enabled,
                created_at: now.clone(),
                updated_at: now,
            })
        })
    }

    /// Updates an existing ERP connector profile in place.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid input, [`EdgeError::NotFound`]
    /// when `profile_id` does not exist, or [`EdgeError::Conflict`] on name collision.
    pub fn update_erp_connector_profile(
        &self,
        profile_id: &str,
        input: ErpConnectorProfileInput,
    ) -> Result<ErpConnectorProfileRecord, EdgeError> {
        input.validate()?;
        let id = profile_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now = format_unix_ms_rfc3339(now_ms);
            let mutation = config_mutation("erp_connector_profile", &id);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_erp_sqlite_err("failed to start ERP profile update tx", &err))?;
            let existing: Option<String> = tx
                .query_row(
                    "SELECT created_at FROM erp_connector_profiles WHERE id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|err| map_erp_sqlite_err("failed to read ERP profile", &err))?;
            let Some(created_at) = existing else {
                return Err(EdgeError::NotFound(format!(
                    "ERP connector profile `{id}` not found"
                )));
            };
            tx.execute(
                "UPDATE erp_connector_profiles
                 SET name = ?1, connector_kind = ?2, transport_mode = ?3, endpoint_url = ?4,
                     callback_url = ?5, secret_env_ref = ?6, options_json = ?7, enabled = ?8,
                     updated_at = ?9
                 WHERE id = ?10",
                params![
                    input.name,
                    input.connector_kind.as_str(),
                    input.transport_mode.as_str(),
                    input.endpoint_url,
                    input.callback_url,
                    input.secret_env_ref,
                    input.options_json,
                    input.enabled,
                    now,
                    id,
                ],
            )
            .map_err(|err| map_erp_sqlite_err("failed to update ERP profile", &err))?;
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_erp_sqlite_err("failed to commit ERP profile update", &err))?;
            hook.after_mutation(&mutation);
            Ok(ErpConnectorProfileRecord {
                id,
                name: input.name,
                connector_kind: input.connector_kind,
                transport_mode: input.transport_mode,
                endpoint_url: input.endpoint_url,
                callback_url: input.callback_url,
                secret_env_ref: input.secret_env_ref,
                options_json: input.options_json,
                enabled: input.enabled,
                created_at,
                updated_at: now,
            })
        })
    }

    /// Deletes an ERP connector profile and cascades to its mappings, subscriptions, and dedup rows.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] when `profile_id` does not exist.
    pub fn delete_erp_connector_profile(&self, profile_id: &str) -> Result<(), EdgeError> {
        let id = profile_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, _, _, _, _| {
            let mutation = config_mutation("erp_connector_profile", &id);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_erp_sqlite_err("failed to start ERP profile delete tx", &err))?;
            let deleted = tx
                .execute(
                    "DELETE FROM erp_connector_profiles WHERE id = ?1",
                    params![id],
                )
                .map_err(|err| map_erp_sqlite_err("failed to delete ERP profile", &err))?;
            if deleted == 0 {
                return Err(EdgeError::NotFound(format!(
                    "ERP connector profile `{id}` not found"
                )));
            }
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_erp_sqlite_err("failed to commit ERP profile delete", &err))?;
            hook.after_mutation(&mutation);
            Ok(())
        })
    }

    /// Lists ERP field mappings, optionally filtered to one connector profile.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt `rules_json`.
    pub fn list_erp_field_mappings(
        &self,
        profile_id: Option<&str>,
    ) -> Result<Vec<ErpFieldMappingRecord>, EdgeError> {
        let profile = profile_id.map(str::to_owned);
        let rows = self.run_read(move |conn| {
            if let Some(pid) = profile {
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT {MAPPING_COLUMNS} FROM erp_field_mappings
                         WHERE profile_id = ?1 ORDER BY document_type"
                    ))
                    .map_err(|err| {
                        map_erp_sqlite_err("failed to prepare ERP mapping list", &err)
                    })?;
                stmt.query_map(params![pid], read_mapping_row)
                    .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                    .map_err(|err| map_erp_sqlite_err("failed to list ERP mappings", &err))
            } else {
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT {MAPPING_COLUMNS} FROM erp_field_mappings
                         ORDER BY profile_id, document_type"
                    ))
                    .map_err(|err| {
                        map_erp_sqlite_err("failed to prepare ERP mapping list", &err)
                    })?;
                stmt.query_map([], read_mapping_row)
                    .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                    .map_err(|err| map_erp_sqlite_err("failed to list ERP mappings", &err))
            }
        })?;
        rows.into_iter().map(decode_mapping).collect()
    }

    /// Upserts one ERP field mapping keyed by `(profile_id, document_type)`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid input and [`EdgeError::Conflict`]
    /// when `profile_id`, `pool_id`, or `template_commit_id` violates a foreign key.
    pub fn upsert_erp_field_mapping(
        &self,
        input: ErpFieldMappingInput,
    ) -> Result<ErpFieldMappingRecord, EdgeError> {
        input.validate()?;
        let rules_json = serde_json::to_string(&input.rules)
            .map_err(|err| EdgeError::Internal(format!("rules serialization: {err}")))?;
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_erp_sqlite_err("failed to start ERP mapping tx", &err))?;
            let existing: Option<(String, String)> = tx
                .query_row(
                    "SELECT id, created_at FROM erp_field_mappings
                     WHERE profile_id = ?1 AND document_type = ?2",
                    params![input.profile_id, input.document_type],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|err| map_erp_sqlite_err("failed to lookup ERP mapping", &err))?;
            let (id, created_at) = if let Some((existing_id, existing_created)) = existing {
                tx.execute(
                    "UPDATE erp_field_mappings
                     SET template_commit_id = ?1, pool_id = ?2, rules_json = ?3,
                         enabled = ?4, updated_at = ?5
                     WHERE id = ?6",
                    params![
                        input.template_commit_id,
                        input.pool_id,
                        rules_json,
                        input.enabled,
                        now,
                        existing_id,
                    ],
                )
                .map_err(|err| map_erp_sqlite_err("failed to update ERP mapping", &err))?;
                (existing_id, existing_created)
            } else {
                let new_id = generate_id("efm")?;
                tx.execute(
                    "INSERT INTO erp_field_mappings (
                        id, profile_id, document_type, template_commit_id, pool_id,
                        rules_json, enabled, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![
                        new_id,
                        input.profile_id,
                        input.document_type,
                        input.template_commit_id,
                        input.pool_id,
                        rules_json,
                        input.enabled,
                        now,
                        now,
                    ],
                )
                .map_err(|err| map_erp_sqlite_err("failed to insert ERP mapping", &err))?;
                (new_id, now.clone())
            };
            let mutation = config_mutation("erp_field_mapping", &id);
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_erp_sqlite_err("failed to commit ERP mapping", &err))?;
            hook.after_mutation(&mutation);
            Ok(ErpFieldMappingRecord {
                id,
                profile_id: input.profile_id,
                document_type: input.document_type,
                template_commit_id: input.template_commit_id,
                pool_id: input.pool_id,
                rules: input.rules,
                enabled: input.enabled,
                created_at,
                updated_at: now,
            })
        })
    }

    /// Deletes one ERP field mapping by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] when `mapping_id` does not exist.
    pub fn delete_erp_field_mapping(&self, mapping_id: &str) -> Result<(), EdgeError> {
        let id = mapping_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, _, _, _, _| {
            let mutation = config_mutation("erp_field_mapping", &id);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_erp_sqlite_err("failed to start ERP mapping delete tx", &err))?;
            let deleted = tx
                .execute("DELETE FROM erp_field_mappings WHERE id = ?1", params![id])
                .map_err(|err| map_erp_sqlite_err("failed to delete ERP mapping", &err))?;
            if deleted == 0 {
                return Err(EdgeError::NotFound(format!(
                    "ERP field mapping `{id}` not found"
                )));
            }
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_erp_sqlite_err("failed to commit ERP mapping delete", &err))?;
            hook.after_mutation(&mutation);
            Ok(())
        })
    }

    /// Lists ERP webhook subscription renewal states, optionally filtered by profile.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure or corrupt status codes.
    pub fn list_erp_subscription_states(
        &self,
        profile_id: Option<&str>,
    ) -> Result<Vec<ErpSubscriptionStateRecord>, EdgeError> {
        let profile = profile_id.map(str::to_owned);
        let rows = self.run_read(move |conn| {
            if let Some(pid) = profile {
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT {SUBSCRIPTION_COLUMNS} FROM erp_subscription_state
                         WHERE profile_id = ?1 ORDER BY expiration_date_time"
                    ))
                    .map_err(|err| {
                        map_erp_sqlite_err("failed to prepare ERP subscription list", &err)
                    })?;
                stmt.query_map(params![pid], read_subscription_row)
                    .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                    .map_err(|err| map_erp_sqlite_err("failed to list ERP subscriptions", &err))
            } else {
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT {SUBSCRIPTION_COLUMNS} FROM erp_subscription_state
                         ORDER BY expiration_date_time"
                    ))
                    .map_err(|err| {
                        map_erp_sqlite_err("failed to prepare ERP subscription list", &err)
                    })?;
                stmt.query_map([], read_subscription_row)
                    .and_then(Iterator::collect::<Result<Vec<_>, _>>)
                    .map_err(|err| map_erp_sqlite_err("failed to list ERP subscriptions", &err))
            }
        })?;
        rows.into_iter().map(decode_subscription).collect()
    }

    /// Upserts one ERP webhook subscription state keyed by `(profile_id, subscription_id)`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid input and [`EdgeError::Conflict`]
    /// when `profile_id` does not exist.
    pub fn upsert_erp_subscription_state(
        &self,
        input: ErpSubscriptionStateInput,
    ) -> Result<ErpSubscriptionStateRecord, EdgeError> {
        input.validate()?;
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_erp_sqlite_err("failed to start ERP subscription tx", &err))?;
            let existing: Option<(String, String)> = tx
                .query_row(
                    "SELECT id, created_at FROM erp_subscription_state
                     WHERE profile_id = ?1 AND subscription_id = ?2",
                    params![input.profile_id, input.subscription_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|err| map_erp_sqlite_err("failed to lookup ERP subscription", &err))?;
            let (id, created_at) = if let Some((existing_id, existing_created)) = existing {
                tx.execute(
                    "UPDATE erp_subscription_state
                     SET resource = ?1, notification_url = ?2, client_state_ref = ?3,
                         expiration_date_time = ?4, last_renewed_at = ?5,
                         last_renewal_status = ?6, last_error = ?7, updated_at = ?8
                     WHERE id = ?9",
                    params![
                        input.resource,
                        input.notification_url,
                        input.client_state_ref,
                        input.expiration_date_time,
                        input.last_renewed_at,
                        input.last_renewal_status.as_str(),
                        input.last_error,
                        now,
                        existing_id,
                    ],
                )
                .map_err(|err| map_erp_sqlite_err("failed to update ERP subscription", &err))?;
                (existing_id, existing_created)
            } else {
                let new_id = generate_id("esb")?;
                tx.execute(
                    "INSERT INTO erp_subscription_state (
                        id, profile_id, subscription_id, resource, notification_url,
                        client_state_ref, expiration_date_time, last_renewed_at,
                        last_renewal_status, last_error, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    params![
                        new_id,
                        input.profile_id,
                        input.subscription_id,
                        input.resource,
                        input.notification_url,
                        input.client_state_ref,
                        input.expiration_date_time,
                        input.last_renewed_at,
                        input.last_renewal_status.as_str(),
                        input.last_error,
                        now,
                        now,
                    ],
                )
                .map_err(|err| map_erp_sqlite_err("failed to insert ERP subscription", &err))?;
                (new_id, now.clone())
            };
            let mutation = config_mutation("erp_subscription_state", &id);
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_erp_sqlite_err("failed to commit ERP subscription", &err))?;
            hook.after_mutation(&mutation);
            Ok(ErpSubscriptionStateRecord {
                id,
                profile_id: input.profile_id,
                subscription_id: input.subscription_id,
                resource: input.resource,
                notification_url: input.notification_url,
                client_state_ref: input.client_state_ref,
                expiration_date_time: input.expiration_date_time,
                last_renewed_at: input.last_renewed_at,
                last_renewal_status: input.last_renewal_status,
                last_error: input.last_error,
                created_at,
                updated_at: now,
            })
        })
    }

    /// Deletes one ERP webhook subscription state by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] when `state_id` does not exist.
    pub fn delete_erp_subscription_state(&self, state_id: &str) -> Result<(), EdgeError> {
        let id = state_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, _, _, _, _| {
            let mutation = config_mutation("erp_subscription_state", &id);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_erp_sqlite_err("failed to start ERP subscription delete tx", &err)
                })?;
            let deleted = tx
                .execute(
                    "DELETE FROM erp_subscription_state WHERE id = ?1",
                    params![id],
                )
                .map_err(|err| map_erp_sqlite_err("failed to delete ERP subscription", &err))?;
            if deleted == 0 {
                return Err(EdgeError::NotFound(format!(
                    "ERP subscription state `{id}` not found"
                )));
            }
            hook.before_mutation(&mutation)?;
            tx.commit().map_err(|err| {
                map_erp_sqlite_err("failed to commit ERP subscription delete", &err)
            })?;
            hook.after_mutation(&mutation);
            Ok(())
        })
    }

    /// Looks up a previously recorded ERP deduplication key for `profile_id`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure.
    pub fn get_erp_dedup(
        &self,
        profile_id: &str,
        dedup_key: &str,
    ) -> Result<Option<ErpDedupRecord>, EdgeError> {
        let profile = profile_id.to_owned();
        let key = dedup_key.to_owned();
        self.run_read(move |conn| {
            conn.query_row(
                &format!(
                    "SELECT {DEDUP_COLUMNS} FROM erp_idempotency_dedup
                     WHERE profile_id = ?1 AND dedup_key = ?2"
                ),
                params![profile, key],
                read_dedup_row,
            )
            .optional()
            .map_err(|err| map_erp_sqlite_err("failed to query ERP dedup key", &err))
        })
    }

    /// Atomically reserves `(profile_id, dedup_key)` mapped to `job_id`.
    ///
    /// Returns [`ErpDedupReservation::Duplicate`] with the original record if the
    /// key was already recorded, ensuring retried ERP triggers never double-print.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when `dedup_key` is empty or oversized, and
    /// [`EdgeError::Conflict`] when `profile_id` or `job_id` violates a foreign key.
    pub fn reserve_erp_dedup(
        &self,
        profile_id: &str,
        dedup_key: &str,
        job_id: &str,
        external_ref: Option<&str>,
    ) -> Result<ErpDedupReservation, EdgeError> {
        if dedup_key.trim().is_empty() || dedup_key.len() > MAX_ERP_DEDUP_KEY_LEN {
            return Err(EdgeError::BadRequest(format!(
                "dedup_key must be 1..={MAX_ERP_DEDUP_KEY_LEN} bytes"
            )));
        }
        let profile = profile_id.to_owned();
        let key = dedup_key.to_owned();
        let job = job_id.to_owned();
        let ext = external_ref.map(str::to_owned);
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_erp_sqlite_err("failed to start ERP dedup tx", &err))?;
            if let Some(existing) = tx
                .query_row(
                    &format!(
                        "SELECT {DEDUP_COLUMNS} FROM erp_idempotency_dedup
                         WHERE profile_id = ?1 AND dedup_key = ?2"
                    ),
                    params![profile, key],
                    read_dedup_row,
                )
                .optional()
                .map_err(|err| map_erp_sqlite_err("failed to check ERP dedup key", &err))?
            {
                return Ok(ErpDedupReservation::Duplicate(existing));
            }
            tx.execute(
                "INSERT INTO erp_idempotency_dedup (
                    profile_id, dedup_key, job_id, external_ref, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![profile, key, job, ext, now],
            )
            .map_err(|err| map_erp_sqlite_err("failed to insert ERP dedup key", &err))?;
            tx.commit()
                .map_err(|err| map_erp_sqlite_err("failed to commit ERP dedup key", &err))?;
            Ok(ErpDedupReservation::Inserted(ErpDedupRecord {
                profile_id: profile,
                dedup_key: key,
                job_id: job,
                external_ref: ext,
                created_at: now,
            }))
        })
    }
}
