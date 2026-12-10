//! Edge HA Cluster node runtime, neutral port adapters, and leadership watcher.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use openraft::async_runtime::WatchReceiver as _;
use openraft::errors::{ClientWriteError, RaftError};
use openraft::{Config as OpenRaftConfig, Raft, ServerState};
use tokio::sync::{Mutex, watch};
use tokio::task::JoinHandle;
use zetik_edge::{
    CreatePrinterEndpointInput, CreatePrinterPoolInput, DomainMutation, DomainMutationHook,
    EdgeError, EdgeStore, FragmentRecord, IdempotencyReservation, LeadershipGate, LeadershipState,
    LedgerEventInput, PrinterEndpointRecord, PrinterPoolRecord, ReplicatedLedgerReceipt,
    ReplicatedWriteFuture, ReplicatedWritePort, ReservePrintJobInput, SerialLeaseRecord,
    SsccAllocateRequest, SsccAllocateResponse, SyncInstallPort, SyncedFragmentInstall,
    SyncedRangeLeaseInstall, SyncedTemplateInstall, TemplateRecord,
};

use crate::command::{
    PendingPrintJob, ReplicatedCborValue, ReplicatedCommand, ReplicatedLedgerEvent,
    ReplicatedResponse, ReplicatedSealReason,
};
use crate::config::{HaNodeConfig, LeadershipEvent, LeadershipSubscription, NodeRole, PeerInfo};
use crate::error::HaError;
use crate::log_store::HaLogStore;
use crate::network::{
    HaNetworkFactory, PeerPartitionFilter, RaftRpcServerHandle, spawn_raft_rpc_server,
};
use crate::raft_types::{HaRaft, HaRaftNode, HaTypeConfig};
use crate::state_machine::{HaStateMachine, StateMachineInspector};

/// Live status snapshot of an Edge HA Cluster node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HaClusterStatus {
    /// Local Raft voter identifier.
    pub node_id: u64,
    /// Voting role (`Edge` or `Witness`).
    pub role: NodeRole,
    /// Current Raft election term.
    pub term: u64,
    /// Neutral leadership state (`Leader`, `Follower`, or `Unavailable`).
    pub leadership: LeadershipState,
    /// Active Raft leader node identifier, if known.
    pub leader_id: Option<u64>,
    /// Active leader's advertised HTTP URL, if known.
    pub leader_http_url: Option<String>,
    /// Last Raft log index applied to the local state machine.
    pub last_applied_index: u64,
    /// Number of voting members currently in the Raft cluster membership.
    pub voter_count: u32,
}

/// Neutral [`LeadershipGate`] implementation driven by live Raft leadership state.
#[derive(Debug, Clone)]
pub struct HaLeadershipGate {
    rx: watch::Receiver<LeadershipEvent>,
}

impl HaLeadershipGate {
    /// Returns the latest [`LeadershipEvent`] snapshot.
    #[must_use]
    pub fn latest_event(&self) -> LeadershipEvent {
        self.rx.borrow().clone()
    }
}

impl LeadershipGate for HaLeadershipGate {
    fn state(&self) -> LeadershipState {
        self.rx.borrow().state.clone()
    }
}

/// Neutral [`DomainMutationHook`] guarding SQLite WAL writes against passive follower bypass.
///
/// Allows mutations either during Raft state-machine apply or when this node is
/// the active Raft leader, rejecting stray follower writes before SQLite commit.
#[derive(Debug, Clone)]
pub struct HaMutationGuardHook {
    apply_guard: Arc<AtomicBool>,
}

impl HaMutationGuardHook {
    /// Creates a mutation guard paired with an internal Raft apply flag.
    #[must_use]
    pub(crate) fn new(apply_guard: Arc<AtomicBool>) -> Self {
        Self { apply_guard }
    }

    /// Creates a standalone mutation guard before `HaNode::start` using a shared apply flag.
    #[must_use]
    pub fn new_prewired() -> (HaPrewiredPorts, Arc<dyn DomainMutationHook>) {
        let initial = LeadershipEvent {
            term: 0,
            state: LeadershipState::Unavailable {
                reason: "HA cluster initializing".to_owned(),
            },
            leader_id: None,
            leader_http_url: None,
        };
        let (tx, rx) = watch::channel(initial);
        let apply_guard = Arc::new(AtomicBool::new(false));
        let gate = HaLeadershipGate { rx: rx.clone() };
        let hook: Arc<dyn DomainMutationHook> = Arc::new(Self::new(apply_guard.clone()));
        let prewired = HaPrewiredPorts {
            leadership_tx: tx,
            leadership_rx: rx,
            apply_guard,
            gate,
        };
        (prewired, hook)
    }
}

impl DomainMutationHook for HaMutationGuardHook {
    fn before_mutation(&self, _mutation: &DomainMutation) -> Result<(), EdgeError> {
        if self.apply_guard.load(Ordering::SeqCst) {
            return Ok(());
        }
        Err(EdgeError::ServiceUnavailable(
            "direct SQLite mutation rejected on HA node; route writes through Raft".to_owned(),
        ))
    }
}

