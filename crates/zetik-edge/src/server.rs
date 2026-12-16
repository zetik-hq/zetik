//! Axum HTTP/SSE daemon wiring `EdgeStore` persistence and `zetik-spool` pools.

// Rust guideline compliant 2026-12-13

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Query, Request, State};
use axum::http::header::{
    ACCESS_CONTROL_ALLOW_HEADERS, ACCESS_CONTROL_ALLOW_METHODS, ACCESS_CONTROL_ALLOW_ORIGIN,
    ACCESS_CONTROL_MAX_AGE, AUTHORIZATION, COOKIE, HOST, ORIGIN, SET_COOKIE, VARY,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, RwLock, broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::BroadcastStream;
use tracing::{Level, event};
use zetik_assist::{AssistLevel, TerminationReason, ZdiagRecipient};
use zetik_backends::PrintJobConfig;
use zetik_crypto::{CompositeVerifyingKey, compute_content_hash};
use zetik_http_guard::{
    RateLimitConfig, RateLimitLayerState, RouteRateLimitMatch, SecurityHeadersConfig, ZetikEnv,
    rate_limit_middleware, security_headers_middleware, validate_listener_exposure,
};
use zetik_spool::{
    DEFAULT_TCP_TIMEOUT, FailoverRecord, LabelUnit, PayloadFormat, PoolRole, PrinterConfig,
    PrinterHealth, PrinterPoolSpooler, PrinterSnapshot, SpoolEvent, SpoolerConfig, WearAlert,
    WearThresholds,
};

use crate::assist::{
    ActiveAssistSession, AssistExtendRequest, AssistExtendResponse, AssistKillRequest,
    AssistKillResponse, AssistStartRequest, AssistStartResponse, AssistStatusResponse,
    EdgeAssistRuntimeConfig, extend_session, finish_and_audit_session, start_session,
};
use crate::auth::{
    ApiKeyCache, ApiKeyScope, AuthPrincipal, DEFAULT_ADMIN_SESSION_TTL_MS, encode_hex,
    extract_session_cookie, extract_station_session_cookie, format_session_clear_cookie,
    format_session_set_cookie, generate_id, hash_api_key, hash_domain_32,
};
use crate::auto_print::{AutoPrintConfig, AutoPrintCoordinatorHandle};
use crate::cbor::{CborValue, decode_deterministic_cbor, encode_deterministic_cbor};
use crate::clock::{Clock, format_unix_ms_rfc3339};
use crate::cloud_tunnel::{
    CloudTunnelConfig, CloudTunnelHandle, CloudTunnelStatus, spawn_cloud_tunnel,
};
use crate::entitlement::{CommunityEntitlementProvider, EdgeCapability, EntitlementProvider};
use crate::erp::{DisabledErpBridgePort, ErpBridgePort};
use crate::erp_routes::with_erp_routes;
use crate::error::EdgeError;
use crate::events::{EdgeEvent, OdometerEvent, PoolStateEvent};
use crate::ledger::{
    LABEL_REPRINTED_EVENT_TYPE, LedgerEventInput, PRINT_PAUSED_EVENT_TYPE,
    PRINT_RESUMED_EVENT_TYPE, SealReason,
};
use crate::license::{LicensePort, NoopCommunityLicensePort};
use crate::license_routes::with_license_routes;
use crate::migrate_routes::with_migrate_routes;
use crate::models::{
    AdminUserRecord, ApiKeyRecord, CreatePrinterEndpointInput, CreatePrinterPoolInput,
    CreateTemplateCommitInput, CreateTemplateInput, CreateWatchedFolderRuleInput,
    FieldMappingConfig, FragmentRecord, IdempotencyReservation, IssuedApiKey, MqttConfigRecord,
    PrintJobRecord, PrinterEndpointRecord, PrinterPoolRecord, PrinterRfidCalibration,
    PrinterVoidLogEntry, ReservePrintJobInput, SerialLeaseRecord, TemplateCommitRecord,
    TemplateRecord, UpdateWatchedFolderRuleInput, UpsertMqttConfigInput, WatchedFileFormat,
    WatchedFolderRuleRecord, is_zero_u32,
};
use crate::mqtt::{MqttBridgeConfig, MqttBridgeHandle};
use crate::ot::{DisabledOtBridgePort, OtBridgePort, is_coder_protocol};
use crate::ot_routes::with_ot_routes;
use crate::pairing::{
    DEFAULT_PAIRING_KEY_TTL_MS, IssuedPairingKey, PairExchangeResponse, decode_pairing_key,
};
use crate::ports::{
    LeadershipGate, LeadershipState, ReplicatedWritePort, StandaloneLeadershipGate,
    SyncedFragmentInstall, SyncedRangeLeaseInstall, SyncedTemplateInstall,
};
use crate::render_pipeline::{
    PreviewResponse, TemplateSchemaResponse, compile_label_stream, decode_label_document,
    extract_template_schema, render_preview,
};
use crate::rfid::{JobLabels, RfidPlanRequest, RfidPrintJob, RfidTagRecord};
use crate::rfid_dispatch::{
    PersistedReprintMetadata, PersistedScaleMetadata, RfidContinuationState, RfidDispatchContext,
    RfidDispatchOutcome, RfidJobMetadata, append_decided_row, dispatch_resumed_rfid_job,
    dispatch_rfid_job, prepare_resumed_rfid_plan, record_operator_void_without_continuation,
    resume_detached_rfid_decision,
};
use crate::rfid_lock::RfidLockSecret;
use crate::rfid_reconcile::{
    DetachedPendingDecision, ResolveClaim, RfidDecision, RfidOperatorDecision, RfidReconciler,
};
use crate::scale::manager::ScaleManager;
use crate::scale::{
    CreateScaleInput, EdgeScaleRecord, ScaleCommand, ScaleHealthDiagnostic, ScaleWeightSnapshot,
    ScaleWithHealth, UpdateScaleInput, VirtualScaleReading, read_virtual_scale_weight,
    validate_scale_id,
};
use crate::shadow::{
    DEFAULT_SHADOW_MAINTENANCE_INTERVAL, DEFAULT_SHADOW_PURGE_DELAY,
    DEFAULT_SHADOW_SINK_IDLE_TIMEOUT, DEFAULT_SHADOW_SINK_MAX_SESSIONS,
};
use crate::shadow_campaign::{SeenFiles, ShadowMaintenanceHandle};
use crate::shadow_routes::with_shadow_routes;
use crate::shadow_sink::ShadowSinkManager;
use crate::sscc::{SsccAllocateRequest, SsccAllocateResponse};
use crate::station::{StationSessionManager, StationStateSnapshot};
use crate::station_routes::with_station_routes;
use crate::store::EdgeStore;
use crate::system_routes::with_system_routes;
use crate::ui_assets::serve_spa_fallback;
use crate::watched_folder::{
    SamplePreviewRequest, SamplePreviewResult, WatchedFolderConfig, WatchedFolderHandle,
    preview_sample_file, spawn_watched_folder_engine,
};
use crate::webhook::{
    DEFAULT_WEBHOOK_MAX_ATTEMPTS, DEFAULT_WEBHOOK_RETRY_BACKOFF, DEFAULT_WEBHOOK_TIMEOUT,
    OdooWebhookConfigResponse, UpsertOdooWebhookRequest, WebhookDeliveryConfig,
    WebhookDispatcherHandle, spawn_webhook_dispatcher,
};
use crate::zdiag_routes::with_zdiag_routes;
use crate::zfix_routes::{ZfixTokens, with_zfix_routes};

/// Broadcast channel capacity for live SSE events.
const SSE_CHANNEL_CAPACITY: usize = 512;

/// Default label height in micrometers (100 mm).
const DEFAULT_LABEL_HEIGHT_UM: i64 = 100_000;

/// Default inter-label gap in micrometers (3 mm).
const DEFAULT_LABEL_GAP_UM: i64 = 3_000;

/// Configuration for the `zetik-edge` Axum HTTP/SSE daemon.
#[derive(Debug, Clone)]
pub struct EdgeServerConfig {
    /// Local administrator session lifetime in milliseconds.
    pub session_ttl_ms: i64,
    /// TCP connect/write timeout passed to `zetik-spool`.
    pub spool_tcp_timeout: Duration,
    /// Synchronous `~HS` status probe timeout passed to `zetik-spool`.
    pub spool_probe_timeout: Duration,
    /// Optional outbound `zetik-assist` tele-maintenance configuration (inert when `None`).
    pub assist: Option<EdgeAssistRuntimeConfig>,
    /// Transactional Watched Folder scan interval and stability window configuration.
    pub watched_folder: WatchedFolderConfig,
    /// Optional explicit edge node identifier embedded in issued pairing keys.
    pub node_id: Option<String>,
    /// Optional advertised LAN base URL embedded in issued pairing keys.
    pub public_edge_url: Option<String>,
    /// Optional outbound cloud relay URL embedded in issued pairing keys.
    pub relay_url: Option<String>,
    /// Optional deterministic weight overrides keyed by `scale_id` for virtual scales.
    pub virtual_scales: BTreeMap<String, VirtualScaleReading>,
    /// Per-attempt HTTP timeout for outbound signed Odoo webhook deliveries.
    pub webhook_timeout: Duration,
    /// Maximum delivery attempts per Odoo webhook event.
    pub webhook_max_attempts: u32,
    /// Base backoff duration between failed Odoo webhook delivery attempts.
    pub webhook_retry_backoff: Duration,
    /// Optional DER-encoded root CA certificates trusted for outbound HTTPS webhooks.
    pub webhook_tls_root_certs_der: Vec<Vec<u8>>,
    /// Optional persistent outbound Cloud tunnel configuration for Odoo.sh / Cloud mode.
    pub cloud_tunnel: Option<CloudTunnelConfig>,
    /// Edge-local secret that derives per-tag RFID access passwords.
    ///
    /// Templates with `rfid.lock_epc` are refused while this is `None`.
    /// Its `Debug` output is redacted.
    pub rfid_lock_secret: Option<RfidLockSecret>,
    /// License policy deciding which capabilities this edge serves.
    pub entitlement: Arc<dyn EntitlementProvider>,
    /// License runtime serving status and the `.zlic` administration routes.
    ///
    /// Enterprise builds pass the same object as [`Self::entitlement`], so a license
    /// installed over HTTP gates capabilities at once.
    pub license: Arc<dyn LicensePort>,
    /// Neutral leadership gate rejecting mutating requests on passive followers.
    pub leadership_gate: Arc<dyn LeadershipGate>,
    /// Optional consensus replication port for shop-floor write mutations (`None` in standalone).
    pub replicated_write_port: Option<Arc<dyn ReplicatedWritePort>>,
    /// Local address shadow sinks listen on; all IPv4 interfaces by default.
    pub shadow_sink_bind_ip: IpAddr,
    /// Delay between the closing of a shadow campaign and the purge of its raw streams.
    pub shadow_purge_delay: Duration,
    /// Interval between two shadow watched folder scans and purge checks.
    pub shadow_maintenance_interval: Duration,
    /// Most inbound sessions one shadow sink serves at once; further ones are closed.
    pub shadow_sink_max_sessions: usize,
    /// Longest silence of a shadow sink session before the sink ends it.
    pub shadow_sink_idle_timeout: Duration,
    /// Only directory shadow watched folders may sit under.
    ///
    /// Files dropped in a watched folder are read, then deleted. While this is
    /// `None`, no watched folder can be set and none is scanned.
    pub shadow_drop_root: Option<PathBuf>,
    /// Key `.zdiag` exports are sealed to by default: Zetik Support's pinned key.
    pub zdiag_support_recipient: ZdiagRecipient,
    /// Optional customer or integrator key an export may be sealed to instead.
    pub zdiag_operator_recipient: Option<ZdiagRecipient>,
    /// Pinned Zetik Cold Root key that `.zfix` configuration patches must be signed with.
    ///
    /// While this is `None`, every `.zfix` preview and apply is refused.
    pub zfix_cold_root: Option<CompositeVerifyingKey>,
    /// OT Bridge runtime serving `GET /api/v1/ot/status`.
    ///
    /// Enterprise builds compose the `zetik-ot` runtime here; Community keeps
    /// [`DisabledOtBridgePort`].
    pub ot_bridge: Arc<dyn OtBridgePort>,
    /// ERP Bridge runtime composed into Enterprise builds.
    ///
    /// Enterprise builds compose the `zetik-erp` runtime here; Community keeps
    /// [`DisabledErpBridgePort`].
    pub erp_bridge: Arc<dyn ErpBridgePort>,
    /// Runtime environment mode (`ZETIK_ENV`, defaults to development).
    pub env: ZetikEnv,
    /// Whether admin and station session cookies include the `Secure` attribute.
    pub cookie_secure: bool,
    /// Whether an explicit TLS-terminating reverse proxy is trusted (`ZETIK_TRUSTED_PROXY`).
    pub trusted_proxy: bool,
    /// Whether the HTTP listener terminates native TLS directly.
    pub native_tls: bool,
    /// Bounded in-process HTTP rate-limiting policy.
    pub rate_limit: RateLimitConfig,
}

impl EdgeServerConfig {
    /// Enforces fail-closed startup invariants when running under `ZETIK_ENV=production`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if any insecure setting is active in production.
    pub fn validate_production(&self, bind_addr: SocketAddr) -> Result<(), EdgeError> {
        if !self.env.is_production() {
            return Ok(());
        }
        if !self.cookie_secure {
            return Err(EdgeError::BadRequest(
                "ZETIK_ENV=production forbids non-Secure session cookies (set ZETIK_EDGE_COOKIE_SECURE=true)"
                    .to_owned(),
            ));
        }
        validate_listener_exposure(
            self.env,
            bind_addr,
            self.native_tls,
            self.trusted_proxy,
            "zetik-edge HTTP listener",
        )
        .map_err(|err| EdgeError::BadRequest(err.to_string()))?;
        Ok(())
    }
}

fn classify_edge_route(
    method: &Method,
    path: &str,
    cfg: &RateLimitConfig,
) -> Option<RouteRateLimitMatch> {
    if *method != Method::POST {
        return None;
    }
    if matches!(
        path,
        "/api/v1/auth/bootstrap" | "/api/v1/auth/login" | "/api/v1/auth/pair"
    ) {
        return Some(RouteRateLimitMatch {
            route_group: format!("{method} {path}"),
            actor_hint: None,
            rule: cfg.auth_rule,
        });
    }
    if let Some(rest) = path.strip_prefix("/api/v1/stations/")
        && let Some(station_id) = rest.strip_suffix("/auth/login")
        && !station_id.is_empty()
        && !station_id.contains('/')
    {
        return Some(RouteRateLimitMatch {
            route_group: "POST /api/v1/stations/{station_id}/auth/login".to_owned(),
            actor_hint: Some(station_id.to_owned()),
            rule: cfg.auth_rule,
        });
    }
    None
}

impl Default for EdgeServerConfig {
    fn default() -> Self {
        Self {
            session_ttl_ms: DEFAULT_ADMIN_SESSION_TTL_MS,
            spool_tcp_timeout: DEFAULT_TCP_TIMEOUT,
            spool_probe_timeout: DEFAULT_TCP_TIMEOUT,
            assist: None,
            watched_folder: WatchedFolderConfig::default(),
            node_id: None,
            public_edge_url: None,
            relay_url: None,
            virtual_scales: BTreeMap::new(),
            webhook_timeout: DEFAULT_WEBHOOK_TIMEOUT,
            webhook_max_attempts: DEFAULT_WEBHOOK_MAX_ATTEMPTS,
            webhook_retry_backoff: DEFAULT_WEBHOOK_RETRY_BACKOFF,
            webhook_tls_root_certs_der: Vec::new(),
            cloud_tunnel: None,
            rfid_lock_secret: None,
            entitlement: Arc::new(CommunityEntitlementProvider),
            license: Arc::new(NoopCommunityLicensePort),
            leadership_gate: Arc::new(StandaloneLeadershipGate),
            replicated_write_port: None,
            shadow_sink_bind_ip: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            shadow_purge_delay: DEFAULT_SHADOW_PURGE_DELAY,
            shadow_maintenance_interval: DEFAULT_SHADOW_MAINTENANCE_INTERVAL,
            shadow_sink_max_sessions: DEFAULT_SHADOW_SINK_MAX_SESSIONS,
            shadow_sink_idle_timeout: DEFAULT_SHADOW_SINK_IDLE_TIMEOUT,
            shadow_drop_root: None,
            zdiag_support_recipient: ZdiagRecipient::zetik_support(),
            zdiag_operator_recipient: None,
            zfix_cold_root: None,
            ot_bridge: Arc::new(DisabledOtBridgePort),
            erp_bridge: Arc::new(DisabledErpBridgePort),
            env: ZetikEnv::Development,
            cookie_secure: false,
            trusted_proxy: false,
            native_tls: false,
            rate_limit: RateLimitConfig::default(),
        }
    }
}

/// Origin of a pool failover, recorded in the `FAILOVER_TRIGGERED` audit entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailoverTrigger {
    /// An operator asked for the failover through the REST API.
    Manual,
    /// The edge decided on its own, for example after vision escalation.
    Automatic,
}

/// Subscription receive error returned by [`EdgeEventSubscription::recv`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeSubscriptionError {
    /// Event stream closed because the edge server dropped.
    Closed,
    /// Subscriber lagged behind the broadcast buffer and missed events.
    Lagged {
        /// Number of missed events.
        skipped: u64,
    },
}

/// Owned subscription handle for live [`EdgeEvent`] notifications.
#[derive(Debug)]
pub struct EdgeEventSubscription {
    rx: broadcast::Receiver<EdgeEvent>,
}

impl EdgeEventSubscription {
    /// Awaits the next [`EdgeEvent`] emitted by the edge server.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeSubscriptionError::Lagged`] if buffered events were overwritten or
    /// [`EdgeSubscriptionError::Closed`] when the server shuts down.
    pub async fn recv(&mut self) -> Result<EdgeEvent, EdgeSubscriptionError> {
        self.rx.recv().await.map_err(|err| match err {
            broadcast::error::RecvError::Closed => EdgeSubscriptionError::Closed,
            broadcast::error::RecvError::Lagged(skipped) => {
                EdgeSubscriptionError::Lagged { skipped }
            }
        })
    }

    /// Attempts to receive a buffered [`EdgeEvent`] without awaiting.
    #[must_use]
    pub fn try_recv(&mut self) -> Option<EdgeEvent> {
        self.rx.try_recv().ok()
    }
}

/// Shared runtime state backing the `zetik-edge` Axum router.
#[derive(Clone)]
pub struct EdgeServer {
    inner: Arc<EdgeServerInner>,
}

struct EdgeServerInner {
    store: EdgeStore,
    clock: Arc<dyn Clock>,
    config: EdgeServerConfig,
    api_key_cache: ApiKeyCache,
    spoolers: Arc<RwLock<BTreeMap<String, PrinterPoolSpooler>>>,
    events_tx: broadcast::Sender<EdgeEvent>,
    active_assist: Mutex<Option<ActiveAssistSession>>,
    watched_folder_reload: RwLock<Option<mpsc::Sender<()>>>,
    mqtt_bridges: Mutex<BTreeMap<String, MqttBridgeHandle>>,
    scale_manager: ScaleManager,
    allowed_origins: RwLock<BTreeSet<String>>,
    cloud_tunnel_status: Arc<std::sync::Mutex<CloudTunnelStatus>>,
    station_manager: StationSessionManager,
    rfid_reconciler: RfidReconciler,
    shadow_sinks: ShadowSinkManager,
    shadow_seen_files: std::sync::Mutex<SeenFiles>,
    zfix_tokens: ZfixTokens,
    rate_limit_state: RateLimitLayerState,
}

impl std::fmt::Debug for EdgeServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EdgeServer")
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

/// Handle to a running loopback or network `zetik-edge` HTTP/SSE daemon.
#[derive(Debug)]
pub struct EdgeServerHandle {
    local_addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join_handle: JoinHandle<()>,
    watched_folder_handle: Option<WatchedFolderHandle>,
    webhook_handle: Option<WebhookDispatcherHandle>,
    cloud_tunnel_handle: Option<CloudTunnelHandle>,
    auto_print_handle: Option<AutoPrintCoordinatorHandle>,
    shadow_maintenance_handle: Option<ShadowMaintenanceHandle>,
    server: EdgeServer,
}

impl EdgeServerHandle {
    /// Returns the bound local socket address of the HTTP/SSE server.
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Gracefully stops the HTTP/SSE server, cloud tunnel, bridges, and watched folder engine.
    pub async fn shutdown(mut self) {
        if let Some(tunnel) = self.cloud_tunnel_handle.take() {
            tunnel.shutdown().await;
        }
        if let Some(ap) = self.auto_print_handle.take() {
            ap.shutdown().await;
        }
        if let Some(maintenance) = self.shadow_maintenance_handle.take() {
            maintenance.shutdown().await;
        }
        self.server.shutdown_shadow_sinks().await;
        self.server.shutdown_scales().await;
        self.server.shutdown_mqtt_bridges().await;
        if let Some(wh) = self.webhook_handle.take() {
            wh.shutdown().await;
        }
        if let Some(wf) = self.watched_folder_handle.take() {
            wf.shutdown().await;
        }
        self.server.rfid_reconciler().detach_live_waiters();
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join_handle.await;
    }
}

