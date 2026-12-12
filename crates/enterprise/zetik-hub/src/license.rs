//! Hub `.zlic` license runtime persisted in PostgreSQL 17.
//!
//! [`HubLicense`] wraps a [`ZlicEntitlementProvider`] and keeps its state in the
//! `hub_license_state` and `hub_license_delegations` tables (migration v13), so a
//! restart restores the license, the Hardware Fingerprint binding and the clock guard
//! high-water mark exactly. Attach it with [`HubStore::with_license`]: the Hub then
//! serves the license routes and enforces `max_sites` on new Edge enrollments.

// Rust guideline compliant 2026-12-11

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use zetik_crypto::{SymmetricKey, decrypt_aead, encrypt_aead};
use zetik_edge::{LicensePort as _, LicenseStatus};
use zetik_license::{
    FingerprintBinding, FountainDecoder, FountainError, FountainProgress, HostSignals,
    LicenseClock, LicenseError, LicenseEvent, LicenseVerifier, MAX_BINDING_BYTES,
    MAX_DELEGATION_CERT_BYTES, MAX_TRUSTED_DELEGATIONS, MAX_ZLIC_BYTES, NODE_SEED_LEN, NodeSeed,
    ZlicEntitlementProvider,
};

use crate::error::HubError;
use crate::migrations::now_rfc3339;
use crate::store::{HubStore, append_audit_in_tx, generate_random_bytes};

/// Actor recorded on license events raised outside an administrative call.
pub const HUB_LICENSE_SYSTEM_ACTOR: &str = "system:license";

/// Associated data bound to the license node seed encrypted under the CA master key.
const NODE_SEED_AAD: &[u8] = b"zetik-hub-license-node-seed-v1";

/// Reads the host identity signals the Hub Hardware Fingerprint is bound to.
pub type HubHostSignalSource = Arc<dyn Fn() -> HostSignals + Send + Sync>;

/// Configuration of a [`HubLicense`].
pub struct HubLicenseConfig {
    /// Verifier pinned to the Cold Root (or a direct key in tests).
    pub verifier: LicenseVerifier,
    /// Source of the current host signals, read at startup, on upkeep and on re-bind.
    pub host_signals: HubHostSignalSource,
    /// Wall clock used for license evaluation.
    pub clock: Arc<dyn LicenseClock>,
}

impl HubLicenseConfig {
    /// Creates a configuration reading the real host signals from the system.
    #[must_use]
    pub fn new(verifier: LicenseVerifier, clock: Arc<dyn LicenseClock>) -> Self {
        Self {
            verifier,
            host_signals: Arc::new(HostSignals::read_system),
            clock,
        }
    }
}

impl fmt::Debug for HubLicenseConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubLicenseConfig")
            .field("verifier", &self.verifier)
            .field("clock", &self.clock)
            .finish_non_exhaustive()
    }
}

/// Fountain Code reception progress of a multi-frame `.zlic` activation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubFountainProgress {
    /// Source slices recovered so far.
    pub recovered: usize,
    /// Source slices needed to rebuild the `.zlic`.
    pub needed: usize,
}

/// `GET /api/v1/license` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubLicenseView {
    /// `community`, `valid`, `grace` or `expired`.
    pub status: String,
    /// Whether Enterprise features are locked.
    pub enterprise_features_locked: bool,
    /// Licensed edition, lowercase; `community` without a license.
    pub edition: String,
    /// Identifier of the active license.
    pub license_id: Option<String>,
    /// Tenant the active license was issued to.
    pub tenant_id: Option<String>,
    /// Licensed Edge site cap.
    pub max_sites: Option<u32>,
    /// Hub Hardware Fingerprint the license must be bound to.
    pub hardware_fingerprint: Option<String>,
    /// Offline-rendered QR Code (SVG) of the Hardware Fingerprint, for optical transfer.
    pub hardware_fingerprint_qr_svg: Option<String>,
    /// End of the license validity window.
    pub expires_at_unix_ms: Option<i64>,
    /// Instant after which Enterprise features lock.
    pub grace_ends_at_unix_ms: Option<i64>,
    /// Instant at which Enterprise features locked.
    pub expired_at_unix_ms: Option<i64>,
    /// Why the license is in grace (`expiry` or `fingerprint_mismatch`).
    pub grace_reason: Option<String>,
    /// Whether a new Edge site may enroll right now.
    pub allows_new_site_enrollment: bool,
    /// Distinct sites with an active enrolled Edge node.
    pub enrolled_sites: Option<u32>,
    /// Fountain Code reception in progress, if any.
    pub fountain: Option<HubFountainProgress>,
}

