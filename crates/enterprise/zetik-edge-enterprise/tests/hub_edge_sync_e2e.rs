//! End-to-end Hub-to-Edge bidirectional gRPC sync, PQC mTLS 1.3, CNSA 2.0, Range Leases,
//! standalone pool migration, and WAN-cut offline `VirtualPrinter` catch-up tests.

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "integration tests assert multi-step E2E flows with expect"
)]

use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Once, RwLock};
use std::time::{Duration, Instant};

use serde_json::json;
use tokio::sync::{broadcast, watch};
use tokio_postgres::NoTls;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};
use zetik_compliance::{ApprovalDecision, ApprovalManifest};
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    CreatePrinterEndpointInput, CreatePrinterPoolInput, EdgePrintRequest, EdgeServer,
    EdgeServerConfig, EdgeStore, EdgeStoreConfig, LifecycleState as EdgeLifecycleState,
    ManualClock, SsccAllocateRequest,
};
use zetik_edge_enterprise::{
    DEFAULT_RENEWAL_WINDOW_SECS, EdgeCredentials, EnrollOptions, EnterpriseEntitlementProvider,
    EnterpriseMutationHook, EnterpriseSerialPoolPolicy, HubSyncConfig, HubSyncHandle,
    HubSyncSession, OperatorAlert, SyncSessionState, SyncStatusSnapshot,
    compute_standalone_high_water_mark, enroll_edge_node,
};
use zetik_hub::{
    AllocateSerialLeaseRequest, AuthenticatedPrincipal, CreateFragmentCommitRequest,
    CreateFragmentRequest, CreateSerialPoolRequest, CreateSiteRequest, CreateTemplateCommitRequest,
    CreateTemplateRequest, CreateTenantRequest, HubConfig, HubGrpcSyncConfig, HubGrpcSyncHandle,
    HubGrpcSyncServer, HubServer, HubServerHandle, HubStore, MAX_GRPC_SYNC_MESSAGE_BYTES,
    MintEnrollmentTokenRequest, PgTlsMode, RevokeEdgeNodeRequest, S3WormClient, S3WormConfig,
    S3WormFakeHandle, SerialScheme,
};
use zetik_spool::{PayloadFormat, PoolRole, VirtualPrinter, VirtualPrinterConfig};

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
        let db_name = format!("zetik_sync_e2e_{suffix}");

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
    four_eyes::author_principal("usr_e2e_admin", "e2e-admin")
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
    async fn start(grpc_cfg: HubGrpcSyncConfig) -> Self {
        let db = EphemeralDb::create().await;
        let mut cfg = HubConfig::new(&db.db_url);
        cfg.pg_tls_mode = PgTlsMode::Disable;
        cfg.bind_addr = loopback_ephemeral();
        cfg.ca_master_key = Some([0x31_u8; 32]);

        let store = HubStore::connect(&cfg).await.expect("connect HubStore");
        let http = HubServer::bind(&cfg, store.clone())
            .await
            .expect("bind HubServer");
        let grpc = HubGrpcSyncServer::bind(loopback_ephemeral(), store.clone(), grpc_cfg)
            .await
            .expect("bind HubGrpcSyncServer");

        let actor = admin_actor();
        let tenant = store
            .create_tenant(
                &actor,
                &CreateTenantRequest {
                    slug: "acme-pharma".to_owned(),
                    name: "ACME Pharma".to_owned(),
                },
            )
            .await
            .expect("create tenant");
        let site = store
            .create_site(
                &actor,
                &tenant.id,
                &CreateSiteRequest {
                    slug: "plant-lyon".to_owned(),
                    name: "Plant Lyon".to_owned(),
                    timezone: Some("Europe/Paris".to_owned()),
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

    fn http_url(&self) -> String {
        format!("http://{}", self.http.local_addr())
    }

    fn grpc_addr(&self) -> SocketAddr {
        self.grpc
            .as_ref()
            .expect("gRPC server running")
            .local_addr()
    }

    fn hub_kem_ek(&self) -> Vec<u8> {
        self.grpc
            .as_ref()
            .expect("gRPC server running")
            .hub_kem_ek_bytes()
            .to_vec()
    }

    async fn enroll_edge(&self, root: &Path, creds_file: &Path, hostname: &str) -> EdgeCredentials {
        let actor = admin_actor();
        let issued = self
            .store
            .mint_enrollment_token(
                &actor,
                &MintEnrollmentTokenRequest {
                    tenant_id: self.tenant_id.clone(),
                    site_id: self.site_id.clone(),
                    line_id: None,
                    ttl_secs: Some(300),
                },
            )
            .await
            .expect("mint enrollment token");

        let creds = enroll_edge_node(&EnrollOptions {
            hub_http_url: self.http_url(),
            enrollment_token: issued.token.clone(),
            hostname: hostname.to_owned(),
            display_name: format!("Edge {hostname}"),
        })
        .await
        .expect("enroll edge node");

        creds
            .save_confined(root, creds_file)
            .expect("save edge credentials");
        creds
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

async fn wait_for_status<F>(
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
            "timed out waiting for status `{label}`; last status: {current:?}"
        );
        let changed = tokio::time::timeout(remaining, rx.changed()).await;
        assert!(
            changed.is_ok(),
            "timed out waiting for watch change `{label}`; last status: {:?}",
            *rx.borrow()
        );
    }
}

async fn wait_for_alert<F>(
    rx: &mut broadcast::Receiver<OperatorAlert>,
    predicate: F,
    label: &str,
) -> OperatorAlert
where
    F: Fn(&OperatorAlert) -> bool,
{
    let deadline = Instant::now() + WAIT_TIMEOUT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for alert `{label}`"
        );
        match tokio::time::timeout(remaining, rx.recv()).await {
            Ok(Ok(alert)) if predicate(&alert) => return alert,
            Ok(Ok(_) | Err(broadcast::error::RecvError::Lagged(_))) => {}
            Ok(Err(broadcast::error::RecvError::Closed)) => {
                panic!("alert channel closed while waiting for `{label}`");
            }
            Err(elapsed) => panic!("timed out waiting for alert `{label}`: {elapsed}"),
        }
    }
}

fn open_test_edge_store(
    dir: &Path,
    seed_byte: u8,
    pool_policy: EnterpriseSerialPoolPolicy,
    mutation_hook: EnterpriseMutationHook,
) -> (EdgeStore, Arc<ManualClock>) {
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[seed_byte; 64])
        .expect("derive edge signing key");
    let clock = Arc::new(ManualClock::new(1_765_000_000_000));
    let mut cfg = EdgeStoreConfig::new(dir.join("edge.db"));
    cfg.serial_pool_policy = Arc::new(pool_policy);
    cfg.mutation_hook = Arc::new(mutation_hook);
    let store = EdgeStore::open(&cfg, key, Arc::clone(&clock) as Arc<dyn zetik_edge::Clock>)
        .expect("open EdgeStore");
    (store, clock)
}