impl EdgeServer {
    /// Creates a new `zetik-edge` server instance wired to `store` and `clock`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] if loading persisted printer pools from SQLite fails.
    pub fn new(
        store: EdgeStore,
        clock: Arc<dyn Clock>,
        config: EdgeServerConfig,
    ) -> Result<Self, EdgeError> {
        let (events_tx, _) = broadcast::channel(SSE_CHANNEL_CAPACITY);
        let scale_manager = ScaleManager::new(
            Arc::clone(&clock),
            events_tx.clone(),
            config.virtual_scales.clone(),
        );
        let initial_origins = store.list_allowed_odoo_origins()?;
        let rfid_reconciler = RfidReconciler::hydrate(store.clone())?;
        let mut rl_cfg = config.rate_limit.clone();
        rl_cfg.trusted_proxy = config.trusted_proxy || rl_cfg.trusted_proxy;
        let rate_limit_state = RateLimitLayerState::new(rl_cfg, Arc::new(classify_edge_route));
        let server = Self {
            inner: Arc::new(EdgeServerInner {
                store,
                clock,
                config,
                api_key_cache: ApiKeyCache::new(),
                spoolers: Arc::new(RwLock::new(BTreeMap::new())),
                events_tx,
                active_assist: Mutex::new(None),
                watched_folder_reload: RwLock::new(None),
                mqtt_bridges: Mutex::new(BTreeMap::new()),
                scale_manager,
                allowed_origins: RwLock::new(initial_origins),
                cloud_tunnel_status: Arc::new(std::sync::Mutex::new(CloudTunnelStatus::default())),
                station_manager: StationSessionManager::new(),
                rfid_reconciler,
                shadow_sinks: ShadowSinkManager::default(),
                shadow_seen_files: std::sync::Mutex::new(SeenFiles::new()),
                zfix_tokens: ZfixTokens::default(),
                rate_limit_state,
            }),
        };
        server.hydrate_existing_pools_sync()?;
        Ok(server)
    }

    /// Broadcasts an operational [`EdgeEvent`] to SSE subscribers and outbound webhooks.
    pub fn publish_event(&self, event: EdgeEvent) {
        let _ = self.inner.events_tx.send(event);
    }

    pub(crate) fn station_manager(&self) -> &StationSessionManager {
        &self.inner.station_manager
    }

    pub(crate) fn rfid_reconciler(&self) -> &RfidReconciler {
        &self.inner.rfid_reconciler
    }

    /// Resolves a pending RFID reconciliation decision, either through a live
    /// in-process waiter or via decoupled post-restart continuation.
    pub(crate) async fn resolve_rfid_decision(
        &self,
        decision_id: &str,
        operator_decision: RfidOperatorDecision,
    ) -> Result<(), EdgeError> {
        match self
            .inner
            .rfid_reconciler
            .claim_resolve(decision_id, &operator_decision)?
        {
            ResolveClaim::LiveDelivered => Ok(()),
            ResolveClaim::Detached(detached) => {
                complete_detached_rfid_decision(self, *detached, operator_decision).await
            }
        }
    }

    pub(crate) fn shadow_sinks(&self) -> &ShadowSinkManager {
        &self.inner.shadow_sinks
    }

    pub(crate) fn shadow_sink_bind_ip(&self) -> IpAddr {
        self.inner.config.shadow_sink_bind_ip
    }

    pub(crate) fn shadow_purge_delay(&self) -> Duration {
        self.inner.config.shadow_purge_delay
    }

    pub(crate) fn shadow_sink_max_sessions(&self) -> usize {
        self.inner.config.shadow_sink_max_sessions
    }

    pub(crate) fn shadow_sink_idle_timeout(&self) -> Duration {
        self.inner.config.shadow_sink_idle_timeout
    }

    pub(crate) fn shadow_drop_root(&self) -> Option<&std::path::Path> {
        self.inner.config.shadow_drop_root.as_deref()
    }

    pub(crate) fn shadow_seen_files(&self) -> &std::sync::Mutex<SeenFiles> {
        &self.inner.shadow_seen_files
    }

    pub(crate) fn zdiag_support_recipient(&self) -> &ZdiagRecipient {
        &self.inner.config.zdiag_support_recipient
    }

    pub(crate) fn zdiag_operator_recipient(&self) -> Option<&ZdiagRecipient> {
        self.inner.config.zdiag_operator_recipient.as_ref()
    }

    pub(crate) fn zfix_tokens(&self) -> &ZfixTokens {
        &self.inner.zfix_tokens
    }

    pub(crate) fn zfix_cold_root(&self) -> Option<&CompositeVerifyingKey> {
        self.inner.config.zfix_cold_root.as_ref()
    }

    pub(crate) fn license_port(&self) -> Arc<dyn LicensePort> {
        Arc::clone(&self.inner.config.license)
    }

    /// Returns the consensus replication port when running in HA cluster mode.
    #[must_use]
    pub fn replicated_write_port(&self) -> Option<Arc<dyn ReplicatedWritePort>> {
        self.inner.config.replicated_write_port.clone()
    }

    /// Appends one chained entry to `print_ledger`, routing through Raft in HA mode.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ServiceUnavailable`] on a non-leader HA node or
    /// [`EdgeError::Storage`] on SQLite/Raft failure.
    pub async fn append_ledger_event(
        &self,
        input: LedgerEventInput,
        job_idempotency_key: Option<String>,
    ) -> Result<(), EdgeError> {
        if let Some(port) = &self.inner.config.replicated_write_port {
            port.append_ledger_event(input, job_idempotency_key)
                .await
                .map(|_| ())
        } else {
            let store = self.store();
            tokio::task::spawn_blocking(move || store.append_ledger_event(input))
                .await
                .map_err(|err| EdgeError::Internal(format!("ledger task failed: {err}")))?
                .map(|_| ())
        }
    }

    /// Atomically persists per-line OT idempotency replay state, routing through Raft in HA mode.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid input,
    /// [`EdgeError::ServiceUnavailable`] on a non-leader HA node, or
    /// [`EdgeError::Storage`] on SQLite/Raft failure.
    pub async fn upsert_ot_idempotency_state(
        &self,
        input: crate::ot::UpsertOtIdempotencyStateInput,
    ) -> Result<crate::ot::OtIdempotencyStateRecord, EdgeError> {
        if let Some(port) = &self.inner.config.replicated_write_port {
            port.upsert_ot_idempotency_state(input).await
        } else {
            let store = self.store();
            tokio::task::spawn_blocking(move || store.upsert_ot_idempotency_state(input))
                .await
                .map_err(|err| {
                    EdgeError::Internal(format!("OT idempotency state task failed: {err}"))
                })?
        }
    }

    /// Returns the node identifier `.zfix` targets and pairing payloads name.
    pub(crate) fn node_id(&self) -> String {
        resolve_node_id(self)
    }

    /// Returns whether the active license policy enables `capability`.
    pub(crate) fn has_capability(&self, capability: EdgeCapability) -> bool {
        self.inner.config.entitlement.is_enabled(capability)
    }

    /// Refuses a request for `feature` unless the license policy enables `capability`.
    ///
    /// The refusal names the edition the caller needs.
    pub(crate) fn require_capability(
        &self,
        capability: EdgeCapability,
        feature: &str,
    ) -> Result<(), EdgeError> {
        crate::entitlement::require_capability(
            self.inner.config.entitlement.as_ref(),
            capability,
            feature,
        )
    }

    pub(crate) fn authenticate_request(
        &self,
        headers: &HeaderMap,
    ) -> Result<AuthPrincipal, EdgeError> {
        self.authenticate(headers)
    }

    pub(crate) fn build_station_state_snapshot(
        &self,
        station_id: &str,
    ) -> Result<StationStateSnapshot, EdgeError> {
        let Some(profile) = self.inner.store.get_station_profile(station_id)? else {
            return Err(EdgeError::NotFound(format!(
                "station `{station_id}` not found"
            )));
        };
        let runtime = self.inner.station_manager.get_runtime(station_id);
        let active_work_order = if let Some(ref wo_id) = runtime.active_work_order_id {
            self.inner.store.get_station_work_order(wo_id)?
        } else {
            None
        };
        let updated_at = if runtime.updated_at.is_empty() {
            profile.updated_at.clone()
        } else {
            runtime.updated_at
        };
        let mv_config =
            crate::match_verify::MatchVerifyConfig::from_profile_json(&profile.match_verify_config);
        let match_verify = crate::match_verify::MatchVerifyStatus {
            pre_print_enabled: mv_config.pre_print_enabled,
            post_print_enabled: mv_config.post_print_enabled,
            pre_print_verified: runtime.pre_print_verified,
            post_print_pending: runtime.post_print_pending,
            post_print_job_id: runtime
                .post_print_expected
                .as_ref()
                .map(|exp| exp.job_id.clone()),
            locked: runtime.match_verify_locked,
            lock_info: runtime.match_verify_lock_info,
        };
        let auto_print_cfg = AutoPrintConfig::from_json_value(&profile.auto_print_config);
        let auto_print_enabled = runtime.auto_print_enabled.unwrap_or(auto_print_cfg.enabled);
        Ok(StationStateSnapshot {
            station_id: profile.id,
            station_name: profile.name,
            template_id: profile.template_id,
            pool_id: profile.pool_id,
            scale_id: profile.scale_id,
            active_operator: runtime.active_operator,
            active_work_order,
            auto_print_enabled,
            allow_remote_tare_zero: profile.allow_remote_tare_zero,
            weighing_phase: runtime.weighing_phase,
            weighing_alert: runtime.weighing_alert,
            last_weight: runtime.last_weight,
            match_verify_locked: runtime.match_verify_locked,
            match_verify,
            last_job_id: runtime.last_job_id,
            visible_fields: profile.visible_fields,
            updated_at,
        })
    }

    /// Validates that Match & Verify gates allow printing on `station_id`.
    ///
    /// Shared by manual print and Auto-Print on Stable Weight so both paths enforce
    /// mismatch locks, Pre-Print verification, and pending Post-Print checks identically.
    pub(crate) fn check_match_verify_print_gate(&self, station_id: &str) -> Result<(), EdgeError> {
        let Some(profile) = self.inner.store.get_station_profile(station_id)? else {
            return Err(EdgeError::NotFound(format!(
                "station `{station_id}` not found"
            )));
        };
        let runtime = self.inner.station_manager.get_runtime(station_id);
        if runtime.match_verify_locked {
            return Err(EdgeError::Conflict(
                "station is locked by Match & Verify until supervisor unlock".to_owned(),
            ));
        }
        let mv_config =
            crate::match_verify::MatchVerifyConfig::from_profile_json(&profile.match_verify_config);
        if mv_config.pre_print_enabled && !runtime.pre_print_verified {
            return Err(EdgeError::Conflict(
                "Pre-Print Match & Verify scan required before printing".to_owned(),
            ));
        }
        if mv_config.post_print_enabled && runtime.post_print_pending {
            return Err(EdgeError::Conflict(
                "Post-Print Match & Verify scan required for previous job before printing"
                    .to_owned(),
            ));
        }
        Ok(())
    }

    /// Returns the latest live weight snapshot from a managed scale driver, if active.
    pub(crate) async fn latest_scale_snapshot(
        &self,
        scale_id: &str,
    ) -> Option<ScaleWeightSnapshot> {
        self.inner.scale_manager.latest_snapshot(scale_id).await
    }

    fn prepare_station_labels(
        &self,
        params: &StationDispatchParams,
        idempotency_extra: &str,
    ) -> Result<(String, [u8; 32], JobLabels), EdgeError> {
        let (vars_sha512_hex, payload_hash) = compute_idempotency_hashes(
            params.template_commit_id.as_deref(),
            &params.pool_id,
            &params.variables,
            idempotency_extra.as_bytes(),
        )?;
        let pool_render = resolve_pool_render(self, &params.pool_id);
        let compiled_doc = load_compiled_template_doc(self, params.template_commit_id.as_deref())?;
        let label_count = usize::try_from(params.quantity).unwrap_or(1);
        let rfid_job = RfidPrintJob::plan(RfidPlanRequest {
            doc: compiled_doc.as_ref(),
            has_raw_payload: false,
            format: PayloadFormat::Zpl2,
            dpi: pool_render.dpi,
            items: vec![params.variables.clone(); label_count],
            lock_secret: self.inner.config.rfid_lock_secret.as_ref(),
        })?;
        if let Some(job) = rfid_job {
            return Ok((
                vars_sha512_hex,
                payload_hash,
                JobLabels::Rfid(Box::new(job)),
            ));
        }
        let mut labels = Vec::with_capacity(label_count);
        for idx in 0..u64::from(params.quantity) {
            labels.push(build_label_unit(
                compiled_doc.as_ref(),
                params.template_commit_id.as_deref(),
                idx,
                &params.variables,
                None,
                PayloadFormat::Zpl2,
                &pool_render,
                DEFAULT_LABEL_HEIGHT_UM,
                DEFAULT_LABEL_GAP_UM,
            )?);
        }
        Ok((vars_sha512_hex, payload_hash, JobLabels::Ready(labels)))
    }

    pub(crate) async fn dispatch_station_print_with_scale(
        &self,
        actor_id: &str,
        params: StationDispatchParams,
        scale_meta: Option<ScaleLedgerMetadata>,
    ) -> Result<(StatusCode, PrintJobResponse), EdgeError> {
        let extra = format!(
            "station|{}|{DEFAULT_LABEL_HEIGHT_UM}|{DEFAULT_LABEL_GAP_UM}",
            params.quantity
        );
        let (vars_sha512_hex, payload_hash, labels) =
            self.prepare_station_labels(&params, &extra)?;
        dispatch_reserved_print_with_source(
            self,
            actor_id,
            "UI",
            params.idempotency_key,
            payload_hash,
            vars_sha512_hex,
            params.template_commit_id,
            params.pool_id,
            params.quantity,
            labels,
            ReprintMetadata {
                scale: scale_meta,
                ..ReprintMetadata::default()
            },
            &params.variables,
        )
        .await
    }

    pub(crate) async fn dispatch_station_reprint(
        &self,
        principal: &AuthPrincipal,
        params: StationDispatchParams,
        audit: StationReprintAudit,
    ) -> Result<(StatusCode, PrintJobResponse), EdgeError> {
        let extra = format!(
            "station-reprint|{}|{}|{}|{DEFAULT_LABEL_HEIGHT_UM}|{DEFAULT_LABEL_GAP_UM}",
            audit.station_id, audit.original_job_id, params.quantity
        );
        let (vars_sha512_hex, payload_hash, labels) =
            self.prepare_station_labels(&params, &extra)?;
        let reprint = ReprintMetadata {
            event_type: Some(LABEL_REPRINTED_EVENT_TYPE),
            station_id: Some(audit.station_id),
            original_job_id: Some(audit.original_job_id),
            reason: Some(audit.reprint_reason),
            note: audit.reprint_note,
            operator: Some(audit.reprint_operator),
            approver: audit.approver_operator,
            scale: None,
        };
        let (status, Json(resp)) = dispatch_reserved_print(
            self,
            principal,
            "UI",
            params.idempotency_key,
            payload_hash,
            vars_sha512_hex,
            params.template_commit_id,
            params.pool_id,
            params.quantity,
            labels,
            reprint,
            &params.variables,
        )
        .await
        .map_err(|api_err| api_err.0)?;
        Ok((status, resp))
    }

