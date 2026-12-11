//! Persistent bidirectional PQC mTLS 1.3 Hub sync client with pause/resume lifecycle.

// Rust guideline compliant 2026-10-09

use std::fmt::{Debug, Formatter};
use std::future::Future;
use std::io::Cursor;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use http::uri::PathAndQuery;
use hyper_util::rt::TokioIo;
use prost::Message as _;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, NamedGroup, RootCertStore};
use tokio::net::TcpStream;
use tokio::sync::{Notify, broadcast, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::ReceiverStream;
use tonic::Request;
use tonic::client::Grpc;
use tonic::transport::{Endpoint, Uri};
use tonic_prost::ProstCodec;
use zetik_compliance::{ApprovalDecision, ApprovalTargetKind, SignedApprovalManifest};
use zetik_crypto::{CompositeSignature, CompositeVerifyingKey, compute_content_hash};
use zetik_edge::{
    EdgeStore, LedgerEntry, LifecycleState, SealReason, SyncInstallPort, SyncedFragmentInstall,
    SyncedRangeLeaseInstall, SyncedTemplateInstall,
};
use zetik_hub::{
    ClientHelloMsg, ClientSyncPayload, CursorAckMsg, EDGE_SYNC_GRPC_PATH, EdgeLedgerEntryDto,
    EdgeLedgerSealDto, GRPC_SYNC_WIRE_VERSION, HeartbeatMsg, LedgerSegmentPayload,
    MAX_GRPC_SYNC_MESSAGE_BYTES, MigrateStandalonePoolMsg, PushRangeLeaseMsg,
    PushTemplateBundleMsg, RenewCertificateMsg, RequestRangeLeaseMsg, ServerSyncPayload,
    SyncClientMessage, SyncServerMessage, UploadLedgerSegmentMsg, WireFrame,
    compress_ledger_segment_zstd,
};

use crate::cnsa::CnsaEnvelopeCodec;
use crate::credentials::{DEFAULT_RENEWAL_WINDOW_SECS, EdgeCredentials, parse_rfc3339_unix_secs};
use crate::cursor_store::{CursorStore, SyncCursorState};
use crate::error::EdgeEnterpriseError;
use crate::lease_manager::{
    EdgeStoreSyncInstallAdapter, EnterpriseMutationHook, EnterpriseSerialPoolPolicy, OperatorAlert,
    SyncCommand,
};

/// Maximum number of Edge ledger entries uploaded in a single Zstd `Ledger Segment`.
const LEDGER_UPLOAD_BATCH_SIZE: usize = 250;

/// Default initial reconnect backoff after a WAN disconnect.
pub const DEFAULT_SYNC_RECONNECT_INITIAL: Duration = Duration::from_millis(100);

/// Default maximum reconnect backoff during extended WAN outages.
pub const DEFAULT_SYNC_RECONNECT_MAX: Duration = Duration::from_secs(5);

/// Default heartbeat interval on an active Hub gRPC stream.
pub const DEFAULT_SYNC_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(30);

/// Lifecycle state of a [`HubSyncSession`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncSessionState {
    /// Sync is paused (for example on a passive Edge HA Raft follower).
    Paused,
    /// Establishing a pure-Rust `X25519MLKEM768` mTLS 1.3 gRPC stream to Hub.
    Connecting,
    /// Bidirectional gRPC sync stream is active and authenticated.
    Connected,
    /// WAN connection interrupted; Edge operates autonomously offline and retries.
    Disconnected,
    /// Edge node certificate was revoked on Hub; sync permanently halted.
    Revoked,
    /// Sync session was gracefully stopped.
    Stopped,
}

/// Point-in-time status snapshot reported by [`HubSyncHandle::status`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStatusSnapshot {
    /// Current lifecycle state.
    pub state: SyncSessionState,
    /// Negotiated TLS 1.3 key-exchange group (e.g. `"X25519MLKEM768"`).
    pub negotiated_kx_group: Option<String>,
    /// Whether CNSA 2.0 `ML-KEM-1024 + AES-256-GCM` payload envelopes are active.
    pub cnsa_mode: bool,
    /// Last persisted monotonic template sync cursor.
    pub template_cursor: u64,
    /// Last persisted monotonic lease sync cursor.
    pub lease_cursor: u64,
    /// Last Edge ledger sequence number acknowledged by Hub.
    pub ledger_acked_seq_no: u64,
    /// Active leaf certificate RFC 3339 expiration timestamp.
    pub active_cert_not_after: String,
    /// Total count of automatic certificate renewals completed in this session.
    pub renewals_completed: u64,
}

/// Configuration for [`HubSyncSession`].
#[derive(Clone)]
pub struct HubSyncConfig {
    /// Target `zetik-hub` gRPC mTLS 1.3 socket address.
    pub hub_grpc_addr: SocketAddr,
    /// TLS SNI server name verified against the Hub server certificate.
    pub hub_server_name: String,
    /// Confined root directory for credential and cursor persistence.
    pub confined_root: PathBuf,
    /// Path to the persisted [`EdgeCredentials`] JSON file (confined under `confined_root`).
    pub credentials_path: PathBuf,
    /// Path to the persisted [`SyncCursorState`] JSON file (confined under `confined_root`).
    pub cursor_path: PathBuf,
    /// Enable opt-in CNSA 2.0 `ML-KEM-1024 + AES-256-GCM` gRPC payload envelopes.
    pub cnsa_mode: bool,
    /// Hub's `X25519 + ML-KEM-1024` encapsulation key bytes (required when `cnsa_mode` is true).
    pub hub_kem_ek_bytes: Option<Vec<u8>>,
    /// Require a verified signed `ApprovalManifest` on every pushed template and fragment commit.
    ///
    /// Needs [`Self::expected_approval_verifying_key`] as the pinned trust anchor.
    pub require_approval_signature: bool,
    /// Pinned Hub Compliance PQC Authority Key bytes that must sign every `ApprovalManifest`.
    pub expected_approval_verifying_key: Option<Vec<u8>>,
    /// Lead window in seconds before leaf expiry to trigger automatic mTLS renewal.
    pub renewal_window_secs: u64,
    /// Heartbeat interval while connected.
    pub heartbeat_interval: Duration,
    /// Initial reconnect backoff after a WAN cut.
    pub reconnect_initial_backoff: Duration,
    /// Maximum reconnect backoff during extended WAN outages.
    pub reconnect_max_backoff: Duration,
    /// Start in [`SyncSessionState::Paused`] (used by `#124` Raft HA followers).
    pub start_paused: bool,
    /// Maximum gRPC sync message size in bytes.
    pub max_message_bytes: usize,
    /// Optional deterministic clock override in Unix seconds for certificate renewal testing.
    pub clock_override_unix_secs: Option<Arc<RwLock<Option<i64>>>>,
}

impl Debug for HubSyncConfig {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubSyncConfig")
            .field("hub_grpc_addr", &self.hub_grpc_addr)
            .field("hub_server_name", &self.hub_server_name)
            .field("confined_root", &self.confined_root)
            .field("credentials_path", &self.credentials_path)
            .field("cursor_path", &self.cursor_path)
            .field("cnsa_mode", &self.cnsa_mode)
            .field("has_hub_kem_ek", &self.hub_kem_ek_bytes.is_some())
            .field(
                "require_approval_signature",
                &self.require_approval_signature,
            )
            .field("renewal_window_secs", &self.renewal_window_secs)
            .field("start_paused", &self.start_paused)
            .field("max_message_bytes", &self.max_message_bytes)
            .finish_non_exhaustive()
    }
}

