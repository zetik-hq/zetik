//! Integration tests for [`LocalWritePort`] and the total [`EdgeWritePort`] seam.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use tempfile::TempDir;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    CborValue, CreatePrinterPoolInput, DomainMutation, DomainMutationHook, EdgeError, EdgeServer,
    EdgeServerConfig, EdgeStore, EdgeStoreConfig, EdgeWritePort, IdempotencyReservation,
    LedgerEventInput, LedgerWriteReceipt, LocalWritePort, ManualClock, ReservePrintJobInput,
    SsccAllocateRequest, UpsertOtIdempotencyStateInput,
};

const T0_MS: i64 = 1_760_000_000_000;

fn assert_send_sync<T: Send + Sync>() {}

#[derive(Debug, Default)]
struct ThreadRecordingHook {
    threads: Mutex<Vec<ThreadId>>,
}

impl ThreadRecordingHook {
    fn recorded_threads(&self) -> Vec<ThreadId> {
        self.threads
            .lock()
            .expect("thread hook lock")
            .iter()
            .copied()
            .collect()
    }
}

impl DomainMutationHook for ThreadRecordingHook {
    fn before_mutation(&self, _mutation: &DomainMutation) -> Result<(), EdgeError> {
        self.threads
            .lock()
            .expect("thread hook lock")
            .push(std::thread::current().id());
        Ok(())
    }
}

fn open_test_store(hook: Option<Arc<dyn DomainMutationHook>>) -> (TempDir, EdgeStore) {
    let dir = TempDir::new().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[42_u8; 64]).expect("key");
    let mut cfg = EdgeStoreConfig::new(dir.path().join("edge.db"));
    if let Some(hook) = hook {
        cfg.mutation_hook = hook;
    }
    let store = EdgeStore::open(&cfg, key, clock).expect("open store");
    let _ = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-1".to_owned()),
            site_id: "site-lyon".to_owned(),
            name: "Line 1".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 4,
        })
        .expect("create pool");
    (dir, store)
}

#[test]
fn edge_write_port_public_types_are_send_and_sync() {
    assert_send_sync::<LocalWritePort>();
    assert_send_sync::<LedgerWriteReceipt>();
}

#[tokio::test]
async fn local_write_port_is_not_replicated_and_binds_through_edge_server() {
    let (_dir, store) = open_test_store(None);

    let bound = LocalWritePort::new(store.clone());
    assert!(!bound.is_replicated());

    let unbound = LocalWritePort::unbound();
    assert!(!unbound.is_replicated());
    let err = unbound
        .reserve_print_job(ReservePrintJobInput {
            idempotency_key: "idem-unbound".to_owned(),
            payload_hash: [1_u8; 32],
            template_commit_id: None,
            pool_id: "pool-1".to_owned(),
            quantity: 1,
            source: "REST".to_owned(),
        })
        .await
        .expect_err("unbound local write port must fail closed");
    assert!(
        matches!(err, EdgeError::ServiceUnavailable(_)),
        "expected ServiceUnavailable, got {err:?}"
    );

    let clock = Arc::new(ManualClock::new(T0_MS));
    let config = EdgeServerConfig::default();
    assert!(!config.write_port.is_replicated());
    let server = EdgeServer::new(store, clock, config).expect("create server");
    assert!(!server.write_port().is_replicated());

    let reservation = server
        .write_port()
        .reserve_print_job(ReservePrintJobInput {
            idempotency_key: "idem-server-bound".to_owned(),
            payload_hash: [2_u8; 32],
            template_commit_id: None,
            pool_id: "pool-1".to_owned(),
            quantity: 1,
            source: "REST".to_owned(),
        })
        .await
        .expect("EdgeServer::new binds default LocalWritePort");
    assert!(matches!(reservation, IdempotencyReservation::Created(_)));
}

