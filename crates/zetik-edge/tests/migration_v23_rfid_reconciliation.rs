//! Integration tests for migration v23 (`023_rfid_reconciliation_state`) and RFID store persistence.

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
    EdgeError, EdgeStore, EdgeStoreConfig, MAX_RFID_CONTINUATION_BYTES, MIGRATIONS, ManualClock,
    RfidCounterBaselineRecord, RfidDecision, RfidDecisionStatus, RfidPendingDecision,
    RfidPendingDecisionRecord, check_pg17_ddl_parity, expected_schema_tables,
};
use zetik_spool::RfidCounters;

fn signing_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x23; 64]).expect("deterministic key")
}

fn assert_send_sync<T: Send + Sync>() {}

fn sample_decision(id: &str) -> RfidPendingDecision {
    RfidPendingDecision {
        decision_id: id.to_owned(),
        job_id: "job-rfid-1".to_owned(),
        pool_id: "pool-rfid".to_owned(),
        printer_id: Some("printer-zt411r".to_owned()),
        sequence: 2,
        sscc: Some("006141410000000012".to_owned()),
        intended_epc: "3154257BF400000001000000".to_owned(),
        expected: Some(RfidCounters { valid: 3, void: 0 }),
        observed: Some(RfidCounters { valid: 5, void: 0 }),
    }
}

#[test]
fn migration_v23_registers_rfid_tables_and_passes_pg17_ddl_parity() {
    assert_send_sync::<RfidDecisionStatus>();
    assert_send_sync::<RfidCounterBaselineRecord>();
    assert_send_sync::<RfidPendingDecisionRecord>();

    check_pg17_ddl_parity().expect("PG17 DDL parity must hold");

    let v23 = MIGRATIONS
        .iter()
        .find(|m| m.version == 23)
        .expect("migration v23 must exist");
    assert_eq!(v23.name, "023_rfid_reconciliation_state");
    assert!(
        expected_schema_tables().contains(&"rfid_counter_baselines"),
        "expected_schema_tables() must contain rfid_counter_baselines"
    );
    assert!(
        expected_schema_tables().contains(&"rfid_pending_decisions"),
        "expected_schema_tables() must contain rfid_pending_decisions"
    );

    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("edge-v23.db");
    let clock = Arc::new(ManualClock::new(1_735_689_600_000));
    let store = EdgeStore::open(&EdgeStoreConfig::new(&db_path), signing_key(), clock)
        .expect("open EdgeStore");
    assert_eq!(
        store.schema_version().expect("schema version"),
        MIGRATIONS.last().expect("migration").version
    );
    let _ = store.shutdown();
}

fn seed_v22_database(db_path: &std::path::Path) {
    let conn = Connection::open(db_path).expect("open raw sqlite");
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         CREATE TABLE schema_migrations (
             version INTEGER PRIMARY KEY,
             name TEXT NOT NULL,
             applied_at_ms INTEGER NOT NULL
         );",
    )
    .expect("init schema_migrations");
    for migration in MIGRATIONS.iter().filter(|m| m.version <= 22) {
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

#[test]
fn upgrade_from_v22_to_v23_persists_baselines_and_decisions_across_reopen() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("upgrade-v22.db");
    seed_v22_database(&db_path);

    let clock = Arc::new(ManualClock::new(1_735_689_600_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        signing_key(),
        clock.clone(),
    )
    .expect("upgrade EdgeStore from v22 to latest");
    assert_eq!(
        store.schema_version().expect("schema version"),
        MIGRATIONS.last().expect("migration").version
    );

    let baseline = store
        .upsert_rfid_counter_baseline("printer-zt411r", RfidCounters { valid: 7, void: 2 })
        .expect("upsert baseline");
    assert_eq!(baseline.counters, RfidCounters { valid: 7, void: 2 });

    let pending_a = sample_decision("rfd-001");
    let inserted = store
        .insert_rfid_pending_decision(&pending_a)
        .expect("insert pending decision");
    assert_eq!(inserted.status, RfidDecisionStatus::Pending);
    assert_eq!(inserted.decision, pending_a);
    let _ = store.shutdown();

    // Reopen from disk and confirm persisted rows survived restart.
    let reopened = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        signing_key(),
        clock.clone(),
    )
    .expect("reopen EdgeStore");
    let loaded_baseline = reopened
        .get_rfid_counter_baseline("printer-zt411r")
        .expect("get baseline")
        .expect("baseline must survive restart");
    assert_eq!(loaded_baseline, baseline);
    assert_eq!(
        reopened
            .list_rfid_counter_baselines()
            .expect("list baselines")
            .len(),
        1
    );

    let open = reopened
        .list_rfid_pending_decisions(Some(RfidDecisionStatus::Pending))
        .expect("list open decisions");
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].decision, pending_a);

    clock.advance_ms(1_000);
    let resolved = reopened
        .resolve_rfid_pending_decision("rfd-001", RfidDecision::Confirm, "apikey:station-1")
        .expect("resolve pending decision");
    assert_eq!(resolved.status, RfidDecisionStatus::Confirmed);
    assert_eq!(resolved.resolved_by.as_deref(), Some("apikey:station-1"));
    assert!(resolved.resolved_at.is_some());

    // Resolving a second time must return Conflict.
    let dup = reopened
        .resolve_rfid_pending_decision("rfd-001", RfidDecision::Void, "apikey:station-1")
        .expect_err("double resolve must conflict");
    assert!(matches!(dup, EdgeError::Conflict(_)));

    assert_eq!(
        reopened
            .list_rfid_pending_decisions(Some(RfidDecisionStatus::Pending))
            .expect("list pending after resolve"),
        Vec::<RfidPendingDecisionRecord>::new()
    );
    assert!(
        reopened
            .delete_rfid_counter_baseline("printer-zt411r")
            .expect("delete baseline")
    );
    assert!(
        reopened
            .get_rfid_counter_baseline("printer-zt411r")
            .expect("get deleted baseline")
            .is_none()
    );
    let _ = reopened.shutdown();
}

#[test]
fn rfid_reconciliation_store_enforces_input_bounds() {
    let dir = tempdir().expect("tempdir");
    let db_path = dir.path().join("bounds.db");
    let clock = Arc::new(ManualClock::new(1_735_689_600_000));
    let store = EdgeStore::open(&EdgeStoreConfig::new(&db_path), signing_key(), clock)
        .expect("open EdgeStore");

    let empty_printer = store
        .upsert_rfid_counter_baseline("   ", RfidCounters { valid: 1, void: 0 })
        .expect_err("empty printer_id must be rejected");
    assert!(matches!(empty_printer, EdgeError::BadRequest(_)));

    let overflow_counter = store
        .upsert_rfid_counter_baseline(
            "printer-zt411r",
            RfidCounters {
                valid: u64::MAX,
                void: 0,
            },
        )
        .expect_err("u64::MAX valid counter must be rejected");
    assert!(matches!(overflow_counter, EdgeError::BadRequest(_)));

    let oversized = "x".repeat(MAX_RFID_CONTINUATION_BYTES + 1);
    let oversized_err = store
        .insert_rfid_pending_decision_with_continuation(
            &sample_decision("rfd-oversized"),
            Some(&oversized),
        )
        .expect_err("oversized continuation JSON must be rejected");
    assert!(matches!(oversized_err, EdgeError::BadRequest(_)));

    let _ = store.shutdown();
}