    /// Returns the current runtime snapshot of the persistent outbound Cloud tunnel.
    #[must_use]
    pub fn cloud_tunnel_status(&self) -> CloudTunnelStatus {
        self.inner
            .cloud_tunnel_status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Builds the Axum [`Router`] exposing all REST and SSE endpoints.
    #[expect(
        clippy::too_many_lines,
        reason = "top-level router composition registers all Edge REST/SSE routes and HTTP hardening layers"
    )]
    pub(crate) fn router(&self) -> Router {
        let base = Router::new()
            .route("/healthz", get(healthz_handler))
            .route("/api/v1/auth/status", get(auth_status_handler))
            .route("/api/v1/auth/bootstrap", post(bootstrap_admin_handler))
            .route("/api/v1/auth/login", post(login_admin_handler))
            .route("/api/v1/auth/logout", post(logout_admin_handler))
            .route(
                "/api/v1/auth/keys",
                post(create_api_key_handler).get(list_api_keys_handler),
            )
            .route("/api/v1/auth/keys/{id}", delete(revoke_api_key_handler))
            .route(
                "/api/v1/auth/keys/{id}/rotate",
                post(rotate_api_key_handler),
            )
            .route(
                "/api/v1/auth/pairing-keys",
                post(create_pairing_key_handler),
            )
            .route("/api/v1/auth/pair", post(pair_exchange_handler))
            .merge(Self::pool_routes())
            .route(
                "/api/v1/templates",
                post(create_template_handler).get(list_templates_handler),
            )
            .route(
                "/api/v1/templates/{template_id}/commits",
                post(create_template_commit_handler),
            )
            .route(
                "/api/v1/templates/{template_id}/schema",
                get(get_template_schema_handler),
            )
            .route("/api/v1/preview", post(preview_label_handler))
            .route("/api/v1/sscc/allocate", post(allocate_sscc_handler))
            .merge(Self::scale_routes())
            .route(
                "/api/v1/webhooks/odoo",
                put(upsert_odoo_webhook_handler).get(get_odoo_webhook_handler),
            )
            .route("/api/v1/print", post(print_single_handler))
            .route("/api/v1/print/batch", post(print_batch_handler))
            .route(
                "/api/v1/jobs/{job_id}",
                get(get_job_handler).delete(cancel_job_handler),
            )
            .route("/api/v1/ledger/verify", get(verify_ledger_handler))
            .route("/api/v1/ledger/entries", get(list_ledger_entries_handler))
            .route("/api/v1/ledger/seal", post(seal_ledger_handler))
            .route("/api/v1/assist/start", post(start_assist_handler))
            .route("/api/v1/assist/extend", post(extend_assist_handler))
            .route("/api/v1/assist/kill", post(kill_assist_handler))
            .route("/api/v1/assist/status", get(status_assist_handler))
            .route(
                "/api/v1/mqtt/configs",
                post(upsert_mqtt_config_handler).get(list_mqtt_configs_handler),
            )
            .route(
                "/api/v1/mqtt/configs/{id}",
                delete(delete_mqtt_config_handler),
            )
            .route(
                "/api/v1/watched-folders",
                post(create_watched_folder_handler).get(list_watched_folders_handler),
            )
            .route(
                "/api/v1/watched-folders/preview",
                post(preview_watched_folder_handler),
            )
            .route(
                "/api/v1/watched-folders/{id}",
                get(get_watched_folder_handler)
                    .put(update_watched_folder_handler)
                    .delete(delete_watched_folder_handler),
            )
            .route("/api/v1/events", get(events_sse_handler));
        with_system_routes(with_license_routes(with_zfix_routes(with_zdiag_routes(
            with_migrate_routes(with_shadow_routes(with_station_routes(with_ot_routes(
                with_erp_routes(base),
            )))),
        ))))
        .fallback(serve_spa_fallback)
        .layer(middleware::from_fn_with_state(
            self.clone(),
            leadership_write_gate_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            self.clone(),
            cors_pna_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            self.inner.rate_limit_state.clone(),
            rate_limit_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            SecurityHeadersConfig::for_transport(
                self.inner.config.native_tls,
                self.inner.config.trusted_proxy,
            ),
            security_headers_middleware,
        ))
        .with_state(self.clone())
    }

    fn pool_routes() -> Router<Self> {
        Router::new()
            .route(
                "/api/v1/pools",
                post(create_pool_handler).get(list_pools_handler),
            )
            .route("/api/v1/pools/{pool_id}", get(get_pool_handler))
            .route(
                "/api/v1/pools/{pool_id}/failover",
                post(manual_failover_handler),
            )
            .route(
                "/api/v1/pools/{pool_id}/printers/{printer_id}/recover",
                post(recover_printer_handler),
            )
            .route(
                "/api/v1/pools/{pool_id}/printers",
                post(create_printer_handler),
            )
            .route(
                "/api/v1/pools/{pool_id}/printers/{printer_id}/rfid",
                put(update_printer_rfid_handler),
            )
            .route(
                "/api/v1/pools/{pool_id}/printers/{printer_id}/rfid/voids",
                get(list_printer_voids_handler),
            )
    }

    fn scale_routes() -> Router<Self> {
        Router::new()
            .route(
                "/api/v1/scales",
                post(create_scale_handler).get(list_scales_handler),
            )
            .route(
                "/api/v1/scales/{scale_id}",
                get(get_scale_handler)
                    .put(update_scale_handler)
                    .delete(delete_scale_handler),
            )
            .route(
                "/api/v1/scales/{scale_id}/health",
                get(get_scale_health_handler),
            )
            .route(
                "/api/v1/scales/{scale_id}/weight",
                get(get_scale_weight_handler),
            )
            .route("/api/v1/scales/{scale_id}/tare", post(scale_tare_handler))
            .route("/api/v1/scales/{scale_id}/zero", post(scale_zero_handler))
    }

    /// Returns whether admin and station session cookies require the `Secure` attribute.
    #[must_use]
    pub(crate) fn cookie_secure(&self) -> bool {
        self.inner.config.cookie_secure
    }

    /// Binds a TCP listener on `bind_addr` and spawns the Axum HTTP/SSE server.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if production fail-closed checks reject startup,
    /// or [`EdgeError::Io`] if binding the TCP socket fails.
    pub async fn spawn(&self, bind_addr: SocketAddr) -> Result<EdgeServerHandle, EdgeError> {
        self.inner.config.validate_production(bind_addr)?;
        let listener = TcpListener::bind(bind_addr).await?;
        let local_addr = listener.local_addr()?;
        let router = self.router();
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        let (reload_tx, reload_rx) = mpsc::channel(16);
        {
            let mut guard = self.inner.watched_folder_reload.write().await;
            *guard = Some(reload_tx);
        }
        let watched_folder_handle =
            spawn_watched_folder_engine(self.clone(), self.inner.config.watched_folder, reload_rx);

        let webhook_handle = spawn_webhook_dispatcher(
            self.inner.store.clone(),
            Arc::clone(&self.inner.clock),
            resolve_node_id(self),
            self.inner.events_tx.subscribe(),
            &WebhookDeliveryConfig {
                timeout: self.inner.config.webhook_timeout,
                max_attempts: self.inner.config.webhook_max_attempts,
                retry_backoff: self.inner.config.webhook_retry_backoff,
                tls_root_certs_der: self.inner.config.webhook_tls_root_certs_der.clone(),
            },
        );

        self.reload_mqtt_bridges().await;
        self.reload_scales().await;
        self.reload_shadow_sinks().await;
        let shadow_maintenance_handle = ShadowMaintenanceHandle::spawn(
            self.clone(),
            self.inner.config.shadow_maintenance_interval,
        );
        let auto_print_handle = AutoPrintCoordinatorHandle::spawn(self.clone());

        let cloud_tunnel_handle = self.inner.config.cloud_tunnel.clone().map(|tunnel_cfg| {
            let node_id = resolve_node_id(self);
            spawn_cloud_tunnel(
                node_id,
                tunnel_cfg,
                self.router(),
                Arc::clone(&self.inner.cloud_tunnel_status),
            )
        });

        let join_handle = tokio::spawn(async move {
            let server = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            });
            if let Err(err) = server.await {
                event!(Level::ERROR, error = %err, "zetik-edge HTTP server exited with error");
            }
        });

        Ok(EdgeServerHandle {
            local_addr,
            shutdown_tx: Some(shutdown_tx),
            join_handle,
            watched_folder_handle: Some(watched_folder_handle),
            webhook_handle: Some(webhook_handle),
            cloud_tunnel_handle,
            auto_print_handle: Some(auto_print_handle),
            shadow_maintenance_handle: Some(shadow_maintenance_handle),
            server: self.clone(),
        })
    }

    /// Reconciles active [`MqttBridgeHandle`] tasks with persisted `edge_mqtt_configs`.
    pub(crate) async fn reload_mqtt_bridges(&self) {
        self.shutdown_mqtt_bridges().await;

        let configs = match self.inner.store.list_mqtt_configs() {
            Ok(list) => list,
            Err(err) => {
                event!(Level::WARN, error = %err, "failed to load persisted MQTT configs");
                return;
            }
        };

        let mut bridges = self.inner.mqtt_bridges.lock().await;
        for cfg in configs {
            if !cfg.enabled || cfg.use_tls {
                continue;
            }
            let id = cfg.id.clone();
            match MqttBridgeHandle::spawn(self.clone(), MqttBridgeConfig::new(cfg)) {
                Ok(handle) => {
                    bridges.insert(id, handle);
                }
                Err(err) => {
                    event!(Level::WARN, mqtt_config_id = %id, error = %err, "failed to spawn MQTT bridge");
                }
            }
        }
    }

    /// Gracefully stops all active [`MqttBridgeHandle`] tasks.
    pub(crate) async fn shutdown_mqtt_bridges(&self) {
        let existing: Vec<MqttBridgeHandle> = {
            let mut bridges = self.inner.mqtt_bridges.lock().await;
            std::mem::take(&mut *bridges).into_values().collect()
        };
        for handle in existing {
            handle.shutdown().await;
        }
    }

    /// Subscribes to the internal live operational event bus.
    #[must_use]
    pub fn subscribe_events(&self) -> EdgeEventSubscription {
        EdgeEventSubscription {
            rx: self.inner.events_tx.subscribe(),
        }
    }

    /// Returns a raw receiver of the live operational event bus.
    pub(crate) fn event_receiver(&self) -> broadcast::Receiver<EdgeEvent> {
        self.inner.events_tx.subscribe()
    }

    /// Starts background scale drivers for all enabled rows in `edge_scales`.
    pub(crate) async fn reload_scales(&self) {
        self.inner.scale_manager.shutdown_all().await;
        if let Ok(scales) = self.inner.store.list_scales() {
            for scale in scales {
                if scale.enabled {
                    self.inner.scale_manager.upsert_worker(scale).await;
                }
            }
        }
    }

    /// Stops all active background scale drivers cleanly.
    pub(crate) async fn shutdown_scales(&self) {
        self.inner.scale_manager.shutdown_all().await;
    }

    /// Dispatches an active Tare (`T`) or Zero (`Z`) command when opt-in is enabled.
    ///
    /// When `station_profile_allows` is `Some(flag)` (invoked from a station kiosk
    /// endpoint), the station profile opt-in is strictly authoritative: `Some(false)`
    /// always rejects with `403 Forbidden` even if the underlying scale enables remote
    /// Tare/Zero. When `None` (invoked from the admin scale endpoint), the command is
    /// permitted if the scale itself enables `allow_remote_tare_zero` or any station
    /// profile bound to `scale_id` opts in.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the scale does not exist,
    /// [`EdgeError::Forbidden`] if remote Tare/Zero is disabled (OIML/MID default),
    /// or [`EdgeError::ServiceUnavailable`] if the scale is disconnected.
    pub async fn send_scale_command(
        &self,
        scale_id: &str,
        command: ScaleCommand,
        station_profile_allows: Option<bool>,
    ) -> Result<(), EdgeError> {
        let record = self
            .inner
            .store
            .get_scale(scale_id)?
            .ok_or_else(|| EdgeError::NotFound(format!("scale `{scale_id}` not found")))?;
        let allowed = match station_profile_allows {
            Some(profile_flag) => profile_flag,
            None => {
                record.allow_remote_tare_zero
                    || self.inner.store.list_station_profiles()?.iter().any(|p| {
                        p.scale_id.as_deref() == Some(scale_id) && p.allow_remote_tare_zero
                    })
            }
        };
        if !allowed {
            return Err(EdgeError::Forbidden(
                "remote Tare/Zero commands are disabled by default for legal-for-trade OIML/MID compliance; enable opt-in on the station profile or scale".to_owned(),
            ));
        }
        self.inner
            .scale_manager
            .send_command(&record.id, command)
            .await
    }

    /// Returns a clone of the underlying [`EdgeStore`].
    #[must_use]
    pub fn store(&self) -> EdgeStore {
        self.inner.store.clone()
    }

    /// Returns the OT Bridge port this edge serves.
    pub(crate) fn ot_bridge(&self) -> &dyn OtBridgePort {
        self.inner.config.ot_bridge.as_ref()
    }

    /// Returns the ERP Bridge port composed into this edge.
    #[must_use]
    pub fn erp_bridge(&self) -> &dyn ErpBridgePort {
        self.inner.config.erp_bridge.as_ref()
    }

    /// Triggers the tele-maintenance Kill Switch from CLI, OS signal, or admin API.
    ///
    /// Immediately cancels the active Yamux tunnel via `CancellationToken`, zeroizes
    /// RAM session keys, emits SSE banner clearance, and appends `SUPPORT_ASSIST_ACTION`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if no assist session is active, or [`EdgeError`] on ledger failure.
    pub async fn kill_assist_session(
        &self,
        actor_id: &str,
        reason: TerminationReason,
    ) -> Result<AssistKillResponse, EdgeError> {
        let active = {
            let mut guard = self.inner.active_assist.lock().await;
            guard
                .take()
                .ok_or_else(|| EdgeError::NotFound("no active assist session".to_owned()))?
        };
        finish_and_audit_session(
            &self.inner.store,
            &self.inner.events_tx,
            active,
            actor_id,
            reason,
        )
        .await
    }

    /// Returns the current Unix timestamp in milliseconds from the server clock.
    #[must_use]
    pub fn clock_unix_ms(&self) -> i64 {
        self.inner.clock.now_unix_ms()
    }

    /// Collects live printer pool state snapshots across all registered pools.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] if listing pools fails.
    pub async fn pool_states(&self) -> Result<Vec<PoolStateEvent>, EdgeError> {
        self.collect_pool_states().await
    }

    /// Returns the node's current cluster leadership state.
    #[must_use]
    pub fn leadership_state(&self) -> LeadershipState {
        self.inner.config.leadership_gate.state()
    }

    /// Installs a Hub-synced template and commit after verifying leadership.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ServiceUnavailable`] if not leader, [`EdgeError::BadRequest`]
    /// on hash mismatch, or [`EdgeError::Storage`] on persistence failure.
    pub fn install_synced_template(
        &self,
        install: SyncedTemplateInstall,
    ) -> Result<TemplateRecord, EdgeError> {
        self.inner.config.leadership_gate.require_leader()?;
        self.inner.store.install_synced_template(install)
    }

    /// Installs a Hub-synced fragment and commit after verifying leadership.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ServiceUnavailable`] if not leader, [`EdgeError::BadRequest`]
    /// on hash mismatch, or [`EdgeError::Storage`] on persistence failure.
    pub fn install_synced_fragment(
        &self,
        install: SyncedFragmentInstall,
    ) -> Result<FragmentRecord, EdgeError> {
        self.inner.config.leadership_gate.require_leader()?;
        self.inner.store.install_synced_fragment(install)
    }

    /// Installs a Hub-allocated Range Lease after verifying leadership.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ServiceUnavailable`] if not leader, [`EdgeError::BadRequest`]
    /// on invalid bounds, [`EdgeError::Conflict`] on overlap, or [`EdgeError::Storage`] on failure.
    pub fn install_synced_range_lease(
        &self,
        install: SyncedRangeLeaseInstall,
    ) -> Result<SerialLeaseRecord, EdgeError> {
        self.inner.config.leadership_gate.require_leader()?;
        self.inner.store.install_synced_range_lease(install)
    }

    /// Fails a pool printer over to its standby and records the transition.
    ///
    /// Shared by the manual failover route and the OT Bridge vision escalation.
    /// `trigger` sets the `manual` flag of the `FAILOVER_TRIGGERED` ledger entry,
    /// so the audit trail tells an operator action from an automatic one.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the pool has no registered printers,
    /// [`EdgeError::Spool`] if no standby can take over, or
    /// [`EdgeError::Storage`] on a telemetry or ledger write failure.
    pub async fn fail_over_printer(
        &self,
        pool_id: &str,
        from_printer_id: &str,
        reason: &str,
        actor_id: &str,
        trigger: FailoverTrigger,
    ) -> Result<FailoverRecord, EdgeError> {
        let spooler = {
            let guard = self.inner.spoolers.read().await;
            guard.get(pool_id).cloned()
        };
        let Some(spooler) = spooler else {
            return Err(EdgeError::NotFound(format!(
                "printer pool `{pool_id}` has no registered printers"
            )));
        };
        let record = spooler
            .trigger_manual_failover(from_printer_id, reason)
            .await
            .map_err(EdgeError::Spool)?;

        let snapshots = spooler.snapshots().await;
        for snap in &snapshots {
            let status_str = match snap.health {
                PrinterHealth::Online => "ONLINE",
                PrinterHealth::Faulted { .. } => "FAULT",
            };
            self.inner
                .store
                .update_printer_telemetry(&snap.id, snap.total_um, status_str)?;
        }

        let mut fo_payload = BTreeMap::new();
        fo_payload.insert("pool_id".to_owned(), CborValue::Text(pool_id.to_owned()));
        fo_payload.insert(
            "from_printer_id".to_owned(),
            CborValue::Text(record.from_printer_id.clone()),
        );
        fo_payload.insert(
            "to_printer_id".to_owned(),
            CborValue::Text(record.to_printer_id.clone()),
        );
        fo_payload.insert("reason".to_owned(), CborValue::Text(record.reason.clone()));
        fo_payload.insert(
            "manual".to_owned(),
            CborValue::Bool(trigger == FailoverTrigger::Manual),
        );
        let _ = self.inner.store.append_ledger_event(LedgerEventInput {
            event_id: generate_id("evt")?,
            event_type: "FAILOVER_TRIGGERED".to_owned(),
            job_id: None,
            actor_id: actor_id.to_owned(),
            payload: fo_payload,
        })?;

        let _ = self.inner.events_tx.send(EdgeEvent::PrinterFaulted {
            pool_id: pool_id.to_owned(),
            printer_id: record.from_printer_id.clone(),
            reason: record.reason.clone(),
        });
        let _ = self.inner.events_tx.send(EdgeEvent::FailoverTriggered {
            pool_id: pool_id.to_owned(),
            record: record.clone(),
        });
        let _ = self.inner.events_tx.send(EdgeEvent::PoolState {
            pools: vec![PoolStateEvent {
                pool_id: pool_id.to_owned(),
                printers: snapshots,
            }],
        });
        Ok(record)
    }

    /// Returns whether the entitlement in force enables `capability`.
    #[must_use]
    pub fn capability_enabled(&self, capability: EdgeCapability) -> bool {
        self.has_capability(capability)
    }

    /// Dispatches one deduplicated print request through the edge pipeline.
    ///
    /// Used by REST, MQTT UNS, and watched-folder ingestion channels to share
    /// atomic `idempotency_key` deduplication, `zetik-spool` failover dispatch,
    /// odometer persistence, and append-only `print_ledger` logging.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::ServiceUnavailable`] if not leader, [`EdgeError::BadRequest`] on
    /// invalid parameters, [`EdgeError::NotFound`] if the pool has no registered printers,
    /// [`EdgeError::Conflict`] on idempotency payload mismatch, or [`EdgeError::Spool`] /
    /// [`EdgeError::Storage`] on failure.
    pub async fn dispatch_print(
        &self,
        request: EdgePrintRequest,
    ) -> Result<PrintJobResponse, EdgeError> {
        self.inner.config.leadership_gate.require_leader()?;
        if request.quantity == 0 {
            return Err(EdgeError::BadRequest(
                "quantity must be at least 1".to_owned(),
            ));
        }
        let idem_key = request.idempotency_key.trim().to_owned();
        if idem_key.is_empty() {
            return Err(EdgeError::BadRequest(
                "idempotency_key must not be empty".to_owned(),
            ));
        }
        let extra = format!(
            "single|{}|{}|{}|{}",
            request.quantity,
            request.height_um,
            request.gap_um,
            request.raw_payload.as_deref().unwrap_or("")
        );
        let (vars_sha512_hex, payload_hash) = compute_idempotency_hashes(
            request.template_commit_id.as_deref(),
            &request.pool_id,
            &request.variables,
            extra.as_bytes(),
        )?;

        let mut labels = Vec::with_capacity(usize::try_from(request.quantity).unwrap_or(1));
        for idx in 0..u64::from(request.quantity) {
            labels.push(LabelUnit {
                sequence: idx,
                format: request.format,
                payload: render_label_payload(
                    request.template_commit_id.as_deref(),
                    idx,
                    &request.variables,
                    request.raw_payload.as_deref(),
                ),
                height_um: request.height_um,
                gap_um: request.gap_um,
                rfid_read_back: false,
            });
        }

        let (_, response) = dispatch_reserved_print_with_source(
            self,
            &request.actor_id,
            &request.source,
            idem_key,
            payload_hash,
            vars_sha512_hex,
            request.template_commit_id,
            request.pool_id,
            request.quantity,
            labels.into(),
            ReprintMetadata::default(),
            &request.variables,
        )
        .await?;

        Ok(response)
    }

    /// Returns the current clock timestamp in Unix milliseconds.
    pub(crate) fn now_unix_ms(&self) -> i64 {
        self.inner.clock.now_unix_ms()
    }

    /// Signals the running Watched Folder engine to resynchronize its watch list.
    pub(crate) async fn notify_watched_folder_reload(&self) {
        let sender = self.inner.watched_folder_reload.read().await.clone();
        if let Some(tx) = sender {
            let _ = tx.try_send(());
        }
    }

    /// Dispatches a single mapped Watched Folder row through the idempotent print pipeline.
    #[expect(
        clippy::too_many_arguments,
        reason = "internal watched folder dispatch"
    )]
    pub(crate) async fn dispatch_watched_folder_row(
        &self,
        rule_id: &str,
        pool_id: &str,
        template_commit_id: Option<String>,
        idem_key: String,
        variables: serde_json::Value,
        format: PayloadFormat,
        quantity: u32,
        height_um: Option<i64>,
        gap_um: Option<i64>,
    ) -> Result<PrintJobResponse, EdgeError> {
        let height_um = height_um.unwrap_or(DEFAULT_LABEL_HEIGHT_UM);
        let gap_um = gap_um.unwrap_or(DEFAULT_LABEL_GAP_UM);
        let extra = format!("watched_folder|{quantity}|{height_um}|{gap_um}");
        let (vars_sha512_hex, payload_hash) = compute_idempotency_hashes(
            template_commit_id.as_deref(),
            pool_id,
            &variables,
            extra.as_bytes(),
        )?;

        let mut labels = Vec::with_capacity(usize::try_from(quantity).unwrap_or(1));
        for idx in 0..u64::from(quantity) {
            labels.push(LabelUnit {
                sequence: idx,
                format,
                payload: render_label_payload(template_commit_id.as_deref(), idx, &variables, None),
                height_um,
                gap_um,
                rfid_read_back: false,
            });
        }

        let principal = AuthPrincipal {
            actor_id: format!("watched_folder:{rule_id}"),
            scope: ApiKeyScope::Print,
            api_key_id: None,
            session_id: None,
        };
        let (_, resp) = dispatch_reserved_print_with_source(
            self,
            &principal.actor_id,
            "WATCHED_FOLDER",
            idem_key,
            payload_hash,
            vars_sha512_hex,
            template_commit_id,
            pool_id.to_owned(),
            quantity,
            labels.into(),
            ReprintMetadata::default(),
            &variables,
        )
        .await?;
        Ok(resp)
    }

    fn hydrate_existing_pools_sync(&self) -> Result<(), EdgeError> {
        let pools = self.inner.store.list_printer_pools()?;
        if let Ok(mut guard) = self.inner.spoolers.try_write() {
            for pool in pools {
                let endpoints = self.inner.store.list_printer_endpoints(Some(&pool.id))?;
                if let Some(spooler) =
                    build_spooler_for_pool(&pool, &endpoints, &self.inner.config)?
                {
                    guard.insert(pool.id, spooler);
                }
            }
        }
        Ok(())
    }

    pub(crate) async fn rebuild_pool_spooler(&self, pool_id: &str) -> Result<(), EdgeError> {
        let Some(pool) = self.inner.store.get_printer_pool(pool_id)? else {
            return Err(EdgeError::NotFound(format!(
                "printer pool `{pool_id}` not found"
            )));
        };
        let endpoints = self.inner.store.list_printer_endpoints(Some(pool_id))?;
        let built = build_spooler_for_pool(&pool, &endpoints, &self.inner.config)?;
        if let Some(spooler) = built {
            let mut rx = spooler.subscribe();
            let events_tx = self.inner.events_tx.clone();
            let pid = pool.id.clone();
            tokio::spawn(async move {
                while let Ok(evt) = rx.recv().await {
                    let mapped = match evt {
                        SpoolEvent::PrinterFaulted { printer_id, reason } => {
                            Some(EdgeEvent::PrinterFaulted {
                                pool_id: pid.clone(),
                                printer_id,
                                reason,
                            })
                        }
                        SpoolEvent::FailoverCompleted(record) => {
                            Some(EdgeEvent::FailoverTriggered {
                                pool_id: pid.clone(),
                                record,
                            })
                        }
                        SpoolEvent::WearAlert(alert) => Some(EdgeEvent::WearAlert {
                            pool_id: pid.clone(),
                            alert,
                        }),
                        SpoolEvent::BurstCompleted { .. } => None,
                    };
                    if let Some(edge_evt) = mapped {
                        let _ = events_tx.send(edge_evt);
                    }
                }
            });
            let mut guard = self.inner.spoolers.write().await;
            guard.insert(pool.id, spooler);
        }
        Ok(())
    }

    fn authenticate(&self, headers: &HeaderMap) -> Result<AuthPrincipal, EdgeError> {
        let now_ms = self.inner.clock.now_unix_ms();

        if let Some(auth_val) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok())
            && let Some(raw_key) = auth_val
                .strip_prefix("Bearer ")
                .or_else(|| auth_val.strip_prefix("bearer "))
        {
            let trimmed = raw_key.trim();
            if trimmed.is_empty() {
                return Err(EdgeError::Unauthorized("empty bearer API key".to_owned()));
            }
            let key_hash = hash_api_key(trimmed);
            if let Some(cached) = self.inner.api_key_cache.get(&key_hash) {
                if cached.expires_at_ms.is_none_or(|exp| exp > now_ms) {
                    return Ok(AuthPrincipal {
                        actor_id: format!("apikey:{}", cached.name),
                        scope: cached.scope,
                        api_key_id: Some(cached.id),
                        session_id: None,
                    });
                }
                self.inner.api_key_cache.evict_by_id(&cached.id);
            }

            if let Some((hash, entry)) = self.inner.store.lookup_active_api_key(trimmed, now_ms)? {
                let principal = AuthPrincipal {
                    actor_id: format!("apikey:{}", entry.name),
                    scope: entry.scope,
                    api_key_id: Some(entry.id.clone()),
                    session_id: None,
                };
                self.inner.api_key_cache.insert(hash, entry);
                return Ok(principal);
            }

            return Err(EdgeError::Unauthorized(
                "invalid, expired, or revoked API key".to_owned(),
            ));
        }

        if let Some(cookie_hdr) = headers.get(COOKIE).and_then(|v| v.to_str().ok()) {
            if let Some(token) = extract_session_cookie(cookie_hdr)
                && let Some(session) = self.inner.store.validate_admin_session(token, now_ms)?
            {
                return Ok(AuthPrincipal {
                    actor_id: format!("admin:{}", session.username),
                    scope: ApiKeyScope::Admin,
                    api_key_id: None,
                    session_id: Some(session.id),
                });
            }

            if let Some(station_token) = extract_station_session_cookie(cookie_hdr)
                && let Some(session) = self
                    .inner
                    .station_manager
                    .validate_session(station_token, now_ms)
            {
                return Ok(AuthPrincipal {
                    actor_id: format!("operator:{}", session.operator.id),
                    scope: ApiKeyScope::Station,
                    api_key_id: None,
                    session_id: Some(session.session_id),
                });
            }
        }

        Err(EdgeError::Unauthorized(
            "missing valid Bearer API key or session cookie".to_owned(),
        ))
    }

    async fn collect_pool_states(&self) -> Result<Vec<PoolStateEvent>, EdgeError> {
        let pools = self.inner.store.list_printer_pools()?;
        let spoolers = self.inner.spoolers.read().await;
        let mut out = Vec::with_capacity(pools.len());
        for pool in pools {
            let printers = if let Some(spooler) = spoolers.get(&pool.id) {
                spooler.snapshots().await
            } else {
                Vec::new()
            };
            out.push(PoolStateEvent {
                pool_id: pool.id,
                printers,
            });
        }
        Ok(out)
    }

    /// Checks that every printer pool with endpoints has a live spooler tracking them.
    ///
    /// The check stays in process: it never dials a printer, so an unplugged printer
    /// does not fail a boot assessment. It returns the number of pools checked.
    pub(crate) async fn spooler_self_test(&self) -> Result<usize, EdgeError> {
        let pools = self.inner.store.list_printer_pools()?;
        let spoolers = self.inner.spoolers.read().await;
        let mut checked = 0_usize;
        for pool in pools {
            let thermal = self
                .inner
                .store
                .list_printer_endpoints(Some(&pool.id))?
                .into_iter()
                .filter(|ep| !is_coder_protocol(&ep.protocol))
                .count();
            if thermal == 0 {
                continue;
            }
            let Some(spooler) = spoolers.get(&pool.id) else {
                return Err(EdgeError::ServiceUnavailable(format!(
                    "printer pool `{}` has no running spooler",
                    pool.id
                )));
            };
            let tracked = spooler.snapshots().await.len();
            if tracked != thermal {
                return Err(EdgeError::ServiceUnavailable(format!(
                    "printer pool `{}` spooler tracks {tracked} of {thermal} printers",
                    pool.id
                )));
            }
            checked += 1;
        }
        Ok(checked)
    }
}

