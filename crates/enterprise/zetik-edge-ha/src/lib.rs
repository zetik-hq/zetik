//! Active/Passive Edge HA Cluster built on pure-Rust Raft consensus.

// Rust guideline compliant 2026-10-09

pub mod command;
pub mod config;
pub mod error;
mod log_store;
mod network;
pub mod node;
pub mod proxy;
mod raft_types;
pub mod recovery;
mod state_machine;

#[doc(inline)]
pub use command::{
    PendingPrintJob, ReplicatedCborValue, ReplicatedCommand, ReplicatedLedgerEvent,
    ReplicatedPrintJobInput, ReplicatedResponse, ReplicatedSealReason,
};
#[doc(inline)]
pub use config::{
    DEFAULT_ELECTION_TIMEOUT_MAX_MS, DEFAULT_ELECTION_TIMEOUT_MIN_MS,
    DEFAULT_HEARTBEAT_INTERVAL_MS, HaNodeConfig, HaTimerConfig, LeadershipEvent,
    LeadershipSubscription, MAX_RAFT_RPC_PAYLOAD_BYTES, NodeRole, PeerInfo,
};
#[doc(inline)]
pub use error::HaError;
#[doc(inline)]
pub use node::{
    HaClusterStatus, HaLeadershipGate, HaMutationGuardHook, HaNode, HaNodeHandle, HaPrewiredPorts,
    HaReplicatedWritePort, HaSyncInstallPort,
};
#[doc(inline)]
pub use proxy::{
    DEFAULT_PROXY_FAILOVER_TIMEOUT_MS, LanLeaderProxy, LanLeaderProxyConfig, LanLeaderProxyHandle,
    MAX_PROXY_BODY_BYTES,
};
#[doc(inline)]
pub use recovery::{FailoverRecoveryReport, resume_pending_jobs};