impl HubLicenseView {
    /// Returns the view of a Hub that runs without a license runtime.
    #[must_use]
    pub fn unconfigured() -> Self {
        Self {
            status: LicenseStatus::Community.as_str().to_owned(),
            enterprise_features_locked: true,
            edition: "community".to_owned(),
            license_id: None,
            tenant_id: None,
            max_sites: None,
            hardware_fingerprint: None,
            hardware_fingerprint_qr_svg: None,
            expires_at_unix_ms: None,
            grace_ends_at_unix_ms: None,
            expired_at_unix_ms: None,
            grace_reason: None,
            allows_new_site_enrollment: true,
            enrolled_sites: None,
            fountain: None,
        }
    }
}

/// `POST /api/v1/license/fountain/frames` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubFountainFrameResponse {
    /// Whether the frame completed the `.zlic` and installed it.
    pub complete: bool,
    /// Reception progress while frames are still missing.
    pub progress: Option<HubFountainProgress>,
    /// License state after this frame.
    pub license: HubLicenseView,
}

/// `POST /api/v1/license/delegations` response body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubDelegationResponse {
    /// Identifier of the imported delegation certificate.
    pub cert_id: String,
    /// License state after the import (a revocation may drop the license).
    pub license: HubLicenseView,
}

#[derive(Debug, Default)]
struct Reception {
    decoder: FountainDecoder,
    progress: Option<HubFountainProgress>,
}

/// Persistent Hub `.zlic` license runtime.
pub struct HubLicense {
    provider: Arc<ZlicEntitlementProvider>,
    pool: Pool,
    host_signals: HubHostSignalSource,
    reception: Mutex<Reception>,
    persisted_high_water: tokio::sync::Mutex<Option<i64>>,
    admin: tokio::sync::Mutex<()>,
}

impl fmt::Debug for HubLicense {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubLicense")
            .field("provider", &self.provider)
            .finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn db_err(context: &str, err: &tokio_postgres::Error) -> HubError {
    HubError::Database(format!("{context}: {err}"))
}

fn rejected(err: &LicenseError) -> HubError {
    HubError::InvalidInput(err.to_string())
}

fn encode_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
    }
    out
}

/// Maps a provider event to its Hub audit ledger `(event_type, payload)`.
fn audit_record(event: &LicenseEvent) -> (&'static str, serde_json::Value) {
    match event {
        LicenseEvent::LicenseInstalled {
            license_id,
            edition,
        } => (
            "LICENSE_INSTALLED",
            serde_json::json!({ "license_id": license_id, "edition": edition.as_str() }),
        ),
        LicenseEvent::LicenseRevoked {
            license_id,
            issuer_key_id,
        } => (
            "LICENSE_REVOKED",
            serde_json::json!({ "license_id": license_id, "issuer_key_id": issuer_key_id }),
        ),
        LicenseEvent::ClockRollbackDetected(rollback) => (
            "LICENSE_CLOCK_ROLLBACK_DETECTED",
            serde_json::json!({
                "observed_unix_ms": rollback.observed_unix_ms,
                "high_water_unix_ms": rollback.high_water_unix_ms,
            }),
        ),
        LicenseEvent::ClockForwardJumpDetected(jump) => (
            "LICENSE_CLOCK_FORWARD_JUMP_DETECTED",
            serde_json::json!({
                "observed_unix_ms": jump.observed_unix_ms,
                "high_water_unix_ms": jump.high_water_unix_ms,
            }),
        ),
        LicenseEvent::HostDriftDetected { fingerprint } => (
            "LICENSE_HOST_DRIFT_DETECTED",
            serde_json::json!({ "hardware_fingerprint": fingerprint.as_str() }),
        ),
        LicenseEvent::FingerprintRebound(record) => (
            "LICENSE_FINGERPRINT_REBOUND",
            serde_json::json!({
                "hardware_fingerprint": record.fingerprint.as_str(),
                "admin_id": record.admin_id,
                "previous_signals_digest": encode_hex(&record.previous_signals_digest),
                "new_signals_digest": encode_hex(&record.new_signals_digest),
            }),
        ),
        other => (
            "LICENSE_EVENT",
            serde_json::json!({ "detail": format!("{other:?}") }),
        ),
    }
}

