//! Composed Edge HA Cluster and leader-only Hub gRPC sync runtime.

// Rust guideline compliant 2026-10-09

use std::fmt::{Debug, Formatter};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use zetik_crypto::{CompositeSigningKey, CompositeVerifyingKey};
use zetik_edge::{
    Clock, DomainMutation, DomainMutationHook, EdgeError, EdgeServer, EdgeServerConfig,
    EdgeServerHandle, EdgeStore, EdgeStoreConfig, EntitlementProvider, LeadershipGate,
    LeadershipState, LicensePort, SyncInstallPort, ZdiagRecipient,
};
use zetik_edge_ha::{
    FailoverRecoveryReport, HaMutationGuardHook, HaNode, HaNodeConfig, HaNodeHandle,
    HaReplicatedWritePort, HaSyncInstallPort, NodeRole, ReplicatedSealReason, resume_pending_jobs,
};

use crate::entitlement::EnterpriseEntitlementProvider;
use crate::error::EdgeEnterpriseError;
use crate::hub_sync::{
    HubSyncConfig, HubSyncHandle, HubSyncSession, LedgerSealer, RaftHealthProvider,
    RaftHealthSnapshot,
};
use crate::lease_manager::{EnterpriseMutationHook, EnterpriseSerialPoolPolicy};

/// Default TCP timeout when resuming pending print jobs after leader failover.
const DEFAULT_PRINTER_RECOVERY_TCP_TIMEOUT: Duration = Duration::from_secs(2);

/// Composed [`DomainMutationHook`] combining HA write guards and Enterprise lease hooks.
///
/// Enforces Raft leadership before every SQLite WAL write and delegates post-commit
/// lease tracking, 70% watermark pre-fetch, and ledger upload wakeups cleanly so
/// passive followers track lease metadata without issuing duplicate Hub requests.
pub struct HaEnterpriseMutationHook {
    ha_guard: Arc<dyn DomainMutationHook>,
    enterprise: EnterpriseMutationHook,
    leadership: Arc<dyn LeadershipGate>,
}

impl Debug for HaEnterpriseMutationHook {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HaEnterpriseMutationHook")
            .field("leadership_state", &self.leadership.state())
            .finish_non_exhaustive()
    }
}

impl HaEnterpriseMutationHook {
    /// Creates a composed hook wrapping `ha_guard`, `enterprise`, and `leadership`.
    #[must_use]
    pub fn new(
        ha_guard: Arc<dyn DomainMutationHook>,
        enterprise: EnterpriseMutationHook,
        leadership: Arc<dyn LeadershipGate>,
    ) -> Self {
        Self {
            ha_guard,
            enterprise,
            leadership,
        }
    }
}

impl DomainMutationHook for HaEnterpriseMutationHook {
    fn before_mutation(&self, mutation: &DomainMutation) -> Result<(), EdgeError> {
        self.ha_guard.before_mutation(mutation)
    }

    fn after_mutation(&self, mutation: &DomainMutation) {
        match mutation {
            // Track installed lease metadata on every voter so a promoted follower
            // immediately knows watermark thresholds without waiting for a resync.
            DomainMutation::SerialLeaseInstalled { .. } => {
                self.enterprise.after_mutation(mutation);
            }
            // Only the active Raft leader dispatches upstream Hub commands and wakes
            // the Hub ledger uploader, avoiding duplicate pre-fetch requests on failover.
            DomainMutation::SerialLeaseConsumed { .. }
            | DomainMutation::LedgerEntryAppended { .. }
                if self.leadership.state() == LeadershipState::Leader =>
            {
                self.enterprise.after_mutation(mutation);
            }
            _ => {}
        }
    }
}

