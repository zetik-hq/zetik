//! Integration tests for the OT Bridge schema migration (EPIC 4.1).

// Rust guideline compliant 2026-12-13

#![expect(
    clippy::expect_used,
    reason = "integration test helpers panic via expect on setup failures"
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use rusqlite::{Connection, params};
use tempfile::TempDir;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    CreatePrinterEndpointInput, CreatePrinterPoolInput, EdgeStore, EdgeStoreConfig,
    IdempotencyReservation, LedgerEventInput, MIGRATIONS, ManualClock, ReservePrintJobInput,
    check_pg17_ddl_parity, expected_schema_tables,
};
use zetik_spool::PoolRole;

const T0_MS: i64 = 1_760_000_000_000;
const OT_TABLES: [&str; 3] = [
    "ot_plc_handshake_profiles",
    "ot_vision_camera_endpoints",
    "ot_vision_escalation_policies",
];

fn test_signing_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x2a; 64]).expect("test signing key")
}

fn open_store(path: &Path) -> EdgeStore {
    EdgeStore::open(
        &EdgeStoreConfig::new(path),
        test_signing_key(),
        Arc::new(ManualClock::new(T0_MS)),
    )
    .expect("open edge store")
}

fn create_pool(store: &EdgeStore) -> String {
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-ot".to_owned()),
            site_id: "site-1".to_owned(),
            name: "Line 4".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool")
        .id
}

fn endpoint_input(pool_id: &str, name: &str, protocol: &str) -> CreatePrinterEndpointInput {
    CreatePrinterEndpointInput {
        id: Some(format!("prn-{name}")),
        pool_id: pool_id.to_owned(),
        name: name.to_owned(),
        host: "10.0.0.10".to_owned(),
        port: 9100,
        protocol: protocol.to_owned(),
        role: PoolRole::Primary,
        dpi: 300,
        head_max_um: 1_000_000,
    }
}

fn job_input(pool_id: &str, key: &str, source: &str) -> ReservePrintJobInput {
    ReservePrintJobInput {
        idempotency_key: key.to_owned(),
        payload_hash: [0x11_u8; 32],
        template_commit_id: None,
        pool_id: pool_id.to_owned(),
        quantity: 1,
        source: source.to_owned(),
    }
}

fn count_rows(conn: &Connection, sql: &str) -> i64 {
    conn.query_row(sql, [], |r| r.get(0)).expect("count rows")
}

#[test]
fn ot_bridge_migration_is_present_and_keeps_pg17_parity() {
    check_pg17_ddl_parity().expect("PG17 DDL parity must hold");
    let v20 = MIGRATIONS
        .iter()
        .find(|m| m.version == 20)
        .expect("migration v20 must exist");
    assert_eq!(v20.name, "020_ot_bridge_schema");
    let last = MIGRATIONS.last().expect("at least one migration");
    assert_eq!(
        usize::try_from(last.version).expect("u32 fits usize"),
        MIGRATIONS.len()
    );
    for table in OT_TABLES {
        assert!(
            expected_schema_tables().contains(&table),
            "{table} must be an expected schema table"
        );
    }
}