fn status_times(status: &LicenseStatus) -> (Option<i64>, Option<i64>, Option<i64>) {
    match *status {
        LicenseStatus::Valid { expires_at_unix_ms } => (Some(expires_at_unix_ms), None, None),
        LicenseStatus::Grace {
            expires_at_unix_ms,
            grace_ends_at_unix_ms,
            ..
        } => (Some(expires_at_unix_ms), Some(grace_ends_at_unix_ms), None),
        LicenseStatus::Expired { expired_at_unix_ms } => (None, None, Some(expired_at_unix_ms)),
        _ => (None, None, None),
    }
}

async fn run_blocking<T, F>(op: F) -> Result<T, HubError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, HubError> + Send + 'static,
{
    tokio::task::spawn_blocking(op)
        .await
        .map_err(|err| HubError::Internal(format!("license task failed: {err}")))?
}

impl HubLicense {
    /// Opens the Hub license state in PostgreSQL and replays it.
    ///
    /// The first start generates the node seed and binds the Hardware Fingerprint to
    /// the current host. Persisted delegation certificates are re-imported before the
    /// `.zlic`; an artifact that no longer verifies is skipped with a warning (fail
    /// closed). Replay records no audit entry; host drift and clock rollback still do.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure, or
    /// [`HubError::InvalidInput`] when persisted seed or binding bytes are corrupt.
    pub async fn open(store: &HubStore, config: HubLicenseConfig) -> Result<Arc<Self>, HubError> {
        let HubLicenseConfig {
            verifier,
            host_signals,
            clock,
        } = config;
        let pool = store.pool.clone();
        let signals = host_signals();
        let (binding, zlic, high_water) =
            load_or_create_state(&pool, &store.ca_master_key, &signals).await?;
        let provider = Arc::new(ZlicEntitlementProvider::new(
            verifier, binding, high_water, clock,
        ));

        let client = pool
            .get()
            .await
            .map_err(|err| HubError::Database(format!("acquire postgres connection: {err}")))?;
        let rows = client
            .query(
                "SELECT certificate FROM hub_license_delegations ORDER BY seq",
                &[],
            )
            .await
            .map_err(|err| db_err("load license delegations", &err))?;
        drop(client);
        let certificates: Vec<Vec<u8>> = rows.iter().map(|row| row.get(0)).collect();

        let replay_provider = Arc::clone(&provider);
        let replayed = run_blocking(move || {
            for cert in &certificates {
                if let Err(err) = replay_provider.import_delegation(cert) {
                    tracing::warn!(error = %err, "persisted delegation certificate no longer verifies");
                }
            }
            if let Some(bytes) = zlic
                && let Err(err) = replay_provider.install_license(&bytes)
            {
                tracing::warn!(error = %err, "persisted .zlic license no longer verifies");
            }
            Ok(replay_provider.drain_events())
        })
        .await?;

        let license = Arc::new(Self {
            provider,
            pool,
            host_signals,
            reception: Mutex::new(Reception::default()),
            persisted_high_water: tokio::sync::Mutex::new(high_water),
            admin: tokio::sync::Mutex::new(()),
        });
        let rollbacks: Vec<LicenseEvent> = replayed
            .into_iter()
            .filter(|event| matches!(event, LicenseEvent::ClockRollbackDetected(_)))
            .collect();
        license
            .record_events(&rollbacks, HUB_LICENSE_SYSTEM_ACTOR)
            .await?;
        let _check = license.provider.observe_host(&signals);
        license.upkeep().await?;
        Ok(license)
    }

    /// Returns the wrapped provider, for license-aware callers such as enrollment.
    #[must_use]
    pub fn provider(&self) -> &Arc<ZlicEntitlementProvider> {
        &self.provider
    }

    /// Re-reads host signals, records queued events and persists the clock guard mark.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] when the audit ledger or license row cannot be written.
    pub async fn upkeep(&self) -> Result<(), HubError> {
        let signals = (self.host_signals)();
        let _check = self.provider.observe_host(&signals);
        self.flush_events(HUB_LICENSE_SYSTEM_ACTOR).await?;
        self.persist_high_water().await
    }

