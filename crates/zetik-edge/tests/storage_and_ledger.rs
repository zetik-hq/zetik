//! Integration tests for `zetik-edge` SQLite WAL storage, append-only `print_ledger`,
//! deterministic RFC 8949 CBOR encoding, periodic PQC seals, and entitlements.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use rusqlite::Connection;
use tempfile::TempDir;
use zetik_crypto::{AuditHash, CompositeSigningKey, SuiteId, compute_audit_entry_hash};
use zetik_edge::{
    CborValue, Clock, CommunityEntitlementProvider, DEFAULT_SEAL_EVERY_ENTRIES,
    DEFAULT_SEAL_INTERVAL_MS, EdgeCapability, EdgeError, EdgeStore, EdgeStoreConfig,
    EntitlementProvider, LedgerEntry, LedgerEventInput, LedgerSeal, LedgerVerificationReport,
    ManualClock, SEAL_CHECKPOINT_EVENT_TYPE, SealReason, SystemClock, check_pg17_ddl_parity,
    encode_deterministic_cbor, expected_schema_tables,
};

fn test_signing_key(seed_byte: u8) -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[seed_byte; 64])
        .unwrap_or_else(|err| panic!("failed to derive test signing key: {err}"))
}

fn sample_event(id: &str, seq_label: u64) -> LedgerEventInput {
    let mut payload = BTreeMap::new();
    payload.insert("label_index".to_owned(), CborValue::Unsigned(seq_label));
    payload.insert(
        "printer_id".to_owned(),
        CborValue::Text("zebra-zt411-01".to_owned()),
    );
    payload.insert("copies".to_owned(), CborValue::Unsigned(1));
    LedgerEventInput {
        event_id: id.to_owned(),
        event_type: "PRINT_COMPLETED".to_owned(),
        job_id: Some(format!("job-{seq_label}")),
        actor_id: "erp-wms".to_owned(),
        payload,
    }
}

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<EdgeError>();
    assert_send_sync::<CborValue>();
    assert_send_sync::<SystemClock>();
    assert_send_sync::<ManualClock>();
    assert_send_sync::<CommunityEntitlementProvider>();
    assert_send_sync::<EdgeCapability>();
    assert_send_sync::<EdgeStore>();
    assert_send_sync::<EdgeStoreConfig>();
    assert_send_sync::<LedgerEventInput>();
    assert_send_sync::<LedgerEntry>();
    assert_send_sync::<LedgerSeal>();
    assert_send_sync::<LedgerVerificationReport>();
    assert_send_sync::<SealReason>();
}

#[test]
fn deterministic_cbor_matches_rfc8949_vectors_and_canonical_key_order() {
    // RFC 8949 Appendix A known-good vectors
    assert_eq!(
        encode_deterministic_cbor(&CborValue::Unsigned(0)),
        vec![0x00]
    );
    assert_eq!(
        encode_deterministic_cbor(&CborValue::Unsigned(23)),
        vec![0x17]
    );
    assert_eq!(
        encode_deterministic_cbor(&CborValue::Unsigned(24)),
        vec![0x18, 0x18]
    );
    assert_eq!(
        encode_deterministic_cbor(&CborValue::Integer(-1)),
        vec![0x20]
    );
    assert_eq!(
        encode_deterministic_cbor(&CborValue::Integer(-100)),
        vec![0x38, 0x63]
    );
    assert_eq!(
        encode_deterministic_cbor(&CborValue::Text(String::new())),
        vec![0x60]
    );
    assert_eq!(
        encode_deterministic_cbor(&CborValue::Text("a".to_owned())),
        vec![0x61, 0x61]
    );
    assert_eq!(
        encode_deterministic_cbor(&CborValue::Array(vec![
            CborValue::Unsigned(1),
            CborValue::Unsigned(2),
            CborValue::Unsigned(3),
        ])),
        vec![0x83, 0x01, 0x02, 0x03]
    );

    // RFC 8949 Section 4.2.1: map keys sorted by bytewise lexicographic order of encoded keys
    // "z" encodes as [0x61, b'z'] (shorter length prefix 0x61 < 0x62 for "aa")
    let mut map_a = BTreeMap::new();
    map_a.insert("aa".to_owned(), CborValue::Unsigned(2));
    map_a.insert("z".to_owned(), CborValue::Unsigned(1));

    let mut map_b = BTreeMap::new();
    map_b.insert("z".to_owned(), CborValue::Unsigned(1));
    map_b.insert("aa".to_owned(), CborValue::Unsigned(2));

    let encoded_a = encode_deterministic_cbor(&CborValue::Map(map_a));
    let encoded_b = encode_deterministic_cbor(&CborValue::Map(map_b));
    assert_eq!(encoded_a, encoded_b);
    assert_eq!(
        encoded_a,
        vec![0xa2, 0x61, b'z', 0x01, 0x62, b'a', b'a', 0x02]
    );
}

