//! Combined Edge HA Cluster + Hub gRPC sync + WAN-cut + `< 500 ms` failover E2E tests.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "end-to-end cluster acceptance tests assert multi-step invariants with expect"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio_postgres::NoTls;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    CreatePrinterEndpointInput, CreatePrinterPoolInput, EdgeStoreConfig, LeadershipState,
    ManualClock, ReservePrintJobInput, SsccAllocateRequest,
};
use zetik_edge_enterprise::{
    EdgeCredentials, EnrollOptions, HaEnterpriseConfig, HaEnterpriseHandle, HaEnterpriseNode,
    HubSyncConfig, SyncSessionState, SyncStatusSnapshot, enroll_edge_node,
};
use zetik_edge_ha::{
    FailoverRecoveryReport, HaNodeConfig, LanLeaderProxy, LanLeaderProxyConfig, PeerInfo,
    ReplicatedCborValue, ReplicatedLedgerEvent, ReplicatedSealReason,
};
use zetik_hub::{
    AllocateSerialLeaseRequest, AuthenticatedPrincipal, CreateSerialPoolRequest, CreateSiteRequest,
    CreateTemplateCommitRequest, CreateTemplateRequest, CreateTenantRequest, HubConfig,
    HubGrpcSyncConfig, HubGrpcSyncHandle, HubGrpcSyncServer, HubServer, HubServerHandle, HubStore,
    MintEnrollmentTokenRequest, PgTlsMode, S3WormClient, S3WormConfig, S3WormFakeHandle,
    SerialScheme,
};
use zetik_spool::{
    LabelUnit, PayloadFormat, PoolRole, PrinterConfig, PrinterPoolSpooler, SpoolerConfig,
    VirtualPrinter, VirtualPrinterConfig,
};

#[expect(
    dead_code,
    reason = "this suite releases templates only, not fragments"
)]
#[path = "support/four_eyes.rs"]
mod four_eyes;

const DEFAULT_PG17_URL: &str = "postgres://zetik:zetik@127.0.0.1:55432/zetik";
const WAIT_TIMEOUT: Duration = Duration::from_secs(30);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn create(prefix: &str) -> Self {
        let mut rand_bytes = [0_u8; 8];
        getrandom::fill(&mut rand_bytes).expect("OS CSPRNG");
        let mut hex = String::with_capacity(16);
        for b in rand_bytes {
            let _ = write!(&mut hex, "{b:02x}");
        }
        let path = std::env::temp_dir().join(format!("{prefix}_{hex}"));
        std::fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct EphemeralDb {
    admin_url: String,
    db_name: String,
    db_url: String,
}

impl EphemeralDb {
    async fn create() -> Self {
        let admin_url =
            env::var("ZETIK_HUB_TEST_DATABASE_URL").unwrap_or_else(|_| DEFAULT_PG17_URL.to_owned());
        let mut rand_bytes = [0_u8; 8];
        getrandom::fill(&mut rand_bytes).expect("OS CSPRNG");
        let mut suffix = String::with_capacity(16);
        for byte in rand_bytes {
            let _ = write!(&mut suffix, "{byte:02x}");
        }
        let db_name = format!("zetik_ha_e2e_{suffix}");

        let (client, conn) = tokio_postgres::connect(&admin_url, NoTls)
            .await
            .expect("connect to local PostgreSQL 17 admin database");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        client
            .batch_execute(&format!("CREATE DATABASE {db_name};"))
            .await
            .expect("create ephemeral test database");

        let db_url = replace_url_database(&admin_url, &db_name);
        Self {
            admin_url,
            db_name,
            db_url,
        }
    }

    async fn drop_db(self) {
        if let Ok((client, conn)) = tokio_postgres::connect(&self.admin_url, NoTls).await {
            tokio::spawn(async move {
                let _ = conn.await;
            });
            let _ = client
                .batch_execute(&format!(
                    "DROP DATABASE IF EXISTS {} WITH (FORCE);",
                    self.db_name
                ))
                .await;
        }
    }
}

fn replace_url_database(base_url: &str, db_name: &str) -> String {
    let (without_query, query) = match base_url.split_once('?') {
        Some((left, right)) => (left, Some(right)),
        None => (base_url, None),
    };
    let prefix = match without_query.rfind('/') {
        Some(idx) => &without_query[..=idx],
        None => without_query,
    };
    match query {
        Some(q) => format!("{prefix}{db_name}?{q}"),
        None => format!("{prefix}{db_name}"),
    }
}

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

fn admin_actor() -> AuthenticatedPrincipal {
    four_eyes::author_principal("usr_ha_e2e_admin", "ha-e2e-admin")
}

fn cluster_signing_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x71_u8; 64])
        .expect("deterministic composite key")
}

fn sample_label_ir_json(title: &str) -> String {
    json!({
        "schema_version": 1,
        "title": title,
        "fields": ["sscc", "lot"]
    })
    .to_string()
}

struct TestHubStack {
    db: EphemeralDb,
    store: HubStore,
    http: HubServerHandle,
    grpc: Option<HubGrpcSyncHandle>,
    tenant_id: String,
    site_id: String,
}

impl TestHubStack {
    async fn start() -> Self {
        let db = EphemeralDb::create().await;
        let mut cfg = HubConfig::new(&db.db_url);
        cfg.pg_tls_mode = PgTlsMode::Disable;
        cfg.bind_addr = loopback_ephemeral();
        cfg.ca_master_key = Some([0x32_u8; 32]);

        let store = HubStore::connect(&cfg).await.expect("connect HubStore");
        let http = HubServer::bind(&cfg, store.clone())
            .await
            .expect("bind HubServer");
        let grpc = HubGrpcSyncServer::bind(
            loopback_ephemeral(),
            store.clone(),
            HubGrpcSyncConfig::default(),
        )
        .await
        .expect("bind HubGrpcSyncServer");

        let actor = admin_actor();
        let tenant = store
            .create_tenant(
                &actor,
                &CreateTenantRequest {
                    slug: "ha-e2e-tenant".to_owned(),
                    name: "HA E2E Tenant".to_owned(),
                },
            )
            .await
            .expect("create tenant");
        let site = store
            .create_site(
                &actor,
                &tenant.id,
                &CreateSiteRequest {
                    slug: "plant-ha".to_owned(),
                    name: "Plant HA".to_owned(),
                    timezone: Some("UTC".to_owned()),
                },
            )
            .await
            .expect("create site");

        Self {
            db,
            store,
            http,
            grpc: Some(grpc),
            tenant_id: tenant.id,
            site_id: site.id,
        }
    }

