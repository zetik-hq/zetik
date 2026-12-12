//! `.zlic` license runtime: a persistent [`LicensePort`] and [`EntitlementProvider`].
//!
//! [`ZlicLicensePort`] wraps a [`ZlicEntitlementProvider`] and keeps its state in one
//! confined directory, so a restart restores the license exactly:
//!
//! - `node.seed`: random 32-byte seed the Hardware Fingerprint derives from.
//! - `binding.cbor`: the fingerprint binding (updated by an approved re-bind).
//! - `license.zlic`: the active license, as installed.
//! - `delegation-NNNN.ldc`: every trusted License Delegation Certificate, in import order.
//! - `clock.hwm`: the clock guard high-water mark, so a rolled-back clock cannot
//!   extend a license across a restart.
//!
//! The same object serves `EdgeServerConfig::entitlement` and
//! `EdgeServerConfig::license`, so a license installed over HTTP gates capabilities at
//! once.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::future::Future;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use zetik_edge::{
    EdgeCapability, EdgeServer, EdgeStore, EntitlementProvider, FountainIngest, FountainReception,
    LicenseAdminError, LicenseAuditEvent, LicenseDetails, LicensePort, LicenseStatus,
};
use zetik_license::{
    FingerprintBinding, FountainDecoder, FountainError, FountainProgress, HostSignals,
    LicenseClock, LicenseError, LicenseEvent, LicenseVerifier, MAX_BINDING_BYTES,
    MAX_DELEGATION_CERT_BYTES, MAX_TRUSTED_DELEGATIONS, MAX_ZLIC_BYTES, NodeSeed,
    ZlicEntitlementProvider,
};

use crate::credentials::{
    parse_rfc3339_unix_secs, resolve_confined_path, write_atomic_secret_file,
};
use crate::error::EdgeEnterpriseError;

const NODE_SEED_FILE: &str = "node.seed";
const BINDING_FILE: &str = "binding.cbor";
const LICENSE_FILE: &str = "license.zlic";
const HIGH_WATER_FILE: &str = "clock.hwm";
const DELEGATION_PREFIX: &str = "delegation-";
const DELEGATION_SUFFIX: &str = ".ldc";

/// Largest accepted `clock.hwm` file: one decimal `i64`.
const MAX_HIGH_WATER_FILE_BYTES: usize = 32;

/// Actor recorded on license events raised outside an administrative call.
pub const LICENSE_SYSTEM_ACTOR: &str = "system:license";

/// Reads the host identity signals the Hardware Fingerprint is bound to.
pub type HostSignalSource = Arc<dyn Fn() -> HostSignals + Send + Sync>;

/// Configuration of a [`ZlicLicensePort`].
pub struct ZlicLicenseConfig {
    /// Directory holding the persisted license state; created if missing.
    pub state_dir: PathBuf,
    /// Verifier pinned to the Cold Root (or a direct key in tests).
    pub verifier: LicenseVerifier,
    /// Source of the current host signals, read at startup and on re-bind.
    pub host_signals: HostSignalSource,
    /// Wall clock used for license evaluation.
    pub clock: Arc<dyn LicenseClock>,
    /// Trusted timestamp (the newest print ledger row) that raises the clock guard.
    pub trusted_anchor_unix_ms: Option<i64>,
}

impl ZlicLicenseConfig {
    /// Creates a configuration reading the real host signals from the system.
    #[must_use]
    pub fn new(
        state_dir: PathBuf,
        verifier: LicenseVerifier,
        clock: Arc<dyn LicenseClock>,
    ) -> Self {
        Self {
            state_dir,
            verifier,
            host_signals: Arc::new(HostSignals::read_system),
            clock,
            trusted_anchor_unix_ms: None,
        }
    }
}

impl fmt::Debug for ZlicLicenseConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ZlicLicenseConfig")
            .field("state_dir", &self.state_dir)
            .field("verifier", &self.verifier)
            .field("clock", &self.clock)
            .field("trusted_anchor_unix_ms", &self.trusted_anchor_unix_ms)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
struct Reception {
    decoder: FountainDecoder,
    progress: Option<FountainReception>,
}

/// Persistent `.zlic` license port and entitlement provider for Enterprise nodes.
pub struct ZlicLicensePort {
    provider: Arc<ZlicEntitlementProvider>,
    state_dir: PathBuf,
    host_signals: HostSignalSource,
    reception: Mutex<Reception>,
    audit: Mutex<Vec<LicenseAuditEvent>>,
    persisted_high_water: Mutex<Option<i64>>,
    delegations: Mutex<usize>,
}