#[test]
fn community_entitlement_provider_enables_all_epic_1_6_capabilities() {
    let provider = CommunityEntitlementProvider;
    assert_eq!(provider.edition_label(), "community");

    let community_caps = [
        EdgeCapability::EdgePrint,
        EdgeCapability::PrinterPoolFailover,
        EdgeCapability::WatchedFolders,
        EdgeCapability::MqttIngestion,
        EdgeCapability::TeleMaintenanceLevel1,
        EdgeCapability::TeleMaintenanceLevel2,
        EdgeCapability::LedgerVerification,
    ];
    for cap in community_caps {
        assert!(provider.is_enabled(cap), "expected {cap:?} to be enabled");
    }

    let enterprise_caps = [
        EdgeCapability::HubSync,
        EdgeCapability::CompliancePart11,
        EdgeCapability::AirGapDiagnostics,
        EdgeCapability::TeleMaintenanceLevel3,
    ];
    for cap in enterprise_caps {
        assert!(!provider.is_enabled(cap), "expected {cap:?} to be disabled");
    }
}

#[test]
fn manual_clock_advances_deterministically() {
    let clock = ManualClock::new(1_700_000_000_000);
    assert_eq!(clock.now_unix_ms(), 1_700_000_000_000);
    clock.advance_secs(300);
    assert_eq!(clock.now_unix_ms(), 1_700_000_300_000);
}

#[test]
fn sqlite_wal_initializes_all_canonical_and_operational_tables_with_pg17_parity() {
    check_pg17_ddl_parity().unwrap_or_else(|err| panic!("PG17 DDL parity failed: {err}"));

    let dir = TempDir::new().unwrap_or_else(|err| panic!("tempdir failed: {err}"));
    let db_path = dir.path().join("edge.db");
    let clock = Arc::new(ManualClock::new(1_733_640_000_000));

    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x11),
        clock,
    )
    .unwrap_or_else(|err| panic!("failed to open EdgeStore: {err}"));

    let journal = store
        .journal_mode()
        .unwrap_or_else(|err| panic!("journal_mode failed: {err}"));
    assert_eq!(journal.to_ascii_lowercase(), "wal");

    let version = store
        .schema_version()
        .unwrap_or_else(|err| panic!("schema_version failed: {err}"));
    assert!(version >= 1);

    let actual_tables: BTreeSet<String> = store
        .list_tables()
        .unwrap_or_else(|err| panic!("list_tables failed: {err}"))
        .into_iter()
        .collect();

    for expected in expected_schema_tables() {
        assert!(
            actual_tables.contains(*expected),
            "missing required table `{expected}` in {actual_tables:?}"
        );
    }

    // Reopening the same database must be idempotent.
    let _ = store
        .shutdown()
        .unwrap_or_else(|err| panic!("shutdown failed: {err}"));
    let reopened = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x11),
        Arc::new(ManualClock::new(1_733_640_001_000)),
    )
    .unwrap_or_else(|err| panic!("reopen failed: {err}"));
    assert_eq!(
        reopened
            .schema_version()
            .unwrap_or_else(|err| panic!("schema_version failed: {err}")),
        version
    );
}