    fn grpc_addr(&self) -> SocketAddr {
        self.grpc.as_ref().expect("gRPC server active").local_addr()
    }

    async fn enroll_cluster_identity(&self, hostname: &str) -> EdgeCredentials {
        let actor = admin_actor();
        let token = self
            .store
            .mint_enrollment_token(
                &actor,
                &MintEnrollmentTokenRequest {
                    tenant_id: self.tenant_id.clone(),
                    site_id: self.site_id.clone(),
                    line_id: None,
                    ttl_secs: Some(600),
                },
            )
            .await
            .expect("mint enrollment token");
        let opts = EnrollOptions {
            hub_http_url: format!("http://{}", self.http.local_addr()),
            enrollment_token: token.token,
            hostname: hostname.to_owned(),
            display_name: format!("Cluster {hostname}"),
        };
        enroll_edge_node(&opts).await.expect("enroll cluster edge")
    }

    async fn shutdown(self) {
        if let Some(grpc) = self.grpc {
            grpc.shutdown().await;
        }
        self.http.shutdown().await;
        drop(self.store);
        self.db.drop_db().await;
    }
}

async fn wait_for_sync_status<F>(
    rx: &mut watch::Receiver<SyncStatusSnapshot>,
    predicate: F,
    label: &str,
) -> SyncStatusSnapshot
where
    F: Fn(&SyncStatusSnapshot) -> bool,
{
    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        let current = rx.borrow().clone();
        if predicate(&current) {
            return current;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for sync condition `{label}`; last status: {current:?}"
        );
        let changed = tokio::time::timeout(remaining, rx.changed()).await;
        assert!(
            matches!(changed, Ok(Ok(()))),
            "watch closed or timed out waiting for `{label}`; last status: {:?}",
            *rx.borrow()
        );
    }
}

async fn wait_for_recovery(
    rx: &mut watch::Receiver<Option<FailoverRecoveryReport>>,
    expected_jobs: usize,
) -> FailoverRecoveryReport {
    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        if let Some(report) = rx.borrow().clone()
            && report.resumed_jobs.len() >= expected_jobs
        {
            return report;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for failover recovery report; last: {:?}",
            *rx.borrow()
        );
        let changed = tokio::time::timeout(remaining, rx.changed()).await;
        assert!(
            matches!(changed, Ok(Ok(()))),
            "recovery watch closed or timed out; last: {:?}",
            *rx.borrow()
        );
    }
}

async fn send_http1_get(addr: SocketAddr, path: &str) -> u16 {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to HTTP endpoint");
    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.expect("write GET");
    stream.flush().await.expect("flush GET");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let text = String::from_utf8_lossy(&raw);
    text.lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0)
}

