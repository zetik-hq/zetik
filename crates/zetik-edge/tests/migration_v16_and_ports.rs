//! Integration tests for migration v16 (SHA-512 64B, `lifecycle_state`) and Open Core extension ports.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "integration tests panic via expect on setup and end-to-end assertions"
)]

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, params};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId, compute_content_hash};
use zetik_edge::{
    ApiKeyScope, CreatePrinterPoolInput, CreateTemplateCommitInput, CreateTemplateInput,
    DomainMutation, DomainMutationHook, EdgeError, EdgeServer, EdgeServerConfig, EdgeStore,
    EdgeStoreConfig, FragmentRecord, LeadershipGate, LeadershipState, LedgerEventInput,
    LifecycleState, LocalSerialPoolPolicy, MIGRATIONS, ManualClock, NoopDomainMutationHook,
    NoopSyncInstallPort, ReservePrintJobInput, SerialLeaseRecord, SerialPoolMode, SerialPoolPolicy,
    SsccAllocateRequest, StandaloneLeadershipGate, SyncInstallPort, SyncedFragmentInstall,
    SyncedRangeLeaseInstall, SyncedTemplateInstall, check_pg17_ddl_parity,
};

const T0_MS: i64 = 1_760_000_000_000;

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn new_public_types_are_send_and_sync() {
    assert_send_sync::<LifecycleState>();
    assert_send_sync::<FragmentRecord>();
    assert_send_sync::<SerialLeaseRecord>();
    assert_send_sync::<LeadershipState>();
    assert_send_sync::<StandaloneLeadershipGate>();
    assert_send_sync::<DomainMutation>();
    assert_send_sync::<NoopDomainMutationHook>();
    assert_send_sync::<SerialPoolMode>();
    assert_send_sync::<LocalSerialPoolPolicy>();
    assert_send_sync::<SyncedTemplateInstall>();
    assert_send_sync::<SyncedFragmentInstall>();
    assert_send_sync::<SyncedRangeLeaseInstall>();
    assert_send_sync::<NoopSyncInstallPort>();
    assert_send_sync::<zetik_edge::LedgerWriteReceipt>();
    assert_send_sync::<zetik_edge::LocalWritePort>();
}

fn test_signing_key(seed_byte: u8) -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[seed_byte; 64])
        .expect("test signing key")
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&str>,
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge HTTP");
    let body_bytes = body.unwrap_or("").as_bytes();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    if let Some(tok) = bearer {
        let _ = write!(req, "Authorization: Bearer {tok}\r\n");
    }
    req.push_str("\r\n");
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write headers");
    if !body_bytes.is_empty() {
        stream.write_all(body_bytes).await.expect("write body");
    }
    let mut raw = Vec::new();
    let _ = stream.read_to_end(&mut raw).await.expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, resp_body) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    (status, resp_body.to_owned())
}

#[derive(Debug)]
struct FakeLeadershipGate {
    state: Mutex<LeadershipState>,
}

impl FakeLeadershipGate {
    fn new(initial: LeadershipState) -> Self {
        Self {
            state: Mutex::new(initial),
        }
    }

    fn set(&self, next: LeadershipState) {
        *self.state.lock().expect("lock leadership state") = next;
    }
}

impl LeadershipGate for FakeLeadershipGate {
    fn state(&self) -> LeadershipState {
        self.state.lock().expect("lock leadership state").clone()
    }
}

#[derive(Debug, Default)]
struct FakeMutationHook {
    before: Mutex<Vec<DomainMutation>>,
    after: Mutex<Vec<DomainMutation>>,
    reject_reason: Mutex<Option<String>>,
}

impl FakeMutationHook {
    fn set_reject(&self, reason: Option<&str>) {
        *self.reject_reason.lock().expect("lock reject") = reason.map(ToOwned::to_owned);
    }

    fn recorded_after(&self) -> Vec<DomainMutation> {
        self.after.lock().expect("lock after").clone()
    }
}