#[test]
fn print_ledger_triggers_abort_update_and_delete() {
    let dir = TempDir::new().unwrap_or_else(|err| panic!("tempdir failed: {err}"));
    let db_path = dir.path().join("append_only.db");
    let clock = Arc::new(ManualClock::new(1_733_640_000_000));

    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x22),
        clock,
    )
    .unwrap_or_else(|err| panic!("open failed: {err}"));

    let entry = store
        .append_ledger_event(sample_event("evt-1", 1))
        .unwrap_or_else(|err| panic!("append failed: {err}"));
    assert_eq!(entry.seq_no, 1);

    let raw_conn =
        Connection::open(&db_path).unwrap_or_else(|err| panic!("raw sqlite open failed: {err}"));

    let update_err = raw_conn
        .execute(
            "UPDATE print_ledger SET actor_id = 'tampered' WHERE seq_no = 1",
            [],
        )
        .expect_err("UPDATE on print_ledger must be rejected by trigger");
    assert!(
        update_err.to_string().contains("UPDATE is forbidden"),
        "unexpected UPDATE error: {update_err}"
    );

    let delete_err = raw_conn
        .execute("DELETE FROM print_ledger WHERE seq_no = 1", [])
        .expect_err("DELETE on print_ledger must be rejected by trigger");
    assert!(
        delete_err.to_string().contains("DELETE is forbidden"),
        "unexpected DELETE error: {delete_err}"
    );

    let report = store
        .verify_ledger(Some(&store.verifying_key()))
        .unwrap_or_else(|err| panic!("verify_ledger failed: {err}"));
    assert_eq!(report.total_entries, 1);
}

#[test]
fn print_ledger_chains_sha512_and_seals_at_1000_entries_threshold() {
    assert_eq!(DEFAULT_SEAL_EVERY_ENTRIES, 1_000);
    assert_eq!(DEFAULT_SEAL_INTERVAL_MS, 300_000);

    let dir = TempDir::new().unwrap_or_else(|err| panic!("tempdir failed: {err}"));
    let db_path = dir.path().join("seal_1000.db");
    let clock = Arc::new(ManualClock::new(1_733_640_000_000));

    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x33),
        clock,
    )
    .unwrap_or_else(|err| panic!("open failed: {err}"));

    let mut expected_prev = AuditHash::GENESIS;
    for seq in 1..=1_000_u64 {
        let entry = store
            .append_ledger_event(sample_event(&format!("evt-{seq}"), seq))
            .unwrap_or_else(|err| panic!("append {seq} failed: {err}"));

        assert_eq!(entry.seq_no, seq);
        assert_eq!(entry.prev_entry_hash, expected_prev);
        let expected_hash = compute_audit_entry_hash(seq, &expected_prev, &entry.payload_cbor);
        assert_eq!(entry.entry_hash, expected_hash);
        expected_prev = entry.entry_hash;

        if seq < 1_000 {
            assert!(entry.seal.is_none(), "entry {seq} should not be sealed yet");
        } else {
            let seal = entry
                .seal
                .as_ref()
                .unwrap_or_else(|| panic!("entry 1000 must carry composite PQC seal"));
            assert_eq!(seal.suite_id, SuiteId::Ed25519MlDsa65);
        }
    }

    let report = store
        .verify_ledger(Some(&store.verifying_key()))
        .unwrap_or_else(|err| panic!("verify_ledger failed: {err}"));
    assert_eq!(report.total_entries, 1_000);
    assert_eq!(report.sealed_entries, 1);
    assert_eq!(report.last_seq_no, 1_000);
    assert_eq!(report.last_sealed_seq_no, Some(1_000));
    assert_eq!(report.last_entry_hash, expected_prev);
}

