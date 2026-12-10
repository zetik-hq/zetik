//! Deterministic `openraft` state machine applying replicated mutations into SQLite WAL.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::{Stream, StreamExt as _};
use openraft::OptionalSend;
use openraft::entry::RaftEntry as _;
use openraft::impls::EntryPayload;
use openraft::storage::{EntryResponder, RaftSnapshotBuilder, RaftStateMachine};
use openraft::type_config::alias::{LogIdOf, SnapshotMetaOf, SnapshotOf, StoredMembershipOf};
use serde::{Deserialize, Serialize};
use tokio::sync::{RwLock, watch};
use zetik_edge::{EdgeError, EdgeStore, IdempotencyReservation};

use crate::command::{PendingPrintJob, ReplicatedCommand, ReplicatedResponse};
use crate::raft_types::{HaSnapshotData, HaTypeConfig};

struct ApplyGuardReset {
    flag: Arc<AtomicBool>,
}

impl ApplyGuardReset {
    fn acquire(flag: Arc<AtomicBool>) -> Self {
        flag.store(true, Ordering::SeqCst);
        Self { flag }
    }
}

impl Drop for ApplyGuardReset {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct StateMachineSnapshotPayload {
    applied_count: u64,
    pending_jobs: BTreeMap<String, PendingPrintJob>,
    job_ids_by_key: BTreeMap<String, String>,
}

#[derive(Debug, Default)]
struct StateMachineInner {
    last_applied_log: Option<LogIdOf<HaTypeConfig>>,
    last_membership: StoredMembershipOf<HaTypeConfig>,
    applied_count: u64,
    pending_jobs: BTreeMap<String, PendingPrintJob>,
    job_ids_by_key: BTreeMap<String, String>,
    snapshot_idx: u64,
    current_snapshot: Option<(SnapshotMetaOf<HaTypeConfig>, Vec<u8>)>,
}

/// Shared read-only inspection view into the state machine for failover recovery.
#[derive(Debug, Clone)]
pub(crate) struct StateMachineInspector {
    inner: Arc<RwLock<StateMachineInner>>,
    applied_index_rx: watch::Receiver<u64>,
}

impl StateMachineInspector {
    pub(crate) async fn pending_jobs(&self) -> Vec<PendingPrintJob> {
        let guard = self.inner.read().await;
        guard.pending_jobs.values().cloned().collect()
    }

    pub(crate) async fn applied_count(&self) -> u64 {
        let guard = self.inner.read().await;
        guard.applied_count
    }

    pub(crate) fn applied_index_receiver(&self) -> watch::Receiver<u64> {
        self.applied_index_rx.clone()
    }
}

/// Deterministic `openraft` state machine replicating domain commands into `EdgeStore`.
///
/// For `Edge Witness` nodes, `store` is `None`; the state machine still tracks Raft
/// membership, applied log indices, and snapshots without touching SQLite or printers.
#[derive(Debug, Clone)]
pub(crate) struct HaStateMachine {
    store: Option<EdgeStore>,
    apply_guard: Arc<AtomicBool>,
    inner: Arc<RwLock<StateMachineInner>>,
    applied_index_tx: Arc<watch::Sender<u64>>,
}

impl HaStateMachine {
    pub(crate) fn new(
        store: Option<EdgeStore>,
        apply_guard: Arc<AtomicBool>,
    ) -> (Self, StateMachineInspector) {
        let inner = Arc::new(RwLock::new(StateMachineInner::default()));
        let (applied_index_tx, applied_index_rx) = watch::channel(0_u64);
        let inspector = StateMachineInspector {
            inner: inner.clone(),
            applied_index_rx,
        };
        let sm = Self {
            store,
            apply_guard,
            inner,
            applied_index_tx: Arc::new(applied_index_tx),
        };
        (sm, inspector)
    }