#[tokio::test]
async fn enroll_mtls_x25519mlkem768_auto_renew_and_revocation_e2e() {
    let tmp = TempDirGuard::create("zetik_e2e_enroll");
    let hub = TestHubStack::start(HubGrpcSyncConfig::default()).await;

    // 1. Mint single-use token, enroll once, verify replay is rejected.
    let actor = admin_actor();
    let issued = hub
        .store
        .mint_enrollment_token(
            &actor,
            &MintEnrollmentTokenRequest {
                tenant_id: hub.tenant_id.clone(),
                site_id: hub.site_id.clone(),
                line_id: None,
                ttl_secs: Some(300),
            },
        )
        .await
        .expect("mint token");

    let enroll_opts = EnrollOptions {
        hub_http_url: hub.http_url(),
        enrollment_token: issued.token.clone(),
        hostname: "line1-edge".to_owned(),
        display_name: "Line 1 Edge".to_owned(),
    };
    let creds = enroll_edge_node(&enroll_opts)
        .await
        .expect("initial enrollment succeeds");
    creds
        .save_confined(tmp.path(), Path::new("creds.json"))
        .expect("save confined credentials");

    // Replaying single-use Enrollment Token must fail.
    let replay_err = enroll_edge_node(&enroll_opts).await;
    assert!(replay_err.is_err(), "single-use token replay must fail");

    // 2. Start HubSyncSession and verify TLS 1.3 X25519MLKEM768 mTLS.
    let pool_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
    let mutation_hook = EnterpriseMutationHook::new();
    let mut alerts_rx = mutation_hook.subscribe_alerts();
    let (edge_store, _clock) =
        open_test_edge_store(tmp.path(), 0x11, pool_policy.clone(), mutation_hook.clone());

    let clock_override = Arc::new(RwLock::new(None::<i64>));
    let mut sync_cfg =
        HubSyncConfig::new(hub.grpc_addr(), tmp.path(), "creds.json", "cursors.json");
    sync_cfg.clock_override_unix_secs = Some(Arc::clone(&clock_override));

    let handle: HubSyncHandle =
        HubSyncSession::start(sync_cfg, edge_store, pool_policy, mutation_hook)
            .expect("start HubSyncSession");
    let mut status_rx = handle.subscribe_status();

    let connected = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Connected,
        "connected",
    )
    .await;
    assert_eq!(
        connected.negotiated_kx_group.as_deref(),
        Some("X25519MLKEM768"),
        "mTLS 1.3 must negotiate hybrid PQC X25519MLKEM768"
    );

    // 3. Advance Hub + Edge clock into the 30-day renewal window (70 days on 90-day leaf)
    //    and trigger automatic renewal over the authenticated gRPC channel.
    let advance_secs: i64 = 70 * 86_400;
    hub.store.advance_clock_secs(advance_secs);
    let renew_time =
        creds.not_after_unix - i64::try_from(DEFAULT_RENEWAL_WINDOW_SECS / 2).unwrap_or(0);
    if let Ok(mut g) = clock_override.write() {
        *g = Some(renew_time);
    }
    handle.trigger_certificate_renewal(false);

    let renewed_alert = wait_for_alert(
        &mut alerts_rx,
        |a| matches!(a, OperatorAlert::CertificateRenewed { .. }),
        "certificate renewed",
    )
    .await;
    assert!(matches!(
        renewed_alert,
        OperatorAlert::CertificateRenewed { .. }
    ));

    let post_renew = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Connected && s.renewals_completed >= 1,
        "reconnected with renewed cert",
    )
    .await;
    assert_ne!(
        post_renew.active_cert_not_after, creds.not_after,
        "renewed leaf certificate must carry a later expiration timestamp"
    );

    // 4. Revoke Edge node on Hub and assert immediate stream termination.
    hub.store
        .revoke_edge_node(
            &actor,
            &RevokeEdgeNodeRequest {
                edge_node_id: creds.edge_node_id.clone(),
                reason: "appliance decommissioned".to_owned(),
            },
        )
        .await
        .expect("revoke edge node");

    let revoked = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Revoked,
        "revoked",
    )
    .await;
    assert_eq!(revoked.state, SyncSessionState::Revoked);

    handle.stop().await;
    hub.shutdown().await;
}