/// Pre-allocated neutral port wiring passed to `EdgeStoreConfig` and `EdgeServerConfig`
/// before calling [`HaNode::start_with_ports`].
#[derive(Debug)]
pub struct HaPrewiredPorts {
    leadership_tx: watch::Sender<LeadershipEvent>,
    leadership_rx: watch::Receiver<LeadershipEvent>,
    apply_guard: Arc<AtomicBool>,
    gate: HaLeadershipGate,
}

impl HaPrewiredPorts {
    /// Returns the neutral [`LeadershipGate`] to install in `EdgeServerConfig::leadership_gate`.
    #[must_use]
    pub fn leadership_gate(&self) -> Arc<dyn LeadershipGate> {
        Arc::new(self.gate.clone())
    }

    /// Returns a [`LeadershipSubscription`] tracking leadership changes from startup.
    #[must_use]
    pub fn subscribe_leadership(&self) -> LeadershipSubscription {
        LeadershipSubscription::new(self.leadership_rx.clone())
    }
}

/// Neutral [`SyncInstallPort`] routing Hub-synced artifacts through the Raft log.
#[derive(Debug, Clone)]
pub struct HaSyncInstallPort {
    node: HaNodeHandle,
}

impl HaSyncInstallPort {
    /// Wraps an [`HaNodeHandle`] as a replicated [`SyncInstallPort`].
    #[must_use]
    pub fn new(node: HaNodeHandle) -> Self {
        Self { node }
    }
}

impl SyncInstallPort for HaSyncInstallPort {
    fn install_synced_template(
        &self,
        install: SyncedTemplateInstall,
    ) -> Result<TemplateRecord, EdgeError> {
        let handle = tokio::runtime::Handle::try_current().map_err(|err| {
            EdgeError::ServiceUnavailable(format!("tokio runtime unavailable: {err}"))
        })?;
        tokio::task::block_in_place(|| handle.block_on(self.node.install_synced_template(install)))
            .map_err(ha_to_edge_error)
    }

    fn install_synced_fragment(
        &self,
        install: SyncedFragmentInstall,
    ) -> Result<FragmentRecord, EdgeError> {
        let handle = tokio::runtime::Handle::try_current().map_err(|err| {
            EdgeError::ServiceUnavailable(format!("tokio runtime unavailable: {err}"))
        })?;
        tokio::task::block_in_place(|| handle.block_on(self.node.install_synced_fragment(install)))
            .map_err(ha_to_edge_error)
    }

    fn install_synced_range_lease(
        &self,
        install: SyncedRangeLeaseInstall,
    ) -> Result<SerialLeaseRecord, EdgeError> {
        let handle = tokio::runtime::Handle::try_current().map_err(|err| {
            EdgeError::ServiceUnavailable(format!("tokio runtime unavailable: {err}"))
        })?;
        tokio::task::block_in_place(|| {
            handle.block_on(self.node.install_synced_range_lease(install))
        })
        .map_err(ha_to_edge_error)
    }
}

fn ha_to_edge_error(err: HaError) -> EdgeError {
    match err {
        HaError::Edge(edge_err) => edge_err,
        HaError::NotLeader {
            leader_http_url, ..
        } => {
            let detail = leader_http_url.map_or_else(
                || "node is not the active Raft leader".to_owned(),
                |url| format!("node is not the active Raft leader; retry against `{url}`"),
            );
            EdgeError::ServiceUnavailable(detail)
        }
        HaError::NoQuorum(reason) => EdgeError::ServiceUnavailable(reason),
        other => EdgeError::Storage(other.to_string()),
    }
}

/// Entrypoint for spawning an Edge HA Cluster voter (`Edge` or `Edge Witness`).
#[derive(Debug, Clone, Copy)]
pub struct HaNode;

impl HaNode {
    /// Starts an Edge HA voter node with fresh internal port wiring.
    ///
    /// Pass `Some(store)` for `NodeRole::Edge` and `None` for `NodeRole::Witness`.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::InvalidConfig`] on invalid config or role/store mismatch,
    /// [`HaError::Transport`] if the Raft RPC listener fails to bind, or [`HaError::Raft`]
    /// if `openraft` fails to initialize.
    pub async fn start(
        config: HaNodeConfig,
        store: Option<EdgeStore>,
    ) -> Result<HaNodeHandle, HaError> {
        let (prewired, _hook) = HaMutationGuardHook::new_prewired();
        Self::start_with_ports(config, store, prewired).await
    }

