//! SQLite WAL CRUD and atomic idempotency operations on [`EdgeStore`].

// Rust guideline compliant 2026-12-09

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{OptionalExtension as _, TransactionBehavior, params};
use zetik_crypto::{CompositeSigningKey, compute_content_hash};
use zetik_spool::PoolRole;

use crate::auth::{
    ApiKeyScope, CachedApiKey, encode_hex, generate_api_key, generate_id, generate_session_token,
    hash_api_key, hash_password, hash_session_token, random_bytes, verify_password,
};
use crate::cbor::{CborValue, decode_deterministic_cbor};
use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::ledger::{LedgerEventInput, LedgerHeadState, append_entry_in_tx};
use crate::models::{
    AdminSessionRecord, AdminUserRecord, ApiKeyRecord, CreatePrinterEndpointInput,
    CreatePrinterPoolInput, CreateTemplateCommitInput, CreateTemplateInput,
    CreateWatchedFolderRuleInput, FieldMappingConfig, FragmentRecord, IdempotencyReservation,
    IssuedAdminSession, IssuedApiKey, LifecycleState, MqttConfigRecord, PrintJobRecord,
    PrinterEndpointRecord, PrinterPoolRecord, PrinterRfidCalibration, PrinterVoidLogEntry,
    ReservePrintJobInput, SerialLeaseRecord, TemplateCommitRecord, TemplateRecord,
    UpdateWatchedFolderRuleInput, UpsertMqttConfigInput, WatchedFileFormat,
    WatchedFolderRuleRecord, parse_printer_ip,
};
use crate::ot::IsoGrade;
use crate::pairing::{
    IssuedPairingKey, MAX_PAIRING_KEY_TTL_MS, PairExchangeResponse, PairingPayload,
    WEBHOOK_SECRET_PREFIX, encode_pairing_key, hash_pairing_token,
};
use crate::ports::{
    DomainMutation, SerialPoolMode, SyncInstallPort, SyncedFragmentInstall,
    SyncedRangeLeaseInstall, SyncedTemplateInstall,
};
use crate::sscc::{
    DEFAULT_SSCC_COMPANY_PREFIX, DEFAULT_SSCC_LEASE_BLOCK_SIZE, DEFAULT_SSCC_POOL_ID,
    MAX_SSCC_ALLOCATE_QUANTITY, SsccAllocateRequest, SsccAllocateResponse, format_verified_sscc18,
    validate_caller_sscc, validate_company_prefix_and_max_serial,
};
use crate::store::EdgeStore;
use crate::webhook::{
    OdooWebhookRecord, UpsertOdooWebhookRequest, collect_normalized_origins, parse_callback_url,
};

pub(crate) fn map_sqlite_err(context: &str, err: &rusqlite::Error) -> EdgeError {
    if let rusqlite::Error::SqliteFailure(code, _) = err
        && code.code == rusqlite::ErrorCode::ConstraintViolation
    {
        return EdgeError::Conflict(format!("{context}: {err}"));
    }
    EdgeError::Storage(format!("{context}: {err}"))
}

/// Decodes the six `rfid_*` columns that start at column `first`.
///
/// The table CHECK constraints keep every value in range, so a value that
/// does not fit its Rust type falls back to the calibration default.
fn decode_rfid_calibration(
    row: &rusqlite::Row<'_>,
    first: usize,
) -> rusqlite::Result<PrinterRfidCalibration> {
    let defaults = PrinterRfidCalibration::default();
    Ok(PrinterRfidCalibration {
        rfid_capable: row.get::<_, bool>(first)?,
        max_attempts: u8::try_from(row.get::<_, i64>(first + 1)?).unwrap_or(defaults.max_attempts),
        void_length_dots: row
            .get::<_, Option<i64>>(first + 2)?
            .and_then(|dots| u32::try_from(dots).ok()),
        write_power: row
            .get::<_, Option<i64>>(first + 3)?
            .and_then(|power| u8::try_from(power).ok()),
        encode_position: row.get::<_, Option<String>>(first + 4)?,
        max_consecutive_voids: u32::try_from(row.get::<_, i64>(first + 5)?)
            .unwrap_or(defaults.max_consecutive_voids),
    })
}

/// Decodes one `VOID_RFID` ledger row into `(pool_id, printer_id, entry)`.
///
/// Returns `None` for a row without a printer, job or the expected fields.
fn decode_void_log_entry(
    seq_no: i64,
    occurred_at: String,
    job_id: Option<String>,
    payload: &[u8],
) -> Option<(String, String, PrinterVoidLogEntry)> {
    let CborValue::Map(map) = decode_deterministic_cbor(payload).ok()? else {
        return None;
    };
    let text = |key: &str| match map.get(key) {
        Some(CborValue::Text(value)) => Some(value.clone()),
        _ => None,
    };
    let attempt = match map.get("attempt") {
        Some(CborValue::Unsigned(value)) => *value,
        _ => return None,
    };
    Some((
        text("pool_id")?,
        text("printer_id")?,
        PrinterVoidLogEntry {
            seq_no: u64::try_from(seq_no).ok()?,
            occurred_at,
            job_id: job_id?,
            sscc: text("sscc"),
            attempt,
            reason: text("reason")?,
            intended_epc: text("intended_epc")?,
            read_back_epc: text("read_back_epc"),
        },
    ))
}

fn parse_pool_role(raw: &str) -> Result<PoolRole, EdgeError> {
    match raw {
        "PRIMARY" => Ok(PoolRole::Primary),
        "STANDBY_FAILOVER" => Ok(PoolRole::StandbyFailover),
        "LOAD_BALANCED" => Ok(PoolRole::LoadBalanced),
        other => Err(EdgeError::Storage(format!(
            "unexpected printer role `{other}`"
        ))),
    }
}

const fn pool_role_as_db_str(role: PoolRole) -> &'static str {
    match role {
        PoolRole::Primary => "PRIMARY",
        PoolRole::StandbyFailover => "STANDBY_FAILOVER",
        PoolRole::LoadBalanced => "LOAD_BALANCED",
    }
}

pub(crate) fn append_ledger_in_current_tx(
    tx: &rusqlite::Transaction<'_>,
    head: &mut LedgerHeadState,
    event: LedgerEventInput,
    now_ms: i64,
    seal_every: u64,
    seal_interval: i64,
    signing_key: &CompositeSigningKey,
) -> Result<(), EdgeError> {
    let elapsed_ms = now_ms.saturating_sub(head.last_seal_at_ms);
    let attach_seal =
        head.entries_since_last_seal.saturating_add(1) >= seal_every || elapsed_ms >= seal_interval;
    let _ = append_entry_in_tx(tx, head, event, now_ms, attach_seal, signing_key)?;
    Ok(())
}

enum PrintJobLookup {
    Id(String),
    IdempotencyKey(String),
}

enum PrintJobOutcome {
    Completed {
        printer_endpoint_id: Option<String>,
        printed_count: u32,
    },
    Failed {
        error_message: String,
    },
}

