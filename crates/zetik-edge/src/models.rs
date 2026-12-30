//! Persistent domain models for pools, printers, templates, jobs, and auth.

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use zetik_spool::{PayloadFormat, PoolRole};

use crate::auth::ApiKeyScope;
use crate::error::EdgeError;
use crate::ot::is_coder_protocol;

/// Local administrator user record stored in `edge_admin_users`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminUserRecord {
    /// Stable administrator identifier.
    pub id: String,
    /// Unique administrator login username.
    pub username: String,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Active administrator session metadata stored in `edge_admin_sessions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminSessionRecord {
    /// Stable session identifier.
    pub id: String,
    /// Authenticated administrator username.
    pub username: String,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 expiration timestamp.
    pub expires_at: String,
    /// Optional UTC RFC 3339 revocation timestamp.
    pub revoked_at: Option<String>,
    /// UTC RFC 3339 last activity timestamp.
    pub last_seen_at: String,
}

/// Newly issued administrator session including the one-time cookie token.
#[derive(Clone, PartialEq, Eq)]
pub struct IssuedAdminSession {
    /// Opaque random session token placed in the `HttpOnly` cookie.
    pub token: String,
    /// Persisted session metadata.
    pub session: AdminSessionRecord,
}

impl std::fmt::Debug for IssuedAdminSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedAdminSession")
            .field("token", &"[REDACTED]")
            .field("session", &self.session)
            .finish()
    }
}

/// Persisted API key metadata stored in `edge_api_keys`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiKeyRecord {
    /// Stable API key identifier.
    pub id: String,
    /// Human-readable unique key name.
    pub name: String,
    /// Non-secret key prefix shown in audit logs and listings.
    pub key_prefix: String,
    /// Least-privilege authorization scope (`print`, `supervise`, `admin`).
    pub scope: ApiKeyScope,
    /// Optional UTC RFC 3339 revocation timestamp.
    pub revoked_at: Option<String>,
    /// Optional UTC RFC 3339 expiration timestamp.
    pub expires_at: Option<String>,
    /// Optional UTC RFC 3339 last-used timestamp.
    pub last_used_at: Option<String>,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
}

/// Newly created API key returning the plaintext `ztk_...` secret once.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuedApiKey {
    /// Plaintext bearer key (`ztk_...`) returned only at issuance.
    pub api_key: String,
    /// Persisted API key metadata.
    pub record: ApiKeyRecord,
}

impl std::fmt::Debug for IssuedApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedApiKey")
            .field("api_key", &"[REDACTED]")
            .field("record", &self.record)
            .finish()
    }
}

/// Input parameters for creating a new printer pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePrinterPoolInput {
    /// Optional caller-provided pool identifier (generated when omitted).
    pub id: Option<String>,
    /// Site identifier owning the pool.
    pub site_id: String,
    /// Unique pool name within the site.
    pub name: String,
    /// Failover policy (`ACTIVE_STANDBY` or `LOAD_BALANCED`).
    pub failover_policy: String,
    /// Maximum labels in flight (`1..=8`).
    pub max_in_flight: usize,
}

/// Persisted printer pool record stored in `printer_pools`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrinterPoolRecord {
    /// Stable printer pool identifier.
    pub id: String,
    /// Site identifier owning the pool.
    pub site_id: String,
    /// Unique pool name within the site.
    pub name: String,
    /// Failover policy (`ACTIVE_STANDBY` or `LOAD_BALANCED`).
    pub failover_policy: String,
    /// Maximum labels in flight (`1..=8`).
    pub max_in_flight: usize,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Input parameters for registering a printer endpoint in a pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePrinterEndpointInput {
    /// Optional caller-provided printer identifier (generated when omitted).
    pub id: Option<String>,
    /// Owning printer pool identifier.
    pub pool_id: String,
    /// Unique printer name within the pool.
    pub name: String,
    /// Printer IP address (a host name is refused).
    pub host: String,
    /// Raw TCP port (default `9100`).
    pub port: u16,
    /// Native printer protocol (`ZPL`, `TSPL`, `SBPL`, `PDF`, `RAW`, etc.).
    pub protocol: String,
    /// Operational role (`PRIMARY`, `STANDBY_FAILOVER`, `LOAD_BALANCED`).
    pub role: PoolRole,
    /// Printhead resolution in DPI (e.g. `203` or `300`).
    pub dpi: u32,
    /// Rated thermal printhead lifetime in micrometers.
    pub head_max_um: i64,
}

/// Persisted printer endpoint record stored in `printer_endpoints`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrinterEndpointRecord {
    /// Stable printer endpoint identifier.
    pub id: String,
    /// Owning printer pool identifier.
    pub pool_id: String,
    /// Unique printer name within the pool.
    pub name: String,
    /// Printer IP address (Edge 1.4.0 and earlier could save a host name).
    pub host: String,
    /// Raw TCP port.
    pub port: u16,
    /// Native printer protocol.
    pub protocol: String,
    /// Operational role in the pool.
    pub role: PoolRole,
    /// Printhead resolution in DPI.
    pub dpi: u32,
    /// Accumulated printhead linear travel in micrometers.
    pub head_odometer_um: i64,
    /// Rated thermal printhead lifetime in micrometers.
    pub head_max_um: i64,
    /// Operational status (`ONLINE`, `DEGRADED`, `OFFLINE`, `FAULT`).
    ///
    /// The database holds it, but a printer whose address is not usable always
    /// reads as `FAULT`.
    pub status: String,
    /// Optional UTC RFC 3339 last-seen timestamp.
    pub last_seen_at: Option<String>,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
    /// Per-printer RFID calibration (defaults when the printer has none).
    #[serde(default)]
    pub rfid: PrinterRfidCalibration,
    /// Horizontal print origin offset in micrometers (`0` when untuned).
    #[serde(default)]
    pub offset_x_um: i64,
    /// Vertical print origin offset in micrometers (`0` when untuned).
    #[serde(default)]
    pub offset_y_um: i64,
}

/// Parses the address of a spooled printer, or explains why it is not usable.
pub(crate) fn parse_printer_ip(name: &str, host: &str) -> Result<IpAddr, String> {
    host.parse()
        .map_err(|err| format!("printer `{name}` host `{host}` must be a valid IP address: {err}"))
}

impl PrinterEndpointRecord {
    /// Returns why the spooler cannot reach this printer, or `None`.
    ///
    /// Edge 1.4.0 and earlier saved a printer before it checked the address, so
    /// a database can still hold a host name. The spooler does not run inline
    /// coders, so they never have a fault here.
    pub(crate) fn address_fault(&self) -> Option<String> {
        if is_coder_protocol(&self.protocol) {
            return None;
        }
        parse_printer_ip(&self.name, &self.host).err()
    }
}

/// Per-printer RFID calibration stored on the printer profile.
///
/// The calibration feeds the ZPL `^RS` (encode position, VOID length,
/// attempts) and `^RW` (write power) commands, and caps how many tags the
/// edge voids in a row on one serial before it stops the job. The
/// `rfid_capable` flag tells failover which printers can take an RFID job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrinterRfidCalibration {
    /// Whether the printer carries a working RFID encoder.
    pub rfid_capable: bool,
    /// Printer-side write attempts per tag (`^RS` `n`, `1..=10`).
    pub max_attempts: u8,
    /// VOID pattern length in dots (`^RS` `v`), printer default when `None`.
    pub void_length_dots: Option<u32>,
    /// Write power (`^RW`, `0..=30`), printer default when `None`.
    pub write_power: Option<u8>,
    /// Encode position (`^RS` `p`, `F`/`B` plus 1-4 digits), printer default when `None`.
    pub encode_position: Option<String>,
    /// Consecutive VOIDs on one serial before the edge stops the job (`>= 1`).
    pub max_consecutive_voids: u32,
}

impl Default for PrinterRfidCalibration {
    fn default() -> Self {
        Self {
            rfid_capable: false,
            max_attempts: zetik_backends::DEFAULT_RFID_MAX_ATTEMPTS,
            void_length_dots: None,
            write_power: None,
            encode_position: None,
            max_consecutive_voids: crate::rfid::MAX_CONSECUTIVE_VOIDS,
        }
    }
}

impl PrinterRfidCalibration {
    /// Checks every field against the range the printer accepts.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] naming the first out-of-range field.
    pub fn validate(&self) -> Result<(), EdgeError> {
        if self.max_attempts == 0 || self.max_attempts > zetik_backends::MAX_RFID_ATTEMPTS {
            return Err(EdgeError::BadRequest(format!(
                "max_attempts must be within 1..={}",
                zetik_backends::MAX_RFID_ATTEMPTS
            )));
        }
        if self.void_length_dots == Some(0) {
            return Err(EdgeError::BadRequest(
                "void_length_dots must be positive".to_owned(),
            ));
        }
        if self
            .write_power
            .is_some_and(|power| power > zetik_backends::MAX_RFID_WRITE_POWER)
        {
            return Err(EdgeError::BadRequest(format!(
                "write_power must be within 0..={}",
                zetik_backends::MAX_RFID_WRITE_POWER
            )));
        }
        if self
            .encode_position
            .as_deref()
            .is_some_and(|position| !zetik_backends::is_valid_encode_position(position))
        {
            return Err(EdgeError::BadRequest(
                "encode_position must be F or B followed by 1-4 digits".to_owned(),
            ));
        }
        if self.max_consecutive_voids == 0 {
            return Err(EdgeError::BadRequest(
                "max_consecutive_voids must be at least 1".to_owned(),
            ));
        }
        Ok(())
    }
}

/// One `VOID_RFID` ledger event attributed to a printer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrinterVoidLogEntry {
    /// Ledger sequence number of the `VOID_RFID` event.
    pub seq_no: u64,
    /// UTC RFC 3339 time the tag was voided.
    pub occurred_at: String,
    /// Print job whose label carried the dead tag.
    pub job_id: String,
    /// SSCC serial the dead tag was meant to carry, for `sscc_96` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sscc: Option<String>,
    /// Attempt number on this serial (`1` for the first VOID).
    pub attempt: u64,
    /// Void reason (`no_read_back`, `epc_mismatch` or `operator_void`).
    pub reason: String,
    /// EPC the edge tried to write, as uppercase hex.
    pub intended_epc: String,
    /// EPC read back from the tag, when the printer returned one.
    pub read_back_epc: Option<String>,
}

/// Input parameters for creating a label template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTemplateInput {
    /// Optional caller-provided template identifier.
    pub id: Option<String>,
    /// Tenant identifier owning the template.
    pub tenant_id: String,
    /// Unique template slug within the tenant.
    pub slug: String,
    /// Human-readable template name.
    pub name: String,
    /// Optional template description.
    pub description: String,
}

/// Canonical four-state lifecycle of a template or fragment (`00.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LifecycleState {
    /// Work in progress, not yet submitted for quality review.
    Draft,
    /// Submitted for Four-Eyes quality assurance review.
    QaReview,
    /// Approved for production printing on shop-floor edges.
    ApprovedProd,
    /// Retired and no longer eligible for new print jobs.
    Retired,
}