    /// Starts an Edge HA voter node wired to pre-created [`HaPrewiredPorts`].
    ///
    /// Use [`HaMutationGuardHook::new_prewired`] when opening `EdgeStore` and `EdgeServer`
    /// with the HA leadership gate and mutation hook before starting Raft.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::InvalidConfig`] on invalid config or role/store mismatch,
    /// [`HaError::Transport`] if the Raft RPC listener fails to bind, or [`HaError::Raft`]
    /// if `openraft` fails to initialize.
    pub async fn start_with_ports(
        config: HaNodeConfig,
        store: Option<EdgeStore>,
        prewired: HaPrewiredPorts,
    ) -> Result<HaNodeHandle, HaError> {
        config.validate()?;
        match (config.role, store.is_some()) {
            (NodeRole::Edge, false) => {
                return Err(HaError::InvalidConfig(
                    "Edge voter requires an EdgeStore".to_owned(),
                ));
            }
            (NodeRole::Witness, true) => {
                return Err(HaError::InvalidConfig(
                    "Edge Witness voter must not own an EdgeStore".to_owned(),
                ));
            }
            _ => {}
        }

        let openraft_cfg = OpenRaftConfig {
            cluster_name: config.cluster_name.clone(),
            heartbeat_interval: config.timers.heartbeat_interval_ms,
            election_timeout_min: config.timers.election_timeout_min_ms,
            election_timeout_max: config.timers.election_timeout_max_ms,
            // Edge Witness votes in quorum but never initiates elections for itself.
            enable_elect: config.role == NodeRole::Edge,
            enable_pre_vote: Some(true),
            ..OpenRaftConfig::default()
        };
        let validated_cfg =
            Arc::new(openraft_cfg.validate().map_err(|err| {
                HaError::InvalidConfig(format!("invalid openraft config: {err}"))
            })?);

        let partition = PeerPartitionFilter::default();
        let network = HaNetworkFactory::new(
            config.node_id,
            partition.clone(),
            config.max_rpc_payload_bytes,
            config.cluster_auth_secret,
        );
        let log_store = HaLogStore::new();
        let (state_machine, inspector) =
            HaStateMachine::new(store.clone(), prewired.apply_guard.clone());

        let raft = Raft::new(
            config.node_id,
            validated_cfg,
            network,
            log_store,
            state_machine,
        )
        .await
        .map_err(|err| HaError::Raft(format!("failed to initialize openraft node: {err}")))?;

        let rpc_server = spawn_raft_rpc_server(
            config.raft_bind_addr,
            raft.clone(),
            partition.clone(),
            config.max_rpc_payload_bytes,
            config.cluster_auth_secret,
        )
        .await?;
        let raft_addr = rpc_server.local_addr;

        let local_id = config.node_id;
        let leadership_tx = prewired.leadership_tx;
        let leadership_rx = prewired.leadership_rx;
        let gate = prewired.gate;
        let lease_window = Duration::from_millis(config.timers.election_timeout_max_ms);
        let watcher_join = spawn_leadership_watcher(local_id, &raft, leadership_tx, lease_window);

        let inner = HaNodeInner {
            node_id: config.node_id,
            role: config.role,
            raft_addr,
            advertised_http_url: config.advertised_http_url,
            lease_window,
            raft,
            store,
            inspector,
            partition,
            leadership_rx,
            gate,
            lifecycle: Mutex::new(Some(NodeLifecycle {
                rpc_server,
                watcher_join,
            })),
        };

        Ok(HaNodeHandle {
            inner: Arc::new(inner),
        })
    }
}

fn spawn_leadership_watcher(
    local_id: u64,
    raft: &HaRaft,
    leadership_tx: watch::Sender<LeadershipEvent>,
    lease_window: Duration,
) -> JoinHandle<()> {
    let mut metrics_rx = raft.metrics();
    tokio::spawn(async move {
        loop {
            let metrics = metrics_rx.borrow_watched().clone();
            let (event, lease_deadline) =
                leadership_event_from_metrics(local_id, &metrics, lease_window);
            let _ = leadership_tx.send(event);

            if let Some(deadline) = lease_deadline {
                tokio::select! {
                    changed = metrics_rx.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    () = tokio::time::sleep_until(deadline) => {}
                }
            } else if metrics_rx.changed().await.is_err() {
                break;
            }
        }
    })
}

fn leadership_event_from_metrics(
    local_id: u64,
    metrics: &openraft::RaftMetrics<HaTypeConfig>,
    lease_window: Duration,
) -> (LeadershipEvent, Option<tokio::time::Instant>) {
    let leader_id = metrics.current_leader;
    let leader_http_url = leader_id.and_then(|id| {
        metrics
            .membership_config
            .membership()
            .get_node(&id)
            .and_then(|node| node.http_url.clone())
    });

    let mut lease_deadline = None;
    let state = if metrics.state == ServerState::Leader && leader_id == Some(local_id) {
        if let Some(acked_at) = metrics.last_quorum_acked {
            let elapsed = openraft::Instant::elapsed(&*acked_at);
            if let Some(remaining) = lease_window.checked_sub(elapsed)
                && !remaining.is_zero()
            {
                lease_deadline = Some(tokio::time::Instant::now() + remaining);
                LeadershipState::Leader
            } else {
                LeadershipState::Unavailable {
                    reason: format!(
                        "leader quorum lease expired in term {}",
                        metrics.current_term
                    ),
                }
            }
        } else {
            LeadershipState::Unavailable {
                reason: format!("awaiting quorum lease in term {}", metrics.current_term),
            }
        }
    } else if leader_id.is_some() && leader_id != Some(local_id) {
        LeadershipState::Follower {
            leader_hint: leader_http_url.clone(),
        }
    } else {
        LeadershipState::Unavailable {
            reason: format!(
                "no active leader with quorum lease in term {}",
                metrics.current_term
            ),
        }
    };

    (
        LeadershipEvent {
            term: metrics.current_term,
            state,
            leader_id,
            leader_http_url,
        },
        lease_deadline,
    )
}