/// Configuration for a composed `zetik-edge-enterprise` HA Cluster voter.
#[derive(Debug, Clone)]
pub struct HaEnterpriseConfig {
    /// Raft cluster node configuration (`Edge` or `Witness`).
    pub ha: HaNodeConfig,
    /// Optional Hub bidirectional gRPC sync configuration (`None` for `Witness`).
    pub hub_sync: Option<HubSyncConfig>,
    /// Optional local HTTP/SSE `EdgeServer` bind address (`None` for `Witness`).
    pub http_bind_addr: Option<SocketAddr>,
    /// Automatically resume `QUEUED`/`DISPATCHING` print jobs when promoted to leader.
    pub auto_resume_pending_jobs: bool,
    /// TCP timeout used by [`resume_pending_jobs`] on leader promotion.
    pub printer_tcp_timeout: Duration,
    /// Entitlement provider; `None` keeps [`EnterpriseEntitlementProvider`].
    pub entitlement: Option<Arc<dyn EntitlementProvider>>,
    /// `.zlic` license port serving the license routes; `None` disables them.
    pub license: Option<Arc<dyn LicensePort>>,
    /// Cold Root verifying key authorizing `.zfix` patches.
    ///
    /// An HA voter refuses `.zfix` preview and apply with 409 Conflict even when this
    /// is set: the apply is not replicated through Raft yet.
    pub zfix_cold_root: Option<CompositeVerifyingKey>,
    /// Operator key a `.zdiag` bundle can be sealed to.
    pub zdiag_operator_recipient: Option<ZdiagRecipient>,
}

impl HaEnterpriseConfig {
    /// Creates a default composed configuration for a full `Edge` HA voter.
    #[must_use]
    pub fn edge(ha: HaNodeConfig, hub_sync: Option<HubSyncConfig>) -> Self {
        Self {
            ha,
            hub_sync,
            http_bind_addr: None,
            auto_resume_pending_jobs: true,
            printer_tcp_timeout: DEFAULT_PRINTER_RECOVERY_TCP_TIMEOUT,
            entitlement: None,
            license: None,
            zfix_cold_root: None,
            zdiag_operator_recipient: None,
        }
    }

    /// Creates a default composed configuration for a lightweight `Edge Witness` voter.
    #[must_use]
    pub fn witness(ha: HaNodeConfig) -> Self {
        Self {
            ha,
            hub_sync: None,
            http_bind_addr: None,
            auto_resume_pending_jobs: false,
            printer_tcp_timeout: DEFAULT_PRINTER_RECOVERY_TCP_TIMEOUT,
            entitlement: None,
            license: None,
            zfix_cold_root: None,
            zdiag_operator_recipient: None,
        }
    }

    /// Validates role consistency between HA Raft, Hub sync, and HTTP server settings.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError::Ha`] if `ha` is invalid, or
    /// [`EdgeEnterpriseError::InvalidInput`] if a `Witness` configures Hub sync or HTTP.
    pub fn validate(&self) -> Result<(), EdgeEnterpriseError> {
        self.ha.validate()?;
        if self.ha.role == NodeRole::Witness {
            if self.hub_sync.is_some() {
                return Err(EdgeEnterpriseError::InvalidInput(
                    "Edge Witness voter must not configure Hub gRPC sync".to_owned(),
                ));
            }
            if self.http_bind_addr.is_some() {
                return Err(EdgeEnterpriseError::InvalidInput(
                    "Edge Witness voter must not bind an Edge HTTP server".to_owned(),
                ));
            }
        }
        Ok(())
    }
}

struct HaRaftHealthProvider {
    ha: HaNodeHandle,
}

impl RaftHealthProvider for HaRaftHealthProvider {
    fn snapshot(&self) -> RaftHealthSnapshot {
        let st = self.ha.status();
        let raft_role = if st.role == NodeRole::Witness {
            "WITNESS"
        } else {
            match st.leadership {
                LeadershipState::Leader => "RAFT_LEADER",
                LeadershipState::Follower { .. } => "RAFT_FOLLOWER",
                _ => "RAFT_UNAVAILABLE",
            }
        };
        RaftHealthSnapshot {
            role: raft_role.to_owned(),
            term: st.term,
            leader_id: st.leader_id.unwrap_or(0),
            voter_count: st.voter_count,
        }
    }
}

struct HaLedgerSealer {
    ha: HaNodeHandle,
}

impl LedgerSealer for HaLedgerSealer {
    fn seal_ledger(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<(), EdgeEnterpriseError>> + Send + '_>> {
        let ha = self.ha.clone();
        Box::pin(async move {
            let _ = ha.seal_ledger(ReplicatedSealReason::Manual).await?;
            Ok(())
        })
    }
}