impl LifecycleState {
    /// Returns the canonical uppercase SQL identifier for this lifecycle state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::QaReview => "QA_REVIEW",
            Self::ApprovedProd => "APPROVED_PROD",
            Self::Retired => "RETIRED",
        }
    }

    /// Parses a persisted SQL lifecycle state string.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] if `value` is not a valid four-state lifecycle value.
    pub fn parse_db(value: &str) -> Result<Self, EdgeError> {
        match value {
            "DRAFT" => Ok(Self::Draft),
            "QA_REVIEW" => Ok(Self::QaReview),
            "APPROVED_PROD" => Ok(Self::ApprovedProd),
            "RETIRED" => Ok(Self::Retired),
            other => Err(EdgeError::Storage(format!(
                "invalid template/fragment lifecycle_state `{other}`"
            ))),
        }
    }
}

/// Persisted label template record stored in `templates`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateRecord {
    /// Stable template identifier.
    pub id: String,
    /// Tenant identifier owning the template.
    pub tenant_id: String,
    /// Unique template slug within the tenant.
    pub slug: String,
    /// Human-readable template name.
    pub name: String,
    /// Template description.
    pub description: String,
    /// Optional active template commit identifier.
    pub active_commit_id: Option<String>,
    /// Canonical four-state lifecycle (`DRAFT`, `QA_REVIEW`, `APPROVED_PROD`, `RETIRED`).
    pub lifecycle_state: LifecycleState,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Persisted reusable label fragment record stored in `fragments`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FragmentRecord {
    /// Stable fragment identifier.
    pub id: String,
    /// Tenant identifier owning the fragment.
    pub tenant_id: String,
    /// Unique fragment slug within the tenant.
    pub slug: String,
    /// Human-readable fragment name.
    pub name: String,
    /// Optional active fragment commit identifier.
    pub active_commit_id: Option<String>,
    /// Canonical four-state lifecycle (`DRAFT`, `QA_REVIEW`, `APPROVED_PROD`, `RETIRED`).
    pub lifecycle_state: LifecycleState,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Persisted serial range lease stored in `serial_leases`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerialLeaseRecord {
    /// Stable lease identifier.
    pub id: String,
    /// Owning serial pool identifier.
    pub pool_id: String,
    /// Edge node identifier holding exclusive ownership of this slice.
    pub edge_node_id: String,
    /// Inclusive start of the leased serial range.
    pub range_start: i64,
    /// Inclusive end of the leased serial range.
    pub range_end: i64,
    /// Next unused serial number within the lease.
    pub cursor: i64,
    /// UTC RFC 3339 timestamp when the lease was installed.
    pub leased_at: String,
    /// Advisory UTC RFC 3339 expiration timestamp.
    pub expires_at: String,
    /// Lease status (`ACTIVE`, `EXHAUSTED`, `RELEASED`, `EXPIRED`).
    pub status: String,
}

/// Input parameters for committing an immutable template revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateTemplateCommitInput {
    /// Optional caller-provided commit identifier.
    pub id: Option<String>,
    /// Parent template identifier.
    pub template_id: String,
    /// Optional parent commit identifier.
    pub parent_commit_id: Option<String>,
    /// Canonical IR or template payload bytes.
    pub ir_payload: Vec<u8>,
    /// Author identifier recording the commit.
    pub author_id: String,
    /// Commit message describing the revision.
    pub commit_message: String,
    /// Whether to mark this commit as the template's active commit.
    pub activate: bool,
}