#[tokio::test]
async fn cnsa_2_0_ml_kem_1024_mode_and_signed_transitive_templates_printable_e2e() {
    let tmp = TempDirGuard::create("zetik_e2e_cnsa");
    let grpc_cfg = HubGrpcSyncConfig {
        cnsa_mode_required: true,
        ..HubGrpcSyncConfig::default()
    };
    let hub = TestHubStack::start(grpc_cfg).await;
    let creds = hub
        .enroll_edge(tmp.path(), Path::new("creds.json"), "defense-edge")
        .await;

    // 1. Verify a non-CNSA client is rejected when Hub requires CNSA 2.0 mode.
    let reject_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
    let reject_hook = EnterpriseMutationHook::new();
    let (reject_store, _) =
        open_test_edge_store(tmp.path(), 0x21, reject_policy.clone(), reject_hook.clone());
    let mut plain_cfg = HubSyncConfig::new(
        hub.grpc_addr(),
        tmp.path(),
        "creds.json",
        "cursors_plain.json",
    );
    plain_cfg.cnsa_mode = false;
    let plain_handle = HubSyncSession::start(plain_cfg, reject_store, reject_policy, reject_hook)
        .expect("start plain sync");
    let mut plain_status = plain_handle.subscribe_status();
    let rejected = wait_for_status(
        &mut plain_status,
        |s| s.state == SyncSessionState::Disconnected,
        "non-CNSA rejected",
    )
    .await;
    assert_eq!(rejected.state, SyncSessionState::Disconnected);
    plain_handle.stop().await;

    // 2. Connect with CNSA 2.0 ML-KEM-1024 + AES-256-GCM payload envelopes and pin the Hub
    //    Compliance PQC Authority Key as the offline ApprovalManifest trust anchor.
    let approval_vk_bytes = hub.store.compliance_verifying_key().to_bytes();

    let pool_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
    let mutation_hook = EnterpriseMutationHook::new();
    let (edge_store, edge_clock) =
        open_test_edge_store(tmp.path(), 0x22, pool_policy.clone(), mutation_hook.clone());

    let mut cnsa_cfg = HubSyncConfig::new(
        hub.grpc_addr(),
        tmp.path(),
        "creds.json",
        "cursors_cnsa.json",
    );
    cnsa_cfg.cnsa_mode = true;
    cnsa_cfg.hub_kem_ek_bytes = Some(hub.hub_kem_ek());
    cnsa_cfg.require_approval_signature = true;
    cnsa_cfg.expected_approval_verifying_key = Some(approval_vk_bytes);

    let handle = HubSyncSession::start(cnsa_cfg, edge_store.clone(), pool_policy, mutation_hook)
        .expect("start CNSA sync");
    let mut status_rx = handle.subscribe_status();
    let connected = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Connected && s.cnsa_mode,
        "CNSA connected",
    )
    .await;
    assert_eq!(
        connected.negotiated_kx_group.as_deref(),
        Some("X25519MLKEM768")
    );

    // 3. Create transitive fragments: tpl -> frag_a -> frag_b, approve & sign with Ed25519+ML-DSA-65.
    let actor = admin_actor();
    let frag_b = hub
        .store
        .create_fragment(
            &hub.tenant_id,
            &CreateFragmentRequest {
                slug: "frag-hazard-icon".to_owned(),
                name: "Hazard Icon".to_owned(),
            },
        )
        .await
        .expect("create frag_b");
    let frag_b_commit = hub
        .store
        .create_fragment_commit(
            &actor,
            &frag_b.id,
            &CreateFragmentCommitRequest {
                parent_commit_id: None,
                ir_payload: sample_label_ir_json("HAZARD-B"),
                commit_message: Some("leaf fragment".to_owned()),
                activate: true,
            },
        )
        .await
        .expect("create frag_b commit");

    let frag_a = hub
        .store
        .create_fragment(
            &hub.tenant_id,
            &CreateFragmentRequest {
                slug: "frag-footer".to_owned(),
                name: "Footer Block".to_owned(),
            },
        )
        .await
        .expect("create frag_a");
    let parent_frag_commit = hub
        .store
        .create_fragment_commit(
            &actor,
            &frag_a.id,
            &CreateFragmentCommitRequest {
                parent_commit_id: None,
                ir_payload: sample_label_ir_json("FOOTER-A"),
                commit_message: Some("parent fragment".to_owned()),
                activate: true,
            },
        )
        .await
        .expect("create frag_a commit");

    hub.store
        .attach_fragment_dependency(&parent_frag_commit.id, &frag_b_commit.id, "hazard_leaf")
        .await
        .expect("attach frag_a -> frag_b");

    let tpl = hub
        .store
        .create_template(
            &hub.tenant_id,
            &CreateTemplateRequest {
                site_id: Some(hub.site_id.clone()),
                line_id: None,
                slug: "defense-pallet".to_owned(),
                name: "Defense Pallet Label".to_owned(),
                description: Some("CNSA 2.0 signed production label".to_owned()),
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
                ir_payload: sample_label_ir_json("DEFENSE-PALLET-PROD"),
                commit_message: Some("v1 prod".to_owned()),
            },
        )
        .await
        .expect("create template commit");

    hub.store
        .attach_template_fragment_dependency(&tpl_commit.id, &parent_frag_commit.id, "footer")
        .await
        .expect("attach tpl -> frag_a");

    let approver = four_eyes::provision_approver(&hub.store, &actor, "e2e-qa").await;
    four_eyes::approve_fragment_commit(&hub.store, &actor, &approver, &frag_b_commit.id).await;
    four_eyes::approve_fragment_commit(&hub.store, &actor, &approver, &parent_frag_commit.id).await;

    hub.store
        .transition_template_commit(&actor, &tpl_commit.id, &four_eyes::submit_request())
        .await
        .expect("transition to QA_REVIEW");

    // Pause briefly, approve (the Hub signs the ApprovalManifest), then resume to test
    // pause/resume + cursor catch-up + offline manifest verification.
    handle.pause();
    let _ = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Paused,
        "paused before approval",
    )
    .await;

    four_eyes::approve_template_commit(&hub.store, &approver, &tpl_commit.id).await;

    handle.resume();
    let synced = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Connected && s.template_cursor >= 1,
        "template synced",
    )
    .await;
    assert!(synced.template_cursor >= 1);

    // Verify template and BOTH transitive fragments are installed on Edge.
    let edge_tpl = edge_store
        .get_template(&tpl.id)
        .expect("get edge template")
        .expect("template must be installed on Edge");
    assert_eq!(edge_tpl.lifecycle_state, EdgeLifecycleState::ApprovedProd);
    assert_eq!(
        edge_tpl.active_commit_id.as_deref(),
        Some(tpl_commit.id.as_str())
    );
    assert!(
        edge_store
            .get_fragment(&frag_a.id)
            .expect("get frag_a")
            .is_some(),
        "direct fragment dependency must be installed"
    );
    assert!(
        edge_store
            .get_fragment(&frag_b.id)
            .expect("get frag_b")
            .is_some(),
        "transitive fragment dependency must be installed"
    );

    // 4. Print the synced template immediately onto a real VirtualPrinter!
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("CNSA-PRN")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn VirtualPrinter");

    edge_store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-cnsa".to_owned()),
            site_id: hub.site_id.clone(),
            name: "CNSA Pool".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create printer pool");
    edge_store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prn-cnsa".to_owned()),
            pool_id: "pool-cnsa".to_owned(),
            name: "CNSA Virtual Printer".to_owned(),
            host: printer.tcp_addr().ip().to_string(),
            port: printer.tcp_addr().port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000,
        })
        .expect("create printer endpoint");

    let srv_cfg = EdgeServerConfig {
        entitlement: Arc::new(EnterpriseEntitlementProvider),
        ..Default::default()
    };
    let edge_srv =
        EdgeServer::new(edge_store.clone(), edge_clock, srv_cfg).expect("create EdgeServer");

    let print_resp = edge_srv
        .dispatch_print(EdgePrintRequest {
            pool_id: "pool-cnsa".to_owned(),
            template_commit_id: Some(tpl_commit.id.clone()),
            idempotency_key: format!("cnsa-print-{}", creds.edge_node_id),
            variables: json!({ "lot": "L-CNSA-01" }),
            format: PayloadFormat::Zpl2,
            raw_payload: None,
            quantity: 1,
            height_um: 50_000,
            gap_um: 3_000,
            source: "REST".to_owned(),
            actor_id: "operator-1".to_owned(),
        })
        .await
        .expect("synced APPROVED_PROD template must print immediately");
    assert_eq!(print_resp.status, "COMPLETED");
    assert_eq!(
        printer.printed_count().await,
        1,
        "VirtualPrinter must receive rendered ZPL for synced template"
    );

    printer.shutdown().await;
    handle.stop().await;
    hub.shutdown().await;
}

/// Hub-side corruption applied to a freshly approved template bundle before an Edge syncs it.
#[derive(Clone, Copy, Debug)]
enum ManifestAttack {
    /// Flips one byte of the template `ApprovalManifest`.
    FlipTemplateManifestByte,
    /// Flips one byte of the Master Fragment `ApprovalManifest`.
    FlipFragmentManifestByte,
    /// Swaps the approved template IR for another payload with a matching `SHA-512`.
    AlterApprovedContent,
    /// Drops the template manifest signature while keeping the manifest.
    DropTemplateSignature,
    /// Drops the Master Fragment manifest entirely.
    DropFragmentManifest,
    /// Pins the Edge to a key that is not the Hub Compliance PQC Authority Key.
    UntrustedVerifyingKey,
    /// Replaces the template manifest with a validly signed `REJECTED` decision.
    ForgedRejectedDecision,
}

impl ManifestAttack {
    const ALL: [Self; 7] = [
        Self::FlipTemplateManifestByte,
        Self::FlipFragmentManifestByte,
        Self::AlterApprovedContent,
        Self::DropTemplateSignature,
        Self::DropFragmentManifest,
        Self::UntrustedVerifyingKey,
        Self::ForgedRejectedDecision,
    ];

    /// Substring the Edge rejection reason must contain.
    const fn expected_reason(self) -> &'static str {
        match self {
            Self::FlipTemplateManifestByte | Self::FlipFragmentManifestByte => {
                "signature verification failed"
            }
            Self::AlterApprovedContent => "ApprovalManifest content_hash",
            Self::DropTemplateSignature | Self::DropFragmentManifest => "missing",
            Self::UntrustedVerifyingKey => "trust anchor",
            Self::ForgedRejectedDecision => "decision",
        }
    }

    /// Whether the Edge pins a rogue key instead of the Hub Compliance PQC Authority Key.
    const fn pins_rogue_key(self) -> bool {
        matches!(
            self,
            Self::UntrustedVerifyingKey | Self::ForgedRejectedDecision
        )
    }
}

/// Approved template commit with one approved Master Fragment dependency.
#[expect(
    clippy::struct_field_names,
    reason = "ids mirror the Hub column names used in the tamper SQL"
)]
struct ApprovedBundle {
    template_id: String,
    template_commit_id: String,
    fragment_id: String,
    fragment_commit_id: String,
}

