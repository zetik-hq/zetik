//! Neutral Open Core extension ports for clustering, sync, and serial leases.
//!
//! This module defines pure trait interfaces and owned DTOs that allow external
//! Enterprise crates (`zetik-edge-ha`, `zetik-edge-enterprise`) to compose around
//! the Community `zetik-edge` runtime without introducing any dependency from
//! `zetik-edge` onto `crates/enterprise/*`.
//!
//! Every port ships with a zero-overhead Community default implementation so
//! standalone deployments run identically with no external orchestration.

// Rust guideline compliant 2026-10-09

use std::fmt::Debug;
use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};

use crate::error::EdgeError;
use crate::ledger::LedgerEventInput;
use crate::models::{
    FragmentRecord, IdempotencyReservation, LifecycleState, ReservePrintJobInput,
    SerialLeaseRecord, TemplateRecord,
};
use crate::ot::{OtIdempotencyStateRecord, UpsertOtIdempotencyStateInput};
use crate::sscc::{SsccAllocateRequest, SsccAllocateResponse};

/// Cluster leadership state reported by a [`LeadershipGate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum LeadershipState {
    /// Node is the active leader (or standalone) and accepts mutations.
    Leader,
    /// Node is a passive follower and rejects mutating requests.
    Follower {
        /// Optional HTTP base URL or host:port hint for the active leader.
        leader_hint: Option<String>,
    },
    /// Quorum is unavailable and writes cannot be safely committed.
    Unavailable {
        /// Human-readable reason explaining why writes are blocked.
        reason: String,
    },
}

/// Neutral port gating mutating operations on cluster leadership.
pub trait LeadershipGate: Debug + Send + Sync {
    /// Returns the node's current leadership state.
    fn state(&self) -> LeadershipState;

    /// Verifies that this node may accept mutating operations right now.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ServiceUnavailable`] when this node is a follower or lacks quorum.
    fn require_leader(&self) -> Result<(), EdgeError> {
        match self.state() {
            LeadershipState::Leader => Ok(()),
            LeadershipState::Follower { leader_hint } => {
                let detail = leader_hint.map_or_else(
                    || {
                        "node is a passive follower; writes must go to the cluster leader"
                            .to_owned()
                    },
                    |hint| format!("node is a passive follower; retry against leader `{hint}`"),
                );
                Err(EdgeError::ServiceUnavailable(detail))
            }
            LeadershipState::Unavailable { reason } => Err(EdgeError::ServiceUnavailable(format!(
                "cluster leadership unavailable: {reason}"
            ))),
        }
    }
}

/// Default Community leadership gate treating the node as a standalone leader.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct StandaloneLeadershipGate;

impl LeadershipGate for StandaloneLeadershipGate {
    fn state(&self) -> LeadershipState {
        LeadershipState::Leader
    }
}