/// Entrypoint spawning a composed `zetik-edge-enterprise` HA Cluster voter.
#[derive(Debug, Clone, Copy)]
pub struct HaEnterpriseNode;

impl HaEnterpriseNode {
    /// Starts an `Edge` or `Edge Witness` node with leader-only Hub gRPC sync.
    ///
    /// For [`NodeRole::Edge`], opens `EdgeStore` with composed HA + Enterprise hooks,
    /// routes all Hub-synced templates, fragments, and Range Leases through Raft via
    /// [`HaSyncInstallPort`], and automatically pauses/resumes [`HubSyncSession`] on
    /// Raft leadership transitions.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError`] if configuration validation, SQLite opening,
    /// Raft startup, HTTP binding, or Hub sync initialization fails.
    #[expect(
        clippy::too_many_lines,
        reason = "HA enterprise startup composes SQLite, HTTP server, Raft, Hub sync, and leadership coordinator"
    )]
    pub async fn start(
        mut config: HaEnterpriseConfig,
        store_config: Option<EdgeStoreConfig>,
        signing_key: Option<CompositeSigningKey>,
        clock: Arc<dyn Clock>,
    ) -> Result<HaEnterpriseHandle, EdgeEnterpriseError> {
        config.validate()?;

        let (recovery_tx, recovery_rx) = watch::channel(None);

        if config.ha.role == NodeRole::Witness {
            return start_witness_node(config.ha, store_config, recovery_rx).await;
        }

        let mut store_cfg = store_config.ok_or_else(|| {
            EdgeEnterpriseError::InvalidInput(
                "Edge HA voter requires an EdgeStoreConfig".to_owned(),
            )
        })?;
        let key = signing_key.ok_or_else(|| {
            EdgeEnterpriseError::InvalidInput(
                "Edge HA voter requires a CompositeSigningKey".to_owned(),
            )
        })?;

        let (prewired, ha_guard_hook) = HaMutationGuardHook::new_prewired();
        let leadership_gate = prewired.leadership_gate();
        let pool_policy = EnterpriseSerialPoolPolicy::hub_managed_all();
        let enterprise_hook = EnterpriseMutationHook::new();
        let composite_hook = HaEnterpriseMutationHook::new(
            ha_guard_hook,
            enterprise_hook.clone(),
            Arc::clone(&leadership_gate),
        );

        store_cfg.serial_pool_policy = Arc::new(pool_policy.clone());
        store_cfg.mutation_hook = Arc::new(composite_hook);

        let store = EdgeStore::open(&store_cfg, key, Arc::clone(&clock))?;

        let write_port = Arc::new(HaReplicatedWritePort::unbound());

        let (edge_server, edge_server_addr, edge_server_api) =
            if let Some(bind_addr) = config.http_bind_addr {
                let mut server_cfg = EdgeServerConfig {
                    entitlement: config
                        .entitlement
                        .take()
                        .unwrap_or_else(|| Arc::new(EnterpriseEntitlementProvider)),
                    leadership_gate: Arc::clone(&leadership_gate),
                    replicated_write_port: Some(write_port.clone()),
                    zfix_cold_root: config.zfix_cold_root.take(),
                    zdiag_operator_recipient: config.zdiag_operator_recipient.take(),
                    ..Default::default()
                };
                if let Some(license) = config.license.take() {
                    server_cfg.license = license;
                }
                let server = EdgeServer::new(store.clone(), clock, server_cfg)?;
                let handle = server.spawn(bind_addr).await?;
                let local_addr = handle.local_addr();
                if config.ha.advertised_http_url.is_none() {
                    config.ha.advertised_http_url = Some(format!("http://{local_addr}"));
                }
                (Some(handle), Some(local_addr), Some(server))
            } else {
                (None, None, None)
            };

        let ha = match HaNode::start_with_ports(config.ha, Some(store.clone()), prewired).await {
            Ok(node) => node,
            Err(err) => {
                if let Some(srv) = edge_server {
                    srv.shutdown().await;
                }
                let _ = store.shutdown();
                return Err(EdgeEnterpriseError::Ha(err));
            }
        };
        write_port.attach(ha.clone());

        let hub_sync = if let Some(mut sync_cfg) = config.hub_sync {
            // Always start paused in HA mode; the leadership coordinator resumes Hub
            // sync strictly when this voter becomes the active Raft leader.
            sync_cfg.start_paused = true;
            let install_port: Arc<dyn SyncInstallPort> =
                Arc::new(HaSyncInstallPort::new(ha.clone()));
            let ledger_sealer: Arc<dyn LedgerSealer> = Arc::new(HaLedgerSealer { ha: ha.clone() });
            let raft_health: Arc<dyn RaftHealthProvider> =
                Arc::new(HaRaftHealthProvider { ha: ha.clone() });
            match HubSyncSession::start_with_ports(
                sync_cfg,
                store.clone(),
                install_port,
                ledger_sealer,
                raft_health,
                pool_policy,
                enterprise_hook,
            ) {
                Ok(handle) => Some(Arc::new(handle)),
                Err(err) => {
                    let _ = ha.shutdown().await;
                    if let Some(srv) = edge_server {
                        srv.shutdown().await;
                    }
                    let _ = store.shutdown();
                    return Err(err);
                }
            }
        } else {
            None
        };

        let (coordinator_shutdown_tx, coordinator_shutdown_rx) = oneshot::channel();
        let coordinator_task = tokio::spawn(run_leadership_coordinator(
            ha.clone(),
            hub_sync.clone(),
            config.auto_resume_pending_jobs,
            config.printer_tcp_timeout,
            recovery_tx,
            coordinator_shutdown_rx,
        ));

        Ok(HaEnterpriseHandle {
            ha,
            store: Some(store),
            edge_server,
            edge_server_addr,
            edge_server_api,
            hub_sync,
            recovery_rx,
            coordinator_shutdown_tx: Mutex::new(Some(coordinator_shutdown_tx)),
            coordinator_task: Mutex::new(Some(coordinator_task)),
        })
    }
}