struct NodeLifecycle {
    rpc_server: RaftRpcServerHandle,
    watcher_join: JoinHandle<()>,
}

struct HaNodeInner {
    node_id: u64,
    role: NodeRole,
    raft_addr: SocketAddr,
    advertised_http_url: Option<String>,
    lease_window: Duration,
    raft: HaRaft,
    store: Option<EdgeStore>,
    inspector: StateMachineInspector,
    partition: PeerPartitionFilter,
    leadership_rx: watch::Receiver<LeadershipEvent>,
    gate: HaLeadershipGate,
    lifecycle: Mutex<Option<NodeLifecycle>>,
}

/// Thread-safe handle to a running Edge HA Cluster voter node.
#[derive(Clone)]
pub struct HaNodeHandle {
    inner: Arc<HaNodeInner>,
}

impl std::fmt::Debug for HaNodeHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HaNodeHandle")
            .field("node_id", &self.inner.node_id)
            .field("role", &self.inner.role)
            .field("raft_addr", &self.inner.raft_addr)
            .finish()
    }
}

impl HaNodeHandle {
    /// Returns this voter's numeric Raft node identifier.
    #[must_use]
    pub fn node_id(&self) -> u64 {
        self.inner.node_id
    }

    /// Returns this voter's role (`Edge` or `Witness`).
    #[must_use]
    pub fn role(&self) -> NodeRole {
        self.inner.role
    }

    /// Returns the bound local TCP socket address serving inter-node Raft RPCs.
    #[must_use]
    pub fn raft_addr(&self) -> SocketAddr {
        self.inner.raft_addr
    }

    /// Returns a [`PeerInfo`] descriptor representing this running node.
    #[must_use]
    pub fn peer_info(&self) -> PeerInfo {
        PeerInfo {
            node_id: self.inner.node_id,
            raft_addr: self.inner.raft_addr.to_string(),
            http_url: self.inner.advertised_http_url.clone(),
            role: self.inner.role,
        }
    }

    /// Returns the local [`EdgeStore`] handle when this node has `NodeRole::Edge`.
    #[must_use]
    pub fn store(&self) -> Option<EdgeStore> {
        self.inner.store.clone()
    }

    /// Returns the neutral [`LeadershipGate`] backed by this node's Raft state.
    #[must_use]
    pub fn leadership_gate(&self) -> HaLeadershipGate {
        self.inner.gate.clone()
    }

    /// Returns a [`SyncInstallPort`] that replicates synced artifacts through Raft.
    #[must_use]
    pub fn sync_install_port(&self) -> HaSyncInstallPort {
        HaSyncInstallPort::new(self.clone())
    }

    /// Subscribes to live Raft leadership change notifications.
    #[must_use]
    pub fn subscribe_leadership(&self) -> LeadershipSubscription {
        LeadershipSubscription::new(self.inner.leadership_rx.clone())
    }

    /// Returns the current cluster status snapshot for this node.
    #[must_use]
    pub fn status(&self) -> HaClusterStatus {
        let metrics = self.inner.raft.metrics().borrow_watched().clone();
        let (event, _) =
            leadership_event_from_metrics(self.inner.node_id, &metrics, self.inner.lease_window);
        let sm_applied = *self.inner.inspector.applied_index_receiver().borrow();
        let last_applied_index = metrics
            .last_applied
            .map_or(0, |id| id.index())
            .max(sm_applied);
        let voter_count = u32::try_from(metrics.membership_config.membership().voter_ids().count())
            .unwrap_or(u32::MAX);
        HaClusterStatus {
            node_id: self.inner.node_id,
            role: self.inner.role,
            term: event.term,
            leadership: event.state,
            leader_id: event.leader_id,
            leader_http_url: event.leader_http_url,
            last_applied_index,
            voter_count,
        }
    }

