//! Neutral ERP Bridge ports and DTOs shared by Community and Enterprise builds.
//!
//! The Enterprise `zetik-erp` crate implements [`ErpBridgePort`] and the SAP,
//! Microsoft Dynamics 365, and Sage X3 connector runtimes. This module holds only
//! the neutral vocabulary: non-secret connector profiles, declarative field
//! mappings, Business Central subscription renewal state, ERP deduplication
//! records, and the live status snapshot served by the edge.
//!
//! Plaintext ERP credentials never appear in these DTOs or in SQLite; profiles
//! carry only logical environment/file reference names (`secret_env_ref`).

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

// Rust guideline compliant 2026-12-14

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::EdgeError;

/// Longest accepted ERP connector profile name, in bytes.
pub const MAX_ERP_NAME_LEN: usize = 128;

/// Longest accepted ERP endpoint or callback URL, in bytes.
pub const MAX_ERP_URL_LEN: usize = 1024;

/// Longest accepted logical secret reference name, in bytes.
pub const MAX_ERP_SECRET_REF_LEN: usize = 128;

/// Longest accepted ERP document or event type identifier, in bytes.
pub const MAX_ERP_DOCUMENT_TYPE_LEN: usize = 128;

/// Longest accepted composite ERP deduplication key, in bytes.
pub const MAX_ERP_DEDUP_KEY_LEN: usize = 256;

/// Largest accepted non-secret `options_json` payload, in bytes.
pub const MAX_ERP_OPTIONS_JSON_BYTES: usize = 32 * 1024;

/// Largest accepted `rules_json` payload on a field mapping, in bytes.
pub const MAX_ERP_RULES_JSON_BYTES: usize = 32 * 1024;

/// Largest accepted ERP admin CRUD request body, in bytes (64 KiB).
pub const MAX_ERP_ADMIN_BODY_BYTES: usize = 64 * 1024;

/// Largest accepted inbound ERP webhook or `IDoc` payload body, in bytes (2 MiB).
pub const MAX_ERP_INBOUND_BODY_BYTES: usize = 2 * 1024 * 1024;

/// Family of an Enterprise ERP Connector profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum ErpConnectorKind {
    /// SAP S/4HANA or ECC inbound `IDoc` XML-HTTP (`SM59` Type `G` / `WE21`).
    SapIdoc,
    /// SAP `SPAD` Access Method `E` (BC-XOM ROMS/LOMS) CLI adapter.
    SapBcXom,
    /// Microsoft Dynamics 365 Business Central (`OData` v4 + webhooks).
    DynamicsBc,
    /// Microsoft Dynamics 365 Finance & Supply Chain Management (`OData` v4 + Business Events).
    DynamicsFscm,
    /// Sage X3 unified Syracuse connector (Classic SOAP, REST, or Xtrem `GraphQL`).
    SageX3,
}

impl ErpConnectorKind {
    /// Returns the wire and database code for this connector kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SapIdoc => "SAP_IDOC",
            Self::SapBcXom => "SAP_BC_XOM",
            Self::DynamicsBc => "DYNAMICS_BC",
            Self::DynamicsFscm => "DYNAMICS_FSCM",
            Self::SageX3 => "SAGE_X3",
        }
    }
}

impl fmt::Display for ErpConnectorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ErpConnectorKind {
    type Err = EdgeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "SAP_IDOC" => Ok(Self::SapIdoc),
            "SAP_BC_XOM" => Ok(Self::SapBcXom),
            "DYNAMICS_BC" => Ok(Self::DynamicsBc),
            "DYNAMICS_FSCM" => Ok(Self::DynamicsFscm),
            "SAGE_X3" => Ok(Self::SageX3),
            _ => Err(EdgeError::BadRequest(format!(
                "unknown ERP connector kind `{value}`"
            ))),
        }
    }
}

/// Wire transport protocol selected for an ERP connector profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum ErpTransportMode {
    /// SAP `IDoc` XML over HTTP/HTTPS (`SM59` Type `G` / `WE21`).
    IdocXmlHttp,
    /// SAP `SPAD` Access Method `E` BC-XOM CLI over HTTPS.
    BcXomCli,
    /// Microsoft Dynamics 365 `OData` v4 JSON and webhook/Business Events HTTP.
    OdataV4,
    /// Sage X3 Syracuse Classic SOAP (`CAdxWebServiceXmlCC`).
    ClassicSoap,
    /// Sage X3 Syracuse REST (`representation` facets).
    SyracuseRest,
    /// Sage X3 Xtrem `GraphQL` (`/xtrem/api` with `x-xtrem-endpoint`).
    XtremGraphql,
}