async fn create_approved_bundle(
    hub: &TestHubStack,
    approver: &AuthenticatedPrincipal,
    label: &str,
) -> ApprovedBundle {
    let actor = admin_actor();
    let fragment = hub
        .store
        .create_fragment(
            &hub.tenant_id,
            &CreateFragmentRequest {
                slug: format!("frag-{label}"),
                name: format!("Fragment {label}"),
            },
        )
        .await
        .expect("create fragment");
    let fragment_commit = hub
        .store
        .create_fragment_commit(
            &actor,
            &fragment.id,
            &CreateFragmentCommitRequest {
                parent_commit_id: None,
                ir_payload: sample_label_ir_json(&format!("FRAG-{label}")),
                commit_message: Some("fragment".to_owned()),
                activate: true,
            },
        )
        .await
        .expect("create fragment commit");
    let template = hub
        .store
        .create_template(
            &hub.tenant_id,
            &CreateTemplateRequest {
                site_id: Some(hub.site_id.clone()),
                line_id: None,
                slug: format!("tpl-{label}"),
                name: format!("Template {label}"),
                description: None,
            },
        )
        .await
        .expect("create template");
    let template_commit = hub
        .store
        .create_template_commit(
            &actor,
            &template.id,
            &CreateTemplateCommitRequest {
                parent_commit_id: None,
                ir_payload: sample_label_ir_json(&format!("TPL-{label}")),
                commit_message: Some("prod".to_owned()),
            },
        )
        .await
        .expect("create template commit");
    hub.store
        .attach_template_fragment_dependency(&template_commit.id, &fragment_commit.id, "block")
        .await
        .expect("attach template -> fragment");
    four_eyes::approve_fragment_commit(&hub.store, &actor, approver, &fragment_commit.id).await;
    four_eyes::release_template_commit(&hub.store, &actor, approver, &template_commit.id).await;
    ApprovedBundle {
        template_id: template.id,
        template_commit_id: template_commit.id,
        fragment_id: fragment.id,
        fragment_commit_id: fragment_commit.id,
    }
}

async fn connect_hub_db(hub: &TestHubStack) -> tokio_postgres::Client {
    let (client, conn) = tokio_postgres::connect(&hub.db.db_url, NoTls)
        .await
        .expect("connect to Hub test database");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    client
}

/// Applies `attack` to the Hub rows backing `bundle`.
async fn apply_manifest_attack(
    db: &tokio_postgres::Client,
    bundle: &ApprovedBundle,
    attack: ManifestAttack,
    rogue_key: &CompositeSigningKey,
) {
    const FLIP_BYTE: &str = "UPDATE compliance_approvals
         SET manifest_bytes = set_byte(manifest_bytes, 40, get_byte(manifest_bytes, 40) # 1)";
    let affected = match attack {
        ManifestAttack::FlipTemplateManifestByte => db
            .execute(
                &format!("{FLIP_BYTE} WHERE template_commit_id = $1"),
                &[&bundle.template_commit_id],
            )
            .await
            .expect("flip template manifest byte"),
        ManifestAttack::FlipFragmentManifestByte => db
            .execute(
                &format!("{FLIP_BYTE} WHERE fragment_commit_id = $1"),
                &[&bundle.fragment_commit_id],
            )
            .await
            .expect("flip fragment manifest byte"),
        ManifestAttack::AlterApprovedContent => db
            .execute(
                "UPDATE template_commits
                 SET ir_payload = convert_to($2, 'UTF8'),
                     content_hash = sha512(convert_to($2, 'UTF8'))
                 WHERE id = $1",
                &[
                    &bundle.template_commit_id,
                    &sample_label_ir_json("SWAPPED-AFTER-APPROVAL"),
                ],
            )
            .await
            .expect("swap approved template IR"),
        ManifestAttack::DropTemplateSignature => db
            .execute(
                "UPDATE compliance_approvals SET manifest_signature = NULL
                 WHERE template_commit_id = $1",
                &[&bundle.template_commit_id],
            )
            .await
            .expect("drop template manifest signature"),
        ManifestAttack::DropFragmentManifest => db
            .execute(
                "UPDATE compliance_approvals
                 SET manifest_bytes = NULL, manifest_signature = NULL
                 WHERE fragment_commit_id = $1",
                &[&bundle.fragment_commit_id],
            )
            .await
            .expect("drop fragment manifest"),
        ManifestAttack::UntrustedVerifyingKey => 1,
        ManifestAttack::ForgedRejectedDecision => {
            forge_rejected_template_manifest(db, bundle, rogue_key).await
        }
    };
    assert_eq!(affected, 1, "attack {attack:?} must touch exactly one row");
}

/// Re-signs the template manifest as `REJECTED` under a rogue key registered on the Hub.
async fn forge_rejected_template_manifest(
    db: &tokio_postgres::Client,
    bundle: &ApprovedBundle,
    rogue_key: &CompositeSigningKey,
) -> u64 {
    const ROGUE_KEY_ID: &str = "ckey_rogue_e2e";
    let row = db
        .query_one(
            "SELECT manifest_bytes FROM compliance_approvals WHERE template_commit_id = $1",
            &[&bundle.template_commit_id],
        )
        .await
        .expect("read template manifest");
    let mut manifest = ApprovalManifest::from_canonical_bytes(&row.get::<_, Vec<u8>>(0))
        .expect("parse stored template manifest");
    manifest.decision = ApprovalDecision::Rejected;
    ROGUE_KEY_ID.clone_into(&mut manifest.key_id);
    let signed = manifest.sign(rogue_key).expect("sign rejected manifest");

    db.execute(
        "INSERT INTO hub_compliance_keys
             (key_id, suite_id, seed_nonce, seed_ciphertext, verifying_key, status, created_at)
         VALUES ($1, $2, $3, $4, $5, 'RETIRED', '2026-01-01T00:00:00Z')",
        &[
            &ROGUE_KEY_ID,
            &i32::from(rogue_key.suite().as_byte()),
            &vec![0_u8; 12],
            &vec![0_u8; 1],
            &rogue_key.verifying_key().to_bytes(),
        ],
    )
    .await
    .expect("register rogue compliance key");
    db.execute(
        "UPDATE compliance_approvals
         SET key_id = $2, manifest_bytes = $3, manifest_signature = $4
         WHERE template_commit_id = $1",
        &[
            &bundle.template_commit_id,
            &ROGUE_KEY_ID,
            &signed.manifest_bytes().to_vec(),
            &signed.signature().to_bytes(),
        ],
    )
    .await
    .expect("store forged rejected manifest")
}

#[tokio::test]
async fn required_manifest_verification_without_pinned_hub_key_refuses_to_start() {
    let tmp = TempDirGuard::create("zetik_e2e_unpinned");
    let pool_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
    let mutation_hook = EnterpriseMutationHook::new();
    let (edge_store, _) =
        open_test_edge_store(tmp.path(), 0x42, pool_policy.clone(), mutation_hook.clone());
    let mut cfg = HubSyncConfig::new(
        loopback_ephemeral(),
        tmp.path(),
        "creds.json",
        "cursors.json",
    );
    cfg.require_approval_signature = true;
    cfg.expected_approval_verifying_key = None;

    let started = HubSyncSession::start(cfg, edge_store, pool_policy, mutation_hook);
    let Err(err) = started else {
        panic!("unpinned trust anchor must be refused");
    };
    assert!(
        err.to_string().contains("expected_approval_verifying_key"),
        "unexpected error: {err}"
    );
}

#[tokio::test]
async fn tampered_or_untrusted_approval_manifests_are_rejected_before_activation_e2e() {
    let tmp = TempDirGuard::create("zetik_e2e_manifest_attacks");
    let hub = TestHubStack::start(HubGrpcSyncConfig::default()).await;
    let _creds = hub
        .enroll_edge(tmp.path(), Path::new("creds.json"), "attack-edge")
        .await;
    let actor = admin_actor();
    let approver = four_eyes::provision_approver(&hub.store, &actor, "attack-qa").await;
    let db = connect_hub_db(&hub).await;
    let hub_vk = hub.store.compliance_verifying_key().to_bytes();
    let rogue_key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x99; 64])
        .expect("derive rogue approval key");

    for (idx, attack) in ManifestAttack::ALL.into_iter().enumerate() {
        let label = format!("attack-{idx}");
        let bundle = create_approved_bundle(&hub, &approver, &label).await;
        apply_manifest_attack(&db, &bundle, attack, &rogue_key).await;

        let case_dir = tmp.path().join(&label);
        std::fs::create_dir_all(&case_dir).expect("create case dir");
        let pool_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
        let mutation_hook = EnterpriseMutationHook::new();
        let mut alerts_rx = mutation_hook.subscribe_alerts();
        let (edge_store, _) =
            open_test_edge_store(&case_dir, 0x40, pool_policy.clone(), mutation_hook.clone());
        let mut cfg = HubSyncConfig::new(
            hub.grpc_addr(),
            tmp.path(),
            "creds.json",
            format!("cursors_{label}.json"),
        );
        cfg.require_approval_signature = true;
        cfg.expected_approval_verifying_key = Some(if attack.pins_rogue_key() {
            rogue_key.verifying_key().to_bytes()
        } else {
            hub_vk.clone()
        });
        let handle = HubSyncSession::start(cfg, edge_store.clone(), pool_policy, mutation_hook)
            .expect("start Edge sync");

        let alert = wait_for_alert(
            &mut alerts_rx,
            |a| {
                matches!(a, OperatorAlert::WanDisconnected { reason }
                    if reason.contains(attack.expected_reason()))
            },
            &format!("{attack:?} rejected"),
        )
        .await;
        assert!(matches!(alert, OperatorAlert::WanDisconnected { .. }));
        assert_eq!(
            handle.status().template_cursor,
            0,
            "{attack:?}: rejected bundle must not advance the template cursor"
        );
        assert!(
            edge_store
                .get_template(&bundle.template_id)
                .expect("query Edge template")
                .is_none(),
            "{attack:?}: template must not be installed"
        );
        assert!(
            edge_store
                .get_fragment(&bundle.fragment_id)
                .expect("query Edge fragment")
                .is_none(),
            "{attack:?}: fragment must not be installed"
        );
        handle.stop().await;

        db.execute(
            "DELETE FROM template_sync_log WHERE template_id = $1",
            &[&bundle.template_id],
        )
        .await
        .expect("drop poisoned bundle from the sync log");
    }

    // Control: an untouched approved bundle still verifies and activates on a fresh Edge.
    let clean = create_approved_bundle(&hub, &approver, "clean").await;
    let pool_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
    let mutation_hook = EnterpriseMutationHook::new();
    let clean_dir = tmp.path().join("clean");
    std::fs::create_dir_all(&clean_dir).expect("create clean dir");
    let (edge_store, _) =
        open_test_edge_store(&clean_dir, 0x41, pool_policy.clone(), mutation_hook.clone());
    let mut cfg = HubSyncConfig::new(hub.grpc_addr(), tmp.path(), "creds.json", "cursors_ok.json");
    cfg.require_approval_signature = true;
    cfg.expected_approval_verifying_key = Some(hub_vk);
    let handle = HubSyncSession::start(cfg, edge_store.clone(), pool_policy, mutation_hook)
        .expect("start clean Edge sync");
    let mut status_rx = handle.subscribe_status();
    let _ = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Connected && s.template_cursor >= 1,
        "clean bundle synced",
    )
    .await;
    let installed = edge_store
        .get_template(&clean.template_id)
        .expect("query clean template")
        .expect("clean template installed");
    assert_eq!(
        installed.active_commit_id.as_deref(),
        Some(clean.template_commit_id.as_str())
    );
    assert!(
        edge_store
            .get_fragment(&clean.fragment_id)
            .expect("query clean fragment")
            .is_some(),
        "clean fragment installed"
    );

    handle.stop().await;
    hub.shutdown().await;
}