/// Running handle for a composed `zetik-edge-enterprise` HA Cluster voter.
pub struct HaEnterpriseHandle {
    ha: HaNodeHandle,
    store: Option<EdgeStore>,
    edge_server: Option<EdgeServerHandle>,
    edge_server_addr: Option<SocketAddr>,
    edge_server_api: Option<EdgeServer>,
    hub_sync: Option<Arc<HubSyncHandle>>,
    recovery_rx: watch::Receiver<Option<FailoverRecoveryReport>>,
    coordinator_shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    coordinator_task: Mutex<Option<JoinHandle<()>>>,
}

impl Debug for HaEnterpriseHandle {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HaEnterpriseHandle")
            .field("status", &self.ha.status())
            .field("edge_server_addr", &self.edge_server_addr)
            .field("has_hub_sync", &self.hub_sync.is_some())
            .finish_non_exhaustive()
    }
}

impl HaEnterpriseHandle {
    /// Returns the underlying [`HaNodeHandle`] for Raft control and replicated writes.
    #[must_use]
    pub const fn ha(&self) -> &HaNodeHandle {
        &self.ha
    }

    /// Returns the leader-gated [`HubSyncHandle`] when Hub sync is enabled.
    #[must_use]
    pub fn hub_sync(&self) -> Option<&HubSyncHandle> {
        self.hub_sync.as_deref()
    }

    /// Returns the bound local HTTP/SSE `EdgeServer` address when enabled.
    #[must_use]
    pub const fn edge_server_addr(&self) -> Option<SocketAddr> {
        self.edge_server_addr
    }

    /// Returns the running [`EdgeServer`] when the HTTP surface is enabled.
    #[must_use]
    pub const fn edge_server(&self) -> Option<&EdgeServer> {
        self.edge_server_api.as_ref()
    }

    /// Returns the local [`EdgeStore`] for `Edge` voters (`None` for `Witness`).
    #[must_use]
    pub const fn store(&self) -> Option<&EdgeStore> {
        self.store.as_ref()
    }