impl ErpTransportMode {
    /// Returns the wire and database code for this transport mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IdocXmlHttp => "IDOC_XML_HTTP",
            Self::BcXomCli => "BC_XOM_CLI",
            Self::OdataV4 => "ODATA_V4",
            Self::ClassicSoap => "CLASSIC_SOAP",
            Self::SyracuseRest => "SYRACUSE_REST",
            Self::XtremGraphql => "XTREM_GRAPHQL",
        }
    }
}

impl fmt::Display for ErpTransportMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ErpTransportMode {
    type Err = EdgeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "IDOC_XML_HTTP" => Ok(Self::IdocXmlHttp),
            "BC_XOM_CLI" => Ok(Self::BcXomCli),
            "ODATA_V4" => Ok(Self::OdataV4),
            "CLASSIC_SOAP" => Ok(Self::ClassicSoap),
            "SYRACUSE_REST" => Ok(Self::SyracuseRest),
            "XTREM_GRAPHQL" => Ok(Self::XtremGraphql),
            _ => Err(EdgeError::BadRequest(format!(
                "unknown ERP transport mode `{value}`"
            ))),
        }
    }
}

/// Renewal lifecycle status of a Dynamics 365 Business Central webhook subscription.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErpSubscriptionRenewalStatus {
    /// Subscription is active and within its 3-day validity window.
    #[default]
    Active,
    /// Proactive renewal `PATCH` is currently in progress.
    Renewing,
    /// Last renewal attempt failed and awaits retry.
    Failed,
    /// Subscription expired before a renewal succeeded.
    Expired,
}

impl ErpSubscriptionRenewalStatus {
    /// Returns the wire and database code for this renewal status.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Renewing => "RENEWING",
            Self::Failed => "FAILED",
            Self::Expired => "EXPIRED",
        }
    }
}

impl fmt::Display for ErpSubscriptionRenewalStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ErpSubscriptionRenewalStatus {
    type Err = EdgeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "ACTIVE" => Ok(Self::Active),
            "RENEWING" => Ok(Self::Renewing),
            "FAILED" => Ok(Self::Failed),
            "EXPIRED" => Ok(Self::Expired),
            _ => Err(EdgeError::BadRequest(format!(
                "unknown ERP subscription renewal status `{value}`"
            ))),
        }
    }
}

/// Live health state reported for one configured ERP connector.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErpConnectorHealth {
    /// Connector is healthy and processing events or requests.
    Connected,
    /// Connector is running with recent transient errors or retries.
    Degraded,
    /// Connector cannot reach its ERP endpoint or has not connected yet.
    #[default]
    Disconnected,
    /// Connector profile is disabled by configuration.
    Disabled,
}

impl ErpConnectorHealth {
    /// Returns the wire code for this connector health state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Connected => "CONNECTED",
            Self::Degraded => "DEGRADED",
            Self::Disconnected => "DISCONNECTED",
            Self::Disabled => "DISABLED",
        }
    }
}