impl DomainMutationHook for FakeMutationHook {
    fn before_mutation(&self, mutation: &DomainMutation) -> Result<(), EdgeError> {
        self.before
            .lock()
            .expect("lock before")
            .push(mutation.clone());
        if let Some(reason) = self.reject_reason.lock().expect("lock reject").clone() {
            return Err(EdgeError::ServiceUnavailable(reason));
        }
        Ok(())
    }

    fn after_mutation(&self, mutation: &DomainMutation) {
        self.after
            .lock()
            .expect("lock after")
            .push(mutation.clone());
    }
}

#[derive(Debug)]
struct FakeHubSerialPolicy {
    hub_pool: String,
}

impl SerialPoolPolicy for FakeHubSerialPolicy {
    fn mode_for_pool(&self, pool_id: &str) -> SerialPoolMode {
        if pool_id == self.hub_pool {
            SerialPoolMode::HubManaged
        } else {
            SerialPoolMode::LocalAutonomous
        }
    }
}

#[test]
fn migration_v16_upgrades_v15_database_in_place_preserving_foreign_keys() {
    check_pg17_ddl_parity().expect("PG17 DDL parity must hold");

    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("legacy_v15.db");

    let tpl_payload_a = b"{\"schema_version\":\"1.0\",\"id\":\"tpl-a\",\"width_um\":100000}";
    let tpl_payload_b = b"{\"schema_version\":\"1.0\",\"id\":\"tpl-b\",\"width_um\":150000}";
    let frag_payload = b"{\"schema_version\":\"1.0\",\"id\":\"frag-a\",\"kind\":\"header\"}";

    let expected_tpl_hash_a = compute_content_hash(tpl_payload_a);
    let expected_tpl_hash_b = compute_content_hash(tpl_payload_b);
    let expected_frag_hash = compute_content_hash(frag_payload);

    {
        let conn = Connection::open(&db_path).expect("open raw sqlite");
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
            .expect("pragmas");
        conn.execute_batch(
            "CREATE TABLE schema_migrations (
                version INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                applied_at_ms INTEGER NOT NULL
            );",
        )
        .expect("schema_migrations");

        for migration in MIGRATIONS.iter().filter(|m| m.version <= 15) {
            conn.execute_batch(migration.sql)
                .unwrap_or_else(|err| panic!("v{} sql failed: {err}", migration.version));
            conn.execute(
                "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
                params![migration.version, migration.name, T0_MS],
            )
            .expect("record migration");
        }

        conn.execute(
            "INSERT INTO templates (id, tenant_id, slug, name, description, active_commit_id, status, created_at, updated_at)
             VALUES
                ('tpl-draft', 't1', 'draft-slug', 'Draft Tpl', '', NULL, 'DRAFT', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                ('tpl-active', 't1', 'active-slug', 'Active Tpl', '', 'cmt-a', 'ACTIVE', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                ('tpl-archived', 't1', 'arch-slug', 'Archived Tpl', '', 'cmt-b', 'ARCHIVED', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .expect("insert v15 templates");

        conn.execute(
            "INSERT INTO template_commits (id, template_id, parent_commit_id, content_hash, ir_payload, author_id, commit_message, created_at)
             VALUES (?1, 'tpl-active', NULL, ?2, ?3, 'alice', 'v1', '2026-01-01T00:00:00Z')",
            params![
                "cmt-a",
                &expected_tpl_hash_a.as_bytes()[..32],
                tpl_payload_a.as_slice()
            ],
        )
        .expect("insert cmt-a");
        conn.execute(
            "INSERT INTO template_commits (id, template_id, parent_commit_id, content_hash, ir_payload, author_id, commit_message, created_at)
             VALUES (?1, 'tpl-archived', 'cmt-a', ?2, ?3, 'alice', 'v2', '2026-01-01T00:00:00Z')",
            params![
                "cmt-b",
                &expected_tpl_hash_b.as_bytes()[..32],
                tpl_payload_b.as_slice()
            ],
        )
        .expect("insert cmt-b");

        conn.execute(
            "INSERT INTO fragments (id, tenant_id, slug, name, active_commit_id, status, created_at, updated_at)
             VALUES
                ('frag-draft', 't1', 'f-draft', 'Draft Frag', NULL, 'DRAFT', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                ('frag-active', 't1', 'f-active', 'Active Frag', 'fcmt-a', 'ACTIVE', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z'),
                ('frag-archived', 't1', 'f-arch', 'Archived Frag', NULL, 'ARCHIVED', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .expect("insert v15 fragments");
        conn.execute(
            "INSERT INTO fragment_commits (id, fragment_id, parent_commit_id, content_hash, ir_payload, author_id, commit_message, created_at)
             VALUES ('fcmt-a', 'frag-active', NULL, ?1, ?2, 'alice', 'frag v1', '2026-01-01T00:00:00Z')",
            params![
                &expected_frag_hash.as_bytes()[..32],
                frag_payload.as_slice()
            ],
        )
        .expect("insert fcmt-a");

        conn.execute(
            "INSERT INTO fragment_dependencies (template_commit_id, fragment_commit_id, alias)
             VALUES ('cmt-a', 'fcmt-a', 'hdr')",
            [],
        )
        .expect("insert fragment_dependency");
        conn.execute(
            "INSERT INTO printer_pools (id, site_id, name, failover_policy, max_in_flight, created_at, updated_at)
             VALUES ('pool-1', 'site-1', 'Line 1', 'ACTIVE_STANDBY', 1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .expect("insert printer_pool");
        conn.execute(
            "INSERT INTO print_jobs (id, idempotency_key, payload_hash, template_commit_id, pool_id, quantity, printed_count, status, source, created_at, updated_at)
             VALUES ('job-1', 'idem-1', ?1, 'cmt-a', 'pool-1', 1, 1, 'COMPLETED', 'REST', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            params![[0xAA_u8; 32].as_slice()],
        )
        .expect("insert print_job");
    }

    let clock = Arc::new(ManualClock::new(T0_MS + 1_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x22),
        clock,
    )
    .expect("open EdgeStore and upgrade v15 -> v16");

    let latest = MIGRATIONS.last().expect("at least one migration").version;
    assert_eq!(store.schema_version().expect("schema_version"), latest);

    let conn = Connection::open(&db_path).expect("reopen raw sqlite");
    let fk_violations: usize = conn
        .prepare("PRAGMA foreign_key_check")
        .expect("prepare fk check")
        .query_map([], |_| Ok(()))
        .expect("query fk check")
        .count();
    assert_eq!(
        fk_violations, 0,
        "migration v16 left foreign key violations"
    );

    assert_eq!(
        store
            .get_template("tpl-draft")
            .expect("get tpl-draft")
            .expect("exists")
            .lifecycle_state,
        LifecycleState::Draft
    );
    assert_eq!(
        store
            .get_template("tpl-active")
            .expect("get tpl-active")
            .expect("exists")
            .lifecycle_state,
        LifecycleState::ApprovedProd
    );
    assert_eq!(
        store
            .get_template("tpl-archived")
            .expect("get tpl-archived")
            .expect("exists")
            .lifecycle_state,
        LifecycleState::Retired
    );

    assert_eq!(
        store
            .get_fragment("frag-active")
            .expect("get frag-active")
            .expect("exists")
            .lifecycle_state,
        LifecycleState::ApprovedProd
    );
    assert_eq!(
        store
            .get_fragment("frag-archived")
            .expect("get frag-archived")
            .expect("exists")
            .lifecycle_state,
        LifecycleState::Retired
    );

    let cmt_a_hash: Vec<u8> = conn
        .query_row(
            "SELECT content_hash FROM template_commits WHERE id = 'cmt-a'",
            [],
            |r| r.get(0),
        )
        .expect("cmt-a hash");
    assert_eq!(cmt_a_hash.len(), 64);
    assert_eq!(cmt_a_hash.as_slice(), expected_tpl_hash_a.as_bytes());

    let fcmt_a_hash: Vec<u8> = conn
        .query_row(
            "SELECT content_hash FROM fragment_commits WHERE id = 'fcmt-a'",
            [],
            |r| r.get(0),
        )
        .expect("fcmt-a hash");
    assert_eq!(fcmt_a_hash.len(), 64);
    assert_eq!(fcmt_a_hash.as_slice(), expected_frag_hash.as_bytes());

    let new_tpl = store
        .create_template(CreateTemplateInput {
            id: Some("tpl-new".to_owned()),
            tenant_id: "t1".to_owned(),
            slug: "new-slug".to_owned(),
            name: "New Template".to_owned(),
            description: String::new(),
        })
        .expect("create_template");
    let new_payload = b"{\"schema_version\":\"1.0\",\"id\":\"tpl-new\"}";
    let new_cmt = store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("cmt-new".to_owned()),
            template_id: new_tpl.id,
            parent_commit_id: None,
            ir_payload: new_payload.to_vec(),
            author_id: "bob".to_owned(),
            commit_message: "initial".to_owned(),
            activate: true,
        })
        .expect("create_template_commit");
    assert_eq!(new_cmt.content_hash_hex.len(), 128);
    assert_eq!(
        new_cmt.content_hash_hex,
        encode_hex_lower(compute_content_hash(new_payload).as_bytes())
    );
}

#[tokio::test]
async fn leadership_gate_blocks_mutating_http_and_service_calls_on_follower() {
    let dir = TempDir::new().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        test_signing_key(0x33),
        clock.clone(),
    )
    .expect("open store");
    let admin_key = store
        .create_api_key("admin-test", ApiKeyScope::Admin, None, "bootstrap")
        .expect("create admin key");

    let gate = Arc::new(FakeLeadershipGate::new(LeadershipState::Follower {
        leader_hint: Some("http://10.20.30.40:8080".to_owned()),
    }));
    let server = EdgeServer::new(
        store,
        clock,
        EdgeServerConfig {
            leadership_gate: gate.clone(),
            ..EdgeServerConfig::default()
        },
    )
    .expect("create server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn server");

    // Read-only endpoints remain accessible on a follower.
    let (health_status, _) = http_request(handle.local_addr(), "GET", "/healthz", None, None).await;
    assert_eq!(health_status, 200);
    let (list_status, _) = http_request(
        handle.local_addr(),
        "GET",
        "/api/v1/templates",
        Some(&admin_key.api_key),
        None,
    )
    .await;
    assert_eq!(list_status, 200);

    // Mutating HTTP endpoints are rejected with 503 Service Unavailable + leader hint.
    let (sscc_status, sscc_body) = http_request(
        handle.local_addr(),
        "POST",
        "/api/v1/sscc/allocate",
        Some(&admin_key.api_key),
        Some("{}"),
    )
    .await;
    assert_eq!(sscc_status, 503, "body: {sscc_body}");
    assert!(
        sscc_body.contains("10.20.30.40:8080"),
        "expected leader hint in 503 body: {sscc_body}"
    );

    // Mutating service seam is also gated by leadership.
    let payload = b"{\"schema_version\":\"1.0\"}";
    let err = server
        .install_synced_template(SyncedTemplateInstall {
            template_id: "tpl-sync-1".to_owned(),
            tenant_id: "t1".to_owned(),
            slug: "sync-1".to_owned(),
            name: "Synced".to_owned(),
            description: String::new(),
            lifecycle_state: LifecycleState::ApprovedProd,
            commit_id: "cmt-sync-1".to_owned(),
            parent_commit_id: None,
            content_hash: compute_content_hash(payload).as_bytes().to_vec(),
            ir_payload: payload.to_vec(),
            author_id: "hub".to_owned(),
            commit_message: "sync".to_owned(),
            activate: true,
        })
        .expect_err("follower must refuse synced template install");
    assert!(matches!(err, EdgeError::ServiceUnavailable(_)));

    // Promoting to Leader immediately unblocks writes.
    gate.set(LeadershipState::Leader);
    assert_eq!(server.leadership_state(), LeadershipState::Leader);

    let (sscc_ok, sscc_ok_body) = http_request(
        handle.local_addr(),
        "POST",
        "/api/v1/sscc/allocate",
        Some(&admin_key.api_key),
        Some("{}"),
    )
    .await;
    assert_eq!(sscc_ok, 200, "body: {sscc_ok_body}");

    handle.shutdown().await;
}

#[tokio::test]
async fn hub_managed_serial_pool_refuses_local_self_allocation_and_rolls_over_standby_leases() {
    let dir = TempDir::new().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let mut store_cfg = EdgeStoreConfig::new(dir.path().join("edge.db"));
    store_cfg.serial_pool_policy = Arc::new(FakeHubSerialPolicy {
        hub_pool: "hub-sscc-1".to_owned(),
    });
    let store = EdgeStore::open(&store_cfg, test_signing_key(0x44), clock.clone()).expect("store");
    let admin_key = store
        .create_api_key("admin-hub", ApiKeyScope::Admin, None, "bootstrap")
        .expect("admin key");

    let server = EdgeServer::new(
        store.clone(),
        clock,
        EdgeServerConfig {
            node_id: Some("edge-site-lyon-1".to_owned()),
            ..EdgeServerConfig::default()
        },
    )
    .expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");

    // 1. Unprovisioned Hub-managed pool must refuse local self-allocation with 409 Conflict.
    let (status, body) = http_request(
        handle.local_addr(),
        "POST",
        "/api/v1/sscc/allocate",
        Some(&admin_key.api_key),
        Some(r#"{"pool_id":"hub-sscc-1","quantity":1}"#),
    )
    .await;
    assert_eq!(status, 409, "expected 409 Conflict, got {status}: {body}");

    // 2. Install primary [100..=101] and standby [200..=200] Range Leases.
    let lease_1 = server
        .install_synced_range_lease(SyncedRangeLeaseInstall {
            lease_id: "lease-hub-1".to_owned(),
            pool_id: "hub-sscc-1".to_owned(),
            tenant_id: "tenant-1".to_owned(),
            pool_name: "Hub SSCC Pool".to_owned(),
            scheme: "SSCC18".to_owned(),
            prefix: "3700123".to_owned(),
            max_value: 999_999_999,
            edge_node_id: "edge-site-lyon-1".to_owned(),
            range_start: 100,
            range_end: 101,
            expires_at: "2027-01-01T00:00:00Z".to_owned(),
        })
        .expect("install lease-hub-1");
    assert_eq!(lease_1.cursor, 100);

    // Idempotent replay of the same lease_id succeeds without error.
    let replay = server
        .install_synced_range_lease(SyncedRangeLeaseInstall {
            lease_id: "lease-hub-1".to_owned(),
            pool_id: "hub-sscc-1".to_owned(),
            tenant_id: "tenant-1".to_owned(),
            pool_name: "Hub SSCC Pool".to_owned(),
            scheme: "SSCC18".to_owned(),
            prefix: "3700123".to_owned(),
            max_value: 999_999_999,
            edge_node_id: "edge-site-lyon-1".to_owned(),
            range_start: 100,
            range_end: 101,
            expires_at: "2027-01-01T00:00:00Z".to_owned(),
        })
        .expect("idempotent replay");
    assert_eq!(replay.id, "lease-hub-1");

    // Overlapping range must be rejected with Conflict.
    let overlap_err = server
        .install_synced_range_lease(SyncedRangeLeaseInstall {
            lease_id: "lease-hub-overlap".to_owned(),
            pool_id: "hub-sscc-1".to_owned(),
            tenant_id: "tenant-1".to_owned(),
            pool_name: "Hub SSCC Pool".to_owned(),
            scheme: "SSCC18".to_owned(),
            prefix: "3700123".to_owned(),
            max_value: 999_999_999,
            edge_node_id: "edge-site-lyon-1".to_owned(),
            range_start: 101,
            range_end: 105,
            expires_at: "2027-01-01T00:00:00Z".to_owned(),
        })
        .expect_err("overlapping range must conflict");
    assert!(matches!(overlap_err, EdgeError::Conflict(_)));

    // Install standby slice [200..=200].
    let _ = server
        .install_synced_range_lease(SyncedRangeLeaseInstall {
            lease_id: "lease-hub-2".to_owned(),
            pool_id: "hub-sscc-1".to_owned(),
            tenant_id: "tenant-1".to_owned(),
            pool_name: "Hub SSCC Pool".to_owned(),
            scheme: "SSCC18".to_owned(),
            prefix: "3700123".to_owned(),
            max_value: 999_999_999,
            edge_node_id: "edge-site-lyon-1".to_owned(),
            range_start: 200,
            range_end: 200,
            expires_at: "2027-01-01T00:00:00Z".to_owned(),
        })
        .expect("install standby lease-hub-2");

    // 3. Consume 2 serials from primary slice, then 1 from standby slice.
    let (s1, b1) = http_request(
        handle.local_addr(),
        "POST",
        "/api/v1/sscc/allocate",
        Some(&admin_key.api_key),
        Some(r#"{"pool_id":"hub-sscc-1","quantity":2}"#),
    )
    .await;
    assert_eq!(s1, 200, "body: {b1}");
    assert!(b1.contains("lease-hub-1"), "body: {b1}");

    let (s2, b2) = http_request(
        handle.local_addr(),
        "POST",
        "/api/v1/sscc/allocate",
        Some(&admin_key.api_key),
        Some(r#"{"pool_id":"hub-sscc-1","quantity":1}"#),
    )
    .await;
    assert_eq!(s2, 200, "body: {b2}");
    assert!(b2.contains("lease-hub-2"), "body: {b2}");

    // 4. Exhausted Hub-managed pool MUST fail with 409 Conflict and never invent a new slice.
    let (s3, b3) = http_request(
        handle.local_addr(),
        "POST",
        "/api/v1/sscc/allocate",
        Some(&admin_key.api_key),
        Some(r#"{"pool_id":"hub-sscc-1","quantity":1}"#),
    )
    .await;
    assert_eq!(s3, 409, "exhausted hub pool must return 409: {b3}");
    assert_eq!(
        store
            .list_serial_leases("hub-sscc-1")
            .expect("list leases")
            .len(),
        2,
        "must not invent a third local lease"
    );

    // 5. Standalone local pool explicitly migrated to Hub-managed mode refuses new self-allocation.
    let _ = store
        .allocate_sscc(
            &SsccAllocateRequest {
                pool_id: Some("local-migrated".to_owned()),
                quantity: Some(1_000),
                ..SsccAllocateRequest::default()
            },
            "edge-site-lyon-1",
        )
        .expect("initial local allocation");
    store
        .set_serial_pool_hub_managed("local-migrated", true)
        .expect("migrate pool to hub_managed");
    let err = store
        .allocate_sscc(
            &SsccAllocateRequest {
                pool_id: Some("local-migrated".to_owned()),
                quantity: Some(1),
                ..SsccAllocateRequest::default()
            },
            "edge-site-lyon-1",
        )
        .expect_err("exhausted migrated pool must refuse local self-allocation");
    assert!(matches!(err, EdgeError::Conflict(_)));

    handle.shutdown().await;
}

#[test]
fn domain_mutation_hook_intercepts_all_critical_mutations_and_rolls_back_on_error() {
    let dir = TempDir::new().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let hook = Arc::new(FakeMutationHook::default());
    let mut cfg = EdgeStoreConfig::new(dir.path().join("edge.db"));
    cfg.mutation_hook = hook.clone();
    let store = EdgeStore::open(&cfg, test_signing_key(0x55), clock).expect("store");

    // 1. Config update + print job transition + ledger append.
    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-raft".to_owned()),
            site_id: "site-1".to_owned(),
            name: "Raft Pool".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");
    let _ = store
        .reserve_print_job(ReservePrintJobInput {
            idempotency_key: "idem-raft-1".to_owned(),
            payload_hash: [0x11_u8; 32],
            template_commit_id: None,
            pool_id: pool.id,
            quantity: 1,
            source: "REST".to_owned(),
        })
        .expect("reserve job");
    let _ = store
        .append_ledger_event(LedgerEventInput {
            event_id: "evt-raft-1".to_owned(),
            event_type: "PRINT_COMPLETED".to_owned(),
            job_id: Some("job-raft".to_owned()),
            actor_id: "edge".to_owned(),
            payload: std::collections::BTreeMap::new(),
        })
        .expect("append ledger");

    // 2. Synced template & fragment installs with hash verification.
    let tpl_ir = b"{\"schema_version\":\"1.0\",\"tpl\":\"sync\"}";
    let frag_ir = b"{\"schema_version\":\"1.0\",\"frag\":\"sync\"}";
    let tpl_hash = compute_content_hash(tpl_ir).as_bytes().to_vec();
    let frag_hash = compute_content_hash(frag_ir).as_bytes().to_vec();

    let tpl = store
        .install_synced_template(SyncedTemplateInstall {
            template_id: "tpl-hub-1".to_owned(),
            tenant_id: "t1".to_owned(),
            slug: "hub-tpl".to_owned(),
            name: "Hub Template".to_owned(),
            description: "From Hub".to_owned(),
            lifecycle_state: LifecycleState::QaReview,
            commit_id: "cmt-hub-1".to_owned(),
            parent_commit_id: None,
            content_hash: tpl_hash.clone(),
            ir_payload: tpl_ir.to_vec(),
            author_id: "designer".to_owned(),
            commit_message: "qa candidate".to_owned(),
            activate: true,
        })
        .expect("install synced template");
    assert_eq!(tpl.lifecycle_state, LifecycleState::QaReview);

    let frag = store
        .install_synced_fragment(SyncedFragmentInstall {
            fragment_id: "frag-hub-1".to_owned(),
            tenant_id: "t1".to_owned(),
            slug: "hub-frag".to_owned(),
            name: "Hub Fragment".to_owned(),
            lifecycle_state: LifecycleState::ApprovedProd,
            commit_id: "fcmt-hub-1".to_owned(),
            parent_commit_id: None,
            content_hash: frag_hash,
            ir_payload: frag_ir.to_vec(),
            author_id: "designer".to_owned(),
            commit_message: "approved".to_owned(),
            activate: true,
        })
        .expect("install synced fragment");
    assert_eq!(frag.lifecycle_state, LifecycleState::ApprovedProd);
    assert_eq!(
        store
            .get_fragment_commit_ir("fcmt-hub-1")
            .expect("get_fragment_commit_ir")
            .as_deref(),
        Some(frag_ir.as_slice())
    );

    // Tampered 1-bit content_hash must be rejected.
    let mut bad_hash = tpl_hash;
    bad_hash[0] ^= 0x01;
    let hash_err = store
        .install_synced_template(SyncedTemplateInstall {
            template_id: "tpl-hub-bad".to_owned(),
            tenant_id: "t1".to_owned(),
            slug: "hub-bad".to_owned(),
            name: "Bad".to_owned(),
            description: String::new(),
            lifecycle_state: LifecycleState::Draft,
            commit_id: "cmt-bad".to_owned(),
            parent_commit_id: None,
            content_hash: bad_hash,
            ir_payload: tpl_ir.to_vec(),
            author_id: "attacker".to_owned(),
            commit_message: "tampered".to_owned(),
            activate: false,
        })
        .expect_err("1-bit tampered hash must fail");
    assert!(matches!(hash_err, EdgeError::BadRequest(_)));

    // 3. Install range lease + allocate SSCC.
    let _ = store
        .install_synced_range_lease(SyncedRangeLeaseInstall {
            lease_id: "lease-raft-1".to_owned(),
            pool_id: "pool-serial-raft".to_owned(),
            tenant_id: "t1".to_owned(),
            pool_name: "Raft Serial Pool".to_owned(),
            scheme: "SSCC18".to_owned(),
            prefix: "3700999".to_owned(),
            max_value: 999_999_999,
            edge_node_id: "node-1".to_owned(),
            range_start: 10,
            range_end: 20,
            expires_at: "2027-01-01T00:00:00Z".to_owned(),
        })
        .expect("install range lease");
    let _ = store
        .allocate_sscc(
            &SsccAllocateRequest {
                pool_id: Some("pool-serial-raft".to_owned()),
                quantity: Some(2),
                ..SsccAllocateRequest::default()
            },
            "node-1",
        )
        .expect("allocate sscc");

    let recorded = hook.recorded_after();
    assert!(
        recorded
            .iter()
            .any(|m| matches!(m, DomainMutation::ConfigUpdated { .. }))
    );
    assert!(
        recorded
            .iter()
            .any(|m| matches!(m, DomainMutation::PrintJobTransition { .. }))
    );
    assert!(
        recorded
            .iter()
            .any(|m| matches!(m, DomainMutation::LedgerEntryAppended { .. }))
    );
    assert!(
        recorded
            .iter()
            .any(|m| matches!(m, DomainMutation::TemplateSynced { .. }))
    );
    assert!(
        recorded
            .iter()
            .any(|m| matches!(m, DomainMutation::FragmentSynced { .. }))
    );
    assert!(
        recorded
            .iter()
            .any(|m| matches!(m, DomainMutation::SerialLeaseInstalled { .. }))
    );
    assert!(
        recorded
            .iter()
            .any(|m| matches!(m, DomainMutation::SerialLeaseConsumed { .. }))
    );

    // 4. Rejecting in `before_mutation` must roll back the SQLite transaction.
    hook.set_reject(Some("raft quorum lost"));
    let rollback_err = store
        .allocate_sscc(
            &SsccAllocateRequest {
                pool_id: Some("pool-serial-raft".to_owned()),
                quantity: Some(3),
                ..SsccAllocateRequest::default()
            },
            "node-1",
        )
        .expect_err("before_mutation error must abort allocation");
    assert!(matches!(rollback_err, EdgeError::ServiceUnavailable(_)));

    let leases = store
        .list_serial_leases("pool-serial-raft")
        .expect("list leases");
    assert_eq!(
        leases[0].cursor, 12,
        "cursor must remain at 12 after rolled-back allocation"
    );

    // 5. Community NoopSyncInstallPort returns synthetic records cleanly.
    let noop = NoopSyncInstallPort;
    let synth = noop
        .install_synced_range_lease(SyncedRangeLeaseInstall {
            lease_id: "noop-lease".to_owned(),
            pool_id: "noop-pool".to_owned(),
            tenant_id: "t1".to_owned(),
            pool_name: "Noop".to_owned(),
            scheme: "SSCC18".to_owned(),
            prefix: "0000000".to_owned(),
            max_value: 999,
            edge_node_id: "local".to_owned(),
            range_start: 1,
            range_end: 10,
            expires_at: "2027-01-01T00:00:00Z".to_owned(),
        })
        .expect("noop install");
    assert_eq!(synth.id, "noop-lease");
}