impl HubSyncConfig {
    /// Creates a default [`HubSyncConfig`] targeting `hub_grpc_addr` under `confined_root`.
    #[must_use]
    pub fn new(
        hub_grpc_addr: SocketAddr,
        confined_root: impl Into<PathBuf>,
        credentials_path: impl Into<PathBuf>,
        cursor_path: impl Into<PathBuf>,
    ) -> Self {
        Self {
            hub_grpc_addr,
            hub_server_name: "localhost".to_owned(),
            confined_root: confined_root.into(),
            credentials_path: credentials_path.into(),
            cursor_path: cursor_path.into(),
            cnsa_mode: false,
            hub_kem_ek_bytes: None,
            require_approval_signature: false,
            expected_approval_verifying_key: None,
            renewal_window_secs: DEFAULT_RENEWAL_WINDOW_SECS,
            heartbeat_interval: DEFAULT_SYNC_HEARTBEAT_INTERVAL,
            reconnect_initial_backoff: DEFAULT_SYNC_RECONNECT_INITIAL,
            reconnect_max_backoff: DEFAULT_SYNC_RECONNECT_MAX,
            start_paused: false,
            max_message_bytes: MAX_GRPC_SYNC_MESSAGE_BYTES,
            clock_override_unix_secs: None,
        }
    }
}

/// Builder and launcher for the Edge-to-Hub bidirectional gRPC sync loop.
#[derive(Debug, Clone, Copy)]
pub struct HubSyncSession;

/// Controllable handle for a running [`HubSyncSession`] (start/pause/resume/stop).
pub struct HubSyncHandle {
    cmd_tx: mpsc::Sender<SyncCommand>,
    status_rx: watch::Receiver<SyncStatusSnapshot>,
    mutation_hook: EnterpriseMutationHook,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Debug for HubSyncHandle {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubSyncHandle")
            .field("status", &*self.status_rx.borrow())
            .finish_non_exhaustive()
    }
}

impl HubSyncHandle {
    /// Returns the latest [`SyncStatusSnapshot`].
    #[must_use]
    pub fn status(&self) -> SyncStatusSnapshot {
        self.status_rx.borrow().clone()
    }

    /// Subscribes to status transitions without polling or fixed sleeps.
    #[must_use]
    pub fn subscribe_status(&self) -> watch::Receiver<SyncStatusSnapshot> {
        self.status_rx.clone()
    }

    /// Subscribes to [`OperatorAlert`] notifications.
    #[must_use]
    pub fn subscribe_alerts(&self) -> broadcast::Receiver<OperatorAlert> {
        self.mutation_hook.subscribe_alerts()
    }

    /// Pauses Hub synchronization and disconnects any active gRPC stream.
    ///
    /// Designed for `#124` Raft HA followers stepping down from leadership.
    pub fn pause(&self) {
        let _ = self.cmd_tx.try_send(SyncCommand::Pause);
    }

    /// Resumes Hub synchronization from persisted monotonic cursors.
    ///
    /// Designed for `#124` Raft HA nodes promoted to active leader.
    pub fn resume(&self) {
        let _ = self.cmd_tx.try_send(SyncCommand::Resume);
    }

    /// Requests an asynchronous Range Lease allocation from Hub for `pool_id`.
    pub fn request_range_lease(
        &self,
        pool_id: impl Into<String>,
        slice_size: Option<i64>,
        reason: impl Into<String>,
    ) {
        let _ = self.cmd_tx.try_send(SyncCommand::RequestRangeLease {
            pool_id: pool_id.into(),
            slice_size,
            reason: reason.into(),
        });
    }

    /// Initiates an explicit standalone-to-Hub serial pool migration handshake.
    pub fn migrate_standalone_pool(
        &self,
        pool_id: impl Into<String>,
        high_water_mark: i64,
        slice_size: Option<i64>,
    ) {
        let _ = self.cmd_tx.try_send(SyncCommand::MigrateStandalonePool {
            pool_id: pool_id.into(),
            high_water_mark,
            slice_size,
        });
    }

    /// Wakes the upstream Zstd `Ledger Segment` catch-up uploader immediately.
    pub fn trigger_ledger_sync(&self) {
        let _ = self.cmd_tx.try_send(SyncCommand::TriggerLedgerSync);
    }

    /// Triggers an immediate mTLS leaf certificate renewal request over the active gRPC stream.
    pub fn trigger_certificate_renewal(&self, force: bool) {
        let _ = self
            .cmd_tx
            .try_send(SyncCommand::TriggerCertificateRenewal { force });
    }

    /// Gracefully stops the sync session and waits for its background task to exit.
    pub async fn stop(self) {
        self.stop_ref().await;
    }

    pub(crate) async fn stop_ref(&self) {
        let tx = self.shutdown_tx.lock().ok().and_then(|mut g| g.take());
        if let Some(sender) = tx {
            let _ = sender.send(());
        }
        let handle = self.task.lock().ok().and_then(|mut g| g.take());
        if let Some(join) = handle {
            let _ = join.await;
        }
    }
}

/// Crate-internal ledger sealer allowing HA mode to replicate PQC seals through Raft.
pub(crate) trait LedgerSealer: Send + Sync {
    fn seal_ledger(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<(), EdgeEnterpriseError>> + Send + '_>>;
}

struct StandaloneLedgerSealer {
    store: EdgeStore,
}

impl LedgerSealer for StandaloneLedgerSealer {
    fn seal_ledger(
        &self,
    ) -> Pin<Box<dyn Future<Output = Result<(), EdgeEnterpriseError>> + Send + '_>> {
        let store = self.store.clone();
        Box::pin(async move {
            let _ = store.seal_ledger(SealReason::Manual)?;
            Ok(())
        })
    }
}

/// Snapshot of local Raft consensus health reported in Hub sync heartbeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RaftHealthSnapshot {
    pub(crate) role: String,
    pub(crate) term: u64,
    pub(crate) leader_id: u64,
    pub(crate) voter_count: u32,
}

impl Default for RaftHealthSnapshot {
    fn default() -> Self {
        Self {
            role: "STANDALONE".to_owned(),
            term: 0,
            leader_id: 0,
            voter_count: 1,
        }
    }
}

/// Internal provider supplying live Raft consensus health for Hub heartbeats.
pub(crate) trait RaftHealthProvider: Send + Sync {
    fn snapshot(&self) -> RaftHealthSnapshot;
}

struct StandaloneRaftHealthProvider;

impl RaftHealthProvider for StandaloneRaftHealthProvider {
    fn snapshot(&self) -> RaftHealthSnapshot {
        RaftHealthSnapshot::default()
    }
}

impl HubSyncSession {
    /// Starts a [`HubSyncSession`] targeting a standalone [`EdgeStore`].
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError`] if credentials or cursor files cannot be loaded or
    /// if CNSA 2.0 mode is enabled without a valid Hub encapsulation key.
    pub fn start(
        config: HubSyncConfig,
        store: EdgeStore,
        pool_policy: EnterpriseSerialPoolPolicy,
        mutation_hook: EnterpriseMutationHook,
    ) -> Result<HubSyncHandle, EdgeEnterpriseError> {
        let install_port: Arc<dyn SyncInstallPort> =
            Arc::new(EdgeStoreSyncInstallAdapter::new(store.clone()));
        Self::start_with_install_port(config, store, install_port, pool_policy, mutation_hook)
    }

    /// Starts a [`HubSyncSession`] with a custom [`SyncInstallPort`] (for `#124` Raft HA).
    ///
    /// # Errors
    ///
    /// Returns [`EdgeEnterpriseError`] if credentials or cursor files cannot be loaded or
    /// if CNSA 2.0 mode is enabled without a valid Hub encapsulation key.
    pub fn start_with_install_port(
        config: HubSyncConfig,
        store: EdgeStore,
        install_port: Arc<dyn SyncInstallPort>,
        pool_policy: EnterpriseSerialPoolPolicy,
        mutation_hook: EnterpriseMutationHook,
    ) -> Result<HubSyncHandle, EdgeEnterpriseError> {
        let ledger_sealer: Arc<dyn LedgerSealer> = Arc::new(StandaloneLedgerSealer {
            store: store.clone(),
        });
        let raft_health: Arc<dyn RaftHealthProvider> = Arc::new(StandaloneRaftHealthProvider);
        Self::start_with_ports(
            config,
            store,
            install_port,
            ledger_sealer,
            raft_health,
            pool_policy,
            mutation_hook,
        )
    }