/// Persisted immutable template commit stored in `template_commits`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateCommitRecord {
    /// Stable commit identifier.
    pub id: String,
    /// Parent template identifier.
    pub template_id: String,
    /// Optional parent commit identifier.
    pub parent_commit_id: Option<String>,
    /// Lowercase hex 64-byte `SHA-512` content hash.
    pub content_hash_hex: String,
    /// Author identifier who created the commit.
    pub author_id: String,
    /// Commit message.
    pub commit_message: String,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
}

/// Input parameters for reserving a deduplicated print job in `print_jobs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReservePrintJobInput {
    /// Caller-supplied idempotency key.
    pub idempotency_key: String,
    /// 32-byte canonical digest of `(commit_id, variables_sha512, pool_id, payload)`.
    pub payload_hash: [u8; 32],
    /// Optional template commit identifier.
    pub template_commit_id: Option<String>,
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Requested label quantity.
    pub quantity: u32,
    /// Ingestion source (`REST`, `WATCHED_FOLDER`, `MQTT`, `CLI`, `UI`).
    pub source: String,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes the field by reference"
)]
pub(crate) const fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

/// Persisted print job record stored in `print_jobs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintJobRecord {
    /// Stable print job identifier.
    pub id: String,
    /// Unique idempotency key associated with the job.
    pub idempotency_key: String,
    /// Optional template commit identifier.
    pub template_commit_id: Option<String>,
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Last or primary printer endpoint identifier that processed the job.
    pub printer_endpoint_id: Option<String>,
    /// Requested label quantity.
    pub quantity: u32,
    /// Number of labels successfully printed; RFID jobs count verified tags only.
    pub printed_count: u32,
    /// Labels voided by RFID read-after-write failures, from `VOID_RFID` ledger rows.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub void_count: u32,
    /// Job lifecycle status (`QUEUED`, `DISPATCHING`, `PAUSED`, `COMPLETED`, `FAILED`, `CANCELLED`).
    pub status: String,
    /// Ingestion source (`REST`, `WATCHED_FOLDER`, `MQTT`, `CLI`, `UI`).
    pub source: String,
    /// Optional error message if the job failed.
    pub error_message: Option<String>,
    /// Optional `print_ledger` entry reference (`sha512:<hex>`) for completed jobs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger_ref: Option<String>,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Outcome of an atomic `Idempotency-Key` reservation check in `print_jobs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdempotencyReservation {
    /// New print job was created and reserved for immediate dispatch.
    Created(PrintJobRecord),
    /// Identical idempotency key and payload already exist; return without reprinting.
    Replay(PrintJobRecord),
    /// Idempotency key was reused with a different payload digest.
    Conflict {
        /// Original job identifier bound to the idempotency key.
        existing_job_id: String,
    },
}

