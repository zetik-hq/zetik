//! Preview and atomic application of Cold Root signed `.zfix` configuration patches.
//!
//! [`zetik_assist::zfix`] proves a patch is authentic and allowlisted. This module
//! compares it against the live configuration and applies it in one SQLite
//! transaction that also appends a `SUPPORT_ASSIST_ACTION` ledger entry.

// Rust guideline compliant 2026-12-09

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension as _, TransactionBehavior, params};
use serde::Serialize;
use zetik_assist::VerifiedZfix;
use zetik_assist::zfix::{
    DraftImport, MqttTuning, PoolFailoverTuning, PrinterEndpointTuning, WatchedFolderTuning,
    ZFIX_DRAFT_STATE, ZfixOperation, ZfixPatch,
};
use zetik_crypto::compute_content_hash;

use crate::auth::{encode_hex, generate_id};
use crate::cbor::CborValue;
use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::ledger::{LedgerEventInput, SUPPORT_ASSIST_ACTION_EVENT_TYPE};
use crate::models::LifecycleState;
use crate::ports::DomainMutation;
use crate::store::EdgeStore;
use crate::store_ops::{append_ledger_in_current_tx, map_sqlite_err};

/// Ledger payload `action` value of an applied `.zfix` patch.
pub const ZFIX_APPLY_ACTION: &str = "zfix_apply";

/// One field a `.zfix` patch changes, with its value before and after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ZfixChange {
    /// Resource kind: `printer_endpoint`, `printer_pool`, `watched_folder_rule`,
    /// `mqtt_config`, `template` or `fragment`.
    pub resource_kind: String,
    /// Resource identifier; `tenant_id/slug` for imports.
    pub resource_id: String,
    /// Changed field; `draft_commit` for imports.
    pub field: String,
    /// Current value, or `None` when the field or resource does not exist yet.
    pub before: Option<String>,
    /// Value after the patch; the SHA-512 content hash hex for imports.
    pub after: String,
}

impl ZfixChange {
    /// Renders the change as one ledger line, e.g. `printer_endpoint/prn-1 dpi: 203 -> 300`.
    #[must_use]
    pub fn ledger_line(&self) -> String {
        format!(
            "{}/{} {}: {} -> {}",
            self.resource_kind,
            self.resource_id,
            self.field,
            self.before.as_deref().unwrap_or("(none)"),
            self.after
        )
    }
}

/// Draft commit created by a template or fragment import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ZfixImportedCommit {
    /// `template` or `fragment`.
    pub resource_kind: String,
    /// Template or fragment identifier.
    pub resource_id: String,
    /// New commit identifier.
    pub commit_id: String,
}

/// Result of an applied `.zfix` patch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ZfixApplyReport {
    /// Patch identifier.
    pub patch_id: String,
    /// SHA-512 digest of the applied file, lowercase hex.
    pub digest_sha512: String,
    /// Fields the patch changed, in operation order.
    pub changes: Vec<ZfixChange>,
    /// Draft commits created by imports.
    pub imported_commits: Vec<ZfixImportedCommit>,
    /// Sequence number of the `SUPPORT_ASSIST_ACTION` ledger entry.
    pub ledger_seq_no: u64,
    /// Printer pools whose spooler must be rebuilt.
    pub touched_pool_ids: Vec<String>,
    /// Whether a watched-folder rule changed.
    pub watched_folders_changed: bool,
    /// Whether an MQTT configuration changed.
    pub mqtt_changed: bool,
}

#[derive(Clone, Copy)]
struct ImportTables {
    kind: &'static str,
    table: &'static str,
    commits: &'static str,
    owner_column: &'static str,
    id_prefix: &'static str,
}

const TEMPLATE_TABLES: ImportTables = ImportTables {
    kind: "template",
    table: "templates",
    commits: "template_commits",
    owner_column: "template_id",
    id_prefix: "tpl",
};

const FRAGMENT_TABLES: ImportTables = ImportTables {
    kind: "fragment",
    table: "fragments",
    commits: "fragment_commits",
    owner_column: "fragment_id",
    id_prefix: "frg",
};

/// Operation resolved against the live configuration.
enum PlannedOp {
    Printer {
        op: PrinterEndpointTuning,
        pool_id: String,
    },
    Pool(PoolFailoverTuning),
    Watched(WatchedFolderTuning),
    Mqtt(MqttTuning),
    Import {
        tables: ImportTables,
        op: DraftImport,
        existing_id: Option<String>,
        parent_commit_id: Option<String>,
    },
}

