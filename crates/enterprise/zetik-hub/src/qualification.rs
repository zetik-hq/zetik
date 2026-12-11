//! One-click IQ/OQ installation qualification: Hub host and database probes, the
//! in-memory Four-Eyes OQ sandbox, and sealed report archival to the WORM outbox.

// Rust guideline compliant 2026-12-11

use std::sync::Arc;
use std::time::Instant;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::Serialize;
use zetik_compliance::{
    ComplianceReport, GovernanceOutcome, GovernanceSandbox, GovernanceScenario,
    InstallationQualification, IqProbe, OperationalQualification, ProbeStatus, SignatureMeaning,
    probe_binary_sha512, probe_disk, probe_memory, probe_ntp, probe_release_manifest,
    probe_sbom_integrity, run_operational_qualification,
};
use zetik_crypto::{ContentHash, compute_content_hash};

use crate::compliance_key::ComplianceSigner;
use crate::error::HubError;
use crate::four_eyes::authorize_transition;
use crate::migrations::now_rfc3339;
use crate::models::{LifecycleState, TransitionTemplateCommitRequest};
use crate::outbox::{OutboxArtifactKind, OutboxInsertParams, enqueue_outbox_in_tx};
use crate::rbac::{Role, ScopeTarget, ScopeType};
use crate::store::{AuthenticatedPrincipal, HubStore, generate_id, map_pg_err};

/// Minimum `MemAvailable` the Hub host must report (1 GiB).
const MIN_AVAILABLE_RAM_KIB: u64 = 1024 * 1024;
/// Minimum free space on the Hub working directory volume (1 GiB).
const MIN_AVAILABLE_DISK_BYTES: u64 = 1024 * 1024 * 1024;
/// Marker file `systemd-timesyncd` creates once the local clock is synchronized.
const TIMESYNC_MARKER: &str = "/run/systemd/timesync/synchronized";
/// Minimum voters for a fault-tolerant Edge Raft cluster.
const MIN_RAFT_VOTERS: i32 = 3;

/// Qualification protocol a run executes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QualificationKind {
    /// Installation Qualification.
    Iq,
    /// Operational Qualification.
    Oq,
}

impl QualificationKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Iq => "iq",
            Self::Oq => "oq",
        }
    }
}

/// Sealed qualification report as returned to the API caller.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ArchivedQualificationReport {
    pub(crate) run_id: String,
    pub(crate) key_id: String,
    pub(crate) pdf_sha512: String,
    pub(crate) pdf_base64: String,
    pub(crate) signature_base64: String,
    pub(crate) pdf_object_key: String,
    pub(crate) evidence_object_key: String,
    pub(crate) outbox_ids: Vec<String>,
}

/// Qualification result paired with its sealed, archived report.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct QualificationRun<T> {
    pub(crate) qualification: T,
    pub(crate) report: ArchivedQualificationReport,
    pub(crate) duration_ms: u64,
}

/// Runs the host probes that touch only the local filesystem (`IQ-01` to `IQ-05`, `IQ-10`).
fn host_probes() -> (Vec<IqProbe>, IqProbe) {
    let binary = std::env::current_exe()
        .and_then(std::fs::read)
        .map(|bytes| compute_content_hash(&bytes));
    let (binary_probe, binary_hash) = match binary {
        Ok(hash) => (probe_binary_sha512(&hash), hash),
        Err(err) => (
            IqProbe::new(
                "IQ-01",
                "Binary SHA-512",
                ProbeStatus::Fail,
                format!("unable to read the running binary: {err}"),
            ),
            ContentHash::from_bytes([0_u8; 64]),
        ),
    };
    let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let ntp = std::path::Path::new(TIMESYNC_MARKER)
        .try_exists()
        .ok()
        .and_then(|exists| exists.then_some(true));
    let probes = vec![
        binary_probe,
        probe_release_manifest(None, &binary_hash),
        probe_memory(&meminfo, MIN_AVAILABLE_RAM_KIB),
        probe_disk(available_disk_bytes(), MIN_AVAILABLE_DISK_BYTES),
        probe_ntp(ntp),
    ];
    (probes, probe_sbom_integrity())
}

#[cfg(unix)]
fn available_disk_bytes() -> Option<u64> {
    let stat = rustix::fs::statvfs(".").ok()?;
    Some(stat.f_bavail.saturating_mul(stat.f_frsize))
}

#[cfg(not(unix))]
const fn available_disk_bytes() -> Option<u64> {
    None
}

/// In-memory Four-Eyes sandbox that drives the production authorization rules.
///
/// It evaluates [`authorize_transition`] against synthetic principals and never
/// opens a database connection.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct HubGovernanceSandbox;

const SANDBOX_AUTHOR_ID: &str = "oq-sandbox-author";
const SANDBOX_REASON: &str = "OQ sandbox approval for production release";