impl fmt::Debug for ZlicLicensePort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ZlicLicensePort")
            .field("provider", &self.provider)
            .field("state_dir", &self.state_dir)
            .finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn io_err(context: &str, err: &std::io::Error) -> EdgeEnterpriseError {
    EdgeEnterpriseError::Io(format!("{context}: {err}"))
}

fn license_err(context: &str, err: &LicenseError) -> EdgeEnterpriseError {
    EdgeEnterpriseError::InvalidInput(format!("{context}: {err}"))
}

/// Reads `path` if it exists, refusing symlinks and files above `max` bytes.
fn read_capped(path: &Path, max: usize) -> Result<Option<Vec<u8>>, EdgeEnterpriseError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(io_err("stat license state file", &err)),
    };
    if !meta.is_file() {
        return Err(EdgeEnterpriseError::InvalidInput(format!(
            "license state path `{}` is not a regular file",
            path.display()
        )));
    }
    let file = fs::File::open(path).map_err(|err| io_err("open license state file", &err))?;
    let mut buf = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|err| io_err("read license state file", &err))?;
    if buf.len() > max {
        return Err(EdgeEnterpriseError::InvalidInput(format!(
            "license state file `{}` exceeds {max} bytes",
            path.display()
        )));
    }
    Ok(Some(buf))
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

fn delegation_file_name(index: usize) -> String {
    format!("{DELEGATION_PREFIX}{index:04}{DELEGATION_SUFFIX}")
}