#[test]
fn print_ledger_seals_after_five_minutes_and_on_graceful_shutdown() {
    let dir = TempDir::new().unwrap_or_else(|err| panic!("tempdir failed: {err}"));
    let db_path = dir.path().join("seal_timer_shutdown.db");
    let clock = Arc::new(ManualClock::new(1_733_640_000_000));

    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x44),
        Arc::clone(&clock) as Arc<dyn Clock>,
    )
    .unwrap_or_else(|err| panic!("open failed: {err}"));
    let vk = store.verifying_key();

    for seq in 1..=3_u64 {
        let _ = store
            .append_ledger_event(sample_event(&format!("pre-timer-{seq}"), seq))
            .unwrap_or_else(|err| panic!("append failed: {err}"));
    }

    // 4m 59s is not yet due.
    clock.advance_secs(299);
    assert!(
        store
            .seal_if_due()
            .unwrap_or_else(|err| panic!("seal_if_due failed: {err}"))
            .is_none()
    );

    // At 5m 00s, periodic_pqc_seal must fire.
    clock.advance_secs(1);
    let timer_seal = store
        .seal_if_due()
        .unwrap_or_else(|err| panic!("seal_if_due failed: {err}"))
        .unwrap_or_else(|| panic!("expected 5-minute periodic seal checkpoint"));
    assert_eq!(timer_seal.seq_no, 4);
    assert_eq!(timer_seal.event_type, SEAL_CHECKPOINT_EVENT_TYPE);
    assert!(timer_seal.seal.is_some());

    // Append 2 more unsealed entries and verify graceful shutdown seals them.
    for seq in 5..=6_u64 {
        let _ = store
            .append_ledger_event(sample_event(&format!("post-timer-{seq}"), seq))
            .unwrap_or_else(|err| panic!("append failed: {err}"));
    }

    let shutdown_seal = store
        .shutdown()
        .unwrap_or_else(|err| panic!("shutdown failed: {err}"))
        .unwrap_or_else(|| panic!("expected graceful shutdown seal checkpoint"));
    assert_eq!(shutdown_seal.seq_no, 7);
    assert_eq!(shutdown_seal.event_type, SEAL_CHECKPOINT_EVENT_TYPE);
    assert!(shutdown_seal.seal.is_some());

    let reopened = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x44),
        Arc::new(ManualClock::new(1_733_640_400_000)),
    )
    .unwrap_or_else(|err| panic!("reopen failed: {err}"));
    let report = reopened
        .verify_ledger(Some(&vk))
        .unwrap_or_else(|err| panic!("verify_ledger failed after reopen: {err}"));
    assert_eq!(report.total_entries, 7);
    assert_eq!(report.sealed_entries, 2);
    assert_eq!(report.last_sealed_seq_no, Some(7));
}

fn setup_tamper_db(
    seed: u8,
) -> (
    TempDir,
    std::path::PathBuf,
    zetik_crypto::CompositeVerifyingKey,
) {
    let dir = TempDir::new().unwrap_or_else(|err| panic!("tempdir failed: {err}"));
    let db_path = dir.path().join("tamper.db");
    let clock = Arc::new(ManualClock::new(1_733_640_000_000));

    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(seed),
        clock,
    )
    .unwrap_or_else(|err| panic!("open failed: {err}"));
    let vk = store.verifying_key();

    for seq in 1..=5_u64 {
        let _ = store
            .append_ledger_event(sample_event(&format!("t-{seq}"), seq))
            .unwrap_or_else(|err| panic!("append failed: {err}"));
    }
    let _ = store
        .seal_ledger(SealReason::Manual)
        .unwrap_or_else(|err| panic!("manual seal failed: {err}"));

    let ok_report = store
        .verify_ledger(Some(&vk))
        .unwrap_or_else(|err| panic!("baseline verify failed: {err}"));
    assert_eq!(ok_report.total_entries, 6);
    assert_eq!(ok_report.sealed_entries, 1);

    let _ = store
        .shutdown()
        .unwrap_or_else(|err| panic!("shutdown failed: {err}"));
    (dir, db_path, vk)
}