impl EdgeStore {
    /// Returns `true` when at least one local administrator account exists.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn has_admin_user(&self) -> Result<bool, EdgeError> {
        self.run_read(|conn| {
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM edge_admin_users", [], |row| {
                    row.get(0)
                })
                .map_err(|err| map_sqlite_err("failed to count admin users", &err))?;
            Ok(count > 0)
        })
    }

    /// Bootstraps the initial local administrator account once on first run.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Conflict`] if an administrator already exists, or
    /// [`EdgeError::BadRequest`] if username or password is invalid.
    pub fn bootstrap_admin(
        &self,
        username: &str,
        password: &str,
    ) -> Result<AdminUserRecord, EdgeError> {
        let trimmed_user = username.trim();
        if trimmed_user.is_empty() {
            return Err(EdgeError::BadRequest(
                "admin username must not be empty".to_owned(),
            ));
        }
        if password.len() < 8 {
            return Err(EdgeError::BadRequest(
                "admin password must be at least 8 characters".to_owned(),
            ));
        }

        let user = trimmed_user.to_owned();
        let pw = password.to_owned();
        self.run_write(
            move |conn, head, now_ms, seal_every, seal_interval, signing_key| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|err| map_sqlite_err("failed to begin bootstrap tx", &err))?;

                let existing: i64 = tx
                    .query_row("SELECT COUNT(*) FROM edge_admin_users", [], |row| {
                        row.get(0)
                    })
                    .map_err(|err| map_sqlite_err("failed to check admin bootstrap", &err))?;
                if existing > 0 {
                    return Err(EdgeError::Conflict(
                        "local admin account is already bootstrapped".to_owned(),
                    ));
                }

                let id = generate_id("adm")?;
                let salt = random_bytes::<16>()?;
                let pw_hash = hash_password(&pw, &salt);
                let now_str = format_unix_ms_rfc3339(now_ms);

                tx.execute(
                    "INSERT INTO edge_admin_users (id, username, password_salt, password_hash, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        id,
                        user,
                        salt.as_slice(),
                        pw_hash.as_slice(),
                        now_str,
                        now_str
                    ],
                )
                .map_err(|err| map_sqlite_err("failed to insert admin user", &err))?;

                let mut next_head = *head;
                let mut payload = BTreeMap::new();
                payload.insert("username".to_owned(), CborValue::Text(user.clone()));
                append_ledger_in_current_tx(
                    &tx,
                    &mut next_head,
                    LedgerEventInput {
                        event_id: generate_id("evt")?,
                        event_type: "ADMIN_BOOTSTRAPPED".to_owned(),
                        job_id: None,
                        actor_id: format!("admin:{user}"),
                        payload,
                    },
                    now_ms,
                    seal_every,
                    seal_interval,
                    signing_key,
                )?;

                tx.commit()
                    .map_err(|err| map_sqlite_err("failed to commit admin bootstrap", &err))?;
                *head = next_head;

                Ok(AdminUserRecord {
                    id,
                    username: user,
                    created_at: now_str.clone(),
                    updated_at: now_str,
                })
            },
        )
    }

    /// Authenticates a local administrator and issues a persisted session token.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Unauthorized`] if credentials do not match.
    pub fn authenticate_admin(
        &self,
        username: &str,
        password: &str,
        ttl_ms: i64,
    ) -> Result<IssuedAdminSession, EdgeError> {
        let user = username.trim().to_owned();
        let pw = password.to_owned();
        self.run_write(move |conn, _head, now_ms, _, _, _| {
            let row: Option<(Vec<u8>, Vec<u8>)> = conn
                .query_row(
                    "SELECT password_salt, password_hash FROM edge_admin_users WHERE username = ?1",
                    params![user],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to query admin user", &err))?;

            let Some((salt_vec, hash_vec)) = row else {
                return Err(EdgeError::Unauthorized(
                    "invalid administrator credentials".to_owned(),
                ));
            };
            let salt: [u8; 16] = salt_vec
                .try_into()
                .map_err(|_| EdgeError::Storage("corrupt admin password_salt".to_owned()))?;
            let expected: [u8; 32] = hash_vec
                .try_into()
                .map_err(|_| EdgeError::Storage("corrupt admin password_hash".to_owned()))?;

            if !verify_password(&pw, &salt, &expected) {
                return Err(EdgeError::Unauthorized(
                    "invalid administrator credentials".to_owned(),
                ));
            }

            let session_id = generate_id("ses")?;
            let (token, token_hash) = generate_session_token()?;
            let created_at = format_unix_ms_rfc3339(now_ms);
            let expires_at = format_unix_ms_rfc3339(now_ms.saturating_add(ttl_ms.max(1_000)));

            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin session tx", &err))?;
            tx.execute(
                "INSERT INTO edge_admin_sessions (id, username, token_hash, created_at, expires_at, revoked_at, last_seen_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6)",
                params![
                    session_id,
                    user,
                    token_hash.as_slice(),
                    created_at,
                    expires_at,
                    created_at
                ],
            )
            .map_err(|err| map_sqlite_err("failed to insert admin session", &err))?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit admin session", &err))?;

            Ok(IssuedAdminSession {
                token,
                session: AdminSessionRecord {
                    id: session_id,
                    username: user,
                    created_at: created_at.clone(),
                    expires_at,
                    revoked_at: None,
                    last_seen_at: created_at,
                },
            })
        })
    }

    /// Validates an opaque administrator session cookie token against SQLite.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn validate_admin_session(
        &self,
        token: &str,
        now_unix_ms: i64,
    ) -> Result<Option<AdminSessionRecord>, EdgeError> {
        let token_hash = hash_session_token(token);
        let now_str = format_unix_ms_rfc3339(now_unix_ms);
        self.run_read(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, username, created_at, expires_at, revoked_at, last_seen_at
                     FROM edge_admin_sessions
                     WHERE token_hash = ?1 AND revoked_at IS NULL AND expires_at > ?2",
                    params![token_hash.as_slice(), now_str],
                    |r| {
                        Ok(AdminSessionRecord {
                            id: r.get(0)?,
                            username: r.get(1)?,
                            created_at: r.get(2)?,
                            expires_at: r.get(3)?,
                            revoked_at: r.get(4)?,
                            last_seen_at: r.get(5)?,
                        })
                    },
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to validate admin session", &err))?;
            Ok(row)
        })
    }

    /// Revokes an active administrator session by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite error.
    pub fn revoke_admin_session(&self, session_id: &str) -> Result<bool, EdgeError> {
        let sid = session_id.to_owned();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin revoke session tx", &err))?;
            let changed = tx
                .execute(
                    "UPDATE edge_admin_sessions SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL",
                    params![now_str, sid],
                )
                .map_err(|err| map_sqlite_err("failed to revoke admin session", &err))?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit revoke session", &err))?;
            Ok(changed > 0)
        })
    }

    /// Creates a new scoped `ztk_...` bearer API key and logs it to `print_ledger`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Conflict`] if `name` is already in use, or
    /// [`EdgeError::BadRequest`] if `name` is empty.
    pub fn create_api_key(
        &self,
        name: &str,
        scope: ApiKeyScope,
        expires_at_ms: Option<i64>,
        actor_id: &str,
    ) -> Result<IssuedApiKey, EdgeError> {
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() {
            return Err(EdgeError::BadRequest(
                "API key name must not be empty".to_owned(),
            ));
        }

        let name_owned = trimmed_name.to_owned();
        let actor = actor_id.to_owned();
        self.run_write(
            move |conn, head, now_ms, seal_every, seal_interval, signing_key| {
                let id = generate_id("key")?;
                let (raw_key, key_prefix, key_hash) = generate_api_key()?;
                let created_at = format_unix_ms_rfc3339(now_ms);
                let expires_at = expires_at_ms.map(format_unix_ms_rfc3339);

                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|err| map_sqlite_err("failed to begin create_api_key tx", &err))?;

                tx.execute(
                    "INSERT INTO edge_api_keys (id, name, key_prefix, key_hash, scope, revoked_at, expires_at, last_used_at, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, NULL, ?7)",
                    params![
                        id,
                        name_owned,
                        key_prefix,
                        key_hash.as_slice(),
                        scope.as_str(),
                        expires_at,
                        created_at
                    ],
                )
                .map_err(|err| map_sqlite_err("failed to insert api key", &err))?;

                let mut next_head = *head;
                let mut payload = BTreeMap::new();
                payload.insert("key_id".to_owned(), CborValue::Text(id.clone()));
                payload.insert("name".to_owned(), CborValue::Text(name_owned.clone()));
                payload.insert(
                    "scope".to_owned(),
                    CborValue::Text(scope.as_str().to_owned()),
                );
                append_ledger_in_current_tx(
                    &tx,
                    &mut next_head,
                    LedgerEventInput {
                        event_id: generate_id("evt")?,
                        event_type: "API_KEY_CREATED".to_owned(),
                        job_id: None,
                        actor_id: actor,
                        payload,
                    },
                    now_ms,
                    seal_every,
                    seal_interval,
                    signing_key,
                )?;

                tx.commit()
                    .map_err(|err| map_sqlite_err("failed to commit create_api_key", &err))?;
                *head = next_head;

                Ok(IssuedApiKey {
                    api_key: raw_key,
                    record: ApiKeyRecord {
                        id,
                        name: name_owned,
                        key_prefix,
                        scope,
                        revoked_at: None,
                        expires_at,
                        last_used_at: None,
                        created_at,
                    },
                })
            },
        )
    }

    /// Lists all API keys stored in `edge_api_keys` without exposing secret hashes.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_api_keys(&self) -> Result<Vec<ApiKeyRecord>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, key_prefix, scope, revoked_at, expires_at, last_used_at, created_at
                     FROM edge_api_keys ORDER BY created_at ASC, id ASC",
                )
                .map_err(|err| map_sqlite_err("failed to prepare list_api_keys", &err))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, String>(7)?,
                    ))
                })
                .map_err(|err| map_sqlite_err("failed to query edge_api_keys", &err))?;
            let mut out = Vec::new();
            for row_res in rows {
                let (id, name, key_prefix, scope_str, revoked_at, expires_at, last_used_at, created_at) =
                    row_res.map_err(|err| map_sqlite_err("failed to decode api key row", &err))?;
                out.push(ApiKeyRecord {
                    id,
                    name,
                    key_prefix,
                    scope: ApiKeyScope::parse(&scope_str)?,
                    revoked_at,
                    expires_at,
                    last_used_at,
                    created_at,
                });
            }
            Ok(out)
        })
    }

    /// Looks up a non-revoked, non-expired API key by its raw bearer secret.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn lookup_active_api_key(
        &self,
        raw_key: &str,
        now_unix_ms: i64,
    ) -> Result<Option<([u8; 32], CachedApiKey)>, EdgeError> {
        let key_hash = hash_api_key(raw_key);
        let now_str = format_unix_ms_rfc3339(now_unix_ms);
        self.run_read(|conn| {
            let row: Option<(String, String, String, Option<String>)> = conn
                .query_row(
                    "SELECT id, name, scope, expires_at
                     FROM edge_api_keys
                     WHERE key_hash = ?1 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > ?2)",
                    params![key_hash.as_slice(), now_str],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to lookup api key", &err))?;
            let Some((id, name, scope_str, _expires_at)) = row else {
                return Ok(None);
            };
            Ok(Some((
                key_hash,
                CachedApiKey {
                    id,
                    name,
                    scope: ApiKeyScope::parse(&scope_str)?,
                    expires_at_ms: None,
                },
            )))
        })
    }

    /// Revokes an active API key by identifier and appends an audit entry.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite error.
    pub fn revoke_api_key(&self, key_id: &str, actor_id: &str) -> Result<bool, EdgeError> {
        let kid = key_id.to_owned();
        let actor = actor_id.to_owned();
        self.run_write(
            move |conn, head, now_ms, seal_every, seal_interval, signing_key| {
                let now_str = format_unix_ms_rfc3339(now_ms);
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|err| map_sqlite_err("failed to begin revoke_api_key tx", &err))?;
                let changed = tx
                    .execute(
                        "UPDATE edge_api_keys SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL",
                        params![now_str, kid],
                    )
                    .map_err(|err| map_sqlite_err("failed to revoke api key", &err))?;

                if changed > 0 {
                    let mut next_head = *head;
                    let mut payload = BTreeMap::new();
                    payload.insert("key_id".to_owned(), CborValue::Text(kid));
                    append_ledger_in_current_tx(
                        &tx,
                        &mut next_head,
                        LedgerEventInput {
                            event_id: generate_id("evt")?,
                            event_type: "API_KEY_REVOKED".to_owned(),
                            job_id: None,
                            actor_id: actor,
                            payload,
                        },
                        now_ms,
                        seal_every,
                        seal_interval,
                        signing_key,
                    )?;
                    tx.commit()
                        .map_err(|err| map_sqlite_err("failed to commit revoke_api_key", &err))?;
                    *head = next_head;
                    Ok(true)
                } else {
                    tx.commit()
                        .map_err(|err| map_sqlite_err("failed to commit noop revoke", &err))?;
                    Ok(false)
                }
            },
        )
    }

    /// Atomically rotates an API key, revoking the old secret and issuing a new one.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if `key_id` does not exist or is already revoked.
    pub fn rotate_api_key(
        &self,
        key_id: &str,
        expires_at_ms: Option<i64>,
        actor_id: &str,
    ) -> Result<IssuedApiKey, EdgeError> {
        let old_id = key_id.to_owned();
        let actor = actor_id.to_owned();
        self.run_write(
            move |conn, head, now_ms, seal_every, seal_interval, signing_key| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|err| map_sqlite_err("failed to begin rotate_api_key tx", &err))?;

                let existing: Option<(String, String)> = tx
                    .query_row(
                        "SELECT name, scope FROM edge_api_keys WHERE id = ?1 AND revoked_at IS NULL",
                        params![old_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()
                    .map_err(|err| map_sqlite_err("failed to query key for rotation", &err))?;

                let Some((old_name, scope_str)) = existing else {
                    return Err(EdgeError::NotFound(format!(
                        "active API key `{old_id}` not found"
                    )));
                };
                let scope = ApiKeyScope::parse(&scope_str)?;
                let now_str = format_unix_ms_rfc3339(now_ms);
                let archived_name = format!("{old_name}__revoked_{now_ms}");

                tx.execute(
                    "UPDATE edge_api_keys SET name = ?1, revoked_at = ?2 WHERE id = ?3",
                    params![archived_name, now_str, old_id],
                )
                .map_err(|err| map_sqlite_err("failed to revoke old key on rotation", &err))?;

                let new_id = generate_id("key")?;
                let (raw_key, key_prefix, key_hash) = generate_api_key()?;
                let expires_at = expires_at_ms.map(format_unix_ms_rfc3339);

                tx.execute(
                    "INSERT INTO edge_api_keys (id, name, key_prefix, key_hash, scope, revoked_at, expires_at, last_used_at, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, NULL, ?7)",
                    params![
                        new_id,
                        old_name,
                        key_prefix,
                        key_hash.as_slice(),
                        scope.as_str(),
                        expires_at,
                        now_str
                    ],
                )
                .map_err(|err| map_sqlite_err("failed to insert rotated key", &err))?;

                let mut next_head = *head;
                let mut payload = BTreeMap::new();
                payload.insert("old_key_id".to_owned(), CborValue::Text(old_id));
                payload.insert("new_key_id".to_owned(), CborValue::Text(new_id.clone()));
                payload.insert(
                    "scope".to_owned(),
                    CborValue::Text(scope.as_str().to_owned()),
                );
                append_ledger_in_current_tx(
                    &tx,
                    &mut next_head,
                    LedgerEventInput {
                        event_id: generate_id("evt")?,
                        event_type: "API_KEY_ROTATED".to_owned(),
                        job_id: None,
                        actor_id: actor,
                        payload,
                    },
                    now_ms,
                    seal_every,
                    seal_interval,
                    signing_key,
                )?;

                tx.commit()
                    .map_err(|err| map_sqlite_err("failed to commit rotate_api_key", &err))?;
                *head = next_head;

                Ok(IssuedApiKey {
                    api_key: raw_key,
                    record: ApiKeyRecord {
                        id: new_id,
                        name: old_name,
                        key_prefix,
                        scope,
                        revoked_at: None,
                        expires_at,
                        last_used_at: None,
                        created_at: now_str,
                    },
                })
            },
        )
    }

    /// Creates a persisted printer pool in `printer_pools`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid parameters or [`EdgeError::Conflict`] on duplicates.
    pub fn create_printer_pool(
        &self,
        input: CreatePrinterPoolInput,
    ) -> Result<PrinterPoolRecord, EdgeError> {
        if input.name.trim().is_empty() || input.site_id.trim().is_empty() {
            return Err(EdgeError::BadRequest(
                "site_id and pool name must not be empty".to_owned(),
            ));
        }
        if input.max_in_flight == 0 || input.max_in_flight > zetik_spool::MAX_WINDOW_SIZE {
            return Err(EdgeError::BadRequest(format!(
                "max_in_flight must be between 1 and {}",
                zetik_spool::MAX_WINDOW_SIZE
            )));
        }

        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let id = match input.id {
                Some(explicit) if !explicit.trim().is_empty() => explicit,
                _ => generate_id("pool")?,
            };
            let now_str = format_unix_ms_rfc3339(now_ms);
            let max_in_flight_i64 = i64::try_from(input.max_in_flight).unwrap_or(1);

            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin create_printer_pool tx", &err))?;
            tx.execute(
                "INSERT INTO printer_pools (id, site_id, name, failover_policy, max_in_flight, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    id,
                    input.site_id,
                    input.name,
                    input.failover_policy,
                    max_in_flight_i64,
                    now_str,
                    now_str
                ],
            )
            .map_err(|err| map_sqlite_err("failed to insert printer pool", &err))?;
            let mutation = DomainMutation::ConfigUpdated {
                resource_kind: "printer_pool".to_owned(),
                resource_id: id.clone(),
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit printer pool", &err))?;
            hook.after_mutation(&mutation);

            Ok(PrinterPoolRecord {
                id,
                site_id: input.site_id,
                name: input.name,
                failover_policy: input.failover_policy,
                max_in_flight: input.max_in_flight,
                created_at: now_str.clone(),
                updated_at: now_str,
            })
        })
    }

    /// Lists all printer pools ordered by creation time.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_printer_pools(&self) -> Result<Vec<PrinterPoolRecord>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, site_id, name, failover_policy, max_in_flight, created_at, updated_at
                     FROM printer_pools ORDER BY created_at ASC, id ASC",
                )
                .map_err(|err| map_sqlite_err("failed to prepare list_printer_pools", &err))?;
            let rows = stmt
                .query_map([], |r| {
                    let max_i64: i64 = r.get(4)?;
                    Ok(PrinterPoolRecord {
                        id: r.get(0)?,
                        site_id: r.get(1)?,
                        name: r.get(2)?,
                        failover_policy: r.get(3)?,
                        max_in_flight: usize::try_from(max_i64).unwrap_or(1),
                        created_at: r.get(5)?,
                        updated_at: r.get(6)?,
                    })
                })
                .map_err(|err| map_sqlite_err("failed to query printer_pools", &err))?;
            let mut out = Vec::new();
            for row_res in rows {
                out.push(
                    row_res
                        .map_err(|err| map_sqlite_err("failed to decode printer_pool row", &err))?,
                );
            }
            Ok(out)
        })
    }

    /// Fetches a single printer pool by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_printer_pool(&self, pool_id: &str) -> Result<Option<PrinterPoolRecord>, EdgeError> {
        let pid = pool_id.to_owned();
        self.run_read(move |conn| {
            conn.query_row(
                "SELECT id, site_id, name, failover_policy, max_in_flight, created_at, updated_at
                 FROM printer_pools WHERE id = ?1",
                params![pid],
                |r| {
                    let max_i64: i64 = r.get(4)?;
                    Ok(PrinterPoolRecord {
                        id: r.get(0)?,
                        site_id: r.get(1)?,
                        name: r.get(2)?,
                        failover_policy: r.get(3)?,
                        max_in_flight: usize::try_from(max_i64).unwrap_or(1),
                        created_at: r.get(5)?,
                        updated_at: r.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(|err| map_sqlite_err("failed to fetch printer_pool", &err))
        })
    }

    /// Registers a printer endpoint inside an existing printer pool.
    ///
    /// The host must be an IP address, for an inline coder too.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid parameters or [`EdgeError::Conflict`] on duplicates.
    pub fn create_printer_endpoint(
        &self,
        input: CreatePrinterEndpointInput,
    ) -> Result<PrinterEndpointRecord, EdgeError> {
        if input.name.trim().is_empty() || input.host.trim().is_empty() {
            return Err(EdgeError::BadRequest(
                "printer name and host must not be empty".to_owned(),
            ));
        }
        if input.head_max_um <= 0 {
            return Err(EdgeError::BadRequest(
                "head_max_um must be positive".to_owned(),
            ));
        }
        let _ = parse_printer_ip(&input.name, &input.host).map_err(EdgeError::BadRequest)?;

        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let id = match input.id {
                Some(explicit) if !explicit.trim().is_empty() => explicit,
                _ => generate_id("prn")?,
            };
            let now_str = format_unix_ms_rfc3339(now_ms);
            let role_str = pool_role_as_db_str(input.role);

            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_sqlite_err("failed to begin create_printer_endpoint tx", &err)
                })?;
            tx.execute(
                "INSERT INTO printer_endpoints (
                    id, pool_id, name, host, port, protocol, role, dpi,
                    head_odometer_um, head_max_um, status, last_seen_at, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, 'ONLINE', ?10, ?11, ?12)",
                params![
                    id,
                    input.pool_id,
                    input.name,
                    input.host,
                    i64::from(input.port),
                    input.protocol,
                    role_str,
                    i64::from(input.dpi),
                    input.head_max_um,
                    now_str,
                    now_str,
                    now_str
                ],
            )
            .map_err(|err| map_sqlite_err("failed to insert printer endpoint", &err))?;
            let mutation = DomainMutation::ConfigUpdated {
                resource_kind: "printer_endpoint".to_owned(),
                resource_id: id.clone(),
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit printer endpoint", &err))?;
            hook.after_mutation(&mutation);

            Ok(PrinterEndpointRecord {
                id,
                pool_id: input.pool_id,
                name: input.name,
                host: input.host,
                port: input.port,
                protocol: input.protocol,
                role: input.role,
                dpi: input.dpi,
                head_odometer_um: 0,
                head_max_um: input.head_max_um,
                status: "ONLINE".to_owned(),
                last_seen_at: Some(now_str.clone()),
                created_at: now_str.clone(),
                updated_at: now_str,
                rfid: PrinterRfidCalibration::default(),
                offset_x_um: 0,
                offset_y_um: 0,
            })
        })
    }

    /// Lists printer endpoints, optionally filtered by `pool_id`.
    ///
    /// A printer whose saved address is not usable has the status `FAULT`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_printer_endpoints(
        &self,
        pool_id: Option<&str>,
    ) -> Result<Vec<PrinterEndpointRecord>, EdgeError> {
        let pid = pool_id.map(ToOwned::to_owned);
        self.run_read(move |conn| {
            let sql = if pid.is_some() {
                "SELECT id, pool_id, name, host, port, protocol, role, dpi,
                        head_odometer_um, head_max_um, status, last_seen_at, created_at, updated_at,
                        rfid_capable, rfid_max_attempts, rfid_void_length_dots, rfid_write_power,
                        rfid_encode_position, rfid_max_consecutive_voids, offset_x_um, offset_y_um
                 FROM printer_endpoints WHERE pool_id = ?1 ORDER BY created_at ASC, id ASC"
            } else {
                "SELECT id, pool_id, name, host, port, protocol, role, dpi,
                        head_odometer_um, head_max_um, status, last_seen_at, created_at, updated_at,
                        rfid_capable, rfid_max_attempts, rfid_void_length_dots, rfid_write_power,
                        rfid_encode_position, rfid_max_consecutive_voids, offset_x_um, offset_y_um
                 FROM printer_endpoints ORDER BY created_at ASC, id ASC"
            };
            let mut stmt = conn
                .prepare(sql)
                .map_err(|err| map_sqlite_err("failed to prepare list_printer_endpoints", &err))?;

            let decode = |r: &rusqlite::Row<'_>| {
                Ok((
                    (
                        decode_rfid_calibration(r, 14)?,
                        (r.get::<_, i64>(20)?, r.get::<_, i64>(21)?),
                    ),
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, i64>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, Option<String>>(11)?,
                    r.get::<_, String>(12)?,
                    r.get::<_, String>(13)?,
                ))
            };

            let rows = if let Some(ref filter_pool) = pid {
                stmt.query_map(params![filter_pool], decode)
            } else {
                stmt.query_map([], decode)
            }
            .map_err(|err| map_sqlite_err("failed to query printer_endpoints", &err))?;

            let mut out = Vec::new();
            for row_res in rows {
                let (
                    (rfid, print_offsets_um),
                    id,
                    pool_id_val,
                    name,
                    host,
                    port_i64,
                    protocol,
                    role_str,
                    dpi_i64,
                    head_odometer_um,
                    head_max_um,
                    status,
                    last_seen_at,
                    created_at,
                    updated_at,
                ) = row_res
                    .map_err(|err| map_sqlite_err("failed to decode printer_endpoint", &err))?;
                let mut endpoint = PrinterEndpointRecord {
                    id,
                    pool_id: pool_id_val,
                    name,
                    host,
                    port: u16::try_from(port_i64).unwrap_or(9100),
                    protocol,
                    role: parse_pool_role(&role_str)?,
                    dpi: u32::try_from(dpi_i64).unwrap_or(203),
                    head_odometer_um,
                    head_max_um,
                    status,
                    last_seen_at,
                    created_at,
                    updated_at,
                    rfid,
                    offset_x_um: print_offsets_um.0,
                    offset_y_um: print_offsets_um.1,
                };
                if endpoint.address_fault().is_some() {
                    "FAULT".clone_into(&mut endpoint.status);
                }
                out.push(endpoint);
            }
            Ok(out)
        })
    }

    /// Describes each saved printer whose address is not usable.
    ///
    /// Each sentence names the printer, its host and its pool. Edge starts without
    /// these printers, so the program shows the sentences to its operator.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn printer_address_warnings(&self) -> Result<Vec<String>, EdgeError> {
        Ok(self
            .list_printer_endpoints(None)?
            .iter()
            .filter_map(|ep| {
                let fault = ep.address_fault()?;
                Some(format!("{fault}; pool `{}` runs without it", ep.pool_id))
            })
            .collect())
    }

    /// Removes a printer that no print job or camera refers to.
    ///
    /// An inline coder is not found here: see [`Self::delete_coder_endpoint`].
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] when the printer is not in the pool,
    /// [`EdgeError::Conflict`] when a print job or a camera refers to it,
    /// [`EdgeError::ServiceUnavailable`] when the node is part of a high
    /// availability cluster, or [`EdgeError::Storage`] on SQLite failure.
    pub fn delete_printer_endpoint(
        &self,
        pool_id: &str,
        printer_id: &str,
    ) -> Result<(), EdgeError> {
        let hook = self.mutation_hook();
        let pid = pool_id.to_owned();
        let eid = printer_id.to_owned();
        self.run_write(move |conn, _, _, _, _, _| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_sqlite_err("failed to begin delete_printer_endpoint tx", &err)
                })?;
            let removed = tx
                .execute(
                    "DELETE FROM printer_endpoints
                     WHERE id = ?1 AND pool_id = ?2 AND protocol NOT LIKE 'CODER\\_%' ESCAPE '\\'",
                    params![eid, pid],
                )
                .map_err(|err| {
                    match map_sqlite_err("failed to delete printer endpoint", &err) {
                        EdgeError::Conflict(_) => EdgeError::Conflict(format!(
                            "printer `{eid}` cannot be removed: a print job or a camera refers to it"
                        )),
                        other => other,
                    }
                })?;
            if removed == 0 {
                return Err(EdgeError::NotFound(format!(
                    "printer `{eid}` not found in pool `{pid}`"
                )));
            }
            let mutation = DomainMutation::ConfigUpdated {
                resource_kind: "printer_endpoint".to_owned(),
                resource_id: eid,
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit printer endpoint delete", &err))?;
            hook.after_mutation(&mutation);
            Ok(())
        })
    }

    /// Replaces the RFID calibration of one printer endpoint.
    ///
    /// The new calibration applies to the next print job planned for the pool.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when a field is out of range,
    /// [`EdgeError::NotFound`] when the printer is not in the pool, or
    /// [`EdgeError::Storage`] on SQLite failure.
    pub fn update_printer_rfid_calibration(
        &self,
        pool_id: &str,
        printer_id: &str,
        calibration: PrinterRfidCalibration,
    ) -> Result<PrinterEndpointRecord, EdgeError> {
        calibration.validate()?;
        let pid = pool_id.to_owned();
        let eid = printer_id.to_owned();
        let cal = calibration;
        let changed = self.run_write(move |conn, _, now_ms, _, _, _| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin rfid calibration tx", &err))?;
            let changed = tx
                .execute(
                    "UPDATE printer_endpoints
                     SET rfid_capable = ?1, rfid_max_attempts = ?2, rfid_void_length_dots = ?3,
                         rfid_write_power = ?4, rfid_encode_position = ?5,
                         rfid_max_consecutive_voids = ?6, updated_at = ?7
                     WHERE id = ?8 AND pool_id = ?9",
                    params![
                        cal.rfid_capable,
                        i64::from(cal.max_attempts),
                        cal.void_length_dots.map(i64::from),
                        cal.write_power.map(i64::from),
                        cal.encode_position,
                        i64::from(cal.max_consecutive_voids),
                        now_str,
                        eid,
                        pid
                    ],
                )
                .map_err(|err| map_sqlite_err("failed to update rfid calibration", &err))?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit rfid calibration", &err))?;
            Ok(changed)
        })?;
        if changed == 0 {
            return Err(EdgeError::NotFound(format!(
                "printer `{printer_id}` not found in pool `{pool_id}`"
            )));
        }
        self.list_printer_endpoints(Some(pool_id))?
            .into_iter()
            .find(|endpoint| endpoint.id == printer_id)
            .ok_or_else(|| {
                EdgeError::NotFound(format!(
                    "printer `{printer_id}` not found in pool `{pool_id}`"
                ))
            })
    }

    /// Lists the `VOID_RFID` ledger events of one printer, newest first.
    ///
    /// Returns at most `limit` entries. Events are attributed through the
    /// `pool_id` and `printer_id` fields of their CBOR payload.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] when the printer is not in the pool, or
    /// [`EdgeError::Storage`] on SQLite failure.
    pub fn list_printer_void_log(
        &self,
        pool_id: &str,
        printer_id: &str,
        limit: usize,
    ) -> Result<Vec<PrinterVoidLogEntry>, EdgeError> {
        if !self
            .list_printer_endpoints(Some(pool_id))?
            .iter()
            .any(|endpoint| endpoint.id == printer_id)
        {
            return Err(EdgeError::NotFound(format!(
                "printer `{printer_id}` not found in pool `{pool_id}`"
            )));
        }
        let pid = pool_id.to_owned();
        let eid = printer_id.to_owned();
        self.run_read(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT seq_no, occurred_at, job_id, payload_cbor FROM print_ledger
                     WHERE event_type = 'VOID_RFID' ORDER BY seq_no DESC",
                )
                .map_err(|err| map_sqlite_err("failed to prepare void log query", &err))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Vec<u8>>(3)?,
                    ))
                })
                .map_err(|err| map_sqlite_err("failed to query void log", &err))?;
            let mut out = Vec::new();
            for row in rows {
                if out.len() >= limit {
                    break;
                }
                let (seq_no, occurred_at, job_id, payload) =
                    row.map_err(|err| map_sqlite_err("failed to decode void log row", &err))?;
                let Some((void_pool, void_printer, entry)) =
                    decode_void_log_entry(seq_no, occurred_at, job_id, &payload)
                else {
                    continue;
                };
                if void_pool == pid && void_printer == eid {
                    out.push(entry);
                }
            }
            Ok(out)
        })
    }

    /// Updates persisted odometer and operational status for a printer endpoint.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite error.
    pub fn update_printer_telemetry(
        &self,
        endpoint_id: &str,
        head_odometer_um: i64,
        status: &str,
    ) -> Result<(), EdgeError> {
        let eid = endpoint_id.to_owned();
        let st = status.to_owned();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin telemetry tx", &err))?;
            tx.execute(
                "UPDATE printer_endpoints
                 SET head_odometer_um = ?1, status = ?2, last_seen_at = ?3, updated_at = ?4
                 WHERE id = ?5",
                params![head_odometer_um, st, now_str, now_str, eid],
            )
            .map_err(|err| map_sqlite_err("failed to update printer telemetry", &err))?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit printer telemetry", &err))?;
            Ok(())
        })
    }

    /// Records the latest overall vision grade read for a printer endpoint.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] when the endpoint does not exist, or
    /// [`EdgeError::Storage`] on SQLite error.
    pub fn set_printer_last_vision_grade(
        &self,
        printer_id: &str,
        grade: IsoGrade,
    ) -> Result<(), EdgeError> {
        let pid = printer_id.to_owned();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let changed = conn
                .execute(
                    "UPDATE printer_endpoints SET last_vision_grade = ?1, updated_at = ?2
                     WHERE id = ?3",
                    params![grade.as_str(), now_str, pid],
                )
                .map_err(|err| map_sqlite_err("failed to update last vision grade", &err))?;
            if changed == 0 {
                return Err(EdgeError::NotFound(format!(
                    "printer endpoint `{pid}` not found"
                )));
            }
            Ok(())
        })
    }

    /// Returns the latest overall vision grade of a printer endpoint.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] when the endpoint does not exist, or
    /// [`EdgeError::Storage`] on SQLite error.
    pub fn printer_last_vision_grade(
        &self,
        printer_id: &str,
    ) -> Result<Option<IsoGrade>, EdgeError> {
        let pid = printer_id.to_owned();
        self.run_read(move |conn| {
            let row: Option<Option<String>> = conn
                .query_row(
                    "SELECT last_vision_grade FROM printer_endpoints WHERE id = ?1",
                    params![pid],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to read last vision grade", &err))?;
            match row {
                None => Err(EdgeError::NotFound(format!(
                    "printer endpoint `{pid}` not found"
                ))),
                Some(None) => Ok(None),
                Some(Some(letter)) => letter.parse().map(Some),
            }
        })
    }

    /// Creates a label template record in `templates`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on empty fields or [`EdgeError::Conflict`] on duplicates.
    pub fn create_template(&self, input: CreateTemplateInput) -> Result<TemplateRecord, EdgeError> {
        if input.slug.trim().is_empty() || input.name.trim().is_empty() {
            return Err(EdgeError::BadRequest(
                "template slug and name must not be empty".to_owned(),
            ));
        }
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let id = match input.id {
                Some(explicit) if !explicit.trim().is_empty() => explicit,
                _ => generate_id("tpl")?,
            };
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin create_template tx", &err))?;
            tx.execute(
                "INSERT INTO templates (id, tenant_id, slug, name, description, active_commit_id, lifecycle_state, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, 'DRAFT', ?6, ?7)",
                params![
                    id,
                    input.tenant_id,
                    input.slug,
                    input.name,
                    input.description,
                    now_str,
                    now_str
                ],
            )
            .map_err(|err| map_sqlite_err("failed to insert template", &err))?;
            let mutation = DomainMutation::TemplateSynced {
                template_id: id.clone(),
                commit_id: None,
                lifecycle_state: LifecycleState::Draft,
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit template", &err))?;
            hook.after_mutation(&mutation);

            Ok(TemplateRecord {
                id,
                tenant_id: input.tenant_id,
                slug: input.slug,
                name: input.name,
                description: input.description,
                active_commit_id: None,
                lifecycle_state: LifecycleState::Draft,
                created_at: now_str.clone(),
                updated_at: now_str,
            })
        })
    }

    /// Lists all label templates ordered by creation time.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_templates(&self) -> Result<Vec<TemplateRecord>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, tenant_id, slug, name, description, active_commit_id, lifecycle_state, created_at, updated_at
                     FROM templates ORDER BY created_at ASC, id ASC",
                )
                .map_err(|err| map_sqlite_err("failed to prepare list_templates", &err))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, String>(8)?,
                    ))
                })
                .map_err(|err| map_sqlite_err("failed to query templates", &err))?;
            let mut out = Vec::new();
            for row_res in rows {
                let (
                    id,
                    tenant_id,
                    slug,
                    name,
                    description,
                    active_commit_id,
                    state_raw,
                    created_at,
                    updated_at,
                ) = row_res
                    .map_err(|err| map_sqlite_err("failed to decode template row", &err))?;
                out.push(TemplateRecord {
                    id,
                    tenant_id,
                    slug,
                    name,
                    description,
                    active_commit_id,
                    lifecycle_state: LifecycleState::parse_db(&state_raw)?,
                    created_at,
                    updated_at,
                });
            }
            Ok(out)
        })
    }

    /// Commits an immutable template revision in `template_commits`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Conflict`] on duplicate content hash or missing template.
    pub fn create_template_commit(
        &self,
        input: CreateTemplateCommitInput,
    ) -> Result<TemplateCommitRecord, EdgeError> {
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let id = match input.id {
                Some(explicit) if !explicit.trim().is_empty() => explicit,
                _ => generate_id("cmt")?,
            };
            let full_hash = compute_content_hash(&input.ir_payload);
            let now_str = format_unix_ms_rfc3339(now_ms);

            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin template_commit tx", &err))?;
            tx.execute(
                "INSERT INTO template_commits (id, template_id, parent_commit_id, content_hash, ir_payload, author_id, commit_message, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    input.template_id,
                    input.parent_commit_id,
                    full_hash.as_bytes().as_slice(),
                    input.ir_payload,
                    input.author_id,
                    input.commit_message,
                    now_str
                ],
            )
            .map_err(|err| map_sqlite_err("failed to insert template commit", &err))?;

            if input.activate {
                tx.execute(
                    "UPDATE templates SET active_commit_id = ?1, lifecycle_state = 'APPROVED_PROD', updated_at = ?2 WHERE id = ?3",
                    params![id, now_str, input.template_id],
                )
                .map_err(|err| map_sqlite_err("failed to activate template commit", &err))?;
            }
            let mutation = DomainMutation::TemplateSynced {
                template_id: input.template_id.clone(),
                commit_id: Some(id.clone()),
                lifecycle_state: if input.activate {
                    LifecycleState::ApprovedProd
                } else {
                    LifecycleState::Draft
                },
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit template_commit", &err))?;
            hook.after_mutation(&mutation);

            Ok(TemplateCommitRecord {
                id,
                template_id: input.template_id,
                parent_commit_id: input.parent_commit_id,
                content_hash_hex: encode_hex(full_hash.as_bytes()),
                author_id: input.author_id,
                commit_message: input.commit_message,
                created_at: now_str,
            })
        })
    }

    /// Atomically reserves a print job or resolves an `Idempotency-Key` replay/conflict.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] or [`EdgeError::Conflict`] on SQLite failures.
    pub fn reserve_print_job(
        &self,
        input: ReservePrintJobInput,
    ) -> Result<IdempotencyReservation, EdgeError> {
        if input.idempotency_key.trim().is_empty() {
            return Err(EdgeError::BadRequest(
                "idempotency_key must not be empty".to_owned(),
            ));
        }

        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin reserve_print_job tx", &err))?;

            let existing: Option<(PrintJobRecord, Vec<u8>)> = tx
                .query_row(
                    "SELECT pj.id, pj.idempotency_key, pj.template_commit_id, pj.pool_id, pj.printer_endpoint_id,
                            pj.quantity, pj.printed_count, pj.status, pj.source, pj.error_message, pj.created_at, pj.updated_at,
                            (SELECT pl.entry_hash FROM print_ledger pl
                             WHERE pl.job_id = pj.id AND pl.event_type = 'PRINT_COMPLETED'
                             ORDER BY pl.seq_no DESC LIMIT 1),
                            (SELECT COUNT(*) FROM print_ledger pl
                             WHERE pl.job_id = pj.id AND pl.event_type = 'VOID_RFID'),
                            pj.payload_hash
                     FROM print_jobs pj WHERE pj.idempotency_key = ?1",
                    params![input.idempotency_key],
                    |r| {
                        let rec = decode_print_job_row(r)?;
                        let hash: Vec<u8> = r.get(14)?;
                        Ok((rec, hash))
                    },
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to check idempotency_key", &err))?;

            if let Some((record, existing_hash)) = existing {
                tx.commit()
                    .map_err(|err| map_sqlite_err("failed to commit idempotency read", &err))?;
                if existing_hash.as_slice() == input.payload_hash.as_slice() {
                    return Ok(IdempotencyReservation::Replay(record));
                }
                return Ok(IdempotencyReservation::Conflict {
                    existing_job_id: record.id,
                });
            }

            let job_id = generate_id("job")?;
            let now_str = format_unix_ms_rfc3339(now_ms);
            tx.execute(
                "INSERT INTO print_jobs (
                    id, idempotency_key, payload_hash, template_commit_id, pool_id,
                    printer_endpoint_id, quantity, printed_count, status, source,
                    error_message, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, 0, 'DISPATCHING', ?7, NULL, ?8, ?9)",
                params![
                    job_id,
                    input.idempotency_key,
                    input.payload_hash.as_slice(),
                    input.template_commit_id,
                    input.pool_id,
                    i64::from(input.quantity),
                    input.source,
                    now_str,
                    now_str
                ],
            )
            .map_err(|err| map_sqlite_err("failed to insert print_job", &err))?;
            let mutation = DomainMutation::PrintJobTransition {
                job_id: job_id.clone(),
                pool_id: input.pool_id.clone(),
                status: "DISPATCHING".to_owned(),
                printed_count: 0,
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit print_job reservation", &err))?;
            hook.after_mutation(&mutation);

            Ok(IdempotencyReservation::Created(PrintJobRecord {
                id: job_id,
                idempotency_key: input.idempotency_key,
                template_commit_id: input.template_commit_id,
                pool_id: input.pool_id,
                printer_endpoint_id: None,
                quantity: input.quantity,
                printed_count: 0,
                void_count: 0,
                status: "DISPATCHING".to_owned(),
                source: input.source,
                error_message: None,
                ledger_ref: None,
                created_at: now_str.clone(),
                updated_at: now_str,
            }))
        })
    }

    fn transition_print_job(
        &self,
        lookup: PrintJobLookup,
        outcome: PrintJobOutcome,
    ) -> Result<(), EdgeError> {
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx_name = match &outcome {
                PrintJobOutcome::Completed { .. } => "complete_print_job",
                PrintJobOutcome::Failed { .. } => "fail_print_job",
            };
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err(&format!("failed to begin {tx_name} tx"), &err))?;

            let (job_id, pool_id) = match lookup {
                PrintJobLookup::Id(jid) => {
                    let pool_id: String = tx
                        .query_row(
                            "SELECT pool_id FROM print_jobs WHERE id = ?1",
                            params![jid],
                            |r| r.get(0),
                        )
                        .optional()
                        .map_err(|err| map_sqlite_err("failed to look up print_job pool", &err))?
                        .unwrap_or_default();
                    (jid, pool_id)
                }
                PrintJobLookup::IdempotencyKey(key) => {
                    let Some((jid, pool_id)): Option<(String, String)> = tx
                        .query_row(
                            "SELECT id, pool_id FROM print_jobs WHERE idempotency_key = ?1",
                            params![key],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()
                        .map_err(|err| {
                            map_sqlite_err("failed to look up print_job by key", &err)
                        })?
                    else {
                        return Err(EdgeError::NotFound(format!(
                            "unknown print job for idempotency_key `{key}`"
                        )));
                    };
                    (jid, pool_id)
                }
            };

            let (status, printed_count) = match outcome {
                PrintJobOutcome::Completed {
                    printer_endpoint_id,
                    printed_count,
                } => {
                    // The printer may have been removed while it printed this job.
                    tx.execute(
                        "UPDATE print_jobs
                         SET status = 'COMPLETED', printed_count = ?1,
                             printer_endpoint_id = (SELECT id FROM printer_endpoints WHERE id = ?2),
                             updated_at = ?3
                         WHERE id = ?4",
                        params![
                            i64::from(printed_count),
                            printer_endpoint_id,
                            now_str,
                            job_id
                        ],
                    )
                    .map_err(|err| map_sqlite_err("failed to complete print_job", &err))?;
                    ("COMPLETED", printed_count)
                }
                PrintJobOutcome::Failed { error_message } => {
                    tx.execute(
                        "UPDATE print_jobs
                         SET status = 'FAILED', error_message = ?1, updated_at = ?2
                         WHERE id = ?3",
                        params![error_message, now_str, job_id],
                    )
                    .map_err(|err| map_sqlite_err("failed to mark print_job failed", &err))?;
                    ("FAILED", 0)
                }
            };

            let mutation = DomainMutation::PrintJobTransition {
                job_id,
                pool_id,
                status: status.to_owned(),
                printed_count,
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err(&format!("failed to commit {tx_name}"), &err))?;
            hook.after_mutation(&mutation);
            Ok(())
        })
    }

    /// Marks a print job as completed with its printed label count.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite error.
    pub fn complete_print_job(
        &self,
        job_id: &str,
        printer_endpoint_id: Option<&str>,
        printed_count: u32,
    ) -> Result<(), EdgeError> {
        self.transition_print_job(
            PrintJobLookup::Id(job_id.to_owned()),
            PrintJobOutcome::Completed {
                printer_endpoint_id: printer_endpoint_id.map(ToOwned::to_owned),
                printed_count,
            },
        )
    }

    /// Marks a print job as completed by its `idempotency_key`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if no job exists for `idempotency_key`, or
    /// [`EdgeError::Storage`] on SQLite error.
    pub fn complete_print_job_by_idempotency_key(
        &self,
        idempotency_key: &str,
        printer_endpoint_id: Option<&str>,
        printed_count: u32,
    ) -> Result<(), EdgeError> {
        self.transition_print_job(
            PrintJobLookup::IdempotencyKey(idempotency_key.to_owned()),
            PrintJobOutcome::Completed {
                printer_endpoint_id: printer_endpoint_id.map(ToOwned::to_owned),
                printed_count,
            },
        )
    }

    /// Marks a print job as failed with an error message.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite error.
    pub fn fail_print_job(&self, job_id: &str, error_message: &str) -> Result<(), EdgeError> {
        self.transition_print_job(
            PrintJobLookup::Id(job_id.to_owned()),
            PrintJobOutcome::Failed {
                error_message: error_message.to_owned(),
            },
        )
    }

    /// Marks a print job as failed by its `idempotency_key`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if no job exists for `idempotency_key`, or
    /// [`EdgeError::Storage`] on SQLite error.
    pub fn fail_print_job_by_idempotency_key(
        &self,
        idempotency_key: &str,
        error_message: &str,
    ) -> Result<(), EdgeError> {
        self.transition_print_job(
            PrintJobLookup::IdempotencyKey(idempotency_key.to_owned()),
            PrintJobOutcome::Failed {
                error_message: error_message.to_owned(),
            },
        )
    }

    /// Marks a print job as paused, waiting for an RFID-capable printer.
    ///
    /// `printed_count` is the number of labels verified before the pause.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite error.
    pub fn pause_print_job(
        &self,
        job_id: &str,
        reason: &str,
        printed_count: u32,
    ) -> Result<(), EdgeError> {
        let jid = job_id.to_owned();
        let msg = reason.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin pause_print_job tx", &err))?;
            let pool_id: String = tx
                .query_row(
                    "SELECT pool_id FROM print_jobs WHERE id = ?1",
                    params![jid],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to look up print_job pool", &err))?
                .unwrap_or_default();
            tx.execute(
                "UPDATE print_jobs
                 SET status = 'PAUSED', error_message = ?1, printed_count = ?2, updated_at = ?3
                 WHERE id = ?4",
                params![msg, i64::from(printed_count), now_str, jid],
            )
            .map_err(|err| map_sqlite_err("failed to mark print_job paused", &err))?;
            let mutation = DomainMutation::PrintJobTransition {
                job_id: jid,
                pool_id,
                status: "PAUSED".to_owned(),
                printed_count,
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit pause_print_job", &err))?;
            hook.after_mutation(&mutation);
            Ok(())
        })
    }

    /// Atomically transitions a `PAUSED` print job back to `DISPATCHING` for resume.
    ///
    /// Returns [`EdgeError::NotFound`] when the job does not exist, or
    /// [`EdgeError::Conflict`] when the job is not currently in `PAUSED` state.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`], [`EdgeError::Conflict`], or [`EdgeError::Storage`].
    pub fn claim_paused_print_job(&self, job_id: &str) -> Result<PrintJobRecord, EdgeError> {
        let jid = job_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin claim_paused_print_job tx", &err))?;
            let existing: Option<PrintJobRecord> = tx
                .query_row(
                    "SELECT pj.id, pj.idempotency_key, pj.template_commit_id, pj.pool_id, pj.printer_endpoint_id,
                            pj.quantity, pj.printed_count, pj.status, pj.source, pj.error_message, pj.created_at, pj.updated_at,
                            (SELECT pl.entry_hash FROM print_ledger pl
                             WHERE pl.job_id = pj.id AND pl.event_type = 'PRINT_COMPLETED'
                             ORDER BY pl.seq_no DESC LIMIT 1),
                            (SELECT COUNT(*) FROM print_ledger pl
                             WHERE pl.job_id = pj.id AND pl.event_type = 'VOID_RFID')
                     FROM print_jobs pj WHERE pj.id = ?1",
                    params![jid],
                    decode_print_job_row,
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to fetch print_job for resume", &err))?;
            let Some(mut job) = existing else {
                return Err(EdgeError::NotFound(format!("print job `{jid}` not found")));
            };
            if job.status != "PAUSED" {
                return Err(EdgeError::Conflict(format!(
                    "print job `{}` is in state `{}` and cannot be resumed (must be PAUSED)",
                    job.id, job.status
                )));
            }
            let updated = tx
                .execute(
                    "UPDATE print_jobs
                     SET status = 'DISPATCHING', error_message = NULL, updated_at = ?1
                     WHERE id = ?2 AND status = 'PAUSED'",
                    params![now_str, jid],
                )
                .map_err(|err| map_sqlite_err("failed to transition paused print_job", &err))?;
            if updated != 1 {
                return Err(EdgeError::Conflict(format!(
                    "print job `{}` is no longer PAUSED",
                    job.id
                )));
            }
            let mutation = DomainMutation::PrintJobTransition {
                job_id: job.id.clone(),
                pool_id: job.pool_id.clone(),
                status: "DISPATCHING".to_owned(),
                printed_count: job.printed_count,
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit claim_paused_print_job", &err))?;
            hook.after_mutation(&mutation);
            "DISPATCHING".clone_into(&mut job.status);
            job.error_message = None;
            job.updated_at = now_str;
            Ok(job)
        })
    }

    /// Transitions a non-terminal print job to `CANCELLED`.
    ///
    /// Returns `Ok(None)` when the job does not exist, `Ok(Some(job))` when cancelled or
    /// already `CANCELLED`, and [`EdgeError::Conflict`] when the job is already `COMPLETED`
    /// or `FAILED`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Conflict`] on terminal jobs or [`EdgeError::Storage`] on SQLite error.
    pub fn cancel_print_job(&self, job_id: &str) -> Result<Option<PrintJobRecord>, EdgeError> {
        let jid = job_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin cancel_print_job tx", &err))?;
            let existing: Option<PrintJobRecord> = tx
                .query_row(
                    "SELECT pj.id, pj.idempotency_key, pj.template_commit_id, pj.pool_id, pj.printer_endpoint_id,
                            pj.quantity, pj.printed_count, pj.status, pj.source, pj.error_message, pj.created_at, pj.updated_at,
                            (SELECT pl.entry_hash FROM print_ledger pl
                             WHERE pl.job_id = pj.id AND pl.event_type = 'PRINT_COMPLETED'
                             ORDER BY pl.seq_no DESC LIMIT 1),
                            (SELECT COUNT(*) FROM print_ledger pl
                             WHERE pl.job_id = pj.id AND pl.event_type = 'VOID_RFID')
                     FROM print_jobs pj WHERE pj.id = ?1",
                    params![jid],
                    decode_print_job_row,
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to fetch print_job for cancel", &err))?;
            let Some(mut job) = existing else {
                return Ok(None);
            };
            if job.status == "CANCELLED" {
                return Ok(Some(job));
            }
            if matches!(job.status.as_str(), "COMPLETED" | "FAILED") {
                return Err(EdgeError::Conflict(format!(
                    "print job `{}` is already in terminal state `{}`",
                    job.id, job.status
                )));
            }
            tx.execute(
                "UPDATE print_jobs SET status = 'CANCELLED', updated_at = ?1 WHERE id = ?2",
                params![now_str, jid],
            )
            .map_err(|err| map_sqlite_err("failed to mark print_job cancelled", &err))?;
            tx.execute("DELETE FROM rfid_paused_jobs WHERE job_id = ?1", params![jid])
                .map_err(|err| {
                    map_sqlite_err("failed to clear paused RFID state on cancel", &err)
                })?;
            let mutation = DomainMutation::PrintJobTransition {
                job_id: job.id.clone(),
                pool_id: job.pool_id.clone(),
                status: "CANCELLED".to_owned(),
                printed_count: job.printed_count,
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit cancel_print_job", &err))?;
            hook.after_mutation(&mutation);
            "CANCELLED".clone_into(&mut job.status);
            job.updated_at = now_str;
            Ok(Some(job))
        })
    }

    /// Fetches a single print job by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_print_job(&self, job_id: &str) -> Result<Option<PrintJobRecord>, EdgeError> {
        let jid = job_id.to_owned();
        self.run_read(move |conn| {
            conn.query_row(
                "SELECT pj.id, pj.idempotency_key, pj.template_commit_id, pj.pool_id, pj.printer_endpoint_id,
                        pj.quantity, pj.printed_count, pj.status, pj.source, pj.error_message, pj.created_at, pj.updated_at,
                        (SELECT pl.entry_hash FROM print_ledger pl
                         WHERE pl.job_id = pj.id AND pl.event_type = 'PRINT_COMPLETED'
                         ORDER BY pl.seq_no DESC LIMIT 1),
                        (SELECT COUNT(*) FROM print_ledger pl
                         WHERE pl.job_id = pj.id AND pl.event_type = 'VOID_RFID')
                 FROM print_jobs pj WHERE pj.id = ?1",
                params![jid],
                decode_print_job_row,
            )
            .optional()
            .map_err(|err| map_sqlite_err("failed to fetch print_job", &err))
        })
    }

    /// Resolves a template's active commit identifier by template ID or slug.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn resolve_template_active_commit(
        &self,
        template_id_or_slug: &str,
    ) -> Result<Option<String>, EdgeError> {
        let key = template_id_or_slug.to_owned();
        self.run_read(move |conn| {
            conn.query_row(
                "SELECT active_commit_id FROM templates WHERE id = ?1 OR slug = ?1 LIMIT 1",
                params![key],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(|err| map_sqlite_err("failed to resolve template active commit", &err))
        })
    }

    /// Creates and persists a new Watched Folder rule in `edge_watched_folder_rules`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid rule parameters, [`EdgeError::Conflict`]
    /// on duplicate rule names or missing pool references, or [`EdgeError::Storage`] on SQLite failure.
    pub fn create_watched_folder_rule(
        &self,
        input: CreateWatchedFolderRuleInput,
    ) -> Result<WatchedFolderRuleRecord, EdgeError> {
        validate_watched_folder_fields(
            &input.name,
            &input.directory_path,
            &input.template_id,
            &input.pool_id,
        )?;
        let mapping_json = serde_json::to_string(&input.field_mapping)
            .map_err(|err| EdgeError::BadRequest(format!("invalid field mapping JSON: {err}")))?;
        let rule_id = match input.id {
            Some(id) if !id.trim().is_empty() => id.trim().to_owned(),
            _ => generate_id("wf")?,
        };
        let name = input.name.trim().to_owned();
        let directory_path = input.directory_path.trim().to_owned();
        let template_id = input.template_id.trim().to_owned();
        let pool_id = input.pool_id.trim().to_owned();
        let format_db = input.file_format.as_db_str();
        let enabled_int: i64 = i64::from(input.enabled);
        let file_format = input.file_format;
        let field_mapping = input.field_mapping;
        let enabled = input.enabled;

        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin watched folder insert tx", &err))?;
            tx.execute(
                "INSERT INTO edge_watched_folder_rules
                 (id, name, directory_path, file_format, template_id, pool_id,
                  field_mapping_json, enabled, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                params![
                    rule_id,
                    name,
                    directory_path,
                    format_db,
                    template_id,
                    pool_id,
                    mapping_json,
                    enabled_int,
                    now_str,
                ],
            )
            .map_err(|err| map_sqlite_err("failed to insert watched folder rule", &err))?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit watched folder rule", &err))?;

            Ok(WatchedFolderRuleRecord {
                id: rule_id,
                name,
                directory_path,
                file_format,
                template_id,
                pool_id,
                field_mapping,
                enabled,
                created_at: now_str.clone(),
                updated_at: now_str,
            })
        })
    }

    /// Fetches a single Watched Folder rule by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query or JSON decode failure.
    pub fn get_watched_folder_rule(
        &self,
        rule_id: &str,
    ) -> Result<Option<WatchedFolderRuleRecord>, EdgeError> {
        let id = rule_id.to_owned();
        self.run_read(move |conn| {
            let row = conn
                .query_row(
                    "SELECT id, name, directory_path, file_format, template_id, pool_id,
                            field_mapping_json, enabled, created_at, updated_at
                     FROM edge_watched_folder_rules WHERE id = ?1",
                    params![id],
                    extract_watched_folder_raw,
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to fetch watched folder rule", &err))?;
            row.map(decode_watched_folder_raw).transpose()
        })
    }

    /// Lists all persisted Watched Folder rules ordered by creation timestamp.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query or JSON decode failure.
    pub fn list_watched_folder_rules(&self) -> Result<Vec<WatchedFolderRuleRecord>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, directory_path, file_format, template_id, pool_id,
                            field_mapping_json, enabled, created_at, updated_at
                     FROM edge_watched_folder_rules ORDER BY created_at ASC, id ASC",
                )
                .map_err(|err| map_sqlite_err("failed to prepare list watched folders", &err))?;
            let rows = stmt
                .query_map([], extract_watched_folder_raw)
                .map_err(|err| map_sqlite_err("failed to query watched folders", &err))?;
            let mut out = Vec::new();
            for row in rows {
                let raw =
                    row.map_err(|err| map_sqlite_err("failed to read watched folder row", &err))?;
                out.push(decode_watched_folder_raw(raw)?);
            }
            Ok(out)
        })
    }

    /// Updates an existing Watched Folder rule in `edge_watched_folder_rules`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the rule does not exist, [`EdgeError::BadRequest`]
    /// on invalid parameters, or [`EdgeError::Conflict`]/[`EdgeError::Storage`] on SQLite error.
    pub fn update_watched_folder_rule(
        &self,
        rule_id: &str,
        input: UpdateWatchedFolderRuleInput,
    ) -> Result<WatchedFolderRuleRecord, EdgeError> {
        validate_watched_folder_fields(
            &input.name,
            &input.directory_path,
            &input.template_id,
            &input.pool_id,
        )?;
        let mapping_json = serde_json::to_string(&input.field_mapping)
            .map_err(|err| EdgeError::BadRequest(format!("invalid field mapping JSON: {err}")))?;
        let id = rule_id.to_owned();
        let name = input.name.trim().to_owned();
        let directory_path = input.directory_path.trim().to_owned();
        let template_id = input.template_id.trim().to_owned();
        let pool_id = input.pool_id.trim().to_owned();
        let format_db = input.file_format.as_db_str();
        let enabled_int: i64 = i64::from(input.enabled);
        let file_format = input.file_format;
        let field_mapping = input.field_mapping;
        let enabled = input.enabled;

        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin watched folder update tx", &err))?;
            let created_at: Option<String> = tx
                .query_row(
                    "SELECT created_at FROM edge_watched_folder_rules WHERE id = ?1",
                    params![id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to lookup watched folder rule", &err))?;
            let Some(created_at) = created_at else {
                return Err(EdgeError::NotFound(format!(
                    "watched folder rule `{id}` not found"
                )));
            };

            tx.execute(
                "UPDATE edge_watched_folder_rules
                 SET name = ?1, directory_path = ?2, file_format = ?3, template_id = ?4,
                     pool_id = ?5, field_mapping_json = ?6, enabled = ?7, updated_at = ?8
                 WHERE id = ?9",
                params![
                    name,
                    directory_path,
                    format_db,
                    template_id,
                    pool_id,
                    mapping_json,
                    enabled_int,
                    now_str,
                    id,
                ],
            )
            .map_err(|err| map_sqlite_err("failed to update watched folder rule", &err))?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit watched folder update", &err))?;

            Ok(WatchedFolderRuleRecord {
                id,
                name,
                directory_path,
                file_format,
                template_id,
                pool_id,
                field_mapping,
                enabled,
                created_at,
                updated_at: now_str,
            })
        })
    }

    /// Deletes a Watched Folder rule by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the rule does not exist, or [`EdgeError::Storage`] on SQLite error.
    pub fn delete_watched_folder_rule(&self, rule_id: &str) -> Result<(), EdgeError> {
        let id = rule_id.to_owned();
        self.run_write(move |conn, _, _, _, _, _| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin watched folder delete tx", &err))?;
            let affected = tx
                .execute(
                    "DELETE FROM edge_watched_folder_rules WHERE id = ?1",
                    params![id],
                )
                .map_err(|err| map_sqlite_err("failed to delete watched folder rule", &err))?;
            if affected == 0 {
                return Err(EdgeError::NotFound(format!(
                    "watched folder rule `{id}` not found"
                )));
            }
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit watched folder delete", &err))?;
            Ok(())
        })
    }

    /// Creates or updates a persisted MQTT broker configuration in `edge_mqtt_configs`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid fields or [`EdgeError::Storage`] on
    /// SQLite failure.
    pub fn upsert_mqtt_config(
        &self,
        input: UpsertMqttConfigInput,
    ) -> Result<MqttConfigRecord, EdgeError> {
        let validated = validate_mqtt_config_input(input)?;
        self.run_write(move |conn, _, now_ms, _, _, _| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin upsert_mqtt_config tx", &err))?;

            let existing: Option<(String, String)> = tx
                .query_row(
                    "SELECT id, created_at FROM edge_mqtt_configs WHERE name = ?1",
                    params![validated.name],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to query edge_mqtt_configs", &err))?;

            let (id, created_at) = if let Some((existing_id, existing_created)) = existing {
                tx.execute(
                    "UPDATE edge_mqtt_configs
                     SET site_id = ?1, broker_host = ?2, broker_port = ?3, client_id = ?4,
                         use_tls = ?5, subscribe_topic = ?6, telemetry_topic = ?7,
                         events_topic = ?8, qos = ?9, enabled = ?10, updated_at = ?11
                     WHERE id = ?12",
                    params![
                        validated.site_id,
                        validated.broker_host,
                        i64::from(validated.broker_port),
                        validated.client_id,
                        i64::from(validated.use_tls),
                        validated.subscribe_topic,
                        validated.telemetry_topic,
                        validated.events_topic,
                        i64::from(validated.qos),
                        i64::from(validated.enabled),
                        now_str,
                        existing_id,
                    ],
                )
                .map_err(|err| map_sqlite_err("failed to update edge_mqtt_configs", &err))?;
                (existing_id, existing_created)
            } else {
                let id = match validated.explicit_id {
                    Some(v) => v,
                    None => generate_id("mqtt")?,
                };
                tx.execute(
                    "INSERT INTO edge_mqtt_configs (
                        id, name, site_id, broker_host, broker_port, client_id, use_tls,
                        subscribe_topic, telemetry_topic, events_topic, qos, enabled,
                        created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                    params![
                        id,
                        validated.name,
                        validated.site_id,
                        validated.broker_host,
                        i64::from(validated.broker_port),
                        validated.client_id,
                        i64::from(validated.use_tls),
                        validated.subscribe_topic,
                        validated.telemetry_topic,
                        validated.events_topic,
                        i64::from(validated.qos),
                        i64::from(validated.enabled),
                        now_str,
                        now_str,
                    ],
                )
                .map_err(|err| map_sqlite_err("failed to insert edge_mqtt_configs", &err))?;
                (id, now_str.clone())
            };

            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit upsert_mqtt_config", &err))?;

            Ok(MqttConfigRecord {
                id,
                name: validated.name,
                site_id: validated.site_id,
                broker_host: validated.broker_host,
                broker_port: validated.broker_port,
                client_id: validated.client_id,
                use_tls: validated.use_tls,
                subscribe_topic: validated.subscribe_topic,
                telemetry_topic: validated.telemetry_topic,
                events_topic: validated.events_topic,
                qos: validated.qos,
                enabled: validated.enabled,
                created_at,
                updated_at: now_str,
            })
        })
    }

    /// Fetches a persisted MQTT broker configuration by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_mqtt_config(&self, id: &str) -> Result<Option<MqttConfigRecord>, EdgeError> {
        let cid = id.to_owned();
        self.run_read(move |conn| {
            conn.query_row(
                "SELECT id, name, site_id, broker_host, broker_port, client_id, use_tls,
                        subscribe_topic, telemetry_topic, events_topic, qos, enabled,
                        created_at, updated_at
                 FROM edge_mqtt_configs WHERE id = ?1",
                params![cid],
                decode_mqtt_config_row,
            )
            .optional()
            .map_err(|err| map_sqlite_err("failed to fetch edge_mqtt_config", &err))
        })
    }

    /// Lists all persisted MQTT broker configurations ordered by name.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_mqtt_configs(&self) -> Result<Vec<MqttConfigRecord>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, site_id, broker_host, broker_port, client_id, use_tls,
                            subscribe_topic, telemetry_topic, events_topic, qos, enabled,
                            created_at, updated_at
                     FROM edge_mqtt_configs ORDER BY name ASC",
                )
                .map_err(|err| map_sqlite_err("failed to prepare list_mqtt_configs", &err))?;
            let rows = stmt
                .query_map([], decode_mqtt_config_row)
                .map_err(|err| map_sqlite_err("failed to query edge_mqtt_configs", &err))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(
                    row.map_err(|err| map_sqlite_err("failed to decode edge_mqtt_config", &err))?,
                );
            }
            Ok(out)
        })
    }

    /// Deletes a persisted MQTT broker configuration by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure.
    pub fn delete_mqtt_config(&self, id: &str) -> Result<bool, EdgeError> {
        let cid = id.to_owned();
        self.run_write(move |conn, _, _, _, _, _| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin delete_mqtt_config tx", &err))?;
            let affected = tx
                .execute("DELETE FROM edge_mqtt_configs WHERE id = ?1", params![cid])
                .map_err(|err| map_sqlite_err("failed to delete edge_mqtt_config", &err))?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit delete_mqtt_config", &err))?;
            Ok(affected > 0)
        })
    }

    /// Loads a single template record by `template_id`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_template(&self, template_id: &str) -> Result<Option<TemplateRecord>, EdgeError> {
        let tid = template_id.to_owned();
        self.run_read(move |conn| {
            let row = conn
                .query_row(
                    "SELECT id, tenant_id, slug, name, description, active_commit_id, lifecycle_state, created_at, updated_at
                     FROM templates WHERE id = ?1",
                    params![tid],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, String>(6)?,
                            r.get::<_, String>(7)?,
                            r.get::<_, String>(8)?,
                        ))
                    },
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to load template", &err))?;
            row.map(
                |(
                    id,
                    tenant_id,
                    slug,
                    name,
                    description,
                    active_commit_id,
                    state_raw,
                    created_at,
                    updated_at,
                )| {
                    Ok(TemplateRecord {
                        id,
                        tenant_id,
                        slug,
                        name,
                        description,
                        active_commit_id,
                        lifecycle_state: LifecycleState::parse_db(&state_raw)?,
                        created_at,
                        updated_at,
                    })
                },
            )
            .transpose()
        })
    }

    /// Loads the raw stored IR payload bytes for `commit_id`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_template_commit_ir(&self, commit_id: &str) -> Result<Option<Vec<u8>>, EdgeError> {
        let cid = commit_id.to_owned();
        self.run_read(move |conn| {
            conn.query_row(
                "SELECT ir_payload FROM template_commits WHERE id = ?1",
                params![cid],
                |r| r.get(0),
            )
            .optional()
            .map_err(|err| map_sqlite_err("failed to load template commit IR", &err))
        })
    }

    /// Mints a single-use, time-bounded self-describing pairing key in `edge_pairing_tokens`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid TTL/URL inputs or [`EdgeError::Storage`]
    /// on SQLite or entropy errors.
    pub fn create_pairing_token(
        &self,
        name: &str,
        edge_url: &str,
        relay_url: Option<&str>,
        node_id: &str,
        ttl_ms: i64,
        created_by: &str,
    ) -> Result<IssuedPairingKey, EdgeError> {
        if ttl_ms <= 0 || ttl_ms > MAX_PAIRING_KEY_TTL_MS {
            return Err(EdgeError::BadRequest(format!(
                "pairing key TTL must be between 1 ms and {MAX_PAIRING_KEY_TTL_MS} ms"
            )));
        }
        let trimmed_url = edge_url.trim().to_owned();
        if trimmed_url.is_empty() {
            return Err(EdgeError::BadRequest(
                "edge_url must not be empty".to_owned(),
            ));
        }
        let trimmed_node = node_id.trim().to_owned();
        if trimmed_node.is_empty() {
            return Err(EdgeError::BadRequest(
                "node_id must not be empty".to_owned(),
            ));
        }
        let trimmed_name = name.trim().to_owned();
        let trimmed_relay = relay_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let actor = created_by.to_owned();

        self.run_write(move |conn, head, now_ms, _, _, signing_key| {
            let id = generate_id("pair")?;
            let effective_name = if trimmed_name.is_empty() {
                format!("connector-{id}")
            } else {
                trimmed_name
            };
            let raw_token_bytes = random_bytes::<32>()?;
            let raw_token = encode_hex(&raw_token_bytes);
            let token_hash = hash_pairing_token(&raw_token);
            let expires_at_ms = now_ms.saturating_add(ttl_ms);
            let created_at = format_unix_ms_rfc3339(now_ms);
            let expires_at = format_unix_ms_rfc3339(expires_at_ms);

            let pairing_key = encode_pairing_key(&PairingPayload {
                edge_url: trimmed_url.clone(),
                relay_url: trimmed_relay.clone(),
                node_id: trimmed_node.clone(),
                token: raw_token,
            })?;

            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin create_pairing_token tx", &err))?;

            tx.execute(
                "INSERT INTO edge_pairing_tokens (
                    id, name, token_hash, edge_url, relay_url, node_id,
                    created_by, created_at, expires_at, expires_at_ms, consumed_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL)",
                params![
                    id,
                    effective_name,
                    token_hash.as_slice(),
                    trimmed_url,
                    trimmed_relay,
                    trimmed_node,
                    actor,
                    created_at,
                    expires_at,
                    expires_at_ms,
                ],
            )
            .map_err(|err| map_sqlite_err("failed to insert pairing token", &err))?;

            let mut payload = BTreeMap::new();
            payload.insert("pairing_id".to_owned(), CborValue::Text(id.clone()));
            payload.insert("name".to_owned(), CborValue::Text(effective_name));
            payload.insert("node_id".to_owned(), CborValue::Text(trimmed_node.clone()));
            payload.insert("expires_at".to_owned(), CborValue::Text(expires_at.clone()));

            let _ = append_entry_in_tx(
                &tx,
                head,
                LedgerEventInput {
                    event_id: generate_id("evt")?,
                    event_type: "PAIRING_KEY_ISSUED".to_owned(),
                    job_id: None,
                    actor_id: actor,
                    payload,
                },
                now_ms,
                false,
                signing_key,
            )?;

            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit create_pairing_token", &err))?;

            Ok(IssuedPairingKey {
                id,
                pairing_key,
                node_id: trimmed_node,
                edge_url: trimmed_url,
                relay_url: trimmed_relay,
                expires_at,
                expires_at_ms,
            })
        })
    }

    /// Atomically burns a single-use pairing token and issues connector credentials.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Unauthorized`] if the token is unknown, already consumed, or expired,
    /// or [`EdgeError::Storage`] on SQLite or entropy failure.
    pub fn consume_pairing_token(
        &self,
        raw_token: &str,
        connector_name: Option<&str>,
    ) -> Result<PairExchangeResponse, EdgeError> {
        let trimmed = raw_token.trim();
        if trimmed.is_empty() {
            return Err(EdgeError::Unauthorized("empty pairing token".to_owned()));
        }
        let token_hash = hash_pairing_token(trimmed);
        let override_name = connector_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        self.run_write(move |conn, head, now_ms, _, _, signing_key| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin consume_pairing_token tx", &err))?;

            let row = load_pairing_token_row(&tx, &token_hash)?;
            if row.consumed_at.is_some() {
                return Err(EdgeError::Unauthorized(
                    "pairing token has already been used".to_owned(),
                ));
            }
            if row.expires_at_ms <= now_ms {
                return Err(EdgeError::Unauthorized(
                    "pairing token has expired".to_owned(),
                ));
            }

            let now_str = format_unix_ms_rfc3339(now_ms);
            let burned = tx
                .execute(
                    "UPDATE edge_pairing_tokens SET consumed_at = ?1
                     WHERE id = ?2 AND consumed_at IS NULL",
                    params![now_str, row.id],
                )
                .map_err(|err| map_sqlite_err("failed to burn pairing token", &err))?;
            if burned != 1 {
                return Err(EdgeError::Unauthorized(
                    "pairing token has already been used".to_owned(),
                ));
            }

            let api_key_id = generate_id("key")?;
            let (raw_api_key, key_prefix, key_hash) = generate_api_key()?;
            let base_name = override_name.unwrap_or(row.name);
            let key_name = format!(
                "{base_name}-{}",
                api_key_id.chars().rev().take(8).collect::<String>()
            );

            tx.execute(
                "INSERT INTO edge_api_keys (
                    id, name, key_prefix, key_hash, scope, revoked_at, expires_at, last_used_at, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL, ?6)",
                params![
                    api_key_id,
                    key_name,
                    key_prefix,
                    key_hash.as_slice(),
                    ApiKeyScope::Connector.as_str(),
                    now_str,
                ],
            )
            .map_err(|err| map_sqlite_err("failed to insert paired connector API key", &err))?;

            let wh_secret_bytes = random_bytes::<32>()?;
            let webhook_secret = format!("{WEBHOOK_SECRET_PREFIX}{}", encode_hex(&wh_secret_bytes));

            tx.execute(
                "INSERT INTO edge_connector_secrets (api_key_id, webhook_secret, created_at)
                 VALUES (?1, ?2, ?3)",
                params![api_key_id, webhook_secret, now_str],
            )
            .map_err(|err| map_sqlite_err("failed to persist connector webhook secret", &err))?;

            let mut payload = BTreeMap::new();
            payload.insert("pairing_id".to_owned(), CborValue::Text(row.id.clone()));
            payload.insert("api_key_id".to_owned(), CborValue::Text(api_key_id.clone()));
            payload.insert(
                "scope".to_owned(),
                CborValue::Text(ApiKeyScope::Connector.as_str().to_owned()),
            );
            payload.insert("node_id".to_owned(), CborValue::Text(row.node_id.clone()));

            let _ = append_entry_in_tx(
                &tx,
                head,
                LedgerEventInput {
                    event_id: generate_id("evt")?,
                    event_type: "CONNECTOR_PAIRED".to_owned(),
                    job_id: None,
                    actor_id: format!("pairing:{}", row.id),
                    payload,
                },
                now_ms,
                false,
                signing_key,
            )?;

            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit consume_pairing_token", &err))?;

            Ok(PairExchangeResponse {
                node_id: row.node_id,
                edge_url: row.edge_url,
                relay_url: row.relay_url,
                api_key: raw_api_key,
                api_key_id,
                scope: ApiKeyScope::Connector,
                webhook_secret,
            })
        })
    }
    /// Allocates monotonic GS1 SSCC-18 identifiers or validates a caller-supplied SSCC-18.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] for invalid inputs or check digits,
    /// [`EdgeError::Conflict`] if the serial pool is exhausted, or [`EdgeError::Storage`]
    /// on SQLite failures.
    pub fn allocate_sscc(
        &self,
        req: &SsccAllocateRequest,
        edge_node_id: &str,
    ) -> Result<SsccAllocateResponse, EdgeError> {
        if let Some(candidate) = req.sscc.as_deref() {
            return validate_caller_sscc(candidate);
        }

        let extension_digit = req.extension_digit.unwrap_or(0);
        if extension_digit > 9 {
            return Err(EdgeError::BadRequest(format!(
                "extension_digit must be between 0 and 9, got {extension_digit}"
            )));
        }

        let quantity = req.quantity.unwrap_or(1);
        if quantity == 0 || quantity > MAX_SSCC_ALLOCATE_QUANTITY {
            return Err(EdgeError::BadRequest(format!(
                "quantity must be between 1 and {MAX_SSCC_ALLOCATE_QUANTITY}"
            )));
        }
        let qty_i64 = i64::from(quantity);

        let pool_id = req
            .pool_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SSCC_POOL_ID)
            .to_owned();

        let requested_prefix = req
            .company_prefix
            .as_deref()
            .map(str::trim)
            .map(str::to_owned);
        if let Some(prefix) = requested_prefix.as_deref() {
            let _ = validate_company_prefix_and_max_serial(prefix)?;
        }
        let edge_node_id = edge_node_id.to_owned();
        let hook = self.mutation_hook();
        let policy_hub_managed =
            self.serial_pool_policy().mode_for_pool(&pool_id) == SerialPoolMode::HubManaged;

        self.run_write(move |conn, _head, now_ms, _, _, _signing_key| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin allocate_sscc tx", &err))?;

            let now_str = format_unix_ms_rfc3339(now_ms);
            // Lease validity window: 30 days in milliseconds for local offline autonomy.
            let lease_expires_str = format_unix_ms_rfc3339(now_ms + 30 * 24 * 60 * 60 * 1_000);

            let (company_prefix, mut pool_next, max_value, hub_managed) = ensure_sscc_pool_in_tx(
                &tx,
                &pool_id,
                requested_prefix.as_deref(),
                policy_hub_managed,
                &now_str,
            )?;
            let (lease_id, start_serial, new_cursor, remaining_in_lease) =
                reserve_sscc_range_in_tx(
                    &tx,
                    &pool_id,
                    &edge_node_id,
                    &mut pool_next,
                    max_value,
                    qty_i64,
                    hub_managed,
                    &now_str,
                    &lease_expires_str,
                )?;

            let mut ssccs = Vec::with_capacity(usize::try_from(quantity).unwrap_or(1));
            let mut primary_serial_ref = String::new();
            let mut primary_check_digit = 0_u8;

            for offset in 0..qty_i64 {
                let serial = start_serial + offset;
                let (sscc, serial_ref, check_digit) =
                    format_verified_sscc18(extension_digit, &company_prefix, serial)?;
                if offset == 0 {
                    primary_serial_ref = serial_ref;
                    primary_check_digit = check_digit;
                }
                ssccs.push(sscc);
            }

            let mutation = DomainMutation::SerialLeaseConsumed {
                pool_id: pool_id.clone(),
                lease_id: lease_id.clone(),
                start_serial,
                quantity,
                new_cursor,
                remaining_in_lease,
            };
            hook.before_mutation(&mutation)?;

            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit allocate_sscc", &err))?;
            hook.after_mutation(&mutation);

            let primary_sscc = ssccs.first().cloned().unwrap_or_default();
            Ok(SsccAllocateResponse {
                mode: "allocated".to_owned(),
                sscc: primary_sscc,
                ssccs,
                pool_id: Some(pool_id),
                lease_id: Some(lease_id),
                extension_digit,
                company_prefix: Some(company_prefix),
                serial_reference: Some(primary_serial_ref),
                check_digit: primary_check_digit,
                valid: true,
            })
        })
    }

    /// Returns the unused tail of an SSCC reservation to its lease.
    ///
    /// Rewinds the cursor of `lease_id` from `reserved_end` to `first_unused`
    /// only when no later allocation moved it, so a serial is never handed out
    /// twice. `reserved_end` is the cursor the reservation left, one past its
    /// last serial. Returns whether the tail was released.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when `first_unused > reserved_end`, or
    /// [`EdgeError::Storage`] on SQLite failures.
    pub(crate) fn release_sscc_tail(
        &self,
        lease_id: &str,
        first_unused: i64,
        reserved_end: i64,
    ) -> Result<bool, EdgeError> {
        if first_unused > reserved_end {
            return Err(EdgeError::BadRequest(format!(
                "SSCC tail start {first_unused} is past the reservation end {reserved_end}"
            )));
        }
        if first_unused == reserved_end {
            return Ok(false);
        }
        let lease_id = lease_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _head, _now_ms, _, _, _signing_key| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin release_sscc_tail tx", &err))?;
            let released = tx
                .execute(
                    "UPDATE serial_leases SET cursor = ?1, status = 'ACTIVE'
                     WHERE id = ?2 AND cursor = ?3 AND range_start <= ?1",
                    params![first_unused, lease_id, reserved_end],
                )
                .map_err(|err| map_sqlite_err("failed to release SSCC tail", &err))?;
            if released == 1 {
                let mutation = DomainMutation::SerialLeaseTailReleased {
                    lease_id,
                    restored_cursor: first_unused,
                };
                hook.before_mutation(&mutation)?;
                tx.commit()
                    .map_err(|err| map_sqlite_err("failed to commit release_sscc_tail", &err))?;
                hook.after_mutation(&mutation);
                Ok(true)
            } else {
                tx.commit()
                    .map_err(|err| map_sqlite_err("failed to commit release_sscc_tail", &err))?;
                Ok(false)
            }
        })
    }

    /// Marks an existing serial pool as Hub-managed or locally autonomous.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if `pool_id` does not exist, or [`EdgeError::Storage`]
    /// on SQLite failures.
    pub fn set_serial_pool_hub_managed(
        &self,
        pool_id: &str,
        hub_managed: bool,
    ) -> Result<(), EdgeError> {
        let pool_id = pool_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _head, now_ms, _, _, _signing_key| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_sqlite_err("failed to begin set_serial_pool_hub_managed tx", &err)
                })?;
            let now_str = format_unix_ms_rfc3339(now_ms);
            let flag = i64::from(hub_managed);
            let updated = tx
                .execute(
                    "UPDATE serial_pools SET hub_managed = ?1, updated_at = ?2 WHERE id = ?3",
                    params![flag, now_str, pool_id],
                )
                .map_err(|err| map_sqlite_err("failed to update serial_pools.hub_managed", &err))?;
            if updated == 0 {
                return Err(EdgeError::NotFound(format!(
                    "serial pool `{pool_id}` not found"
                )));
            }
            let mutation = DomainMutation::ConfigUpdated {
                resource_kind: "serial_pool".to_owned(),
                resource_id: pool_id,
            };
            hook.before_mutation(&mutation)?;
            tx.commit().map_err(|err| {
                map_sqlite_err("failed to commit set_serial_pool_hub_managed", &err)
            })?;
            hook.after_mutation(&mutation);
            Ok(())
        })
    }

    /// Retires local standalone leases for `pool_id`, marks it Hub-managed, and returns the high-water mark.
    ///
    /// Truncates active local leases to their actually issued upper bound (`cursor - 1`) and
    /// marks them `RELEASED` so subsequent Hub-managed Range Leases starting above the
    /// high-water mark install with zero overlap.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failures.
    pub fn retire_standalone_leases_for_migration(&self, pool_id: &str) -> Result<i64, EdgeError> {
        let pool_id = pool_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(move |conn, _head, now_ms, _, _, _signing_key| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_sqlite_err(
                        "failed to begin retire_standalone_leases_for_migration tx",
                        &err,
                    )
                })?;
            let now_str = format_unix_ms_rfc3339(now_ms);

            let hwm: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(cursor - 1), 0) FROM serial_leases WHERE pool_id = ?1",
                    params![pool_id],
                    |r| r.get(0),
                )
                .map_err(|err| {
                    map_sqlite_err("failed to query standalone high-water mark", &err)
                })?;

            // Remove completely unused local leases and cap partially-used ones at `cursor - 1`.
            tx.execute(
                "DELETE FROM serial_leases
                 WHERE pool_id = ?1 AND status = 'ACTIVE' AND cursor <= range_start",
                params![pool_id],
            )
            .map_err(|err| map_sqlite_err("failed to delete unused standalone leases", &err))?;

            tx.execute(
                "UPDATE serial_leases
                 SET range_end = cursor - 1, status = 'RELEASED'
                 WHERE pool_id = ?1 AND status = 'ACTIVE' AND cursor > range_start",
                params![pool_id],
            )
            .map_err(|err| map_sqlite_err("failed to cap standalone leases", &err))?;

            let _ = tx.execute(
                "UPDATE serial_pools SET hub_managed = 1, updated_at = ?1 WHERE id = ?2",
                params![now_str, pool_id],
            );

            let mutation = DomainMutation::ConfigUpdated {
                resource_kind: "serial_pool".to_owned(),
                resource_id: pool_id,
            };
            hook.before_mutation(&mutation)?;
            tx.commit().map_err(|err| {
                map_sqlite_err(
                    "failed to commit retire_standalone_leases_for_migration",
                    &err,
                )
            })?;
            hook.after_mutation(&mutation);
            Ok(hwm.max(0))
        })
    }

    /// Lists persisted serial leases for `pool_id` ordered by `range_start`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_serial_leases(&self, pool_id: &str) -> Result<Vec<SerialLeaseRecord>, EdgeError> {
        let pool_id = pool_id.to_owned();
        self.run_read(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, pool_id, edge_node_id, range_start, range_end, cursor, leased_at, expires_at, status
                     FROM serial_leases WHERE pool_id = ?1 ORDER BY range_start ASC",
                )
                .map_err(|err| map_sqlite_err("failed to prepare list_serial_leases", &err))?;
            let rows = stmt
                .query_map(params![pool_id], |r| {
                    Ok(SerialLeaseRecord {
                        id: r.get(0)?,
                        pool_id: r.get(1)?,
                        edge_node_id: r.get(2)?,
                        range_start: r.get(3)?,
                        range_end: r.get(4)?,
                        cursor: r.get(5)?,
                        leased_at: r.get(6)?,
                        expires_at: r.get(7)?,
                        status: r.get(8)?,
                    })
                })
                .map_err(|err| map_sqlite_err("failed to query serial_leases", &err))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(
                    row.map_err(|err| map_sqlite_err("failed to decode serial_lease row", &err))?,
                );
            }
            Ok(out)
        })
    }

    /// Loads one reusable fragment by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_fragment(&self, fragment_id: &str) -> Result<Option<FragmentRecord>, EdgeError> {
        let fid = fragment_id.to_owned();
        self.run_read(move |conn| {
            let row = conn
                .query_row(
                    "SELECT id, tenant_id, slug, name, active_commit_id, lifecycle_state, created_at, updated_at
                     FROM fragments WHERE id = ?1",
                    params![fid],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, Option<String>>(4)?,
                            r.get::<_, String>(5)?,
                            r.get::<_, String>(6)?,
                            r.get::<_, String>(7)?,
                        ))
                    },
                )
                .optional()
                .map_err(|err| map_sqlite_err("failed to load fragment", &err))?;
            row.map(
                |(id, tenant_id, slug, name, active_commit_id, state_raw, created_at, updated_at)| {
                    Ok(FragmentRecord {
                        id,
                        tenant_id,
                        slug,
                        name,
                        active_commit_id,
                        lifecycle_state: LifecycleState::parse_db(&state_raw)?,
                        created_at,
                        updated_at,
                    })
                },
            )
            .transpose()
        })
    }

    /// Lists all reusable fragments ordered by creation time.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_fragments(&self) -> Result<Vec<FragmentRecord>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, tenant_id, slug, name, active_commit_id, lifecycle_state, created_at, updated_at
                     FROM fragments ORDER BY created_at ASC, id ASC",
                )
                .map_err(|err| map_sqlite_err("failed to prepare list_fragments", &err))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                    ))
                })
                .map_err(|err| map_sqlite_err("failed to query fragments", &err))?;
            let mut out = Vec::new();
            for row_res in rows {
                let (
                    id,
                    tenant_id,
                    slug,
                    name,
                    active_commit_id,
                    state_raw,
                    created_at,
                    updated_at,
                ) = row_res
                    .map_err(|err| map_sqlite_err("failed to decode fragment row", &err))?;
                out.push(FragmentRecord {
                    id,
                    tenant_id,
                    slug,
                    name,
                    active_commit_id,
                    lifecycle_state: LifecycleState::parse_db(&state_raw)?,
                    created_at,
                    updated_at,
                });
            }
            Ok(out)
        })
    }

    /// Loads the raw stored IR payload bytes for a fragment commit.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_fragment_commit_ir(&self, commit_id: &str) -> Result<Option<Vec<u8>>, EdgeError> {
        let cid = commit_id.to_owned();
        self.run_read(move |conn| {
            conn.query_row(
                "SELECT ir_payload FROM fragment_commits WHERE id = ?1",
                params![cid],
                |r| r.get(0),
            )
            .optional()
            .map_err(|err| map_sqlite_err("failed to load fragment commit IR", &err))
        })
    }

    /// Installs or updates a Hub-synced template and its verified 64-byte `SHA-512` commit.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on empty identifiers or `content_hash` mismatch,
    /// or [`EdgeError::Storage`] on SQLite failures.
    pub fn install_synced_template(
        &self,
        install: SyncedTemplateInstall,
    ) -> Result<TemplateRecord, EdgeError> {
        if install.template_id.trim().is_empty()
            || install.commit_id.trim().is_empty()
            || install.slug.trim().is_empty()
            || install.name.trim().is_empty()
        {
            return Err(EdgeError::BadRequest(
                "synced template id, commit_id, slug, and name must not be empty".to_owned(),
            ));
        }
        let computed = compute_content_hash(&install.ir_payload);
        if install.content_hash.as_slice() != computed.as_bytes() {
            return Err(EdgeError::BadRequest(
                "synced template content_hash does not match SHA-512 digest of ir_payload"
                    .to_owned(),
            ));
        }
        let hook = self.mutation_hook();
        self.run_write(move |conn, _head, now_ms, _, _, _signing_key| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_sqlite_err("failed to begin install_synced_template tx", &err)
                })?;

            let (created_at, next_active_commit) =
                upsert_synced_template_in_tx(&tx, &install, computed.as_bytes(), &now_str)?;

            let mutation = DomainMutation::TemplateSynced {
                template_id: install.template_id.clone(),
                commit_id: Some(install.commit_id),
                lifecycle_state: install.lifecycle_state,
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit install_synced_template", &err))?;
            hook.after_mutation(&mutation);

            Ok(TemplateRecord {
                id: install.template_id,
                tenant_id: install.tenant_id,
                slug: install.slug,
                name: install.name,
                description: install.description,
                active_commit_id: next_active_commit,
                lifecycle_state: install.lifecycle_state,
                created_at,
                updated_at: now_str,
            })
        })
    }

    /// Installs or updates a Hub-synced fragment and its verified 64-byte `SHA-512` commit.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on empty identifiers or `content_hash` mismatch,
    /// or [`EdgeError::Storage`] on SQLite failures.
    pub fn install_synced_fragment(
        &self,
        install: SyncedFragmentInstall,
    ) -> Result<FragmentRecord, EdgeError> {
        if install.fragment_id.trim().is_empty()
            || install.commit_id.trim().is_empty()
            || install.slug.trim().is_empty()
            || install.name.trim().is_empty()
        {
            return Err(EdgeError::BadRequest(
                "synced fragment id, commit_id, slug, and name must not be empty".to_owned(),
            ));
        }
        let computed = compute_content_hash(&install.ir_payload);
        if install.content_hash.as_slice() != computed.as_bytes() {
            return Err(EdgeError::BadRequest(
                "synced fragment content_hash does not match SHA-512 digest of ir_payload"
                    .to_owned(),
            ));
        }
        let hook = self.mutation_hook();
        self.run_write(move |conn, _head, now_ms, _, _, _signing_key| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_sqlite_err("failed to begin install_synced_fragment tx", &err)
                })?;

            let (created_at, next_active_commit) =
                upsert_synced_fragment_in_tx(&tx, &install, computed.as_bytes(), &now_str)?;

            let mutation = DomainMutation::FragmentSynced {
                fragment_id: install.fragment_id.clone(),
                commit_id: Some(install.commit_id),
                lifecycle_state: install.lifecycle_state,
            };
            hook.before_mutation(&mutation)?;
            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit install_synced_fragment", &err))?;
            hook.after_mutation(&mutation);

            Ok(FragmentRecord {
                id: install.fragment_id,
                tenant_id: install.tenant_id,
                slug: install.slug,
                name: install.name,
                active_commit_id: next_active_commit,
                lifecycle_state: install.lifecycle_state,
                created_at,
                updated_at: now_str,
            })
        })
    }

    /// Installs an exclusive Hub-allocated Range Lease and marks its pool Hub-managed.
    ///
    /// Replaying the same `lease_id` is idempotent and preserves its existing cursor.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid bounds, [`EdgeError::Conflict`] on
    /// overlapping serial ranges, or [`EdgeError::Storage`] on SQLite failures.
    pub fn install_synced_range_lease(
        &self,
        install: SyncedRangeLeaseInstall,
    ) -> Result<SerialLeaseRecord, EdgeError> {
        if install.lease_id.trim().is_empty()
            || install.pool_id.trim().is_empty()
            || install.edge_node_id.trim().is_empty()
        {
            return Err(EdgeError::BadRequest(
                "lease_id, pool_id, and edge_node_id must not be empty".to_owned(),
            ));
        }
        if install.range_start < 0
            || install.range_end < install.range_start
            || install.range_end > install.max_value
        {
            return Err(EdgeError::BadRequest(format!(
                "invalid serial range [{}..={}] for max_value {}",
                install.range_start, install.range_end, install.max_value
            )));
        }

        let hook = self.mutation_hook();
        self.run_write(move |conn, _head, now_ms, _, _, _signing_key| {
            let now_str = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| {
                    map_sqlite_err("failed to begin install_synced_range_lease tx", &err)
                })?;

            upsert_hub_serial_pool_in_tx(&tx, &install, &now_str)?;

            if let Some(existing) = load_serial_lease_by_id(&tx, &install.lease_id)? {
                tx.commit().map_err(|err| {
                    map_sqlite_err("failed to commit idempotent range lease", &err)
                })?;
                return Ok(existing);
            }

            ensure_no_serial_lease_overlap(&tx, &install)?;

            tx.execute(
                "INSERT INTO serial_leases (
                    id, pool_id, edge_node_id, range_start, range_end, cursor, leased_at, expires_at, status
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'ACTIVE')",
                params![
                    install.lease_id,
                    install.pool_id,
                    install.edge_node_id,
                    install.range_start,
                    install.range_end,
                    install.range_start,
                    now_str,
                    install.expires_at,
                ],
            )
            .map_err(|err| map_sqlite_err("failed to insert synced serial_lease", &err))?;

            let mutation = DomainMutation::SerialLeaseInstalled {
                pool_id: install.pool_id.clone(),
                lease_id: install.lease_id.clone(),
                range_start: install.range_start,
                range_end: install.range_end,
            };
            hook.before_mutation(&mutation)?;
            tx.commit().map_err(|err| {
                map_sqlite_err("failed to commit install_synced_range_lease", &err)
            })?;
            hook.after_mutation(&mutation);

            Ok(SerialLeaseRecord {
                id: install.lease_id,
                pool_id: install.pool_id,
                edge_node_id: install.edge_node_id,
                range_start: install.range_start,
                range_end: install.range_end,
                cursor: install.range_start,
                leased_at: now_str,
                expires_at: install.expires_at,
                status: "ACTIVE".to_owned(),
            })
        })
    }

    /// Registers or updates an Odoo webhook callback target and allowed browser origins.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if the callback URL or origins are invalid, or
    /// [`EdgeError::Storage`] on SQLite failures.
    pub(crate) fn upsert_odoo_webhook(
        &self,
        api_key_id: Option<&str>,
        req: &UpsertOdooWebhookRequest,
    ) -> Result<OdooWebhookRecord, EdgeError> {
        let callback_url = req.callback_url.trim().to_owned();
        let _ = parse_callback_url(&callback_url)?;
        let allowed_origins = collect_normalized_origins(req)?;
        let origins_json = serde_json::to_string(&allowed_origins).map_err(|err| {
            EdgeError::BadRequest(format!("failed to encode allowed_origins: {err}"))
        })?;
        let enabled = req.enabled.unwrap_or(true);
        let requested_secret = req
            .webhook_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let api_key_id = api_key_id.map(str::to_owned);

        self.run_write(move |conn, _head, now_ms, _, _, _signing_key| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_sqlite_err("failed to begin upsert_odoo_webhook tx", &err))?;

            let now_str = format_unix_ms_rfc3339(now_ms);
            let (record_id, webhook_secret) = resolve_webhook_record_and_secret(
                &tx,
                api_key_id.as_deref(),
                requested_secret.as_deref(),
            )?;

            let enabled_int: i64 = i64::from(enabled);
            let updated = tx
                .execute(
                    "UPDATE edge_odoo_webhooks
                     SET callback_url = ?1, allowed_origins_json = ?2, webhook_secret = ?3,
                         enabled = ?4, updated_at = ?5
                     WHERE id = ?6",
                    params![
                        callback_url,
                        origins_json,
                        webhook_secret,
                        enabled_int,
                        now_str,
                        record_id,
                    ],
                )
                .map_err(|err| map_sqlite_err("failed to update edge_odoo_webhooks", &err))?;

            if updated == 0 {
                tx.execute(
                    "INSERT INTO edge_odoo_webhooks (
                        id, api_key_id, callback_url, allowed_origins_json, webhook_secret,
                        enabled, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                    params![
                        record_id,
                        api_key_id,
                        callback_url,
                        origins_json,
                        webhook_secret,
                        enabled_int,
                        now_str,
                    ],
                )
                .map_err(|err| map_sqlite_err("failed to insert edge_odoo_webhooks", &err))?;
            }

            tx.commit()
                .map_err(|err| map_sqlite_err("failed to commit upsert_odoo_webhook", &err))?;

            Ok(OdooWebhookRecord {
                id: record_id,
                callback_url,
                allowed_origins,
                webhook_secret,
                enabled,
                updated_at: now_str,
            })
        })
    }

    /// Loads the Odoo webhook registration bound to `api_key_id` (or the default admin registration).
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failures.
    pub(crate) fn get_odoo_webhook(
        &self,
        api_key_id: Option<&str>,
    ) -> Result<Option<OdooWebhookRecord>, EdgeError> {
        let api_key_id = api_key_id.map(str::to_owned);
        self.run_read(move |conn| {
            let row: Option<(String, String, String, String, i64, String)> =
                if let Some(ref kid) = api_key_id {
                    conn.query_row(
                        "SELECT id, callback_url, allowed_origins_json, webhook_secret, enabled, updated_at
                         FROM edge_odoo_webhooks WHERE api_key_id = ?1",
                        params![kid],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                            ))
                        },
                    )
                    .optional()
                    .map_err(|err| map_sqlite_err("failed to read edge_odoo_webhooks", &err))?
                } else {
                    conn.query_row(
                        "SELECT id, callback_url, allowed_origins_json, webhook_secret, enabled, updated_at
                         FROM edge_odoo_webhooks ORDER BY updated_at DESC LIMIT 1",
                        [],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                            ))
                        },
                    )
                    .optional()
                    .map_err(|err| map_sqlite_err("failed to read edge_odoo_webhooks", &err))?
                };

            row.map(decode_odoo_webhook_row).transpose()
        })
    }

    /// Lists all enabled Odoo webhook registrations for outbound event delivery.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failures.
    pub(crate) fn list_enabled_odoo_webhooks(&self) -> Result<Vec<OdooWebhookRecord>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, callback_url, allowed_origins_json, webhook_secret, enabled, updated_at
                     FROM edge_odoo_webhooks WHERE enabled = 1 ORDER BY created_at ASC",
                )
                .map_err(|err| map_sqlite_err("failed to prepare list_enabled_odoo_webhooks", &err))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })
                .map_err(|err| map_sqlite_err("failed to query list_enabled_odoo_webhooks", &err))?;
            let mut out = Vec::new();
            for item in rows {
                let raw = item.map_err(|err| map_sqlite_err("failed to read webhook row", &err))?;
                out.push(decode_odoo_webhook_row(raw)?);
            }
            Ok(out)
        })
    }

    /// Collects the deduplicated set of all registered Odoo browser origins for CORS/PNA.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failures.
    pub(crate) fn list_allowed_odoo_origins(&self) -> Result<BTreeSet<String>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare("SELECT allowed_origins_json FROM edge_odoo_webhooks WHERE enabled = 1")
                .map_err(|err| {
                    map_sqlite_err("failed to prepare list_allowed_odoo_origins", &err)
                })?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|err| map_sqlite_err("failed to query list_allowed_odoo_origins", &err))?;
            let mut origins = BTreeSet::new();
            for item in rows {
                let json =
                    item.map_err(|err| map_sqlite_err("failed to read origin json", &err))?;
                let parsed: Vec<String> = serde_json::from_str(&json).unwrap_or_default();
                for origin in parsed {
                    origins.insert(origin);
                }
            }
            Ok(origins)
        })
    }
}