/// Lists persisted delegation files in import order.
fn delegation_files(dir: &Path) -> Result<Vec<PathBuf>, EdgeEnterpriseError> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).map_err(|err| io_err("list license state dir", &err))? {
        let entry = entry.map_err(|err| io_err("list license state dir", &err))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with(DELEGATION_PREFIX) && name.ends_with(DELEGATION_SUFFIX) {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

fn audit_event(event: LicenseEvent, actor_id: &str) -> LicenseAuditEvent {
    let mut attributes = BTreeMap::new();
    let action = match event {
        LicenseEvent::LicenseInstalled {
            license_id,
            edition,
        } => {
            attributes.insert("license_id".to_owned(), license_id);
            attributes.insert("edition".to_owned(), edition.as_str().to_owned());
            "LICENSE_INSTALLED"
        }
        LicenseEvent::LicenseRevoked {
            license_id,
            issuer_key_id,
        } => {
            attributes.insert("license_id".to_owned(), license_id);
            attributes.insert("issuer_key_id".to_owned(), issuer_key_id);
            "LICENSE_REVOKED"
        }
        LicenseEvent::ClockRollbackDetected(rollback) => {
            attributes.insert(
                "observed_unix_ms".to_owned(),
                rollback.observed_unix_ms.to_string(),
            );
            attributes.insert(
                "high_water_unix_ms".to_owned(),
                rollback.high_water_unix_ms.to_string(),
            );
            "CLOCK_ROLLBACK_DETECTED"
        }
        LicenseEvent::ClockForwardJumpDetected(jump) => {
            attributes.insert(
                "observed_unix_ms".to_owned(),
                jump.observed_unix_ms.to_string(),
            );
            attributes.insert(
                "high_water_unix_ms".to_owned(),
                jump.high_water_unix_ms.to_string(),
            );
            "CLOCK_FORWARD_JUMP_DETECTED"
        }
        LicenseEvent::HostDriftDetected { fingerprint } => {
            attributes.insert(
                "hardware_fingerprint".to_owned(),
                fingerprint.as_str().to_owned(),
            );
            "HOST_DRIFT_DETECTED"
        }
        LicenseEvent::FingerprintRebound(record) => {
            attributes.insert(
                "hardware_fingerprint".to_owned(),
                record.fingerprint.as_str().to_owned(),
            );
            attributes.insert("admin_id".to_owned(), record.admin_id);
            attributes.insert(
                "previous_signals_digest".to_owned(),
                encode_hex(&record.previous_signals_digest),
            );
            attributes.insert(
                "new_signals_digest".to_owned(),
                encode_hex(&record.new_signals_digest),
            );
            "FINGERPRINT_REBOUND"
        }
        other => {
            attributes.insert("detail".to_owned(), format!("{other:?}"));
            "LICENSE_EVENT"
        }
    };
    LicenseAuditEvent {
        action: action.to_owned(),
        actor_id: actor_id.to_owned(),
        attributes,
    }
}

fn rejected(err: &LicenseError) -> LicenseAdminError {
    LicenseAdminError::Rejected(err.to_string())
}

fn internal(err: &EdgeEnterpriseError) -> LicenseAdminError {
    LicenseAdminError::Internal(err.to_string())
}

impl ZlicLicensePort {
    /// Opens the license state in `config.state_dir` and replays it.
    ///
    /// Persisted delegation certificates are re-imported before the `.zlic`, so a
    /// license issued by a delegated key verifies again. A persisted artifact that no
    /// longer verifies is skipped with a warning (fail closed: the node runs without
    /// it). Replay raises no audit events; host drift and clock rollback still do.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError`] when the state directory, node seed or
    /// binding cannot be read or written.
    pub fn open(config: ZlicLicenseConfig) -> Result<Self, EdgeEnterpriseError> {
        let ZlicLicenseConfig {
            state_dir,
            verifier,
            host_signals,
            clock,
            trusted_anchor_unix_ms,
        } = config;
        fs::create_dir_all(&state_dir).map_err(|err| io_err("create license state dir", &err))?;
        let state_dir = fs::canonicalize(&state_dir)
            .map_err(|err| io_err("canonicalize license state dir", &err))?;
        let seed_path = resolve_confined_path(&state_dir, Path::new(NODE_SEED_FILE))?;
        let seed = NodeSeed::load_or_create(&seed_path)
            .map_err(|err| license_err("load node seed", &err))?;
        let signals = host_signals();
        let binding_path = resolve_confined_path(&state_dir, Path::new(BINDING_FILE))?;
        let binding = if let Some(bytes) = read_capped(&binding_path, MAX_BINDING_BYTES)? {
            FingerprintBinding::from_bytes(&bytes)
                .map_err(|err| license_err("load fingerprint binding", &err))?
        } else {
            let binding = FingerprintBinding::bind(&seed, &signals);
            write_atomic_secret_file(&binding_path, &binding.to_bytes())?;
            binding
        };
        let high_water = Self::read_high_water(&state_dir)?;
        let provider = Arc::new(ZlicEntitlementProvider::new(
            verifier, binding, high_water, clock,
        ));
        if let Some(anchor) = trusted_anchor_unix_ms {
            provider.anchor_clock(anchor);
        }

        let delegation_paths = delegation_files(&state_dir)?;
        let delegations = delegation_paths.len();
        for path in delegation_paths {
            let Some(bytes) = read_capped(&path, MAX_DELEGATION_CERT_BYTES)? else {
                continue;
            };
            if let Err(err) = provider.import_delegation(&bytes) {
                tracing::warn!(path = %path.display(), error = %err, "persisted delegation certificate no longer verifies");
            }
        }
        let license_path = resolve_confined_path(&state_dir, Path::new(LICENSE_FILE))?;
        if let Some(bytes) = read_capped(&license_path, MAX_ZLIC_BYTES)?
            && let Err(err) = provider.install_license(&bytes)
        {
            tracing::warn!(error = %err, "persisted .zlic license no longer verifies");
        }
        let replayed = provider.drain_events();
        let port = Self {
            provider,
            state_dir,
            host_signals,
            reception: Mutex::new(Reception::default()),
            audit: Mutex::new(Vec::new()),
            persisted_high_water: Mutex::new(high_water),
            delegations: Mutex::new(delegations),
        };
        port.queue(
            replayed
                .into_iter()
                .filter(|event| matches!(event, LicenseEvent::ClockRollbackDetected(_))),
            LICENSE_SYSTEM_ACTOR,
        );
        let _check = port.provider.observe_host(&signals);
        port.collect(LICENSE_SYSTEM_ACTOR);
        port.persist_high_water()?;
        Ok(port)
    }

    fn read_high_water(state_dir: &Path) -> Result<Option<i64>, EdgeEnterpriseError> {
        let path = resolve_confined_path(state_dir, Path::new(HIGH_WATER_FILE))?;
        let Some(bytes) = read_capped(&path, MAX_HIGH_WATER_FILE_BYTES)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| EdgeEnterpriseError::InvalidInput("clock.hwm is not UTF-8".to_owned()))?;
        text.trim().parse::<i64>().map(Some).map_err(|_| {
            EdgeEnterpriseError::InvalidInput("clock.hwm is not a decimal timestamp".to_owned())
        })
    }

    /// Returns the wrapped provider, for license-aware callers such as enrollment.
    #[must_use]
    pub fn provider(&self) -> &Arc<ZlicEntitlementProvider> {
        &self.provider
    }

    /// Returns the persisted license state directory.
    #[must_use]
    pub fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    /// Re-reads the host signals and flags drift from the bound fingerprint.
    pub fn observe_host(&self) {
        let signals = (self.host_signals)();
        let _check = self.provider.observe_host(&signals);
        self.collect(LICENSE_SYSTEM_ACTOR);
    }

    /// Writes the clock guard high-water mark when it moved since the last write.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError`] when the file cannot be written.
    pub fn persist_high_water(&self) -> Result<(), EdgeEnterpriseError> {
        let current = self.provider.high_water_unix_ms();
        let mut persisted = lock(&self.persisted_high_water);
        if current.is_none() || current == *persisted {
            return Ok(());
        }
        let path = resolve_confined_path(&self.state_dir, Path::new(HIGH_WATER_FILE))?;
        let text = current.map(|mark| mark.to_string()).unwrap_or_default();
        write_atomic_secret_file(&path, text.as_bytes())?;
        *persisted = current;
        Ok(())
    }

    fn queue(&self, events: impl IntoIterator<Item = LicenseEvent>, actor_id: &str) {
        let mut audit = lock(&self.audit);
        audit.extend(events.into_iter().map(|event| audit_event(event, actor_id)));
    }

    fn collect(&self, actor_id: &str) {
        self.queue(self.provider.drain_events(), actor_id);
    }

    fn persist(&self, name: &str, bytes: &[u8]) -> Result<(), EdgeEnterpriseError> {
        let path = resolve_confined_path(&self.state_dir, Path::new(name))?;
        write_atomic_secret_file(&path, bytes)
    }

    fn remove_license_file(&self) -> Result<(), EdgeEnterpriseError> {
        let path = resolve_confined_path(&self.state_dir, Path::new(LICENSE_FILE))?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(io_err("remove revoked license", &err)),
        }
    }
}