fn build_spooler_for_pool(
    pool: &PrinterPoolRecord,
    endpoints: &[PrinterEndpointRecord],
    config: &EdgeServerConfig,
) -> Result<Option<PrinterPoolSpooler>, EdgeError> {
    let thermal: Vec<&PrinterEndpointRecord> = endpoints
        .iter()
        .filter(|ep| !is_coder_protocol(&ep.protocol))
        .collect();
    if thermal.is_empty() {
        return Ok(None);
    }
    let mut printers = Vec::with_capacity(thermal.len());
    for ep in thermal {
        let ip: IpAddr = ep.host.parse().map_err(|err| {
            EdgeError::BadRequest(format!(
                "printer `{}` host `{}` must be a valid IP address: {err}",
                ep.name, ep.host
            ))
        })?;
        let addr = SocketAddr::new(ip, ep.port);
        let head_limit_mm = (ep.head_max_um / 1_000).max(1);
        printers.push(
            PrinterConfig::tcp(&ep.id, &ep.name, ep.role, addr)
                .with_head_limit_mm(head_limit_mm)
                .with_wear_thresholds(WearThresholds::DEFAULT)
                .with_rfid_capable(ep.rfid.rfid_capable),
        );
    }
    let spooler_cfg = SpoolerConfig::new(&pool.id)
        .with_window_size(pool.max_in_flight)
        .with_tcp_timeout(config.spool_tcp_timeout)
        .with_probe_timeout(config.spool_probe_timeout);
    Ok(Some(PrinterPoolSpooler::new(spooler_cfg, printers)?))
}

#[derive(Debug, Serialize)]
struct ApiErrorBody {
    error: String,
    message: String,
}

pub(crate) struct ApiError(EdgeError);

pub(crate) fn error_into_response(err: EdgeError) -> Response {
    ApiError(err).into_response()
}

impl From<EdgeError> for ApiError {
    fn from(value: EdgeError) -> Self {
        Self(value)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code) = match &self.0 {
            EdgeError::BadRequest(_) | EdgeError::InvalidConfig(_) | EdgeError::Cbor(_) => {
                (StatusCode::BAD_REQUEST, "bad_request")
            }
            EdgeError::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "unauthorized"),
            EdgeError::Forbidden(_) => (StatusCode::FORBIDDEN, "forbidden"),
            EdgeError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            EdgeError::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            EdgeError::ServiceUnavailable(_) => {
                (StatusCode::SERVICE_UNAVAILABLE, "service_unavailable")
            }
            EdgeError::Spool(_) => (StatusCode::BAD_GATEWAY, "spool_error"),
            EdgeError::LedgerIntegrityViolation { .. } => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "ledger_integrity_violation",
            ),
            EdgeError::Storage(_)
            | EdgeError::MigrationFailed { .. }
            | EdgeError::DdlParityViolation(_)
            | EdgeError::Crypto(_)
            | EdgeError::ActorClosed
            | EdgeError::Internal(_)
            | EdgeError::Io(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal_error"),
            EdgeError::Assist(_) => (StatusCode::BAD_GATEWAY, "assist_tunnel_error"),
        };
        let body = ApiErrorBody {
            error: code.to_owned(),
            message: self.0.to_string(),
        };
        (status, Json(body)).into_response()
    }
}

pub(crate) type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
}

async fn healthz_handler() -> Json<HealthResponse> {
    Json(HealthResponse { status: "ok" })
}

/// JSON response returned by `GET /api/v1/auth/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthStatusResponse {
    /// `true` once at least one local administrator account exists.
    pub bootstrapped: bool,
    /// `true` when the caller supplied a valid session cookie or Bearer key.
    pub authenticated: bool,
    /// Authenticated actor identifier, if any.
    pub actor_id: Option<String>,
    /// Granted authorization scope, if authenticated.
    pub scope: Option<ApiKeyScope>,
}

async fn auth_status_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<AuthStatusResponse>> {
    let bootstrapped = server.inner.store.has_admin_user()?;
    let (authenticated, actor_id, scope) = match server.authenticate(&headers) {
        Ok(principal) => (true, Some(principal.actor_id), Some(principal.scope)),
        Err(_) => (false, None, None),
    };
    Ok(Json(AuthStatusResponse {
        bootstrapped,
        authenticated,
        actor_id,
        scope,
    }))
}

#[derive(Deserialize)]
struct BootstrapAdminRequest {
    username: String,
    password: String,
}

impl std::fmt::Debug for BootstrapAdminRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BootstrapAdminRequest")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

async fn bootstrap_admin_handler(
    State(server): State<EdgeServer>,
    Json(req): Json<BootstrapAdminRequest>,
) -> ApiResult<(StatusCode, Json<AdminUserRecord>)> {
    let record = server
        .inner
        .store
        .bootstrap_admin(&req.username, &req.password)?;
    Ok((StatusCode::CREATED, Json(record)))
}

#[derive(Deserialize)]
struct LoginAdminRequest {
    username: String,
    password: String,
}

impl std::fmt::Debug for LoginAdminRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginAdminRequest")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Serialize)]
struct LoginAdminResponse {
    session_id: String,
    username: String,
    expires_at: String,
}

async fn login_admin_handler(
    State(server): State<EdgeServer>,
    Json(req): Json<LoginAdminRequest>,
) -> ApiResult<Response> {
    let issued = server.inner.store.authenticate_admin(
        &req.username,
        &req.password,
        server.inner.config.session_ttl_ms,
    )?;
    let max_age_secs = (server.inner.config.session_ttl_ms / 1_000).max(1);
    let cookie = format_session_set_cookie(
        &issued.token,
        max_age_secs,
        server.inner.config.cookie_secure,
    );
    let cookie_val = HeaderValue::from_str(&cookie)
        .map_err(|err| EdgeError::Storage(format!("invalid session cookie header: {err}")))?;

    let mut headers = HeaderMap::new();
    headers.insert(SET_COOKIE, cookie_val);

    let body = LoginAdminResponse {
        session_id: issued.session.id,
        username: issued.session.username,
        expires_at: issued.session.expires_at,
    };
    Ok((StatusCode::OK, headers, Json(body)).into_response())
}

#[derive(Debug, Serialize)]
struct StatusMessage {
    status: &'static str,
}

async fn logout_admin_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let principal = server.authenticate(&headers)?;
    if let Some(session_id) = principal.session_id {
        let _ = server.inner.store.revoke_admin_session(&session_id)?;
    }
    let clear = format_session_clear_cookie(server.inner.config.cookie_secure);
    let cookie_val = HeaderValue::from_str(&clear)
        .map_err(|err| EdgeError::Storage(format!("invalid clear cookie header: {err}")))?;
    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(SET_COOKIE, cookie_val);
    Ok((
        StatusCode::OK,
        resp_headers,
        Json(StatusMessage {
            status: "logged_out",
        }),
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
struct CreateApiKeyRequest {
    name: String,
    scope: ApiKeyScope,
    #[serde(default)]
    expires_at_ms: Option<i64>,
}

async fn create_api_key_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<CreateApiKeyRequest>,
) -> ApiResult<(StatusCode, Json<IssuedApiKey>)> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let issued = server.inner.store.create_api_key(
        &req.name,
        req.scope,
        req.expires_at_ms,
        &principal.actor_id,
    )?;
    Ok((StatusCode::CREATED, Json(issued)))
}

async fn list_api_keys_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<ApiKeyRecord>>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let keys = server.inner.store.list_api_keys()?;
    Ok(Json(keys))
}

async fn revoke_api_key_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<StatusMessage>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let revoked = server
        .inner
        .store
        .revoke_api_key(&id, &principal.actor_id)?;
    if !revoked {
        return Err(EdgeError::NotFound(format!("active API key `{id}` not found")).into());
    }
    server.inner.api_key_cache.evict_by_id(&id);
    Ok(Json(StatusMessage { status: "revoked" }))
}

#[derive(Debug, Deserialize, Default)]
struct RotateApiKeyRequest {
    #[serde(default)]
    expires_at_ms: Option<i64>,
}

async fn rotate_api_key_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<RotateApiKeyRequest>>,
) -> ApiResult<Json<IssuedApiKey>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let expires_at_ms = body.and_then(|b| b.0.expires_at_ms);
    let issued = server
        .inner
        .store
        .rotate_api_key(&id, expires_at_ms, &principal.actor_id)?;
    server.inner.api_key_cache.evict_by_id(&id);
    Ok(Json(issued))
}

#[derive(Debug, Default, Deserialize)]
struct CreatePairingKeyRequest {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    edge_url: Option<String>,
    #[serde(default)]
    relay_url: Option<String>,
    #[serde(default)]
    ttl_seconds: Option<i64>,
}

fn resolve_node_id(server: &EdgeServer) -> String {
    if let Some(configured) = server
        .inner
        .config
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return configured.to_owned();
    }
    let vk_bytes = server.inner.store.verifying_key().to_bytes();
    let digest = compute_content_hash(&vk_bytes);
    format!("edge-{}", encode_hex(&digest.as_bytes()[..8]))
}

async fn create_pairing_key_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Option<Json<CreatePairingKeyRequest>>,
) -> ApiResult<(StatusCode, Json<IssuedPairingKey>)> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;

    let req = body.map(|b| b.0).unwrap_or_default();
    let edge_url = req
        .edge_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| server.inner.config.public_edge_url.clone())
        .or_else(|| {
            headers
                .get(HOST)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|host| format!("http://{host}"))
        })
        .unwrap_or_else(|| "http://127.0.0.1:4175".to_owned());

    let node_id = resolve_node_id(&server);
    let relay_url = req
        .relay_url
        .or_else(|| server.inner.config.relay_url.clone())
        .or_else(|| {
            server
                .inner
                .config
                .cloud_tunnel
                .as_ref()
                .map(|cfg| cfg.advertised_relay_url(&node_id))
        });
    let ttl_ms = match req.ttl_seconds {
        Some(secs) => secs
            .checked_mul(1_000)
            .ok_or_else(|| EdgeError::BadRequest("ttl_seconds overflow".to_owned()))?,
        None => DEFAULT_PAIRING_KEY_TTL_MS,
    };
    let name = req.name.unwrap_or_else(|| "odoo-connector".to_owned());

    let issued = server.inner.store.create_pairing_token(
        &name,
        &edge_url,
        relay_url.as_deref(),
        &node_id,
        ttl_ms,
        &principal.actor_id,
    )?;
    Ok((StatusCode::CREATED, Json(issued)))
}

#[derive(Deserialize)]
struct PairExchangeRequest {
    #[serde(default)]
    pairing_key: Option<String>,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    connector_name: Option<String>,
}

const HEADER_ALLOW_PRIVATE_NETWORK: HeaderName =
    HeaderName::from_static("access-control-allow-private-network");

async fn leadership_write_gate_middleware(
    State(server): State<EdgeServer>,
    request: Request,
    next: Next,
) -> Response {
    let is_mutating = matches!(
        *request.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    if is_mutating && let Err(err) = server.inner.config.leadership_gate.require_leader() {
        return ApiError(err).into_response();
    }
    next.run(request).await
}

async fn cors_pna_middleware(
    State(server): State<EdgeServer>,
    request: Request,
    next: Next,
) -> Response {
    let origin_raw = request
        .headers()
        .get(ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().trim_end_matches('/').to_ascii_lowercase());

    let Some(origin) = origin_raw else {
        return next.run(request).await;
    };

    let is_allowed = {
        let guard = server.inner.allowed_origins.read().await;
        guard.contains(&origin)
    };

    if request.method() == Method::OPTIONS {
        if !is_allowed {
            return StatusCode::FORBIDDEN.into_response();
        }
        let mut resp = StatusCode::NO_CONTENT.into_response();
        attach_cors_pna_headers(resp.headers_mut(), &origin, true);
        return resp;
    }

    let mut resp = next.run(request).await;
    if is_allowed {
        attach_cors_pna_headers(resp.headers_mut(), &origin, false);
    }
    resp
}

fn attach_cors_pna_headers(headers: &mut HeaderMap, origin: &str, is_preflight: bool) {
    if let Ok(origin_val) = HeaderValue::from_str(origin) {
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, origin_val);
    }
    headers.insert(
        HEADER_ALLOW_PRIVATE_NETWORK,
        HeaderValue::from_static("true"),
    );
    if is_preflight {
        headers.insert(
            ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, PUT, DELETE, OPTIONS"),
        );
        headers.insert(
            ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Authorization, Content-Type, Idempotency-Key"),
        );
        headers.insert(ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
        headers.insert(
            VARY,
            HeaderValue::from_static(
                "Origin, Access-Control-Request-Method, Access-Control-Request-Headers, Access-Control-Request-Private-Network",
            ),
        );
    } else {
        headers.insert(VARY, HeaderValue::from_static("Origin"));
    }
}

async fn upsert_odoo_webhook_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<UpsertOdooWebhookRequest>,
) -> Result<Json<OdooWebhookConfigResponse>, ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Connector)?;
    let record = server
        .inner
        .store
        .upsert_odoo_webhook(principal.api_key_id.as_deref(), &req)?;
    let refreshed_origins = server.inner.store.list_allowed_odoo_origins()?;
    {
        let mut guard = server.inner.allowed_origins.write().await;
        *guard = refreshed_origins;
    }
    Ok(Json(record.to_response()))
}

async fn get_odoo_webhook_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> Result<Json<OdooWebhookConfigResponse>, ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Connector)?;
    let record = server
        .inner
        .store
        .get_odoo_webhook(principal.api_key_id.as_deref())?
        .ok_or_else(|| EdgeError::NotFound("no Odoo webhook registered".to_owned()))?;
    Ok(Json(record.to_response()))
}

async fn list_scales_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> Result<Json<Vec<ScaleWithHealth>>, ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Connector, ApiKeyScope::Supervise])?;
    let scales = server.inner.store.list_scales()?;
    let mut out = Vec::with_capacity(scales.len());
    for scale in scales {
        let health = server.inner.scale_manager.health_for(&scale.id).await;
        out.push(ScaleWithHealth { scale, health });
    }
    Ok(Json(out))
}

async fn create_scale_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(input): Json<CreateScaleInput>,
) -> Result<(StatusCode, Json<EdgeScaleRecord>), ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let record = server.inner.store.create_scale(&input)?;
    server
        .inner
        .scale_manager
        .upsert_worker(record.clone())
        .await;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn get_scale_handler(
    State(server): State<EdgeServer>,
    Path(scale_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<ScaleWithHealth>, ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Connector, ApiKeyScope::Supervise])?;
    let scale = server
        .inner
        .store
        .get_scale(&scale_id)?
        .ok_or_else(|| EdgeError::NotFound(format!("scale `{scale_id}` not found")))?;
    let health = server.inner.scale_manager.health_for(&scale.id).await;
    Ok(Json(ScaleWithHealth { scale, health }))
}

async fn update_scale_handler(
    State(server): State<EdgeServer>,
    Path(scale_id): Path<String>,
    headers: HeaderMap,
    Json(input): Json<UpdateScaleInput>,
) -> Result<Json<EdgeScaleRecord>, ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let record = server.inner.store.update_scale(&scale_id, &input)?;
    server
        .inner
        .scale_manager
        .upsert_worker(record.clone())
        .await;
    Ok(Json(record))
}

async fn delete_scale_handler(
    State(server): State<EdgeServer>,
    Path(scale_id): Path<String>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    server.inner.scale_manager.stop_worker(&scale_id).await;
    let deleted = server.inner.store.delete_scale(&scale_id)?;
    if !deleted {
        return Err(ApiError(EdgeError::NotFound(format!(
            "scale `{scale_id}` not found"
        ))));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn get_scale_health_handler(
    State(server): State<EdgeServer>,
    Path(scale_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<ScaleHealthDiagnostic>, ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Connector, ApiKeyScope::Supervise])?;
    let _ = server
        .inner
        .store
        .get_scale(&scale_id)?
        .ok_or_else(|| EdgeError::NotFound(format!("scale `{scale_id}` not found")))?;
    let health = server.inner.scale_manager.health_for(&scale_id).await;
    Ok(Json(health))
}

async fn get_scale_weight_handler(
    State(server): State<EdgeServer>,
    Path(scale_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<ScaleWeightSnapshot>, ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Connector,
        ApiKeyScope::Supervise,
        ApiKeyScope::Station,
    ])?;
    let validated = validate_scale_id(&scale_id)?;
    if let Some(live) = server.inner.scale_manager.latest_snapshot(validated).await {
        return Ok(Json(live));
    }
    let now_ms = server.inner.clock.now_unix_ms();
    let snapshot =
        read_virtual_scale_weight(validated, &server.inner.config.virtual_scales, now_ms)?;
    Ok(Json(snapshot))
}

async fn scale_tare_handler(
    State(server): State<EdgeServer>,
    Path(scale_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<ScaleWeightSnapshot>, ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Connector, ApiKeyScope::Supervise])?;
    server
        .send_scale_command(&scale_id, ScaleCommand::Tare, None)
        .await?;
    let now_ms = server.inner.clock.now_unix_ms();
    let snap = server
        .inner
        .scale_manager
        .latest_snapshot(&scale_id)
        .await
        .unwrap_or_else(|| ScaleWeightSnapshot::disconnected(&scale_id, now_ms));
    Ok(Json(snap))
}