#[test]
fn fresh_database_accepts_coder_protocols_ot_job_sources_and_vision_grades() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("fresh.db");
    let store = open_store(&db_path);
    assert_eq!(
        store.schema_version().expect("schema version"),
        MIGRATIONS.last().expect("migration").version
    );

    let pool_id = create_pool(&store);
    for (name, protocol) in [
        ("domino", "CODER_DOMINO"),
        ("markem", "CODER_MARKEM"),
        ("videojet", "CODER_VIDEOJET"),
        ("zebra", "ZPL"),
    ] {
        let record = store
            .create_printer_endpoint(endpoint_input(&pool_id, name, protocol))
            .unwrap_or_else(|err| panic!("{protocol} endpoint must be accepted: {err}"));
        assert_eq!(record.protocol, protocol);
    }
    assert!(
        store
            .create_printer_endpoint(endpoint_input(&pool_id, "bogus", "CODER_BOGUS"))
            .is_err(),
        "unknown coder protocol must be rejected"
    );

    for (idx, source) in ["OPC_UA", "MODBUS", "SPARKPLUG_B", "ERP", "REST"]
        .into_iter()
        .enumerate()
    {
        let reservation = store
            .reserve_print_job(job_input(&pool_id, &format!("idem-{idx}"), source))
            .unwrap_or_else(|err| panic!("{source} job source must be accepted: {err}"));
        let IdempotencyReservation::Created(job) = reservation else {
            panic!("{source} job must be created");
        };
        assert_eq!(job.source, source);
    }
    assert!(
        store
            .reserve_print_job(job_input(&pool_id, "idem-bad", "TELNET"))
            .is_err(),
        "unknown job source must be rejected"
    );
    store.shutdown().expect("shutdown");
    drop(store);

    let conn = Connection::open(&db_path).expect("raw sqlite");
    conn.execute(
        "UPDATE printer_endpoints SET last_vision_grade = 'B' WHERE id = 'prn-zebra'",
        [],
    )
    .expect("grade B accepted");
    assert!(
        conn.execute(
            "UPDATE printer_endpoints SET last_vision_grade = 'E' WHERE id = 'prn-zebra'",
            [],
        )
        .is_err(),
        "ISO grade E does not exist"
    );
    let unset: i64 = count_rows(
        &conn,
        "SELECT COUNT(*) FROM printer_endpoints WHERE last_vision_grade IS NULL",
    );
    assert_eq!(unset, 3, "new endpoints start without a vision grade");
}

#[test]
fn fresh_database_persists_ot_configuration_tables() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("ot_config.db");
    let store = open_store(&db_path);
    let pool_id = create_pool(&store);
    let printer = store
        .create_printer_endpoint(endpoint_input(&pool_id, "zebra", "ZPL"))
        .expect("printer");
    store.shutdown().expect("shutdown");
    drop(store);

    let conn = Connection::open(&db_path).expect("raw sqlite");
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .expect("fk on");
    conn.execute(
        "INSERT INTO ot_plc_handshake_profiles
            (id, line_id, protocol, endpoint_url, pool_id, profile_json, created_at, updated_at)
         VALUES ('plc-1', 'line-4', 'OPC_UA', 'opc.tcp://10.0.0.5:4840', ?1, '{}', 'now', 'now')",
        params![pool_id],
    )
    .expect("insert handshake profile");
    assert!(
        conn.execute(
            "INSERT INTO ot_plc_handshake_profiles
                (id, line_id, protocol, endpoint_url, pool_id, profile_json, created_at, updated_at)
             VALUES ('plc-2', 'line-5', 'PROFINET', 'x', ?1, '{}', 'now', 'now')",
            params![pool_id],
        )
        .is_err(),
        "unsupported PLC protocol must be rejected"
    );

    conn.execute(
        "INSERT INTO ot_vision_camera_endpoints
            (id, line_id, name, vendor, host, port, printer_endpoint_id, created_at, updated_at)
         VALUES ('cam-1', 'line-4', 'Verifier', 'COGNEX', '10.0.0.6', 23, ?1, 'now', 'now')",
        params![printer.id],
    )
    .expect("insert camera endpoint");
    assert!(
        conn.execute(
            "INSERT INTO ot_vision_camera_endpoints
                (id, line_id, name, vendor, host, port, created_at, updated_at)
             VALUES ('cam-2', 'line-4', 'Other', 'ACME', '10.0.0.7', 23, 'now', 'now')",
            [],
        )
        .is_err(),
        "unsupported camera vendor must be rejected"
    );

    conn.execute(
        "INSERT INTO ot_vision_escalation_policies (line_id, created_at, updated_at)
         VALUES ('line-4', 'now', 'now')",
        [],
    )
    .expect("insert default policy");
    let (action, diverter, threshold): (String, i64, i64) = conn
        .query_row(
            "SELECT grade_c_action, diverter_enabled, failover_after_consecutive_failures
             FROM ot_vision_escalation_policies WHERE line_id = 'line-4'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("read policy");
    assert_eq!(action, "WARN_ONLY");
    assert_eq!(diverter, 0);
    assert_eq!(threshold, 3);
    assert!(
        conn.execute(
            "INSERT INTO ot_vision_escalation_policies
                (line_id, failover_after_consecutive_failures, created_at, updated_at)
             VALUES ('line-5', 0, 'now', 'now')",
            [],
        )
        .is_err(),
        "a zero failover threshold must be rejected"
    );
}