    /// Subscribes to [`FailoverRecoveryReport`] updates emitted after leader promotion.
    #[must_use]
    pub fn subscribe_recovery(&self) -> watch::Receiver<Option<FailoverRecoveryReport>> {
        self.recovery_rx.clone()
    }

    /// Gracefully shuts down Raft, Hub sync, HTTP server, coordinator, and SQLite store.
    pub async fn shutdown(self) {
        if let Some(tx) = self
            .coordinator_shutdown_tx
            .lock()
            .ok()
            .and_then(|mut g| g.take())
        {
            let _ = tx.send(());
        }

        // Stop Raft first so peer heartbeats cease immediately during failover tests
        // and graceful leadership handoffs.
        let _ = self.ha.shutdown().await;

        if let Some(sync) = self.hub_sync {
            sync.stop_ref().await;
        }
        if let Some(server) = self.edge_server {
            server.shutdown().await;
        }
        if let Some(task) = self.coordinator_task.lock().ok().and_then(|mut g| g.take()) {
            let _ = task.await;
        }
        if let Some(store) = self.store {
            let _ = store.shutdown();
        }
    }
}

async fn start_witness_node(
    ha_cfg: HaNodeConfig,
    store_config: Option<EdgeStoreConfig>,
    recovery_rx: watch::Receiver<Option<FailoverRecoveryReport>>,
) -> Result<HaEnterpriseHandle, EdgeEnterpriseError> {
    if store_config.is_some() {
        return Err(EdgeEnterpriseError::InvalidInput(
            "Edge Witness voter must not receive an EdgeStoreConfig".to_owned(),
        ));
    }
    let ha = HaNode::start(ha_cfg, None).await?;
    Ok(HaEnterpriseHandle {
        ha,
        store: None,
        edge_server: None,
        edge_server_addr: None,
        edge_server_api: None,
        hub_sync: None,
        recovery_rx,
        coordinator_shutdown_tx: Mutex::new(None),
        coordinator_task: Mutex::new(None),
    })
}

async fn run_leadership_coordinator(
    ha: HaNodeHandle,
    hub_sync: Option<Arc<HubSyncHandle>>,
    auto_resume_pending_jobs: bool,
    printer_tcp_timeout: Duration,
    recovery_tx: watch::Sender<Option<FailoverRecoveryReport>>,
    mut shutdown_rx: oneshot::Receiver<()>,
) {
    let mut sub = ha.subscribe_leadership();
    let mut was_leader = false;

    let initial = sub.current();
    if initial.is_leader() {
        was_leader = true;
        handle_promoted_to_leader(
            &ha,
            hub_sync.as_deref(),
            auto_resume_pending_jobs,
            printer_tcp_timeout,
            &recovery_tx,
        )
        .await;
    }

    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown_rx => break,
            changed = sub.changed() => {
                let Ok(event) = changed else {
                    break;
                };
                let is_leader = event.is_leader();
                if is_leader && !was_leader {
                    was_leader = true;
                    handle_promoted_to_leader(
                        &ha,
                        hub_sync.as_deref(),
                        auto_resume_pending_jobs,
                        printer_tcp_timeout,
                        &recovery_tx,
                    )
                    .await;
                } else if !is_leader && was_leader {
                    was_leader = false;
                    if let Some(sync) = hub_sync.as_deref() {
                        sync.pause();
                    }
                }
            }
        }
    }
}

async fn handle_promoted_to_leader(
    ha: &HaNodeHandle,
    hub_sync: Option<&HubSyncHandle>,
    auto_resume_pending_jobs: bool,
    printer_tcp_timeout: Duration,
    recovery_tx: &watch::Sender<Option<FailoverRecoveryReport>>,
) {
    if let Some(sync) = hub_sync {
        sync.resume();
        sync.trigger_ledger_sync();
    }

    if auto_resume_pending_jobs {
        match resume_pending_jobs(ha, printer_tcp_timeout).await {
            Ok(report) => {
                let _ = recovery_tx.send(Some(report));
                if let Some(sync) = hub_sync {
                    sync.trigger_ledger_sync();
                }
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    node_id = ha.node_id(),
                    "failed to resume pending print jobs after leader promotion"
                );
            }
        }
    }
}