    pub(crate) fn start_with_ports(
        config: HubSyncConfig,
        store: EdgeStore,
        install_port: Arc<dyn SyncInstallPort>,
        ledger_sealer: Arc<dyn LedgerSealer>,
        raft_health: Arc<dyn RaftHealthProvider>,
        pool_policy: EnterpriseSerialPoolPolicy,
        mutation_hook: EnterpriseMutationHook,
    ) -> Result<HubSyncHandle, EdgeEnterpriseError> {
        if config.require_approval_signature && config.expected_approval_verifying_key.is_none() {
            return Err(EdgeEnterpriseError::InvalidInput(
                "require_approval_signature needs a pinned expected_approval_verifying_key"
                    .to_owned(),
            ));
        }
        let creds =
            EdgeCredentials::load_confined(&config.confined_root, &config.credentials_path)?;
        let cursor_store = CursorStore::new(&config.confined_root, &config.cursor_path)?;
        let cursor_state = cursor_store.load()?;

        let cnsa_codec = if config.cnsa_mode {
            let hub_ek = config.hub_kem_ek_bytes.as_deref().ok_or_else(|| {
                EdgeEnterpriseError::InvalidInput(
                    "cnsa_mode requires hub_kem_ek_bytes to be configured".to_owned(),
                )
            })?;
            Some(CnsaEnvelopeCodec::generate(&creds.edge_node_id, hub_ek)?)
        } else {
            None
        };

        let initial_state = if config.start_paused {
            SyncSessionState::Paused
        } else {
            SyncSessionState::Connecting
        };
        let initial_snapshot = SyncStatusSnapshot {
            state: initial_state,
            negotiated_kx_group: None,
            cnsa_mode: config.cnsa_mode,
            template_cursor: cursor_state.template_cursor,
            lease_cursor: cursor_state.lease_cursor,
            ledger_acked_seq_no: cursor_state.ledger_acked_seq_no,
            active_cert_not_after: creds.not_after.clone(),
            renewals_completed: 0,
        };

        let (status_tx, status_rx) = watch::channel(initial_snapshot);
        let (cmd_tx, cmd_rx) = mpsc::channel::<SyncCommand>(64);
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        mutation_hook.attach_command_channel(cmd_tx.clone());
        let hook_clone = mutation_hook.clone();

        let task = tokio::spawn(async move {
            run_sync_supervisor(
                config,
                creds,
                cursor_store,
                cursor_state,
                cnsa_codec,
                store,
                install_port,
                ledger_sealer,
                raft_health,
                pool_policy,
                hook_clone,
                status_tx,
                cmd_rx,
                shutdown_rx,
            )
            .await;
        });

        Ok(HubSyncHandle {
            cmd_tx,
            status_rx,
            mutation_hook,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            task: Mutex::new(Some(task)),
        })
    }
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "supervisor loop owns all session collaborators and reconnect state transitions"
)]
async fn run_sync_supervisor(
    config: HubSyncConfig,
    mut creds: EdgeCredentials,
    cursor_store: CursorStore,
    mut cursor_state: SyncCursorState,
    cnsa_codec: Option<CnsaEnvelopeCodec>,
    store: EdgeStore,
    install_port: Arc<dyn SyncInstallPort>,
    ledger_sealer: Arc<dyn LedgerSealer>,
    raft_health: Arc<dyn RaftHealthProvider>,
    pool_policy: EnterpriseSerialPoolPolicy,
    mutation_hook: EnterpriseMutationHook,
    status_tx: watch::Sender<SyncStatusSnapshot>,
    mut cmd_rx: mpsc::Receiver<SyncCommand>,
    mut shutdown_rx: oneshot::Receiver<()>,
) {
    let mut paused = config.start_paused;
    let mut backoff = config.reconnect_initial_backoff;
    let mut renewals_completed: u64 = 0;
    let mut pending_commands: Vec<SyncCommand> = Vec::new();
    let ledger_wake = mutation_hook.ledger_wake_handle();

    loop {
        if paused {
            update_status(
                &status_tx,
                SyncSessionState::Paused,
                None,
                config.cnsa_mode,
                &cursor_state,
                &creds.not_after,
                renewals_completed,
            );
            tokio::select! {
                _ = &mut shutdown_rx => break,
                cmd = cmd_rx.recv() => {
                    match cmd {
                        Some(SyncCommand::Resume) => {
                            paused = false;
                            backoff = config.reconnect_initial_backoff;
                        }
                        Some(SyncCommand::Pause) => {}
                        Some(other) => pending_commands.push(other),
                        None => break,
                    }
                }
            }
            continue;
        }

        update_status(
            &status_tx,
            SyncSessionState::Connecting,
            None,
            config.cnsa_mode,
            &cursor_state,
            &creds.not_after,
            renewals_completed,
        );

        let outcome = run_single_connection(
            &config,
            &mut creds,
            &cursor_store,
            &mut cursor_state,
            cnsa_codec.as_ref(),
            &store,
            &install_port,
            &ledger_sealer,
            &raft_health,
            &pool_policy,
            &mutation_hook,
            &status_tx,
            &mut cmd_rx,
            &mut pending_commands,
            &ledger_wake,
            &mut shutdown_rx,
            &mut renewals_completed,
        )
        .await;

        match outcome {
            ConnectionOutcome::Shutdown => break,
            ConnectionOutcome::Paused => {
                paused = true;
            }
            ConnectionOutcome::Revoked(reason) => {
                update_status(
                    &status_tx,
                    SyncSessionState::Revoked,
                    None,
                    config.cnsa_mode,
                    &cursor_state,
                    &creds.not_after,
                    renewals_completed,
                );
                mutation_hook.emit_alert(OperatorAlert::NodeRevoked {
                    edge_node_id: creds.edge_node_id.clone(),
                    reason,
                });
                // Stay in Revoked state until stopped.
                let _ = shutdown_rx.await;
                break;
            }
            ConnectionOutcome::ReconnectImmediate => {
                backoff = config.reconnect_initial_backoff;
            }
            ConnectionOutcome::Disconnected(reason) => {
                update_status(
                    &status_tx,
                    SyncSessionState::Disconnected,
                    None,
                    config.cnsa_mode,
                    &cursor_state,
                    &creds.not_after,
                    renewals_completed,
                );
                mutation_hook.emit_alert(OperatorAlert::WanDisconnected { reason });

                let sleep = tokio::time::sleep(backoff);
                tokio::pin!(sleep);
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(SyncCommand::Pause) => {
                                paused = true;
                            }
                            Some(SyncCommand::Resume) => {
                                backoff = config.reconnect_initial_backoff;
                            }
                            Some(other) => pending_commands.push(other),
                            None => break,
                        }
                    }
                    () = &mut sleep => {
                        backoff = (backoff * 2).min(config.reconnect_max_backoff);
                    }
                }
            }
        }
    }

    update_status(
        &status_tx,
        SyncSessionState::Stopped,
        None,
        config.cnsa_mode,
        &cursor_state,
        &creds.not_after,
        renewals_completed,
    );
}

