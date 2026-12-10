//! Internal `openraft` type configuration isolated from the public API.

// Rust guideline compliant 2026-10-09

use std::io::Cursor;

use serde::{Deserialize, Serialize};

use crate::command::{ReplicatedCommand, ReplicatedResponse};
use crate::config::{NodeRole, PeerInfo};

/// Internal node metadata stored in `openraft` cluster membership.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct HaRaftNode {
    /// Inter-node Raft RPC address (`host:port`).
    pub(crate) raft_addr: String,
    /// Optional shop-floor HTTP URL (`None` for an `Edge Witness`).
    pub(crate) http_url: Option<String>,
    /// Role of this cluster member.
    pub(crate) role: Option<NodeRole>,
}

impl From<&PeerInfo> for HaRaftNode {
    fn from(peer: &PeerInfo) -> Self {
        Self {
            raft_addr: peer.raft_addr.clone(),
            http_url: peer.http_url.clone(),
            role: Some(peer.role),
        }
    }
}

impl std::fmt::Display for HaRaftNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HaRaftNode(raft_addr={})", self.raft_addr)
    }
}

openraft::declare_raft_types!(
    pub(crate) HaTypeConfig:
        D = ReplicatedCommand,
        R = ReplicatedResponse,
        NodeId = u64,
        Node = HaRaftNode,
);

/// Type alias for the internal `openraft::Raft` handle.
pub(crate) type HaRaft = openraft::Raft<HaTypeConfig, crate::state_machine::HaStateMachine>;

/// Type alias for opaque in-memory snapshot bytes.
pub(crate) type HaSnapshotData = Cursor<Vec<u8>>;