    /// Bootstraps initial cluster membership across the provided voting peers.
    ///
    /// Call once on one Edge voter when creating a fresh 3-voter cluster.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::InvalidConfig`] if `peers` is empty or contains duplicate IDs,
    /// or [`HaError::Raft`] if initialization fails.
    pub async fn initialize_cluster(&self, peers: &[PeerInfo]) -> Result<(), HaError> {
        if peers.is_empty() {
            return Err(HaError::InvalidConfig(
                "cluster membership must contain at least one peer".to_owned(),
            ));
        }
        let mut nodes = BTreeMap::new();
        for peer in peers {
            if peer.node_id == 0 {
                return Err(HaError::InvalidConfig(
                    "peer node_id must be non-zero".to_owned(),
                ));
            }
            if nodes.insert(peer.node_id, HaRaftNode::from(peer)).is_some() {
                return Err(HaError::InvalidConfig(format!(
                    "duplicate peer node_id {}",
                    peer.node_id
                )));
            }
        }
        self.inner
            .raft
            .initialize(nodes)
            .await
            .map_err(|err| HaError::Raft(format!("failed to initialize cluster: {err}")))
    }

    /// Awaits until this node observes any active Raft leader, or until `timeout` expires.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::Timeout`] if no leader is elected before `timeout`.
    pub async fn wait_for_leader(&self, timeout: Duration) -> Result<LeadershipEvent, HaError> {
        let mut sub = self.subscribe_leadership();
        let current = sub.current();
        if current.leader_id.is_some() {
            return Ok(current);
        }
        tokio::time::timeout(timeout, async move {
            loop {
                let event = sub.changed().await?;
                if event.leader_id.is_some() {
                    return Ok(event);
                }
            }
        })
        .await
        .map_err(|_| HaError::Timeout("timed out waiting for Raft leader election".to_owned()))?
    }

    /// Awaits until this node itself becomes the active Raft leader, or until `timeout` expires.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::Timeout`] if this node does not become leader before `timeout`.
    pub async fn wait_until_leader(&self, timeout: Duration) -> Result<LeadershipEvent, HaError> {
        let mut sub = self.subscribe_leadership();
        let current = sub.current();
        if current.is_leader() {
            return Ok(current);
        }
        tokio::time::timeout(timeout, async move {
            loop {
                let event = sub.changed().await?;
                if event.is_leader() {
                    return Ok(event);
                }
            }
        })
        .await
        .map_err(|_| {
            HaError::Timeout("timed out waiting for node to become Raft leader".to_owned())
        })?
    }

    /// Awaits until this node observes a leader distinct from `excluded_leader_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::Timeout`] if no new leader is elected before `timeout`.
    pub async fn wait_for_new_leader(
        &self,
        excluded_leader_id: u64,
        timeout: Duration,
    ) -> Result<LeadershipEvent, HaError> {
        let mut sub = self.subscribe_leadership();
        let current = sub.current();
        if current.leader_id.is_some_and(|id| id != excluded_leader_id) {
            return Ok(current);
        }
        tokio::time::timeout(timeout, async move {
            loop {
                let event = sub.changed().await?;
                if event.leader_id.is_some_and(|id| id != excluded_leader_id) {
                    return Ok(event);
                }
            }
        })
        .await
        .map_err(|_| {
            HaError::Timeout(format!(
                "timed out waiting for new leader distinct from {excluded_leader_id}"
            ))
        })?
    }

    /// Awaits until this node's local state machine applies at least `target_index`.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::Timeout`] if `target_index` is not applied before `timeout`.
    pub async fn wait_for_applied_index(
        &self,
        target_index: u64,
        timeout: Duration,
    ) -> Result<u64, HaError> {
        let mut rx = self.inner.inspector.applied_index_receiver();
        let current = *rx.borrow();
        if current >= target_index {
            return Ok(current);
        }
        tokio::time::timeout(timeout, async move {
            loop {
                rx.changed()
                    .await
                    .map_err(|_| HaError::Raft("applied index channel closed".to_owned()))?;
                let val = *rx.borrow_and_update();
                if val >= target_index {
                    return Ok(val);
                }
            }
        })
        .await
        .map_err(|_| {
            HaError::Timeout(format!(
                "timed out waiting for applied log index {target_index}"
            ))
        })?
    }

    /// Returns the number of replicated commands applied to this voter's state machine.
    pub async fn applied_command_count(&self) -> u64 {
        self.inner.inspector.applied_count().await
    }

    /// Returns replicated `QUEUED` or `DISPATCHING` jobs awaiting completion on failover.
    pub async fn pending_jobs(&self) -> Vec<PendingPrintJob> {
        self.inner.inspector.pending_jobs().await
    }

    /// Blocks bidirectional Raft RPC traffic between this node and `peer_id`.
    pub fn isolate_peer(&self, peer_id: u64) {
        self.inner.partition.block_peer(peer_id);
    }

    /// Restores Raft RPC traffic between this node and `peer_id`.
    pub fn heal_peer(&self, peer_id: u64) {
        self.inner.partition.unblock_peer(peer_id);
    }