/// Default UNS MQTT topic template for incoming `QoS` 1 print requests.
pub const DEFAULT_SUBSCRIBE_TOPIC_TEMPLATE: &str = "zetik/{site}/{pool}/print/request";

/// Default UNS MQTT topic template for pool telemetry JSON broadcasts.
pub const DEFAULT_TELEMETRY_TOPIC_TEMPLATE: &str = "zetik/{site}/{pool}/telemetry";

/// Default UNS MQTT topic template for pool failover and health events.
pub const DEFAULT_EVENTS_TOPIC_TEMPLATE: &str = "zetik/{site}/{pool}/events";

/// Default MQTT quality-of-service level (`QoS` 1: at-least-once).
///
/// Paired with `idempotency_key` deduplication in `print_jobs` and `print_ledger`,
/// `QoS` 1 provides end-to-end exactly-once print execution across broker reconnects.
pub const DEFAULT_MQTT_QOS: u8 = 1;

/// Default site identifier when none is explicitly configured.
const DEFAULT_SITE_ID: &str = "site-local";

/// Input parameters for creating or updating an MQTT broker configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpsertMqttConfigInput {
    /// Optional caller-provided identifier (generated when omitted).
    #[serde(default)]
    pub id: Option<String>,
    /// Unique human-readable configuration name.
    pub name: String,
    /// Factory site identifier substituted into `{site}` topic placeholders.
    #[serde(default = "default_mqtt_site_id")]
    pub site_id: String,
    /// MQTT broker hostname or IP address.
    pub broker_host: String,
    /// MQTT broker TCP port (typically `1883` or `8883` for TLS).
    pub broker_port: u16,
    /// Unique MQTT client identifier presented in `CONNECT`.
    pub client_id: String,
    /// Whether to require pure-Rust TLS transport.
    #[serde(default)]
    pub use_tls: bool,
    /// Topic template subscribed for incoming print requests.
    #[serde(default = "default_subscribe_topic")]
    pub subscribe_topic: String,
    /// Topic template used for publishing pool telemetry JSON.
    #[serde(default = "default_telemetry_topic")]
    pub telemetry_topic: String,
    /// Topic template used for publishing failover and pool state events.
    #[serde(default = "default_events_topic")]
    pub events_topic: String,
    /// MQTT quality-of-service level (`0`, `1`, or `2`).
    #[serde(default = "default_mqtt_qos")]
    pub qos: u8,
    /// Whether the MQTT bridge is enabled for this configuration.
    #[serde(default)]
    pub enabled: bool,
}