    async fn apply_command(
        &self,
        command: ReplicatedCommand,
    ) -> Result<ReplicatedResponse, io::Error> {
        let Some(store) = self.store.clone() else {
            // Edge Witness: track applied count without SQLite or print spooler.
            let mut guard = self.inner.write().await;
            guard.applied_count = guard.applied_count.saturating_add(1);
            return Ok(ReplicatedResponse::WitnessAck);
        };

        let existing_job_id = match &command {
            ReplicatedCommand::CompletePrintJob {
                idempotency_key, ..
            }
            | ReplicatedCommand::FailPrintJob {
                idempotency_key, ..
            } => {
                let guard = self.inner.read().await;
                guard.job_ids_by_key.get(idempotency_key).cloned()
            }
            ReplicatedCommand::AppendLedgerEvent(event) => {
                if let Some(key) = &event.job_idempotency_key {
                    let guard = self.inner.read().await;
                    guard.job_ids_by_key.get(key).cloned()
                } else {
                    None
                }
            }
            _ => None,
        };

        let pending_meta = match &command {
            ReplicatedCommand::ReservePrintJob {
                input,
                raw_payload,
                allocated_serials,
            } => Some((
                input.idempotency_key.clone(),
                input.pool_id.clone(),
                input.quantity,
                raw_payload.clone(),
                allocated_serials.clone(),
            )),
            _ => None,
        };

        let completed_or_failed_key = match &command {
            ReplicatedCommand::CompletePrintJob {
                idempotency_key, ..
            }
            | ReplicatedCommand::FailPrintJob {
                idempotency_key, ..
            } => Some(idempotency_key.clone()),
            _ => None,
        };

        let apply_guard = self.apply_guard.clone();
        let response = tokio::task::spawn_blocking(move || {
            let _reset = ApplyGuardReset::acquire(apply_guard);
            execute_on_edge_store(&store, command, existing_job_id)
        })
        .await
        .map_err(|err| io::Error::other(format!("state machine worker panicked: {err}")))?;

        let mut guard = self.inner.write().await;
        guard.applied_count = guard.applied_count.saturating_add(1);

        if let Some((idem_key, pool_id, quantity, raw_payload, allocated_serials)) = pending_meta {
            match &response {
                ReplicatedResponse::PrintJobCreated(rec) => {
                    guard
                        .job_ids_by_key
                        .insert(idem_key.clone(), rec.id.clone());
                    guard.pending_jobs.insert(
                        idem_key.clone(),
                        PendingPrintJob {
                            local_job_id: rec.id.clone(),
                            idempotency_key: idem_key,
                            pool_id,
                            quantity,
                            raw_payload,
                            allocated_serials,
                        },
                    );
                }
                ReplicatedResponse::PrintJobReplayed(rec) => {
                    guard
                        .job_ids_by_key
                        .insert(idem_key.clone(), rec.id.clone());
                    if rec.status == "COMPLETED"
                        || rec.status == "FAILED"
                        || rec.status == "CANCELLED"
                    {
                        guard.pending_jobs.remove(&idem_key);
                    }
                }
                _ => {}
            }
        }

        if let Some(key) = completed_or_failed_key
            && matches!(response, ReplicatedResponse::PrintJobUpdated)
        {
            guard.pending_jobs.remove(&key);
        }

        Ok(response)
    }
}

fn execute_on_edge_store(
    store: &EdgeStore,
    command: ReplicatedCommand,
    resolved_job_id: Option<String>,
) -> ReplicatedResponse {
    match command {
        ReplicatedCommand::InstallSyncedRangeLease(install) => {
            match store.install_synced_range_lease(install) {
                Ok(rec) => ReplicatedResponse::RangeLeaseInstalled(rec),
                Err(err) => domain_error(&err),
            }
        }
        ReplicatedCommand::AllocateSerials {
            request,
            edge_node_id,
        } => match store.allocate_sscc(&request, &edge_node_id) {
            Ok(resp) => ReplicatedResponse::SerialsAllocated(resp),
            Err(err) => domain_error(&err),
        },
        ReplicatedCommand::InstallSyncedTemplate(install) => {
            match store.install_synced_template(install) {
                Ok(rec) => ReplicatedResponse::TemplateInstalled(rec),
                Err(err) => domain_error(&err),
            }
        }
        ReplicatedCommand::InstallSyncedFragment(install) => {
            match store.install_synced_fragment(install) {
                Ok(rec) => ReplicatedResponse::FragmentInstalled(rec),
                Err(err) => domain_error(&err),
            }
        }
        ReplicatedCommand::CreatePrinterPool(input) => match store.create_printer_pool(input) {
            Ok(rec) => ReplicatedResponse::PrinterPoolCreated(rec),
            Err(err) => domain_error(&err),
        },
        ReplicatedCommand::CreatePrinterEndpoint(input) => {
            match store.create_printer_endpoint(input) {
                Ok(rec) => ReplicatedResponse::PrinterEndpointCreated(rec),
                Err(err) => domain_error(&err),
            }
        }
        ReplicatedCommand::ReservePrintJob { input, .. } => {
            match store.reserve_print_job(input.into()) {
                Ok(reservation) => match reservation {
                    IdempotencyReservation::Created(rec) => {
                        ReplicatedResponse::PrintJobCreated(rec)
                    }
                    IdempotencyReservation::Replay(rec) => {
                        ReplicatedResponse::PrintJobReplayed(rec)
                    }
                    IdempotencyReservation::Conflict { existing_job_id } => {
                        ReplicatedResponse::PrintJobConflict { existing_job_id }
                    }
                },
                Err(err) => domain_error(&err),
            }
        }
        ReplicatedCommand::CompletePrintJob {
            idempotency_key,
            printer_endpoint_id,
            printed_count,
        } => {
            let Some(job_id) = resolved_job_id else {
                return ReplicatedResponse::DomainError {
                    message: format!("unknown print job for idempotency_key `{idempotency_key}`"),
                };
            };
            match store.complete_print_job(&job_id, printer_endpoint_id.as_deref(), printed_count) {
                Ok(()) => ReplicatedResponse::PrintJobUpdated,
                Err(err) => domain_error(&err),
            }
        }
        ReplicatedCommand::FailPrintJob {
            idempotency_key,
            error_message,
        } => {
            let Some(job_id) = resolved_job_id else {
                return ReplicatedResponse::DomainError {
                    message: format!("unknown print job for idempotency_key `{idempotency_key}`"),
                };
            };
            match store.fail_print_job(&job_id, &error_message) {
                Ok(()) => ReplicatedResponse::PrintJobUpdated,
                Err(err) => domain_error(&err),
            }
        }
        ReplicatedCommand::AppendLedgerEvent(event) => {
            let input = event.into_ledger_input(resolved_job_id);
            match store.append_ledger_event(input) {
                Ok(entry) => ReplicatedResponse::LedgerAppended {
                    seq_no: entry.seq_no,
                    entry_hash_hex: encode_hex_lower(entry.entry_hash.as_bytes()),
                },
                Err(err) => domain_error(&err),
            }
        }
        ReplicatedCommand::SealLedger { reason } => match store.seal_ledger(reason.into()) {
            Ok(opt_entry) => ReplicatedResponse::LedgerSealed {
                seq_no: opt_entry.map(|entry| entry.seq_no),
            },
            Err(err) => domain_error(&err),
        },
    }
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn domain_error(err: &EdgeError) -> ReplicatedResponse {
    ReplicatedResponse::DomainError {
        message: err.to_string(),
    }
}

impl RaftSnapshotBuilder<HaTypeConfig> for HaStateMachine {
    type SnapshotData = HaSnapshotData;

    async fn build_snapshot(
        &mut self,
    ) -> Result<SnapshotOf<HaTypeConfig, Self::SnapshotData>, io::Error> {
        let mut guard = self.inner.write().await;
        let payload = StateMachineSnapshotPayload {
            applied_count: guard.applied_count,
            pending_jobs: guard.pending_jobs.clone(),
            job_ids_by_key: guard.job_ids_by_key.clone(),
        };
        let bytes = serde_json::to_vec(&payload)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;

        guard.snapshot_idx = guard.snapshot_idx.saturating_add(1);
        let last_applied_log = guard.last_applied_log;
        let meta = SnapshotMetaOf::<HaTypeConfig> {
            last_log_id: last_applied_log,
            last_membership: guard.last_membership.clone(),
        };
        guard.current_snapshot = Some((meta.clone(), bytes.clone()));

        Ok(SnapshotOf::<HaTypeConfig, Self::SnapshotData> {
            meta,
            snapshot: HaSnapshotData::new(bytes),
        })
    }
}

impl RaftStateMachine<HaTypeConfig> for HaStateMachine {
    type SnapshotData = HaSnapshotData;
    type SnapshotBuilder = Self;

    async fn applied_state(
        &mut self,
    ) -> Result<
        (
            Option<LogIdOf<HaTypeConfig>>,
            StoredMembershipOf<HaTypeConfig>,
        ),
        io::Error,
    > {
        let guard = self.inner.read().await;
        Ok((guard.last_applied_log, guard.last_membership.clone()))
    }

    async fn apply<Strm>(&mut self, mut entries: Strm) -> Result<(), io::Error>
    where
        Strm: Stream<Item = Result<EntryResponder<HaTypeConfig>, io::Error>> + Unpin + OptionalSend,
    {
        while let Some(item) = entries.next().await {
            let (entry, responder) = item?;
            let log_id = entry.log_id();

            let response = match entry.payload {
                EntryPayload::Blank => ReplicatedResponse::WitnessAck,
                EntryPayload::Normal(command) => self.apply_command(command).await?,
                EntryPayload::Membership(membership) => {
                    let mut guard = self.inner.write().await;
                    guard.last_membership =
                        StoredMembershipOf::<HaTypeConfig>::new(Some(log_id), membership);
                    ReplicatedResponse::WitnessAck
                }
            };

            {
                let mut guard = self.inner.write().await;
                guard.last_applied_log = Some(log_id);
            }
            let _ = self.applied_index_tx.send(log_id.index());

            if let Some(responder) = responder {
                responder.send(response);
            }
        }
        Ok(())
    }

    fn get_snapshot_builder(&mut self) -> impl std::future::Future<Output = Self::SnapshotBuilder> {
        std::future::ready(self.clone())
    }

    async fn install_snapshot(
        &mut self,
        meta: &SnapshotMetaOf<HaTypeConfig>,
        snapshot: Self::SnapshotData,
    ) -> Result<(), io::Error> {
        let bytes = snapshot.into_inner();
        let payload: StateMachineSnapshotPayload = serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;

        let mut guard = self.inner.write().await;
        guard.last_applied_log = meta.last_log_id;
        guard.last_membership = meta.last_membership.clone();
        guard.applied_count = payload.applied_count;
        guard.pending_jobs = payload.pending_jobs;
        guard.job_ids_by_key = payload.job_ids_by_key;
        guard.current_snapshot = Some((meta.clone(), bytes));
        if let Some(log_id) = meta.last_log_id {
            let _ = self.applied_index_tx.send(log_id.index());
        }
        Ok(())
    }

    async fn get_current_snapshot(
        &mut self,
    ) -> Result<Option<SnapshotOf<HaTypeConfig, Self::SnapshotData>>, io::Error> {
        let guard = self.inner.read().await;
        Ok(guard
            .current_snapshot
            .as_ref()
            .map(
                |(meta, bytes)| SnapshotOf::<HaTypeConfig, Self::SnapshotData> {
                    meta: meta.clone(),
                    snapshot: HaSnapshotData::new(bytes.clone()),
                },
            ))
    }
}