async fn scale_zero_handler(
    State(server): State<EdgeServer>,
    Path(scale_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<ScaleWeightSnapshot>, ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[ApiKeyScope::Connector, ApiKeyScope::Supervise])?;
    server
        .send_scale_command(&scale_id, ScaleCommand::Zero, None)
        .await?;
    let now_ms = server.inner.clock.now_unix_ms();
    let snap = server
        .inner
        .scale_manager
        .latest_snapshot(&scale_id)
        .await
        .unwrap_or_else(|| ScaleWeightSnapshot::disconnected(&scale_id, now_ms));
    Ok(Json(snap))
}

async fn allocate_sscc_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<SsccAllocateRequest>,
) -> Result<Json<SsccAllocateResponse>, ApiError> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Connector)?;
    let node_id = resolve_node_id(&server);
    let response = if let Some(port) = &server.inner.config.replicated_write_port {
        port.allocate_serials(&req, &node_id).await?
    } else {
        server.inner.store.allocate_sscc(&req, &node_id)?
    };
    Ok(Json(response))
}

async fn pair_exchange_handler(
    State(server): State<EdgeServer>,
    Json(req): Json<PairExchangeRequest>,
) -> ApiResult<Json<PairExchangeResponse>> {
    let raw_token = if let Some(pairing_key) = req.pairing_key.as_deref() {
        let payload = decode_pairing_key(pairing_key)?;
        let expected_node_id = resolve_node_id(&server);
        if payload.node_id != expected_node_id {
            return Err(EdgeError::Unauthorized(format!(
                "pairing key targets node `{}` rather than `{expected_node_id}`",
                payload.node_id
            ))
            .into());
        }
        payload.token
    } else if let Some(token) = req.token {
        token
    } else {
        return Err(EdgeError::BadRequest("pairing_key or token is required".to_owned()).into());
    };

    let exchanged = server
        .inner
        .store
        .consume_pairing_token(&raw_token, req.connector_name.as_deref())?;
    Ok(Json(exchanged))
}

#[derive(Debug, Deserialize)]
struct CreatePoolRequest {
    #[serde(default)]
    id: Option<String>,
    #[serde(default = "default_site_id")]
    site_id: String,
    name: String,
    #[serde(default = "default_failover_policy")]
    failover_policy: String,
    #[serde(default = "default_max_in_flight")]
    max_in_flight: usize,
}

fn default_site_id() -> String {
    "site-local".to_owned()
}

fn default_failover_policy() -> String {
    "ACTIVE_STANDBY".to_owned()
}

const fn default_max_in_flight() -> usize {
    1
}

/// Pool overview combining persisted metadata with live printer snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolOverview {
    /// Persisted pool configuration.
    pub pool: PrinterPoolRecord,
    /// Persisted printer endpoint definitions.
    pub endpoints: Vec<PrinterEndpointRecord>,
    /// Live runtime printer snapshots from `zetik-spool`.
    pub live_printers: Vec<PrinterSnapshot>,
}

async fn create_pool_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<CreatePoolRequest>,
) -> ApiResult<(StatusCode, Json<PrinterPoolRecord>)> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let record = server
        .inner
        .store
        .create_printer_pool(CreatePrinterPoolInput {
            id: req.id,
            site_id: req.site_id,
            name: req.name,
            failover_policy: req.failover_policy,
            max_in_flight: req.max_in_flight,
        })?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn list_pools_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<PoolOverview>>> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Supervise,
        ApiKeyScope::Connector,
        ApiKeyScope::Station,
    ])?;
    let pools = server.inner.store.list_printer_pools()?;
    let spoolers = server.inner.spoolers.read().await;
    let mut out = Vec::with_capacity(pools.len());
    for pool in pools {
        let endpoints = server.inner.store.list_printer_endpoints(Some(&pool.id))?;
        let live_printers = if let Some(sp) = spoolers.get(&pool.id) {
            sp.snapshots().await
        } else {
            Vec::new()
        };
        out.push(PoolOverview {
            pool,
            endpoints,
            live_printers,
        });
    }
    Ok(Json(out))
}

async fn get_pool_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(pool_id): Path<String>,
) -> ApiResult<Json<PoolOverview>> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Supervise,
        ApiKeyScope::Connector,
        ApiKeyScope::Station,
    ])?;
    let Some(pool) = server.inner.store.get_printer_pool(&pool_id)? else {
        return Err(EdgeError::NotFound(format!("printer pool `{pool_id}` not found")).into());
    };
    let endpoints = server.inner.store.list_printer_endpoints(Some(&pool.id))?;
    let spoolers = server.inner.spoolers.read().await;
    let live_printers = if let Some(sp) = spoolers.get(&pool.id) {
        sp.snapshots().await
    } else {
        Vec::new()
    };
    Ok(Json(PoolOverview {
        pool,
        endpoints,
        live_printers,
    }))
}

#[derive(Debug, Deserialize)]
struct ManualFailoverRequest {
    from_printer_id: String,
    #[serde(default)]
    reason: Option<String>,
}

async fn manual_failover_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(pool_id): Path<String>,
    Json(req): Json<ManualFailoverRequest>,
) -> ApiResult<Json<FailoverRecord>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Supervise)?;
    let reason = req
        .reason
        .unwrap_or_else(|| "Manual operator failover".to_owned());
    let record = server
        .fail_over_printer(
            &pool_id,
            &req.from_printer_id,
            &reason,
            &principal.actor_id,
            FailoverTrigger::Manual,
        )
        .await?;
    Ok(Json(record))
}

async fn recover_printer_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path((pool_id, printer_id)): Path<(String, String)>,
) -> ApiResult<Json<PoolOverview>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Supervise)?;

    let Some(pool) = server.inner.store.get_printer_pool(&pool_id)? else {
        return Err(EdgeError::NotFound(format!("printer pool `{pool_id}` not found")).into());
    };
    let spooler = {
        let guard = server.inner.spoolers.read().await;
        guard.get(&pool_id).cloned()
    };
    let Some(spooler) = spooler else {
        return Err(EdgeError::NotFound(format!(
            "printer pool `{pool_id}` has no registered printers"
        ))
        .into());
    };

    spooler
        .mark_online(&printer_id)
        .await
        .map_err(EdgeError::Spool)?;
    let snapshots = spooler.snapshots().await;
    for snap in &snapshots {
        let status_str = match snap.health {
            PrinterHealth::Online => "ONLINE",
            PrinterHealth::Faulted { .. } => "FAULT",
        };
        server
            .inner
            .store
            .update_printer_telemetry(&snap.id, snap.total_um, status_str)?;
    }

    let _ = server.inner.events_tx.send(EdgeEvent::PoolState {
        pools: vec![PoolStateEvent {
            pool_id: pool_id.clone(),
            printers: snapshots.clone(),
        }],
    });

    let endpoints = server.inner.store.list_printer_endpoints(Some(&pool.id))?;
    Ok(Json(PoolOverview {
        pool,
        endpoints,
        live_printers: snapshots,
    }))
}

#[derive(Debug, Deserialize)]
struct CreatePrinterRequest {
    #[serde(default)]
    id: Option<String>,
    name: String,
    host: String,
    #[serde(default = "default_printer_port")]
    port: u16,
    #[serde(default = "default_printer_protocol")]
    protocol: String,
    #[serde(default = "default_pool_role")]
    role: PoolRole,
    #[serde(default = "default_dpi")]
    dpi: u32,
    #[serde(default = "default_head_max_um")]
    head_max_um: i64,
}

const fn default_printer_port() -> u16 {
    9100
}

fn default_printer_protocol() -> String {
    "ZPL".to_owned()
}

const fn default_pool_role() -> PoolRole {
    PoolRole::Primary
}

const fn default_dpi() -> u32 {
    203
}

const fn default_head_max_um() -> i64 {
    50_000_000_000
}

async fn create_printer_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(pool_id): Path<String>,
    Json(req): Json<CreatePrinterRequest>,
) -> ApiResult<(StatusCode, Json<PrinterEndpointRecord>)> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    // Inline coders need the InlineCoders capability, which this route does not
    // check, and are never spooled as raw TCP printers.
    if is_coder_protocol(&req.protocol.to_ascii_uppercase()) {
        return Err(EdgeError::BadRequest(format!(
            "protocol `{}` is an inline coder: register it through /api/v1/ot/coders",
            req.protocol
        ))
        .into());
    }
    let record = server
        .inner
        .store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: req.id,
            pool_id: pool_id.clone(),
            name: req.name,
            host: req.host,
            port: req.port,
            protocol: req.protocol,
            role: req.role,
            dpi: req.dpi,
            head_max_um: req.head_max_um,
        })?;
    server.rebuild_pool_spooler(&pool_id).await?;
    let pools = server.collect_pool_states().await?;
    let _ = server.inner.events_tx.send(EdgeEvent::PoolState { pools });
    Ok((StatusCode::CREATED, Json(record)))
}

/// Most VOID log entries returned for one printer.
const MAX_VOID_LOG_ENTRIES: usize = 500;

async fn update_printer_rfid_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path((pool_id, printer_id)): Path<(String, String)>,
    Json(calibration): Json<PrinterRfidCalibration>,
) -> ApiResult<Json<PrinterEndpointRecord>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let record =
        server
            .inner
            .store
            .update_printer_rfid_calibration(&pool_id, &printer_id, calibration)?;
    // `rfid_capable` drives RFID routing and failover targets in the spooler.
    server.rebuild_pool_spooler(&pool_id).await?;
    Ok(Json(record))
}

async fn list_printer_voids_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path((pool_id, printer_id)): Path<(String, String)>,
) -> ApiResult<Json<Vec<PrinterVoidLogEntry>>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Supervise)?;
    let entries =
        server
            .inner
            .store
            .list_printer_void_log(&pool_id, &printer_id, MAX_VOID_LOG_ENTRIES)?;
    Ok(Json(entries))
}

#[derive(Debug, Deserialize)]
struct CreateTemplateRequest {
    #[serde(default)]
    id: Option<String>,
    #[serde(default = "default_tenant_id")]
    tenant_id: String,
    slug: String,
    name: String,
    #[serde(default)]
    description: String,
}

fn default_tenant_id() -> String {
    "tenant-local".to_owned()
}

async fn create_template_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<CreateTemplateRequest>,
) -> ApiResult<(StatusCode, Json<TemplateRecord>)> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let record = server.inner.store.create_template(CreateTemplateInput {
        id: req.id,
        tenant_id: req.tenant_id,
        slug: req.slug,
        name: req.name,
        description: req.description,
    })?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn list_templates_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<TemplateRecord>>> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Supervise,
        ApiKeyScope::Connector,
        ApiKeyScope::Station,
    ])?;
    let templates = server.inner.store.list_templates()?;
    Ok(Json(templates))
}

#[derive(Debug, Deserialize)]
struct CreateTemplateCommitRequest {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    parent_commit_id: Option<String>,
    ir_payload: serde_json::Value,
    #[serde(default)]
    commit_message: String,
    #[serde(default = "default_true")]
    activate: bool,
}

const fn default_true() -> bool {
    true
}

async fn create_template_commit_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(template_id): Path<String>,
    Json(req): Json<CreateTemplateCommitRequest>,
) -> ApiResult<(StatusCode, Json<TemplateCommitRecord>)> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let cbor_val = json_to_cbor(&req.ir_payload)?;
    let ir_bytes = encode_deterministic_cbor(&cbor_val);
    let record = server
        .inner
        .store
        .create_template_commit(CreateTemplateCommitInput {
            id: req.id,
            template_id,
            parent_commit_id: req.parent_commit_id,
            ir_payload: ir_bytes,
            author_id: principal.actor_id,
            commit_message: req.commit_message,
            activate: req.activate,
        })?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn get_template_schema_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(template_id): Path<String>,
) -> ApiResult<Json<TemplateSchemaResponse>> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Supervise,
        ApiKeyScope::Connector,
        ApiKeyScope::Station,
    ])?;

    let Some(template) = server.inner.store.get_template(&template_id)? else {
        return Err(EdgeError::NotFound(format!("template `{template_id}` not found")).into());
    };
    let Some(active_commit_id) = template.active_commit_id.as_deref() else {
        return Err(
            EdgeError::NotFound(format!("template `{template_id}` has no active commit")).into(),
        );
    };
    let Some(ir_bytes) = server
        .inner
        .store
        .get_template_commit_ir(active_commit_id)?
    else {
        return Err(EdgeError::NotFound(format!(
            "active commit `{active_commit_id}` not found for template `{template_id}`"
        ))
        .into());
    };
    let doc = decode_label_document(&ir_bytes)?;
    Ok(Json(extract_template_schema(
        &template,
        active_commit_id,
        &doc,
    )))
}

#[derive(Debug, Deserialize)]
struct PreviewLabelRequest {
    template_commit_id: String,
    #[serde(default)]
    variables: serde_json::Value,
    #[serde(default = "default_dpi")]
    dpi: u32,
    #[serde(default)]
    validation_profile: zetik_ir::ValidationProfile,
}

async fn preview_label_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<PreviewLabelRequest>,
) -> ApiResult<Json<PreviewResponse>> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Print,
        ApiKeyScope::Supervise,
        ApiKeyScope::Connector,
        ApiKeyScope::Station,
    ])?;

    let Some(ir_bytes) = server
        .inner
        .store
        .get_template_commit_ir(&req.template_commit_id)?
    else {
        return Err(EdgeError::NotFound(format!(
            "template commit `{}` not found",
            req.template_commit_id
        ))
        .into());
    };
    let doc = decode_label_document(&ir_bytes)?;
    let resp = render_preview(
        &req.template_commit_id,
        &doc,
        &req.variables,
        req.dpi,
        req.validation_profile,
    )?;
    Ok(Json(resp))
}

#[derive(Debug, Deserialize)]
struct PrintSingleRequest {
    pool_id: String,
    #[serde(default)]
    template_commit_id: Option<String>,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default)]
    variables: serde_json::Value,
    #[serde(default = "default_payload_format")]
    format: PayloadFormat,
    #[serde(default)]
    raw_payload: Option<String>,
    #[serde(default = "default_quantity")]
    quantity: u32,
    #[serde(default = "default_height_um")]
    height_um: i64,
    #[serde(default = "default_gap_um")]
    gap_um: i64,
    #[serde(default)]
    reprint_reason: Option<String>,
    #[serde(default)]
    reprint_operator: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScaleLedgerMetadata {
    pub(crate) scale_id: String,
    pub(crate) weight_mg: i64,
    pub(crate) tare_mg: i64,
}

#[derive(Debug, Clone)]
pub(crate) struct StationDispatchParams {
    pub(crate) pool_id: String,
    pub(crate) template_commit_id: Option<String>,
    pub(crate) variables: serde_json::Value,
    pub(crate) quantity: u32,
    pub(crate) idempotency_key: String,
}

#[derive(Debug, Clone)]
pub(crate) struct StationReprintAudit {
    pub(crate) station_id: String,
    pub(crate) original_job_id: String,
    pub(crate) reprint_reason: String,
    pub(crate) reprint_note: Option<String>,
    pub(crate) reprint_operator: String,
    pub(crate) approver_operator: Option<String>,
}

#[derive(Debug, Default, Clone)]
struct ReprintMetadata {
    event_type: Option<&'static str>,
    station_id: Option<String>,
    original_job_id: Option<String>,
    reason: Option<String>,
    note: Option<String>,
    operator: Option<String>,
    approver: Option<String>,
    scale: Option<ScaleLedgerMetadata>,
}

impl ReprintMetadata {
    fn from_raw(reason: Option<String>, operator: Option<String>) -> Self {
        Self {
            event_type: None,
            station_id: None,
            original_job_id: None,
            reason: reason
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            note: None,
            operator: operator
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty()),
            approver: None,
            scale: None,
        }
    }

    fn to_persisted(&self) -> PersistedReprintMetadata {
        PersistedReprintMetadata {
            is_label_reprint: self.event_type == Some(LABEL_REPRINTED_EVENT_TYPE),
            station_id: self.station_id.clone(),
            original_job_id: self.original_job_id.clone(),
            reason: self.reason.clone(),
            note: self.note.clone(),
            operator: self.operator.clone(),
            approver: self.approver.clone(),
            scale: self.scale.as_ref().map(|s| PersistedScaleMetadata {
                scale_id: s.scale_id.clone(),
                weight_mg: s.weight_mg,
                tare_mg: s.tare_mg,
            }),
        }
    }

    fn from_persisted(persisted: PersistedReprintMetadata) -> Self {
        Self {
            event_type: persisted
                .is_label_reprint
                .then_some(LABEL_REPRINTED_EVENT_TYPE),
            station_id: persisted.station_id,
            original_job_id: persisted.original_job_id,
            reason: persisted.reason,
            note: persisted.note,
            operator: persisted.operator,
            approver: persisted.approver,
            scale: persisted.scale.map(|s| ScaleLedgerMetadata {
                scale_id: s.scale_id,
                weight_mg: s.weight_mg,
                tare_mg: s.tare_mg,
            }),
        }
    }
}

#[derive(Debug, Deserialize)]
struct BatchPrintItem {
    #[serde(default)]
    variables: serde_json::Value,
    #[serde(default)]
    raw_payload: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PrintBatchRequest {
    pool_id: String,
    #[serde(default)]
    template_commit_id: Option<String>,
    #[serde(default)]
    idempotency_key: Option<String>,
    #[serde(default = "default_payload_format")]
    format: PayloadFormat,
    #[serde(default = "default_height_um")]
    height_um: i64,
    #[serde(default = "default_gap_um")]
    gap_um: i64,
    #[serde(default)]
    reprint_reason: Option<String>,
    #[serde(default)]
    reprint_operator: Option<String>,
    items: Vec<BatchPrintItem>,
}

const fn default_payload_format() -> PayloadFormat {
    PayloadFormat::Zpl2
}

const fn default_quantity() -> u32 {
    1
}

const fn default_height_um() -> i64 {
    DEFAULT_LABEL_HEIGHT_UM
}

const fn default_gap_um() -> i64 {
    DEFAULT_LABEL_GAP_UM
}

/// Print request dispatched through [`EdgeServer::dispatch_print`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgePrintRequest {
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Optional immutable template commit identifier.
    pub template_commit_id: Option<String>,
    /// Mandatory caller-supplied deduplication key.
    pub idempotency_key: String,
    /// Structured label variable payload.
    pub variables: serde_json::Value,
    /// Native printer protocol format (`Zpl2`, `Tspl`, etc.).
    pub format: PayloadFormat,
    /// Optional raw printer command payload overriding template rendering.
    pub raw_payload: Option<String>,
    /// Number of labels to print (must be at least `1`).
    pub quantity: u32,
    /// Label height in integer micrometers.
    pub height_um: i64,
    /// Inter-label gap in integer micrometers.
    pub gap_um: i64,
    /// Ingestion source recorded in `print_jobs` (`REST`, `MQTT`, `WATCHED_FOLDER`, `CLI`, `UI`).
    pub source: String,
    /// Actor identifier recorded in `print_ledger`.
    pub actor_id: String,
}

/// Response payload returned by `POST /api/v1/print` and `POST /api/v1/print/batch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintJobResponse {
    /// Stable print job identifier.
    pub job_id: String,
    /// Job completion status (`COMPLETED`, `DISPATCHING`, etc.).
    pub status: String,
    /// `true` when returned from an idempotent retry without reprinting.
    pub deduplicated: bool,
    /// Total number of labels printed; RFID jobs count verified tags only.
    pub total_labels: usize,
    /// Labels voided by RFID read-after-write failures, omitted from JSON when zero.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub void_count: u32,
    /// Per-printer label count breakdown for newly dispatched bursts.
    pub printed_by_printer: BTreeMap<String, usize>,
    /// Automatic failover transitions executed during dispatch.
    pub failovers: Vec<FailoverRecord>,
    /// Preventive printhead wear alerts emitted during dispatch.
    pub wear_alerts: Vec<WearAlert>,
    /// Optional `print_ledger` entry reference (`sha512:<hex>`) for audit traceability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger_ref: Option<String>,
}

fn resolve_idempotency_key(
    headers: &HeaderMap,
    fallback: Option<&str>,
) -> Result<String, EdgeError> {
    if let Some(hdr) = headers
        .get("Idempotency-Key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(hdr.to_owned());
    }
    if let Some(key) = fallback.map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(key.to_owned());
    }
    Err(EdgeError::BadRequest(
        "missing Idempotency-Key header or JSON idempotency_key field".to_owned(),
    ))
}