fn default_mqtt_site_id() -> String {
    DEFAULT_SITE_ID.to_owned()
}

fn default_subscribe_topic() -> String {
    DEFAULT_SUBSCRIBE_TOPIC_TEMPLATE.to_owned()
}

fn default_telemetry_topic() -> String {
    DEFAULT_TELEMETRY_TOPIC_TEMPLATE.to_owned()
}

fn default_events_topic() -> String {
    DEFAULT_EVENTS_TOPIC_TEMPLATE.to_owned()
}

const fn default_mqtt_qos() -> u8 {
    DEFAULT_MQTT_QOS
}

impl UpsertMqttConfigInput {
    /// Creates an MQTT broker configuration input with UNS topic defaults.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        broker_host: impl Into<String>,
        broker_port: u16,
        client_id: impl Into<String>,
    ) -> Self {
        Self {
            id: None,
            name: name.into(),
            site_id: DEFAULT_SITE_ID.to_owned(),
            broker_host: broker_host.into(),
            broker_port,
            client_id: client_id.into(),
            use_tls: false,
            subscribe_topic: DEFAULT_SUBSCRIBE_TOPIC_TEMPLATE.to_owned(),
            telemetry_topic: DEFAULT_TELEMETRY_TOPIC_TEMPLATE.to_owned(),
            events_topic: DEFAULT_EVENTS_TOPIC_TEMPLATE.to_owned(),
            qos: DEFAULT_MQTT_QOS,
            enabled: false,
        }
    }

    /// Sets the factory site identifier for `{site}` topic placeholders.
    #[must_use]
    pub fn with_site_id(mut self, site_id: impl Into<String>) -> Self {
        self.site_id = site_id.into();
        self
    }

    /// Sets whether this MQTT broker configuration is enabled.
    #[must_use]
    pub const fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Sets whether pure-Rust TLS is required for the broker connection.
    #[must_use]
    pub const fn with_use_tls(mut self, use_tls: bool) -> Self {
        self.use_tls = use_tls;
        self
    }

    /// Sets custom UNS topic templates for requests, telemetry, and events.
    #[must_use]
    pub fn with_topics(
        mut self,
        subscribe_topic: impl Into<String>,
        telemetry_topic: impl Into<String>,
        events_topic: impl Into<String>,
    ) -> Self {
        self.subscribe_topic = subscribe_topic.into();
        self.telemetry_topic = telemetry_topic.into();
        self.events_topic = events_topic.into();
        self
    }

    /// Sets the MQTT quality-of-service level (`0`, `1`, or `2`).
    #[must_use]
    pub const fn with_qos(mut self, qos: u8) -> Self {
        self.qos = qos;
        self
    }
}