enum ConnectionOutcome {
    Shutdown,
    Paused,
    Revoked(String),
    ReconnectImmediate,
    Disconnected(String),
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "single gRPC session handshake, replay, and bidirectional select loop share stream state"
)]
async fn run_single_connection(
    config: &HubSyncConfig,
    creds: &mut EdgeCredentials,
    cursor_store: &CursorStore,
    cursor_state: &mut SyncCursorState,
    cnsa_codec: Option<&CnsaEnvelopeCodec>,
    store: &EdgeStore,
    install_port: &Arc<dyn SyncInstallPort>,
    ledger_sealer: &Arc<dyn LedgerSealer>,
    raft_health: &Arc<dyn RaftHealthProvider>,
    pool_policy: &EnterpriseSerialPoolPolicy,
    mutation_hook: &EnterpriseMutationHook,
    status_tx: &watch::Sender<SyncStatusSnapshot>,
    cmd_rx: &mut mpsc::Receiver<SyncCommand>,
    pending_commands: &mut Vec<SyncCommand>,
    ledger_wake: &Arc<Notify>,
    shutdown_rx: &mut oneshot::Receiver<()>,
    renewals_completed: &mut u64,
) -> ConnectionOutcome {
    let tls_config = match build_edge_mtls_client_config(creds) {
        Ok(cfg) => cfg,
        Err(err) => return ConnectionOutcome::Disconnected(err.to_string()),
    };

    let negotiated_kx_holder: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let kx_clone = Arc::clone(&negotiated_kx_holder);
    let target_addr = config.hub_grpc_addr;
    let server_name = config.hub_server_name.clone();

    let uri_str = format!(
        "https://{}:{}",
        config.hub_server_name,
        config.hub_grpc_addr.port()
    );
    let endpoint = match Endpoint::from_shared(uri_str) {
        Ok(ep) => ep,
        Err(err) => return ConnectionOutcome::Disconnected(format!("invalid gRPC URI: {err}")),
    };

    let channel_res = endpoint
        .connect_with_connector(tower::service_fn(move |_uri: Uri| {
            let tls_cfg = Arc::clone(&tls_config);
            let sni_str = server_name.clone();
            let kx_out = Arc::clone(&kx_clone);
            async move {
                let tcp = TcpStream::connect(target_addr).await?;
                let sni = ServerName::try_from(sni_str).map_err(|err| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string())
                })?;
                let connector = TlsConnector::from(tls_cfg);
                let tls_stream = connector.connect(sni, tcp).await?;
                if let Some(group) = tls_stream.get_ref().1.negotiated_key_exchange_group()
                    && let Ok(mut guard) = kx_out.lock()
                {
                    *guard = Some(format_named_group(group.name()));
                }
                Ok::<_, std::io::Error>(TokioIo::new(tls_stream))
            }
        }))
        .await;

    let channel = match channel_res {
        Ok(ch) => ch,
        Err(err) => return ConnectionOutcome::Disconnected(format!("mTLS gRPC connect: {err}")),
    };

    let mut grpc = Grpc::new(channel)
        .max_decoding_message_size(config.max_message_bytes)
        .max_encoding_message_size(config.max_message_bytes);
    if let Err(err) = grpc.ready().await {
        return ConnectionOutcome::Disconnected(format!("gRPC channel not ready: {err}"));
    }

    let (out_tx, out_rx) = mpsc::channel::<WireFrame>(64);
    let mut outbound_seq: u64 = 0;

    // Queue initial ClientHello immediately so the stream handshake completes.
    let hello = SyncClientMessage {
        payload: Some(ClientSyncPayload::ClientHello(ClientHelloMsg {
            edge_node_id: creds.edge_node_id.clone(),
            template_cursor: cursor_state.template_cursor,
            lease_cursor: cursor_state.lease_cursor,
            ledger_last_seq_no: cursor_state.ledger_acked_seq_no,
            cnsa_mode: config.cnsa_mode,
            edge_kem_ek: cnsa_codec.map_or_else(Vec::new, CnsaEnvelopeCodec::edge_kem_ek_bytes),
            client_version: env!("CARGO_PKG_VERSION").to_owned(),
        })),
    };
    let hello_frame = match encode_client_msg(&hello, cnsa_codec, &mut outbound_seq) {
        Ok(f) => f,
        Err(err) => return ConnectionOutcome::Disconnected(err.to_string()),
    };
    if out_tx.send(hello_frame).await.is_err() {
        return ConnectionOutcome::Disconnected("outbound stream closed".to_owned());
    }

    let req = Request::new(ReceiverStream::new(out_rx));
    let codec = ProstCodec::<WireFrame, WireFrame>::default();
    let resp = match grpc
        .streaming(req, PathAndQuery::from_static(EDGE_SYNC_GRPC_PATH), codec)
        .await
    {
        Ok(r) => r,
        Err(status) => {
            if status.code() == tonic::Code::PermissionDenied
                && status.message().contains("revoked")
            {
                return ConnectionOutcome::Revoked(status.message().to_owned());
            }
            return ConnectionOutcome::Disconnected(format!("open gRPC stream: {status}"));
        }
    };

    let mut inbound = resp.into_inner();

    // Wait for ServerHello.
    let first_frame = match inbound.next().await {
        Some(Ok(f)) => f,
        Some(Err(status)) => {
            if status.code() == tonic::Code::PermissionDenied
                && status.message().contains("revoked")
            {
                return ConnectionOutcome::Revoked(status.message().to_owned());
            }
            return ConnectionOutcome::Disconnected(format!("read ServerHello: {status}"));
        }
        None => {
            return ConnectionOutcome::Disconnected("stream closed before ServerHello".to_owned());
        }
    };

    let server_hello_msg = match decode_server_frame(&first_frame, cnsa_codec) {
        Ok(SyncServerMessage {
            payload: Some(ServerSyncPayload::ServerHello(sh)),
        }) => sh,
        Ok(_) => {
            return ConnectionOutcome::Disconnected(
                "expected ServerHello as first Hub frame".to_owned(),
            );
        }
        Err(err) => return ConnectionOutcome::Disconnected(err.to_string()),
    };

    if server_hello_msg.server_ledger_seq_no > cursor_state.ledger_acked_seq_no {
        cursor_state.ledger_acked_seq_no = server_hello_msg.server_ledger_seq_no;
        save_cursor_blocking(cursor_store, cursor_state).await;
    }

    let negotiated_kx = negotiated_kx_holder
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .unwrap_or(server_hello_msg.negotiated_kx_group);

    update_status(
        status_tx,
        SyncSessionState::Connected,
        Some(negotiated_kx.clone()),
        server_hello_msg.cnsa_mode,
        cursor_state,
        &creds.not_after,
        *renewals_completed,
    );
    mutation_hook.emit_alert(OperatorAlert::WanReconnected {
        negotiated_kx_group: negotiated_kx.clone(),
        cnsa_mode: server_hello_msg.cnsa_mode,
    });

    // Check if leaf certificate needs proactive renewal on connect.
    let now_unix = current_unix_secs(config);
    if creds.needs_renewal(now_unix, config.renewal_window_secs) {
        let renew_msg = SyncClientMessage {
            payload: Some(ClientSyncPayload::RenewCertificate(RenewCertificateMsg {
                force_renew: false,
            })),
        };
        if let Ok(frame) = encode_client_msg(&renew_msg, cnsa_codec, &mut outbound_seq) {
            let _ = out_tx.send(frame).await;
        }
    }

    // Flush any queued commands accumulated while offline/paused.
    let queued = std::mem::take(pending_commands);
    for cmd in queued {
        if let Err(err) = dispatch_client_command(
            cmd,
            store,
            ledger_sealer.as_ref(),
            &creds.edge_node_id,
            cursor_state,
            cnsa_codec,
            &mut outbound_seq,
            &out_tx,
        )
        .await
        {
            return ConnectionOutcome::Disconnected(err.to_string());
        }
    }

    // Immediately trigger upstream ledger catch-up for entries created while offline.
    if let Err(err) = upload_pending_ledger_segments(
        store,
        ledger_sealer.as_ref(),
        &creds.edge_node_id,
        cursor_state.ledger_acked_seq_no,
        cnsa_codec,
        &mut outbound_seq,
        &out_tx,
    )
    .await
    {
        return ConnectionOutcome::Disconnected(err.to_string());
    }

    let mut heartbeat_tick = tokio::time::interval(config.heartbeat_interval);
    heartbeat_tick.tick().await; // consume immediate first tick

    loop {
        tokio::select! {
            biased;
            _ = &mut *shutdown_rx => {
                return ConnectionOutcome::Shutdown;
            }
            next_frame = inbound.next() => {
                let frame = match next_frame {
                    Some(Ok(f)) => f,
                    Some(Err(status)) => {
                        if status.code() == tonic::Code::PermissionDenied
                            && status.message().contains("revoked")
                        {
                            return ConnectionOutcome::Revoked(status.message().to_owned());
                        }
                        return ConnectionOutcome::Disconnected(format!("gRPC stream error: {status}"));
                    }
                    None => {
                        return ConnectionOutcome::Disconnected("Hub closed gRPC sync stream".to_owned());
                    }
                };

                let msg = match decode_server_frame(&frame, cnsa_codec) {
                    Ok(m) => m,
                    Err(err) => return ConnectionOutcome::Disconnected(err.to_string()),
                };

                let Some(payload) = msg.payload else { continue };
                match payload {
                    ServerSyncPayload::PushTemplateBundle(bundle) => {
                        if let Err(err) = apply_template_bundle(config, install_port.as_ref(), &bundle) {
                            return ConnectionOutcome::Disconnected(err.to_string());
                        }
                        if bundle.sync_seq > cursor_state.template_cursor {
                            cursor_state.template_cursor = bundle.sync_seq;
                            save_cursor_blocking(cursor_store, cursor_state).await;
                        }
                        send_cursor_ack(cursor_state, cnsa_codec, &mut outbound_seq, &out_tx).await;
                        update_status(
                            status_tx,
                            SyncSessionState::Connected,
                            Some(negotiated_kx.clone()),
                            server_hello_msg.cnsa_mode,
                            cursor_state,
                            &creds.not_after,
                            *renewals_completed,
                        );
                    }
                    ServerSyncPayload::PushRangeLease(lease) => {
                        if let Err(err) = apply_range_lease(install_port.as_ref(), pool_policy, mutation_hook, &lease) {
                            return ConnectionOutcome::Disconnected(err.to_string());
                        }
                        if lease.sync_seq > cursor_state.lease_cursor {
                            cursor_state.lease_cursor = lease.sync_seq;
                            save_cursor_blocking(cursor_store, cursor_state).await;
                        }
                        send_cursor_ack(cursor_state, cnsa_codec, &mut outbound_seq, &out_tx).await;
                        update_status(
                            status_tx,
                            SyncSessionState::Connected,
                            Some(negotiated_kx.clone()),
                            server_hello_msg.cnsa_mode,
                            cursor_state,
                            &creds.not_after,
                            *renewals_completed,
                        );
                    }
                    ServerSyncPayload::MigrationAck(ack) => {
                        let retire_store = store.clone();
                        let retire_pool_id = ack.pool_id.clone();
                        let _ = tokio::task::spawn_blocking(move || {
                            retire_store.retire_standalone_leases_for_migration(&retire_pool_id)
                        })
                        .await;
                        if let Some(lease) = ack.initial_lease {
                            if let Err(err) = apply_range_lease(install_port.as_ref(), pool_policy, mutation_hook, &lease) {
                                return ConnectionOutcome::Disconnected(err.to_string());
                            }
                            if lease.sync_seq > cursor_state.lease_cursor {
                                cursor_state.lease_cursor = lease.sync_seq;
                            }
                        }
                        cursor_state.migrated_pools.insert(ack.pool_id);
                        save_cursor_blocking(cursor_store, cursor_state).await;
                        send_cursor_ack(cursor_state, cnsa_codec, &mut outbound_seq, &out_tx).await;
                        update_status(
                            status_tx,
                            SyncSessionState::Connected,
                            Some(negotiated_kx.clone()),
                            server_hello_msg.cnsa_mode,
                            cursor_state,
                            &creds.not_after,
                            *renewals_completed,
                        );
                    }
                    ServerSyncPayload::LedgerSegmentAck(ack) => {
                        if ack.last_seq_no > cursor_state.ledger_acked_seq_no {
                            cursor_state.ledger_acked_seq_no = ack.last_seq_no;
                            save_cursor_blocking(cursor_store, cursor_state).await;
                            update_status(
                                status_tx,
                                SyncSessionState::Connected,
                                Some(negotiated_kx.clone()),
                                server_hello_msg.cnsa_mode,
                                cursor_state,
                                &creds.not_after,
                                *renewals_completed,
                            );
                            // Wake uploader in case additional entries arrived while the
                            // previous Ledger Segment was in flight or exceeded batch size.
                            ledger_wake.notify_one();
                        }
                    }
                    ServerSyncPayload::RenewedCertificate(renewed) => {
                        if let Ok(not_after_unix) = parse_rfc3339_unix_secs(&renewed.not_after) {
                            creds.client_cert_pem = renewed.cert_pem;
                            creds.client_key_pem = renewed.private_key_pem;
                            creds.ca_cert_pem = renewed.ca_cert_pem;
                            creds.not_after.clone_from(&renewed.not_after);
                            creds.not_after_unix = not_after_unix;
                            let _ = creds.save_confined(&config.confined_root, &config.credentials_path);
                            *renewals_completed = renewals_completed.saturating_add(1);
                            mutation_hook.emit_alert(OperatorAlert::CertificateRenewed {
                                edge_node_id: creds.edge_node_id.clone(),
                                not_after: renewed.not_after,
                            });
                            // Reconnect immediately so the new leaf cert is active on TLS 1.3.
                            return ConnectionOutcome::ReconnectImmediate;
                        }
                    }
                    ServerSyncPayload::SyncError(err) => {
                        tracing::warn!(
                            code = %err.code,
                            message = %err.message,
                            "Hub returned SyncError on gRPC sync stream"
                        );
                    }
                    ServerSyncPayload::HeartbeatAck(_)
                    | ServerSyncPayload::ServerHello(_) => {}
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(SyncCommand::Pause) => return ConnectionOutcome::Paused,
                    Some(SyncCommand::Resume) => {}
                    Some(other) => {
                        if let Err(err) = dispatch_client_command(
                            other,
                            store,
                            ledger_sealer.as_ref(),
                            &creds.edge_node_id,
                            cursor_state,
                            cnsa_codec,
                            &mut outbound_seq,
                            &out_tx,
                        )
                        .await
                        {
                            return ConnectionOutcome::Disconnected(err.to_string());
                        }
                    }
                    None => return ConnectionOutcome::Shutdown,
                }
            }
            () = ledger_wake.notified() => {
                if let Err(err) = upload_pending_ledger_segments(
                    store,
                    ledger_sealer.as_ref(),
                    &creds.edge_node_id,
                    cursor_state.ledger_acked_seq_no,
                    cnsa_codec,
                    &mut outbound_seq,
                    &out_tx,
                )
                .await
                {
                    return ConnectionOutcome::Disconnected(err.to_string());
                }
            }
            _ = heartbeat_tick.tick() => {
                let now = current_unix_secs(config);
                let health = raft_health.snapshot();
                let hb = SyncClientMessage {
                    payload: Some(ClientSyncPayload::Heartbeat(HeartbeatMsg {
                        edge_node_id: creds.edge_node_id.clone(),
                        queued_jobs: 0,
                        active_lease_count: 0,
                        exhausted_pools: Vec::new(),
                        timestamp_unix_secs: u64::try_from(now).unwrap_or(0),
                        raft_role: health.role,
                        raft_term: health.term,
                        raft_leader_id: health.leader_id,
                        raft_voter_count: health.voter_count,
                    })),
                };
                if let Ok(frame) = encode_client_msg(&hb, cnsa_codec, &mut outbound_seq)
                    && out_tx.send(frame).await.is_err()
                {
                    return ConnectionOutcome::Disconnected("heartbeat send failed".to_owned());
                }
                if creds.needs_renewal(now, config.renewal_window_secs) {
                    let renew_msg = SyncClientMessage {
                        payload: Some(ClientSyncPayload::RenewCertificate(RenewCertificateMsg {
                            force_renew: false,
                        })),
                    };
                    if let Ok(frame) = encode_client_msg(&renew_msg, cnsa_codec, &mut outbound_seq) {
                        let _ = out_tx.send(frame).await;
                    }
                }
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "client command dispatcher forwards session collaborators directly"
)]
async fn dispatch_client_command(
    cmd: SyncCommand,
    store: &EdgeStore,
    ledger_sealer: &dyn LedgerSealer,
    edge_node_id: &str,
    cursor_state: &SyncCursorState,
    cnsa_codec: Option<&CnsaEnvelopeCodec>,
    outbound_seq: &mut u64,
    out_tx: &mpsc::Sender<WireFrame>,
) -> Result<(), EdgeEnterpriseError> {
    match cmd {
        SyncCommand::RequestRangeLease {
            pool_id,
            slice_size,
            reason,
        } => {
            let msg = SyncClientMessage {
                payload: Some(ClientSyncPayload::RequestRangeLease(RequestRangeLeaseMsg {
                    pool_id,
                    slice_size: slice_size.unwrap_or(0),
                    reason,
                })),
            };
            let frame = encode_client_msg(&msg, cnsa_codec, outbound_seq)?;
            out_tx
                .send(frame)
                .await
                .map_err(|_| EdgeEnterpriseError::Grpc("outbound channel closed".to_owned()))?;
        }
        SyncCommand::MigrateStandalonePool {
            pool_id,
            high_water_mark,
            slice_size,
        } => {
            let msg = SyncClientMessage {
                payload: Some(ClientSyncPayload::MigrateStandalonePool(
                    MigrateStandalonePoolMsg {
                        pool_id,
                        reported_high_water_mark: high_water_mark,
                        slice_size: slice_size.unwrap_or(0),
                    },
                )),
            };
            let frame = encode_client_msg(&msg, cnsa_codec, outbound_seq)?;
            out_tx
                .send(frame)
                .await
                .map_err(|_| EdgeEnterpriseError::Grpc("outbound channel closed".to_owned()))?;
        }
        SyncCommand::TriggerLedgerSync => {
            upload_pending_ledger_segments(
                store,
                ledger_sealer,
                edge_node_id,
                cursor_state.ledger_acked_seq_no,
                cnsa_codec,
                outbound_seq,
                out_tx,
            )
            .await?;
        }
        SyncCommand::TriggerCertificateRenewal { force } => {
            let msg = SyncClientMessage {
                payload: Some(ClientSyncPayload::RenewCertificate(RenewCertificateMsg {
                    force_renew: force,
                })),
            };
            let frame = encode_client_msg(&msg, cnsa_codec, outbound_seq)?;
            out_tx
                .send(frame)
                .await
                .map_err(|_| EdgeEnterpriseError::Grpc("outbound channel closed".to_owned()))?;
        }
        SyncCommand::Pause | SyncCommand::Resume => {}
    }
    Ok(())
}

async fn send_cursor_ack(
    cursor_state: &SyncCursorState,
    cnsa_codec: Option<&CnsaEnvelopeCodec>,
    outbound_seq: &mut u64,
    out_tx: &mpsc::Sender<WireFrame>,
) {
    let ack = SyncClientMessage {
        payload: Some(ClientSyncPayload::CursorAck(CursorAckMsg {
            template_cursor: cursor_state.template_cursor,
            lease_cursor: cursor_state.lease_cursor,
            ledger_last_seq_no: cursor_state.ledger_acked_seq_no,
        })),
    };
    if let Ok(frame) = encode_client_msg(&ack, cnsa_codec, outbound_seq) {
        let _ = out_tx.send(frame).await;
    }
}

async fn save_cursor_blocking(cursor_store: &CursorStore, cursor_state: &SyncCursorState) {
    let cs = cursor_store.clone();
    let state = cursor_state.clone();
    let _ = tokio::task::spawn_blocking(move || cs.save(&state)).await;
}

async fn upload_pending_ledger_segments(
    store: &EdgeStore,
    ledger_sealer: &dyn LedgerSealer,
    edge_node_id: &str,
    ledger_acked_seq_no: u64,
    cnsa_codec: Option<&CnsaEnvelopeCodec>,
    outbound_seq: &mut u64,
    out_tx: &mpsc::Sender<WireFrame>,
) -> Result<(), EdgeEnterpriseError> {
    let from_seq = ledger_acked_seq_no.saturating_add(1);
    let read_store = store.clone();
    let mut entries = tokio::task::spawn_blocking(move || {
        read_store.read_ledger_entries(from_seq, LEDGER_UPLOAD_BATCH_SIZE)
    })
    .await
    .map_err(|err| EdgeEnterpriseError::Grpc(format!("read ledger task failed: {err}")))??;
    if entries.is_empty() {
        return Ok(());
    }

    // Hub requires every uploaded Ledger Segment to end on an Ed25519 + ML-DSA-65 composite seal.
    // If an earlier entry in the batch is already sealed, upload up to that sealed boundary first;
    // otherwise trigger a replicated (HA) or local (standalone) seal and re-read up to the seal.
    if entries.last().is_none_or(|e| e.seal.is_none()) {
        if let Some(last_sealed_pos) = entries.iter().rposition(|e| e.seal.is_some()) {
            entries.truncate(last_sealed_pos.saturating_add(1));
        } else {
            ledger_sealer.seal_ledger().await?;
            let reread_store = store.clone();
            entries = tokio::task::spawn_blocking(move || {
                reread_store.read_ledger_entries(from_seq, LEDGER_UPLOAD_BATCH_SIZE + 1)
            })
            .await
            .map_err(|err| {
                EdgeEnterpriseError::Grpc(format!("re-read ledger task failed: {err}"))
            })??;
            let Some(last_sealed_pos) = entries.iter().rposition(|e| e.seal.is_some()) else {
                return Ok(());
            };
            entries.truncate(last_sealed_pos.saturating_add(1));
        }
    }

    let first_seq_no = entries.first().map_or(from_seq, |e| e.seq_no);
    let last_seq_no = entries.last().map_or(from_seq, |e| e.seq_no);
    let dto_entries: Vec<EdgeLedgerEntryDto> =
        entries.into_iter().map(ledger_entry_to_dto).collect();
    let payload = LedgerSegmentPayload {
        edge_node_id: edge_node_id.to_owned(),
        entries: dto_entries,
    };
    let raw_json = serde_json::to_vec(&payload)
        .map_err(|err| EdgeEnterpriseError::Grpc(format!("serialize ledger segment: {err}")))?;
    let zstd_payload = tokio::task::spawn_blocking(move || compress_ledger_segment_zstd(&raw_json))
        .await
        .map_err(|err| EdgeEnterpriseError::Grpc(format!("compress ledger task failed: {err}")))?
        .map_err(|err| EdgeEnterpriseError::Grpc(format!("compress ledger segment: {err}")))?;

    let msg = SyncClientMessage {
        payload: Some(ClientSyncPayload::UploadLedgerSegment(
            UploadLedgerSegmentMsg {
                first_seq_no,
                last_seq_no,
                zstd_payload,
            },
        )),
    };
    let frame = encode_client_msg(&msg, cnsa_codec, outbound_seq)?;
    out_tx
        .send(frame)
        .await
        .map_err(|_| EdgeEnterpriseError::Grpc("outbound channel closed".to_owned()))?;
    Ok(())
}

fn ledger_entry_to_dto(entry: LedgerEntry) -> EdgeLedgerEntryDto {
    let seal = entry.seal.map(|s| EdgeLedgerSealDto {
        suite_id: s.suite_id.as_byte(),
        signature_hex: encode_hex(&s.signature.to_bytes()),
        verifying_key_hex: encode_hex(&s.verifying_key.to_bytes()),
    });
    EdgeLedgerEntryDto {
        seq_no: entry.seq_no,
        event_id: entry.event_id,
        event_type: entry.event_type,
        occurred_at: entry.occurred_at,
        job_id: entry.job_id,
        actor_id: entry.actor_id,
        payload_cbor_b64: BASE64_STANDARD.encode(&entry.payload_cbor),
        prev_entry_hash_hex: encode_hex(entry.prev_entry_hash.as_bytes()),
        entry_hash_hex: encode_hex(entry.entry_hash.as_bytes()),
        seal,
    }
}

fn apply_template_bundle(
    config: &HubSyncConfig,
    install_port: &dyn SyncInstallPort,
    bundle: &PushTemplateBundleMsg,
) -> Result<(), EdgeEnterpriseError> {
    // 1. Verify template commit SHA-512 content hash.
    let computed = compute_content_hash(&bundle.ir_payload);
    if computed.as_bytes().as_slice() != bundle.content_hash.as_slice() {
        return Err(EdgeEnterpriseError::Crypto(format!(
            "template commit `{}` SHA-512 content_hash mismatch",
            bundle.commit_id
        )));
    }

    // 2. Verify the template ApprovalManifest and every transitive fragment (content hash and
    //    ApprovalManifest) offline before anything is installed, so a rejection activates nothing.
    verify_approval_manifest(
        config,
        &ApprovalEvidence {
            target_kind: ApprovalTargetKind::TemplateCommit,
            commit_id: &bundle.commit_id,
            content_hash: &bundle.content_hash,
            manifest: &bundle.approval_manifest,
            signature: &bundle.approval_signature,
            verifying_key: &bundle.approval_verifying_key,
        },
    )?;
    for frag in &bundle.fragments {
        let frag_hash = compute_content_hash(&frag.ir_payload);
        if frag_hash.as_bytes().as_slice() != frag.content_hash.as_slice() {
            return Err(EdgeEnterpriseError::Crypto(format!(
                "fragment commit `{}` SHA-512 content_hash mismatch",
                frag.commit_id
            )));
        }
        verify_approval_manifest(
            config,
            &ApprovalEvidence {
                target_kind: ApprovalTargetKind::FragmentCommit,
                commit_id: &frag.commit_id,
                content_hash: &frag.content_hash,
                manifest: &frag.approval_manifest,
                signature: &frag.approval_signature,
                verifying_key: &frag.approval_verifying_key,
            },
        )?;
    }

    // 3. Install all transitive fragment dependencies first (topological child-before-parent order).
    for frag in &bundle.fragments {
        install_port.install_synced_fragment(SyncedFragmentInstall {
            fragment_id: frag.fragment_id.clone(),
            tenant_id: frag.tenant_id.clone(),
            slug: frag.slug.clone(),
            name: frag.name.clone(),
            lifecycle_state: parse_lifecycle_state(&frag.lifecycle_state),
            commit_id: frag.commit_id.clone(),
            parent_commit_id: (!frag.parent_commit_id.is_empty())
                .then(|| frag.parent_commit_id.clone()),
            content_hash: frag.content_hash.clone(),
            ir_payload: frag.ir_payload.clone(),
            author_id: frag.author_id.clone(),
            commit_message: frag.commit_message.clone(),
            activate: true,
        })?;
    }

    // 4. Install and activate the APPROVED_PROD template commit.
    install_port.install_synced_template(SyncedTemplateInstall {
        template_id: bundle.template_id.clone(),
        tenant_id: bundle.tenant_id.clone(),
        slug: bundle.slug.clone(),
        name: bundle.name.clone(),
        description: bundle.description.clone(),
        lifecycle_state: parse_lifecycle_state(&bundle.lifecycle_state),
        commit_id: bundle.commit_id.clone(),
        parent_commit_id: (!bundle.parent_commit_id.is_empty())
            .then(|| bundle.parent_commit_id.clone()),
        content_hash: bundle.content_hash.clone(),
        ir_payload: bundle.ir_payload.clone(),
        author_id: bundle.author_id.clone(),
        commit_message: bundle.commit_message.clone(),
        activate: true,
    })?;
    Ok(())
}

/// Signed approval evidence streamed with one template or fragment commit.
struct ApprovalEvidence<'a> {
    target_kind: ApprovalTargetKind,
    commit_id: &'a str,
    content_hash: &'a [u8],
    manifest: &'a [u8],
    signature: &'a [u8],
    verifying_key: &'a [u8],
}