fn compute_idempotency_hashes(
    commit_id: Option<&str>,
    pool_id: &str,
    variables_json: &serde_json::Value,
    extra_fingerprint: &[u8],
) -> Result<(String, [u8; 32]), EdgeError> {
    let vars_cbor = encode_deterministic_cbor(&json_to_cbor(variables_json)?);
    let variables_sha512 = compute_content_hash(&vars_cbor);
    let variables_sha512_hex = variables_sha512.to_string();

    let mut combined = Vec::new();
    combined.extend_from_slice(commit_id.unwrap_or("").as_bytes());
    combined.push(0);
    combined.extend_from_slice(variables_sha512.as_bytes());
    combined.push(0);
    combined.extend_from_slice(pool_id.as_bytes());
    combined.push(0);
    combined.extend_from_slice(extra_fingerprint);

    let payload_hash = hash_domain_32(b"zetik:edge:idempotency:v1:", &combined);
    Ok((variables_sha512_hex, payload_hash))
}

fn render_label_payload(
    commit_id: Option<&str>,
    seq: u64,
    variables: &serde_json::Value,
    raw_payload: Option<&str>,
) -> Vec<u8> {
    if let Some(raw) = raw_payload {
        return raw.as_bytes().to_vec();
    }
    let commit = commit_id.unwrap_or("adhoc");
    let vars_str = serde_json::to_string(variables).unwrap_or_else(|_| "{}".to_owned());
    format!("^XA^FO20,20^FD{commit}|{seq:06}|{vars_str}^FS^XZ").into_bytes()
}

/// RFID calibration of every printer in the pool, keyed by printer id.
///
/// An RFID job compiles each label with the calibration of the printer that
/// will encode it, so a backup taking over after failover uses its own.
/// A pool the store cannot list yields an empty map, and the defaults apply.
fn pool_rfid_calibrations(
    server: &EdgeServer,
    pool_id: &str,
) -> BTreeMap<String, PrinterRfidCalibration> {
    server
        .inner
        .store
        .list_printer_endpoints(Some(pool_id))
        .map(|endpoints| {
            endpoints
                .into_iter()
                .map(|endpoint| (endpoint.id, endpoint.rfid))
                .collect()
        })
        .unwrap_or_default()
}

/// Render parameters taken from the primary printer of a pool.
struct PoolRender {
    dpi: u32,
    job_config: PrintJobConfig,
}

fn resolve_pool_render(server: &EdgeServer, pool_id: &str) -> PoolRender {
    let fallback = || PoolRender {
        dpi: 203,
        job_config: PrintJobConfig::default(),
    };
    let Ok(endpoints) = server.inner.store.list_printer_endpoints(Some(pool_id)) else {
        return fallback();
    };
    let Some(primary) = endpoints
        .iter()
        .find(|ep| ep.role == PoolRole::Primary)
        .or_else(|| endpoints.first())
    else {
        return fallback();
    };
    let dpi = match primary.dpi {
        dpi @ (203 | 300 | 600) => dpi,
        _ => 203,
    };
    PoolRender {
        dpi,
        job_config: PrintJobConfig {
            offset_x_um: primary.offset_x_um,
            offset_y_um: primary.offset_y_um,
            ..PrintJobConfig::default()
        },
    }
}

fn load_compiled_template_doc(
    server: &EdgeServer,
    commit_id: Option<&str>,
) -> Result<Option<zetik_ir::LabelDocument>, EdgeError> {
    let Some(cid) = commit_id else {
        return Ok(None);
    };
    let Some(ir_bytes) = server.inner.store.get_template_commit_ir(cid)? else {
        return Ok(None);
    };
    Ok(decode_label_document(&ir_bytes).ok())
}

#[expect(
    clippy::too_many_arguments,
    reason = "Internal label builder binds explicit per-unit render parameters without heap indirection"
)]
fn build_label_unit(
    doc: Option<&zetik_ir::LabelDocument>,
    commit_id: Option<&str>,
    seq: u64,
    variables: &serde_json::Value,
    raw_payload: Option<&str>,
    format: PayloadFormat,
    render: &PoolRender,
    default_height_um: i64,
    default_gap_um: i64,
) -> Result<LabelUnit, EdgeError> {
    if let Some(raw) = raw_payload {
        return Ok(LabelUnit {
            sequence: seq,
            format,
            payload: raw.as_bytes().to_vec(),
            height_um: default_height_um,
            gap_um: default_gap_um,
            rfid_read_back: false,
        });
    }
    if let Some(label_doc) = doc {
        let compiled =
            compile_label_stream(label_doc, variables, render.dpi, format, &render.job_config)?;
        return Ok(LabelUnit {
            sequence: seq,
            format,
            payload: compiled.payload,
            height_um: compiled.height_um,
            gap_um: compiled.gap_um,
            rfid_read_back: false,
        });
    }
    Ok(LabelUnit {
        sequence: seq,
        format,
        payload: render_label_payload(commit_id, seq, variables, None),
        height_um: default_height_um,
        gap_um: default_gap_um,
        rfid_read_back: false,
    })
}

async fn print_single_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<PrintSingleRequest>,
) -> ApiResult<(StatusCode, Json<PrintJobResponse>)> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Print)?;

    if req.quantity == 0 {
        return Err(EdgeError::BadRequest("quantity must be at least 1".to_owned()).into());
    }
    let idem_key = resolve_idempotency_key(&headers, req.idempotency_key.as_deref())?;
    let extra = format!(
        "single|{}|{}|{}|{}",
        req.quantity,
        req.height_um,
        req.gap_um,
        req.raw_payload.as_deref().unwrap_or("")
    );
    let (vars_sha512_hex, payload_hash) = compute_idempotency_hashes(
        req.template_commit_id.as_deref(),
        &req.pool_id,
        &req.variables,
        extra.as_bytes(),
    )?;

    let pool_render = resolve_pool_render(&server, &req.pool_id);
    let compiled_doc = if req.raw_payload.is_none() {
        load_compiled_template_doc(&server, req.template_commit_id.as_deref())?
    } else {
        None
    };

    let label_count = usize::try_from(req.quantity).unwrap_or(1);
    let rfid_job = RfidPrintJob::plan(RfidPlanRequest {
        doc: compiled_doc.as_ref(),
        has_raw_payload: req.raw_payload.is_some(),
        format: req.format,
        dpi: pool_render.dpi,
        items: vec![req.variables.clone(); label_count],
        lock_secret: server.inner.config.rfid_lock_secret.as_ref(),
    })?;
    let labels = if let Some(job) = rfid_job {
        JobLabels::Rfid(Box::new(job))
    } else {
        let mut labels = Vec::with_capacity(label_count);
        for idx in 0..u64::from(req.quantity) {
            labels.push(build_label_unit(
                compiled_doc.as_ref(),
                req.template_commit_id.as_deref(),
                idx,
                &req.variables,
                req.raw_payload.as_deref(),
                req.format,
                &pool_render,
                req.height_um,
                req.gap_um,
            )?);
        }
        JobLabels::Ready(labels)
    };

    let reprint = ReprintMetadata::from_raw(req.reprint_reason, req.reprint_operator);

    dispatch_reserved_print(
        &server,
        &principal,
        "REST",
        idem_key,
        payload_hash,
        vars_sha512_hex,
        req.template_commit_id,
        req.pool_id,
        req.quantity,
        labels,
        reprint,
        &req.variables,
    )
    .await
}

async fn print_batch_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<PrintBatchRequest>,
) -> ApiResult<(StatusCode, Json<PrintJobResponse>)> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Print)?;

    if req.items.is_empty() {
        return Err(EdgeError::BadRequest("batch items must not be empty".to_owned()).into());
    }
    let idem_key = resolve_idempotency_key(&headers, req.idempotency_key.as_deref())?;
    let batch_vars = serde_json::Value::Array(
        req.items
            .iter()
            .map(|item| {
                serde_json::json!({
                    "variables": item.variables,
                    "raw_payload": item.raw_payload,
                })
            })
            .collect(),
    );
    let extra = format!("batch|{}|{}|{}", req.items.len(), req.height_um, req.gap_um);
    let (vars_sha512_hex, payload_hash) = compute_idempotency_hashes(
        req.template_commit_id.as_deref(),
        &req.pool_id,
        &batch_vars,
        extra.as_bytes(),
    )?;

    let quantity = u32::try_from(req.items.len())
        .map_err(|_| EdgeError::BadRequest("batch size exceeds u32::MAX".to_owned()))?;
    let pool_render = resolve_pool_render(&server, &req.pool_id);
    let compiled_doc = load_compiled_template_doc(&server, req.template_commit_id.as_deref())?;
    let rfid_job = RfidPrintJob::plan(RfidPlanRequest {
        doc: compiled_doc.as_ref(),
        has_raw_payload: req.items.iter().any(|item| item.raw_payload.is_some()),
        format: req.format,
        dpi: pool_render.dpi,
        items: req
            .items
            .iter()
            .map(|item| item.variables.clone())
            .collect(),
        lock_secret: server.inner.config.rfid_lock_secret.as_ref(),
    })?;
    let labels = if let Some(job) = rfid_job {
        JobLabels::Rfid(Box::new(job))
    } else {
        let mut labels = Vec::with_capacity(req.items.len());
        for (seq, item) in (0_u64..).zip(&req.items) {
            labels.push(build_label_unit(
                compiled_doc.as_ref(),
                req.template_commit_id.as_deref(),
                seq,
                &item.variables,
                item.raw_payload.as_deref(),
                req.format,
                &pool_render,
                req.height_um,
                req.gap_um,
            )?);
        }
        JobLabels::Ready(labels)
    };

    let reprint = ReprintMetadata::from_raw(req.reprint_reason, req.reprint_operator);

    dispatch_reserved_print(
        &server,
        &principal,
        "REST",
        idem_key,
        payload_hash,
        vars_sha512_hex,
        req.template_commit_id,
        req.pool_id,
        quantity,
        labels,
        reprint,
        &batch_vars,
    )
    .await
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal REST print dispatch wrapper forwards validated request fields"
)]
async fn dispatch_reserved_print(
    server: &EdgeServer,
    principal: &AuthPrincipal,
    source: &str,
    idem_key: String,
    payload_hash: [u8; 32],
    vars_sha512_hex: String,
    template_commit_id: Option<String>,
    pool_id: String,
    quantity: u32,
    labels: JobLabels,
    reprint: ReprintMetadata,
    variables: &serde_json::Value,
) -> ApiResult<(StatusCode, Json<PrintJobResponse>)> {
    let (status, resp) = dispatch_reserved_print_with_source(
        server,
        &principal.actor_id,
        source,
        idem_key,
        payload_hash,
        vars_sha512_hex,
        template_commit_id,
        pool_id,
        quantity,
        labels,
        reprint,
        variables,
    )
    .await?;
    Ok((status, Json(resp)))
}

/// Labels that count toward the job: physical labels minus voided ones.
///
/// The odometer keeps counting every physical label, voided ones included.
fn verified_label_count(report: &zetik_spool::BurstReport, void_count: u32) -> usize {
    report
        .total_labels
        .saturating_sub(usize::try_from(void_count).unwrap_or(usize::MAX))
}

/// Prints the job's labels and returns the burst, verified tags and VOID counter.
async fn dispatch_job_labels(
    server: &EdgeServer,
    spooler: &PrinterPoolSpooler,
    job_id: &str,
    pool_id: &str,
    labels: JobLabels,
    job_meta: &RfidJobMetadata,
) -> Result<RfidDispatchOutcome, EdgeError> {
    match labels {
        JobLabels::Ready(labels) => Ok(RfidDispatchOutcome::plain(
            spooler.dispatch_burst(&labels).await?,
        )),
        JobLabels::Rfid(rfid_job) => {
            let edge_node_id = resolve_node_id(server);
            let calibrations = pool_rfid_calibrations(server, pool_id);
            let ctx = RfidDispatchContext {
                store: &server.inner.store,
                events: &server.inner.events_tx,
                spooler,
                job_id,
                pool_id,
                edge_node_id: &edge_node_id,
                reconciler: &server.inner.rfid_reconciler,
                calibrations: &calibrations,
                job_meta,
            };
            dispatch_rfid_job(&ctx, &rfid_job).await
        }
    }
}

/// Completes a persisted RFID reconciliation decision after an Edge restart.
async fn complete_detached_rfid_decision(
    server: &EdgeServer,
    detached: DetachedPendingDecision,
    answer: RfidOperatorDecision,
) -> Result<(), EdgeError> {
    let decision_id = detached.summary.decision_id.clone();
    let prepared = prepare_detached_continuation(server, &detached).await;
    let (spooler, continuation_and_job) = match prepared {
        Ok(ready) => ready,
        Err(err) => {
            server
                .inner
                .rfid_reconciler
                .abort_detached_resolve(&decision_id);
            return Err(err);
        }
    };

    if let Err(err) =
        seal_detached_decision_resolution(server, spooler.as_ref(), &detached.summary, &answer)
            .await
    {
        server
            .inner
            .rfid_reconciler
            .abort_detached_resolve(&decision_id);
        return Err(err);
    }

    let Some((spooler, continuation, rfid_job)) = continuation_and_job else {
        if answer.decision == RfidDecision::Void {
            record_operator_void_without_continuation(
                &server.inner.store,
                &server.inner.events_tx,
                &detached.summary,
                &answer.actor_id,
            )?;
        }
        return Ok(());
    };

    let job_actor_id = continuation.job_actor_id.clone();
    let idem_key = continuation.idempotency_key.clone();
    let template_commit_id = Some(continuation.template_commit_id.clone());
    let vars_sha512_hex = continuation.vars_sha512_hex.clone();
    let reprint = ReprintMetadata::from_persisted(continuation.reprint.clone());
    let job_meta = RfidJobMetadata {
        actor_id: job_actor_id.clone(),
        idempotency_key: idem_key.clone(),
        template_commit_id: template_commit_id.clone(),
        vars_sha512_hex: vars_sha512_hex.clone(),
        reprint: continuation.reprint.clone(),
    };
    let edge_node_id = resolve_node_id(server);
    let calibrations = pool_rfid_calibrations(server, &detached.summary.pool_id);
    let ctx = RfidDispatchContext {
        store: &server.inner.store,
        events: &server.inner.events_tx,
        spooler: &spooler,
        job_id: &detached.summary.job_id,
        pool_id: &detached.summary.pool_id,
        edge_node_id: &edge_node_id,
        reconciler: &server.inner.rfid_reconciler,
        calibrations: &calibrations,
        job_meta: &job_meta,
    };

    let dispatched =
        resume_detached_rfid_decision(&ctx, &rfid_job, &detached.summary, continuation, answer)
            .await?;
    if dispatched.awaiting_decision {
        return Ok(());
    }

    let RfidDispatchOutcome {
        report,
        tags: rfid_tags,
        void_count,
        pause_reason,
        ..
    } = dispatched;
    let end = pause_reason.map_or(JobEnd::Completed, JobEnd::Paused);
    let _ = record_burst_ledger_and_telemetry(
        server,
        &spooler,
        &job_actor_id,
        &detached.summary.job_id,
        &detached.summary.pool_id,
        idem_key,
        template_commit_id,
        vars_sha512_hex,
        &report,
        rfid_tags,
        void_count,
        reprint,
        &end,
    )
    .await?;
    Ok(())
}

async fn seal_detached_decision_resolution(
    server: &EdgeServer,
    spooler: Option<&PrinterPoolSpooler>,
    summary: &crate::rfid_reconcile::RfidPendingDecision,
    answer: &RfidOperatorDecision,
) -> Result<(), EdgeError> {
    append_decided_row(&server.inner.store, summary, answer)?;
    if let (Some(spooler), Some(printer_id)) = (spooler, &summary.printer_id) {
        let fresh = spooler.read_rfid_counters(printer_id).await.ok();
        server.inner.rfid_reconciler.resync(printer_id, fresh)?;
    }
    let _ = server
        .inner
        .events_tx
        .send(EdgeEvent::RfidReconciliationResolved {
            decision_id: summary.decision_id.clone(),
            job_id: summary.job_id.clone(),
            pool_id: summary.pool_id.clone(),
            decision: answer.decision,
            actor_id: answer.actor_id.clone(),
        });
    server.inner.rfid_reconciler.finish_detached_resolve(
        &summary.decision_id,
        answer.decision,
        &answer.actor_id,
    )
}

type PreparedDetachedContinuation = (
    Option<PrinterPoolSpooler>,
    Option<(PrinterPoolSpooler, RfidContinuationState, RfidPrintJob)>,
);

async fn prepare_detached_continuation(
    server: &EdgeServer,
    detached: &DetachedPendingDecision,
) -> Result<PreparedDetachedContinuation, EdgeError> {
    let Some(raw_cont) = detached.continuation_json.as_deref() else {
        let spooler = resolve_or_rebuild_spooler(server, &detached.summary.pool_id)
            .await
            .ok();
        return Ok((spooler, None));
    };
    let continuation: RfidContinuationState = serde_json::from_str(raw_cont).map_err(|err| {
        EdgeError::Storage(format!("corrupt RFID continuation state in SQLite: {err}"))
    })?;
    let spooler = resolve_or_rebuild_spooler(server, &detached.summary.pool_id).await?;
    let rfid_job = plan_rfid_job_from_continuation(server, &continuation)?;
    Ok((
        Some(spooler.clone()),
        Some((spooler, continuation, rfid_job)),
    ))
}

fn plan_rfid_job_from_continuation(
    server: &EdgeServer,
    continuation: &RfidContinuationState,
) -> Result<RfidPrintJob, EdgeError> {
    let ir_bytes = server
        .inner
        .store
        .get_template_commit_ir(&continuation.template_commit_id)?
        .ok_or_else(|| {
            EdgeError::NotFound(format!(
                "template commit `{}` not found for RFID continuation",
                continuation.template_commit_id
            ))
        })?;
    let doc = decode_label_document(&ir_bytes)?;
    RfidPrintJob::plan(RfidPlanRequest {
        doc: Some(&doc),
        has_raw_payload: false,
        format: continuation.format,
        dpi: continuation.dpi,
        items: continuation.items.clone(),
        lock_secret: server.inner.config.rfid_lock_secret.as_ref(),
    })?
    .ok_or_else(|| {
        EdgeError::Conflict(format!(
            "template commit `{}` no longer configures RFID encoding",
            continuation.template_commit_id
        ))
    })
}

/// Validated inputs gathered before claiming and resuming a paused RFID job.
struct ValidatedPausedRfidResume {
    paused_summary: crate::rfid::PausedRfidJobSummary,
    serials_released: bool,
    continuation: RfidContinuationState,
    spooler: PrinterPoolSpooler,
    calibrations: BTreeMap<String, PrinterRfidCalibration>,
    selected_printer_id: String,
    rfid_job: RfidPrintJob,
}

async fn validate_paused_rfid_resume(
    server: &EdgeServer,
    job_id: &str,
) -> Result<ValidatedPausedRfidResume, EdgeError> {
    server.inner.config.leadership_gate.require_leader()?;
    let Some(existing_job) = server.inner.store.get_print_job(job_id)? else {
        return Err(EdgeError::NotFound(format!(
            "print job `{job_id}` not found"
        )));
    };
    if existing_job.status != "PAUSED" {
        return Err(EdgeError::Conflict(format!(
            "print job `{job_id}` is in state `{}` and cannot be resumed (must be PAUSED)",
            existing_job.status
        )));
    }
    let Some((paused_summary, serials_released, raw_continuation)) = server
        .inner
        .store
        .get_paused_rfid_job_with_continuation(job_id)?
    else {
        return Err(EdgeError::Conflict(format!(
            "print job `{job_id}` has no resumable RFID continuation state"
        )));
    };
    let continuation: RfidContinuationState =
        serde_json::from_str(&raw_continuation).map_err(|err| {
            EdgeError::Storage(format!("corrupt paused RFID continuation in SQLite: {err}"))
        })?;
    let pool_id = &paused_summary.pool_id;
    let spooler = resolve_or_rebuild_spooler(server, pool_id).await?;
    let calibrations = pool_rfid_calibrations(server, pool_id);
    let snapshots = spooler.snapshots().await;
    let selected_printer_id = snapshots
        .iter()
        .find_map(|snap| {
            let is_rfid = calibrations
                .get(&snap.id)
                .is_some_and(|cal| cal.rfid_capable);
            (matches!(snap.health, PrinterHealth::Online) && is_rfid).then(|| snap.id.clone())
        })
        .ok_or_else(|| {
            EdgeError::Conflict(format!(
                "no RFID-capable printer is online in pool `{pool_id}`"
            ))
        })?;
    let rfid_job = plan_rfid_job_from_continuation(server, &continuation)?;
    Ok(ValidatedPausedRfidResume {
        paused_summary,
        serials_released,
        continuation,
        spooler,
        calibrations,
        selected_printer_id,
        rfid_job,
    })
}

async fn append_rfid_resumed_ledger_event(
    server: &EdgeServer,
    job_id: &str,
    pool_id: &str,
    actor_id: &str,
    selected_printer_id: &str,
    plan: &crate::rfid_dispatch::ResumedRfidPlan,
) -> Result<(), EdgeError> {
    let mut resume_payload = BTreeMap::new();
    resume_payload.insert("pool_id".to_owned(), CborValue::Text(pool_id.to_owned()));
    resume_payload.insert(
        "resumed_from_sequence".to_owned(),
        CborValue::Unsigned(plan.resumed_from_sequence),
    );
    resume_payload.insert(
        "remaining_labels".to_owned(),
        CborValue::Unsigned(plan.remaining_labels),
    );
    resume_payload.insert(
        "printer_id".to_owned(),
        CborValue::Text(selected_printer_id.to_owned()),
    );
    if let Some(sscc) = &plan.resumed_from_sscc {
        resume_payload.insert(
            "resumed_from_sscc".to_owned(),
            CborValue::Text(sscc.clone()),
        );
    }
    let resume_ledger_input = LedgerEventInput {
        event_id: generate_id("evt")?,
        event_type: PRINT_RESUMED_EVENT_TYPE.to_owned(),
        job_id: Some(job_id.to_owned()),
        actor_id: actor_id.to_owned(),
        payload: resume_payload,
    };
    server
        .append_ledger_event(resume_ledger_input, None)
        .await
        .map(drop)
}