/// Persisted MQTT broker and UNS topic configuration stored in `edge_mqtt_configs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MqttConfigRecord {
    /// Stable MQTT configuration identifier.
    pub id: String,
    /// Unique human-readable configuration name.
    pub name: String,
    /// Factory site identifier substituted into `{site}` placeholders.
    pub site_id: String,
    /// MQTT broker hostname or IP address.
    pub broker_host: String,
    /// MQTT broker TCP port.
    pub broker_port: u16,
    /// Unique MQTT client identifier.
    pub client_id: String,
    /// Whether TLS transport is required.
    pub use_tls: bool,
    /// Topic template subscribed for incoming print requests.
    pub subscribe_topic: String,
    /// Topic template used for publishing pool telemetry JSON.
    pub telemetry_topic: String,
    /// Topic template used for publishing failover and pool state events.
    pub events_topic: String,
    /// MQTT quality-of-service level (`0`, `1`, or `2`).
    pub qos: u8,
    /// Whether the MQTT bridge is enabled.
    pub enabled: bool,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Supported input file formats for transactional Watched Folders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum WatchedFileFormat {
    /// Comma- or delimiter-separated tabular records.
    Csv,
    /// Structured XML document with repeating record elements.
    Xml,
    /// Delimited or fixed-width plain-text ERP drop file.
    Txt,
}

impl WatchedFileFormat {
    /// Returns the canonical uppercase SQLite discriminator string.
    #[must_use]
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Xml => "XML",
            Self::Txt => "TXT",
        }
    }

    /// Parses a SQLite discriminator string into a [`WatchedFileFormat`].
    #[must_use]
    pub fn from_db_str(raw: &str) -> Option<Self> {
        match raw {
            "CSV" => Some(Self::Csv),
            "XML" => Some(Self::Xml),
            "TXT" => Some(Self::Txt),
            _ => None,
        }
    }
}