/// Critical domain mutation intercepted before or after local SQLite commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum DomainMutation {
    /// Serial lease cursor advanced during serial allocation.
    SerialLeaseConsumed {
        /// Serial pool identifier.
        pool_id: String,
        /// Lease identifier whose cursor advanced.
        lease_id: String,
        /// First allocated serial number.
        start_serial: i64,
        /// Number of allocated serials.
        quantity: u32,
        /// New cursor value after allocation.
        new_cursor: i64,
        /// Remaining unused serials in this lease.
        remaining_in_lease: i64,
    },
    /// Unused tail of a serial lease reservation was released.
    SerialLeaseTailReleased {
        /// Lease identifier whose cursor was rewound.
        lease_id: String,
        /// Restored cursor value.
        restored_cursor: i64,
    },
    /// Synced Range Lease installed from a Control Plane.
    SerialLeaseInstalled {
        /// Serial pool identifier.
        pool_id: String,
        /// Installed lease identifier.
        lease_id: String,
        /// Inclusive start of the leased range.
        range_start: i64,
        /// Inclusive end of the leased range.
        range_end: i64,
    },
    /// Print job reserved or transitioned to a new status.
    PrintJobTransition {
        /// Stable print job identifier.
        job_id: String,
        /// Target printer pool identifier.
        pool_id: String,
        /// New print job status (`QUEUED`, `DISPATCHING`, `PAUSED`, `COMPLETED`, `FAILED`, `CANCELLED`).
        status: String,
        /// Printed label count recorded for this transition.
        printed_count: u32,
    },
    /// Append-only `print_ledger` entry persisted.
    LedgerEntryAppended {
        /// Monotonic ledger sequence number.
        seq_no: u64,
        /// Event type recorded in the ledger.
        event_type: String,
        /// Optional print job identifier associated with the entry.
        job_id: Option<String>,
        /// Canonical 64-byte `SHA-512` entry hash as lowercase hex.
        entry_hash_hex: String,
    },
    /// Template or template commit created or synced.
    TemplateSynced {
        /// Template identifier.
        template_id: String,
        /// Optional commit identifier installed or activated.
        commit_id: Option<String>,
        /// Lifecycle state of the template.
        lifecycle_state: LifecycleState,
    },
    /// Fragment or fragment commit synced.
    FragmentSynced {
        /// Fragment identifier.
        fragment_id: String,
        /// Optional commit identifier installed or activated.
        commit_id: Option<String>,
        /// Lifecycle state of the fragment.
        lifecycle_state: LifecycleState,
    },
    /// Operational configuration mutated (printer pool, endpoint, MQTT, watched folder, serial pool).
    ConfigUpdated {
        /// Logical resource kind (for example `"printer_pool"` or `"mqtt_config"`).
        resource_kind: String,
        /// Identifier of the mutated resource.
        resource_id: String,
    },
}

/// Neutral hook intercepting critical domain mutations for replication or sync.
///
/// Implementations must not synchronously re-enter `EdgeStore` write methods from
/// inside `before_mutation` or `after_mutation` because callbacks execute on the
/// single-writer actor thread.
pub trait DomainMutationHook: Debug + Send + Sync {
    /// Invoked inside the write transaction immediately before SQLite commit.
    ///
    /// Returning an error aborts and rolls back the SQLite transaction.
    ///
    /// # Errors
    ///
    /// Returns an [`EdgeError`] to reject the mutation before it commits.
    fn before_mutation(&self, _mutation: &DomainMutation) -> Result<(), EdgeError> {
        Ok(())
    }

    /// Invoked immediately after a critical mutation commits to SQLite.
    fn after_mutation(&self, _mutation: &DomainMutation) {}
}

/// Default Community mutation hook performing no interception.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NoopDomainMutationHook;

impl DomainMutationHook for NoopDomainMutationHook {}

/// Allocation mode governing how a `serial_pools` entry obtains serial ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SerialPoolMode {
    /// Standalone edge may self-allocate local ranges when active leases run dry.
    LocalAutonomous,
    /// Control Plane manages ranges; local self-allocation is strictly forbidden.
    HubManaged,
}

/// Neutral policy deciding whether a serial pool is locally or Hub-managed.
pub trait SerialPoolPolicy: Debug + Send + Sync {
    /// Returns the allocation mode enforced for `pool_id`.
    fn mode_for_pool(&self, pool_id: &str) -> SerialPoolMode;
}

/// Default Community policy allowing standalone local serial range self-allocation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LocalSerialPoolPolicy;

impl SerialPoolPolicy for LocalSerialPoolPolicy {
    fn mode_for_pool(&self, _pool_id: &str) -> SerialPoolMode {
        SerialPoolMode::LocalAutonomous
    }
}