    /// Writes the clock guard high-water mark when it moved since the last write.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] when the license row cannot be updated.
    pub async fn persist_high_water(&self) -> Result<(), HubError> {
        let current = self.provider.high_water_unix_ms();
        let mut persisted = self.persisted_high_water.lock().await;
        if current.is_none() || current == *persisted {
            return Ok(());
        }
        self.update_state(
            "UPDATE hub_license_state SET clock_high_water_unix_ms = $1, updated_at = $2 WHERE id = 1",
            &current,
        )
        .await?;
        *persisted = current;
        Ok(())
    }

    /// Returns the current license view, with the enrolled site count.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] when the site count cannot be read.
    pub async fn view(&self) -> Result<HubLicenseView, HubError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|err| HubError::Database(format!("acquire postgres connection: {err}")))?;
        let sites = count_enrolled_sites(&**client).await?;
        Ok(self.view_with_sites(Some(sites)))
    }

    fn view_with_sites(&self, enrolled_sites: Option<u32>) -> HubLicenseView {
        let status = self.provider.status();
        let license = self.provider.active_license();
        let (expires, grace_ends, expired_at) = status_times(&status);
        let fingerprint = self.provider.fingerprint();
        HubLicenseView {
            status: status.as_str().to_owned(),
            enterprise_features_locked: status.enterprise_features_locked(),
            edition: license
                .as_ref()
                .map_or("community", |license| license.edition.as_str())
                .to_ascii_lowercase(),
            license_id: license.as_ref().map(|license| license.license_id.clone()),
            tenant_id: license.as_ref().map(|license| license.tenant_id.clone()),
            max_sites: license.as_ref().map(|license| license.max_sites),
            hardware_fingerprint: Some(fingerprint.as_str().to_owned()),
            hardware_fingerprint_qr_svg: zetik_license::hardware_fingerprint_qr_svg(&fingerprint)
                .ok(),
            expires_at_unix_ms: expires,
            grace_ends_at_unix_ms: grace_ends,
            expired_at_unix_ms: expired_at,
            grace_reason: match status {
                LicenseStatus::Grace { reason, .. } => Some(reason.as_str().to_owned()),
                _ => None,
            },
            allows_new_site_enrollment: self.allows_new_site(enrolled_sites.unwrap_or(0)),
            enrolled_sites,
            fountain: lock(&self.reception).progress,
        }
    }

    /// Returns whether a new site may enroll when `enrolled_sites` are already active.
    #[must_use]
    pub fn allows_new_site(&self, enrolled_sites: u32) -> bool {
        self.provider.allows_new_hub_enrollment()
            && self
                .provider
                .max_sites()
                .is_some_and(|max| enrolled_sites < max)
    }

    /// Verifies, installs and persists a `.zlic`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] when the license is oversized or does not
    /// verify, or [`HubError::Database`] when it cannot be persisted.
    pub async fn install_license(
        &self,
        zlic: Vec<u8>,
        actor_id: &str,
    ) -> Result<HubLicenseView, HubError> {
        if zlic.len() > MAX_ZLIC_BYTES {
            return Err(HubError::InvalidInput(format!(
                ".zlic exceeds {MAX_ZLIC_BYTES} bytes"
            )));
        }
        // Verify, persist, then install: a failed write must not leave the license
        // active in memory until the next restart. The admin lock serializes changes.
        let admin = self.admin.lock().await;
        let provider = Arc::clone(&self.provider);
        let bytes = zlic.clone();
        let _payload = run_blocking(move || {
            provider
                .verify_license(&bytes)
                .map_err(|err| rejected(&err))
        })
        .await?;
        self.update_state(
            "UPDATE hub_license_state SET zlic = $1, updated_at = $2 WHERE id = 1",
            &zlic,
        )
        .await?;
        let provider = Arc::clone(&self.provider);
        let _status = run_blocking(move || {
            provider
                .install_license(&zlic)
                .map_err(|err| rejected(&err))
        })
        .await?;
        self.flush_events(actor_id).await?;
        self.persist_high_water().await?;
        drop(admin);
        self.view().await
    }

    /// Feeds one Fountain Code frame; installs the `.zlic` once it is rebuilt.
    ///
    /// Frames may arrive in any order and some may be missing: the decoder recovers
    /// the license from any sufficient subset.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Conflict`] when the frame belongs to another reception,
    /// [`HubError::InvalidInput`] for a malformed frame or license, or
    /// [`HubError::Database`] when the rebuilt license cannot be persisted.
    pub async fn push_fountain_frame(
        &self,
        frame: &str,
        actor_id: &str,
    ) -> Result<HubFountainFrameResponse, HubError> {
        let completed = {
            let mut reception = lock(&self.reception);
            let progress = reception
                .decoder
                .push_frame(frame)
                .map_err(|err| match err {
                    FountainError::SessionMismatch => HubError::Conflict(format!(
                        "{err}; finish or reset the Fountain Code reception in progress"
                    )),
                    other => HubError::InvalidInput(other.to_string()),
                })?;
            match progress {
                FountainProgress::Pending { recovered, k } => {
                    reception.progress = Some(HubFountainProgress {
                        recovered,
                        needed: k,
                    });
                    None
                }
                FountainProgress::Complete(zlic) => {
                    reception.decoder.reset();
                    reception.progress = None;
                    Some(zlic)
                }
            }
        };
        match completed {
            None => {
                let license = self.view().await?;
                Ok(HubFountainFrameResponse {
                    complete: false,
                    progress: license.fountain,
                    license,
                })
            }
            Some(zlic) => {
                let license = self.install_license(zlic, actor_id).await?;
                Ok(HubFountainFrameResponse {
                    complete: true,
                    progress: None,
                    license,
                })
            }
        }
    }

    /// Abandons the Fountain Code reception in progress.
    pub fn reset_fountain(&self) {
        let mut reception = lock(&self.reception);
        reception.decoder.reset();
        reception.progress = None;
    }

    /// Verifies, trusts and persists a License Delegation Certificate.
    ///
    /// A certificate that revokes the active license's issuing key drops the
    /// license, in memory and in PostgreSQL.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Conflict`] when the trust store is full,
    /// [`HubError::InvalidInput`] when the certificate does not verify, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn import_delegation(
        &self,
        cert: Vec<u8>,
        actor_id: &str,
    ) -> Result<HubDelegationResponse, HubError> {
        if cert.len() > MAX_DELEGATION_CERT_BYTES {
            return Err(HubError::InvalidInput(format!(
                "delegation certificate exceeds {MAX_DELEGATION_CERT_BYTES} bytes"
            )));
        }
        let admin = self.admin.lock().await;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|err| HubError::Database(format!("acquire postgres connection: {err}")))?;
        let trusted: i64 = client
            .query_one("SELECT COUNT(*) FROM hub_license_delegations", &[])
            .await
            .map_err(|err| db_err("count license delegations", &err))?
            .get(0);
        if usize::try_from(trusted).unwrap_or(usize::MAX) >= MAX_TRUSTED_DELEGATIONS {
            return Err(HubError::Conflict(format!(
                "at most {MAX_TRUSTED_DELEGATIONS} delegation certificates can be trusted"
            )));
        }
        // Verify, persist, then trust: a failed write must not leave the certificate
        // trusted (or its revocations applied) in memory until the next restart.
        let provider = Arc::clone(&self.provider);
        let bytes = cert.clone();
        let certificate = run_blocking(move || {
            provider
                .verify_delegation(&bytes)
                .map_err(|err| rejected(&err))
        })
        .await?;
        let revoked = self
            .provider
            .active_license()
            .is_some_and(|license| certificate.revoked_key_ids.contains(&license.issuer_key_id));

        let now = now_rfc3339();
        let tx = client
            .transaction()
            .await
            .map_err(|err| db_err("begin delegation tx", &err))?;
        tx.execute(
            "INSERT INTO hub_license_delegations (cert_id, certificate, imported_at) VALUES ($1, $2, $3)",
            &[&certificate.cert_id, &cert, &now],
        )
        .await
        .map_err(|err| db_err("persist delegation certificate", &err))?;
        if revoked {
            tx.execute(
                "UPDATE hub_license_state SET zlic = NULL, updated_at = $1 WHERE id = 1",
                &[&now],
            )
            .await
            .map_err(|err| db_err("drop revoked license", &err))?;
        }
        let payload = serde_json::json!({
            "cert_id": certificate.cert_id,
            "issuer_key_id": certificate.issuer_key_id,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "LICENSE_DELEGATION_IMPORTED",
            actor_id,
            "USER",
            &payload,
            None,
            None,
            None,
        )
        .await?;
        tx.commit()
            .await
            .map_err(|err| db_err("commit delegation tx", &err))?;
        drop(client);
        let provider = Arc::clone(&self.provider);
        let _trusted = run_blocking(move || {
            provider
                .import_delegation(&cert)
                .map_err(|err| rejected(&err))
        })
        .await?;
        self.flush_events(actor_id).await?;
        drop(admin);
        Ok(HubDelegationResponse {
            cert_id: certificate.cert_id,
            license: self.view().await?,
        })
    }

    /// Accepts the current host signals as the Hardware Fingerprint binding.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] when the provider refuses the re-bind, or
    /// [`HubError::Database`] when the binding cannot be persisted.
    pub async fn rebind_fingerprint(&self, actor_id: &str) -> Result<HubLicenseView, HubError> {
        let admin = self.admin.lock().await;
        let signals = (self.host_signals)();
        let _record = self
            .provider
            .rebind(&signals, actor_id)
            .map_err(|err| rejected(&err))?;
        let binding = self.provider.binding().to_bytes();
        self.update_state(
            "UPDATE hub_license_state SET binding = $1, updated_at = $2 WHERE id = 1",
            &binding,
        )
        .await?;
        self.flush_events(actor_id).await?;
        drop(admin);
        self.view().await
    }

    async fn update_state<T>(&self, sql: &str, value: &T) -> Result<(), HubError>
    where
        T: tokio_postgres::types::ToSql + Sync,
    {
        let client = self
            .pool
            .get()
            .await
            .map_err(|err| HubError::Database(format!("acquire postgres connection: {err}")))?;
        let now = now_rfc3339();
        client
            .execute(sql, &[value, &now])
            .await
            .map_err(|err| db_err("update hub license state", &err))?;
        Ok(())
    }

    async fn flush_events(&self, actor_id: &str) -> Result<(), HubError> {
        let events = self.provider.drain_events();
        self.record_events(&events, actor_id).await
    }

    async fn record_events(&self, events: &[LicenseEvent], actor_id: &str) -> Result<(), HubError> {
        if events.is_empty() {
            return Ok(());
        }
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|err| HubError::Database(format!("acquire postgres connection: {err}")))?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| db_err("begin license audit tx", &err))?;
        append_events_in_tx(&tx, events, actor_id).await?;
        tx.commit()
            .await
            .map_err(|err| db_err("commit license audit tx", &err))
    }
}