impl LicensePort for ZlicLicensePort {
    fn status(&self) -> LicenseStatus {
        self.provider.status()
    }

    fn details(&self) -> LicenseDetails {
        let status = self.provider.status();
        let license = self.provider.active_license();
        LicenseDetails {
            status,
            edition: license
                .as_ref()
                .map_or("community", |license| license.edition.as_str())
                .to_ascii_lowercase(),
            license_id: license.as_ref().map(|license| license.license_id.clone()),
            tenant_id: license.as_ref().map(|license| license.tenant_id.clone()),
            max_sites: license.as_ref().map(|license| license.max_sites),
            hardware_fingerprint: Some(self.provider.fingerprint().as_str().to_owned()),
            fountain: lock(&self.reception).progress,
        }
    }

    fn install_license(
        &self,
        zlic: &[u8],
        actor_id: &str,
    ) -> Result<LicenseStatus, LicenseAdminError> {
        // Persist before activation: a failed write must not leave the license
        // active in memory until the next restart.
        let status = self
            .provider
            .install_license_with(zlic, || self.persist(LICENSE_FILE, zlic))
            .map_err(|err| rejected(&err))?
            .map_err(|err| internal(&err))?;
        self.collect(actor_id);
        Ok(status)
    }

    fn push_fountain_frame(
        &self,
        frame: &str,
        actor_id: &str,
    ) -> Result<FountainIngest, LicenseAdminError> {
        let mut reception = lock(&self.reception);
        let progress = reception
            .decoder
            .push_frame(frame)
            .map_err(|err| match err {
                FountainError::SessionMismatch => LicenseAdminError::Conflict(format!(
                    "{err}; finish or reset the Fountain Code reception in progress"
                )),
                other => LicenseAdminError::Rejected(other.to_string()),
            })?;
        match progress {
            FountainProgress::Pending { recovered, k } => {
                let progress = FountainReception {
                    recovered,
                    needed: k,
                };
                reception.progress = Some(progress);
                Ok(FountainIngest::Pending(progress))
            }
            FountainProgress::Complete(zlic) => {
                reception.progress = None;
                drop(reception);
                self.install_license(&zlic, actor_id)
                    .map(FountainIngest::Installed)
            }
        }
    }