#[tokio::test]
async fn local_write_port_complete_and_fail_key_by_idempotency_key() {
    let (_dir, store) = open_test_store(None);
    let port: Arc<dyn EdgeWritePort> = Arc::new(LocalWritePort::new(store.clone()));

    let created_ok = match port
        .reserve_print_job(ReservePrintJobInput {
            idempotency_key: "idem-complete-1".to_owned(),
            payload_hash: [10_u8; 32],
            template_commit_id: None,
            pool_id: "pool-1".to_owned(),
            quantity: 7,
            source: "REST".to_owned(),
        })
        .await
        .expect("reserve ok job")
    {
        IdempotencyReservation::Created(job) => job,
        other => panic!("expected Created, got {other:?}"),
    };

    // Passing the local job_id instead of the idempotency_key must fail with NotFound.
    let by_job_id_err = port
        .complete_print_job(&created_ok.id, None, 7)
        .await
        .expect_err("job_id must not match idempotency_key");
    assert!(
        matches!(by_job_id_err, EdgeError::NotFound(_)),
        "expected NotFound for job_id, got {by_job_id_err:?}"
    );

    port.complete_print_job("idem-complete-1", None, 7)
        .await
        .expect("complete by idempotency_key");

    let persisted_ok = store
        .get_print_job(&created_ok.id)
        .expect("get completed job")
        .expect("completed job row");
    assert_eq!(persisted_ok.status, "COMPLETED");
    assert_eq!(persisted_ok.printed_count, 7);

    // Replay & conflict checks through LocalWritePort.
    let replay = port
        .reserve_print_job(ReservePrintJobInput {
            idempotency_key: "idem-complete-1".to_owned(),
            payload_hash: [10_u8; 32],
            template_commit_id: None,
            pool_id: "pool-1".to_owned(),
            quantity: 7,
            source: "REST".to_owned(),
        })
        .await
        .expect("replay reservation");
    assert!(matches!(replay, IdempotencyReservation::Replay(_)));

    let conflict = port
        .reserve_print_job(ReservePrintJobInput {
            idempotency_key: "idem-complete-1".to_owned(),
            payload_hash: [11_u8; 32],
            template_commit_id: None,
            pool_id: "pool-1".to_owned(),
            quantity: 7,
            source: "REST".to_owned(),
        })
        .await
        .expect("conflict reservation");
    assert!(matches!(conflict, IdempotencyReservation::Conflict { .. }));

    // Failure path keyed by idempotency_key.
    let created_fail = match port
        .reserve_print_job(ReservePrintJobInput {
            idempotency_key: "idem-fail-1".to_owned(),
            payload_hash: [20_u8; 32],
            template_commit_id: None,
            pool_id: "pool-1".to_owned(),
            quantity: 2,
            source: "REST".to_owned(),
        })
        .await
        .expect("reserve fail job")
    {
        IdempotencyReservation::Created(job) => job,
        other => panic!("expected Created, got {other:?}"),
    };

    let unknown_fail_err = port
        .fail_print_job("idem-does-not-exist", "boom")
        .await
        .expect_err("unknown idempotency_key must return NotFound");
    assert!(
        matches!(unknown_fail_err, EdgeError::NotFound(_)),
        "expected NotFound for unknown key, got {unknown_fail_err:?}"
    );

    port.fail_print_job("idem-fail-1", "printer ribbon exhausted")
        .await
        .expect("fail by idempotency_key");

    let persisted_fail = store
        .get_print_job(&created_fail.id)
        .expect("get failed job")
        .expect("failed job row");
    assert_eq!(persisted_fail.status, "FAILED");
    assert_eq!(
        persisted_fail.error_message.as_deref(),
        Some("printer ribbon exhausted")
    );
}

#[tokio::test]
async fn local_write_port_ledger_sscc_and_ot_idempotency() {
    let (_dir, store) = open_test_store(None);
    let port: Arc<dyn EdgeWritePort> = Arc::new(LocalWritePort::new(store.clone()));

    let mut payload = BTreeMap::new();
    payload.insert("note".to_owned(), CborValue::Text("local-write".to_owned()));
    let receipt = port
        .append_ledger_event(
            LedgerEventInput {
                event_id: "evt-local-1".to_owned(),
                event_type: "TEST_LOCAL_WRITE".to_owned(),
                job_id: None,
                actor_id: "test:local".to_owned(),
                payload,
            },
            None,
        )
        .await
        .expect("append ledger event");
    assert_eq!(receipt.seq_no, 1);
    assert_eq!(receipt.entry_hash_hex.len(), 128);
    assert!(
        receipt
            .entry_hash_hex
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "entry_hash_hex must be lowercase hex"
    );

    let sscc = port
        .allocate_serials(
            &SsccAllocateRequest {
                pool_id: None,
                extension_digit: Some(0),
                company_prefix: Some("3760123".to_owned()),
                quantity: Some(2),
                sscc: None,
            },
            "edge-node-local",
        )
        .await
        .expect("allocate sscc");
    assert_eq!(sscc.ssccs.len(), 2);

    let ot = port
        .upsert_ot_idempotency_state(UpsertOtIdempotencyStateInput {
            line_id: "line-a".to_owned(),
            session_epoch: 1_760_000_000_000,
            last_trigger_seq: Some(42),
            pending_trigger_seq: None,
            last_outcome_json: Some("{\"status\":\"OK\"}".to_owned()),
        })
        .await
        .expect("upsert ot idempotency state");
    assert_eq!(ot.line_id, "line-a");
    assert_eq!(ot.last_trigger_seq, Some(42));
}

#[tokio::test(flavor = "current_thread")]
async fn local_write_port_executes_sqlite_writes_off_async_worker_thread() {
    let hook = Arc::new(ThreadRecordingHook::default());
    let (_dir, store) = open_test_store(Some(Arc::clone(&hook) as Arc<dyn DomainMutationHook>));
    let port = LocalWritePort::new(store);

    let async_worker_thread = std::thread::current().id();

    let _ = port
        .reserve_print_job(ReservePrintJobInput {
            idempotency_key: "idem-off-thread-1".to_owned(),
            payload_hash: [33_u8; 32],
            template_commit_id: None,
            pool_id: "pool-1".to_owned(),
            quantity: 1,
            source: "REST".to_owned(),
        })
        .await
        .expect("reserve");
    port.complete_print_job("idem-off-thread-1", None, 1)
        .await
        .expect("complete");

    let _ = port
        .reserve_print_job(ReservePrintJobInput {
            idempotency_key: "idem-off-thread-2".to_owned(),
            payload_hash: [34_u8; 32],
            template_commit_id: None,
            pool_id: "pool-1".to_owned(),
            quantity: 1,
            source: "REST".to_owned(),
        })
        .await
        .expect("reserve 2");
    port.fail_print_job("idem-off-thread-2", "simulated fault")
        .await
        .expect("fail");

    let recorded = hook.recorded_threads();
    assert!(
        recorded.len() >= 4,
        "expected at least 4 mutation hook calls, got {}",
        recorded.len()
    );
    for tid in recorded {
        assert_ne!(
            tid, async_worker_thread,
            "LocalWritePort must execute SQLite writes off the Tokio async worker thread"
        );
    }
}