async fn append_events_in_tx(
    tx: &tokio_postgres::Transaction<'_>,
    events: &[LicenseEvent],
    actor_id: &str,
) -> Result<(), HubError> {
    let actor_kind = if actor_id == HUB_LICENSE_SYSTEM_ACTOR {
        "SYSTEM"
    } else {
        "USER"
    };
    for event in events {
        let (event_type, payload) = audit_record(event);
        append_audit_in_tx(
            tx,
            event_type,
            actor_id,
            actor_kind,
            &payload.to_string(),
            None,
            None,
            None,
        )
        .await?;
    }
    Ok(())
}

/// Counts distinct sites with at least one `ACTIVE` enrolled Edge node.
pub(crate) async fn count_enrolled_sites(
    client: &impl tokio_postgres::GenericClient,
) -> Result<u32, HubError> {
    let count: i64 = client
        .query_one(
            "SELECT COUNT(DISTINCT site_id) FROM edge_nodes WHERE status = 'ACTIVE'",
            &[],
        )
        .await
        .map_err(|err| db_err("count enrolled sites", &err))?
        .get(0);
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

type PersistedState = (FingerprintBinding, Option<Vec<u8>>, Option<i64>);

/// Encrypts the node seed under the CA master key: returns `(nonce, ciphertext)`.
fn seal_node_seed(
    master_key: &SymmetricKey,
    seed: &[u8; NODE_SEED_LEN],
) -> Result<([u8; 12], Vec<u8>), HubError> {
    let nonce = generate_random_bytes::<12>()?;
    let ciphertext = encrypt_aead(master_key, &nonce, NODE_SEED_AAD, seed)
        .map_err(|err| HubError::Internal(format!("encrypt hub node seed: {err}")))?;
    Ok((nonce, ciphertext))
}

/// Checks that a persisted node seed opens under the CA master key.
fn check_sealed_node_seed(
    master_key: &SymmetricKey,
    nonce: &[u8],
    ciphertext: &[u8],
) -> Result<(), HubError> {
    let nonce: [u8; 12] = nonce
        .try_into()
        .map_err(|_| HubError::InvalidInput("persisted node seed nonce is malformed".to_owned()))?;
    let seed = decrypt_aead(master_key, &nonce, NODE_SEED_AAD, ciphertext).map_err(|_| {
        HubError::InvalidInput(
            "persisted node seed does not decrypt under the CA master key".to_owned(),
        )
    })?;
    if seed.len() != NODE_SEED_LEN {
        return Err(HubError::InvalidInput(
            "persisted node seed has the wrong length".to_owned(),
        ));
    }
    Ok(())
}

/// Re-encrypts a node seed stored in plaintext by a Hub that predates migration v14.
async fn upgrade_plaintext_node_seed(
    client: &deadpool_postgres::Client,
    master_key: &SymmetricKey,
    plaintext: &[u8],
) -> Result<(), HubError> {
    let seed: [u8; NODE_SEED_LEN] = plaintext.try_into().map_err(|_| {
        HubError::InvalidInput("persisted plaintext node seed has the wrong length".to_owned())
    })?;
    let (nonce, ciphertext) = seal_node_seed(master_key, &seed)?;
    let nonce_slice: &[u8] = &nonce;
    let now = now_rfc3339();
    client
        .execute(
            "UPDATE hub_license_state SET node_seed = $1, node_seed_nonce = $2, updated_at = $3
             WHERE id = 1 AND node_seed_nonce IS NULL",
            &[&ciphertext, &nonce_slice, &now],
        )
        .await
        .map_err(|err| db_err("encrypt legacy hub node seed", &err))?;
    Ok(())
}

/// Loads the license row, creating the node seed and binding on first start.
///
/// The node seed is stored encrypted under the CA master key; a plaintext seed left by
/// an older Hub is re-encrypted in place.
async fn load_or_create_state(
    pool: &Pool,
    master_key: &SymmetricKey,
    signals: &HostSignals,
) -> Result<PersistedState, HubError> {
    let client = pool
        .get()
        .await
        .map_err(|err| HubError::Database(format!("acquire postgres connection: {err}")))?;
    let row = client
        .query_opt(
            "SELECT binding, zlic, clock_high_water_unix_ms, node_seed, node_seed_nonce
             FROM hub_license_state WHERE id = 1",
            &[],
        )
        .await
        .map_err(|err| db_err("load hub license state", &err))?;
    if let Some(row) = row {
        let binding_bytes: Vec<u8> = row.get(0);
        if binding_bytes.len() > MAX_BINDING_BYTES {
            return Err(HubError::InvalidInput(
                "persisted fingerprint binding is oversized".to_owned(),
            ));
        }
        let binding = FingerprintBinding::from_bytes(&binding_bytes)
            .map_err(|err| HubError::InvalidInput(format!("load fingerprint binding: {err}")))?;
        let node_seed: Vec<u8> = row.get(3);
        let node_seed_nonce: Option<Vec<u8>> = row.get(4);
        match node_seed_nonce {
            Some(nonce) => check_sealed_node_seed(master_key, &nonce, &node_seed)?,
            None => upgrade_plaintext_node_seed(&client, master_key, &node_seed).await?,
        }
        return Ok((binding, row.get(1), row.get(2)));
    }
    let seed = NodeSeed::generate().map_err(|err| HubError::Internal(err.to_string()))?;
    let binding = FingerprintBinding::bind(&seed, signals);
    let (nonce, ciphertext) = seal_node_seed(master_key, &seed.to_bytes())?;
    let nonce_slice: &[u8] = &nonce;
    let binding_bytes = binding.to_bytes();
    let now = now_rfc3339();
    let inserted = client
        .execute(
            "INSERT INTO hub_license_state (id, node_seed, node_seed_nonce, binding, updated_at)
             VALUES (1, $1, $2, $3, $4) ON CONFLICT (id) DO NOTHING",
            &[&ciphertext, &nonce_slice, &binding_bytes, &now],
        )
        .await
        .map_err(|err| db_err("create hub license state", &err))?;
    if inserted == 0 {
        // Another Hub replica created the row first: use its binding.
        drop(client);
        return Box::pin(load_or_create_state(pool, master_key, signals)).await;
    }
    Ok((binding, None, None))
}

/// Spawns the periodic Hub license upkeep task.
///
/// Every `period` the task re-reads the host signals, records license events in the
/// audit ledger and persists the clock guard mark. Abort the handle on shutdown.
#[must_use]
pub fn spawn_hub_license_upkeep(
    license: Arc<HubLicense>,
    period: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(period);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if let Err(err) = license.upkeep().await {
                tracing::warn!(error = %err, "hub license upkeep failed");
            }
        }
    })
}