fn change(kind: &str, id: &str, field: &str, before: Option<String>, after: String) -> ZfixChange {
    ZfixChange {
        resource_kind: kind.to_owned(),
        resource_id: id.to_owned(),
        field: field.to_owned(),
        before,
        after,
    }
}

const fn bool_text(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

fn not_found(kind: &str, id: &str) -> EdgeError {
    EdgeError::NotFound(format!(".zfix target {kind} `{id}` not found"))
}

fn plan_printer(
    conn: &Connection,
    op: &PrinterEndpointTuning,
    changes: &mut Vec<ZfixChange>,
) -> Result<PlannedOp, EdgeError> {
    let row: Option<(String, i64, i64, i64, String)> = conn
        .query_row(
            "SELECT pool_id, dpi, offset_x_um, offset_y_um, protocol FROM printer_endpoints WHERE id = ?1",
            params![op.printer_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to read .zfix printer endpoint", &err))?;
    let Some((pool_id, dpi, offset_x, offset_y, protocol)) = row else {
        return Err(not_found("printer_endpoint", &op.printer_id));
    };
    let kind = "printer_endpoint";
    let id = op.printer_id.as_str();
    if let Some(value) = op.dpi {
        changes.push(change(
            kind,
            id,
            "dpi",
            Some(dpi.to_string()),
            value.to_string(),
        ));
    }
    if let Some(value) = op.offset_x_um {
        changes.push(change(
            kind,
            id,
            "offset_x_um",
            Some(offset_x.to_string()),
            value.to_string(),
        ));
    }
    if let Some(value) = op.offset_y_um {
        changes.push(change(
            kind,
            id,
            "offset_y_um",
            Some(offset_y.to_string()),
            value.to_string(),
        ));
    }
    if let Some(value) = &op.protocol {
        changes.push(change(kind, id, "protocol", Some(protocol), value.clone()));
    }
    Ok(PlannedOp::Printer {
        op: op.clone(),
        pool_id,
    })
}

fn plan_pool(
    conn: &Connection,
    op: &PoolFailoverTuning,
    changes: &mut Vec<ZfixChange>,
) -> Result<PlannedOp, EdgeError> {
    let row: Option<(String, i64)> = conn
        .query_row(
            "SELECT failover_policy, max_in_flight FROM printer_pools WHERE id = ?1",
            params![op.pool_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to read .zfix printer pool", &err))?;
    let Some((policy, max_in_flight)) = row else {
        return Err(not_found("printer_pool", &op.pool_id));
    };
    let kind = "printer_pool";
    let id = op.pool_id.as_str();
    if let Some(value) = &op.failover_policy {
        changes.push(change(
            kind,
            id,
            "failover_policy",
            Some(policy),
            value.clone(),
        ));
    }
    if let Some(value) = op.max_in_flight {
        changes.push(change(
            kind,
            id,
            "max_in_flight",
            Some(max_in_flight.to_string()),
            value.to_string(),
        ));
    }
    Ok(PlannedOp::Pool(op.clone()))
}

fn plan_watched(
    conn: &Connection,
    op: &WatchedFolderTuning,
    changes: &mut Vec<ZfixChange>,
) -> Result<PlannedOp, EdgeError> {
    let row: Option<(bool, String)> = conn
        .query_row(
            "SELECT enabled, file_format FROM edge_watched_folder_rules WHERE id = ?1",
            params![op.rule_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to read .zfix watched folder rule", &err))?;
    let Some((enabled, file_format)) = row else {
        return Err(not_found("watched_folder_rule", &op.rule_id));
    };
    let kind = "watched_folder_rule";
    let id = op.rule_id.as_str();
    if let Some(value) = op.enabled {
        changes.push(change(
            kind,
            id,
            "enabled",
            Some(bool_text(enabled).to_owned()),
            bool_text(value).to_owned(),
        ));
    }
    if let Some(value) = &op.file_format {
        changes.push(change(
            kind,
            id,
            "file_format",
            Some(file_format),
            value.clone(),
        ));
    }
    Ok(PlannedOp::Watched(op.clone()))
}

fn plan_mqtt(
    conn: &Connection,
    op: &MqttTuning,
    changes: &mut Vec<ZfixChange>,
) -> Result<PlannedOp, EdgeError> {
    let row: Option<(i64, bool)> = conn
        .query_row(
            "SELECT qos, enabled FROM edge_mqtt_configs WHERE id = ?1",
            params![op.config_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to read .zfix MQTT configuration", &err))?;
    let Some((qos, enabled)) = row else {
        return Err(not_found("mqtt_config", &op.config_id));
    };
    let kind = "mqtt_config";
    let id = op.config_id.as_str();
    if let Some(value) = op.qos {
        changes.push(change(
            kind,
            id,
            "qos",
            Some(qos.to_string()),
            value.to_string(),
        ));
    }
    if let Some(value) = op.enabled {
        changes.push(change(
            kind,
            id,
            "enabled",
            Some(bool_text(enabled).to_owned()),
            bool_text(value).to_owned(),
        ));
    }
    Ok(PlannedOp::Mqtt(op.clone()))
}

fn plan_import(
    conn: &Connection,
    tables: ImportTables,
    op: &DraftImport,
    changes: &mut Vec<ZfixChange>,
) -> Result<PlannedOp, EdgeError> {
    let resource_id = format!("{}/{}", op.tenant_id, op.slug);
    let existing: Option<(String, String)> = conn
        .query_row(
            &format!(
                "SELECT id, lifecycle_state FROM {} WHERE tenant_id = ?1 AND slug = ?2",
                tables.table
            ),
            params![op.tenant_id, op.slug],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to read .zfix import target", &err))?;
    let content_hash = compute_content_hash(&op.ir_payload);
    let mut parent: Option<(String, Vec<u8>)> = None;
    if let Some((id, state)) = &existing {
        if state != ZFIX_DRAFT_STATE {
            return Err(EdgeError::Conflict(format!(
                "{} `{resource_id}` is {state}; .zfix imports only land in {ZFIX_DRAFT_STATE}",
                tables.kind
            )));
        }
        let duplicate: Option<i64> = conn
            .query_row(
                &format!(
                    "SELECT 1 FROM {} WHERE {} = ?1 AND content_hash = ?2",
                    tables.commits, tables.owner_column
                ),
                params![id, content_hash.as_bytes().as_slice()],
                |r| r.get(0),
            )
            .optional()
            .map_err(|err| map_sqlite_err("failed to read .zfix import commits", &err))?;
        if duplicate.is_some() {
            return Err(EdgeError::Conflict(format!(
                "{} `{resource_id}` already holds this IR payload",
                tables.kind
            )));
        }
        parent = conn
            .query_row(
                &format!(
                    "SELECT id, content_hash FROM {} WHERE {} = ?1 ORDER BY created_at DESC, rowid DESC LIMIT 1",
                    tables.commits, tables.owner_column
                ),
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|err| map_sqlite_err("failed to read .zfix import parent", &err))?;
    }
    changes.push(change(
        tables.kind,
        &resource_id,
        "draft_commit",
        parent.as_ref().map(|(_, hash)| encode_hex(hash)),
        encode_hex(content_hash.as_bytes()),
    ));
    Ok(PlannedOp::Import {
        tables,
        op: op.clone(),
        existing_id: existing.map(|(id, _)| id),
        parent_commit_id: parent.map(|(id, _)| id),
    })
}

/// Refuses a `.zfix` file whose SHA-512 digest was already applied.
fn ensure_not_applied(conn: &Connection, digest: &[u8; 64]) -> Result<(), EdgeError> {
    let applied: Option<(String, String)> = conn
        .query_row(
            "SELECT patch_id, applied_at FROM applied_zfix_patches WHERE digest_sha512 = ?1",
            params![digest.as_slice()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|err| map_sqlite_err("failed to read applied .zfix digests", &err))?;
    match applied {
        Some((patch_id, applied_at)) => Err(EdgeError::Conflict(format!(
            ".zfix patch `{patch_id}` was already applied at {applied_at}; a signed patch applies once"
        ))),
        None => Ok(()),
    }
}

fn plan_patch(
    conn: &Connection,
    patch: &ZfixPatch,
    digest: &[u8; 64],
) -> Result<(Vec<PlannedOp>, Vec<ZfixChange>), EdgeError> {
    ensure_not_applied(conn, digest)?;
    let mut planned = Vec::with_capacity(patch.operations.len());
    let mut changes = Vec::new();
    for operation in &patch.operations {
        let op = match operation {
            ZfixOperation::PrinterEndpointTuning(op) => plan_printer(conn, op, &mut changes)?,
            ZfixOperation::PoolFailoverTuning(op) => plan_pool(conn, op, &mut changes)?,
            ZfixOperation::WatchedFolderTuning(op) => plan_watched(conn, op, &mut changes)?,
            ZfixOperation::MqttTuning(op) => plan_mqtt(conn, op, &mut changes)?,
            ZfixOperation::TemplateImportDraft(op) => {
                plan_import(conn, TEMPLATE_TABLES, op, &mut changes)?
            }
            ZfixOperation::FragmentImportDraft(op) => {
                plan_import(conn, FRAGMENT_TABLES, op, &mut changes)?
            }
        };
        planned.push(op);
    }
    Ok((planned, changes))
}

/// Side effects of one applied operation that callers act on after commit.
#[derive(Default)]
struct AppliedEffects {
    mutations: Vec<DomainMutation>,
    imported_commits: Vec<ZfixImportedCommit>,
    touched_pool_ids: BTreeSet<String>,
    watched_folders_changed: bool,
    mqtt_changed: bool,
}

fn config_mutation(kind: &str, id: &str) -> DomainMutation {
    DomainMutation::ConfigUpdated {
        resource_kind: kind.to_owned(),
        resource_id: id.to_owned(),
    }
}

fn apply_planned(
    tx: &rusqlite::Transaction<'_>,
    planned: PlannedOp,
    commit_message: &str,
    actor_id: &str,
    now_str: &str,
    effects: &mut AppliedEffects,
) -> Result<(), EdgeError> {
    match planned {
        PlannedOp::Printer { op, pool_id } => {
            tx.execute(
                "UPDATE printer_endpoints
                 SET dpi = COALESCE(?1, dpi), offset_x_um = COALESCE(?2, offset_x_um),
                     offset_y_um = COALESCE(?3, offset_y_um), protocol = COALESCE(?4, protocol),
                     updated_at = ?5
                 WHERE id = ?6",
                params![
                    op.dpi.map(i64::from),
                    op.offset_x_um,
                    op.offset_y_um,
                    op.protocol,
                    now_str,
                    op.printer_id
                ],
            )
            .map_err(|err| map_sqlite_err("failed to apply .zfix printer tuning", &err))?;
            effects
                .mutations
                .push(config_mutation("printer_endpoint", &op.printer_id));
            let _ = effects.touched_pool_ids.insert(pool_id);
        }
        PlannedOp::Pool(op) => {
            tx.execute(
                "UPDATE printer_pools
                 SET failover_policy = COALESCE(?1, failover_policy),
                     max_in_flight = COALESCE(?2, max_in_flight), updated_at = ?3
                 WHERE id = ?4",
                params![
                    op.failover_policy,
                    op.max_in_flight.map(i64::from),
                    now_str,
                    op.pool_id
                ],
            )
            .map_err(|err| map_sqlite_err("failed to apply .zfix pool tuning", &err))?;
            effects
                .mutations
                .push(config_mutation("printer_pool", &op.pool_id));
            let _ = effects.touched_pool_ids.insert(op.pool_id);
        }
        PlannedOp::Watched(op) => {
            tx.execute(
                "UPDATE edge_watched_folder_rules
                 SET enabled = COALESCE(?1, enabled), file_format = COALESCE(?2, file_format),
                     updated_at = ?3
                 WHERE id = ?4",
                params![
                    op.enabled.map(i64::from),
                    op.file_format,
                    now_str,
                    op.rule_id
                ],
            )
            .map_err(|err| map_sqlite_err("failed to apply .zfix watched folder tuning", &err))?;
            effects
                .mutations
                .push(config_mutation("watched_folder_rule", &op.rule_id));
            effects.watched_folders_changed = true;
        }
        PlannedOp::Mqtt(op) => {
            tx.execute(
                "UPDATE edge_mqtt_configs
                 SET qos = COALESCE(?1, qos), enabled = COALESCE(?2, enabled), updated_at = ?3
                 WHERE id = ?4",
                params![
                    op.qos.map(i64::from),
                    op.enabled.map(i64::from),
                    now_str,
                    op.config_id
                ],
            )
            .map_err(|err| map_sqlite_err("failed to apply .zfix MQTT tuning", &err))?;
            effects
                .mutations
                .push(config_mutation("mqtt_config", &op.config_id));
            effects.mqtt_changed = true;
        }
        PlannedOp::Import {
            tables,
            op,
            existing_id,
            parent_commit_id,
        } => apply_import(
            tx,
            tables,
            &op,
            existing_id,
            parent_commit_id.as_deref(),
            commit_message,
            actor_id,
            now_str,
            effects,
        )?,
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal helper threading the open transaction and patch context"
)]
fn apply_import(
    tx: &rusqlite::Transaction<'_>,
    tables: ImportTables,
    op: &DraftImport,
    existing_id: Option<String>,
    parent_commit_id: Option<&str>,
    commit_message: &str,
    actor_id: &str,
    now_str: &str,
    effects: &mut AppliedEffects,
) -> Result<(), EdgeError> {
    let owner_id = if let Some(id) = existing_id {
        id
    } else {
        let id = generate_id(tables.id_prefix)?;
        if tables.kind == TEMPLATE_TABLES.kind {
            tx.execute(
                "INSERT INTO templates (id, tenant_id, slug, name, description, active_commit_id, lifecycle_state, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, 'DRAFT', ?6, ?6)",
                params![
                    id,
                    op.tenant_id,
                    op.slug,
                    op.name,
                    op.description.clone().unwrap_or_default(),
                    now_str
                ],
            )
        } else {
            tx.execute(
                "INSERT INTO fragments (id, tenant_id, slug, name, active_commit_id, lifecycle_state, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, NULL, 'DRAFT', ?5, ?5)",
                params![id, op.tenant_id, op.slug, op.name, now_str],
            )
        }
        .map_err(|err| map_sqlite_err("failed to insert .zfix draft import", &err))?;
        id
    };
    let commit_id = generate_id("cmt")?;
    let content_hash = compute_content_hash(&op.ir_payload);
    tx.execute(
        &format!(
            "INSERT INTO {} (id, {}, parent_commit_id, content_hash, ir_payload, author_id, commit_message, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            tables.commits, tables.owner_column
        ),
        params![
            commit_id,
            owner_id,
            parent_commit_id,
            content_hash.as_bytes().as_slice(),
            op.ir_payload,
            actor_id,
            commit_message,
            now_str
        ],
    )
    .map_err(|err| map_sqlite_err("failed to insert .zfix draft commit", &err))?;
    tx.execute(
        &format!("UPDATE {} SET updated_at = ?1 WHERE id = ?2", tables.table),
        params![now_str, owner_id],
    )
    .map_err(|err| map_sqlite_err("failed to touch .zfix draft import", &err))?;
    effects
        .mutations
        .push(if tables.kind == TEMPLATE_TABLES.kind {
            DomainMutation::TemplateSynced {
                template_id: owner_id.clone(),
                commit_id: Some(commit_id.clone()),
                lifecycle_state: LifecycleState::Draft,
            }
        } else {
            DomainMutation::FragmentSynced {
                fragment_id: owner_id.clone(),
                commit_id: Some(commit_id.clone()),
                lifecycle_state: LifecycleState::Draft,
            }
        });
    effects.imported_commits.push(ZfixImportedCommit {
        resource_kind: tables.kind.to_owned(),
        resource_id: owner_id,
        commit_id,
    });
    Ok(())
}

fn ledger_payload(
    patch: &ZfixPatch,
    digest_hex: &str,
    actor_id: &str,
    changes: &[ZfixChange],
) -> BTreeMap<String, CborValue> {
    let mut payload = BTreeMap::new();
    payload.insert(
        "action".to_owned(),
        CborValue::Text(ZFIX_APPLY_ACTION.to_owned()),
    );
    payload.insert(
        "patch_id".to_owned(),
        CborValue::Text(patch.patch_id.clone()),
    );
    payload.insert("summary".to_owned(), CborValue::Text(patch.summary.clone()));
    payload.insert(
        "digest_sha512".to_owned(),
        CborValue::Text(digest_hex.to_owned()),
    );
    payload.insert("admin_id".to_owned(), CborValue::Text(actor_id.to_owned()));
    payload.insert(
        "operations".to_owned(),
        CborValue::Array(
            patch
                .operations
                .iter()
                .map(|op| CborValue::Text(op.wire_name().to_owned()))
                .collect(),
        ),
    );
    payload.insert(
        "mutations".to_owned(),
        CborValue::Array(
            changes
                .iter()
                .map(|c| CborValue::Text(c.ledger_line()))
                .collect(),
        ),
    );
    payload
}

impl EdgeStore {
    /// Lists the fields a verified `.zfix` patch would change, without writing.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] when a tuned resource does not exist,
    /// [`EdgeError::Conflict`] when the file was already applied (same SHA-512 digest)
    /// or an import targets a template or fragment that is not `DRAFT` or already
    /// holds the same IR, and [`EdgeError::Storage`] on SQLite failure.
    pub fn preview_zfix_patch(
        &self,
        verified: &VerifiedZfix,
    ) -> Result<Vec<ZfixChange>, EdgeError> {
        self.run_read(|conn| {
            plan_patch(conn, verified.patch(), verified.digest()).map(|(_, changes)| changes)
        })
    }

    /// Applies a verified `.zfix` patch in one SQLite transaction.
    ///
    /// The same transaction appends a `SUPPORT_ASSIST_ACTION` ledger entry with the
    /// file digest, the mutation summary and `actor_id`, and records the digest so
    /// the same file is refused afterwards. Any failure rolls every change back.
    ///
    /// # Errors
    ///
    /// Returns the [`EdgeStore::preview_zfix_patch`] errors, re-checked inside the
    /// transaction, or [`EdgeError::Storage`] when a write fails.
    pub fn apply_zfix_patch(
        &self,
        verified: &VerifiedZfix,
        actor_id: &str,
    ) -> Result<ZfixApplyReport, EdgeError> {
        let patch = verified.patch().clone();
        let digest = *verified.digest();
        let digest_hex = verified.digest_hex();
        let actor = actor_id.to_owned();
        let hook = self.mutation_hook();
        self.run_write(
            move |conn, head, now_ms, seal_every, seal_interval, signing_key| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(|err| map_sqlite_err("failed to begin .zfix apply tx", &err))?;
                let (planned, changes) = plan_patch(&tx, &patch, &digest)?;
                let now_str = format_unix_ms_rfc3339(now_ms);
                let commit_message = format!("zfix {}: {}", patch.patch_id, patch.summary);
                let mut effects = AppliedEffects::default();
                for op in planned {
                    apply_planned(&tx, op, &commit_message, &actor, &now_str, &mut effects)?;
                }

                let mut next_head = *head;
                append_ledger_in_current_tx(
                    &tx,
                    &mut next_head,
                    LedgerEventInput {
                        event_id: generate_id("evt")?,
                        event_type: SUPPORT_ASSIST_ACTION_EVENT_TYPE.to_owned(),
                        job_id: None,
                        actor_id: actor.clone(),
                        payload: ledger_payload(&patch, &digest_hex, &actor, &changes),
                    },
                    now_ms,
                    seal_every,
                    seal_interval,
                    signing_key,
                )?;
                tx.execute(
                    "INSERT INTO applied_zfix_patches (digest_sha512, patch_id, actor_id, ledger_seq_no, applied_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        digest.as_slice(),
                        patch.patch_id,
                        actor,
                        i64::try_from(next_head.last_seq_no).unwrap_or(i64::MAX),
                        now_str
                    ],
                )
                .map_err(|err| map_sqlite_err("failed to record the applied .zfix digest", &err))?;
                for mutation in &effects.mutations {
                    hook.before_mutation(mutation)?;
                }
                tx.commit()
                    .map_err(|err| map_sqlite_err("failed to commit .zfix apply", &err))?;
                *head = next_head;
                for mutation in &effects.mutations {
                    hook.after_mutation(mutation);
                }

                Ok(ZfixApplyReport {
                    patch_id: patch.patch_id,
                    digest_sha512: digest_hex,
                    changes,
                    imported_commits: effects.imported_commits,
                    ledger_seq_no: next_head.last_seq_no,
                    touched_pool_ids: effects.touched_pool_ids.into_iter().collect(),
                    watched_folders_changed: effects.watched_folders_changed,
                    mqtt_changed: effects.mqtt_changed,
                })
            },
        )
    }
}