/// Verifies a signed `ApprovalManifest` offline against the pinned Hub trust anchor.
///
/// Unsigned commits pass only when `require_approval_signature` is off. When evidence is
/// present it must be complete, signed by the pinned key, `APPROVED`, and bound to the commit.
fn verify_approval_manifest(
    config: &HubSyncConfig,
    evidence: &ApprovalEvidence<'_>,
) -> Result<(), EdgeEnterpriseError> {
    let target = match evidence.target_kind {
        ApprovalTargetKind::TemplateCommit => "template commit",
        ApprovalTargetKind::FragmentCommit => "fragment commit",
    };
    let commit_id = evidence.commit_id;
    let reject = |what: String| {
        EdgeEnterpriseError::Crypto(format!("{target} `{commit_id}` rejected: {what}"))
    };

    if evidence.manifest.is_empty()
        && evidence.signature.is_empty()
        && evidence.verifying_key.is_empty()
    {
        if config.require_approval_signature {
            return Err(reject(
                "missing required signed ApprovalManifest".to_owned(),
            ));
        }
        return Ok(());
    }
    if evidence.manifest.is_empty()
        || evidence.signature.is_empty()
        || evidence.verifying_key.is_empty()
    {
        return Err(reject(
            "missing ApprovalManifest, signature, or verifying key".to_owned(),
        ));
    }
    match config.expected_approval_verifying_key.as_deref() {
        Some(pinned) if evidence.verifying_key != pinned => {
            return Err(reject(
                "approval verifying key does not match the pinned Hub trust anchor".to_owned(),
            ));
        }
        Some(_) => {}
        // The bundle carries its own key, so a valid signature proves integrity only, not
        // that the Hub's Compliance PQC Authority Key approved the commit.
        None => tracing::warn!(
            target_kind = target,
            commit_id,
            "verifying ApprovalManifest against the bundle's own key: no Hub trust anchor is \
             pinned (set expected_approval_verifying_key)"
        ),
    }

    let vk = CompositeVerifyingKey::from_bytes(evidence.verifying_key)
        .map_err(|err| reject(format!("malformed approval verifying key: {err}")))?;
    let signature = CompositeSignature::from_bytes(evidence.signature)
        .map_err(|err| reject(format!("malformed ApprovalManifest signature: {err}")))?;
    let manifest = SignedApprovalManifest::from_parts(evidence.manifest.to_vec(), signature)
        .verify(&vk)
        .map_err(|err| {
            reject(format!(
                "ApprovalManifest signature verification failed: {err}"
            ))
        })?;

    if manifest.decision != ApprovalDecision::Approved {
        return Err(reject(format!(
            "ApprovalManifest decision {} is not APPROVED",
            manifest.decision.as_str()
        )));
    }
    if manifest.target_kind != evidence.target_kind {
        return Err(reject(format!(
            "ApprovalManifest target_kind {} does not match",
            manifest.target_kind.as_str()
        )));
    }
    if manifest.commit_id != commit_id {
        return Err(reject(format!(
            "ApprovalManifest commit_id `{}` does not match",
            manifest.commit_id
        )));
    }
    if manifest.content_hash.as_bytes().as_slice() != evidence.content_hash {
        return Err(reject(
            "ApprovalManifest content_hash does not match the pushed commit".to_owned(),
        ));
    }
    Ok(())
}