/// Payload for installing or updating a Hub-synced template and commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedTemplateInstall {
    /// Stable template identifier.
    pub template_id: String,
    /// Tenant identifier owning the template.
    pub tenant_id: String,
    /// Unique template slug within the tenant.
    pub slug: String,
    /// Human-readable template name.
    pub name: String,
    /// Template description.
    pub description: String,
    /// Canonical four-state lifecycle of the template.
    pub lifecycle_state: LifecycleState,
    /// Stable commit identifier.
    pub commit_id: String,
    /// Optional parent commit identifier.
    pub parent_commit_id: Option<String>,
    /// Expected 64-byte `SHA-512` digest of `ir_payload`.
    pub content_hash: Vec<u8>,
    /// Canonical IR payload bytes.
    pub ir_payload: Vec<u8>,
    /// Author identifier who created the commit.
    pub author_id: String,
    /// Commit message.
    pub commit_message: String,
    /// Whether to set `commit_id` as the template's `active_commit_id`.
    pub activate: bool,
}

/// Payload for installing or updating a Hub-synced fragment and commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedFragmentInstall {
    /// Stable fragment identifier.
    pub fragment_id: String,
    /// Tenant identifier owning the fragment.
    pub tenant_id: String,
    /// Unique fragment slug within the tenant.
    pub slug: String,
    /// Human-readable fragment name.
    pub name: String,
    /// Canonical four-state lifecycle of the fragment.
    pub lifecycle_state: LifecycleState,
    /// Stable commit identifier.
    pub commit_id: String,
    /// Optional parent commit identifier.
    pub parent_commit_id: Option<String>,
    /// Expected 64-byte `SHA-512` digest of `ir_payload`.
    pub content_hash: Vec<u8>,
    /// Canonical IR payload bytes.
    pub ir_payload: Vec<u8>,
    /// Author identifier who created the commit.
    pub author_id: String,
    /// Commit message.
    pub commit_message: String,
    /// Whether to set `commit_id` as the fragment's `active_commit_id`.
    pub activate: bool,
}

/// Payload for installing an exclusive Hub-allocated Range Lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedRangeLeaseInstall {
    /// Stable lease identifier assigned by the Control Plane.
    pub lease_id: String,
    /// Serial pool identifier.
    pub pool_id: String,
    /// Tenant identifier owning the serial pool.
    pub tenant_id: String,
    /// Human-readable serial pool name.
    pub pool_name: String,
    /// Serial numbering scheme (`SSCC18`, `SGTIN96`, `DPP`, etc.).
    pub scheme: String,
    /// Pool prefix (for example, GS1 company prefix for SSCC-18).
    pub prefix: String,
    /// Maximum serial value permitted for this pool.
    pub max_value: i64,
    /// Edge node identifier holding exclusive ownership of this slice.
    pub edge_node_id: String,
    /// Inclusive start of the leased serial range.
    pub range_start: i64,
    /// Inclusive end of the leased serial range.
    pub range_end: i64,
    /// Advisory UTC RFC 3339 expiration timestamp.
    pub expires_at: String,
}

/// Neutral port for installing Hub-synced templates, fragments, and Range Leases.
pub trait SyncInstallPort: Debug + Send + Sync {
    /// Installs or updates a synced template and its immutable commit.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on hash mismatch or [`EdgeError::Storage`] on failure.
    fn install_synced_template(
        &self,
        install: SyncedTemplateInstall,
    ) -> Result<TemplateRecord, EdgeError>;

    /// Installs or updates a synced fragment and its immutable commit.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on hash mismatch or [`EdgeError::Storage`] on failure.
    fn install_synced_fragment(
        &self,
        install: SyncedFragmentInstall,
    ) -> Result<FragmentRecord, EdgeError>;

    /// Installs an exclusive Range Lease and marks its pool Hub-managed.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid bounds, [`EdgeError::Conflict`] on overlap,
    /// or [`EdgeError::Storage`] on failure.
    fn install_synced_range_lease(
        &self,
        install: SyncedRangeLeaseInstall,
    ) -> Result<SerialLeaseRecord, EdgeError>;
}

/// Default Community no-op sync installer returning synthetic records without persistence.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct NoopSyncInstallPort;

