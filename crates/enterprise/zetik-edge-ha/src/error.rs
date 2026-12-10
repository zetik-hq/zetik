//! Error types for the Edge HA Cluster engine and LAN leader proxy.

// Rust guideline compliant 2026-10-09

use thiserror::Error;
use zetik_edge::EdgeError;

/// Error returned by Edge HA Cluster operations.
#[derive(Debug, Error)]
pub enum HaError {
    /// Configuration parameters failed validation.
    #[error("invalid HA configuration: {0}")]
    InvalidConfig(String),
    /// Write was rejected because this node is not the active Raft leader.
    #[error("node is not the active Raft leader (leader_id={leader_id:?})")]
    NotLeader {
        /// Known current Raft leader node identifier, if any.
        leader_id: Option<u64>,
        /// Optional HTTP base URL of the known leader.
        leader_http_url: Option<String>,
    },
    /// Cluster quorum is unavailable to commit mutations.
    #[error("cluster quorum unavailable: {0}")]
    NoQuorum(String),
    /// Underlying Raft consensus operation failed.
    #[error("raft consensus error: {0}")]
    Raft(String),
    /// Inter-node Raft RPC transport failed or exceeded payload bounds.
    #[error("raft transport error: {0}")]
    Transport(String),
    /// Local storage or state machine persistence failed.
    #[error("raft storage error: {0}")]
    Storage(String),
    /// Underlying `zetik-edge` domain store or server error.
    #[error("edge domain error: {0}")]
    Edge(#[from] EdgeError),
    /// LAN leader proxy could not forward the shop-floor request.
    #[error("leader proxy error: {0}")]
    Proxy(String),
    /// Operation timed out waiting for election, commit, or failover.
    #[error("HA operation timed out: {0}")]
    Timeout(String),
}