/// Commit ids named by "no Hub trust anchor is pinned" WARN events, across this test binary.
static UNPINNED_ANCHOR_WARNINGS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static INSTALL_WARN_SUBSCRIBER: Once = Once::new();

/// Global subscriber that records unpinned-anchor warnings raised by Edge sync tasks.
struct UnpinnedAnchorWarnings;

#[derive(Default)]
struct WarnFields {
    message: String,
    commit_id: String,
}

impl Visit for WarnFields {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "commit_id" {
            value.clone_into(&mut self.commit_id);
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        }
    }
}

impl Subscriber for UnpinnedAnchorWarnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == Level::WARN
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut fields = WarnFields::default();
        event.record(&mut fields);
        if fields.message.contains("no Hub trust anchor is pinned") {
            UNPINNED_ANCHOR_WARNINGS
                .lock()
                .expect("warning log lock")
                .push(fields.commit_id);
        }
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

fn unpinned_anchor_warnings() -> Vec<String> {
    UNPINNED_ANCHOR_WARNINGS
        .lock()
        .expect("warning log lock")
        .clone()
}

/// Starts an unrequired-signature Edge sync session in `root/label`, pinning `pinned_key` if set.
fn start_edge_sync(
    hub: &TestHubStack,
    root: &Path,
    label: &str,
    seed_byte: u8,
    pinned_key: Option<Vec<u8>>,
) -> (HubSyncHandle, EdgeStore) {
    let dir = root.join(label);
    std::fs::create_dir_all(&dir).expect("create Edge dir");
    let pool_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
    let mutation_hook = EnterpriseMutationHook::new();
    let (edge_store, _) =
        open_test_edge_store(&dir, seed_byte, pool_policy.clone(), mutation_hook.clone());
    let mut cfg = HubSyncConfig::new(
        hub.grpc_addr(),
        root,
        "creds.json",
        format!("cursors_{label}.json"),
    );
    cfg.require_approval_signature = false;
    cfg.expected_approval_verifying_key = pinned_key;
    let handle = HubSyncSession::start(cfg, edge_store.clone(), pool_policy, mutation_hook)
        .expect("start Edge sync");
    (handle, edge_store)
}