#[test]
fn verify_ledger_detects_single_bit_payload_and_seal_tamper() {
    let (_dir, db_path, vk) = setup_tamper_db(0x55);

    let raw_conn =
        Connection::open(&db_path).unwrap_or_else(|err| panic!("raw open failed: {err}"));
    raw_conn
        .execute_batch(
            "DROP TRIGGER trg_print_ledger_no_update;
             DROP TRIGGER trg_print_ledger_no_delete;",
        )
        .unwrap_or_else(|err| panic!("drop triggers failed: {err}"));

    // 1. Single-bit flip in payload_cbor at seq_no = 2.
    let orig_payload: Vec<u8> = raw_conn
        .query_row(
            "SELECT payload_cbor FROM print_ledger WHERE seq_no = 2",
            [],
            |row| row.get(0),
        )
        .unwrap_or_else(|err| panic!("read payload failed: {err}"));
    let mut bad_payload = orig_payload.clone();
    bad_payload[0] ^= 0x01;
    raw_conn
        .execute(
            "UPDATE print_ledger SET payload_cbor = ?1 WHERE seq_no = 2",
            rusqlite::params![bad_payload],
        )
        .unwrap_or_else(|err| panic!("tamper payload failed: {err}"));

    let verifier_store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x55),
        Arc::new(ManualClock::new(1_733_640_100_000)),
    )
    .unwrap_or_else(|err| panic!("reopen failed: {err}"));
    let payload_err = verifier_store
        .verify_ledger(Some(&vk))
        .expect_err("1-bit payload tamper must be detected");
    assert!(matches!(
        payload_err,
        EdgeError::LedgerIntegrityViolation { seq_no: 2, .. }
    ));

    // 2. Restore payload_cbor, then flip 1 bit in seal_signature at seq_no = 6.
    raw_conn
        .execute(
            "UPDATE print_ledger SET payload_cbor = ?1 WHERE seq_no = 2",
            rusqlite::params![orig_payload],
        )
        .unwrap_or_else(|err| panic!("restore payload failed: {err}"));

    let orig_sig: Vec<u8> = raw_conn
        .query_row(
            "SELECT seal_signature FROM print_ledger WHERE seq_no = 6",
            [],
            |row| row.get(0),
        )
        .unwrap_or_else(|err| panic!("read seal_signature failed: {err}"));
    let mut bad_sig = orig_sig;
    let last_idx = bad_sig.len() - 1;
    bad_sig[last_idx] ^= 0x01;
    raw_conn
        .execute(
            "UPDATE print_ledger SET seal_signature = ?1 WHERE seq_no = 6",
            rusqlite::params![bad_sig],
        )
        .unwrap_or_else(|err| panic!("tamper signature failed: {err}"));

    let sig_err = verifier_store
        .verify_ledger(Some(&vk))
        .expect_err("1-bit PQC seal tamper must be detected");
    assert!(matches!(
        sig_err,
        EdgeError::LedgerIntegrityViolation { seq_no: 6, .. }
    ));
}

#[test]
fn verify_ledger_detects_missing_row_and_wrong_verifying_key() {
    let (_dir, db_path, vk) = setup_tamper_db(0x56);

    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x56),
        Arc::new(ManualClock::new(1_733_640_100_000)),
    )
    .unwrap_or_else(|err| panic!("reopen failed: {err}"));

    let wrong_vk = test_signing_key(0x99).verifying_key();
    let wrong_key_err = store
        .verify_ledger(Some(&wrong_vk))
        .expect_err("wrong verifying key must fail verification");
    assert!(matches!(
        wrong_key_err,
        EdgeError::LedgerIntegrityViolation { seq_no: 6, .. }
    ));

    let raw_conn =
        Connection::open(&db_path).unwrap_or_else(|err| panic!("raw open failed: {err}"));
    raw_conn
        .execute_batch("DROP TRIGGER trg_print_ledger_no_delete;")
        .unwrap_or_else(|err| panic!("drop delete trigger failed: {err}"));
    raw_conn
        .execute("DELETE FROM print_ledger WHERE seq_no = 3", [])
        .unwrap_or_else(|err| panic!("delete row failed: {err}"));

    let missing_err = store
        .verify_ledger(Some(&vk))
        .expect_err("missing row tamper must be detected");
    assert!(matches!(
        missing_err,
        EdgeError::LedgerIntegrityViolation { seq_no: 4, .. }
    ));
}

