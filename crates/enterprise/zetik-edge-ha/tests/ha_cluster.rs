//! Integration tests for Active/Passive Edge HA Cluster, Edge Witness, LAN proxy, and `< 500 ms` failover.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests assert setup and cluster contract invariants with expect"
)]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end multi-node Raft failover scenarios exercise full lifecycle steps"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId, compute_content_hash};
use zetik_edge::{
    CreatePrinterEndpointInput, CreatePrinterPoolInput, EdgeServer, EdgeServerConfig, EdgeStore,
    EdgeStoreConfig, LeadershipState, LifecycleState, ManualClock, ReservePrintJobInput,
    SsccAllocateRequest, SyncedFragmentInstall, SyncedRangeLeaseInstall, SyncedTemplateInstall,
};
use zetik_edge_ha::{
    FailoverRecoveryReport, HaClusterStatus, HaError, HaLeadershipGate, HaMutationGuardHook,
    HaNode, HaNodeConfig, HaNodeHandle, HaPrewiredPorts, HaReplicatedWritePort, HaSyncInstallPort,
    HaTimerConfig, LanLeaderProxy, LanLeaderProxyConfig, LanLeaderProxyHandle, LeadershipEvent,
    LeadershipSubscription, NodeRole, PeerInfo, PendingPrintJob, ReplicatedCborValue,
    ReplicatedCommand, ReplicatedLedgerEvent, ReplicatedPrintJobInput, ReplicatedResponse,
    ReplicatedSealReason, resume_pending_jobs,
};
use zetik_spool::{
    LabelUnit, PayloadFormat, PoolRole, PrinterConfig, PrinterPoolSpooler, SpoolerConfig,
    VirtualPrinter, VirtualPrinterConfig,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<HaError>();
    assert_send_sync::<NodeRole>();
    assert_send_sync::<PeerInfo>();
    assert_send_sync::<HaTimerConfig>();
    assert_send_sync::<HaNodeConfig>();
    assert_send_sync::<LeadershipEvent>();
    assert_send_sync::<LeadershipSubscription>();
    assert_send_sync::<ReplicatedCborValue>();
    assert_send_sync::<ReplicatedLedgerEvent>();
    assert_send_sync::<ReplicatedPrintJobInput>();
    assert_send_sync::<ReplicatedSealReason>();
    assert_send_sync::<ReplicatedCommand>();
    assert_send_sync::<PendingPrintJob>();
    assert_send_sync::<ReplicatedResponse>();
    assert_send_sync::<HaClusterStatus>();
    assert_send_sync::<HaLeadershipGate>();
    assert_send_sync::<HaMutationGuardHook>();
    assert_send_sync::<HaPrewiredPorts>();
    assert_send_sync::<HaReplicatedWritePort>();
    assert_send_sync::<HaSyncInstallPort>();
    assert_send_sync::<HaNode>();
    assert_send_sync::<HaNodeHandle>();
    assert_send_sync::<LanLeaderProxyConfig>();
    assert_send_sync::<LanLeaderProxy>();
    assert_send_sync::<LanLeaderProxyHandle>();
    assert_send_sync::<FailoverRecoveryReport>();
}

fn unique_db_path(test_name: &str, node_id: u64) -> PathBuf {
    let mut dir = std::env::temp_dir();
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    dir.push(format!("zetik-ha-{test_name}-{pid}-{nanos}-n{node_id}.db"));
    dir
}

fn cluster_signing_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x42_u8; 64])
        .expect("deterministic composite key generation")
}