/// Input payload for creating or updating a non-secret ERP connector profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErpConnectorProfileInput {
    /// Unique human-readable connector profile name.
    pub name: String,
    /// ERP family for this connector.
    pub connector_kind: ErpConnectorKind,
    /// Wire transport protocol used by this connector.
    pub transport_mode: ErpTransportMode,
    /// Base URL of the ERP endpoint or inbound receiver path.
    pub endpoint_url: String,
    /// Optional outbound callback URL (such as SAP `ALEAUD01` or BC webhook target).
    #[serde(default)]
    pub callback_url: Option<String>,
    /// Optional logical secret reference key (never a plaintext secret).
    #[serde(default)]
    pub secret_env_ref: Option<String>,
    /// Non-secret protocol options serialized as a JSON object.
    #[serde(default = "default_empty_json_object")]
    pub options_json: String,
    /// Whether the ERP Bridge activates this connector profile.
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl ErpConnectorProfileInput {
    /// Validates field lengths, URLs, secret reference syntax, and JSON options.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when any field violates schema or safety bounds.
    pub fn validate(&self) -> Result<(), EdgeError> {
        validate_non_empty_bounded("name", &self.name, MAX_ERP_NAME_LEN)?;
        validate_erp_url("endpoint_url", &self.endpoint_url)?;
        if let Some(callback) = &self.callback_url {
            validate_erp_url("callback_url", callback)?;
        }
        if let Some(secret_ref) = &self.secret_env_ref {
            validate_secret_ref("secret_env_ref", secret_ref)?;
        }
        if self.options_json.len() > MAX_ERP_OPTIONS_JSON_BYTES {
            return Err(EdgeError::BadRequest(format!(
                "options_json exceeds {MAX_ERP_OPTIONS_JSON_BYTES} bytes"
            )));
        }
        let parsed: serde_json::Value =
            serde_json::from_str(&self.options_json).map_err(|err| {
                EdgeError::BadRequest(format!("options_json must be valid JSON: {err}"))
            })?;
        if !parsed.is_object() {
            return Err(EdgeError::BadRequest(
                "options_json must be a JSON object".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Persisted row from `erp_connector_profiles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErpConnectorProfileRecord {
    /// Stable profile identifier (`erp_...`).
    pub id: String,
    /// Unique human-readable connector profile name.
    pub name: String,
    /// ERP family for this connector.
    pub connector_kind: ErpConnectorKind,
    /// Wire transport protocol used by this connector.
    pub transport_mode: ErpTransportMode,
    /// Base URL of the ERP endpoint or inbound receiver path.
    pub endpoint_url: String,
    /// Optional outbound callback URL.
    pub callback_url: Option<String>,
    /// Optional logical secret reference key (never a plaintext secret).
    pub secret_env_ref: Option<String>,
    /// Non-secret protocol options JSON object.
    pub options_json: String,
    /// Whether the ERP Bridge activates this connector profile.
    pub enabled: bool,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Declarative extraction rule mapping one ERP field path to a Zetik variable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErpFieldMappingRule {
    /// Source field path in the ERP payload (for example `E1EDL37/EXIDV` or `shipmentNumber`).
    pub source_path: String,
    /// Target Zetik template variable name.
    pub target_variable: String,
    /// Optional fallback literal used when the source field is absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    /// Whether missing values fail job dispatch.
    #[serde(default)]
    pub required: bool,
}

/// Input payload for creating or updating an ERP field mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErpFieldMappingInput {
    /// Owning connector profile identifier.
    pub profile_id: String,
    /// ERP document or event type (for example `DELVRY07`, `salesShipments`, `SDH`).
    pub document_type: String,
    /// Optional pinned template commit identifier.
    #[serde(default)]
    pub template_commit_id: Option<String>,
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Declarative variable extraction rules.
    pub rules: Vec<ErpFieldMappingRule>,
    /// Whether this mapping is active.
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl ErpFieldMappingInput {
    /// Validates identifiers and serialized rule bounds.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when identifiers are empty or rules exceed limits.
    pub fn validate(&self) -> Result<(), EdgeError> {
        validate_non_empty_bounded("profile_id", &self.profile_id, MAX_ERP_NAME_LEN)?;
        validate_non_empty_bounded(
            "document_type",
            &self.document_type,
            MAX_ERP_DOCUMENT_TYPE_LEN,
        )?;
        validate_non_empty_bounded("pool_id", &self.pool_id, MAX_ERP_NAME_LEN)?;
        for rule in &self.rules {
            validate_non_empty_bounded("rule.source_path", &rule.source_path, MAX_ERP_URL_LEN)?;
            validate_non_empty_bounded(
                "rule.target_variable",
                &rule.target_variable,
                MAX_ERP_NAME_LEN,
            )?;
        }
        let encoded = serde_json::to_string(&self.rules)
            .map_err(|err| EdgeError::BadRequest(format!("rules serialization failed: {err}")))?;
        if encoded.len() > MAX_ERP_RULES_JSON_BYTES {
            return Err(EdgeError::BadRequest(format!(
                "rules_json exceeds {MAX_ERP_RULES_JSON_BYTES} bytes"
            )));
        }
        Ok(())
    }
}

/// Persisted row from `erp_field_mappings`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErpFieldMappingRecord {
    /// Stable mapping identifier (`efm_...`).
    pub id: String,
    /// Owning connector profile identifier.
    pub profile_id: String,
    /// ERP document or event type.
    pub document_type: String,
    /// Optional pinned template commit identifier.
    pub template_commit_id: Option<String>,
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Declarative variable extraction rules.
    pub rules: Vec<ErpFieldMappingRule>,
    /// Whether this mapping is active.
    pub enabled: bool,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Input payload for upserting Business Central webhook subscription renewal state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErpSubscriptionStateInput {
    /// Owning connector profile identifier.
    pub profile_id: String,
    /// Remote ERP subscription identifier.
    pub subscription_id: String,
    /// Subscribed ERP resource path (for example `api/v2.0/companies(...)/salesShipments`).
    pub resource: String,
    /// Public notification URL registered with the ERP.
    pub notification_url: String,
    /// Optional logical secret reference for `clientState` verification.
    #[serde(default)]
    pub client_state_ref: Option<String>,
    /// UTC RFC 3339 subscription expiration timestamp.
    pub expiration_date_time: String,
    /// UTC RFC 3339 timestamp of the last successful renewal, if any.
    #[serde(default)]
    pub last_renewed_at: Option<String>,
    /// Current renewal lifecycle status.
    #[serde(default)]
    pub last_renewal_status: ErpSubscriptionRenewalStatus,
    /// Last diagnostic error message, if any.
    #[serde(default)]
    pub last_error: Option<String>,
}

impl ErpSubscriptionStateInput {
    /// Validates subscription identifiers, URLs, and secret reference syntax.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when any field is empty or exceeds bounds.
    pub fn validate(&self) -> Result<(), EdgeError> {
        validate_non_empty_bounded("profile_id", &self.profile_id, MAX_ERP_NAME_LEN)?;
        validate_non_empty_bounded("subscription_id", &self.subscription_id, MAX_ERP_URL_LEN)?;
        validate_non_empty_bounded("resource", &self.resource, MAX_ERP_URL_LEN)?;
        validate_erp_url("notification_url", &self.notification_url)?;
        if let Some(secret_ref) = &self.client_state_ref {
            validate_secret_ref("client_state_ref", secret_ref)?;
        }
        validate_non_empty_bounded(
            "expiration_date_time",
            &self.expiration_date_time,
            MAX_ERP_NAME_LEN,
        )?;
        Ok(())
    }
}

/// Persisted row from `erp_subscription_state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErpSubscriptionStateRecord {
    /// Stable subscription state identifier (`esb_...`).
    pub id: String,
    /// Owning connector profile identifier.
    pub profile_id: String,
    /// Remote ERP subscription identifier.
    pub subscription_id: String,
    /// Subscribed ERP resource path.
    pub resource: String,
    /// Public notification URL registered with the ERP.
    pub notification_url: String,
    /// Optional logical secret reference for `clientState` verification.
    pub client_state_ref: Option<String>,
    /// UTC RFC 3339 subscription expiration timestamp.
    pub expiration_date_time: String,
    /// UTC RFC 3339 timestamp of the last successful renewal, if any.
    pub last_renewed_at: Option<String>,
    /// Current renewal lifecycle status.
    pub last_renewal_status: ErpSubscriptionRenewalStatus,
    /// Last diagnostic error message, if any.
    pub last_error: Option<String>,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Persisted row from `erp_idempotency_dedup`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErpDedupRecord {
    /// Owning connector profile identifier.
    pub profile_id: String,
    /// Composite deduplication key (such as `{SNDPRN}:{DOCNUM}` or F&SCM `EventId`).
    pub dedup_key: String,
    /// Zetik print job identifier originally dispatched for this key.
    pub job_id: String,
    /// Optional human-readable external reference (such as `IDoc` number or document code).
    pub external_ref: Option<String>,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
}

/// Outcome of an atomic ERP deduplication reservation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErpDedupReservation {
    /// Key was new and recorded for the first time.
    Inserted(ErpDedupRecord),
    /// Key already existed; callers must suppress duplicate printing.
    Duplicate(ErpDedupRecord),
}

/// Live status snapshot of one ERP connector profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErpConnectorStatus {
    /// Connector profile identifier.
    pub profile_id: String,
    /// Human-readable connector profile name.
    pub name: String,
    /// ERP family for this connector.
    pub connector_kind: ErpConnectorKind,
    /// Active transport mode.
    pub transport_mode: ErpTransportMode,
    /// Current health state.
    pub health: ErpConnectorHealth,
    /// UTC RFC 3339 timestamp of the last processed event or sync, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event_at: Option<String>,
    /// Cumulative error count since startup or last reset.
    pub error_count: u64,
    /// Last diagnostic error message, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// Snapshot of the ERP Bridge runtime served by `zetik-edge`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErpBridgeStatus {
    /// Whether an Enterprise ERP Bridge runtime is composed into this edge.
    pub enabled: bool,
    /// Live status entries for each configured connector profile.
    pub connectors: Vec<ErpConnectorStatus>,
}

/// Result of a bounded ERP connector test-connection probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErpTestConnectionResult {
    /// Connector profile identifier that was probed.
    pub profile_id: String,
    /// Whether the ERP endpoint responded cleanly.
    pub ok: bool,
    /// Round-trip probe duration in milliseconds.
    pub latency_ms: u64,
    /// Human-readable diagnostic summary.
    pub diagnostic: String,
}

/// Target connector family for an inbound ERP HTTP payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum ErpInboundKind {
    /// SAP S/4HANA or ECC `IDoc` XML-HTTP payload.
    SapIdoc,
    /// Microsoft Dynamics 365 Business Central webhook handshake or notification.
    DynamicsBcWebhook,
    /// Microsoft Dynamics 365 F&SCM Business Events JSON envelope.
    DynamicsFscmEvent,
}

/// Inbound ERP HTTP request forwarded from Edge routes to [`ErpBridgePort`].
///
/// Custom `Debug` redacts header values and raw payload bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct ErpInboundRequest {
    /// Target ERP inbound connector family.
    pub kind: ErpInboundKind,
    /// Connector profile identifier from the URL path.
    pub profile_id: String,
    /// Raw URL query string, if present.
    pub query: Option<String>,
    /// Lowercased HTTP request headers.
    pub headers: BTreeMap<String, String>,
    /// Bounded raw HTTP request body bytes.
    pub body: Vec<u8>,
}

impl fmt::Debug for ErpInboundRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ErpInboundRequest")
            .field("kind", &self.kind)
            .field("profile_id", &self.profile_id)
            .field("has_query", &self.query.is_some())
            .field("header_names", &self.headers.keys().collect::<Vec<_>>())
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// HTTP response produced by [`ErpBridgePort::handle_inbound`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErpInboundResponse {
    /// HTTP status code (for example `200`, `401`, `422`).
    pub status_code: u16,
    /// `Content-Type` header value (for example `application/json` or `text/plain; charset=utf-8`).
    pub content_type: String,
    /// Raw HTTP response body bytes.
    pub body: Vec<u8>,
}