fn rollback_failed_rfid_resume(
    server: &EdgeServer,
    job_id: &str,
    paused_summary: &crate::rfid::PausedRfidJobSummary,
    serials_released: bool,
    reservation: Option<&crate::rfid::SerialReservation>,
) {
    if serials_released && let Some(res) = reservation {
        let confirmed = usize::try_from(paused_summary.confirmed_count).unwrap_or(0);
        let _ = res.release_unused(&server.inner.store, confirmed);
    }
    let printed_u32 = u32::try_from(paused_summary.confirmed_count).unwrap_or(u32::MAX);
    let _ = server
        .inner
        .store
        .pause_print_job(job_id, &paused_summary.pause_reason, printed_u32);
}

async fn finalize_resumed_rfid_outcome(
    server: &EdgeServer,
    spooler: &PrinterPoolSpooler,
    job_id: &str,
    pool_id: &str,
    job_meta: RfidJobMetadata,
    dispatched: RfidDispatchOutcome,
) -> Result<PrintJobResponse, EdgeError> {
    if dispatched.awaiting_decision {
        let _ = server.inner.store.delete_paused_rfid_job(job_id);
        return Err(EdgeError::ServiceUnavailable(
            "edge server shutting down while RFID reconciliation decision is pending".to_owned(),
        ));
    }

    let RfidDispatchOutcome {
        mut report,
        tags: rfid_tags,
        void_count,
        rfid_failovers,
        pause_reason,
        awaiting_decision: _,
    } = dispatched;
    let end = pause_reason.map_or(JobEnd::Completed, JobEnd::Paused);
    if matches!(end, JobEnd::Completed) {
        server.inner.store.delete_paused_rfid_job(job_id)?;
    }
    let reprint = ReprintMetadata::from_persisted(job_meta.reprint);
    let ledger_ref = record_burst_ledger_and_telemetry(
        server,
        spooler,
        &job_meta.actor_id,
        job_id,
        pool_id,
        job_meta.idempotency_key,
        job_meta.template_commit_id,
        job_meta.vars_sha512_hex,
        &report,
        rfid_tags,
        void_count,
        reprint,
        &end,
    )
    .await?;
    if let JobEnd::Paused(reason) = end {
        return Err(EdgeError::Conflict(reason));
    }
    report.failovers.extend(rfid_failovers);

    Ok(PrintJobResponse {
        job_id: job_id.to_owned(),
        status: "COMPLETED".to_owned(),
        deduplicated: false,
        total_labels: verified_label_count(&report, void_count),
        void_count,
        printed_by_printer: report.printed_by_printer,
        failovers: report.failovers,
        wear_alerts: report.wear_alerts,
        ledger_ref: Some(ledger_ref),
    })
}

/// Resumes a `PAUSED` RFID print job from its next unallocated SSCC.
///
/// Validates leadership, `PAUSED` state, persisted RFID continuation, and online
/// RFID-capable printer availability before mutating state or dispatching labels.
/// Appends a `PRINT_RESUMED` audit entry carrying `actor_id` and the resumed
/// sequence/SSCC boundary to `print_ledger` before printing.
///
/// # Errors
///
/// Returns [`EdgeError::NotFound`] if `job_id` does not exist, [`EdgeError::Conflict`]
/// if the job is not `PAUSED`, lacks RFID continuation state, or has no online
/// RFID-capable printer in its pool, or another [`EdgeError`] on dispatch/storage failure.
pub(crate) async fn resume_paused_rfid_job_impl(
    server: &EdgeServer,
    job_id: &str,
    actor_id: &str,
) -> Result<PrintJobResponse, EdgeError> {
    let ValidatedPausedRfidResume {
        paused_summary,
        serials_released,
        continuation,
        spooler,
        calibrations,
        selected_printer_id,
        rfid_job,
    } = validate_paused_rfid_resume(server, job_id).await?;
    let pool_id = paused_summary.pool_id.clone();

    // Atomically transition PAUSED -> DISPATCHING before any serial allocation or ledger write.
    server.inner.store.claim_paused_print_job(job_id)?;

    let edge_node_id = resolve_node_id(server);
    let plan = match prepare_resumed_rfid_plan(
        &server.inner.store,
        &edge_node_id,
        &rfid_job,
        &continuation,
        serials_released,
    ) {
        Ok(plan) => plan,
        Err(err) => {
            rollback_failed_rfid_resume(server, job_id, &paused_summary, false, None);
            return Err(err);
        }
    };

    if let Err(err) = append_rfid_resumed_ledger_event(
        server,
        job_id,
        &pool_id,
        actor_id,
        &selected_printer_id,
        &plan,
    )
    .await
    {
        rollback_failed_rfid_resume(
            server,
            job_id,
            &paused_summary,
            serials_released,
            Some(&plan.reservation),
        );
        return Err(err);
    }

    let _ = server.inner.events_tx.send(EdgeEvent::RfidResumed {
        job_id: job_id.to_owned(),
        pool_id: pool_id.clone(),
        actor_id: actor_id.to_owned(),
        resumed_from_sequence: plan.resumed_from_sequence,
        sscc: plan.resumed_from_sscc.clone(),
    });

    let job_meta = RfidJobMetadata {
        actor_id: continuation.job_actor_id.clone(),
        idempotency_key: continuation.idempotency_key.clone(),
        template_commit_id: Some(continuation.template_commit_id.clone()),
        vars_sha512_hex: continuation.vars_sha512_hex.clone(),
        reprint: continuation.reprint.clone(),
    };
    let ctx = RfidDispatchContext {
        store: &server.inner.store,
        events: &server.inner.events_tx,
        spooler: &spooler,
        job_id,
        pool_id: &pool_id,
        edge_node_id: &edge_node_id,
        reconciler: &server.inner.rfid_reconciler,
        calibrations: &calibrations,
        job_meta: &job_meta,
    };

    let dispatched =
        match dispatch_resumed_rfid_job(&ctx, &rfid_job, continuation, &plan.reservation).await {
            Ok(dispatched) => dispatched,
            Err(failed) => {
                if failed.progress_persisted {
                    let printed_u32 = u32::try_from(failed.confirmed_count).unwrap_or(u32::MAX);
                    let _ = server.inner.store.pause_print_job(
                        job_id,
                        &failed.error.to_string(),
                        printed_u32,
                    );
                } else {
                    rollback_failed_rfid_resume(
                        server,
                        job_id,
                        &paused_summary,
                        serials_released,
                        Some(&plan.reservation),
                    );
                }
                return Err(failed.error);
            }
        };
    finalize_resumed_rfid_outcome(server, &spooler, job_id, &pool_id, job_meta, dispatched).await
}

async fn resolve_or_rebuild_spooler(
    server: &EdgeServer,
    pool_id: &str,
) -> Result<PrinterPoolSpooler, EdgeError> {
    if let Some(sp) = server.inner.spoolers.read().await.get(pool_id).cloned() {
        return Ok(sp);
    }
    server.rebuild_pool_spooler(pool_id).await?;
    server
        .inner
        .spoolers
        .read()
        .await
        .get(pool_id)
        .cloned()
        .ok_or_else(|| {
            EdgeError::NotFound(format!(
                "printer pool `{pool_id}` has no registered printers"
            ))
        })
}

/// Marks a reserved job failed, through the replicated write port when one is set.
async fn mark_print_job_failed(server: &EdgeServer, idem_key: &str, job_id: &str, err: &EdgeError) {
    if let Some(port) = &server.inner.config.replicated_write_port {
        let _ = port.fail_print_job(idem_key, &err.to_string()).await;
    } else {
        let _ = server.inner.store.fail_print_job(job_id, &err.to_string());
    }
}

#[expect(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "internal print pipeline coordinates idempotency, spooling, RFID reconciliation, and ledger commit"
)]
async fn dispatch_reserved_print_with_source(
    server: &EdgeServer,
    actor_id: &str,
    source: &str,
    idem_key: String,
    payload_hash: [u8; 32],
    vars_sha512_hex: String,
    template_commit_id: Option<String>,
    pool_id: String,
    quantity: u32,
    labels: JobLabels,
    reprint: ReprintMetadata,
    variables: &serde_json::Value,
) -> Result<(StatusCode, PrintJobResponse), EdgeError> {
    let spooler = resolve_or_rebuild_spooler(server, &pool_id).await?;

    let reserve_input = ReservePrintJobInput {
        idempotency_key: idem_key.clone(),
        payload_hash,
        template_commit_id: template_commit_id.clone(),
        pool_id: pool_id.clone(),
        quantity,
        source: source.to_owned(),
    };
    let reservation = if let Some(port) = &server.inner.config.replicated_write_port {
        port.reserve_print_job(reserve_input).await?
    } else {
        server.inner.store.reserve_print_job(reserve_input)?
    };

    let job = match reservation {
        IdempotencyReservation::Replay(existing) => {
            return Ok((
                StatusCode::OK,
                PrintJobResponse {
                    job_id: existing.id,
                    status: existing.status,
                    deduplicated: true,
                    total_labels: usize::try_from(existing.printed_count).unwrap_or(0),
                    void_count: existing.void_count,
                    printed_by_printer: BTreeMap::new(),
                    failovers: Vec::new(),
                    wear_alerts: Vec::new(),
                    ledger_ref: existing.ledger_ref,
                },
            ));
        }
        IdempotencyReservation::Conflict { existing_job_id } => {
            return Err(EdgeError::Conflict(format!(
                "Idempotency-Key `{idem_key}` already bound to job `{existing_job_id}` with a different payload"
            )));
        }
        IdempotencyReservation::Created(created) => created,
    };

    let flight = FlightCapture {
        job_id: &job.id,
        pool_id: &pool_id,
        template_commit_id: template_commit_id.as_deref(),
        variables,
        sample: LabelSample::of(&labels),
    };
    let job_meta = RfidJobMetadata {
        actor_id: actor_id.to_owned(),
        idempotency_key: idem_key.clone(),
        template_commit_id: template_commit_id.clone(),
        vars_sha512_hex: vars_sha512_hex.clone(),
        reprint: reprint.to_persisted(),
    };
    let dispatched =
        match dispatch_job_labels(server, &spooler, &job.id, &pool_id, labels, &job_meta).await {
            Ok(dispatched) => dispatched,
            Err(err) => {
                capture_flight_frame(server, &flight, None, Some(&err));
                mark_print_job_failed(server, &idem_key, &job.id, &err).await;
                return Err(err);
            }
        };
    if dispatched.awaiting_decision {
        return Err(EdgeError::ServiceUnavailable(
            "edge server shutting down while RFID reconciliation decision is pending".to_owned(),
        ));
    }
    let RfidDispatchOutcome {
        mut report,
        tags: rfid_tags,
        void_count,
        rfid_failovers,
        pause_reason,
        awaiting_decision: _,
    } = dispatched;
    capture_flight_frame(server, &flight, Some(&report), None);
    // No RFID backup left: the job pauses, and the tags it verified are sealed.
    let end = pause_reason.map_or(JobEnd::Completed, JobEnd::Paused);
    let ledger_ref = record_burst_ledger_and_telemetry(
        server,
        &spooler,
        actor_id,
        &job.id,
        &pool_id,
        idem_key,
        template_commit_id,
        vars_sha512_hex,
        &report,
        rfid_tags,
        void_count,
        reprint,
        &end,
    )
    .await?;
    if let JobEnd::Paused(reason) = end {
        return Err(EdgeError::Conflict(reason));
    }
    // RFID failovers were sealed in the ledger as they happened; only report them.
    report.failovers.extend(rfid_failovers);

    Ok((
        StatusCode::CREATED,
        PrintJobResponse {
            job_id: job.id,
            status: "COMPLETED".to_owned(),
            deduplicated: false,
            total_labels: verified_label_count(&report, void_count),
            void_count,
            printed_by_printer: report.printed_by_printer,
            failovers: report.failovers,
            wear_alerts: report.wear_alerts,
            ledger_ref: Some(ledger_ref),
        },
    ))
}

/// Thermal payload sampled from a job before dispatch consumes its labels.
struct LabelSample {
    payload: Vec<u8>,
    format: PayloadFormat,
}

impl LabelSample {
    /// Keeps the first compiled label; RFID labels compile later, so only the format is known.
    fn of(labels: &JobLabels) -> Option<Self> {
        match labels {
            JobLabels::Ready(units) => units.first().map(|unit| Self {
                payload: unit.payload.clone(),
                format: unit.format,
            }),
            JobLabels::Rfid(job) => Some(Self {
                payload: Vec::new(),
                format: job.format(),
            }),
        }
    }
}

/// Print transaction context a Flight Recorder frame is built from.
struct FlightCapture<'a> {
    job_id: &'a str,
    pool_id: &'a str,
    template_commit_id: Option<&'a str>,
    variables: &'a serde_json::Value,
    sample: Option<LabelSample>,
}

/// Status flags a canonical `~HS` fault name implies; counters stay unknown (zero).
fn status_from_fault(reason: &str) -> Option<zetik_assist::PrinterStatusSnapshot> {
    let mut status = zetik_assist::PrinterStatusSnapshot::default();
    match reason {
        "ribbon_out" => status.ribbon_out = true,
        "paper_out" => status.paper_out = true,
        "head_open" => status.head_open = true,
        "paused" => status.paused = true,
        "buffer_full" => status.buffer_full = true,
        _ => return None,
    }
    Some(status)
}

/// Records one Flight Recorder frame for a dispatched job; failures only log.
///
/// The frame names the printer that printed most labels (the pool primary when
/// none printed), the template IR, the ERP variables, the first label payload,
/// and the last failover or dispatch error as the fault.
fn capture_flight_frame(
    server: &EdgeServer,
    flight: &FlightCapture<'_>,
    report: Option<&zetik_spool::BurstReport>,
    error: Option<&EdgeError>,
) {
    let endpoints = server
        .inner
        .store
        .list_printer_endpoints(Some(flight.pool_id))
        .unwrap_or_default();
    let busiest = report.and_then(|r| {
        r.printed_by_printer
            .iter()
            .max_by_key(|(_, count)| **count)
            .map(|(id, _)| id.clone())
    });
    let endpoint = busiest
        .as_deref()
        .and_then(|id| endpoints.iter().find(|ep| ep.id == id))
        .or_else(|| endpoints.iter().find(|ep| ep.role == PoolRole::Primary))
        .or_else(|| endpoints.first());
    let protocol = flight
        .sample
        .as_ref()
        .and_then(|sample| serde_json::to_value(sample.format).ok())
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default();
    let printer = zetik_assist::PrinterProfile {
        printer_id: endpoint
            .map(|ep| ep.id.clone())
            .or(busiest)
            .unwrap_or_else(|| flight.pool_id.to_owned()),
        host: endpoint.map(|ep| ep.host.clone()),
        protocol,
        dpi: endpoint.map_or(203, |ep| ep.dpi),
    };

    let mut fault_kind = None;
    let mut status = None;
    let mut fault_metadata = BTreeMap::new();
    if let Some(failover) = report.and_then(|r| r.failovers.last()) {
        status = status_from_fault(&failover.reason);
        fault_kind = Some(failover.reason.clone());
        fault_metadata.insert(
            "from_printer_id".to_owned(),
            failover.from_printer_id.clone(),
        );
        fault_metadata.insert("to_printer_id".to_owned(), failover.to_printer_id.clone());
        fault_metadata.insert("at_sequence".to_owned(), failover.at_sequence.to_string());
    }
    if let Some(err) = error {
        fault_kind.get_or_insert_with(|| "dispatch_failed".to_owned());
        fault_metadata.insert("error".to_owned(), err.to_string());
    }

    let template_ir_json = flight.template_commit_id.and_then(|cid| {
        let bytes = server.inner.store.get_template_commit_ir(cid).ok()??;
        decode_label_document(&bytes).ok()?.to_canonical_json().ok()
    });
    let frame = zetik_assist::FlightRecorderFrame {
        recorded_at_utc: crate::clock::format_unix_ms_rfc3339(server.now_unix_ms()),
        job_id: Some(flight.job_id.to_owned()),
        template_commit_id: flight.template_commit_id.map(str::to_owned),
        template_ir_json,
        variables_json: serde_json::to_string(flight.variables).ok(),
        printer,
        payload: flight
            .sample
            .as_ref()
            .map(|sample| sample.payload.clone())
            .unwrap_or_default(),
        status,
        fault_kind,
        fault_metadata,
    };
    if let Err(err) = server.inner.store.record_flight_frame(&frame) {
        event!(
            Level::WARN,
            job_id = flight.job_id,
            error = %err,
            "flight recorder frame was not recorded"
        );
    }
}

async fn record_spool_alerts_to_ledger(
    server: &EdgeServer,
    job_id: &str,
    idem_key: &str,
    pool_id: &str,
    report: &zetik_spool::BurstReport,
) -> Result<(), EdgeError> {
    for fo in &report.failovers {
        let mut fo_payload = BTreeMap::new();
        fo_payload.insert("pool_id".to_owned(), CborValue::Text(pool_id.to_owned()));
        fo_payload.insert(
            "from_printer_id".to_owned(),
            CborValue::Text(fo.from_printer_id.clone()),
        );
        fo_payload.insert(
            "to_printer_id".to_owned(),
            CborValue::Text(fo.to_printer_id.clone()),
        );
        fo_payload.insert("reason".to_owned(), CborValue::Text(fo.reason.clone()));
        fo_payload.insert(
            "at_sequence".to_owned(),
            CborValue::Unsigned(fo.at_sequence),
        );
        fo_payload.insert(
            "failover_latency_ms".to_owned(),
            CborValue::Unsigned(fo.failover_latency_ms),
        );
        let input = LedgerEventInput {
            event_id: generate_id("evt")?,
            event_type: "FAILOVER_TRIGGERED".to_owned(),
            job_id: Some(job_id.to_owned()),
            actor_id: "system:zetik-spool".to_owned(),
            payload: fo_payload,
        };
        if let Some(port) = &server.inner.config.replicated_write_port {
            let _ = port
                .append_ledger_event(input, Some(idem_key.to_owned()))
                .await?;
        } else {
            let _ = server.inner.store.append_ledger_event(input)?;
        }
    }

    for alert in &report.wear_alerts {
        let mut w_payload = BTreeMap::new();
        w_payload.insert("pool_id".to_owned(), CborValue::Text(pool_id.to_owned()));
        w_payload.insert(
            "printer_id".to_owned(),
            CborValue::Text(alert.printer_id.clone()),
        );
        w_payload.insert(
            "head_odometer_mm".to_owned(),
            CborValue::Integer(alert.head_odometer_mm),
        );
        w_payload.insert(
            "head_limit_mm".to_owned(),
            CborValue::Integer(alert.head_limit_mm),
        );
        let input = LedgerEventInput {
            event_id: generate_id("evt")?,
            event_type: "PRINTHEAD_WEAR_ALERT".to_owned(),
            job_id: Some(job_id.to_owned()),
            actor_id: "system:zetik-spool".to_owned(),
            payload: w_payload,
        };
        if let Some(port) = &server.inner.config.replicated_write_port {
            let _ = port
                .append_ledger_event(input, Some(idem_key.to_owned()))
                .await?;
        } else {
            let _ = server.inner.store.append_ledger_event(input)?;
        }
    }
    Ok(())
}

/// Adds the station, reprint, approval and scale fields to a print payload.
fn insert_reprint_metadata(payload: &mut BTreeMap<String, CborValue>, reprint: ReprintMetadata) {
    let texts = [
        ("station_id", reprint.station_id),
        ("original_job_id", reprint.original_job_id),
        ("reprint_reason", reprint.reason),
        ("reprint_note", reprint.note),
        ("reprint_operator", reprint.operator),
        ("approver_operator", reprint.approver),
    ];
    for (key, value) in texts {
        if let Some(value) = value {
            payload.insert(key.to_owned(), CborValue::Text(value));
        }
    }
    if let Some(scale) = reprint.scale {
        payload.insert("scale_id".to_owned(), CborValue::Text(scale.scale_id));
        payload.insert("weight_mg".to_owned(), CborValue::Integer(scale.weight_mg));
        payload.insert("tare_mg".to_owned(), CborValue::Integer(scale.tare_mg));
    }
}

/// How a dispatched job ends once its labels have printed.
enum JobEnd {
    /// Every label printed; the job completes.
    Completed,
    /// The job paused mid-run for this reason; its verified labels stay sealed.
    Paused(String),
}