#[tokio::test]
async fn unpinned_approval_key_warns_for_every_verified_commit_e2e() {
    INSTALL_WARN_SUBSCRIBER.call_once(|| {
        tracing::subscriber::set_global_default(UnpinnedAnchorWarnings)
            .expect("install the global tracing subscriber");
    });
    let tmp = TempDirGuard::create("zetik_e2e_unpinned_warn");
    let hub = TestHubStack::start(HubGrpcSyncConfig::default()).await;
    let _creds = hub
        .enroll_edge(tmp.path(), Path::new("creds.json"), "unpinned-edge")
        .await;
    let actor = admin_actor();
    let approver = four_eyes::provision_approver(&hub.store, &actor, "unpinned-qa").await;
    let hub_vk = hub.store.compliance_verifying_key().to_bytes();

    // Without a pinned key the Edge checks the signature against the bundle's own key: the
    // commit installs, but each verified commit is flagged.
    let unpinned = create_approved_bundle(&hub, &approver, "unpinned").await;
    let (handle, edge_store) = start_edge_sync(&hub, tmp.path(), "unpinned", 0x45, None);
    let mut status_rx = handle.subscribe_status();
    let _ = wait_for_status(
        &mut status_rx,
        |s| s.template_cursor >= 1,
        "unpinned bundle synced",
    )
    .await;
    handle.stop().await;
    assert!(
        edge_store
            .get_template(&unpinned.template_id)
            .expect("query Edge template")
            .is_some(),
        "the unpinned Edge still installs the approved template"
    );
    let warned = unpinned_anchor_warnings();
    for commit_id in [&unpinned.template_commit_id, &unpinned.fragment_commit_id] {
        assert!(
            warned.contains(commit_id),
            "no unpinned-anchor warning for `{commit_id}`: {warned:?}"
        );
    }

    // With the Hub key pinned, verifying the next bundle raises no such warning.
    let pinned = create_approved_bundle(&hub, &approver, "pinned").await;
    let (handle, _) = start_edge_sync(&hub, tmp.path(), "pinned", 0x46, Some(hub_vk));
    let mut status_rx = handle.subscribe_status();
    let _ = wait_for_status(
        &mut status_rx,
        |s| s.template_cursor >= 2,
        "pinned bundles synced",
    )
    .await;
    handle.stop().await;
    let warned = unpinned_anchor_warnings();
    for commit_id in [&pinned.template_commit_id, &pinned.fragment_commit_id] {
        assert!(
            !warned.contains(commit_id),
            "pinned Edge warned for `{commit_id}`"
        );
    }

    hub.shutdown().await;
}

#[tokio::test]
async fn range_lease_70pct_prefetch_and_strict_offline_exhaustion_block_e2e() {
    let tmp = TempDirGuard::create("zetik_e2e_leases");
    let mut hub = TestHubStack::start(HubGrpcSyncConfig::default()).await;
    let creds = hub
        .enroll_edge(tmp.path(), Path::new("creds.json"), "lease-edge")
        .await;

    let actor = admin_actor();
    let pool = hub
        .store
        .create_serial_pool(
            &actor,
            &hub.tenant_id,
            &CreateSerialPoolRequest {
                site_id: Some(hub.site_id.clone()),
                name: "sscc-line-1".to_owned(),
                scheme: SerialScheme::Sscc18,
                prefix: Some("0614141".to_owned()),
                min_value: Some(1),
                max_value: 10_000,
                step: Some(1),
                default_slice_size: Some(10),
                watermark_pct: Some(70),
                low_watermark: Some(5),
            },
        )
        .await
        .expect("create serial pool");

    // Allocate initial slice [1..=10].
    let initial_lease = hub
        .store
        .allocate_serial_lease(
            &actor,
            &pool.id,
            &AllocateSerialLeaseRequest {
                edge_node_id: creds.edge_node_id.clone(),
                slice_size: Some(10),
                advisory_ttl_secs: None,
            },
        )
        .await
        .expect("allocate initial lease");
    assert_eq!(
        (initial_lease.range_start, initial_lease.range_end),
        (1, 10)
    );

    let pool_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
    let mutation_hook = EnterpriseMutationHook::new();
    let mut alerts_rx = mutation_hook.subscribe_alerts();
    let (edge_store, _) =
        open_test_edge_store(tmp.path(), 0x33, pool_policy.clone(), mutation_hook.clone());

    let sync_cfg = HubSyncConfig::new(hub.grpc_addr(), tmp.path(), "creds.json", "cursors.json");
    let handle = HubSyncSession::start(sync_cfg, edge_store.clone(), pool_policy, mutation_hook)
        .expect("start sync");
    let mut status_rx = handle.subscribe_status();

    // Wait for initial lease to sync.
    let _ = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Connected && s.lease_cursor >= 1,
        "initial lease synced",
    )
    .await;

    // Consume 7 of 10 serials (70% watermark) -> must emit low-watermark alert and async pre-fetch standby [11..=20]!
    let mut issued_ssccs = Vec::new();
    for _ in 0..7 {
        let alloc = edge_store
            .allocate_sscc(
                &SsccAllocateRequest {
                    pool_id: Some(pool.id.clone()),
                    extension_digit: Some(0),
                    company_prefix: Some("0614141".to_owned()),
                    quantity: Some(1),
                    sscc: None,
                },
                &creds.edge_node_id,
            )
            .expect("allocate serial within initial slice");
        issued_ssccs.push(alloc.sscc);
    }

    let lw_alert = wait_for_alert(
        &mut alerts_rx,
        |a| matches!(a, OperatorAlert::SerialPoolLowWatermark { .. }),
        "70% low watermark alert",
    )
    .await;
    assert!(matches!(
        lw_alert,
        OperatorAlert::SerialPoolLowWatermark {
            watermark_pct: 70,
            ..
        }
    ));

    // Wait for standby slice [11..=20] to arrive via async pre-fetch.
    let _ = wait_for_status(
        &mut status_rx,
        |s| s.lease_cursor >= 2,
        "standby lease pre-fetched",
    )
    .await;

    let leases = edge_store
        .list_serial_leases(&pool.id)
        .expect("list edge leases");
    assert_eq!(
        leases.len(),
        2,
        "initial + standby slices must be installed"
    );
    assert_eq!((leases[1].range_start, leases[1].range_end), (11, 20));

    // Simulate WAN cut by shutting down Hub gRPC server.
    if let Some(grpc) = hub.grpc.take() {
        grpc.shutdown().await;
    }
    let _ = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Disconnected,
        "WAN disconnected",
    )
    .await;

    // Consume remaining 13 serials (8..=20) offline with zero duplicates.
    for _ in 0..13 {
        let alloc = edge_store
            .allocate_sscc(
                &SsccAllocateRequest {
                    pool_id: Some(pool.id.clone()),
                    extension_digit: Some(0),
                    company_prefix: Some("0614141".to_owned()),
                    quantity: Some(1),
                    sscc: None,
                },
                &creds.edge_node_id,
            )
            .expect("allocate offline serial from remaining + standby slice");
        issued_ssccs.push(alloc.sscc);
    }
    assert_eq!(issued_ssccs.len(), 20);
    let unique: std::collections::BTreeSet<&String> = issued_ssccs.iter().collect();
    assert_eq!(unique.len(), 20, "all 20 serials must be strictly unique");

    // Serial #21 offline MUST be strictly blocked (no local self-allocation!).
    let blocked = edge_store.allocate_sscc(
        &SsccAllocateRequest {
            pool_id: Some(pool.id.clone()),
            extension_digit: Some(0),
            company_prefix: Some("0614141".to_owned()),
            quantity: Some(1),
            sscc: None,
        },
        &creds.edge_node_id,
    );
    assert!(
        blocked.is_err(),
        "Hub-managed pool must strictly block printing when offline slices are exhausted"
    );

    let exhausted_alert = wait_for_alert(
        &mut alerts_rx,
        |a| matches!(a, OperatorAlert::SerialPoolExhausted { .. }),
        "exhaustion operator alert",
    )
    .await;
    assert!(matches!(
        exhausted_alert,
        OperatorAlert::SerialPoolExhausted { .. }
    ));

    handle.stop().await;
    hub.shutdown().await;
}