    /// Submits an arbitrary [`ReplicatedCommand`] through Raft consensus.
    ///
    /// Returns `(committed_log_index, response)` once committed by a quorum and applied.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] when called on a follower, [`HaError::NoQuorum`]
    /// if quorum is unreachable, or [`HaError::Raft`] on consensus error.
    pub async fn propose(
        &self,
        command: ReplicatedCommand,
    ) -> Result<(u64, ReplicatedResponse), HaError> {
        let res = self.inner.raft.client_write(command).await;
        match res {
            Ok(write_resp) => Ok((write_resp.log_id.index(), write_resp.data)),
            Err(RaftError::APIError(ClientWriteError::ForwardToLeader(fwd))) => {
                Err(HaError::NotLeader {
                    leader_id: fwd.leader_id,
                    leader_http_url: fwd.leader_node.and_then(|n| n.http_url),
                })
            }
            Err(err) => Err(HaError::Raft(err.to_string())),
        }
    }

    /// Replicates a Hub-synced Range Lease installation across the quorum.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] on a follower or [`HaError::Edge`] on domain failure.
    pub async fn install_synced_range_lease(
        &self,
        install: SyncedRangeLeaseInstall,
    ) -> Result<SerialLeaseRecord, HaError> {
        let (_, resp) = self
            .propose(ReplicatedCommand::InstallSyncedRangeLease(install))
            .await?;
        match resp {
            ReplicatedResponse::RangeLeaseInstalled(rec) => Ok(rec),
            ReplicatedResponse::DomainError { message } => {
                Err(HaError::Edge(EdgeError::BadRequest(message)))
            }
            other => Err(HaError::Raft(format!("unexpected response: {other:?}"))),
        }
    }

    /// Replicates a deterministic SSCC-18 serial allocation across the quorum.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] on a follower or [`HaError::Edge`] if leases are exhausted.
    pub async fn allocate_serials(
        &self,
        request: SsccAllocateRequest,
        edge_node_id: impl Into<String>,
    ) -> Result<SsccAllocateResponse, HaError> {
        let (_, resp) = self
            .propose(ReplicatedCommand::AllocateSerials {
                request,
                edge_node_id: edge_node_id.into(),
            })
            .await?;
        match resp {
            ReplicatedResponse::SerialsAllocated(alloc) => Ok(alloc),
            ReplicatedResponse::DomainError { message } => {
                Err(HaError::Edge(EdgeError::ServiceUnavailable(message)))
            }
            other => Err(HaError::Raft(format!("unexpected response: {other:?}"))),
        }
    }

    /// Replicates a Hub-synced template and commit installation across the quorum.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] on a follower or [`HaError::Edge`] on hash mismatch.
    pub async fn install_synced_template(
        &self,
        install: SyncedTemplateInstall,
    ) -> Result<TemplateRecord, HaError> {
        let (_, resp) = self
            .propose(ReplicatedCommand::InstallSyncedTemplate(install))
            .await?;
        match resp {
            ReplicatedResponse::TemplateInstalled(rec) => Ok(rec),
            ReplicatedResponse::DomainError { message } => {
                Err(HaError::Edge(EdgeError::BadRequest(message)))
            }
            other => Err(HaError::Raft(format!("unexpected response: {other:?}"))),
        }
    }

    /// Replicates a Hub-synced fragment and commit installation across the quorum.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] on a follower or [`HaError::Edge`] on hash mismatch.
    pub async fn install_synced_fragment(
        &self,
        install: SyncedFragmentInstall,
    ) -> Result<FragmentRecord, HaError> {
        let (_, resp) = self
            .propose(ReplicatedCommand::InstallSyncedFragment(install))
            .await?;
        match resp {
            ReplicatedResponse::FragmentInstalled(rec) => Ok(rec),
            ReplicatedResponse::DomainError { message } => {
                Err(HaError::Edge(EdgeError::BadRequest(message)))
            }
            other => Err(HaError::Raft(format!("unexpected response: {other:?}"))),
        }
    }

    /// Replicates printer pool creation across the quorum.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] on a follower or [`HaError::Edge`] on conflict.
    pub async fn create_printer_pool(
        &self,
        input: CreatePrinterPoolInput,
    ) -> Result<PrinterPoolRecord, HaError> {
        let (_, resp) = self
            .propose(ReplicatedCommand::CreatePrinterPool(input))
            .await?;
        match resp {
            ReplicatedResponse::PrinterPoolCreated(rec) => Ok(rec),
            ReplicatedResponse::DomainError { message } => {
                Err(HaError::Edge(EdgeError::BadRequest(message)))
            }
            other => Err(HaError::Raft(format!("unexpected response: {other:?}"))),
        }
    }

    /// Replicates printer endpoint creation across the quorum.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] on a follower or [`HaError::Edge`] on conflict.
    pub async fn create_printer_endpoint(
        &self,
        input: CreatePrinterEndpointInput,
    ) -> Result<PrinterEndpointRecord, HaError> {
        let (_, resp) = self
            .propose(ReplicatedCommand::CreatePrinterEndpoint(input))
            .await?;
        match resp {
            ReplicatedResponse::PrinterEndpointCreated(rec) => Ok(rec),
            ReplicatedResponse::DomainError { message } => {
                Err(HaError::Edge(EdgeError::BadRequest(message)))
            }
            other => Err(HaError::Raft(format!("unexpected response: {other:?}"))),
        }
    }

