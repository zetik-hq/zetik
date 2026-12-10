//! Offline Range Lease policy, 70% watermark pre-fetch hook, and operator alerts.

// Rust guideline compliant 2026-10-09

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock};

use tokio::sync::{Notify, broadcast, mpsc};
use zetik_edge::{
    DomainMutation, DomainMutationHook, EdgeError, EdgeStore, FragmentRecord, SerialLeaseRecord,
    SerialPoolMode, SerialPoolPolicy, SyncInstallPort, SyncedFragmentInstall,
    SyncedRangeLeaseInstall, SyncedTemplateInstall, TemplateRecord,
};
use zetik_hub::DEFAULT_WATERMARK_PCT;

/// Internal command dispatched from mutation hooks to the active [`crate::HubSyncSession`].
#[derive(Debug, Clone)]
pub(crate) enum SyncCommand {
    RequestRangeLease {
        pool_id: String,
        slice_size: Option<i64>,
        reason: String,
    },
    MigrateStandalonePool {
        pool_id: String,
        high_water_mark: i64,
        slice_size: Option<i64>,
    },
    TriggerLedgerSync,
    TriggerCertificateRenewal {
        force: bool,
    },
    Pause,
    Resume,
}

/// Operator-facing alert emitted by the Edge Enterprise sync and lease runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum OperatorAlert {
    /// Local Range Lease crossed its pre-fetch watermark threshold (default 70%).
    SerialPoolLowWatermark {
        /// Affected serial pool identifier.
        pool_id: String,
        /// Lease identifier that crossed the watermark.
        lease_id: String,
        /// Remaining unused serials in this lease.
        remaining: i64,
        /// Configured watermark threshold percentage.
        watermark_pct: u8,
    },
    /// All local offline Range Leases for `pool_id` are exhausted; printing is blocked.
    SerialPoolExhausted {
        /// Exhausted serial pool identifier.
        pool_id: String,
        /// Human-readable operator action message.
        message: String,
    },
    /// Edge mTLS leaf certificate was automatically renewed over the authenticated channel.
    CertificateRenewed {
        /// Edge node identifier.
        edge_node_id: String,
        /// New RFC 3339 validity end timestamp.
        not_after: String,
    },
    /// Edge node was revoked on `zetik-hub` and sync terminated immediately.
    NodeRevoked {
        /// Revoked Edge node identifier.
        edge_node_id: String,
        /// Revocation detail reported by Hub.
        reason: String,
    },
    /// WAN connection to `zetik-hub` was interrupted; Edge continues printing offline.
    WanDisconnected {
        /// Disconnect reason.
        reason: String,
    },
    /// WAN connection to `zetik-hub` was established or restored.
    WanReconnected {
        /// Negotiated TLS 1.3 key-exchange group (e.g. `"X25519MLKEM768"`).
        negotiated_kx_group: String,
        /// Whether CNSA 2.0 `ML-KEM-1024` payload envelopes are active.
        cnsa_mode: bool,
    },
}

/// Enterprise serial pool policy enforcing Hub-managed exclusive Range Leases.
///
/// Prevents local self-allocation on Hub-managed pools so offline exhaustion strictly
/// blocks serialized printing instead of risking cross-site serial collisions.
#[derive(Debug, Clone)]
pub struct EnterpriseSerialPoolPolicy {
    hub_managed_all: bool,
    hub_managed_pools: Arc<RwLock<BTreeSet<String>>>,
}

impl EnterpriseSerialPoolPolicy {
    /// Creates a policy enforcing `HubManaged` mode on all serial pools.
    #[must_use]
    pub fn hub_managed_all() -> Self {
        Self {
            hub_managed_all: true,
            hub_managed_pools: Arc::new(RwLock::new(BTreeSet::new())),
        }
    }

    /// Creates a policy enforcing `HubManaged` mode only on explicitly registered pools.
    #[must_use]
    pub fn selective(initial_pools: impl IntoIterator<Item = String>) -> Self {
        Self {
            hub_managed_all: false,
            hub_managed_pools: Arc::new(RwLock::new(initial_pools.into_iter().collect())),
        }
    }