#[tokio::test]
async fn standalone_pool_migration_transfers_high_water_mark_with_zero_overlap_e2e() {
    let tmp = TempDirGuard::create("zetik_e2e_migrate");
    let hub = TestHubStack::start(HubGrpcSyncConfig::default()).await;
    let creds = hub
        .enroll_edge(tmp.path(), Path::new("creds.json"), "legacy-standalone")
        .await;

    let actor = admin_actor();
    let hub_pool = hub
        .store
        .create_serial_pool(
            &actor,
            &hub.tenant_id,
            &CreateSerialPoolRequest {
                site_id: Some(hub.site_id.clone()),
                name: "migrated-sscc".to_owned(),
                scheme: SerialScheme::Sscc18,
                prefix: Some("0614141".to_owned()),
                min_value: Some(1),
                max_value: 100_000,
                step: Some(1),
                default_slice_size: Some(25),
                watermark_pct: Some(70),
                low_watermark: Some(5),
            },
        )
        .await
        .expect("create Hub serial pool");

    // 1. Pre-populate standalone Edge pool locally with 15 allocated serials.
    let pool_policy = EnterpriseSerialPoolPolicy::selective(Vec::<String>::new());
    let mutation_hook = EnterpriseMutationHook::new();
    let (edge_store, _) =
        open_test_edge_store(tmp.path(), 0x44, pool_policy.clone(), mutation_hook.clone());

    let mut standalone_ssccs = std::collections::BTreeSet::new();
    for _ in 0..15 {
        let alloc = edge_store
            .allocate_sscc(
                &SsccAllocateRequest {
                    pool_id: Some(hub_pool.id.clone()),
                    extension_digit: Some(0),
                    company_prefix: Some("0614141".to_owned()),
                    quantity: Some(1),
                    sscc: None,
                },
                "standalone-op",
            )
            .expect("allocate standalone serial");
        standalone_ssccs.insert(alloc.sscc);
    }
    assert_eq!(standalone_ssccs.len(), 15);

    let hwm = compute_standalone_high_water_mark(&edge_store, &hub_pool.id)
        .expect("compute standalone high-water mark");
    assert_eq!(hwm, 15, "high-water mark must equal 15");

    let sync_cfg = HubSyncConfig::new(hub.grpc_addr(), tmp.path(), "creds.json", "cursors.json");
    let handle = HubSyncSession::start(sync_cfg, edge_store.clone(), pool_policy, mutation_hook)
        .expect("start sync");
    let mut status_rx = handle.subscribe_status();
    let _ = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Connected,
        "connected for migration",
    )
    .await;

    // 2. Execute explicit standalone-to-Hub migration handshake.
    handle.migrate_standalone_pool(&hub_pool.id, hwm, Some(20));

    let _ = wait_for_status(
        &mut status_rx,
        |s| s.lease_cursor >= 1,
        "migration initial lease installed",
    )
    .await;

    // Verify Hub issued initial slice starting strictly above 15 (16..=35).
    let hub_leases = hub
        .store
        .list_serial_leases(&hub_pool.id, None)
        .await
        .expect("list Hub leases");
    assert_eq!(hub_leases.len(), 1);
    assert!(
        hub_leases[0].range_start > hwm,
        "first Hub slice ({}) must start strictly above standalone HWM ({hwm})",
        hub_leases[0].range_start
    );
    assert_eq!(
        (hub_leases[0].range_start, hub_leases[0].range_end),
        (16, 35)
    );

    // Verify Edge installed the Hub-managed slice with zero overlap and next allocated serial is 16.
    let edge_leases = edge_store
        .list_serial_leases(&hub_pool.id)
        .expect("list Edge leases");
    assert!(
        edge_leases
            .iter()
            .any(|l| l.range_start == 16 && l.range_end == 35),
        "Edge must have the migrated Hub slice [16..=35]"
    );
    let post_mig = edge_store
        .allocate_sscc(
            &SsccAllocateRequest {
                pool_id: Some(hub_pool.id.clone()),
                extension_digit: Some(0),
                company_prefix: Some("0614141".to_owned()),
                quantity: Some(1),
                sscc: None,
            },
            &creds.edge_node_id,
        )
        .expect("allocate first Hub-managed serial after migration");
    assert!(
        !standalone_ssccs.contains(&post_mig.sscc),
        "post-migration serial must never overlap any standalone serial"
    );

    handle.stop().await;
    hub.shutdown().await;
}