    /// Replicates a print job reservation in `DISPATCHING` state across the quorum.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] on a follower or [`HaError::Raft`] on consensus failure.
    pub async fn reserve_print_job(
        &self,
        input: ReservePrintJobInput,
        raw_payload: Option<String>,
        allocated_serials: Vec<String>,
    ) -> Result<(u64, ReplicatedResponse), HaError> {
        self.propose(ReplicatedCommand::ReservePrintJob {
            input: input.into(),
            raw_payload,
            allocated_serials,
        })
        .await
    }

    /// Replicates print job completion by `idempotency_key` across the quorum.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] on a follower or [`HaError::Edge`] if unknown.
    pub async fn complete_print_job(
        &self,
        idempotency_key: impl Into<String>,
        printer_endpoint_id: Option<String>,
        printed_count: u32,
    ) -> Result<u64, HaError> {
        let (idx, resp) = self
            .propose(ReplicatedCommand::CompletePrintJob {
                idempotency_key: idempotency_key.into(),
                printer_endpoint_id,
                printed_count,
            })
            .await?;
        match resp {
            ReplicatedResponse::PrintJobUpdated => Ok(idx),
            ReplicatedResponse::DomainError { message } => {
                Err(HaError::Edge(EdgeError::NotFound(message)))
            }
            other => Err(HaError::Raft(format!("unexpected response: {other:?}"))),
        }
    }

    /// Replicates a `print_ledger` entry append across the quorum.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] on a follower or [`HaError::Edge`] on storage failure.
    pub async fn append_ledger_event(
        &self,
        event: ReplicatedLedgerEvent,
    ) -> Result<(u64, u64, String), HaError> {
        let (idx, resp) = self
            .propose(ReplicatedCommand::AppendLedgerEvent(event))
            .await?;
        match resp {
            ReplicatedResponse::LedgerAppended {
                seq_no,
                entry_hash_hex,
            } => Ok((idx, seq_no, entry_hash_hex)),
            ReplicatedResponse::DomainError { message } => {
                Err(HaError::Edge(EdgeError::Storage(message)))
            }
            other => Err(HaError::Raft(format!("unexpected response: {other:?}"))),
        }
    }

    /// Replicates a composite PQC seal checkpoint across the quorum.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] on a follower or [`HaError::Edge`] on storage failure.
    pub async fn seal_ledger(&self, reason: ReplicatedSealReason) -> Result<Option<u64>, HaError> {
        let (_, resp) = self
            .propose(ReplicatedCommand::SealLedger { reason })
            .await?;
        match resp {
            ReplicatedResponse::LedgerSealed { seq_no } => Ok(seq_no),
            ReplicatedResponse::DomainError { message } => {
                Err(HaError::Edge(EdgeError::Storage(message)))
            }
            other => Err(HaError::Raft(format!("unexpected response: {other:?}"))),
        }
    }

    /// Gracefully shuts down the Raft consensus runtime and inter-node RPC server.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::Raft`] if `openraft` reports a shutdown error.
    pub async fn shutdown(&self) -> Result<(), HaError> {
        let lifecycle = {
            let mut guard = self.inner.lifecycle.lock().await;
            guard.take()
        };
        if let Some(lc) = lifecycle {
            lc.rpc_server.shutdown();
            lc.watcher_join.abort();
        }
        self.inner
            .raft
            .shutdown()
            .await
            .map_err(|err| HaError::Raft(format!("raft shutdown failed: {err}")))
    }

    /// Replicates a print job failure transition across the quorum.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::NotLeader`] on a follower or [`HaError::Edge`] if unknown.
    pub async fn fail_print_job(
        &self,
        idempotency_key: impl Into<String>,
        error_message: impl Into<String>,
    ) -> Result<u64, HaError> {
        let (idx, resp) = self
            .propose(ReplicatedCommand::FailPrintJob {
                idempotency_key: idempotency_key.into(),
                error_message: error_message.into(),
            })
            .await?;
        match resp {
            ReplicatedResponse::PrintJobUpdated => Ok(idx),
            ReplicatedResponse::DomainError { message } => {
                Err(HaError::Edge(EdgeError::NotFound(message)))
            }
            other => Err(HaError::Raft(format!("unexpected response: {other:?}"))),
        }
    }
}

/// Neutral [`ReplicatedWritePort`] routing `EdgeServer` writes through Raft consensus.
#[derive(Debug, Clone)]
pub struct HaReplicatedWritePort {
    ha: Arc<OnceLock<HaNodeHandle>>,
}