fn apply_range_lease(
    install_port: &dyn SyncInstallPort,
    pool_policy: &EnterpriseSerialPoolPolicy,
    mutation_hook: &EnterpriseMutationHook,
    lease: &PushRangeLeaseMsg,
) -> Result<(), EdgeEnterpriseError> {
    pool_policy.mark_hub_managed(lease.pool_id.clone());
    let pct = u8::try_from(lease.watermark_pct).unwrap_or(70);
    mutation_hook.register_lease(
        &lease.pool_id,
        &lease.lease_id,
        lease.range_start,
        lease.range_end,
        pct,
    );
    install_port.install_synced_range_lease(SyncedRangeLeaseInstall {
        lease_id: lease.lease_id.clone(),
        pool_id: lease.pool_id.clone(),
        tenant_id: lease.tenant_id.clone(),
        pool_name: lease.pool_name.clone(),
        scheme: lease.scheme.clone(),
        prefix: lease.prefix.clone(),
        max_value: lease.max_value,
        edge_node_id: lease.edge_node_id.clone(),
        range_start: lease.range_start,
        range_end: lease.range_end,
        expires_at: lease.expires_at.clone(),
    })?;
    Ok(())
}

fn parse_lifecycle_state(s: &str) -> LifecycleState {
    match s {
        "DRAFT" => LifecycleState::Draft,
        "QA_REVIEW" => LifecycleState::QaReview,
        "RETIRED" => LifecycleState::Retired,
        _ => LifecycleState::ApprovedProd,
    }
}

