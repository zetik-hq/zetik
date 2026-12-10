//! Configuration and leadership notification types for Edge HA Clusters.

// Rust guideline compliant 2026-10-09

use std::fmt::{Debug, Formatter};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use zetik_edge::LeadershipState;

use crate::error::HaError;

/// Default Raft heartbeat interval in milliseconds for factory LANs.
pub const DEFAULT_HEARTBEAT_INTERVAL_MS: u64 = 50;

/// Default minimum Raft election timeout in milliseconds for `< 500 ms` failover.
pub const DEFAULT_ELECTION_TIMEOUT_MIN_MS: u64 = 150;

/// Default maximum Raft election timeout in milliseconds for `< 500 ms` failover.
pub const DEFAULT_ELECTION_TIMEOUT_MAX_MS: u64 = 250;

/// Maximum accepted byte length of an inter-node Raft RPC payload (4 MiB).
pub const MAX_RAFT_RPC_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;

/// Voting role of a node within an Edge HA Cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NodeRole {
    /// Full Edge voter replicating domain state into SQLite WAL and owning printers.
    Edge,
    /// Lightweight `Edge Witness` voter participating in quorum without a spooler.
    Witness,
}

/// Static peer descriptor for initializing a 3-voter Edge HA Cluster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerInfo {
    /// Unique numeric Raft voter identifier (must be non-zero).
    pub node_id: u64,
    /// Inter-node Raft RPC address (`host:port`).
    pub raft_addr: String,
    /// Advertised shop-floor HTTP base URL (`None` for an `Edge Witness`).
    pub http_url: Option<String>,
    /// Role of this peer in the cluster.
    pub role: NodeRole,
}

/// Tuned LAN Raft heartbeat and election timer configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HaTimerConfig {
    /// Leader heartbeat interval in milliseconds.
    pub heartbeat_interval_ms: u64,
    /// Lower bound of the randomized election timeout in milliseconds.
    pub election_timeout_min_ms: u64,
    /// Upper bound of the randomized election timeout in milliseconds.
    pub election_timeout_max_ms: u64,
}

impl Default for HaTimerConfig {
    fn default() -> Self {
        Self {
            heartbeat_interval_ms: DEFAULT_HEARTBEAT_INTERVAL_MS,
            election_timeout_min_ms: DEFAULT_ELECTION_TIMEOUT_MIN_MS,
            election_timeout_max_ms: DEFAULT_ELECTION_TIMEOUT_MAX_MS,
        }
    }
}