fn sandbox_principal(user_id: &str, role: Role) -> AuthenticatedPrincipal {
    AuthenticatedPrincipal {
        user_id: user_id.to_owned(),
        username: user_id.to_owned(),
        session_id: "oq-sandbox-session".to_owned(),
        is_break_glass: false,
        assignments: vec![(role, ScopeType::Global, "*".to_owned())],
    }
}

impl GovernanceSandbox for HubGovernanceSandbox {
    fn evaluate(&self, scenario: GovernanceScenario) -> GovernanceOutcome {
        let mut actor = sandbox_principal("oq-sandbox-qa", Role::QualityApprover);
        let mut author_id = SANDBOX_AUTHOR_ID;
        let mut request = TransitionTemplateCommitRequest {
            target_state: LifecycleState::ApprovedProd,
            reason: Some(SANDBOX_REASON.to_owned()),
            signature_meaning: Some(SignatureMeaning::ApprovedForProduction),
            reauth_token: Some("oq-sandbox-reauth".to_owned()),
        };
        match scenario {
            GovernanceScenario::QualityApproverApproves => {}
            GovernanceScenario::DesignerApproves => {
                actor = sandbox_principal("oq-sandbox-designer", Role::Designer);
            }
            GovernanceScenario::OperatorApproves => {
                actor = sandbox_principal("oq-sandbox-operator", Role::Operator);
            }
            GovernanceScenario::AuthorSelfApproves => author_id = "oq-sandbox-qa",
            GovernanceScenario::MissingReauthentication => request.reauth_token = None,
            GovernanceScenario::ShortRegulatoryReason => {
                request.reason = Some("short".to_owned());
            }
        }
        match authorize_transition(
            &actor,
            LifecycleState::QaReview,
            &request,
            author_id,
            &ScopeTarget::global(),
        ) {
            Ok(_) => GovernanceOutcome::Allowed,
            Err(HubError::Forbidden(_)) => GovernanceOutcome::Forbidden,
            Err(HubError::Unauthorized(_)) => GovernanceOutcome::Unauthorized,
            Err(_) => GovernanceOutcome::InvalidInput,
        }
    }
}

/// Adds the executing principal to the report summary, ahead of the countersignature block.
fn stamp_executor(report: &mut ComplianceReport, principal: &AuthenticatedPrincipal, run_id: &str) {
    if let Some(summary) = report.sections.first_mut() {
        summary.lines.push(format!("Run ID: {run_id}"));
        summary.lines.push(format!(
            "Executed by: {} ({})",
            principal.username, principal.user_id
        ));
    }
}