#[test]
fn single_writer_and_parallel_wal_readers_sustain_burst_without_sqlite_busy() {
    let dir = TempDir::new().unwrap_or_else(|err| panic!("tempdir failed: {err}"));
    let db_path = dir.path().join("burst.db");
    let clock = Arc::new(ManualClock::new(1_733_640_000_000));

    let mut cfg = EdgeStoreConfig::new(&db_path);
    cfg.reader_pool_size = 6;
    cfg.seal_every_entries = 100;

    let store = EdgeStore::open(&cfg, test_signing_key(0x66), clock)
        .unwrap_or_else(|err| panic!("open failed: {err}"));
    let vk = store.verifying_key();

    let stop_readers = Arc::new(AtomicBool::new(false));
    let mut reader_handles = Vec::new();
    for _ in 0..6 {
        let reader_store = store.clone();
        let stop_flag = Arc::clone(&stop_readers);
        reader_handles.push(thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                let entries = reader_store
                    .read_ledger_entries(1, 64)
                    .unwrap_or_else(|err| panic!("concurrent WAL read failed: {err}"));
                let _ = entries.len();
            }
        }));
    }

    let writers = 12_u64;
    let per_writer = 25_u64;
    let mut writer_handles = Vec::new();
    for w in 0..writers {
        let writer_store = store.clone();
        writer_handles.push(thread::spawn(move || {
            for i in 0..per_writer {
                let id = format!("burst-w{w}-i{i}");
                let entry = writer_store
                    .append_ledger_event(sample_event(&id, w * per_writer + i))
                    .unwrap_or_else(|err| panic!("concurrent burst write failed: {err}"));
                assert!(entry.seq_no >= 1);
            }
        }));
    }

    for handle in writer_handles {
        handle
            .join()
            .unwrap_or_else(|_| panic!("writer thread panicked"));
    }
    stop_readers.store(true, Ordering::Relaxed);
    for handle in reader_handles {
        handle
            .join()
            .unwrap_or_else(|_| panic!("reader thread panicked"));
    }

    let report = store
        .verify_ledger(Some(&vk))
        .unwrap_or_else(|err| panic!("post-burst verify_ledger failed: {err}"));
    assert_eq!(report.total_entries, writers * per_writer);
    assert_eq!(report.sealed_entries, 3);
    assert_eq!(report.last_seq_no, writers * per_writer);
    assert_eq!(report.last_sealed_seq_no, Some(300));
}

#[test]
fn print_ledger_enforces_unique_idempotency_key_at_sqlite_level() {
    let dir = TempDir::new().unwrap_or_else(|err| panic!("tempdir failed: {err}"));
    let db_path = dir.path().join("idempotency_ledger.db");
    let clock = Arc::new(ManualClock::new(1_733_640_000_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x77),
        clock,
    )
    .unwrap_or_else(|err| panic!("open failed: {err}"));

    let mut payload1 = BTreeMap::new();
    payload1.insert(
        "idempotency_key".to_owned(),
        CborValue::Text("idem-unique-001".to_owned()),
    );
    store
        .append_ledger_event(LedgerEventInput {
            event_id: "evt-idem-1".to_owned(),
            event_type: "PRINT_DISPATCHED".to_owned(),
            job_id: Some("job-1".to_owned()),
            actor_id: "apikey:test".to_owned(),
            payload: payload1,
        })
        .expect("first PRINT_DISPATCHED with unique idempotency_key must succeed");

    // Duplicate idempotency_key on PRINT_DISPATCHED must be rejected by idx_print_ledger_idempotency_key.
    let mut payload2 = BTreeMap::new();
    payload2.insert(
        "idempotency_key".to_owned(),
        CborValue::Text("idem-unique-001".to_owned()),
    );
    let err = store
        .append_ledger_event(LedgerEventInput {
            event_id: "evt-idem-2".to_owned(),
            event_type: "PRINT_DISPATCHED".to_owned(),
            job_id: Some("job-2".to_owned()),
            actor_id: "apikey:test".to_owned(),
            payload: payload2,
        })
        .expect_err("duplicate idempotency_key must fail at SQLite unique index");
    assert!(
        err.to_string().contains("UNIQUE") || err.to_string().contains("idempotency_key"),
        "expected UNIQUE constraint error, got: {err}"
    );
}