fn encode_client_msg(
    msg: &SyncClientMessage,
    cnsa_codec: Option<&CnsaEnvelopeCodec>,
    outbound_seq: &mut u64,
) -> Result<WireFrame, EdgeEnterpriseError> {
    let mut raw = Vec::with_capacity(msg.encoded_len());
    msg.encode(&mut raw)
        .map_err(|err| EdgeEnterpriseError::Grpc(format!("encode client sync msg: {err}")))?;
    *outbound_seq = outbound_seq.saturating_add(1);
    let seq = *outbound_seq;

    if let Some(codec) = cnsa_codec {
        codec.seal_outbound(seq, &raw)
    } else {
        Ok(WireFrame {
            version: GRPC_SYNC_WIRE_VERSION,
            encrypted: false,
            seq_no: seq,
            payload: raw,
        })
    }
}

fn decode_server_frame(
    frame: &WireFrame,
    cnsa_codec: Option<&CnsaEnvelopeCodec>,
) -> Result<SyncServerMessage, EdgeEnterpriseError> {
    let raw = if let Some(codec) = cnsa_codec {
        codec.open_inbound(frame)?
    } else if frame.encrypted {
        return Err(EdgeEnterpriseError::Crypto(
            "received encrypted CNSA frame on non-CNSA session".to_owned(),
        ));
    } else {
        frame.payload.clone()
    };

    SyncServerMessage::decode(raw.as_slice())
        .map_err(|err| EdgeEnterpriseError::Grpc(format!("decode server sync msg: {err}")))
}