impl HaReplicatedWritePort {
    /// Creates a write replication port attached to an active [`HaNodeHandle`].
    #[must_use]
    pub fn new(ha: HaNodeHandle) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(ha);
        Self { ha: Arc::new(cell) }
    }

    /// Creates an unbound write port attached immediately after [`HaNode::start_with_ports`].
    #[must_use]
    pub fn unbound() -> Self {
        Self {
            ha: Arc::new(OnceLock::new()),
        }
    }

    /// Attaches the active [`HaNodeHandle`] to an unbound port (idempotent).
    pub fn attach(&self, ha: HaNodeHandle) {
        let _ = self.ha.set(ha);
    }

    fn require_ha(&self) -> Result<HaNodeHandle, EdgeError> {
        self.ha.get().cloned().ok_or_else(|| {
            EdgeError::ServiceUnavailable("HA Raft node is still initializing".to_owned())
        })
    }
}

fn map_ha_err_to_edge(err: HaError) -> EdgeError {
    match err {
        HaError::Edge(edge_err) => edge_err,
        HaError::NotLeader {
            leader_http_url, ..
        } => {
            let detail = leader_http_url.map_or_else(
                || "node is a passive follower; writes must go to the cluster leader".to_owned(),
                |url| format!("node is a passive follower; retry against leader `{url}`"),
            );
            EdgeError::ServiceUnavailable(detail)
        }
        HaError::NoQuorum(reason) => {
            EdgeError::ServiceUnavailable(format!("cluster quorum unavailable: {reason}"))
        }
        other => EdgeError::Storage(other.to_string()),
    }
}

impl ReplicatedWritePort for HaReplicatedWritePort {
    fn reserve_print_job(
        &self,
        input: ReservePrintJobInput,
    ) -> ReplicatedWriteFuture<'_, IdempotencyReservation> {
        let ha_res = self.require_ha();
        Box::pin(async move {
            let ha = ha_res?;
            let (_, resp) = ha
                .reserve_print_job(input, None, Vec::new())
                .await
                .map_err(map_ha_err_to_edge)?;
            match resp {
                ReplicatedResponse::PrintJobCreated(rec) => {
                    Ok(IdempotencyReservation::Created(rec))
                }
                ReplicatedResponse::PrintJobReplayed(rec) => {
                    Ok(IdempotencyReservation::Replay(rec))
                }
                ReplicatedResponse::PrintJobConflict { existing_job_id } => {
                    Ok(IdempotencyReservation::Conflict { existing_job_id })
                }
                ReplicatedResponse::DomainError { message } => Err(EdgeError::BadRequest(message)),
                other => Err(EdgeError::Storage(format!(
                    "unexpected reserve_print_job response: {other:?}"
                ))),
            }
        })
    }

    fn complete_print_job<'a>(
        &'a self,
        idempotency_key: &'a str,
        printer_endpoint_id: Option<&'a str>,
        printed_count: u32,
    ) -> ReplicatedWriteFuture<'a, ()> {
        let ha_res = self.require_ha();
        let key = idempotency_key.to_owned();
        let endpoint = printer_endpoint_id.map(str::to_owned);
        Box::pin(async move {
            let ha = ha_res?;
            ha.complete_print_job(key, endpoint, printed_count)
                .await
                .map_err(map_ha_err_to_edge)?;
            Ok(())
        })
    }

    fn fail_print_job<'a>(
        &'a self,
        idempotency_key: &'a str,
        error_message: &'a str,
    ) -> ReplicatedWriteFuture<'a, ()> {
        let ha_res = self.require_ha();
        let key = idempotency_key.to_owned();
        let msg = error_message.to_owned();
        Box::pin(async move {
            let ha = ha_res?;
            ha.fail_print_job(key, msg)
                .await
                .map_err(map_ha_err_to_edge)?;
            Ok(())
        })
    }

    fn append_ledger_event(
        &self,
        input: LedgerEventInput,
        job_idempotency_key: Option<String>,
    ) -> ReplicatedWriteFuture<'_, ReplicatedLedgerReceipt> {
        let ha_res = self.require_ha();
        Box::pin(async move {
            let ha = ha_res?;
            let event = ReplicatedLedgerEvent {
                event_id: input.event_id,
                event_type: input.event_type,
                job_id: input.job_id,
                job_idempotency_key,
                actor_id: input.actor_id,
                payload: input
                    .payload
                    .into_iter()
                    .map(|(k, v)| (k, ReplicatedCborValue::from_cbor_value(v)))
                    .collect(),
            };
            let (_, seq_no, entry_hash_hex) = ha
                .append_ledger_event(event)
                .await
                .map_err(map_ha_err_to_edge)?;
            Ok(ReplicatedLedgerReceipt {
                seq_no,
                entry_hash_hex,
            })
        })
    }

    fn allocate_serials<'a>(
        &'a self,
        request: &'a SsccAllocateRequest,
        edge_node_id: &'a str,
    ) -> ReplicatedWriteFuture<'a, SsccAllocateResponse> {
        let ha_res = self.require_ha();
        let req_owned = request.clone();
        let node_id_owned = edge_node_id.to_owned();
        Box::pin(async move {
            let ha = ha_res?;
            ha.allocate_serials(req_owned, node_id_owned)
                .await
                .map_err(map_ha_err_to_edge)
        })
    }
}