/// Builds a v19 database holding endpoints, jobs, a station job and a copied ledger chain.
fn build_v19_database(db_path: &Path, ledger_rows: &[LedgerRow]) {
    let conn = Connection::open(db_path).expect("open raw sqlite");
    conn.execute_batch(
        "CREATE TABLE schema_migrations (
            version INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            applied_at_ms INTEGER NOT NULL
        );",
    )
    .expect("schema_migrations");
    for migration in MIGRATIONS.iter().filter(|m| m.version <= 19) {
        conn.execute_batch(migration.sql)
            .unwrap_or_else(|err| panic!("v{} sql failed: {err}", migration.version));
        conn.execute(
            "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
            params![migration.version, migration.name, T0_MS],
        )
        .expect("record migration");
    }

    conn.execute_batch(
        "INSERT INTO printer_pools (id, site_id, name, created_at, updated_at)
            VALUES ('pool-1', 'site-1', 'Line 1', 't', 't');
         INSERT INTO printer_endpoints (
            id, pool_id, name, host, port, protocol, role, dpi, created_at, updated_at,
            rfid_capable, rfid_max_attempts, rfid_write_power, offset_x_um, offset_y_um)
            VALUES ('prn-1', 'pool-1', 'Zebra', '10.0.0.1', 9100, 'ZPL', 'PRIMARY', 300, 't', 't',
                    1, 5, 18, -250, 400);
         INSERT INTO templates (id, tenant_id, slug, name, created_at, updated_at)
            VALUES ('tpl-1', 't1', 'tpl', 'Template', 't', 't');
         INSERT INTO station_profiles (id, name, template_id, pool_id, created_at, updated_at)
            VALUES ('st-1', 'Station 1', 'tpl-1', 'pool-1', 't', 't');
         INSERT INTO print_jobs (
            id, idempotency_key, payload_hash, pool_id, printer_endpoint_id, quantity,
            printed_count, status, source, created_at, updated_at)
            VALUES ('job-1', 'idem-legacy', zeroblob(32), 'pool-1', 'prn-1', 3, 2, 'PAUSED',
                    'WATCHED_FOLDER', 't', 't');
         INSERT INTO station_print_jobs (
            job_id, station_id, pool_id, variables_json, quantity, created_at, updated_at)
            VALUES ('job-1', 'st-1', 'pool-1', '{}', 3, 't', 't');",
    )
    .expect("insert v19 rows");

    for row in ledger_rows {
        conn.execute(
            "INSERT INTO print_ledger (
                seq_no, event_id, event_type, occurred_at, job_id, actor_id, payload_cbor,
                prev_entry_hash, entry_hash, seal_suite_id, seal_signature, seal_verifying_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                row.seq_no,
                row.event_id,
                row.event_type,
                row.occurred_at,
                row.job_id,
                row.actor_id,
                row.payload_cbor,
                row.prev_entry_hash,
                row.entry_hash,
                row.seal_suite_id,
                row.seal_signature,
                row.seal_verifying_key,
            ],
        )
        .expect("copy ledger row");
    }
}

struct LedgerRow {
    seq_no: i64,
    event_id: String,
    event_type: String,
    occurred_at: String,
    job_id: Option<String>,
    actor_id: String,
    payload_cbor: Vec<u8>,
    prev_entry_hash: Vec<u8>,
    entry_hash: Vec<u8>,
    seal_suite_id: Option<i64>,
    seal_signature: Option<Vec<u8>>,
    seal_verifying_key: Option<Vec<u8>>,
}