    fn reset_fountain(&self) -> Result<(), LicenseAdminError> {
        let mut reception = lock(&self.reception);
        reception.decoder.reset();
        reception.progress = None;
        Ok(())
    }

    fn import_delegation(&self, cert: &[u8], actor_id: &str) -> Result<String, LicenseAdminError> {
        let mut delegations = lock(&self.delegations);
        if *delegations >= MAX_TRUSTED_DELEGATIONS {
            return Err(LicenseAdminError::Conflict(format!(
                "at most {MAX_TRUSTED_DELEGATIONS} delegation certificates can be trusted"
            )));
        }
        // Persist before trusting: a failed write must not leave the certificate
        // trusted (or its revocations applied) in memory until the next restart.
        let file_name = delegation_file_name(*delegations + 1);
        let certificate = self
            .provider
            .import_delegation_with(cert, || self.persist(&file_name, cert))
            .map_err(|err| rejected(&err))?
            .map_err(|err| internal(&err))?;
        *delegations += 1;
        drop(delegations);
        let events = self.provider.drain_events();
        if events
            .iter()
            .any(|event| matches!(event, LicenseEvent::LicenseRevoked { .. }))
        {
            self.remove_license_file().map_err(|err| internal(&err))?;
        }
        let mut attributes = BTreeMap::new();
        attributes.insert("cert_id".to_owned(), certificate.cert_id.clone());
        attributes.insert(
            "issuer_key_id".to_owned(),
            certificate.issuer_key_id.clone(),
        );
        lock(&self.audit).push(LicenseAuditEvent {
            action: "DELEGATION_IMPORTED".to_owned(),
            actor_id: actor_id.to_owned(),
            attributes,
        });
        self.queue(events, actor_id);
        Ok(certificate.cert_id)
    }

    fn rebind_fingerprint(&self, actor_id: &str) -> Result<String, LicenseAdminError> {
        let signals = (self.host_signals)();
        let record = self
            .provider
            .rebind(&signals, actor_id)
            .map_err(|err| rejected(&err))?;
        self.collect(actor_id);
        self.persist(BINDING_FILE, &self.provider.binding().to_bytes())
            .map_err(|err| internal(&err))?;
        Ok(record.fingerprint.as_str().to_owned())
    }

    fn drain_audit_events(&self) -> Vec<LicenseAuditEvent> {
        self.collect(LICENSE_SYSTEM_ACTOR);
        if let Err(err) = self.persist_high_water() {
            tracing::warn!(error = %err, "failed to persist the license clock high-water mark");
        }
        std::mem::take(&mut *lock(&self.audit))
    }
}

impl EntitlementProvider for ZlicLicensePort {
    fn is_enabled(&self, capability: EdgeCapability) -> bool {
        self.provider.is_enabled(capability)
    }

    fn edition_label(&self) -> &'static str {
        self.provider.edition_label()
    }
}

/// Returns the timestamp of the newest `print_ledger` row, in Unix milliseconds.
///
/// Feed it to [`ZlicLicenseConfig::trusted_anchor_unix_ms`]: the ledger only moves
/// forward, so a clock rolled back below it is detected. Uses O(log n) reads.
///
/// # Errors
///
/// Returns [`EdgeEnterpriseError`] when the ledger cannot be read or its newest
/// timestamp does not parse.
pub fn newest_ledger_unix_ms(store: &EdgeStore) -> Result<Option<i64>, EdgeEnterpriseError> {
    let exists = |seq: u64| -> Result<bool, EdgeEnterpriseError> {
        Ok(!store.read_ledger_entries(seq, 1)?.is_empty())
    };
    if !exists(1)? {
        return Ok(None);
    }
    let mut low = 1_u64;
    let mut high = 2_u64;
    while exists(high)? {
        low = high;
        high = high.saturating_mul(2);
    }
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if exists(mid)? {
            low = mid;
        } else {
            high = mid;
        }
    }
    let Some(entry) = store.read_ledger_entries(low, 1)?.into_iter().next() else {
        return Ok(None);
    };
    let secs = parse_rfc3339_unix_secs(&entry.occurred_at)?;
    Ok(Some(secs.saturating_mul(1_000)))
}

/// A background service that may run only while a license capability is granted.
///
/// [`LicenseUpkeep`] starts it when the capability becomes granted and stops it when
/// the capability is withdrawn, for example by a revoked or replaced `.zlic`.
pub trait EntitledService: Send + Sync {
    /// Returns whether the service is running.
    fn is_running(&self) -> bool;