#[tokio::test]
async fn wan_cut_offline_virtual_printer_cursor_catchup_and_s3_worm_e2e() {
    let tmp = TempDirGuard::create("zetik_e2e_wancut");
    let mut hub = TestHubStack::start(HubGrpcSyncConfig::default()).await;
    let grpc_addr = hub.grpc_addr();
    let creds = hub
        .enroll_edge(tmp.path(), Path::new("creds.json"), "wancut-edge")
        .await;

    let actor = admin_actor();
    let tpl = hub
        .store
        .create_template(
            &hub.tenant_id,
            &CreateTemplateRequest {
                site_id: Some(hub.site_id.clone()),
                line_id: None,
                slug: "shipping-box".to_owned(),
                name: "Shipping Box".to_owned(),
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
                ir_payload: sample_label_ir_json("SHIPPING-BOX-WANCUT"),
                commit_message: Some("prod".to_owned()),
            },
        )
        .await
        .expect("create commit");
    let approver = four_eyes::provision_approver(&hub.store, &actor, "wancut-qa").await;
    four_eyes::release_template_commit(&hub.store, &actor, &approver, &tpl_commit.id).await;

    let serial_pool = hub
        .store
        .create_serial_pool(
            &actor,
            &hub.tenant_id,
            &CreateSerialPoolRequest {
                site_id: Some(hub.site_id.clone()),
                name: "sscc-wancut".to_owned(),
                scheme: SerialScheme::Sscc18,
                prefix: Some("0614141".to_owned()),
                min_value: Some(1),
                max_value: 100_000,
                step: Some(1),
                default_slice_size: Some(50),
                watermark_pct: Some(70),
                low_watermark: Some(5),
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
                slice_size: Some(50),
                advisory_ttl_secs: None,
            },
        )
        .await
        .expect("allocate lease");

    // 1. Online bootstrap: sync template + Range Lease.
    let pool_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
    let mutation_hook = EnterpriseMutationHook::new();
    let (edge_store, edge_clock) =
        open_test_edge_store(tmp.path(), 0x55, pool_policy.clone(), mutation_hook.clone());

    let sync_cfg = HubSyncConfig::new(grpc_addr, tmp.path(), "creds.json", "cursors.json");
    let handle = HubSyncSession::start(
        sync_cfg,
        edge_store.clone(),
        pool_policy.clone(),
        mutation_hook.clone(),
    )
    .expect("start sync");
    let mut status_rx = handle.subscribe_status();
    let _ = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Connected && s.template_cursor >= 1 && s.lease_cursor >= 1,
        "initial sync complete",
    )
    .await;

    // 2. Simulate total WAN cut AND Edge sync process restart.
    handle.stop().await;
    if let Some(grpc) = hub.grpc.take() {
        grpc.shutdown().await;
    }

    // 3. Autonomous offline printing onto a real VirtualPrinter while Hub is unreachable.
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("WANCUT-PRN")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn VirtualPrinter");

    edge_store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-offline".to_owned()),
            site_id: hub.site_id.clone(),
            name: "Offline Pool".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create printer pool");
    edge_store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prn-offline".to_owned()),
            pool_id: "pool-offline".to_owned(),
            name: "Offline Virtual Printer".to_owned(),
            host: printer.tcp_addr().ip().to_string(),
            port: printer.tcp_addr().port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000,
        })
        .expect("create printer endpoint");

    let srv_cfg = EdgeServerConfig {
        entitlement: Arc::new(EnterpriseEntitlementProvider),
        ..Default::default()
    };
    let edge_srv =
        EdgeServer::new(edge_store.clone(), edge_clock, srv_cfg).expect("create EdgeServer");

    let mut offline_serials = std::collections::BTreeSet::new();
    for idx in 1..=3_u32 {
        let alloc = edge_store
            .allocate_sscc(
                &SsccAllocateRequest {
                    pool_id: Some(serial_pool.id.clone()),
                    extension_digit: Some(0),
                    company_prefix: Some("0614141".to_owned()),
                    quantity: Some(1),
                    sscc: None,
                },
                &creds.edge_node_id,
            )
            .expect("allocate offline SSCC");
        assert!(offline_serials.insert(alloc.sscc));

        let resp = edge_srv
            .dispatch_print(EdgePrintRequest {
                pool_id: "pool-offline".to_owned(),
                template_commit_id: Some(tpl_commit.id.clone()),
                idempotency_key: format!("offline-job-{idx}"),
                variables: json!({ "batch": idx }),
                format: PayloadFormat::Zpl2,
                raw_payload: None,
                quantity: 1,
                height_um: 50_000,
                gap_um: 3_000,
                source: "REST".to_owned(),
                actor_id: "offline-op".to_owned(),
            })
            .await
            .expect("print job offline onto VirtualPrinter");
        assert_eq!(resp.status, "COMPLETED");
    }

    assert_eq!(
        printer.printed_count().await,
        3,
        "3 labels must print offline"
    );

    let edge_report = edge_store.verify_ledger(None).expect("verify edge ledger");
    assert!(edge_report.total_entries >= 3);

    // 4. Restore WAN (restart HubGrpcSyncServer) and restart Edge sync from persisted CursorStore!
    let restored_grpc = HubGrpcSyncServer::bind(
        loopback_ephemeral(),
        hub.store.clone(),
        HubGrpcSyncConfig::default(),
    )
    .await
    .expect("restart HubGrpcSyncServer");
    let restored_addr = restored_grpc.local_addr();
    hub.grpc = Some(restored_grpc);

    let mut restored_cfg =
        HubSyncConfig::new(restored_addr, tmp.path(), "creds.json", "cursors.json");
    restored_cfg.max_message_bytes = MAX_GRPC_SYNC_MESSAGE_BYTES;
    let restored_handle =
        HubSyncSession::start(restored_cfg, edge_store.clone(), pool_policy, mutation_hook)
            .expect("restart HubSyncSession with persisted cursors");
    let mut restored_rx = restored_handle.subscribe_status();

    let caught_up = wait_for_status(
        &mut restored_rx,
        |s| {
            s.state == SyncSessionState::Connected
                && s.ledger_acked_seq_no >= edge_report.total_entries
        },
        "ledger catch-up complete",
    )
    .await;
    assert!(caught_up.ledger_acked_seq_no >= edge_report.total_entries);

    // 5. Verify Hub PostgreSQL 17 chain integrity + S3 Object Lock WORM archive!
    let hub_verify = hub
        .store
        .verify_edge_ledger_chain(&creds.edge_node_id)
        .await
        .expect("Hub cryptographic ledger chain verification must pass");
    assert!(hub_verify.valid);
    assert!(hub_verify.total_entries >= edge_report.total_entries);
    assert!(hub_verify.sealed_entries >= 1);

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
        .drain_s3_outbox(&s3_client, 50)
        .await
        .expect("drain S3 WORM outbox");
    assert_eq!(dispatch.failed, 0);
    assert!(
        dispatch.archived >= 1,
        "Zstd Ledger Segment must be archived into S3 Object Lock WORM"
    );

    let hub_cursor = hub
        .store
        .get_edge_sync_cursor(&creds.edge_node_id)
        .await
        .expect("query Hub cursor")
        .expect("Hub cursor row must exist");
    assert!(hub_cursor.last_ledger_seq_no >= edge_report.total_entries);
    assert!(hub_cursor.last_template_cursor >= 1);
    assert!(hub_cursor.last_lease_cursor >= 1);

    // Clean teardown.
    s3_fake.shutdown().await;
    printer.shutdown().await;
    restored_handle.stop().await;
    hub.shutdown().await;
}

#[tokio::test]
async fn grpc_sync_enforces_max_frame_cap_and_rejects_over_cap() {
    let tmp = TempDirGuard::create("zetik_e2e_overcap");
    let small_cap = 2048_usize;
    let hub = TestHubStack::start(HubGrpcSyncConfig {
        max_message_bytes: small_cap,
        ..HubGrpcSyncConfig::default()
    })
    .await;
    let creds = hub
        .enroll_edge(tmp.path(), Path::new("creds.json"), "overcap-edge")
        .await;

    // Upload a template larger than `small_cap` so Hub's outbound frame exceeds `small_cap + 1`
    // and verify the bounded gRPC codec rejects the over-cap frame cleanly.
    let actor = admin_actor();
    let tpl = hub
        .store
        .create_template(
            &hub.tenant_id,
            &CreateTemplateRequest {
                site_id: Some(hub.site_id.clone()),
                line_id: None,
                slug: "overcap-tpl".to_owned(),
                name: "Overcap Template".to_owned(),
                description: None,
            },
        )
        .await
        .expect("create overcap template");
    let oversized_title = "X".repeat(small_cap + 1);
    let tpl_commit = hub
        .store
        .create_template_commit(
            &actor,
            &tpl.id,
            &CreateTemplateCommitRequest {
                parent_commit_id: None,
                ir_payload: sample_label_ir_json(&oversized_title),
                commit_message: Some("oversized".to_owned()),
            },
        )
        .await
        .expect("create oversized commit");
    let approver = four_eyes::provision_approver(&hub.store, &actor, "overcap-qa").await;
    four_eyes::release_template_commit(&hub.store, &actor, &approver, &tpl_commit.id).await;

    let pool_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
    let mutation_hook = EnterpriseMutationHook::new();
    let (edge_store, _) =
        open_test_edge_store(tmp.path(), 0x66, pool_policy.clone(), mutation_hook.clone());

    let mut cfg = HubSyncConfig::new(hub.grpc_addr(), tmp.path(), "creds.json", "cursors.json");
    cfg.max_message_bytes = small_cap;
    let handle = HubSyncSession::start(cfg, edge_store.clone(), pool_policy, mutation_hook)
        .expect("start overcap sync");
    let mut status_rx = handle.subscribe_status();
    let disconnected = wait_for_status(
        &mut status_rx,
        |s| s.state == SyncSessionState::Disconnected,
        "over-cap frame rejected",
    )
    .await;
    assert_eq!(disconnected.state, SyncSessionState::Disconnected);
    assert!(
        edge_store
            .get_template(&tpl.id)
            .expect("query edge template")
            .is_none(),
        "oversized template frame must never be installed"
    );
    assert!(MAX_GRPC_SYNC_MESSAGE_BYTES > small_cap);
    assert!(creds.edge_node_id.starts_with("edg_"));

    handle.stop().await;
    hub.shutdown().await;
}