/// Produces a genuine sealed ledger chain by writing events through a real store.
fn produce_ledger_chain(dir: &Path) -> Vec<LedgerRow> {
    let source_path = dir.join("chain_source.db");
    let store = open_store(&source_path);
    for idx in 0..3 {
        store
            .append_ledger_event(LedgerEventInput {
                event_id: format!("evt-{idx}"),
                event_type: "PRINT_COMPLETED".to_owned(),
                job_id: Some("job-1".to_owned()),
                actor_id: "edge".to_owned(),
                payload: BTreeMap::new(),
            })
            .expect("append ledger event");
    }
    store.shutdown().expect("seal on shutdown");
    drop(store);

    let conn = Connection::open(&source_path).expect("raw source");
    let mut stmt = conn
        .prepare(
            "SELECT seq_no, event_id, event_type, occurred_at, job_id, actor_id, payload_cbor,
                    prev_entry_hash, entry_hash, seal_suite_id, seal_signature, seal_verifying_key
             FROM print_ledger ORDER BY seq_no",
        )
        .expect("prepare ledger read");
    stmt.query_map([], |r| {
        Ok(LedgerRow {
            seq_no: r.get(0)?,
            event_id: r.get(1)?,
            event_type: r.get(2)?,
            occurred_at: r.get(3)?,
            job_id: r.get(4)?,
            actor_id: r.get(5)?,
            payload_cbor: r.get(6)?,
            prev_entry_hash: r.get(7)?,
            entry_hash: r.get(8)?,
            seal_suite_id: r.get(9)?,
            seal_signature: r.get(10)?,
            seal_verifying_key: r.get(11)?,
        })
    })
    .expect("query ledger")
    .collect::<Result<Vec<_>, _>>()
    .expect("decode ledger rows")
}

#[test]
fn existing_v19_database_upgrades_in_place_preserving_rows_and_ledger_chain() {
    let dir = TempDir::new().expect("tempdir");
    let ledger_rows = produce_ledger_chain(dir.path());
    assert!(
        ledger_rows.len() >= 3,
        "source chain holds the appended events"
    );

    let db_path = dir.path().join("legacy_v19.db");
    build_v19_database(&db_path, &ledger_rows);

    let store = open_store(&db_path);
    assert_eq!(
        store.schema_version().expect("schema version"),
        MIGRATIONS.last().expect("migration").version
    );
    let report = store
        .verify_ledger(None)
        .expect("ledger chain survives migration");
    assert_eq!(
        report.total_entries,
        u64::try_from(ledger_rows.len()).expect("len fits u64")
    );

    let endpoints = store
        .list_printer_endpoints(Some("pool-1"))
        .expect("list endpoints");
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0].id, "prn-1");
    assert_eq!(endpoints[0].protocol, "ZPL");

    store
        .create_printer_endpoint(endpoint_input("pool-1", "domino", "CODER_DOMINO"))
        .expect("coder protocol accepted after upgrade");
    store
        .reserve_print_job(job_input("pool-1", "idem-plc", "SPARKPLUG_B"))
        .expect("OT job source accepted after upgrade");
    store.shutdown().expect("shutdown");
    drop(store);

    let conn = Connection::open(&db_path).expect("raw sqlite");
    let (rfid_capable, attempts, power, off_x, off_y, grade): (
        i64,
        i64,
        i64,
        i64,
        i64,
        Option<String>,
    ) = conn
        .query_row(
            "SELECT rfid_capable, rfid_max_attempts, rfid_write_power, offset_x_um, offset_y_um,
                    last_vision_grade
             FROM printer_endpoints WHERE id = 'prn-1'",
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
        .expect("legacy endpoint row");
    assert_eq!((rfid_capable, attempts, power), (1, 5, 18));
    assert_eq!((off_x, off_y), (-250, 400));
    assert_eq!(grade, None);

    let (status, source, printed): (String, String, i64) = conn
        .query_row(
            "SELECT status, source, printed_count FROM print_jobs WHERE id = 'job-1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("legacy job row");
    assert_eq!(
        (status.as_str(), source.as_str(), printed),
        ("PAUSED", "WATCHED_FOLDER", 2)
    );
    assert_eq!(
        count_rows(
            &conn,
            "SELECT COUNT(*) FROM station_print_jobs WHERE job_id = 'job-1'"
        ),
        1,
        "station job must survive the print_jobs rebuild"
    );
    assert_eq!(
        count_rows(&conn, "SELECT COUNT(*) FROM pragma_foreign_key_check"),
        0
    );
    for index in [
        "idx_printer_endpoints_pool_id",
        "idx_print_jobs_pool_status",
    ] {
        let found: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                params![index],
                |r| r.get(0),
            )
            .expect("index lookup");
        assert_eq!(found, 1, "{index} must be recreated");
    }
}