/// Fixed-width character column definition for legacy TXT drop files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixedWidthColumn {
    /// Source column name exposed to the field mapper.
    pub name: String,
    /// Zero-based starting character offset on each line.
    pub start: usize,
    /// Number of characters to slice from `start`.
    pub len: usize,
}

/// Field mapping and parser configuration stored as JSON for a Watched Folder rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldMappingConfig {
    /// Map from template variable name to source column or XML path.
    #[serde(default)]
    pub mappings: BTreeMap<String, String>,
    /// Optional delimiter character for CSV or delimited TXT files.
    #[serde(default)]
    pub delimiter: Option<char>,
    /// Whether the first row of CSV or delimited TXT files contains headers.
    #[serde(default = "default_has_headers")]
    pub has_headers: bool,
    /// Optional slash-separated XML path to repeating record elements.
    #[serde(default)]
    pub xml_record_path: Option<String>,
    /// Fixed-width column definitions when parsing positional TXT files.
    #[serde(default)]
    pub fixed_widths: Vec<FixedWidthColumn>,
    /// Optional source field name providing per-row label quantity.
    #[serde(default)]
    pub quantity_field: Option<String>,
    /// Optional label height override in integer micrometers.
    #[serde(default)]
    pub height_um: Option<i64>,
    /// Optional inter-label gap override in integer micrometers.
    #[serde(default)]
    pub gap_um: Option<i64>,
    /// Optional target printer payload format override.
    #[serde(default)]
    pub format: Option<PayloadFormat>,
}

const fn default_has_headers() -> bool {
    true
}

impl Default for FieldMappingConfig {
    fn default() -> Self {
        Self {
            mappings: BTreeMap::new(),
            delimiter: None,
            has_headers: true,
            xml_record_path: None,
            fixed_widths: Vec::new(),
            quantity_field: None,
            height_um: None,
            gap_um: None,
            format: None,
        }
    }
}

/// Input parameters for creating a persisted Watched Folder rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateWatchedFolderRuleInput {
    /// Optional caller-provided rule identifier (generated when omitted).
    pub id: Option<String>,
    /// Unique human-readable rule name.
    pub name: String,
    /// Base filesystem directory containing `incoming/`, `processing/`, `archive/`, and `error/`.
    pub directory_path: String,
    /// Input file format (`CSV`, `XML`, or `TXT`).
    pub file_format: WatchedFileFormat,
    /// Target label template identifier or slug.
    pub template_id: String,
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Field mapping and parser configuration.
    pub field_mapping: FieldMappingConfig,
    /// Whether the watcher actively monitors this folder.
    pub enabled: bool,
}

/// Input parameters for updating an existing Watched Folder rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateWatchedFolderRuleInput {
    /// Updated unique human-readable rule name.
    pub name: String,
    /// Updated base filesystem directory path.
    pub directory_path: String,
    /// Updated input file format (`CSV`, `XML`, or `TXT`).
    pub file_format: WatchedFileFormat,
    /// Updated target label template identifier or slug.
    pub template_id: String,
    /// Updated target printer pool identifier.
    pub pool_id: String,
    /// Updated field mapping and parser configuration.
    pub field_mapping: FieldMappingConfig,
    /// Whether the watcher actively monitors this folder.
    pub enabled: bool,
}

/// Persisted Watched Folder rule stored in `edge_watched_folder_rules`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedFolderRuleRecord {
    /// Stable Watched Folder rule identifier.
    pub id: String,
    /// Unique human-readable rule name.
    pub name: String,
    /// Base filesystem directory containing lifecycle subdirectories.
    pub directory_path: String,
    /// Input file format (`CSV`, `XML`, or `TXT`).
    pub file_format: WatchedFileFormat,
    /// Target label template identifier or slug.
    pub template_id: String,
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Field mapping and parser configuration.
    pub field_mapping: FieldMappingConfig,
    /// Whether the watcher actively monitors this folder.
    pub enabled: bool,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}