    /// Starts the service.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError`] when the service cannot start; the next
    /// upkeep tick tries again.
    fn start(&mut self) -> Result<(), EdgeEnterpriseError>;

    /// Stops the service and waits for it to exit.
    fn stop(&mut self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
}

/// Periodic license upkeep for a serving Edge node.
///
/// Each [`tick`](Self::tick) re-reads the host signals, so Hardware Fingerprint drift
/// is detected while the node runs, writes queued license events to the print
/// ledger, then starts or stops every registered [`EntitledService`] to match the
/// capabilities the license grants now.
pub struct LicenseUpkeep {
    server: EdgeServer,
    port: Arc<ZlicLicensePort>,
    services: Vec<(EdgeCapability, Box<dyn EntitledService>)>,
}

impl fmt::Debug for LicenseUpkeep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LicenseUpkeep")
            .field("port", &self.port)
            .field("services", &self.services.len())
            .finish_non_exhaustive()
    }
}

impl LicenseUpkeep {
    /// Creates the upkeep of `server`, licensed by `port`, with no service.
    #[must_use]
    pub fn new(server: EdgeServer, port: Arc<ZlicLicensePort>) -> Self {
        Self {
            server,
            port,
            services: Vec::new(),
        }
    }

    /// Registers `service`, which runs only while `capability` is granted.
    #[must_use]
    pub fn with_service(
        mut self,
        capability: EdgeCapability,
        service: Box<dyn EntitledService>,
    ) -> Self {
        self.services.push((capability, service));
        self
    }

    /// Runs one upkeep pass.
    pub async fn tick(&mut self) {
        let observer = Arc::clone(&self.port);
        if tokio::task::spawn_blocking(move || observer.observe_host())
            .await
            .is_err()
        {
            tracing::warn!("license host observation task panicked");
        }
        if let Err(err) = self.server.flush_license_audit_events().await {
            tracing::warn!(error = %err, "failed to write license events to the ledger");
        }
        for (capability, service) in &mut self.services {
            let granted = self.port.is_enabled(*capability);
            if granted && !service.is_running() {
                match service.start() {
                    Ok(()) => tracing::info!(
                        ?capability,
                        "license grants the capability; service started"
                    ),
                    Err(err) => {
                        tracing::warn!(?capability, error = %err, "cannot start the entitled service");
                    }
                }
            } else if !granted && service.is_running() {
                tracing::warn!(
                    ?capability,
                    "license no longer grants the capability; stopping the service"
                );
                service.stop().await;
            }
        }
    }

    /// Stops every running service.
    pub async fn stop_services(&mut self) {
        for (_, service) in &mut self.services {
            if service.is_running() {
                service.stop().await;
            }
        }
    }

    /// Runs a pass every `period` on a background task.
    ///
    /// The first pass runs at once. Call [`LicenseUpkeepHandle::shutdown`] on exit
    /// so the registered services stop cleanly.
    #[must_use]
    pub fn spawn(mut self, period: Duration) -> LicenseUpkeepHandle {
        let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(period);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    _ = ticker.tick() => self.tick().await,
                }
            }
            self.stop_services().await;
        });
        LicenseUpkeepHandle { stop_tx, task }
    }
}

/// Handle on a spawned [`LicenseUpkeep`].
#[derive(Debug)]
pub struct LicenseUpkeepHandle {
    stop_tx: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<()>,
}

impl LicenseUpkeepHandle {
    /// Stops the upkeep, then every running service, and waits for both.
    pub async fn shutdown(self) {
        let _ = self.stop_tx.send(());
        if self.task.await.is_err() {
            tracing::warn!("license upkeep task panicked");
        }
    }
}

/// Spawns the periodic license upkeep task for a serving Edge node.
///
/// Every `period` the task re-reads the host signals, so Hardware Fingerprint drift
/// is detected while the node runs, and writes queued license events to the print
/// ledger. Abort the returned handle on shutdown. Use [`LicenseUpkeep`] to also
/// start and stop services with the license.
#[must_use]
pub fn spawn_license_upkeep(
    server: EdgeServer,
    port: Arc<ZlicLicensePort>,
    period: Duration,
) -> tokio::task::JoinHandle<()> {
    let mut upkeep = LicenseUpkeep::new(server, port);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(period);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            upkeep.tick().await;
        }
    })
}