impl SyncInstallPort for NoopSyncInstallPort {
    fn install_synced_template(
        &self,
        install: SyncedTemplateInstall,
    ) -> Result<TemplateRecord, EdgeError> {
        Ok(TemplateRecord {
            id: install.template_id,
            tenant_id: install.tenant_id,
            slug: install.slug,
            name: install.name,
            description: install.description,
            active_commit_id: install.activate.then_some(install.commit_id),
            lifecycle_state: install.lifecycle_state,
            created_at: String::new(),
            updated_at: String::new(),
        })
    }

    fn install_synced_fragment(
        &self,
        install: SyncedFragmentInstall,
    ) -> Result<FragmentRecord, EdgeError> {
        Ok(FragmentRecord {
            id: install.fragment_id,
            tenant_id: install.tenant_id,
            slug: install.slug,
            name: install.name,
            active_commit_id: install.activate.then_some(install.commit_id),
            lifecycle_state: install.lifecycle_state,
            created_at: String::new(),
            updated_at: String::new(),
        })
    }

    fn install_synced_range_lease(
        &self,
        install: SyncedRangeLeaseInstall,
    ) -> Result<SerialLeaseRecord, EdgeError> {
        Ok(SerialLeaseRecord {
            id: install.lease_id,
            pool_id: install.pool_id,
            edge_node_id: install.edge_node_id,
            range_start: install.range_start,
            range_end: install.range_end,
            cursor: install.range_start,
            leased_at: String::new(),
            expires_at: install.expires_at,
            status: "ACTIVE".to_owned(),
        })
    }
}

/// Boxed future type returned by [`ReplicatedWritePort`] operations.
pub type ReplicatedWriteFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, EdgeError>> + Send + 'a>>;

/// Summary receipt returned after appending a replicated `print_ledger` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplicatedLedgerReceipt {
    /// Monotonic ledger sequence number assigned on commit.
    pub seq_no: u64,
    /// Lowercase hex encoding of the 64-byte `SHA-512` entry hash.
    pub entry_hash_hex: String,
}

/// Neutral port routing shop-floor state mutations through consensus replication.
///
/// Standalone Community deployments leave `EdgeServerConfig::replicated_write_port`
/// as `None` and commit directly to local SQLite. HA deployments install a
/// Raft-backed implementation so HTTP mutations replicate before acknowledging.
pub trait ReplicatedWritePort: Debug + Send + Sync {
    /// Reserves a deduplicated print job in `DISPATCHING` state.
    fn reserve_print_job(
        &self,
        input: ReservePrintJobInput,
    ) -> ReplicatedWriteFuture<'_, IdempotencyReservation>;

    /// Marks a reserved print job as `COMPLETED` by its `idempotency_key`.
    fn complete_print_job<'a>(
        &'a self,
        idempotency_key: &'a str,
        printer_endpoint_id: Option<&'a str>,
        printed_count: u32,
    ) -> ReplicatedWriteFuture<'a, ()>;

    /// Marks a reserved print job as `FAILED` by its `idempotency_key`.
    fn fail_print_job<'a>(
        &'a self,
        idempotency_key: &'a str,
        error_message: &'a str,
    ) -> ReplicatedWriteFuture<'a, ()>;

    /// Appends one chained entry to `print_ledger`.
    fn append_ledger_event(
        &self,
        input: LedgerEventInput,
        job_idempotency_key: Option<String>,
    ) -> ReplicatedWriteFuture<'_, ReplicatedLedgerReceipt>;

    /// Deterministically allocates SSCC-18 serials from `serial_leases`.
    fn allocate_serials<'a>(
        &'a self,
        request: &'a SsccAllocateRequest,
        edge_node_id: &'a str,
    ) -> ReplicatedWriteFuture<'a, SsccAllocateResponse>;

    /// Atomically persists per-line OT idempotency replay state.
    fn upsert_ot_idempotency_state(
        &self,
        input: UpsertOtIdempotencyStateInput,
    ) -> ReplicatedWriteFuture<'_, OtIdempotencyStateRecord>;
}