/// Neutral port implemented by the Enterprise ERP Bridge runtime.
///
/// Community builds use [`DisabledErpBridgePort`].
pub trait ErpBridgePort: fmt::Debug + Send + Sync {
    /// Returns a live status snapshot of the bridge and its connectors.
    fn status(&self) -> ErpBridgeStatus;

    /// Reloads connector profiles and mappings after an ERP REST mutation.
    ///
    /// The default does nothing; Enterprise runtimes reconcile active workers.
    fn reload(&self) {}

    /// Runs a bounded connectivity probe for `profile_id`.
    fn test_connection<'a>(
        &'a self,
        profile_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<ErpTestConnectionResult, EdgeError>> + Send + 'a>> {
        let _ = profile_id;
        Box::pin(async {
            Err(EdgeError::Forbidden(
                "ERP Bridge requires the Enterprise edition".to_owned(),
            ))
        })
    }

    /// Processes an inbound ERP webhook or `IDoc` payload routed through `zetik-edge`.
    fn handle_inbound<'a>(
        &'a self,
        request: ErpInboundRequest,
    ) -> Pin<Box<dyn Future<Output = Result<ErpInboundResponse, EdgeError>> + Send + 'a>> {
        let _ = request;
        Box::pin(async {
            Err(EdgeError::Forbidden(
                "ERP Bridge requires the Enterprise edition".to_owned(),
            ))
        })
    }
}