impl SyncInstallPort for EdgeStore {
    fn install_synced_template(
        &self,
        install: SyncedTemplateInstall,
    ) -> Result<TemplateRecord, EdgeError> {
        Self::install_synced_template(self, install)
    }

    fn install_synced_fragment(
        &self,
        install: SyncedFragmentInstall,
    ) -> Result<FragmentRecord, EdgeError> {
        Self::install_synced_fragment(self, install)
    }

    fn install_synced_range_lease(
        &self,
        install: SyncedRangeLeaseInstall,
    ) -> Result<SerialLeaseRecord, EdgeError> {
        Self::install_synced_range_lease(self, install)
    }
}

fn upsert_synced_template_in_tx(
    tx: &rusqlite::Transaction<'_>,
    install: &SyncedTemplateInstall,
    digest: &[u8; 64],
    now_str: &str,
) -> Result<(String, Option<String>), EdgeError> {
    let state_str = install.lifecycle_state.as_str();
    let existing: Option<(String, Option<String>)> = tx
        .query_row(
            "SELECT created_at, active_commit_id FROM templates WHERE id = ?1",
            params![install.template_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to query existing template", &err))?;

    let (created_at, next_active_commit) = if let Some((created, prev_active)) = existing {
        let active = if install.activate {
            Some(install.commit_id.clone())
        } else {
            prev_active
        };
        tx.execute(
            "UPDATE templates
             SET tenant_id = ?1, slug = ?2, name = ?3, description = ?4,
                 active_commit_id = ?5, lifecycle_state = ?6, updated_at = ?7
             WHERE id = ?8",
            params![
                install.tenant_id,
                install.slug,
                install.name,
                install.description,
                active,
                state_str,
                now_str,
                install.template_id,
            ],
        )
        .map_err(|err| map_sqlite_err("failed to update synced template", &err))?;
        (created, active)
    } else {
        let active = install.activate.then(|| install.commit_id.clone());
        tx.execute(
            "INSERT INTO templates (
                id, tenant_id, slug, name, description, active_commit_id,
                lifecycle_state, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![
                install.template_id,
                install.tenant_id,
                install.slug,
                install.name,
                install.description,
                active,
                state_str,
                now_str,
            ],
        )
        .map_err(|err| map_sqlite_err("failed to insert synced template", &err))?;
        (now_str.to_owned(), active)
    };

    let commit_exists: bool = tx
        .query_row(
            "SELECT 1 FROM template_commits WHERE id = ?1",
            params![install.commit_id],
            |_| Ok(true),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to check template_commit", &err))?
        .unwrap_or(false);
    if !commit_exists {
        tx.execute(
            "INSERT INTO template_commits (
                id, template_id, parent_commit_id, content_hash, ir_payload,
                author_id, commit_message, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                install.commit_id,
                install.template_id,
                install.parent_commit_id,
                digest.as_slice(),
                install.ir_payload,
                install.author_id,
                install.commit_message,
                now_str,
            ],
        )
        .map_err(|err| map_sqlite_err("failed to insert synced template_commit", &err))?;
    }
    Ok((created_at, next_active_commit))
}

fn upsert_synced_fragment_in_tx(
    tx: &rusqlite::Transaction<'_>,
    install: &SyncedFragmentInstall,
    digest: &[u8; 64],
    now_str: &str,
) -> Result<(String, Option<String>), EdgeError> {
    let state_str = install.lifecycle_state.as_str();
    let existing: Option<(String, Option<String>)> = tx
        .query_row(
            "SELECT created_at, active_commit_id FROM fragments WHERE id = ?1",
            params![install.fragment_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to query existing fragment", &err))?;

    let (created_at, next_active_commit) = if let Some((created, prev_active)) = existing {
        let active = if install.activate {
            Some(install.commit_id.clone())
        } else {
            prev_active
        };
        tx.execute(
            "UPDATE fragments
             SET tenant_id = ?1, slug = ?2, name = ?3,
                 active_commit_id = ?4, lifecycle_state = ?5, updated_at = ?6
             WHERE id = ?7",
            params![
                install.tenant_id,
                install.slug,
                install.name,
                active,
                state_str,
                now_str,
                install.fragment_id,
            ],
        )
        .map_err(|err| map_sqlite_err("failed to update synced fragment", &err))?;
        (created, active)
    } else {
        let active = install.activate.then(|| install.commit_id.clone());
        tx.execute(
            "INSERT INTO fragments (
                id, tenant_id, slug, name, active_commit_id,
                lifecycle_state, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![
                install.fragment_id,
                install.tenant_id,
                install.slug,
                install.name,
                active,
                state_str,
                now_str,
            ],
        )
        .map_err(|err| map_sqlite_err("failed to insert synced fragment", &err))?;
        (now_str.to_owned(), active)
    };

    let commit_exists: bool = tx
        .query_row(
            "SELECT 1 FROM fragment_commits WHERE id = ?1",
            params![install.commit_id],
            |_| Ok(true),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to check fragment_commit", &err))?
        .unwrap_or(false);
    if !commit_exists {
        tx.execute(
            "INSERT INTO fragment_commits (
                id, fragment_id, parent_commit_id, content_hash, ir_payload,
                author_id, commit_message, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                install.commit_id,
                install.fragment_id,
                install.parent_commit_id,
                digest.as_slice(),
                install.ir_payload,
                install.author_id,
                install.commit_message,
                now_str,
            ],
        )
        .map_err(|err| map_sqlite_err("failed to insert synced fragment_commit", &err))?;
    }
    Ok((created_at, next_active_commit))
}

fn upsert_hub_serial_pool_in_tx(
    tx: &rusqlite::Transaction<'_>,
    install: &SyncedRangeLeaseInstall,
    now_str: &str,
) -> Result<(), EdgeError> {
    let pool_exists: bool = tx
        .query_row(
            "SELECT 1 FROM serial_pools WHERE id = ?1",
            params![install.pool_id],
            |_| Ok(true),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to query serial_pools", &err))?
        .unwrap_or(false);
    if pool_exists {
        tx.execute(
            "UPDATE serial_pools SET hub_managed = 1, updated_at = ?1 WHERE id = ?2",
            params![now_str, install.pool_id],
        )
        .map_err(|err| map_sqlite_err("failed to mark serial_pool hub_managed", &err))?;
    } else {
        tx.execute(
            "INSERT INTO serial_pools (
                id, tenant_id, name, scheme, prefix, next_value, max_value,
                step, low_watermark, created_at, updated_at, hub_managed
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 100, ?8, ?8, 1)",
            params![
                install.pool_id,
                install.tenant_id,
                install.pool_name,
                install.scheme,
                install.prefix,
                install.range_end.saturating_add(1),
                install.max_value,
                now_str,
            ],
        )
        .map_err(|err| map_sqlite_err("failed to insert hub serial_pool", &err))?;
    }
    Ok(())
}

fn load_serial_lease_by_id(
    tx: &rusqlite::Transaction<'_>,
    lease_id: &str,
) -> Result<Option<SerialLeaseRecord>, EdgeError> {
    tx.query_row(
        "SELECT id, pool_id, edge_node_id, range_start, range_end, cursor, leased_at, expires_at, status
         FROM serial_leases WHERE id = ?1",
        params![lease_id],
        |r| {
            Ok(SerialLeaseRecord {
                id: r.get(0)?,
                pool_id: r.get(1)?,
                edge_node_id: r.get(2)?,
                range_start: r.get(3)?,
                range_end: r.get(4)?,
                cursor: r.get(5)?,
                leased_at: r.get(6)?,
                expires_at: r.get(7)?,
                status: r.get(8)?,
            })
        },
    )
    .optional()
    .map_err(|err| map_sqlite_err("failed to check existing serial_lease", &err))
}

fn ensure_no_serial_lease_overlap(
    tx: &rusqlite::Transaction<'_>,
    install: &SyncedRangeLeaseInstall,
) -> Result<(), EdgeError> {
    let overlap: Option<String> = tx
        .query_row(
            "SELECT id FROM serial_leases
             WHERE pool_id = ?1 AND range_start <= ?2 AND range_end >= ?3
             LIMIT 1",
            params![install.pool_id, install.range_end, install.range_start],
            |r| r.get(0),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to check serial_lease overlap", &err))?;
    if let Some(conflict_id) = overlap {
        return Err(EdgeError::Conflict(format!(
            "serial range [{}..={}] overlaps existing lease `{conflict_id}` in pool `{}`",
            install.range_start, install.range_end, install.pool_id
        )));
    }
    Ok(())
}

fn ensure_sscc_pool_in_tx(
    tx: &rusqlite::Transaction<'_>,
    pool_id: &str,
    requested_prefix: Option<&str>,
    policy_hub_managed: bool,
    now_str: &str,
) -> Result<(String, i64, i64, bool), EdgeError> {
    let pool_row: Option<(String, i64, i64, i64)> = tx
        .query_row(
            "SELECT prefix, next_value, max_value, hub_managed FROM serial_pools WHERE id = ?1",
            params![pool_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to query serial_pools", &err))?;

    if let Some((existing_prefix, next_val, max_val, db_hub_managed)) = pool_row {
        if let Some(req_pref) = requested_prefix
            && req_pref != existing_prefix
        {
            return Err(EdgeError::Conflict(format!(
                "serial pool `{pool_id}` is locked to company_prefix `{existing_prefix}`, cannot switch to `{req_pref}`"
            )));
        }
        Ok((
            existing_prefix,
            next_val,
            max_val,
            db_hub_managed != 0 || policy_hub_managed,
        ))
    } else {
        if policy_hub_managed {
            return Err(EdgeError::Conflict(format!(
                "Hub-managed serial pool `{pool_id}` has no installed range lease; local self-allocation is disabled"
            )));
        }
        let prefix = requested_prefix
            .unwrap_or(DEFAULT_SSCC_COMPANY_PREFIX)
            .to_owned();
        let (_width, max_serial) = validate_company_prefix_and_max_serial(&prefix)?;
        tx.execute(
            "INSERT INTO serial_pools (
                id, tenant_id, name, scheme, prefix, next_value, max_value, step, low_watermark, created_at, updated_at, hub_managed
            ) VALUES (?1, 'local', ?2, 'SSCC18', ?3, 1, ?4, 1, 100, ?5, ?5, 0)",
            params![pool_id, pool_id, prefix, max_serial, now_str],
        )
        .map_err(|err| map_sqlite_err("failed to create SSCC serial_pool", &err))?;
        Ok((prefix, 1_i64, max_serial, false))
    }
}

fn resolve_webhook_record_and_secret(
    tx: &rusqlite::Transaction<'_>,
    api_key_id: Option<&str>,
    requested_secret: Option<&str>,
) -> Result<(String, String), EdgeError> {
    let pairing_secret: Option<String> = if let Some(kid) = api_key_id {
        tx.query_row(
            "SELECT webhook_secret FROM edge_connector_secrets WHERE api_key_id = ?1",
            params![kid],
            |r| r.get(0),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to load connector webhook secret", &err))?
    } else {
        None
    };

    let existing: Option<(String, String)> = if let Some(kid) = api_key_id {
        tx.query_row(
            "SELECT id, webhook_secret FROM edge_odoo_webhooks WHERE api_key_id = ?1",
            params![kid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to query edge_odoo_webhooks", &err))?
    } else {
        tx.query_row(
            "SELECT id, webhook_secret FROM edge_odoo_webhooks WHERE api_key_id IS NULL LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to query edge_odoo_webhooks", &err))?
    };

    let (record_id, existing_secret) = match existing {
        Some((id, sec)) => (id, Some(sec)),
        None => (generate_id("whcfg")?, None),
    };

    let webhook_secret = if let Some(sec) = pairing_secret {
        sec
    } else if let Some(sec) = requested_secret {
        sec.to_owned()
    } else if let Some(sec) = existing_secret {
        sec
    } else {
        let bytes = random_bytes::<32>()?;
        format!("{WEBHOOK_SECRET_PREFIX}{}", encode_hex(&bytes))
    };

    Ok((record_id, webhook_secret))
}

fn decode_odoo_webhook_row(
    raw: (String, String, String, String, i64, String),
) -> Result<OdooWebhookRecord, EdgeError> {
    let (id, callback_url, origins_json, webhook_secret, enabled_int, updated_at) = raw;
    let allowed_origins: Vec<String> = serde_json::from_str(&origins_json)
        .map_err(|err| EdgeError::Storage(format!("corrupt allowed_origins_json: {err}")))?;
    Ok(OdooWebhookRecord {
        id,
        callback_url,
        allowed_origins,
        webhook_secret,
        enabled: enabled_int != 0,
        updated_at,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal SQLite transaction helper sharing lease state"
)]
fn reserve_sscc_range_in_tx(
    tx: &rusqlite::Transaction<'_>,
    pool_id: &str,
    edge_node_id: &str,
    pool_next: &mut i64,
    max_value: i64,
    qty_i64: i64,
    hub_managed: bool,
    now_str: &str,
    lease_expires_str: &str,
) -> Result<(String, i64, i64, i64), EdgeError> {
    let active_leases: Vec<(String, i64, i64)> = {
        let mut stmt = tx
            .prepare(
                "SELECT id, range_end, cursor FROM serial_leases
                 WHERE pool_id = ?1 AND edge_node_id = ?2 AND status = 'ACTIVE'
                 ORDER BY range_start ASC",
            )
            .map_err(|err| map_sqlite_err("failed to prepare serial_leases query", &err))?;
        let rows = stmt
            .query_map(params![pool_id, edge_node_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(|err| map_sqlite_err("failed to query serial_leases", &err))?;
        let mut collected = Vec::new();
        for row in rows {
            collected.push(row.map_err(|err| map_sqlite_err("failed to decode lease row", &err))?);
        }
        collected
    };

    for (lid, range_end, cursor) in active_leases {
        if cursor + qty_i64 - 1 <= range_end {
            let new_cursor = cursor + qty_i64;
            let new_status = if new_cursor > range_end {
                "EXHAUSTED"
            } else {
                "ACTIVE"
            };
            let remaining = (range_end - new_cursor + 1).max(0);
            tx.execute(
                "UPDATE serial_leases SET cursor = ?1, status = ?2 WHERE id = ?3",
                params![new_cursor, new_status, lid],
            )
            .map_err(|err| map_sqlite_err("failed to advance serial_lease", &err))?;
            return Ok((lid, cursor, new_cursor, remaining));
        }
        tx.execute(
            "UPDATE serial_leases SET status = 'EXHAUSTED' WHERE id = ?1",
            params![lid],
        )
        .map_err(|err| map_sqlite_err("failed to exhaust old serial_lease", &err))?;
    }

    if hub_managed {
        return Err(EdgeError::Conflict(format!(
            "Hub-managed serial pool `{pool_id}` has exhausted all local range leases"
        )));
    }

    allocate_new_sscc_lease(
        tx,
        pool_id,
        edge_node_id,
        pool_next,
        max_value,
        qty_i64,
        now_str,
        lease_expires_str,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal SQLite transaction helper creating a lease block"
)]
fn allocate_new_sscc_lease(
    tx: &rusqlite::Transaction<'_>,
    pool_id: &str,
    edge_node_id: &str,
    pool_next: &mut i64,
    max_value: i64,
    qty_i64: i64,
    now_str: &str,
    lease_expires_str: &str,
) -> Result<(String, i64, i64, i64), EdgeError> {
    if *pool_next > max_value || *pool_next + qty_i64 - 1 > max_value {
        return Err(EdgeError::Conflict(format!(
            "SSCC serial pool `{pool_id}` is exhausted"
        )));
    }
    let block_size = DEFAULT_SSCC_LEASE_BLOCK_SIZE.max(qty_i64);
    let range_start = *pool_next;
    let range_end = (range_start + block_size - 1).min(max_value);
    let new_pool_next = range_end + 1;
    let new_cursor = range_start + qty_i64;
    let remaining = (range_end - new_cursor + 1).max(0);
    let status = if new_cursor > range_end {
        "EXHAUSTED"
    } else {
        "ACTIVE"
    };

    tx.execute(
        "UPDATE serial_pools SET next_value = ?1, updated_at = ?2 WHERE id = ?3",
        params![new_pool_next, now_str, pool_id],
    )
    .map_err(|err| map_sqlite_err("failed to update serial_pools next_value", &err))?;

    let lease_id = generate_id("lease")?;
    tx.execute(
        "INSERT INTO serial_leases (
            id, pool_id, edge_node_id, range_start, range_end, cursor, leased_at, expires_at, status
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            lease_id,
            pool_id,
            edge_node_id,
            range_start,
            range_end,
            new_cursor,
            now_str,
            lease_expires_str,
            status,
        ],
    )
    .map_err(|err| map_sqlite_err("failed to insert serial_lease", &err))?;

    *pool_next = new_pool_next;
    Ok((lease_id, range_start, new_cursor, remaining))
}

struct PairingTokenRow {
    id: String,
    name: String,
    edge_url: String,
    relay_url: Option<String>,
    node_id: String,
    expires_at_ms: i64,
    consumed_at: Option<String>,
}

fn load_pairing_token_row(
    tx: &rusqlite::Transaction<'_>,
    token_hash: &[u8; 32],
) -> Result<PairingTokenRow, EdgeError> {
    tx.query_row(
        "SELECT id, name, edge_url, relay_url, node_id, expires_at_ms, consumed_at
         FROM edge_pairing_tokens WHERE token_hash = ?1",
        params![token_hash.as_slice()],
        |r| {
            Ok(PairingTokenRow {
                id: r.get(0)?,
                name: r.get(1)?,
                edge_url: r.get(2)?,
                relay_url: r.get(3)?,
                node_id: r.get(4)?,
                expires_at_ms: r.get(5)?,
                consumed_at: r.get(6)?,
            })
        },
    )
    .optional()
    .map_err(|err| map_sqlite_err("failed to look up pairing token", &err))?
    .ok_or_else(|| EdgeError::Unauthorized("invalid or unknown pairing token".to_owned()))
}

struct ValidatedMqttConfig {
    explicit_id: Option<String>,
    name: String,
    site_id: String,
    broker_host: String,
    broker_port: u16,
    client_id: String,
    use_tls: bool,
    subscribe_topic: String,
    telemetry_topic: String,
    events_topic: String,
    qos: u8,
    enabled: bool,
}

fn validate_mqtt_config_input(
    input: UpsertMqttConfigInput,
) -> Result<ValidatedMqttConfig, EdgeError> {
    let name = input.name.trim().to_owned();
    let site_id = input.site_id.trim().to_owned();
    let broker_host = input.broker_host.trim().to_owned();
    let client_id = input.client_id.trim().to_owned();
    let subscribe_topic = input.subscribe_topic.trim().to_owned();
    let telemetry_topic = input.telemetry_topic.trim().to_owned();
    let events_topic = input.events_topic.trim().to_owned();

    if name.is_empty() {
        return Err(EdgeError::BadRequest(
            "MQTT configuration name must not be empty".to_owned(),
        ));
    }
    if site_id.is_empty() {
        return Err(EdgeError::BadRequest(
            "MQTT site_id must not be empty".to_owned(),
        ));
    }
    if broker_host.is_empty() {
        return Err(EdgeError::BadRequest(
            "MQTT broker_host must not be empty".to_owned(),
        ));
    }
    if input.broker_port == 0 {
        return Err(EdgeError::BadRequest(
            "MQTT broker_port must be between 1 and 65535".to_owned(),
        ));
    }
    if client_id.is_empty() {
        return Err(EdgeError::BadRequest(
            "MQTT client_id must not be empty".to_owned(),
        ));
    }
    if subscribe_topic.is_empty() || telemetry_topic.is_empty() || events_topic.is_empty() {
        return Err(EdgeError::BadRequest(
            "MQTT topic templates must not be empty".to_owned(),
        ));
    }
    if input.qos > 2 {
        return Err(EdgeError::BadRequest(
            "MQTT qos must be 0, 1, or 2".to_owned(),
        ));
    }

    Ok(ValidatedMqttConfig {
        explicit_id: input.id.filter(|s| !s.trim().is_empty()),
        name,
        site_id,
        broker_host,
        broker_port: input.broker_port,
        client_id,
        use_tls: input.use_tls,
        subscribe_topic,
        telemetry_topic,
        events_topic,
        qos: input.qos,
        enabled: input.enabled,
    })
}

fn decode_mqtt_config_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MqttConfigRecord> {
    let port_i64: i64 = r.get(4)?;
    let use_tls_i64: i64 = r.get(6)?;
    let qos_i64: i64 = r.get(10)?;
    let enabled_i64: i64 = r.get(11)?;
    Ok(MqttConfigRecord {
        id: r.get(0)?,
        name: r.get(1)?,
        site_id: r.get(2)?,
        broker_host: r.get(3)?,
        broker_port: u16::try_from(port_i64).unwrap_or(1883),
        client_id: r.get(5)?,
        use_tls: use_tls_i64 != 0,
        subscribe_topic: r.get(7)?,
        telemetry_topic: r.get(8)?,
        events_topic: r.get(9)?,
        qos: u8::try_from(qos_i64).unwrap_or(1),
        enabled: enabled_i64 != 0,
        created_at: r.get(12)?,
        updated_at: r.get(13)?,
    })
}

fn validate_watched_folder_fields(
    name: &str,
    directory_path: &str,
    template_id: &str,
    pool_id: &str,
) -> Result<(), EdgeError> {
    if name.trim().is_empty() {
        return Err(EdgeError::BadRequest(
            "watched folder rule name must not be empty".to_owned(),
        ));
    }
    if directory_path.trim().is_empty() {
        return Err(EdgeError::BadRequest(
            "watched folder directory_path must not be empty".to_owned(),
        ));
    }
    if template_id.trim().is_empty() {
        return Err(EdgeError::BadRequest(
            "watched folder template_id must not be empty".to_owned(),
        ));
    }
    if pool_id.trim().is_empty() {
        return Err(EdgeError::BadRequest(
            "watched folder pool_id must not be empty".to_owned(),
        ));
    }
    Ok(())
}

type RawWatchedFolderRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    String,
    String,
);

fn extract_watched_folder_raw(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawWatchedFolderRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
        r.get(8)?,
        r.get(9)?,
    ))
}

fn decode_watched_folder_raw(
    raw: RawWatchedFolderRow,
) -> Result<WatchedFolderRuleRecord, EdgeError> {
    let (
        id,
        name,
        directory_path,
        format_str,
        template_id,
        pool_id,
        mapping_json,
        enabled_int,
        created_at,
        updated_at,
    ) = raw;
    let file_format = WatchedFileFormat::from_db_str(&format_str).ok_or_else(|| {
        EdgeError::Storage(format!("unknown watched folder file_format `{format_str}`"))
    })?;
    let field_mapping: FieldMappingConfig = serde_json::from_str(&mapping_json)
        .map_err(|err| EdgeError::Storage(format!("corrupt field_mapping_json: {err}")))?;
    Ok(WatchedFolderRuleRecord {
        id,
        name,
        directory_path,
        file_format,
        template_id,
        pool_id,
        field_mapping,
        enabled: enabled_int != 0,
        created_at,
        updated_at,
    })
}

fn decode_print_job_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PrintJobRecord> {
    let quantity_i64: i64 = r.get(5)?;
    let printed_i64: i64 = r.get(6)?;
    let ledger_hash: Option<Vec<u8>> = r.get(12)?;
    let ledger_ref = ledger_hash.map(|bytes| format!("sha512:{}", encode_hex(&bytes)));
    let void_i64: i64 = r.get(13)?;
    Ok(PrintJobRecord {
        id: r.get(0)?,
        idempotency_key: r.get(1)?,
        template_commit_id: r.get(2)?,
        pool_id: r.get(3)?,
        printer_endpoint_id: r.get(4)?,
        quantity: u32::try_from(quantity_i64).unwrap_or(0),
        printed_count: u32::try_from(printed_i64).unwrap_or(0),
        void_count: u32::try_from(void_i64).unwrap_or(0),
        status: r.get(7)?,
        source: r.get(8)?,
        error_message: r.get(9)?,
        ledger_ref,
        created_at: r.get(10)?,
        updated_at: r.get(11)?,
    })
}