async fn run_blocking<T, F>(label: &'static str, work: F) -> Result<T, HubError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|err| HubError::Internal(format!("{label} task failed: {err}")))
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl HubStore {
    /// Runs the Installation Qualification and archives its sealed report under `tenant_id`.
    pub(crate) async fn run_installation_qualification(
        &self,
        principal: &AuthenticatedPrincipal,
        tenant_id: &str,
    ) -> Result<QualificationRun<InstallationQualification>, HubError> {
        let started = Instant::now();
        self.ensure_tenant_exists(tenant_id).await?;
        let (mut probes, sbom_probe) = run_blocking("IQ host probes", host_probes).await?;
        probes.extend(self.database_probes().await?);
        probes.push(sbom_probe);
        let iq = InstallationQualification::from_probes(probes);
        let report = iq.to_compliance_report(&now_rfc3339());
        let evidence = serde_json::to_value(&iq)
            .map_err(|err| HubError::Internal(format!("serialize IQ result: {err}")))?;
        let archived = self
            .seal_and_archive(
                QualificationKind::Iq,
                principal,
                tenant_id,
                report,
                evidence,
            )
            .await?;
        Ok(QualificationRun {
            qualification: iq,
            report: archived,
            duration_ms: elapsed_ms(started),
        })
    }

    /// Runs the sandboxed 45-check Operational Qualification and archives its sealed report.
    pub(crate) async fn run_operational_qualification(
        &self,
        principal: &AuthenticatedPrincipal,
        tenant_id: &str,
    ) -> Result<QualificationRun<OperationalQualification>, HubError> {
        let started = Instant::now();
        self.ensure_tenant_exists(tenant_id).await?;
        let oq = run_blocking("OQ sandbox", || {
            run_operational_qualification(&HubGovernanceSandbox)
        })
        .await?;
        let report = oq.to_compliance_report(&now_rfc3339());
        let evidence = serde_json::to_value(&oq)
            .map_err(|err| HubError::Internal(format!("serialize OQ result: {err}")))?;
        let archived = self
            .seal_and_archive(
                QualificationKind::Oq,
                principal,
                tenant_id,
                report,
                evidence,
            )
            .await?;
        Ok(QualificationRun {
            qualification: oq,
            report: archived,
            duration_ms: elapsed_ms(started),
        })
    }

    async fn ensure_tenant_exists(&self, tenant_id: &str) -> Result<(), HubError> {
        let client = self.get_client().await?;
        let found = client
            .query_opt("SELECT 1 FROM tenants WHERE id = $1", &[&tenant_id])
            .await
            .map_err(map_pg_err)?;
        if found.is_none() {
            return Err(HubError::NotFound(format!(
                "tenant `{tenant_id}` not found"
            )));
        }
        Ok(())
    }

    /// Runs the probes that read Hub database state (`IQ-06` to `IQ-09`).
    async fn database_probes(&self) -> Result<Vec<IqProbe>, HubError> {
        let client = self.get_client().await?;
        let ssl: Option<bool> = client
            .query_opt(
                "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
                &[],
            )
            .await
            .map_err(map_pg_err)?
            .map(|row| row.get(0));
        let tls_probe = match ssl {
            Some(true) => IqProbe::new(
                "IQ-06",
                "PostgreSQL TLS",
                ProbeStatus::Pass,
                "Hub database session is TLS-encrypted",
            ),
            _ => IqProbe::new(
                "IQ-06",
                "PostgreSQL TLS",
                ProbeStatus::Fail,
                "Hub database session is not TLS-encrypted; set pg_tls_mode=require",
            ),
        };

        let key_row = client
            .query_opt(
                "SELECT key_id, seed_nonce, seed_ciphertext
                 FROM hub_compliance_keys WHERE status = 'ACTIVE'",
                &[],
            )
            .await
            .map_err(map_pg_err)?;
        let at_rest_probe = encryption_at_rest_probe(
            self.compliance_key_id(),
            self.compliance_signer.sealed_seed(),
            key_row.as_ref().map(|row| StoredSeed {
                key_id: row.get(0),
                nonce: row.get(1),
                ciphertext: row.get(2),
            }),
        );

        let outbox = client
            .query_one(
                "SELECT COUNT(*) FILTER (WHERE status = 'PENDING'),
                        COUNT(*) FILTER (WHERE status = 'ARCHIVED'),
                        COUNT(*) FILTER (WHERE status = 'FAILED')
                 FROM s3_archive_outbox",
                &[],
            )
            .await
            .map_err(map_pg_err)?;
        let worm_probe = worm_outbox_probe(outbox.get(0), outbox.get(1), outbox.get(2));

        let raft = client
            .query_one(
                "SELECT COUNT(*) FILTER (WHERE raft_role <> 'STANDALONE'),
                        COUNT(*) FILTER (WHERE raft_role <> 'STANDALONE'
                                           AND raft_leader_id IS NULL),
                        COALESCE(MIN(raft_voter_count)
                                 FILTER (WHERE raft_role <> 'STANDALONE'), 0)
                 FROM edge_sync_cursors",
                &[],
            )
            .await
            .map_err(map_pg_err)?;
        let raft_probe = raft_probe(raft.get(0), raft.get(1), raft.get(2));

        Ok(vec![tls_probe, at_rest_probe, worm_probe, raft_probe])
    }

    async fn seal_and_archive(
        &self,
        kind: QualificationKind,
        principal: &AuthenticatedPrincipal,
        tenant_id: &str,
        mut report: ComplianceReport,
        result: serde_json::Value,
    ) -> Result<ArchivedQualificationReport, HubError> {
        let run_id = generate_id(&format!("qual-{}", kind.as_str()))?;
        stamp_executor(&mut report, principal, &run_id);
        let signer: Arc<dyn ComplianceSigner> = Arc::clone(&self.compliance_signer);
        let sealed = run_blocking("report seal", move || signer.seal_report(&report))
            .await?
            .map_err(|err| HubError::Internal(format!("seal qualification report: {err}")))?;
        let pdf = sealed.pdf_bytes();
        let pdf_sha512 = compute_content_hash(pdf).to_string();
        let signature_base64 = BASE64_STANDARD.encode(sealed.signature().to_bytes());
        let key_id = self.compliance_key_id().to_owned();

        let evidence = serde_json::json!({
            "kind": kind.as_str(),
            "run_id": run_id,
            "key_id": key_id,
            "executed_by": principal.user_id,
            "pdf_sha512": pdf_sha512,
            "signature_base64": signature_base64,
            "result": result,
        });
        let evidence_bytes = serde_json::to_vec(&evidence)
            .map_err(|err| HubError::Internal(format!("serialize evidence: {err}")))?;
        let prefix = format!("tenants/{tenant_id}/compliance/qualification/{run_id}");
        let pdf_object_key = format!("{prefix}.pdf");
        let evidence_object_key = format!("{prefix}.json");

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin qualification tx: {err}")))?;
        let mut outbox_ids = Vec::with_capacity(2);
        for (suffix, object_key, content_type, payload) in [
            ("pdf", &pdf_object_key, "application/pdf", pdf),
            (
                "json",
                &evidence_object_key,
                "application/json",
                evidence_bytes.as_slice(),
            ),
        ] {
            let idempotency_key = format!("qualification:{run_id}:{suffix}");
            let record = enqueue_outbox_in_tx(
                &tx,
                &OutboxInsertParams {
                    idempotency_key: &idempotency_key,
                    artifact_kind: OutboxArtifactKind::ComplianceReport,
                    tenant_id,
                    site_id: None,
                    edge_node_id: None,
                    reference_id: &run_id,
                    s3_object_key: object_key,
                    content_type,
                    payload,
                },
            )
            .await?;
            outbox_ids.push(record.id);
        }
        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit qualification tx: {err}")))?;

        Ok(ArchivedQualificationReport {
            run_id,
            key_id,
            pdf_sha512,
            pdf_base64: BASE64_STANDARD.encode(pdf),
            signature_base64,
            pdf_object_key,
            evidence_object_key,
            outbox_ids,
        })
    }
}

/// The ACTIVE `hub_compliance_keys` row as stored.
struct StoredSeed<'r> {
    key_id: &'r str,
    nonce: &'r [u8],
    ciphertext: &'r [u8],
}