/// Community default: no Enterprise ERP Bridge runtime is composed.
#[derive(Debug, Clone, Copy, Default)]
pub struct DisabledErpBridgePort;

impl ErpBridgePort for DisabledErpBridgePort {
    fn status(&self) -> ErpBridgeStatus {
        ErpBridgeStatus::default()
    }
}

const fn default_true() -> bool {
    true
}

fn default_empty_json_object() -> String {
    "{}".to_owned()
}

fn validate_non_empty_bounded(field: &str, value: &str, max_len: usize) -> Result<(), EdgeError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(EdgeError::BadRequest(format!("{field} must not be empty")));
    }
    if value.len() > max_len {
        return Err(EdgeError::BadRequest(format!(
            "{field} exceeds {max_len} bytes"
        )));
    }
    if value.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(EdgeError::BadRequest(format!(
            "{field} must not contain control characters"
        )));
    }
    Ok(())
}

fn validate_erp_url(field: &str, value: &str) -> Result<(), EdgeError> {
    validate_non_empty_bounded(field, value, MAX_ERP_URL_LEN)?;
    if !(value.starts_with("https://") || value.starts_with("http://") || value.starts_with('/')) {
        return Err(EdgeError::BadRequest(format!(
            "{field} must start with `https://`, `http://`, or `/`"
        )));
    }
    Ok(())
}

fn validate_secret_ref(field: &str, value: &str) -> Result<(), EdgeError> {
    validate_non_empty_bounded(field, value, MAX_ERP_SECRET_REF_LEN)?;
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(EdgeError::BadRequest(format!(
            "{field} must contain only ASCII letters, digits, `_`, or `-`"
        )));
    }
    Ok(())
}