/// Moves the job to `COMPLETED` or `PAUSED` with its verified label count.
async fn end_print_job(
    server: &EdgeServer,
    job_id: &str,
    idem_key: &str,
    primary_printer: Option<&str>,
    printed: u32,
    end: &JobEnd,
) -> Result<(), EdgeError> {
    match end {
        JobEnd::Completed => {
            if let Some(port) = &server.inner.config.replicated_write_port {
                port.complete_print_job(idem_key, primary_printer, printed)
                    .await
            } else {
                server
                    .inner
                    .store
                    .complete_print_job(job_id, primary_printer, printed)
            }
        }
        JobEnd::Paused(reason) => {
            // The verified tags must still reach the ledger, so a failed status
            // update is logged rather than returned.
            if let Err(err) = server.inner.store.pause_print_job(job_id, reason, printed) {
                event!(Level::WARN, job_id = %job_id, error = %err, "failed to mark print job paused");
            }
            Ok(())
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal post-burst helper writes telemetry, job completion, and ledger entry"
)]
async fn record_burst_ledger_and_telemetry(
    server: &EdgeServer,
    spooler: &PrinterPoolSpooler,
    actor_id: &str,
    job_id: &str,
    pool_id: &str,
    idem_key: String,
    template_commit_id: Option<String>,
    vars_sha512_hex: String,
    report: &zetik_spool::BurstReport,
    rfid_tags: Vec<RfidTagRecord>,
    void_count: u32,
    reprint: ReprintMetadata,
    end: &JobEnd,
) -> Result<String, EdgeError> {
    let printed_labels = verified_label_count(report, void_count);
    record_spool_alerts_to_ledger(server, job_id, &idem_key, pool_id, report).await?;

    let snapshots = spooler.snapshots().await;
    for snap in &snapshots {
        let status_str = match snap.health {
            PrinterHealth::Online => "ONLINE",
            PrinterHealth::Faulted { .. } => "FAULT",
        };
        server
            .inner
            .store
            .update_printer_telemetry(&snap.id, snap.total_um, status_str)?;
        let _ = server
            .inner
            .events_tx
            .send(EdgeEvent::OdometerUpdated(OdometerEvent {
                pool_id: pool_id.to_owned(),
                printer_id: snap.id.clone(),
                head_odometer_mm: snap.head_odometer_mm,
                total_um: snap.total_um,
                head_limit_mm: snap.head_limit_mm,
            }));
    }

    let primary_printer = report.printed_by_printer.keys().next().map(String::as_str);
    let printed_u32 = u32::try_from(printed_labels).unwrap_or(u32::MAX);
    end_print_job(server, job_id, &idem_key, primary_printer, printed_u32, end).await?;

    let mut print_payload = BTreeMap::new();
    print_payload.insert("pool_id".to_owned(), CborValue::Text(pool_id.to_owned()));
    print_payload.insert(
        "idempotency_key".to_owned(),
        CborValue::Text(idem_key.clone()),
    );
    if let Some(cid) = template_commit_id {
        print_payload.insert("commit_id".to_owned(), CborValue::Text(cid));
    }
    print_payload.insert(
        "variables_sha512".to_owned(),
        CborValue::Text(vars_sha512_hex),
    );
    print_payload.insert(
        "printed_count".to_owned(),
        CborValue::Unsigned(u64::try_from(printed_labels).unwrap_or(0)),
    );
    if void_count > 0 {
        print_payload.insert(
            "void_count".to_owned(),
            CborValue::Unsigned(u64::from(void_count)),
        );
    }
    let event_type = match end {
        JobEnd::Completed => reprint.event_type.unwrap_or("PRINT_COMPLETED"),
        JobEnd::Paused(reason) => {
            print_payload.insert("reason".to_owned(), CborValue::Text(reason.clone()));
            PRINT_PAUSED_EVENT_TYPE
        }
    }
    .to_owned();
    insert_reprint_metadata(&mut print_payload, reprint);
    if !rfid_tags.is_empty() {
        print_payload.insert(
            "rfid".to_owned(),
            CborValue::Array(rfid_tags.iter().map(RfidTagRecord::to_cbor).collect()),
        );
    }
    let ledger_input = LedgerEventInput {
        event_id: generate_id("evt")?,
        event_type,
        job_id: Some(job_id.to_owned()),
        actor_id: actor_id.to_owned(),
        payload: print_payload,
    };
    let ledger_ref = if let Some(port) = &server.inner.config.replicated_write_port {
        let receipt = port
            .append_ledger_event(ledger_input, Some(idem_key))
            .await?;
        format!("sha512:{}", receipt.entry_hash_hex)
    } else {
        let entry = server.inner.store.append_ledger_event(ledger_input)?;
        format!("sha512:{}", encode_hex(entry.entry_hash.as_bytes()))
    };

    if matches!(end, JobEnd::Completed) {
        let _ = server.inner.events_tx.send(EdgeEvent::JobCompleted {
            job_id: job_id.to_owned(),
            pool_id: pool_id.to_owned(),
            total_labels: printed_labels,
            rfid: rfid_tags,
            void_count,
        });
    }
    let _ = server.inner.events_tx.send(EdgeEvent::PoolState {
        pools: vec![PoolStateEvent {
            pool_id: pool_id.to_owned(),
            printers: snapshots,
        }],
    });
    Ok(ledger_ref)
}

async fn get_job_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(job_id): Path<String>,
) -> ApiResult<Json<PrintJobRecord>> {
    let principal = server.authenticate(&headers)?;
    if !principal.scope.allows(ApiKeyScope::Print)
        && !principal.scope.allows(ApiKeyScope::Supervise)
    {
        return Err(EdgeError::Forbidden("insufficient scope to read print job".to_owned()).into());
    }
    let Some(job) = server.inner.store.get_print_job(&job_id)? else {
        return Err(EdgeError::NotFound(format!("print job `{job_id}` not found")).into());
    };
    Ok(Json(job))
}

async fn cancel_job_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(job_id): Path<String>,
) -> ApiResult<Json<PrintJobRecord>> {
    server.inner.config.leadership_gate.require_leader()?;
    let principal = server.authenticate(&headers)?;
    if !principal.scope.allows(ApiKeyScope::Print) && !principal.scope.allows(ApiKeyScope::Admin) {
        return Err(
            EdgeError::Forbidden("insufficient scope to cancel print job".to_owned()).into(),
        );
    }
    let Some(job) = server.inner.store.cancel_print_job(&job_id)? else {
        return Err(EdgeError::NotFound(format!("print job `{job_id}` not found")).into());
    };
    Ok(Json(job))
}

/// JSON response returned by `GET /api/v1/ledger/verify`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerVerifyResponse {
    /// `true` when every `SHA-512` link and composite PQC seal verified cleanly.
    pub valid: bool,
    /// Total number of verified entries in `print_ledger`.
    pub total_entries: u64,
    /// Number of entries carrying verified composite PQC seals.
    pub sealed_entries: u64,
    /// Sequence number of the last entry (`0` when empty).
    pub last_seq_no: u64,
    /// Lowercase hex `SHA-512` digest of the final entry.
    pub last_entry_hash: String,
    /// Sequence number of the most recent verified PQC seal.
    pub last_sealed_seq_no: Option<u64>,
}

async fn verify_ledger_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<LedgerVerifyResponse>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Supervise)?;
    let vk = server.inner.store.verifying_key();
    let report = server.inner.store.verify_ledger(Some(&vk))?;
    Ok(Json(LedgerVerifyResponse {
        valid: true,
        total_entries: report.total_entries,
        sealed_entries: report.sealed_entries,
        last_seq_no: report.last_seq_no,
        last_entry_hash: encode_hex(report.last_entry_hash.as_bytes()),
        last_sealed_seq_no: report.last_sealed_seq_no,
    }))
}

#[derive(Debug, Deserialize)]
struct LedgerQuery {
    #[serde(default = "default_from_seq")]
    from_seq: u64,
    #[serde(default = "default_limit")]
    limit: usize,
}

const fn default_from_seq() -> u64 {
    1
}

const fn default_limit() -> usize {
    100
}

/// JSON representation of one committed `print_ledger` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerEntryView {
    /// Strictly monotonic sequence number.
    pub seq_no: u64,
    /// Globally unique event identifier.
    pub event_id: String,
    /// Canonical event type name.
    pub event_type: String,
    /// UTC RFC 3339 timestamp.
    pub occurred_at: String,
    /// Optional associated print job identifier.
    pub job_id: Option<String>,
    /// Actor identifier recorded on the row.
    pub actor_id: String,
    /// Lowercase hex `SHA-512` entry hash.
    pub entry_hash: String,
    /// `true` when this entry carries a composite PQC seal.
    pub sealed: bool,
    /// Optional original job identifier for `LABEL_REPRINTED` entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_job_id: Option<String>,
    /// Optional controlled reprint justification recorded in the CBOR payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reprint_reason: Option<String>,
    /// Optional controlled reprint free-text note recorded in the CBOR payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reprint_note: Option<String>,
    /// Optional controlled reprint operator recorded in the CBOR payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reprint_operator: Option<String>,
    /// Optional supervisor approver identifier for overridden reprints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approver_operator: Option<String>,
    /// Optional scale identifier sealed for scale-driven prints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_id: Option<String>,
    /// Optional net weight in integer milligrams sealed for scale-driven prints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_mg: Option<i64>,
    /// Optional tare weight in integer milligrams sealed for scale-driven prints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tare_mg: Option<i64>,
}

struct ExtractedLedgerFields {
    original_job_id: Option<String>,
    reprint_reason: Option<String>,
    reprint_note: Option<String>,
    reprint_operator: Option<String>,
    approver_operator: Option<String>,
    scale_id: Option<String>,
    weight_mg: Option<i64>,
    tare_mg: Option<i64>,
}

fn cbor_as_i64(val: &CborValue) -> Option<i64> {
    match val {
        CborValue::Integer(n) => Some(*n),
        CborValue::Unsigned(u) => i64::try_from(*u).ok(),
        _ => None,
    }
}

fn extract_ledger_payload_fields(payload_cbor: &[u8]) -> ExtractedLedgerFields {
    let Ok(CborValue::Map(map)) = decode_deterministic_cbor(payload_cbor) else {
        return ExtractedLedgerFields {
            original_job_id: None,
            reprint_reason: None,
            reprint_note: None,
            reprint_operator: None,
            approver_operator: None,
            scale_id: None,
            weight_mg: None,
            tare_mg: None,
        };
    };
    let get_text = |key: &str| match map.get(key) {
        Some(CborValue::Text(s)) => Some(s.clone()),
        _ => None,
    };
    ExtractedLedgerFields {
        original_job_id: get_text("original_job_id"),
        reprint_reason: get_text("reprint_reason"),
        reprint_note: get_text("reprint_note"),
        reprint_operator: get_text("reprint_operator"),
        approver_operator: get_text("approver_operator"),
        scale_id: get_text("scale_id"),
        weight_mg: map.get("weight_mg").and_then(cbor_as_i64),
        tare_mg: map.get("tare_mg").and_then(cbor_as_i64),
    }
}

async fn list_ledger_entries_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Query(query): Query<LedgerQuery>,
) -> ApiResult<Json<Vec<LedgerEntryView>>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Supervise)?;
    let bounded_limit = query.limit.clamp(1, 1_000);
    let entries = server
        .inner
        .store
        .read_ledger_entries(query.from_seq, bounded_limit)?;
    let views = entries
        .into_iter()
        .map(|e| {
            let fields = extract_ledger_payload_fields(&e.payload_cbor);
            LedgerEntryView {
                seq_no: e.seq_no,
                event_id: e.event_id,
                event_type: e.event_type,
                occurred_at: e.occurred_at,
                job_id: e.job_id,
                actor_id: e.actor_id,
                entry_hash: encode_hex(e.entry_hash.as_bytes()),
                sealed: e.seal.is_some(),
                original_job_id: fields.original_job_id,
                reprint_reason: fields.reprint_reason,
                reprint_note: fields.reprint_note,
                reprint_operator: fields.reprint_operator,
                approver_operator: fields.approver_operator,
                scale_id: fields.scale_id,
                weight_mg: fields.weight_mg,
                tare_mg: fields.tare_mg,
            }
        })
        .collect();
    Ok(Json(views))
}

#[derive(Debug, Serialize)]
struct SealLedgerResponse {
    sealed: bool,
    seq_no: Option<u64>,
}

async fn seal_ledger_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<SealLedgerResponse>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let sealed = server.inner.store.seal_ledger(SealReason::Manual)?;
    Ok(Json(SealLedgerResponse {
        sealed: sealed.is_some(),
        seq_no: sealed.map(|e| e.seq_no),
    }))
}

async fn start_assist_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<AssistStartRequest>,
) -> ApiResult<(StatusCode, Json<AssistStartResponse>)> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    if req.level == AssistLevel::Level3.as_str() {
        server.require_capability(
            EdgeCapability::TeleMaintenanceLevel3,
            "Level-3 tele-maintenance sessions",
        )?;
    }

    let runtime_cfg = server.inner.config.assist.as_ref().ok_or_else(|| {
        EdgeError::InvalidConfig(
            "zetik-assist runtime is not configured on this edge node".to_owned(),
        )
    })?;

    let mut guard = server.inner.active_assist.lock().await;
    if guard.is_some() {
        return Err(
            EdgeError::Conflict("an active assist session is already running".to_owned()).into(),
        );
    }

    let (active, response) = start_session(
        &server.inner.store,
        server.inner.clock.as_ref(),
        runtime_cfg,
        server.inner.spoolers.clone(),
        &server.inner.events_tx,
        req,
    )
    .await?;

    *guard = Some(active);
    Ok((StatusCode::CREATED, Json(response)))
}

async fn extend_assist_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Option<Json<AssistExtendRequest>>,
) -> ApiResult<Json<AssistExtendResponse>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;

    let req = body.map(|Json(v)| v).unwrap_or_default();
    let mut guard = server.inner.active_assist.lock().await;
    let active = guard
        .as_mut()
        .ok_or_else(|| EdgeError::NotFound("no active assist session".to_owned()))?;

    let response = extend_session(active, &server.inner.events_tx, &req).await?;
    Ok(Json(response))
}

async fn kill_assist_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    body: Option<Json<AssistKillRequest>>,
) -> ApiResult<Json<AssistKillResponse>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;

    let _req = body.map(|Json(v)| v).unwrap_or_default();
    let response = server
        .kill_assist_session(&principal.actor_id, TerminationReason::KillSwitch)
        .await?;
    Ok(Json(response))
}

async fn status_assist_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<AssistStatusResponse>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;

    let guard = server.inner.active_assist.lock().await;
    let response = match guard.as_ref() {
        Some(active) => AssistStatusResponse {
            active: true,
            session_id: Some(active.session_id.clone()),
            code: Some(active.code.clone()),
            level: Some(active.level.as_str().to_owned()),
            allowed_printer_id: active.allowed_printer_id.clone(),
            expires_at: Some(format_unix_ms_rfc3339(active.expires_at_ms)),
        },
        None => AssistStatusResponse {
            active: false,
            session_id: None,
            code: None,
            level: None,
            allowed_printer_id: None,
            expires_at: None,
        },
    };
    Ok(Json(response))
}

async fn upsert_mqtt_config_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<UpsertMqttConfigInput>,
) -> ApiResult<(StatusCode, Json<MqttConfigRecord>)> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let record = server.inner.store.upsert_mqtt_config(req)?;
    server.reload_mqtt_bridges().await;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn list_mqtt_configs_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<MqttConfigRecord>>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Supervise)?;
    let configs = server.inner.store.list_mqtt_configs()?;
    Ok(Json(configs))
}

async fn delete_mqtt_config_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<StatusMessage>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let deleted = server.inner.store.delete_mqtt_config(&id)?;
    if !deleted {
        return Err(EdgeError::NotFound(format!("MQTT config `{id}` not found")).into());
    }
    server.reload_mqtt_bridges().await;
    Ok(Json(StatusMessage { status: "deleted" }))
}

#[derive(Debug, Deserialize)]
struct CreateWatchedFolderRequest {
    #[serde(default)]
    id: Option<String>,
    name: String,
    directory_path: String,
    file_format: WatchedFileFormat,
    template_id: String,
    pool_id: String,
    #[serde(default)]
    field_mapping: FieldMappingConfig,
    #[serde(default = "default_true")]
    enabled: bool,
}

#[derive(Debug, Deserialize)]
struct UpdateWatchedFolderRequest {
    name: String,
    directory_path: String,
    file_format: WatchedFileFormat,
    template_id: String,
    pool_id: String,
    #[serde(default)]
    field_mapping: FieldMappingConfig,
    #[serde(default = "default_true")]
    enabled: bool,
}

async fn create_watched_folder_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<CreateWatchedFolderRequest>,
) -> ApiResult<(StatusCode, Json<WatchedFolderRuleRecord>)> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let record = server
        .inner
        .store
        .create_watched_folder_rule(CreateWatchedFolderRuleInput {
            id: req.id,
            name: req.name,
            directory_path: req.directory_path,
            file_format: req.file_format,
            template_id: req.template_id,
            pool_id: req.pool_id,
            field_mapping: req.field_mapping,
            enabled: req.enabled,
        })?;
    server.notify_watched_folder_reload().await;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn list_watched_folders_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<WatchedFolderRuleRecord>>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let rules = server.inner.store.list_watched_folder_rules()?;
    Ok(Json(rules))
}

async fn get_watched_folder_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<WatchedFolderRuleRecord>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let Some(rule) = server.inner.store.get_watched_folder_rule(&id)? else {
        return Err(EdgeError::NotFound(format!("watched folder rule `{id}` not found")).into());
    };
    Ok(Json(rule))
}

async fn update_watched_folder_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateWatchedFolderRequest>,
) -> ApiResult<Json<WatchedFolderRuleRecord>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let record = server.inner.store.update_watched_folder_rule(
        &id,
        UpdateWatchedFolderRuleInput {
            name: req.name,
            directory_path: req.directory_path,
            file_format: req.file_format,
            template_id: req.template_id,
            pool_id: req.pool_id,
            field_mapping: req.field_mapping,
            enabled: req.enabled,
        },
    )?;
    server.notify_watched_folder_reload().await;
    Ok(Json(record))
}

async fn delete_watched_folder_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    server.inner.store.delete_watched_folder_rule(&id)?;
    server.notify_watched_folder_reload().await;
    Ok(StatusCode::NO_CONTENT)
}

async fn preview_watched_folder_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
    Json(req): Json<SamplePreviewRequest>,
) -> ApiResult<Json<SamplePreviewResult>> {
    let principal = server.authenticate(&headers)?;
    principal.require_scope(ApiKeyScope::Admin)?;
    let preview = preview_sample_file(&req)?;
    Ok(Json(preview))
}

async fn events_sse_handler(
    State(server): State<EdgeServer>,
    headers: HeaderMap,
) -> ApiResult<Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>>> {
    let principal = server.authenticate(&headers)?;
    principal.require_any_scope(&[
        ApiKeyScope::Supervise,
        ApiKeyScope::Connector,
        ApiKeyScope::Station,
    ])?;

    let initial_pools = server.collect_pool_states().await?;
    let initial_event = EdgeEvent::PoolState {
        pools: initial_pools,
    };
    let rx = server.inner.events_tx.subscribe();

    let initial_stream = tokio_stream::once(Ok(encode_sse_event(&initial_event)));
    // OT handshake and ERP status telemetry need the Admin scope and their Enterprise
    // capability, so they are served only by `/api/v1/ot/events` and `/api/v1/erp/events`.
    let live_stream = BroadcastStream::new(rx).filter_map(|msg| match msg {
        Ok(EdgeEvent::OtHandshake(_) | EdgeEvent::ErpStatus(_)) | Err(_) => None,
        Ok(edge_evt) => Some(Ok(encode_sse_event(&edge_evt))),
    });

    Ok(Sse::new(initial_stream.chain(live_stream)).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    ))
}

pub(crate) fn encode_sse_event(edge_evt: &EdgeEvent) -> Event {
    let data = serde_json::to_string(edge_evt).unwrap_or_else(|_| "{}".to_owned());
    Event::default().event(edge_evt.event_name()).data(data)
}

fn json_to_cbor(value: &serde_json::Value) -> Result<CborValue, EdgeError> {
    match value {
        serde_json::Value::Null => Ok(CborValue::Null),
        serde_json::Value::Bool(b) => Ok(CborValue::Bool(*b)),
        serde_json::Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                Ok(CborValue::Unsigned(u))
            } else if let Some(i) = n.as_i64() {
                Ok(CborValue::Integer(i))
            } else {
                // Canonical decimal text representation for non-integer JSON numbers
                Ok(CborValue::Text(n.to_string()))
            }
        }
        serde_json::Value::String(s) => Ok(CborValue::Text(s.clone())),
        serde_json::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_cbor(item)?);
            }
            Ok(CborValue::Array(out))
        }
        serde_json::Value::Object(map) => {
            let mut out = BTreeMap::new();
            for (k, v) in map {
                out.insert(k.clone(), json_to_cbor(v)?);
            }
            Ok(CborValue::Map(out))
        }
    }
}