/// Checks the active compliance key seed is stored as AES-256-GCM ciphertext that decrypts
/// under the master key (`IQ-07`).
///
/// The running signer was built by decrypting the ACTIVE row at startup, with AEAD
/// authentication. A row whose nonce and ciphertext are byte-identical to what the signer
/// decrypted therefore decrypts under the master key; any other row proves nothing.
fn encryption_at_rest_probe(
    loaded_key_id: &str,
    loaded_seed: Option<(&[u8; 12], &[u8])>,
    row: Option<StoredSeed<'_>>,
) -> IqProbe {
    const ID: &str = "IQ-07";
    const NAME: &str = "Encryption at rest (compliance key)";
    let Some(row) = row else {
        return IqProbe::new(ID, NAME, ProbeStatus::Fail, "no ACTIVE compliance key row");
    };
    let key_id = row.key_id;
    let Some((nonce, ciphertext)) = loaded_seed else {
        return IqProbe::new(
            ID,
            NAME,
            ProbeStatus::Fail,
            format!("key {key_id}: the loaded signer exposes no sealed seed to compare"),
        );
    };
    let sealed_seed_len = 64 + 16;
    if key_id == loaded_key_id
        && row.nonce == nonce.as_slice()
        && row.ciphertext == ciphertext
        && ciphertext.len() == sealed_seed_len
    {
        IqProbe::new(
            ID,
            NAME,
            ProbeStatus::Pass,
            format!(
                "key {key_id} seed is AES-256-GCM ciphertext; this Hub decrypted these exact bytes \
                 under its master key at startup"
            ),
        )
    } else {
        IqProbe::new(
            ID,
            NAME,
            ProbeStatus::Fail,
            format!(
                "key {key_id} row is not the sealed 64-byte seed this Hub decrypted at startup"
            ),
        )
    }
}

/// Reports the WORM archive outbox backlog (`IQ-08`).
///
/// The counters cover upload outcomes only; they do not prove the bucket's Object Lock mode.
fn worm_outbox_probe(pending: i64, archived: i64, failed: i64) -> IqProbe {
    const ID: &str = "IQ-08";
    const NAME: &str = "S3 WORM archive outbox";
    let detail = format!(
        "pending={pending} archived={archived} failed={failed}; bucket Object Lock mode not checked"
    );
    let status = if failed == 0 {
        ProbeStatus::Pass
    } else {
        ProbeStatus::Fail
    };
    IqProbe::new(ID, NAME, status, detail)
}

/// Reports Edge Raft quorum health from the last heartbeats (`IQ-09`).
fn raft_probe(ha_nodes: i64, leaderless: i64, min_voters: i32) -> IqProbe {
    const ID: &str = "IQ-09";
    const NAME: &str = "Edge Raft quorum";
    if ha_nodes == 0 {
        return IqProbe::new(
            ID,
            NAME,
            ProbeStatus::Pass,
            "no HA Edge cluster reported; all Edges are standalone",
        );
    }
    let detail = format!("ha_nodes={ha_nodes} leaderless={leaderless} min_voters={min_voters}");
    let status = if leaderless > 0 {
        ProbeStatus::Fail
    } else if min_voters < MIN_RAFT_VOTERS {
        ProbeStatus::Warn
    } else {
        ProbeStatus::Pass
    };
    IqProbe::new(ID, NAME, status, detail)
}