    /// Marks `pool_id` as Hub-managed at runtime (for example after standalone migration).
    pub fn mark_hub_managed(&self, pool_id: impl Into<String>) {
        if let Ok(mut guard) = self.hub_managed_pools.write() {
            guard.insert(pool_id.into());
        }
    }
}

impl SerialPoolPolicy for EnterpriseSerialPoolPolicy {
    fn mode_for_pool(&self, pool_id: &str) -> SerialPoolMode {
        if self.hub_managed_all {
            return SerialPoolMode::HubManaged;
        }
        let managed = self
            .hub_managed_pools
            .read()
            .is_ok_and(|g| g.contains(pool_id));
        if managed {
            SerialPoolMode::HubManaged
        } else {
            SerialPoolMode::LocalAutonomous
        }
    }
}

#[derive(Debug, Clone)]
struct TrackedLeaseMeta {
    total_size: i64,
    watermark_pct: u8,
    prefetch_requested: bool,
}

/// Domain mutation hook triggering 70% watermark pre-fetch, alerts, and ledger uploads.
#[derive(Debug, Clone)]
pub struct EnterpriseMutationHook {
    alerts_tx: broadcast::Sender<OperatorAlert>,
    cmd_tx: Arc<RwLock<Option<mpsc::Sender<SyncCommand>>>>,
    ledger_wake: Arc<Notify>,
    leases: Arc<RwLock<BTreeMap<String, TrackedLeaseMeta>>>,
    pool_watermarks: Arc<RwLock<BTreeMap<String, u8>>>,
}

impl EnterpriseMutationHook {
    /// Creates a new mutation hook wired to an operator alert channel.
    #[must_use]
    pub fn new() -> Self {
        let (alerts_tx, _) = broadcast::channel(128);
        Self {
            alerts_tx,
            cmd_tx: Arc::new(RwLock::new(None)),
            ledger_wake: Arc::new(Notify::new()),
            leases: Arc::new(RwLock::new(BTreeMap::new())),
            pool_watermarks: Arc::new(RwLock::new(BTreeMap::new())),
        }
    }

    /// Subscribes to operator alerts emitted by lease monitoring and Hub sync.
    #[must_use]
    pub fn subscribe_alerts(&self) -> broadcast::Receiver<OperatorAlert> {
        self.alerts_tx.subscribe()
    }

    /// Emits an [`OperatorAlert`] to all active subscribers.
    pub fn emit_alert(&self, alert: OperatorAlert) {
        let _ = self.alerts_tx.send(alert);
    }

    /// Registers a newly installed Range Lease's size and watermark threshold.
    pub fn register_lease(
        &self,
        pool_id: &str,
        lease_id: &str,
        range_start: i64,
        range_end: i64,
        watermark_pct: u8,
    ) {
        let total_size = range_end
            .saturating_sub(range_start)
            .saturating_add(1)
            .max(1);
        let pct = watermark_pct.clamp(1, 99);
        if let Ok(mut guard) = self.pool_watermarks.write() {
            guard.insert(pool_id.to_owned(), pct);
        }
        if let Ok(mut guard) = self.leases.write() {
            guard.insert(
                lease_id.to_owned(),
                TrackedLeaseMeta {
                    total_size,
                    watermark_pct: pct,
                    prefetch_requested: false,
                },
            );
        }
    }

    pub(crate) fn attach_command_channel(&self, tx: mpsc::Sender<SyncCommand>) {
        if let Ok(mut guard) = self.cmd_tx.write() {
            *guard = Some(tx);
        }
    }

    pub(crate) fn ledger_wake_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.ledger_wake)
    }

    fn dispatch_command(&self, cmd: SyncCommand) {
        if let Ok(guard) = self.cmd_tx.read()
            && let Some(tx) = guard.as_ref()
        {
            let _ = tx.try_send(cmd);
        }
    }
}

impl Default for EnterpriseMutationHook {
    fn default() -> Self {
        Self::new()
    }
}