impl HaTimerConfig {
    /// Validates that heartbeat and election timeout intervals are well-ordered.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::InvalidConfig`] when any timer bound is zero or misordered.
    pub fn validate(&self) -> Result<(), HaError> {
        if self.heartbeat_interval_ms == 0 {
            return Err(HaError::InvalidConfig(
                "heartbeat_interval_ms must be greater than zero".to_owned(),
            ));
        }
        if self.election_timeout_min_ms <= self.heartbeat_interval_ms {
            return Err(HaError::InvalidConfig(
                "election_timeout_min_ms must exceed heartbeat_interval_ms".to_owned(),
            ));
        }
        if self.election_timeout_max_ms < self.election_timeout_min_ms {
            return Err(HaError::InvalidConfig(
                "election_timeout_max_ms must be >= election_timeout_min_ms".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Configuration for starting one Edge HA Cluster voter node.
#[derive(Clone, PartialEq, Eq)]
pub struct HaNodeConfig {
    /// Logical cluster name for diagnostics.
    pub cluster_name: String,
    /// Unique numeric Raft voter identifier (must be non-zero).
    pub node_id: u64,
    /// Role of this node (`Edge` or `Witness`).
    pub role: NodeRole,
    /// Local TCP bind address for inter-node Raft RPCs (loopback by default).
    pub raft_bind_addr: SocketAddr,
    /// Optional advertised HTTP base URL for shop-floor traffic (`None` for Witness).
    pub advertised_http_url: Option<String>,
    /// Tuned LAN heartbeat and election timers.
    pub timers: HaTimerConfig,
    /// Maximum byte length accepted for incoming and outgoing Raft RPC payloads.
    pub max_rpc_payload_bytes: usize,
    /// Optional 32-byte HMAC-SHA256 shared secret authenticating `/raft/*` RPCs.
    ///
    /// Required whenever `raft_bind_addr` is non-loopback; redacted in `Debug`.
    pub cluster_auth_secret: Option<[u8; 32]>,
}

impl Debug for HaNodeConfig {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HaNodeConfig")
            .field("cluster_name", &self.cluster_name)
            .field("node_id", &self.node_id)
            .field("role", &self.role)
            .field("raft_bind_addr", &self.raft_bind_addr)
            .field("advertised_http_url", &self.advertised_http_url)
            .field("timers", &self.timers)
            .field("max_rpc_payload_bytes", &self.max_rpc_payload_bytes)
            .field(
                "cluster_auth_secret",
                &self.cluster_auth_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

impl HaNodeConfig {
    /// Creates a loopback configuration for a full `Edge` voter node.
    #[must_use]
    pub fn edge(cluster_name: impl Into<String>, node_id: u64) -> Self {
        Self {
            cluster_name: cluster_name.into(),
            node_id,
            role: NodeRole::Edge,
            raft_bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            advertised_http_url: None,
            timers: HaTimerConfig::default(),
            max_rpc_payload_bytes: MAX_RAFT_RPC_PAYLOAD_BYTES,
            cluster_auth_secret: None,
        }
    }

    /// Creates a loopback configuration for a lightweight `Edge Witness` voter.
    #[must_use]
    pub fn witness(cluster_name: impl Into<String>, node_id: u64) -> Self {
        Self {
            cluster_name: cluster_name.into(),
            node_id,
            role: NodeRole::Witness,
            raft_bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            advertised_http_url: None,
            timers: HaTimerConfig::default(),
            max_rpc_payload_bytes: MAX_RAFT_RPC_PAYLOAD_BYTES,
            cluster_auth_secret: None,
        }
    }

    /// Validates all fields of this node configuration.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::InvalidConfig`] if any field violates cluster invariants.
    pub fn validate(&self) -> Result<(), HaError> {
        if self.cluster_name.trim().is_empty() {
            return Err(HaError::InvalidConfig(
                "cluster_name must not be empty".to_owned(),
            ));
        }
        if self.node_id == 0 {
            return Err(HaError::InvalidConfig(
                "node_id must be non-zero".to_owned(),
            ));
        }
        if self.max_rpc_payload_bytes < 1024 {
            return Err(HaError::InvalidConfig(
                "max_rpc_payload_bytes must be at least 1024 bytes".to_owned(),
            ));
        }
        if self.role == NodeRole::Witness && self.advertised_http_url.is_some() {
            return Err(HaError::InvalidConfig(
                "witness node must not advertise a shop-floor HTTP URL".to_owned(),
            ));
        }
        if !self.raft_bind_addr.ip().is_loopback() && self.cluster_auth_secret.is_none() {
            return Err(HaError::InvalidConfig(
                "cluster_auth_secret is required when raft_bind_addr is non-loopback".to_owned(),
            ));
        }
        self.timers.validate()
    }
}

/// Snapshot of a node's cluster leadership state emitted on leadership changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeadershipEvent {
    /// Current Raft election term.
    pub term: u64,
    /// Neutral `zetik-edge` leadership state (`Leader`, `Follower`, or `Unavailable`).
    pub state: LeadershipState,
    /// Active Raft leader node identifier, if known.
    pub leader_id: Option<u64>,
    /// Active leader's advertised shop-floor HTTP base URL, if known.
    pub leader_http_url: Option<String>,
}

impl LeadershipEvent {
    /// Returns `true` when this node is currently the active Raft leader.
    #[must_use]
    pub fn is_leader(&self) -> bool {
        matches!(self.state, LeadershipState::Leader)
    }
}

/// Owned subscription handle delivering Raft leadership change notifications.
///
/// Enterprise runtimes (`zetik-edge-enterprise`) use this stream so only the
/// active Raft leader maintains the Hub bidirectional gRPC sync session.
#[derive(Debug, Clone)]
pub struct LeadershipSubscription {
    rx: watch::Receiver<LeadershipEvent>,
}

impl LeadershipSubscription {
    pub(crate) fn new(rx: watch::Receiver<LeadershipEvent>) -> Self {
        Self { rx }
    }

    /// Returns the most recently observed leadership event without blocking.
    #[must_use]
    pub fn current(&self) -> LeadershipEvent {
        self.rx.borrow().clone()
    }

    /// Awaits the next leadership state transition.
    ///
    /// # Errors
    ///
    /// Returns [`HaError::Raft`] when the underlying HA node has shut down.
    pub async fn changed(&mut self) -> Result<LeadershipEvent, HaError> {
        self.rx
            .changed()
            .await
            .map_err(|_| HaError::Raft("leadership watch channel closed".to_owned()))?;
        Ok(self.rx.borrow_and_update().clone())
    }
}