fn build_edge_mtls_client_config(
    creds: &EdgeCredentials,
) -> Result<Arc<ClientConfig>, EdgeEnterpriseError> {
    let mut ca_cursor = Cursor::new(creds.ca_cert_pem.as_bytes());
    let ca_cert = CertificateDer::from_pem_reader(&mut ca_cursor)
        .map_err(|err| EdgeEnterpriseError::Tls(format!("parse Hub CA PEM: {err}")))?;
    let mut roots = RootCertStore::empty();
    roots
        .add(ca_cert)
        .map_err(|err| EdgeEnterpriseError::Tls(format!("add Hub CA root: {err}")))?;

    let mut cert_cursor = Cursor::new(creds.client_cert_pem.as_bytes());
    let client_cert = CertificateDer::from_pem_reader(&mut cert_cursor)
        .map_err(|err| EdgeEnterpriseError::Tls(format!("parse client cert PEM: {err}")))?;

    let mut key_cursor = Cursor::new(creds.client_key_pem.as_bytes());
    let client_key = PrivateKeyDer::from_pem_reader(&mut key_cursor)
        .map_err(|err| EdgeEnterpriseError::Tls(format!("parse client key PEM: {err}")))?;

    let provider = Arc::new(rustls_pure::provider());
    let mut cfg = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|err| EdgeEnterpriseError::Tls(format!("configure TLS 1.3 client: {err}")))?
        .with_root_certificates(roots)
        .with_client_auth_cert(vec![client_cert], client_key)
        .map_err(|err| EdgeEnterpriseError::Tls(format!("configure client auth cert: {err}")))?;
    cfg.alpn_protocols = vec![b"h2".to_vec()];
    Ok(Arc::new(cfg))
}

fn format_named_group(group: NamedGroup) -> String {
    match group {
        NamedGroup::X25519MLKEM768 => "X25519MLKEM768".to_owned(),
        NamedGroup::X25519 => "X25519".to_owned(),
        NamedGroup::secp256r1 => "secp256r1".to_owned(),
        NamedGroup::secp384r1 => "secp384r1".to_owned(),
        other => format!("{other:?}"),
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(HEX[usize::from(b >> 4)]));
        out.push(char::from(HEX[usize::from(b & 0x0F)]));
    }
    out
}

fn current_unix_secs(config: &HubSyncConfig) -> i64 {
    if let Some(override_clock) = &config.clock_override_unix_secs
        && let Ok(guard) = override_clock.read()
        && let Some(ts) = *guard
    {
        return ts;
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_u64, |d| d.as_secs());
    i64::try_from(secs).unwrap_or(i64::MAX)
}

fn update_status(
    tx: &watch::Sender<SyncStatusSnapshot>,
    state: SyncSessionState,
    negotiated_kx_group: Option<String>,
    cnsa_mode: bool,
    cursor_state: &SyncCursorState,
    active_cert_not_after: &str,
    renewals_completed: u64,
) {
    let _ = tx.send(SyncStatusSnapshot {
        state,
        negotiated_kx_group,
        cnsa_mode,
        template_cursor: cursor_state.template_cursor,
        lease_cursor: cursor_state.lease_cursor,
        ledger_acked_seq_no: cursor_state.ledger_acked_seq_no,
        active_cert_not_after: active_cert_not_after.to_owned(),
        renewals_completed,
    });
}