async fn print_replicated_job(
    leader: &HaEnterpriseHandle,
    printer_addr: SocketAddr,
    printer_pool_id: &str,
    serial_pool_id: &str,
    edge_node_id: &str,
    idempotency_key: &str,
    serials: &[String],
) {
    let _ = leader
        .ha()
        .reserve_print_job(
            ReservePrintJobInput {
                pool_id: printer_pool_id.to_owned(),
                template_commit_id: None,
                idempotency_key: idempotency_key.to_owned(),
                source: "REST".to_owned(),
                quantity: 1,
                payload_hash: [0_u8; 32],
            },
            Some(format!("^XA^FO40,40^A0N,30,30^FD{}^FS^XZ\n", serials[0])),
            serials.to_vec(),
        )
        .await
        .expect("reserve print job in Raft");

    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new(printer_pool_id.to_owned())
            .with_tcp_timeout(Duration::from_secs(2))
            .with_probe_timeout(Duration::from_secs(2)),
        vec![PrinterConfig::tcp(
            "prn-ha-1".to_owned(),
            "HA Virtual Printer".to_owned(),
            PoolRole::Primary,
            printer_addr,
        )],
    )
    .expect("build spooler");
    let label = LabelUnit {
        sequence: 0,
        format: PayloadFormat::Zpl2,
        payload: format!("^XA^FO40,40^A0N,30,30^FD{}^FS^XZ\n", serials[0]).into_bytes(),
        height_um: 100_000,
        gap_um: 3_000,
        rfid_read_back: false,
    };
    let burst = spooler
        .dispatch_burst(&[label])
        .await
        .expect("dispatch label to VirtualPrinter");
    assert_eq!(burst.total_labels, 1);

    let _ = leader
        .ha()
        .complete_print_job(idempotency_key, Some("prn-ha-1".to_owned()), 1)
        .await
        .expect("complete print job in Raft");

    let mut payload = BTreeMap::new();
    payload.insert(
        "idempotency_key".to_owned(),
        ReplicatedCborValue::Text(idempotency_key.to_owned()),
    );
    payload.insert(
        "serial_pool_id".to_owned(),
        ReplicatedCborValue::Text(serial_pool_id.to_owned()),
    );
    payload.insert(
        "serials".to_owned(),
        ReplicatedCborValue::Array(
            serials
                .iter()
                .cloned()
                .map(ReplicatedCborValue::Text)
                .collect(),
        ),
    );
    let _ = leader
        .ha()
        .append_ledger_event(ReplicatedLedgerEvent {
            event_id: format!("evt-{idempotency_key}"),
            event_type: "PRINT_COMPLETED".to_owned(),
            job_id: None,
            job_idempotency_key: Some(idempotency_key.to_owned()),
            actor_id: edge_node_id.to_owned(),
            payload,
        })
        .await
        .expect("append PRINT_COMPLETED ledger entry in Raft");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn three_voter_ha_cluster_wan_cut_and_leader_failover_under_500ms_e2e() {
    let tmp = TempDirGuard::create("zetik_ha_hub_e2e");
    let mut hub = TestHubStack::start().await;
    let creds = hub.enroll_cluster_identity("ha-site-alpha").await;
    let actor = admin_actor();

    // 1. Seed Hub with an APPROVED_PROD template and an initial Range Lease [1..=20].
    let tpl = hub
        .store
        .create_template(
            &hub.tenant_id,
            &CreateTemplateRequest {
                site_id: Some(hub.site_id.clone()),
                line_id: None,
                slug: "ha-shipping-label".to_owned(),
                name: "HA Shipping Label".to_owned(),
                description: None,
            },
        )
        .await
        .expect("create template");
    let tpl_commit = hub
        .store
        .create_template_commit(
            &actor,
            &tpl.id,
            &CreateTemplateCommitRequest {
                parent_commit_id: None,
                ir_payload: sample_label_ir_json("HA Shipping Label"),
                commit_message: Some("approved for HA site".to_owned()),
            },
        )
        .await
        .expect("create template commit");
    let approver = four_eyes::provision_approver(&hub.store, &actor, "ha-qa").await;
    four_eyes::release_template_commit(&hub.store, &actor, &approver, &tpl_commit.id).await;

    let serial_pool = hub
        .store
        .create_serial_pool(
            &actor,
            &hub.tenant_id,
            &CreateSerialPoolRequest {
                site_id: Some(hub.site_id.clone()),
                name: "sscc-ha-line".to_owned(),
                scheme: SerialScheme::Sscc18,
                prefix: Some("0614141".to_owned()),
                min_value: Some(1),
                max_value: 100_000,
                step: Some(1),
                default_slice_size: Some(20),
                watermark_pct: Some(70),
                low_watermark: Some(4),
            },
        )
        .await
        .expect("create serial pool");
    let _ = hub
        .store
        .allocate_serial_lease(
            &actor,
            &serial_pool.id,
            &AllocateSerialLeaseRequest {
                edge_node_id: creds.edge_node_id.clone(),
                slice_size: Some(20),
                advisory_ttl_secs: None,
            },
        )
        .await
        .expect("allocate Range Lease [1..=20]");

    // 2. Start 3-voter zetik-edge-enterprise HA cluster pointed at Hub gRPC.
    let grpc_addr = hub.grpc_addr();
    let clock = Arc::new(ManualClock::new(1_736_000_000_000));
    let mut nodes: Vec<Option<HaEnterpriseHandle>> = Vec::with_capacity(3);

    for node_id in 1..=3_u64 {
        let node_dir = tmp.path().join(format!("node-{node_id}"));
        std::fs::create_dir_all(&node_dir).expect("create node dir");
        creds
            .save_confined(&node_dir, Path::new("creds.json"))
            .expect("save node credentials");

        let mut sync_cfg = HubSyncConfig::new(grpc_addr, &node_dir, "creds.json", "cursors.json");
        sync_cfg.reconnect_initial_backoff = Duration::from_millis(50);
        sync_cfg.reconnect_max_backoff = Duration::from_millis(150);
        sync_cfg.require_approval_signature = true;
        sync_cfg.expected_approval_verifying_key =
            Some(hub.store.compliance_verifying_key().to_bytes());

        let mut ha_cfg = HaNodeConfig::edge("ha-site-alpha", node_id);
        ha_cfg.raft_bind_addr = loopback_ephemeral();

        let mut ent_cfg = HaEnterpriseConfig::edge(ha_cfg, Some(sync_cfg));
        ent_cfg.http_bind_addr = Some(loopback_ephemeral());
        ent_cfg.auto_resume_pending_jobs = true;

        let db_path = node_dir.join("edge.db");
        let node = HaEnterpriseNode::start(
            ent_cfg,
            Some(EdgeStoreConfig::new(&db_path)),
            Some(cluster_signing_key()),
            clock.clone(),
        )
        .await
        .expect("start composed HA Enterprise voter");
        nodes.push(Some(node));
    }

    let peers: Vec<PeerInfo> = nodes
        .iter()
        .map(|n| n.as_ref().expect("node").ha().peer_info())
        .collect();
    nodes[0]
        .as_ref()
        .expect("node 0")
        .ha()
        .initialize_cluster(&peers)
        .await
        .expect("bootstrap 3-voter HA cluster");

    let leader_event = nodes[0]
        .as_ref()
        .expect("node 0")
        .ha()
        .wait_for_leader(Duration::from_secs(3))
        .await
        .expect("elect initial Raft leader");
    let initial_leader_id = leader_event.leader_id.expect("initial leader id");
    let leader_idx = usize::try_from(initial_leader_id - 1).expect("leader index");
    let first_follower_idx = (leader_idx + 1) % 3;
    let second_follower_idx = (leader_idx + 2) % 3;

    let _ = nodes[leader_idx]
        .as_ref()
        .expect("leader")
        .ha()
        .wait_until_leader(Duration::from_secs(3))
        .await
        .expect("leader ready");

    // Start LAN leader proxy watching follower A's leadership stream.
    let proxy = LanLeaderProxy::start(
        LanLeaderProxyConfig {
            bind_addr: loopback_ephemeral(),
            ..LanLeaderProxyConfig::default()
        },
        vec![
            nodes[first_follower_idx]
                .as_ref()
                .expect("follower A")
                .ha()
                .subscribe_leadership(),
        ],
    )
    .await
    .expect("start LanLeaderProxy");

    // 3. Verify ONLY the active Raft leader connects to Hub and replicates template + Range Lease.
    let mut leader_sync_rx = nodes[leader_idx]
        .as_ref()
        .expect("leader")
        .hub_sync()
        .expect("leader hub_sync")
        .subscribe_status();
    let _ = wait_for_sync_status(
        &mut leader_sync_rx,
        |s| s.state == SyncSessionState::Connected && s.template_cursor >= 1 && s.lease_cursor >= 1,
        "active leader synced template and Range Lease from Hub",
    )
    .await;

    // Both passive followers MUST remain strictly Paused.
    for &idx in &[first_follower_idx, second_follower_idx] {
        let status = nodes[idx]
            .as_ref()
            .expect("follower")
            .hub_sync()
            .expect("follower hub_sync")
            .status();
        assert_eq!(
            status.state,
            SyncSessionState::Paused,
            "passive Raft follower {idx} must keep Hub sync Paused"
        );
    }

    // Verify synced template and Range Lease replicated through Raft to every voter's SQLite WAL.
    let synced_idx = nodes[leader_idx]
        .as_ref()
        .expect("leader")
        .ha()
        .status()
        .last_applied_index;
    for &idx in &[first_follower_idx, second_follower_idx] {
        let _ = nodes[idx]
            .as_ref()
            .expect("follower")
            .ha()
            .wait_for_applied_index(synced_idx, Duration::from_secs(3))
            .await
            .expect("follower applied synced artifacts");
        let store = nodes[idx]
            .as_ref()
            .expect("follower")
            .store()
            .expect("follower store");
        assert!(
            store
                .get_template(&tpl.id)
                .expect("query replicated template")
                .is_some(),
            "replicated template must exist in follower SQLite WAL"
        );
        let leases = store
            .list_serial_leases(&serial_pool.id)
            .expect("query replicated leases");
        assert_eq!(leases.len(), 1);
        assert_eq!((leases[0].range_start, leases[0].range_end), (1, 20));
    }

    // 4. Spawn VirtualPrinter, configure pool/endpoint via Raft, and print jobs 1..=2 online.
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("HA-HUB-ZT411")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn VirtualPrinter");

    {
        let leader = nodes[leader_idx].as_ref().expect("leader");
        let _ = leader
            .ha()
            .create_printer_pool(CreatePrinterPoolInput {
                id: Some("pool-ha-e2e".to_owned()),
                site_id: hub.site_id.clone(),
                name: "HA E2E Pool".to_owned(),
                failover_policy: "ACTIVE_STANDBY".to_owned(),
                max_in_flight: 1,
            })
            .await
            .expect("create printer pool via Raft");
        let _ = leader
            .ha()
            .create_printer_endpoint(CreatePrinterEndpointInput {
                id: Some("prn-ha-1".to_owned()),
                pool_id: "pool-ha-e2e".to_owned(),
                name: "HA Virtual Printer".to_owned(),
                host: printer.tcp_addr().ip().to_string(),
                port: printer.tcp_addr().port(),
                protocol: "ZPL".to_owned(),
                role: PoolRole::Primary,
                dpi: 203,
                head_max_um: 50_000_000,
            })
            .await
            .expect("create printer endpoint via Raft");
    }

    let mut all_serials: Vec<String> = Vec::new();
    for job_num in 1..=2_u32 {
        let leader = nodes[leader_idx].as_ref().expect("leader");
        let alloc = leader
            .ha()
            .allocate_serials(
                SsccAllocateRequest {
                    sscc: None,
                    pool_id: Some(serial_pool.id.clone()),
                    company_prefix: Some("0614141".to_owned()),
                    extension_digit: Some(0),
                    quantity: Some(1),
                },
                &creds.edge_node_id,
            )
            .await
            .expect("allocate online SSCC");
        all_serials.push(alloc.sscc.clone());
        print_replicated_job(
            leader,
            printer.tcp_addr(),
            "pool-ha-e2e",
            &serial_pool.id,
            &creds.edge_node_id,
            &format!("ha-job-{job_num}"),
            &[alloc.sscc],
        )
        .await;
    }
    let _ = nodes[leader_idx]
        .as_ref()
        .expect("leader")
        .ha()
        .seal_ledger(ReplicatedSealReason::Manual)
        .await
        .expect("seal online ledger batch");

    let online_entries = nodes[leader_idx]
        .as_ref()
        .expect("leader")
        .store()
        .expect("leader store")
        .verify_ledger(None)
        .expect("verify online ledger")
        .total_entries;

    // Wait for Hub to acknowledge the online ledger entries before cutting WAN.
    let _ = wait_for_sync_status(
        &mut leader_sync_rx,
        |s| s.state == SyncSessionState::Connected && s.ledger_acked_seq_no >= online_entries,
        "initial online ledger uploaded to Hub",
    )
    .await;

    // 5. Simulate total WAN cut by shutting down HubGrpcSyncServer.
    if let Some(grpc) = hub.grpc.take() {
        grpc.shutdown().await;
    }
    let _ = wait_for_sync_status(
        &mut leader_sync_rx,
        |s| s.state == SyncSessionState::Disconnected,
        "leader observed WAN disconnect",
    )
    .await;

    // 6. While WAN is cut: print job 3, and reserve in-flight DISPATCHING jobs 4 and 5.
    {
        let leader = nodes[leader_idx].as_ref().expect("leader");
        let alloc3 = leader
            .ha()
            .allocate_serials(
                SsccAllocateRequest {
                    sscc: None,
                    pool_id: Some(serial_pool.id.clone()),
                    company_prefix: Some("0614141".to_owned()),
                    extension_digit: Some(0),
                    quantity: Some(1),
                },
                &creds.edge_node_id,
            )
            .await
            .expect("allocate offline SSCC #3");
        all_serials.push(alloc3.sscc.clone());
        print_replicated_job(
            leader,
            printer.tcp_addr(),
            "pool-ha-e2e",
            &serial_pool.id,
            &creds.edge_node_id,
            "ha-job-3",
            &[alloc3.sscc],
        )
        .await;

        for job_num in 4..=5_u32 {
            let alloc = leader
                .ha()
                .allocate_serials(
                    SsccAllocateRequest {
                        sscc: None,
                        pool_id: Some(serial_pool.id.clone()),
                        company_prefix: Some("0614141".to_owned()),
                        extension_digit: Some(0),
                        quantity: Some(1),
                    },
                    &creds.edge_node_id,
                )
                .await
                .expect("allocate in-flight SSCC");
            all_serials.push(alloc.sscc.clone());
            let _ = leader
                .ha()
                .reserve_print_job(
                    ReservePrintJobInput {
                        pool_id: "pool-ha-e2e".to_owned(),
                        template_commit_id: None,
                        idempotency_key: format!("ha-job-{job_num}"),
                        source: "REST".to_owned(),
                        quantity: 1,
                        payload_hash: [0_u8; 32],
                    },
                    Some(format!("^XA^FO40,40^A0N,30,30^FD{}^FS^XZ\n", alloc.sscc)),
                    vec![alloc.sscc.clone()],
                )
                .await
                .expect("reserve in-flight DISPATCHING job");
        }
    }

    let pre_crash_idx = nodes[leader_idx]
        .as_ref()
        .expect("leader")
        .ha()
        .status()
        .last_applied_index;
    for &idx in &[first_follower_idx, second_follower_idx] {
        let _ = nodes[idx]
            .as_ref()
            .expect("follower")
            .ha()
            .wait_for_applied_index(pre_crash_idx, Duration::from_secs(3))
            .await
            .expect("follower caught up before leader crash");
    }

    // 7. CRASH the active Raft leader while WAN is cut and measure failover latency (< 500 ms)!
    let crashed_leader = nodes[leader_idx].take().expect("take leader to crash");
    // Await the election concurrently with the teardown so the SLA covers
    // crash-to-election only, not the crashed node's non-Raft shutdown work.
    let crash_start = Instant::now();
    let follower_a = nodes[first_follower_idx].as_ref().expect("follower A");
    let ((), (promoted_event, failover_elapsed)) = tokio::join!(crashed_leader.shutdown(), async {
        let event = follower_a
            .ha()
            .wait_for_new_leader(initial_leader_id, Duration::from_secs(2))
            .await;
        (event, crash_start.elapsed())
    });
    let promoted_event = promoted_event.expect("surviving quorum elects new leader");
    eprintln!(
        "[EPIC 3.1 #124] Measured 3-voter HA leader failover under WAN cut: {} ms",
        failover_elapsed.as_millis()
    );
    assert!(
        failover_elapsed < Duration::from_millis(500),
        "leader failover under WAN cut took {} ms, exceeding < 500 ms SLA",
        failover_elapsed.as_millis()
    );

    let new_leader_id = promoted_event.leader_id.expect("new leader id");
    assert_ne!(new_leader_id, initial_leader_id);
    let new_leader_idx = usize::try_from(new_leader_id - 1).expect("new leader idx");
    let passive_idx = if new_leader_idx == first_follower_idx {
        second_follower_idx
    } else {
        first_follower_idx
    };

    let _ = nodes[new_leader_idx]
        .as_ref()
        .expect("new leader")
        .ha()
        .wait_until_leader(Duration::from_secs(2))
        .await
        .expect("promoted leader ready");
    assert_eq!(
        nodes[new_leader_idx]
            .as_ref()
            .expect("new leader")
            .ha()
            .status()
            .leadership,
        LeadershipState::Leader
    );

    // Promoted leader automatically resumes in-flight jobs 4 and 5 onto VirtualPrinter!
    let mut recovery_rx = nodes[new_leader_idx]
        .as_ref()
        .expect("new leader")
        .subscribe_recovery();
    let recovery = wait_for_recovery(&mut recovery_rx, 2).await;
    assert_eq!(recovery.resumed_jobs.len(), 2);
    assert_eq!(recovery.total_labels_printed, 2);
    assert_eq!(recovery.failed_jobs.len(), 0);

    // LAN leader proxy routes shop-floor traffic to the promoted leader.
    assert_eq!(send_http1_get(proxy.local_addr(), "/healthz").await, 200);

    // Surviving passive follower MUST remain Paused.
    assert_eq!(
        nodes[passive_idx]
            .as_ref()
            .expect("passive follower")
            .hub_sync()
            .expect("passive hub_sync")
            .status()
            .state,
        SyncSessionState::Paused
    );

    // Continue printing offline job 6 on the promoted leader and seal the ledger.
    {
        let new_leader = nodes[new_leader_idx].as_ref().expect("new leader");
        let alloc6 = new_leader
            .ha()
            .allocate_serials(
                SsccAllocateRequest {
                    sscc: None,
                    pool_id: Some(serial_pool.id.clone()),
                    company_prefix: Some("0614141".to_owned()),
                    extension_digit: Some(0),
                    quantity: Some(1),
                },
                &creds.edge_node_id,
            )
            .await
            .expect("allocate post-failover SSCC #6");
        all_serials.push(alloc6.sscc.clone());
        print_replicated_job(
            new_leader,
            printer.tcp_addr(),
            "pool-ha-e2e",
            &serial_pool.id,
            &creds.edge_node_id,
            "ha-job-6",
            &[alloc6.sscc],
        )
        .await;
        let _ = new_leader
            .ha()
            .seal_ledger(ReplicatedSealReason::Manual)
            .await
            .expect("seal post-failover ledger");
    }

    // Verify zero lost labels and strictly unique, contiguous serials.
    assert_eq!(
        printer.printed_count().await,
        6,
        "all 6 labels (2 online + 1 offline + 2 resumed + 1 post-failover) must print"
    );
    assert_eq!(all_serials.len(), 6);
    let unique_serials: BTreeSet<&String> = all_serials.iter().collect();
    assert_eq!(
        unique_serials.len(),
        6,
        "all 6 allocated SSCC serials must be strictly unique"
    );

    let edge_report = nodes[new_leader_idx]
        .as_ref()
        .expect("new leader")
        .store()
        .expect("new leader store")
        .verify_ledger(None)
        .expect("verify promoted leader print_ledger hash chain");
    assert!(edge_report.total_entries >= 6);
    assert!(edge_report.sealed_entries >= 2);

    // 8. Restore WAN on the SAME Hub gRPC socket address so promoted leader reconnects seamlessly!
    let restored_grpc =
        HubGrpcSyncServer::bind(grpc_addr, hub.store.clone(), HubGrpcSyncConfig::default())
            .await
            .expect("restart HubGrpcSyncServer on original address");
    hub.grpc = Some(restored_grpc);

    let mut promoted_sync_rx = nodes[new_leader_idx]
        .as_ref()
        .expect("new leader")
        .hub_sync()
        .expect("promoted leader hub_sync")
        .subscribe_status();
    let caught_up = wait_for_sync_status(
        &mut promoted_sync_rx,
        |s| {
            s.state == SyncSessionState::Connected
                && s.ledger_acked_seq_no >= edge_report.total_entries
        },
        "promoted leader caught up full ledger to Hub after WAN restore",
    )
    .await;
    assert_eq!(caught_up.ledger_acked_seq_no, edge_report.total_entries);

    // Verify Range Lease cursor on promoted leader was NEVER reset by idempotent reconnect!
    let leases_after = nodes[new_leader_idx]
        .as_ref()
        .expect("new leader")
        .store()
        .expect("new leader store")
        .list_serial_leases(&serial_pool.id)
        .expect("list leases after WAN restore");
    assert_eq!(leases_after.len(), 1, "zero duplicate Range Leases");
    assert_eq!(
        leases_after[0].cursor, 7,
        "Range Lease cursor must advance contiguously from 1 to 7 after 6 serials"
    );

    // 9. Verify unbroken PostgreSQL 17 ledger chain + S3 Object Lock WORM archive with zero duplicates!
    let hub_verify = hub
        .store
        .verify_edge_ledger_chain(&creds.edge_node_id)
        .await
        .expect("Hub cryptographic ledger chain verification");
    assert!(hub_verify.valid);
    assert_eq!(hub_verify.total_entries, edge_report.total_entries);
    assert!(hub_verify.sealed_entries >= 2);

    let s3_fake = S3WormFakeHandle::start("eu-west-1", "zetik-worm", "AKIAZETIK", "secret-s3-key")
        .await
        .expect("spawn S3 WORM fake");
    let s3_cfg = S3WormConfig::production(
        s3_fake.endpoint_url(),
        "eu-west-1",
        "zetik-worm",
        "AKIAZETIK",
        "secret-s3-key",
    );
    let s3_client = S3WormClient::new(s3_cfg).expect("build S3WormClient");
    let dispatch = hub
        .store
        .drain_s3_outbox(&s3_client, 100)
        .await
        .expect("drain S3 Object Lock WORM outbox");
    assert_eq!(dispatch.failed, 0);
    assert!(
        dispatch.archived >= 2,
        "both online and post-failover Zstd Ledger Segments must be archived in S3 WORM"
    );

    // Clean teardown.
    s3_fake.shutdown().await;
    proxy.shutdown().await;
    printer.shutdown().await;
    for node in nodes.into_iter().flatten() {
        node.shutdown().await;
    }
    hub.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn demoted_leader_pauses_hub_sync_immediately_in_two_edge_plus_witness_cluster() {
    let tmp = TempDirGuard::create("zetik_ha_witness_demote");
    let hub = TestHubStack::start().await;
    let creds = hub.enroll_cluster_identity("ha-site-witness").await;
    let grpc_addr = hub.grpc_addr();
    let clock = Arc::new(ManualClock::new(1_736_100_000_000));

    let mut edges = Vec::with_capacity(2);
    for node_id in 1..=2_u64 {
        let node_dir = tmp.path().join(format!("edge-{node_id}"));
        std::fs::create_dir_all(&node_dir).expect("create edge dir");
        creds
            .save_confined(&node_dir, Path::new("creds.json"))
            .expect("save creds");

        let mut sync_cfg = HubSyncConfig::new(grpc_addr, &node_dir, "creds.json", "cursors.json");
        sync_cfg.reconnect_initial_backoff = Duration::from_millis(50);
        sync_cfg.reconnect_max_backoff = Duration::from_millis(150);

        let mut ha_cfg = HaNodeConfig::edge("ha-site-witness", node_id);
        ha_cfg.raft_bind_addr = loopback_ephemeral();
        let ent_cfg = HaEnterpriseConfig::edge(ha_cfg, Some(sync_cfg));
        let node = HaEnterpriseNode::start(
            ent_cfg,
            Some(EdgeStoreConfig::new(node_dir.join("edge.db"))),
            Some(cluster_signing_key()),
            clock.clone(),
        )
        .await
        .expect("start Edge voter");
        edges.push(node);
    }

    let mut witness_ha = HaNodeConfig::witness("ha-site-witness", 3);
    witness_ha.raft_bind_addr = loopback_ephemeral();
    let witness =
        HaEnterpriseNode::start(HaEnterpriseConfig::witness(witness_ha), None, None, clock)
            .await
            .expect("start Edge Witness voter");
    assert!(witness.store().is_none());
    assert!(witness.hub_sync().is_none());

    let peers = vec![
        edges[0].ha().peer_info(),
        edges[1].ha().peer_info(),
        witness.ha().peer_info(),
    ];
    edges[0]
        .ha()
        .initialize_cluster(&peers)
        .await
        .expect("initialize 2-edge + 1-witness cluster");

    let initial = edges[0]
        .ha()
        .wait_for_leader(Duration::from_secs(3))
        .await
        .expect("elect initial Edge leader");
    let old_leader_id = initial.leader_id.expect("initial leader id");
    assert!(old_leader_id == 1 || old_leader_id == 2);
    let old_idx = usize::try_from(old_leader_id - 1).expect("old idx");
    let new_idx = 1 - old_idx;

    let mut old_sync_rx = edges[old_idx]
        .hub_sync()
        .expect("old leader sync")
        .subscribe_status();
    let mut new_sync_rx = edges[new_idx]
        .hub_sync()
        .expect("follower sync")
        .subscribe_status();

    let _ = wait_for_sync_status(
        &mut old_sync_rx,
        |s| s.state == SyncSessionState::Connected,
        "initial leader connected to Hub",
    )
    .await;
    assert_eq!(
        edges[new_idx]
            .hub_sync()
            .expect("follower sync")
            .status()
            .state,
        SyncSessionState::Paused
    );

    // Partition the old leader from the other Edge node and the Edge Witness.
    let new_id = edges[new_idx].ha().node_id();
    let witness_id = witness.ha().node_id();
    edges[old_idx].ha().isolate_peer(new_id);
    edges[old_idx].ha().isolate_peer(witness_id);
    edges[new_idx].ha().isolate_peer(old_leader_id);
    witness.ha().isolate_peer(old_leader_id);

    // Demoted leader MUST pause Hub sync immediately, while promoted Edge connects!
    let _ = wait_for_sync_status(
        &mut old_sync_rx,
        |s| s.state == SyncSessionState::Paused,
        "demoted leader paused Hub sync",
    )
    .await;
    let _ = wait_for_sync_status(
        &mut new_sync_rx,
        |s| s.state == SyncSessionState::Connected,
        "newly promoted Edge leader resumed Hub sync",
    )
    .await;

    for edge in edges {
        edge.shutdown().await;
    }
    witness.shutdown().await;
    hub.shutdown().await;
}

async fn http_post_json_bearer(
    addr: SocketAddr,
    path: &str,
    bearer: &str,
    extra_headers: &[(&str, &str)],
    body: &serde_json::Value,
) -> (u16, String) {
    let payload = body.to_string();
    let mut extras = String::new();
    for (k, v) in extra_headers {
        let _ = write!(extras, "{k}: {v}\r\n");
    }
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {bearer}\r\nContent-Type: application/json\r\n{extras}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    let mut stream = TcpStream::connect(addr).await.expect("connect HTTP");
    stream.write_all(req.as_bytes()).await.expect("write HTTP");
    stream.flush().await.expect("flush HTTP");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read HTTP");
    let text = String::from_utf8_lossy(&raw);
    let (head, body_part) = text.split_once("\r\n\r\n").expect("split HTTP response");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .expect("parse HTTP status");
    (status, body_part.to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end HA HTTP write replication through LanLeaderProxy and leader crash failover"
)]
async fn ha_http_print_and_sscc_writes_replicate_through_raft_and_survive_leader_crash() {
    use zetik_edge::{
        ApiKeyScope, Clock, CreatePrinterEndpointInput, CreatePrinterPoolInput, EdgeStore,
        SyncedRangeLeaseInstall,
    };
    use zetik_edge_ha::{LanLeaderProxy, LanLeaderProxyConfig};
    use zetik_spool::{PoolRole, VirtualPrinter, VirtualPrinterConfig};

    let tmp_dir = TempDirGuard::create("ha-http-raft-rep");
    let clock: Arc<dyn Clock> = Arc::new(ManualClock::new(1_775_000_000_000));
    let make_key = || {
        CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x44_u8; 64])
            .expect("deterministic composite key")
    };
    let verifying_key = make_key().verifying_key();
    let vk_hash = zetik_crypto::compute_content_hash(verifying_key.to_bytes());
    let mut expected_edge_node_id = String::from("edge-");
    for b in &vk_hash.as_bytes()[..8] {
        let _ = write!(&mut expected_edge_node_id, "{b:02x}");
    }

    // Seed an initial DB with one Connector API key and copy it to both Edge voters so
    // both voters share the same auth credential and genesis ledger state.
    let seed_db = tmp_dir.path().join("seed.db");
    let raw_api_key = {
        let seed_store = EdgeStore::open(
            &EdgeStoreConfig::new(&seed_db),
            make_key(),
            Arc::clone(&clock),
        )
        .expect("open seed store");
        let issued = seed_store
            .create_api_key(
                "ha-erp-connector",
                ApiKeyScope::Connector,
                None,
                "test-seed",
            )
            .expect("create connector api key");
        seed_store.shutdown().expect("close seed store");
        issued.api_key
    };

    let db1 = tmp_dir.path().join("edge1.db");
    let db2 = tmp_dir.path().join("edge2.db");
    std::fs::copy(&seed_db, &db1).expect("copy seed db to edge1");
    std::fs::copy(&seed_db, &db2).expect("copy seed db to edge2");

    // Start a real local virtual ZPL printer so POST /api/v1/print dispatches live labels.
    let vprinter = VirtualPrinter::spawn(VirtualPrinterConfig::new("prn-zpl-01"))
        .await
        .expect("spawn virtual printer");
    let printer_addr = vprinter.tcp_addr();

    let mut cfg1 = HaEnterpriseConfig::edge(HaNodeConfig::edge("http-raft-ha", 1), None);
    cfg1.http_bind_addr = Some(loopback_ephemeral());
    let mut cfg2 = HaEnterpriseConfig::edge(HaNodeConfig::edge("http-raft-ha", 2), None);
    cfg2.http_bind_addr = Some(loopback_ephemeral());
    let cfg3 = HaEnterpriseConfig::witness(HaNodeConfig::witness("http-raft-ha", 3));

    let e1 = HaEnterpriseNode::start(
        cfg1,
        Some(EdgeStoreConfig::new(&db1)),
        Some(make_key()),
        Arc::clone(&clock),
    )
    .await
    .expect("start HA edge 1");
    let e2 = HaEnterpriseNode::start(
        cfg2,
        Some(EdgeStoreConfig::new(&db2)),
        Some(make_key()),
        Arc::clone(&clock),
    )
    .await
    .expect("start HA edge 2");
    let w3 = HaEnterpriseNode::start(cfg3, None, None, Arc::clone(&clock))
        .await
        .expect("start HA witness 3");

    let peers = vec![
        e1.ha().peer_info(),
        e2.ha().peer_info(),
        w3.ha().peer_info(),
    ];
    e1.ha()
        .initialize_cluster(&peers)
        .await
        .expect("initialize HA cluster");

    let initial = e1
        .ha()
        .wait_for_leader(Duration::from_secs(3))
        .await
        .expect("elect initial leader");
    let leader_id = initial.leader_id.expect("leader id");
    let (leader_node, survivor) = if leader_id == 1 { (e1, e2) } else { (e2, e1) };
    let _ = leader_node
        .ha()
        .wait_until_leader(Duration::from_secs(3))
        .await
        .expect("leader acquires quorum lease");

    // Provision printer pool, printer endpoint, and an active SSCC Range Lease via Raft.
    let _ = leader_node
        .ha()
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-pack".to_owned()),
            site_id: "site-lyon".to_owned(),
            name: "Packaging Pool".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .await
        .expect("replicate printer pool");
    let _ = leader_node
        .ha()
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prn-zpl-01".to_owned()),
            pool_id: "pool-pack".to_owned(),
            name: "Zebra ZT610".to_owned(),
            host: printer_addr.ip().to_string(),
            port: printer_addr.port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .await
        .expect("replicate printer endpoint");
    let _ = leader_node
        .ha()
        .install_synced_range_lease(SyncedRangeLeaseInstall {
            lease_id: "lease-sscc-01".to_owned(),
            pool_id: "sscc-default".to_owned(),
            tenant_id: "tenant-ha".to_owned(),
            pool_name: "SSCC Default".to_owned(),
            scheme: "SSCC18".to_owned(),
            prefix: "3760123".to_owned(),
            max_value: 999_999_999,
            edge_node_id: expected_edge_node_id.clone(),
            range_start: 1000,
            range_end: 1999,
            expires_at: "2030-01-01T00:00:00Z".to_owned(),
        })
        .await
        .expect("replicate SSCC range lease");

    // Verify direct SQLite bypass on the HA leader is strictly rejected by HaMutationGuardHook.
    let bypass_err = leader_node
        .store()
        .expect("leader store")
        .allocate_sscc(
            &zetik_edge::SsccAllocateRequest {
                pool_id: Some("sscc-default".to_owned()),
                company_prefix: Some("3760123".to_owned()),
                extension_digit: Some(0),
                quantity: Some(1),
                sscc: None,
            },
            &expected_edge_node_id,
        )
        .expect_err("direct SQLite write without Raft apply_guard must be rejected");
    assert!(
        bypass_err.to_string().contains("Raft"),
        "expected Raft bypass rejection, got: {bypass_err}"
    );

    // Start LanLeaderProxy tracking both Edge voters' leadership streams.
    let proxy = LanLeaderProxy::start(
        LanLeaderProxyConfig {
            bind_addr: loopback_ephemeral(),
            ..Default::default()
        },
        vec![
            leader_node.ha().subscribe_leadership(),
            survivor.ha().subscribe_leadership(),
        ],
    )
    .await
    .expect("start LanLeaderProxy");

    // 1. Send real HTTP POST /api/v1/sscc/allocate through LanLeaderProxy.
    let (st, sscc_body) = http_post_json_bearer(
        proxy.local_addr(),
        "/api/v1/sscc/allocate",
        &raw_api_key,
        &[],
        &serde_json::json!({
            "pool_id": "sscc-default",
            "company_prefix": "3760123",
            "extension_digit": 0,
            "quantity": 3
        }),
    )
    .await;
    assert_eq!(st, 200, "SSCC allocate failed: {sscc_body}");
    let sscc_val: serde_json::Value = serde_json::from_str(&sscc_body).expect("parse SSCC");
    assert_eq!(sscc_val["ssccs"].as_array().expect("ssccs").len(), 3);

    // 2. Send real HTTP POST /api/v1/print through LanLeaderProxy.
    let (st, print_body) = http_post_json_bearer(
        proxy.local_addr(),
        "/api/v1/print",
        &raw_api_key,
        &[("Idempotency-Key", "http-raft-job-001")],
        &serde_json::json!({
            "pool_id": "pool-pack",
            "raw_payload": "^XA^FO50,50^FDHA-RAFT-OK^FS^XZ",
            "quantity": 1
        }),
    )
    .await;
    assert_eq!(st, 201, "POST /api/v1/print failed: {print_body}");
    let print_val: serde_json::Value = serde_json::from_str(&print_body).expect("parse print");
    assert_eq!(print_val["status"].as_str(), Some("COMPLETED"));
    assert!(print_val["ledger_ref"].as_str().is_some());

    // 3. Crash the Raft leader and wait for the survivor to take over.
    // This test proves that HTTP writes replicate and survive a leader crash. The
    // `< 500 ms` failover SLA is enforced by the dedicated latency tests (the WAN-cut
    // failover test in this file and `zetik-edge-ha/tests/ha_cluster.rs`); asserting it
    // here as well made this end-to-end test fail whenever CI load delayed Raft timers.
    // `shutdown` stops Raft first, then the HTTP server, Hub sync and store, so the
    // promotion is awaited concurrently to log crash-to-promotion latency only.
    let failover_start = std::time::Instant::now();
    let ((), (promoted, failover_elapsed)) = tokio::join!(leader_node.shutdown(), async {
        let promoted = survivor
            .ha()
            .wait_until_leader(Duration::from_secs(5))
            .await;
        (promoted, failover_start.elapsed())
    });
    let promoted = promoted.expect("surviving Edge voter must take leadership after the crash");
    eprintln!(
        "[HA HTTP e2e] crash-to-promotion latency: {} ms",
        failover_elapsed.as_millis()
    );
    assert_eq!(promoted.leader_id, Some(survivor.ha().node_id()));

    // 4. Verify HTTP-submitted job, SSCC serial cursor, and print_ledger chain on survivor.
    let survivor_store = survivor.store().expect("survivor store");
    let report = survivor_store
        .verify_ledger(Some(&verifying_key))
        .expect("verify survivor ledger chain");
    assert!(
        report.total_entries >= 2,
        "survivor must hold replicated ledger entries, got {}",
        report.total_entries
    );

    // Next SSCC allocation on the promoted leader continues at 1003 (no duplicate serials!).
    let (st, post_failover_body) = http_post_json_bearer(
        proxy.local_addr(),
        "/api/v1/sscc/allocate",
        &raw_api_key,
        &[],
        &serde_json::json!({
            "pool_id": "sscc-default",
            "company_prefix": "3760123",
            "extension_digit": 0,
            "quantity": 1
        }),
    )
    .await;
    assert_eq!(
        st, 200,
        "post-failover SSCC allocate failed: {post_failover_body}"
    );
    let post_failover_val: serde_json::Value =
        serde_json::from_str(&post_failover_body).expect("parse post-failover SSCC");
    assert_ne!(
        post_failover_val["ssccs"][0], sscc_val["ssccs"][0],
        "post-failover serial must advance monotonically without reuse"
    );

    proxy.shutdown().await;
    survivor.shutdown().await;
    w3.shutdown().await;
    vprinter.shutdown().await;
    drop(tmp_dir);
}