impl DomainMutationHook for EnterpriseMutationHook {
    fn after_mutation(&self, mutation: &DomainMutation) {
        match mutation {
            DomainMutation::SerialLeaseInstalled {
                pool_id,
                lease_id,
                range_start,
                range_end,
            } => {
                let pct = self
                    .pool_watermarks
                    .read()
                    .ok()
                    .and_then(|g| g.get(pool_id).copied())
                    .unwrap_or(DEFAULT_WATERMARK_PCT);
                self.register_lease(pool_id, lease_id, *range_start, *range_end, pct);
            }
            DomainMutation::SerialLeaseConsumed {
                pool_id,
                lease_id,
                remaining_in_lease,
                ..
            } => {
                let mut should_prefetch = false;
                let mut watermark_pct = DEFAULT_WATERMARK_PCT;

                if let Ok(mut guard) = self.leases.write()
                    && let Some(meta) = guard.get_mut(lease_id)
                {
                    watermark_pct = meta.watermark_pct;
                    let consumed = meta.total_size.saturating_sub(*remaining_in_lease).max(0);
                    let lhs = i128::from(consumed).saturating_mul(100);
                    let rhs =
                        i128::from(meta.total_size).saturating_mul(i128::from(meta.watermark_pct));
                    if lhs >= rhs && !meta.prefetch_requested {
                        meta.prefetch_requested = true;
                        should_prefetch = true;
                    }
                }

                if should_prefetch {
                    self.emit_alert(OperatorAlert::SerialPoolLowWatermark {
                        pool_id: pool_id.clone(),
                        lease_id: lease_id.clone(),
                        remaining: *remaining_in_lease,
                        watermark_pct,
                    });
                    self.dispatch_command(SyncCommand::RequestRangeLease {
                        pool_id: pool_id.clone(),
                        slice_size: None,
                        reason: "watermark_prefetch".to_owned(),
                    });
                }

                if *remaining_in_lease <= 0 {
                    self.emit_alert(OperatorAlert::SerialPoolExhausted {
                        pool_id: pool_id.clone(),
                        message: format!(
                            "active Range Lease `{lease_id}` for pool `{pool_id}` reached 0 remaining serials"
                        ),
                    });
                }
            }
            DomainMutation::LedgerEntryAppended { .. } => {
                self.ledger_wake.notify_one();
            }
            _ => {}
        }
    }
}

/// [`SyncInstallPort`] adapter delegating directly to a local [`EdgeStore`].
#[derive(Debug, Clone)]
pub struct EdgeStoreSyncInstallAdapter {
    store: EdgeStore,
}

impl EdgeStoreSyncInstallAdapter {
    /// Wraps `store` as a [`SyncInstallPort`] for standalone `zetik-edge-enterprise`.
    #[must_use]
    pub const fn new(store: EdgeStore) -> Self {
        Self { store }
    }
}

impl SyncInstallPort for EdgeStoreSyncInstallAdapter {
    fn install_synced_template(
        &self,
        install: SyncedTemplateInstall,
    ) -> Result<TemplateRecord, EdgeError> {
        self.store.install_synced_template(install)
    }

    fn install_synced_fragment(
        &self,
        install: SyncedFragmentInstall,
    ) -> Result<FragmentRecord, EdgeError> {
        self.store.install_synced_fragment(install)
    }

    fn install_synced_range_lease(
        &self,
        install: SyncedRangeLeaseInstall,
    ) -> Result<SerialLeaseRecord, EdgeError> {
        self.store.install_synced_range_lease(install)
    }
}

/// Computes the highest serial value already issued locally for a standalone pool.
///
/// # Errors
///
/// Returns [`EdgeError::Storage`] if reading `serial_leases` from `store` fails.
pub fn compute_standalone_high_water_mark(
    store: &EdgeStore,
    pool_id: &str,
) -> Result<i64, EdgeError> {
    let leases = store.list_serial_leases(pool_id)?;
    let mut hwm: i64 = 0;
    for lease in leases {
        // `cursor` is the next unallocated serial, so `cursor - 1` is the highest issued serial.
        let highest_issued = lease.cursor.saturating_sub(1);
        if highest_issued > hwm {
            hwm = highest_issued;
        }
    }
    Ok(hwm)
}
