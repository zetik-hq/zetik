//! Integration tests for migration v22 (`022_ot_idempotency_state`) and durable OT idempotency state.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests assert schema and store invariants via expect"
)]

use std::sync::Arc;

use rusqlite::Connection;
use tempfile::tempdir;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    EdgeError, EdgeStore, EdgeStoreConfig, MAX_OT_IDEMPOTENCY_OUTCOME_BYTES, MIGRATIONS,
    ManualClock, OtIdempotencyStateRecord, UpsertOtIdempotencyStateInput, check_pg17_ddl_parity,
    expected_schema_tables,
};

fn signing_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x22; 64]).expect("deterministic key")
}

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn migration_v22_registers_ot_idempotency_state_and_passes_pg17_ddl_parity() {
    assert_send_sync::<OtIdempotencyStateRecord>();
    assert_send_sync::<UpsertOtIdempotencyStateInput>();

    check_pg17_ddl_parity().expect("PG17 DDL parity must hold");

    let v22 = MIGRATIONS
        .iter()
        .find(|m| m.version == 22)
        .expect("migration v22 must exist");
    assert_eq!(v22.name, "022_ot_idempotency_state");
    assert!(
        expected_schema_tables().contains(&"ot_idempotency_state"),
        "expected_schema_tables() must contain ot_idempotency_state"
    );

    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge-v22.db");
    let clock = Arc::new(ManualClock::new(1_735_689_600_000));
    let store = EdgeStore::open(&EdgeStoreConfig::new(&db_path), signing_key(), clock)
        .expect("open EdgeStore");
    assert_eq!(
        store.schema_version().expect("schema version"),
        MIGRATIONS.last().expect("migration").version
    );
    let _ = store.shutdown();
}

#[test]
fn upgrade_from_v21_to_v22_is_additive_and_persists_state_across_restart() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("upgrade-v21.db");

    // Seed a v21 database without v22 to simulate a Community-to-Enterprise upgrade.
    {
        let conn = Connection::open(&db_path).expect("open raw sqlite");
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE schema_migrations (
                 version INTEGER PRIMARY KEY,
                 name TEXT NOT NULL,
                 applied_at_ms INTEGER NOT NULL
             );",
        )
        .expect("init schema_migrations");
        for migration in MIGRATIONS.iter().filter(|m| m.version <= 21) {
            if migration.version == 16 || migration.version == 20 {
                conn.execute_batch("PRAGMA foreign_keys = OFF;")
                    .expect("disable fk");
            }
            conn.execute_batch(migration.sql)
                .unwrap_or_else(|err| panic!("migration {} failed: {err}", migration.version));
            conn.execute(
                "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
                rusqlite::params![migration.version, migration.name, 1_735_689_600_000_i64],
            )
            .expect("record migration");
            if migration.version == 16 || migration.version == 20 {
                conn.execute_batch("PRAGMA foreign_keys = ON;")
                    .expect("reenable fk");
            }
        }
    }

    let clock = Arc::new(ManualClock::new(1_735_689_600_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        signing_key(),
        clock.clone(),
    )
    .expect("upgrade EdgeStore from v21 to latest");
    assert_eq!(
        store.schema_version().expect("schema version"),
        MIGRATIONS.last().expect("migration").version
    );
    assert!(
        store
            .get_ot_idempotency_state("line-a")
            .expect("get empty")
            .is_none()
    );

    let pending = store
        .upsert_ot_idempotency_state(UpsertOtIdempotencyStateInput {
            line_id: "line-a".to_owned(),
            session_epoch: 1_735_689_600_000,
            last_trigger_seq: None,
            pending_trigger_seq: Some(1),
            last_outcome_json: None,
        })
        .expect("upsert pending intent");
    assert_eq!(pending.pending_trigger_seq, Some(1));
    assert_eq!(pending.last_trigger_seq, None);

    clock.advance_ms(500);
    let committed = store
        .upsert_ot_idempotency_state(UpsertOtIdempotencyStateInput {
            line_id: "line-a".to_owned(),
            session_epoch: 1_735_689_600_000,
            last_trigger_seq: Some(1),
            pending_trigger_seq: None,
            last_outcome_json: Some(r#"{"job_id":"job-1"}"#.to_owned()),
        })
        .expect("upsert committed outcome");
    assert_eq!(committed.last_trigger_seq, Some(1));
    assert_eq!(committed.pending_trigger_seq, None);
    let _ = store.shutdown();

    // Reopen from disk and confirm the persisted state survived restart.
    let reopened = EdgeStore::open(&EdgeStoreConfig::new(&db_path), signing_key(), clock)
        .expect("reopen EdgeStore");
    let loaded = reopened
        .get_ot_idempotency_state("line-a")
        .expect("read after restart")
        .expect("persisted row must exist");
    assert_eq!(loaded, committed);
    assert_eq!(
        reopened
            .list_ot_idempotency_states()
            .expect("list states")
            .len(),
        1
    );
    let _ = reopened.shutdown();
}

#[test]
fn upsert_ot_idempotency_state_enforces_bounds() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("bounds.db");
    let clock = Arc::new(ManualClock::new(1_735_689_600_000));
    let store = EdgeStore::open(&EdgeStoreConfig::new(&db_path), signing_key(), clock)
        .expect("open EdgeStore");

    let oversized = "x".repeat(MAX_OT_IDEMPOTENCY_OUTCOME_BYTES + 1);
    let err = store
        .upsert_ot_idempotency_state(UpsertOtIdempotencyStateInput {
            line_id: "line-a".to_owned(),
            session_epoch: 100,
            last_trigger_seq: Some(1),
            pending_trigger_seq: None,
            last_outcome_json: Some(oversized),
        })
        .expect_err("oversized outcome json must be rejected");
    assert!(matches!(err, EdgeError::BadRequest(_)));

    let overflow_err = store
        .upsert_ot_idempotency_state(UpsertOtIdempotencyStateInput {
            line_id: "line-a".to_owned(),
            session_epoch: u64::MAX,
            last_trigger_seq: Some(1),
            pending_trigger_seq: None,
            last_outcome_json: None,
        })
        .expect_err("u64::MAX session_epoch must be rejected");
    assert!(matches!(overflow_err, EdgeError::BadRequest(_)));

    let _ = store.shutdown();
}