fn encode_hex_bytes(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

async fn send_http1_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: &[u8],
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to HTTP server");
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .await
        .expect("write HTTP head");
    if !body.is_empty() {
        stream.write_all(body).await.expect("write HTTP body");
    }
    stream.flush().await.expect("flush HTTP request");

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .expect("read HTTP response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status = text
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    (status, text)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_edge_node_cluster_replicates_domain_mutations_into_sqlite_wal() {
    let clock = Arc::new(ManualClock::new(1_735_000_000_000));
    let mut nodes = Vec::new();
    let mut db_paths = Vec::new();

    for node_id in 1..=3_u64 {
        let db_path = unique_db_path("3node-repl", node_id);
        db_paths.push(db_path.clone());
        let (prewired, hook) = HaMutationGuardHook::new_prewired();
        let mut store_cfg = EdgeStoreConfig::new(&db_path);
        store_cfg.mutation_hook = hook;
        let store = EdgeStore::open(&store_cfg, cluster_signing_key(), clock.clone())
            .expect("open EdgeStore");
        let node = HaNode::start_with_ports(
            HaNodeConfig::edge("site-alpha", node_id),
            Some(store),
            prewired,
        )
        .await
        .expect("start Edge HA node");
        nodes.push(node);
    }

    let peers: Vec<PeerInfo> = nodes.iter().map(HaNodeHandle::peer_info).collect();
    nodes[0]
        .initialize_cluster(&peers)
        .await
        .expect("initialize 3-edge cluster");

    let leader_event = nodes[0]
        .wait_for_leader(Duration::from_secs(3))
        .await
        .expect("elect leader");
    let leader_id = leader_event.leader_id.expect("leader id present");
    let leader_idx = usize::try_from(leader_id - 1).expect("valid index");
    let follower_idx = (leader_idx + 1) % 3;
    let leader = &nodes[leader_idx];
    let follower = &nodes[follower_idx];
    let _ = leader
        .wait_until_leader(Duration::from_secs(3))
        .await
        .expect("leader acquires quorum lease");

    // Direct writes to a follower must be rejected by Raft and by HaMutationGuardHook.
    let follower_err = follower
        .allocate_serials(
            SsccAllocateRequest {
                sscc: None,
                pool_id: Some("pool-sscc-1".to_owned()),
                company_prefix: Some("3012345".to_owned()),
                extension_digit: Some(0),
                quantity: Some(1),
            },
            "edge-follower",
        )
        .await;
    assert!(
        matches!(follower_err, Err(HaError::NotLeader { .. })),
        "expected NotLeader on follower, got {follower_err:?}"
    );
    let direct_store_err = follower
        .store()
        .expect("follower EdgeStore")
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("direct-bypass".to_owned()),
            site_id: "site-alpha".to_owned(),
            name: "Bypass Pool".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        });
    assert!(
        direct_store_err.is_err(),
        "HaMutationGuardHook must block direct SQLite writes on a passive follower"
    );

    // 1. Install synced Range Lease and allocate serials.
    let lease = leader
        .install_synced_range_lease(SyncedRangeLeaseInstall {
            lease_id: "lease-ha-1".to_owned(),
            pool_id: "pool-sscc-1".to_owned(),
            tenant_id: "tenant-1".to_owned(),
            pool_name: "SSCC Line 1".to_owned(),
            scheme: "SSCC18".to_owned(),
            prefix: "3012345".to_owned(),
            max_value: 999_999_999,
            edge_node_id: "site-alpha".to_owned(),
            range_start: 1000,
            range_end: 1999,
            expires_at: "2030-01-01T00:00:00Z".to_owned(),
        })
        .await
        .expect("install range lease via Raft");
    assert_eq!(lease.range_start, 1000);

    let alloc = leader
        .allocate_serials(
            SsccAllocateRequest {
                sscc: None,
                pool_id: Some("pool-sscc-1".to_owned()),
                company_prefix: Some("3012345".to_owned()),
                extension_digit: Some(0),
                quantity: Some(5),
            },
            "site-alpha",
        )
        .await
        .expect("allocate 5 serials via Raft");
    assert_eq!(alloc.ssccs.len(), 5);

    // 2. Install synced template and fragment with 64-byte SHA-512 content hashes.
    let tpl_ir = b"{\"schema\":\"zetik-ir-v1\",\"name\":\"pallet\"}".to_vec();
    let tpl_hash = compute_content_hash(&tpl_ir).as_bytes().to_vec();
    let tpl = leader
        .install_synced_template(SyncedTemplateInstall {
            template_id: "tpl-1".to_owned(),
            tenant_id: "tenant-1".to_owned(),
            slug: "pallet-gs1".to_owned(),
            name: "Pallet GS1".to_owned(),
            description: "Production pallet label".to_owned(),
            lifecycle_state: LifecycleState::ApprovedProd,
            commit_id: "commit-tpl-1".to_owned(),
            parent_commit_id: None,
            content_hash: tpl_hash,
            ir_payload: tpl_ir,
            author_id: "qa-approver".to_owned(),
            commit_message: "Approved release".to_owned(),
            activate: true,
        })
        .await
        .expect("install synced template via Raft");
    assert_eq!(tpl.lifecycle_state, LifecycleState::ApprovedProd);

    let frag_ir = b"{\"fragment\":\"header-v1\"}".to_vec();
    let frag_hash = compute_content_hash(&frag_ir).as_bytes().to_vec();
    let frag = leader
        .install_synced_fragment(SyncedFragmentInstall {
            fragment_id: "frag-1".to_owned(),
            tenant_id: "tenant-1".to_owned(),
            slug: "site-header".to_owned(),
            name: "Site Header".to_owned(),
            lifecycle_state: LifecycleState::ApprovedProd,
            commit_id: "commit-frag-1".to_owned(),
            parent_commit_id: None,
            content_hash: frag_hash,
            ir_payload: frag_ir,
            author_id: "qa-approver".to_owned(),
            commit_message: "Approved fragment".to_owned(),
            activate: true,
        })
        .await
        .expect("install synced fragment via Raft");
    assert_eq!(frag.lifecycle_state, LifecycleState::ApprovedProd);

    // 3. Replicate printer pool, job lifecycle, ledger event, and composite PQC seal.
    let _ = leader
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-dock-a".to_owned()),
            site_id: "site-alpha".to_owned(),
            name: "Dock A".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .await
        .expect("create printer pool via Raft");

    let (_, reserve_resp) = leader
        .reserve_print_job(
            ReservePrintJobInput {
                idempotency_key: "idem-repl-1".to_owned(),
                payload_hash: [0x11_u8; 32],
                template_commit_id: Some("commit-tpl-1".to_owned()),
                pool_id: "pool-dock-a".to_owned(),
                quantity: 5,
                source: "REST".to_owned(),
            },
            None,
            alloc.ssccs.clone(),
        )
        .await
        .expect("reserve print job via Raft");
    assert!(matches!(
        reserve_resp,
        ReplicatedResponse::PrintJobCreated(_)
    ));

    let _ = leader
        .complete_print_job("idem-repl-1", None, 5)
        .await
        .expect("complete print job via Raft");

    let mut payload = BTreeMap::new();
    payload.insert(
        "idempotency_key".to_owned(),
        ReplicatedCborValue::Text("idem-repl-1".to_owned()),
    );
    payload.insert("printed_count".to_owned(), ReplicatedCborValue::Unsigned(5));
    let (ledger_log_idx, seq_no, entry_hash_hex) = leader
        .append_ledger_event(ReplicatedLedgerEvent {
            event_id: "evt-repl-1".to_owned(),
            event_type: "PRINT_COMPLETED".to_owned(),
            job_id: None,
            job_idempotency_key: Some("idem-repl-1".to_owned()),
            actor_id: "operator-1".to_owned(),
            payload,
        })
        .await
        .expect("append ledger event via Raft");
    assert_eq!(seq_no, 1);

    let seal_seq = leader
        .seal_ledger(ReplicatedSealReason::Manual)
        .await
        .expect("seal ledger via Raft");
    assert!(seal_seq.is_some());

    let final_idx = leader.status().last_applied_index.max(ledger_log_idx);
    for node in &nodes {
        let _ = node
            .wait_for_applied_index(final_idx, Duration::from_secs(3))
            .await
            .expect("voter catches up to final log index");
    }

    // Verify deterministic SQLite WAL parity across all 3 voters.
    let mut expected_ledger_hash = None;
    for node in &nodes {
        let store = node.store().expect("EdgeStore on Edge node");
        let leases = store
            .list_serial_leases("pool-sscc-1")
            .expect("list serial leases");
        assert_eq!(leases.len(), 1);
        assert_eq!(leases[0].cursor, 1005);

        let rec_tpl = store
            .get_template("tpl-1")
            .expect("get template")
            .expect("template replicated");
        assert_eq!(rec_tpl.active_commit_id.as_deref(), Some("commit-tpl-1"));

        let rec_frag = store
            .get_fragment("frag-1")
            .expect("get fragment")
            .expect("fragment replicated");
        assert_eq!(rec_frag.active_commit_id.as_deref(), Some("commit-frag-1"));

        let report = store.verify_ledger(None).expect("verify print_ledger");
        assert!(report.total_entries >= 2);
        assert!(report.sealed_entries >= 1);
        let tip_hex = encode_hex_bytes(report.last_entry_hash.as_bytes());
        if let Some(prev_hex) = &expected_ledger_hash {
            assert_eq!(
                prev_hex, &tip_hex,
                "all 3 voters must produce identical SHA-512 ledger chain tips"
            );
        } else {
            expected_ledger_hash = Some(tip_hex);
        }
    }
    assert_ne!(entry_hash_hex, "");

    for node in nodes {
        let _ = node.shutdown().await;
    }
    for path in db_paths {
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_edge_plus_witness_prevents_split_brain_under_network_partition() {
    let clock = Arc::new(ManualClock::new(1_735_000_100_000));
    let db1 = unique_db_path("witness-split", 1);
    let db2 = unique_db_path("witness-split", 2);

    let store1 = EdgeStore::open(
        &EdgeStoreConfig::new(&db1),
        cluster_signing_key(),
        clock.clone(),
    )
    .expect("open store 1");
    let store2 = EdgeStore::open(
        &EdgeStoreConfig::new(&db2),
        cluster_signing_key(),
        clock.clone(),
    )
    .expect("open store 2");

    let edge1 = HaNode::start(HaNodeConfig::edge("site-witness", 1), Some(store1))
        .await
        .expect("start edge 1");
    let edge2 = HaNode::start(HaNodeConfig::edge("site-witness", 2), Some(store2))
        .await
        .expect("start edge 2");
    let witness = HaNode::start(HaNodeConfig::witness("site-witness", 3), None)
        .await
        .expect("start edge witness 3");

    let peers = vec![edge1.peer_info(), edge2.peer_info(), witness.peer_info()];
    edge1
        .initialize_cluster(&peers)
        .await
        .expect("initialize 2-edge + 1-witness cluster");

    let initial = edge1
        .wait_for_leader(Duration::from_secs(3))
        .await
        .expect("initial leader elected");
    let _ = edge2
        .wait_for_leader(Duration::from_secs(3))
        .await
        .expect("edge 2 observes initial leader");
    let _ = witness
        .wait_for_leader(Duration::from_secs(3))
        .await
        .expect("witness observes initial leader");
    let initial_leader_id = edge1
        .status()
        .leader_id
        .or(initial.leader_id)
        .expect("leader id");
    assert_ne!(
        initial_leader_id, 3,
        "Edge Witness must never be elected leader"
    );

    let (old_leader, surviving_edge) = if initial_leader_id == 1 {
        (&edge1, &edge2)
    } else {
        (&edge2, &edge1)
    };
    let _ = old_leader
        .wait_until_leader(Duration::from_secs(3))
        .await
        .expect("initial leader ready to accept writes");

    let _ = old_leader
        .install_synced_range_lease(SyncedRangeLeaseInstall {
            lease_id: "lease-w-1".to_owned(),
            pool_id: "pool-w".to_owned(),
            tenant_id: "tenant-1".to_owned(),
            pool_name: "Witness Pool".to_owned(),
            scheme: "SSCC18".to_owned(),
            prefix: "3012345".to_owned(),
            max_value: 999_999,
            edge_node_id: "site-witness".to_owned(),
            range_start: 100,
            range_end: 199,
            expires_at: "2030-01-01T00:00:00Z".to_owned(),
        })
        .await
        .expect("install lease before partition");

    let pre_alloc = old_leader
        .allocate_serials(
            SsccAllocateRequest {
                sscc: None,
                pool_id: Some("pool-w".to_owned()),
                company_prefix: Some("3012345".to_owned()),
                extension_digit: Some(0),
                quantity: Some(2),
            },
            "site-witness",
        )
        .await
        .expect("allocate before partition");
    assert_eq!(pre_alloc.ssccs.len(), 2);

    // Ensure surviving edge applied the lease and pre-partition allocation.
    let pre_idx = old_leader.status().last_applied_index;
    let _ = surviving_edge
        .wait_for_applied_index(pre_idx, Duration::from_secs(3))
        .await
        .expect("surviving edge synced before partition");

    // Partition old_leader from both surviving_edge and witness (1 vs 2 split).
    let old_id = old_leader.node_id();
    let surv_id = surviving_edge.node_id();
    old_leader.isolate_peer(surv_id);
    old_leader.isolate_peer(3);
    surviving_edge.isolate_peer(old_id);
    witness.isolate_peer(old_id);

    // Majority partition (surviving_edge + witness) elects surviving_edge without Hub.
    let promoted = surviving_edge
        .wait_until_leader(Duration::from_secs(3))
        .await
        .expect("majority partition elects surviving Edge node");
    assert_eq!(promoted.leader_id, Some(surv_id));
    assert_eq!(witness.status().role, NodeRole::Witness);
    assert!(witness.store().is_none());

    // Majority partition commits next contiguous serials.
    let post_alloc = surviving_edge
        .allocate_serials(
            SsccAllocateRequest {
                sscc: None,
                pool_id: Some("pool-w".to_owned()),
                company_prefix: Some("3012345".to_owned()),
                extension_digit: Some(0),
                quantity: Some(3),
            },
            "site-witness",
        )
        .await
        .expect("majority partition commits writes");
    assert_eq!(post_alloc.ssccs.len(), 3);

    // Isolated minority old_leader MUST NOT be able to commit writes (split-brain prevented).
    let minority_write = tokio::time::timeout(
        Duration::from_millis(350),
        old_leader.allocate_serials(
            SsccAllocateRequest {
                sscc: None,
                pool_id: Some("pool-w".to_owned()),
                company_prefix: Some("3012345".to_owned()),
                extension_digit: Some(0),
                quantity: Some(1),
            },
            "site-witness",
        ),
    )
    .await;
    assert!(
        minority_write.is_err() || matches!(minority_write, Ok(Err(_))),
        "isolated minority leader must not commit writes: {minority_write:?}"
    );

    // Heal partition and verify old_leader catches up cleanly to cursor 105.
    old_leader.heal_peer(surv_id);
    old_leader.heal_peer(3);
    surviving_edge.heal_peer(old_id);
    witness.heal_peer(old_id);

    let post_idx = surviving_edge.status().last_applied_index;
    let _ = old_leader
        .wait_for_applied_index(post_idx, Duration::from_secs(3))
        .await
        .expect("healed node catches up");
    let leases_after = old_leader
        .store()
        .expect("old leader store")
        .list_serial_leases("pool-w")
        .expect("list leases");
    assert_eq!(leases_after[0].cursor, 105);

    let _ = edge1.shutdown().await;
    let _ = edge2.shutdown().await;
    let _ = witness.shutdown().await;
    for path in [db1, db2] {
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn leader_crash_failover_under_500ms_resumes_jobs_onto_virtual_printer_with_unbroken_ledger()
{
    let clock = Arc::new(ManualClock::new(1_735_000_200_000));
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("HA-ZT411")
            .with_tcp_bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)),
    )
    .await
    .expect("spawn VirtualPrinter");
    let printer_addr = printer.tcp_addr();

    let mut nodes = Vec::new();
    let mut http_handles = Vec::new();
    let mut http_addrs = Vec::new();
    let mut db_paths = Vec::new();

    for node_id in 1..=3_u64 {
        let db_path = unique_db_path("failover-500ms", node_id);
        db_paths.push(db_path.clone());
        let (prewired, hook) = HaMutationGuardHook::new_prewired();
        let mut store_cfg = EdgeStoreConfig::new(&db_path);
        store_cfg.mutation_hook = hook;
        let store = EdgeStore::open(&store_cfg, cluster_signing_key(), clock.clone())
            .expect("open EdgeStore");

        let server_cfg = EdgeServerConfig {
            leadership_gate: prewired.leadership_gate(),
            ..EdgeServerConfig::default()
        };
        let edge_server =
            EdgeServer::new(store.clone(), clock.clone(), server_cfg).expect("build EdgeServer");
        let http_handle = edge_server
            .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .await
            .expect("spawn EdgeServer HTTP listener");
        let http_addr = http_handle.local_addr();
        let http_url = format!("http://{http_addr}");

        let mut ha_cfg = HaNodeConfig::edge("site-failover", node_id);
        ha_cfg.advertised_http_url = Some(http_url);
        let node = HaNode::start_with_ports(ha_cfg, Some(store), prewired)
            .await
            .expect("start HA node");

        nodes.push(node);
        http_handles.push(Some(http_handle));
        http_addrs.push(http_addr);
    }

    let peers: Vec<PeerInfo> = nodes.iter().map(HaNodeHandle::peer_info).collect();
    nodes[0]
        .initialize_cluster(&peers)
        .await
        .expect("initialize 3-node failover cluster");

    let initial = nodes[0]
        .wait_for_leader(Duration::from_secs(3))
        .await
        .expect("elect initial leader");
    let initial_leader_id = initial.leader_id.expect("initial leader id");
    let leader_idx = usize::try_from(initial_leader_id - 1).expect("leader idx");
    let follower_idx = (leader_idx + 1) % 3;
    let other_idx = (leader_idx + 2) % 3;

    // Wait for all nodes to observe initial leadership before testing HTTP write gates.
    for node in &nodes {
        let _ = node
            .wait_for_leader(Duration::from_secs(3))
            .await
            .expect("node sees initial leader");
    }

    let subs: Vec<LeadershipSubscription> = nodes
        .iter()
        .map(HaNodeHandle::subscribe_leadership)
        .collect();
    let proxy = LanLeaderProxy::start(LanLeaderProxyConfig::default(), subs)
        .await
        .expect("start LAN leader proxy");

    // Direct write to a follower EdgeServer must be rejected with 503 Service Unavailable.
    let (follower_status, _) =
        send_http1_request(http_addrs[follower_idx], "POST", "/api/v1/print", b"{}").await;
    assert_eq!(
        follower_status, 503,
        "direct mutating HTTP request to passive follower must return 503"
    );

    // Health request through the LAN leader proxy must reach the active leader (200 OK).
    let (proxy_status, _) = send_http1_request(proxy.local_addr(), "GET", "/healthz", b"").await;
    assert_eq!(proxy_status, 200);

    // Setup Hub-managed serial lease and TCP 9100 VirtualPrinter pool via Raft.
    let leader = &nodes[leader_idx];
    let _ = leader
        .install_synced_range_lease(SyncedRangeLeaseInstall {
            lease_id: "lease-fo-1".to_owned(),
            pool_id: "pool-fo".to_owned(),
            tenant_id: "tenant-1".to_owned(),
            pool_name: "Failover SSCC".to_owned(),
            scheme: "SSCC18".to_owned(),
            prefix: "3012345".to_owned(),
            max_value: 999_999,
            edge_node_id: "site-failover".to_owned(),
            range_start: 1,
            range_end: 500,
            expires_at: "2030-01-01T00:00:00Z".to_owned(),
        })
        .await
        .expect("install failover lease");

    let _ = leader
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("line-1".to_owned()),
            site_id: "site-failover".to_owned(),
            name: "Line 1".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .await
        .expect("create pool");

    let _ = leader
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prn-ha-1".to_owned()),
            pool_id: "line-1".to_owned(),
            name: "HA-ZT411".to_owned(),
            host: printer_addr.ip().to_string(),
            port: printer_addr.port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .await
        .expect("create printer endpoint");

    let mut expected_serials = Vec::new();
    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("line-1")
            .with_tcp_timeout(Duration::from_secs(2))
            .with_probe_timeout(Duration::from_secs(2)),
        vec![PrinterConfig::tcp(
            "prn-ha-1",
            "HA-ZT411",
            PoolRole::Primary,
            printer_addr,
        )],
    )
    .expect("create spooler");

    // Print jobs 1..=3 on initial leader before crash.
    for job_num in 1..=3_u32 {
        let alloc = leader
            .allocate_serials(
                SsccAllocateRequest {
                    sscc: None,
                    pool_id: Some("pool-fo".to_owned()),
                    company_prefix: Some("3012345".to_owned()),
                    extension_digit: Some(0),
                    quantity: Some(1),
                },
                "site-failover",
            )
            .await
            .expect("allocate pre-crash serial");
        let sscc = alloc.sscc.clone();
        expected_serials.push(sscc.clone());
        let idem_key = format!("job-pre-{job_num}");
        let zpl = format!("^XA^FO30,30^A0N,30,30^FD{sscc}^FS^XZ\n");

        let _ = leader
            .reserve_print_job(
                ReservePrintJobInput {
                    idempotency_key: idem_key.clone(),
                    payload_hash: [u8::try_from(job_num).unwrap_or(1); 32],
                    template_commit_id: None,
                    pool_id: "line-1".to_owned(),
                    quantity: 1,
                    source: "REST".to_owned(),
                },
                Some(zpl.clone()),
                vec![sscc.clone()],
            )
            .await
            .expect("reserve pre-crash job");

        let burst = spooler
            .dispatch_burst(&[LabelUnit {
                sequence: u64::from(job_num),
                format: PayloadFormat::Zpl2,
                payload: zpl.into_bytes(),
                height_um: 100_000,
                gap_um: 3_000,
                rfid_read_back: false,
            }])
            .await
            .expect("print pre-crash job");
        assert_eq!(burst.total_labels, 1);

        let _ = leader
            .complete_print_job(&idem_key, Some("prn-ha-1".to_owned()), 1)
            .await
            .expect("complete pre-crash job");

        let mut payload = BTreeMap::new();
        payload.insert(
            "idempotency_key".to_owned(),
            ReplicatedCborValue::Text(idem_key.clone()),
        );
        payload.insert("sscc".to_owned(), ReplicatedCborValue::Text(sscc));
        let _ = leader
            .append_ledger_event(ReplicatedLedgerEvent {
                event_id: format!("evt-pre-{job_num}"),
                event_type: "PRINT_COMPLETED".to_owned(),
                job_id: None,
                job_idempotency_key: Some(idem_key),
                actor_id: "operator-1".to_owned(),
                payload,
            })
            .await
            .expect("append pre-crash ledger");
    }

    // Reserve in-flight DISPATCHING jobs 4 and 5 right before leader crash!
    for job_num in 4..=5_u32 {
        let alloc = leader
            .allocate_serials(
                SsccAllocateRequest {
                    sscc: None,
                    pool_id: Some("pool-fo".to_owned()),
                    company_prefix: Some("3012345".to_owned()),
                    extension_digit: Some(0),
                    quantity: Some(1),
                },
                "site-failover",
            )
            .await
            .expect("allocate in-flight serial");
        let sscc = alloc.sscc.clone();
        expected_serials.push(sscc.clone());
        let idem_key = format!("job-inflight-{job_num}");
        let zpl = format!("^XA^FO30,30^A0N,30,30^FD{sscc}^FS^XZ\n");

        let _ = leader
            .reserve_print_job(
                ReservePrintJobInput {
                    idempotency_key: idem_key,
                    payload_hash: [u8::try_from(job_num).unwrap_or(4); 32],
                    template_commit_id: None,
                    pool_id: "line-1".to_owned(),
                    quantity: 1,
                    source: "REST".to_owned(),
                },
                Some(zpl),
                vec![sscc],
            )
            .await
            .expect("reserve in-flight job");
    }

    let pre_crash_idx = leader.status().last_applied_index;
    let _ = nodes[follower_idx]
        .wait_for_applied_index(pre_crash_idx, Duration::from_secs(2))
        .await
        .expect("follower caught up before crash");
    let _ = nodes[other_idx]
        .wait_for_applied_index(pre_crash_idx, Duration::from_secs(2))
        .await
        .expect("second follower caught up before crash");

    // CRASH the active leader and measure failover latency!
    let crash_start = Instant::now();
    let _ = nodes[leader_idx].shutdown().await;
    let promoted_event = nodes[follower_idx]
        .wait_for_new_leader(initial_leader_id, Duration::from_secs(2))
        .await
        .expect("surviving quorum elects new leader");
    let failover_elapsed = crash_start.elapsed();
    if let Some(handle) = http_handles[leader_idx].take() {
        handle.shutdown().await;
    }
    assert!(
        failover_elapsed < Duration::from_millis(500),
        "leader failover took {} ms, exceeding < 500 ms SLA",
        failover_elapsed.as_millis()
    );

    let new_leader_id = promoted_event.leader_id.expect("new leader id");
    assert_ne!(new_leader_id, initial_leader_id);
    let new_leader_idx = usize::try_from(new_leader_id - 1).expect("new leader idx");
    let new_leader = &nodes[new_leader_idx];
    let _ = new_leader
        .wait_until_leader(Duration::from_secs(1))
        .await
        .expect("promoted leader ready");
    assert_eq!(new_leader.status().leadership, LeadershipState::Leader);

    // Automatically resume DISPATCHING jobs 4 and 5 onto VirtualPrinter.
    let recovery = resume_pending_jobs(new_leader, Duration::from_secs(2))
        .await
        .expect("resume pending jobs after failover");
    assert_eq!(recovery.resumed_jobs.len(), 2);
    assert_eq!(recovery.total_labels_printed, 2);
    assert_eq!(recovery.failed_jobs.len(), 0);

    // Idempotency protection: a second recovery pass must print zero duplicate labels.
    let recovery_again = resume_pending_jobs(new_leader, Duration::from_secs(2))
        .await
        .expect("idempotent second recovery pass");
    assert_eq!(recovery_again.resumed_jobs.len(), 0);
    assert_eq!(recovery_again.total_labels_printed, 0);

    // LAN leader proxy must transparently route shop-floor traffic to the promoted leader.
    let (proxy_after_status, _) =
        send_http1_request(proxy.local_addr(), "GET", "/healthz", b"").await;
    assert_eq!(proxy_after_status, 200);
    assert_eq!(
        proxy.current_leader_url().as_deref(),
        Some(format!("http://{}", http_addrs[new_leader_idx]).as_str())
    );

    // Continue printing jobs 6..=8 on the promoted leader.
    for job_num in 6..=8_u32 {
        let alloc = new_leader
            .allocate_serials(
                SsccAllocateRequest {
                    sscc: None,
                    pool_id: Some("pool-fo".to_owned()),
                    company_prefix: Some("3012345".to_owned()),
                    extension_digit: Some(0),
                    quantity: Some(1),
                },
                "site-failover",
            )
            .await
            .expect("allocate post-failover serial");
        let sscc = alloc.sscc.clone();
        expected_serials.push(sscc.clone());
        let idem_key = format!("job-post-{job_num}");
        let zpl = format!("^XA^FO30,30^A0N,30,30^FD{sscc}^FS^XZ\n");

        let _ = new_leader
            .reserve_print_job(
                ReservePrintJobInput {
                    idempotency_key: idem_key.clone(),
                    payload_hash: [u8::try_from(job_num).unwrap_or(6); 32],
                    template_commit_id: None,
                    pool_id: "line-1".to_owned(),
                    quantity: 1,
                    source: "REST".to_owned(),
                },
                Some(zpl.clone()),
                vec![sscc.clone()],
            )
            .await
            .expect("reserve post-failover job");

        let burst = spooler
            .dispatch_burst(&[LabelUnit {
                sequence: u64::from(job_num),
                format: PayloadFormat::Zpl2,
                payload: zpl.into_bytes(),
                height_um: 100_000,
                gap_um: 3_000,
                rfid_read_back: false,
            }])
            .await
            .expect("print post-failover job");
        assert_eq!(burst.total_labels, 1);

        let _ = new_leader
            .complete_print_job(&idem_key, Some("prn-ha-1".to_owned()), 1)
            .await
            .expect("complete post-failover job");

        let mut payload = BTreeMap::new();
        payload.insert(
            "idempotency_key".to_owned(),
            ReplicatedCborValue::Text(idem_key.clone()),
        );
        payload.insert("sscc".to_owned(), ReplicatedCborValue::Text(sscc));
        let _ = new_leader
            .append_ledger_event(ReplicatedLedgerEvent {
                event_id: format!("evt-post-{job_num}"),
                event_type: "PRINT_COMPLETED".to_owned(),
                job_id: None,
                job_idempotency_key: Some(idem_key),
                actor_id: "operator-1".to_owned(),
                payload,
            })
            .await
            .expect("append post-failover ledger");
    }

    let _ = new_leader
        .seal_ledger(ReplicatedSealReason::Manual)
        .await
        .expect("seal ledger after failover");

    // Verify contiguous duplicate-free serials on VirtualPrinter (8 labels, 8 unique SSCCs).
    assert_eq!(expected_serials.len(), 8);
    let unique_serials: BTreeSet<&String> = expected_serials.iter().collect();
    assert_eq!(
        unique_serials.len(),
        8,
        "all 8 allocated SSCC-18 serials must be unique"
    );

    let received = printer.printed_labels().await;
    assert_eq!(
        received.len(),
        8,
        "VirtualPrinter must receive exactly 8 labels across leader crash and failover"
    );
    let all_printed_text: String = received
        .iter()
        .map(|bytes| String::from_utf8_lossy(bytes))
        .collect::<Vec<_>>()
        .join("\n");
    for sscc in &expected_serials {
        assert!(
            all_printed_text.contains(sscc.as_str()),
            "expected serial `{sscc}` missing from VirtualPrinter output"
        );
    }

    // Verify unbroken SHA-512 print_ledger hash chain on BOTH surviving Edge voters.
    let final_idx = new_leader.status().last_applied_index;
    let surviving_indices = [follower_idx, other_idx];
    let mut ledger_tips = Vec::new();
    for idx in surviving_indices {
        let _ = nodes[idx]
            .wait_for_applied_index(final_idx, Duration::from_secs(3))
            .await
            .expect("surviving voter applied final entry");
        let store = nodes[idx].store().expect("surviving EdgeStore");
        let report = store.verify_ledger(None).expect("unbroken print_ledger");
        assert!(report.total_entries >= 9);
        assert!(report.sealed_entries >= 1);
        ledger_tips.push(encode_hex_bytes(report.last_entry_hash.as_bytes()));
    }
    assert_eq!(
        ledger_tips[0], ledger_tips[1],
        "both surviving Edge voters must share the exact same verified SHA-512 ledger tip"
    );

    proxy.shutdown().await;
    for idx in surviving_indices {
        let _ = nodes[idx].shutdown().await;
        if let Some(handle) = http_handles[idx].take() {
            handle.shutdown().await;
        }
    }
    printer.shutdown().await;
    for path in db_paths {
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rpc_and_proxy_reject_payloads_one_byte_over_configured_caps() {
    let witness = HaNode::start(
        HaNodeConfig {
            max_rpc_payload_bytes: 1024,
            ..HaNodeConfig::witness("cap-test", 1)
        },
        None,
    )
    .await
    .expect("start bounded witness");

    let oversized_rpc = vec![b'a'; 1025];
    let (rpc_status, _) =
        send_http1_request(witness.raft_addr(), "POST", "/raft/vote", &oversized_rpc).await;
    assert_eq!(
        rpc_status, 413,
        "Raft RPC payload 1 byte over cap must return 413 Payload Too Large"
    );

    let proxy = LanLeaderProxy::start(
        LanLeaderProxyConfig {
            max_body_bytes: 128,
            ..LanLeaderProxyConfig::default()
        },
        vec![witness.subscribe_leadership()],
    )
    .await
    .expect("start bounded proxy");

    let oversized_proxy = vec![b'b'; 129];
    let (proxy_status, _) = send_http1_request(
        proxy.local_addr(),
        "POST",
        "/api/v1/print",
        &oversized_proxy,
    )
    .await;
    assert_eq!(
        proxy_status, 413,
        "LAN proxy body 1 byte over cap must return 413 Payload Too Large"
    );

    proxy.shutdown().await;
    let _ = witness.shutdown().await;
}
