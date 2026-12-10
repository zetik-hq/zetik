//! Automatic resumption of `QUEUED` and `DISPATCHING` print jobs after leader failover.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::time::Duration;

use zetik_edge::LeadershipState;
use zetik_spool::{LabelUnit, PayloadFormat, PrinterConfig, PrinterPoolSpooler, SpoolerConfig};

use crate::command::{ReplicatedCborValue, ReplicatedLedgerEvent};
use crate::error::HaError;
use crate::node::HaNodeHandle;

/// Default label height in micrometers used for resumed raw jobs (100 mm).
const DEFAULT_RESUMED_LABEL_HEIGHT_UM: i64 = 100_000;

/// Default inter-label gap in micrometers used for resumed raw jobs (3 mm).
const DEFAULT_RESUMED_LABEL_GAP_UM: i64 = 3_000;

/// Summary returned by [`resume_pending_jobs`] after a promoted leader takes over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FailoverRecoveryReport {
    /// Idempotency keys of pending jobs successfully resumed and completed.
    pub resumed_jobs: Vec<String>,
    /// Idempotency keys and error messages for jobs that could not be resumed.
    pub failed_jobs: Vec<(String, String)>,
    /// Total number of labels dispatched onto TCP 9100 printers during recovery.
    pub total_labels_printed: u32,
}

/// Resumes replicated `QUEUED` and `DISPATCHING` print jobs on a promoted Raft leader.
///
/// Dispatches each pending job to its configured TCP 9100 printer pool via `zetik-spool`
/// with idempotency protection, then replicates job completion and a chained
/// `PRINT_COMPLETED` entry into `print_ledger` across the quorum.
///
/// # Errors
///
/// Returns [`HaError::NotLeader`] if `leader` is not currently the active Raft leader,
/// [`HaError::InvalidConfig`] if `leader` is a Witness without an `EdgeStore`, or
/// [`HaError::Edge`] / [`HaError::Raft`] on persistence or replication failures.
pub async fn resume_pending_jobs(
    leader: &HaNodeHandle,
    tcp_timeout: Duration,
) -> Result<FailoverRecoveryReport, HaError> {
    let status = leader.status();
    if status.leadership != LeadershipState::Leader {
        return Err(HaError::NotLeader {
            leader_id: status.leader_id,
            leader_http_url: status.leader_http_url,
        });
    }
    let Some(store) = leader.store() else {
        return Err(HaError::InvalidConfig(
            "cannot resume print jobs on a Witness node without an EdgeStore".to_owned(),
        ));
    };

    let pending = leader.pending_jobs().await;
    let mut report = FailoverRecoveryReport::default();

    for job in pending {
        let local_job_id = job.local_job_id.clone();
        let store_check = store.clone();
        let existing =
            tokio::task::spawn_blocking(move || store_check.get_print_job(&local_job_id))
                .await
                .map_err(|err| HaError::Storage(format!("job lookup task panicked: {err}")))??;

        if let Some(record) = existing
            && (record.status == "COMPLETED" || record.status == "CANCELLED")
        {
            continue;
        }

        let pool_id = job.pool_id.clone();
        let store_endpoints = store.clone();
        let endpoints = tokio::task::spawn_blocking(move || {
            store_endpoints.list_printer_endpoints(Some(&pool_id))
        })
        .await
        .map_err(|err| HaError::Storage(format!("endpoint lookup task panicked: {err}")))??;

        if endpoints.is_empty() {
            report.failed_jobs.push((
                job.idempotency_key.clone(),
                format!("no printer endpoints configured for pool `{}`", job.pool_id),
            ));
            continue;
        }

        let mut printer_configs = Vec::with_capacity(endpoints.len());
        for ep in &endpoints {
            let addr_str = format!("{}:{}", ep.host, ep.port);
            let Ok(addr) = addr_str.parse() else {
                continue;
            };
            printer_configs.push(PrinterConfig::tcp(
                ep.id.clone(),
                ep.name.clone(),
                ep.role,
                addr,
            ));
        }

        let spooler_cfg = SpoolerConfig::new(job.pool_id.clone())
            .with_tcp_timeout(tcp_timeout)
            .with_probe_timeout(tcp_timeout);
        let spooler = match PrinterPoolSpooler::new(spooler_cfg, printer_configs) {
            Ok(s) => s,
            Err(err) => {
                report
                    .failed_jobs
                    .push((job.idempotency_key.clone(), err.to_string()));
                continue;
            }
        };

        let labels = build_resumed_labels(&job);
        match spooler.dispatch_burst(&labels).await {
            Ok(burst) => {
                let printed = u32::try_from(burst.total_labels).unwrap_or(job.quantity);
                let active_endpoint = endpoints.first().map(|ep| ep.id.clone());
                record_resumed_job(leader, &job, active_endpoint, printed).await?;
                report.total_labels_printed = report.total_labels_printed.saturating_add(printed);
                report.resumed_jobs.push(job.idempotency_key);
            }
            Err(err) => {
                report
                    .failed_jobs
                    .push((job.idempotency_key.clone(), err.to_string()));
            }
        }
    }

    Ok(report)
}

fn build_resumed_labels(job: &crate::command::PendingPrintJob) -> Vec<LabelUnit> {
    let mut labels = Vec::with_capacity(usize::try_from(job.quantity).unwrap_or(1));
    for idx in 0..u64::from(job.quantity) {
        let payload_str = job.raw_payload.clone().unwrap_or_else(|| {
            let serial_tag = job
                .allocated_serials
                .get(usize::try_from(idx).unwrap_or(0))
                .map_or("", String::as_str);
            format!("^XA^FO40,40^A0N,30,30^FD{serial_tag}^FS^XZ\n")
        });
        labels.push(LabelUnit {
            sequence: idx,
            format: PayloadFormat::Zpl2,
            payload: payload_str.into_bytes(),
            height_um: DEFAULT_RESUMED_LABEL_HEIGHT_UM,
            gap_um: DEFAULT_RESUMED_LABEL_GAP_UM,
            rfid_read_back: false,
        });
    }
    labels
}

async fn record_resumed_job(
    leader: &HaNodeHandle,
    job: &crate::command::PendingPrintJob,
    active_endpoint: Option<String>,
    printed: u32,
) -> Result<(), HaError> {
    let _ = leader
        .complete_print_job(&job.idempotency_key, active_endpoint, printed)
        .await?;

    let mut payload = BTreeMap::new();
    payload.insert(
        "idempotency_key".to_owned(),
        ReplicatedCborValue::Text(job.idempotency_key.clone()),
    );
    payload.insert(
        "pool_id".to_owned(),
        ReplicatedCborValue::Text(job.pool_id.clone()),
    );
    payload.insert(
        "printed_count".to_owned(),
        ReplicatedCborValue::Unsigned(u64::from(printed)),
    );
    payload.insert(
        "resumed_after_failover".to_owned(),
        ReplicatedCborValue::Bool(true),
    );
    if !job.allocated_serials.is_empty() {
        payload.insert(
            "serials".to_owned(),
            ReplicatedCborValue::Array(
                job.allocated_serials
                    .iter()
                    .cloned()
                    .map(ReplicatedCborValue::Text)
                    .collect(),
            ),
        );
    }

    let event = ReplicatedLedgerEvent {
        event_id: format!("evt-resume-{}", job.idempotency_key),
        event_type: "PRINT_COMPLETED".to_owned(),
        job_id: None,
        job_idempotency_key: Some(job.idempotency_key.clone()),
        actor_id: format!("ha-leader:{}", leader.node_id()),
        payload,
    };
    let _ = leader.append_ledger_event(event).await?;
    Ok(())
}
