//! Domain models and REST DTOs for the `zetik-hub` control plane.

// Rust guideline compliant 2026-10-09

use std::fmt::{Debug, Display, Formatter};

use serde::{Deserialize, Serialize};
use zetik_compliance::SignatureMeaning;

use crate::error::HubError;
use crate::rbac::{Role, ScopeType};

/// Four-state canonical template lifecycle aligned with Zetik specification `00.1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LifecycleState {
    /// Editable draft not yet submitted for quality review.
    Draft,
    /// Frozen revision awaiting approval by a `QUALITY_APPROVER`.
    QaReview,
    /// Approved revision eligible for production printing.
    ApprovedProd,
    /// Retired revision no longer used for new production jobs.
    Retired,
}

impl LifecycleState {
    /// Canonical database and API string representation of this lifecycle state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::QaReview => "QA_REVIEW",
            Self::ApprovedProd => "APPROVED_PROD",
            Self::Retired => "RETIRED",
        }
    }

    /// Parses a canonical lifecycle state string.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `value` is not one of the four lifecycle states.
    pub fn parse(value: &str) -> Result<Self, HubError> {
        match value {
            "DRAFT" => Ok(Self::Draft),
            "QA_REVIEW" => Ok(Self::QaReview),
            "APPROVED_PROD" => Ok(Self::ApprovedProd),
            "RETIRED" => Ok(Self::Retired),
            other => Err(HubError::InvalidInput(format!(
                "unknown lifecycle_state: {other}"
            ))),
        }
    }

    /// Returns whether transitioning from `self` to `target` is valid.
    #[must_use]
    pub const fn can_transition_to(self, target: Self) -> bool {
        matches!(
            (self, target),
            (Self::Draft, Self::QaReview | Self::Retired)
                | (Self::QaReview, Self::ApprovedProd | Self::Draft)
                | (Self::ApprovedProd, Self::Retired)
        )
    }
}

impl Display for LifecycleState {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Top-level tenant organization record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TenantRecord {
    /// Unique tenant identifier.
    pub id: String,
    /// URL-safe unique tenant slug.
    pub slug: String,
    /// Human-readable organization name.
    pub name: String,
    /// Lifecycle status (`ACTIVE` or `SUSPENDED`).
    pub status: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Request payload to create a tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTenantRequest {
    /// URL-safe unique tenant slug.
    pub slug: String,
    /// Human-readable organization name.
    pub name: String,
}

/// Request payload to update a tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateTenantRequest {
    /// Optional updated organization name.
    pub name: Option<String>,
    /// Optional updated status (`ACTIVE` or `SUSPENDED`).
    pub status: Option<String>,
}

/// Factory site belonging to a tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteRecord {
    /// Unique site identifier.
    pub id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Site slug unique within its tenant.
    pub slug: String,
    /// Human-readable site name.
    pub name: String,
    /// IANA timezone identifier for the site.
    pub timezone: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Request payload to create a site under a tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSiteRequest {
    /// Site slug unique within the tenant.
    pub slug: String,
    /// Human-readable site name.
    pub name: String,
    /// Optional IANA timezone (defaults to `UTC`).
    pub timezone: Option<String>,
}

/// Request payload to update a site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSiteRequest {
    /// Optional updated site name.
    pub name: Option<String>,
    /// Optional updated IANA timezone.
    pub timezone: Option<String>,
}

/// Production line belonging to a site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineRecord {
    /// Unique production line identifier.
    pub id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Owning site identifier.
    pub site_id: String,
    /// Line slug unique within its site.
    pub slug: String,
    /// Human-readable line name.
    pub name: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Request payload to create a production line under a site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateLineRequest {
    /// Line slug unique within the site.
    pub slug: String,
    /// Human-readable line name.
    pub name: String,
}

/// Request payload to update a production line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateLineRequest {
    /// Optional updated line name.
    pub name: Option<String>,
}

/// Managed Edge node registered under a site and optional production line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeNodeRecord {
    /// Unique edge node identifier.
    pub id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Owning site identifier.
    pub site_id: String,
    /// Optional assigned production line identifier.
    pub line_id: Option<String>,
    /// Hostname reported by the edge appliance.
    pub hostname: String,
    /// Human-readable display name.
    pub display_name: String,
    /// Enrollment and operational status (`PENDING`, `ACTIVE`, `REVOKED`).
    pub status: String,
    /// Optional SHA-256 fingerprint of the node mTLS certificate.
    pub cert_fingerprint_sha256: Option<String>,
    /// Optional RFC 3339 timestamp of the last heartbeat.
    pub last_seen_at: Option<String>,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Request payload to register an edge node under a site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateEdgeNodeRequest {
    /// Optional production line identifier within the same site.
    pub line_id: Option<String>,
    /// Hostname of the edge appliance.
    pub hostname: String,
    /// Human-readable display name.
    pub display_name: String,
}

/// Request payload to update an edge node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateEdgeNodeRequest {
    /// Optional updated production line assignment.
    pub line_id: Option<String>,
    /// Optional updated display name.
    pub display_name: Option<String>,
    /// Optional updated operational status (`PENDING`, `ACTIVE`, `REVOKED`).
    pub status: Option<String>,
}

/// Printer pool scoped to a site and optional line and edge node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrinterPoolRecord {
    /// Unique printer pool identifier.
    pub id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Owning site identifier.
    pub site_id: String,
    /// Optional owning production line identifier.
    pub line_id: Option<String>,
    /// Optional edge node hosting this printer pool.
    pub edge_node_id: Option<String>,
    /// Pool name unique within its site.
    pub name: String,
    /// Failover policy (`ACTIVE_STANDBY` or `LOAD_BALANCED`).
    pub failover_policy: String,
    /// Maximum concurrent in-flight print jobs.
    pub max_in_flight: i32,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Request payload to create a printer pool under a site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePrinterPoolRequest {
    /// Optional production line identifier within the same site.
    pub line_id: Option<String>,
    /// Optional edge node identifier within the same site.
    pub edge_node_id: Option<String>,
    /// Pool name unique within the site.
    pub name: String,
    /// Optional failover policy (defaults to `ACTIVE_STANDBY`).
    pub failover_policy: Option<String>,
    /// Optional maximum concurrent in-flight jobs (defaults to `1`).
    pub max_in_flight: Option<i32>,
}

/// Request payload to update a printer pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdatePrinterPoolRequest {
    /// Optional updated pool name.
    pub name: Option<String>,
    /// Optional updated failover policy.
    pub failover_policy: Option<String>,
    /// Optional updated maximum concurrent in-flight jobs.
    pub max_in_flight: Option<i32>,
}

/// Control-plane user principal record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserRecord {
    /// Unique user identifier.
    pub id: String,
    /// Unique login username.
    pub username: String,
    /// Human-readable display name.
    pub display_name: String,
    /// Optional email address.
    pub email: Option<String>,
    /// Whether this account is the encrypted local break-glass administrator.
    pub is_break_glass: bool,
    /// Whether the account is disabled.
    pub disabled: bool,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Request payload to create a control-plane user account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateUserRequest {
    /// Unique login username.
    pub username: String,
    /// Human-readable display name.
    pub display_name: String,
    /// Optional email address.
    pub email: Option<String>,
}

/// RBAC role assignment binding a user, role, and hierarchy scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RbacAssignmentRecord {
    /// Unique assignment identifier.
    pub id: String,
    /// User receiving the role.
    pub user_id: String,
    /// Assigned canonical RBAC role.
    pub role: Role,
    /// Hierarchy level of the assignment.
    pub scope_type: ScopeType,
    /// Target identifier (`*` for `GLOBAL`, or tenant/site/line ID).
    pub scope_id: String,
    /// Principal ID that granted this assignment.
    pub granted_by: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
}

/// Request payload to grant an RBAC role at a hierarchy scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateRbacAssignmentRequest {
    /// User identifier receiving the role.
    pub user_id: String,
    /// Canonical RBAC role to grant.
    pub role: Role,
    /// Hierarchy level of the grant.
    pub scope_type: ScopeType,
    /// Target identifier (`*` for `GLOBAL`, or tenant/site/line ID).
    pub scope_id: String,
}

/// Label template metadata scoped to a tenant and optional site or line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateRecord {
    /// Unique template identifier.
    pub id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Optional owning site identifier.
    pub site_id: Option<String>,
    /// Optional owning production line identifier.
    pub line_id: Option<String>,
    /// Template slug unique within the tenant.
    pub slug: String,
    /// Human-readable template name.
    pub name: String,
    /// Free-text description.
    pub description: String,
    /// Optional currently active approved commit identifier.
    pub active_commit_id: Option<String>,
    /// Current four-state lifecycle of the template.
    pub lifecycle_state: LifecycleState,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Request payload to create a template under a tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTemplateRequest {
    /// Optional site scope within the tenant.
    pub site_id: Option<String>,
    /// Optional production line scope within the site.
    pub line_id: Option<String>,
    /// Template slug unique within the tenant.
    pub slug: String,
    /// Human-readable template name.
    pub name: String,
    /// Optional template description.
    pub description: Option<String>,
}

/// Immutable template revision addressed by its 64-byte `SHA-512` digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateCommitRecord {
    /// Unique template commit identifier.
    pub id: String,
    /// Parent template identifier.
    pub template_id: String,
    /// Optional predecessor commit identifier.
    pub parent_commit_id: Option<String>,
    /// Lowercase 128-character hex encoding of the 64-byte `SHA-512` content hash.
    pub content_hash_hex: String,
    /// Current four-state lifecycle of this commit.
    pub lifecycle_state: LifecycleState,
    /// Principal identifier of the commit author.
    pub author_id: String,
    /// Human-readable commit message.
    pub commit_message: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
}

/// Request payload to create an immutable template commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTemplateCommitRequest {
    /// Optional predecessor commit identifier.
    pub parent_commit_id: Option<String>,
    /// Canonical IR payload bytes serialized as UTF-8 JSON or raw bytes.
    pub ir_payload: String,
    /// Optional human-readable commit message.
    pub commit_message: Option<String>,
}

/// Request payload to transition a template or fragment commit's lifecycle state.
///
/// Governed transitions (`QA_REVIEW -> APPROVED_PROD`, `QA_REVIEW -> DRAFT`,
/// `APPROVED_PROD -> RETIRED`) require `signature_meaning`, a `reason` of at least
/// [`zetik_compliance::MIN_REGULATORY_REASON_CHARS`] trimmed characters, and a fresh
/// single-use `reauth_token` bound to the actor, commit, and target state.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransitionTemplateCommitRequest {
    /// Desired target lifecycle state.
    pub target_state: LifecycleState,
    /// Compliance justification or review reason (mandatory for governed transitions).
    pub reason: Option<String>,
    /// Enumerated meaning of the electronic signature (mandatory for governed transitions).
    #[serde(default)]
    pub signature_meaning: Option<SignatureMeaning>,
    /// Single-use step-up re-authentication token (redacted in `Debug` output).
    #[serde(default)]
    pub reauth_token: Option<String>,
}

impl Debug for TransitionTemplateCommitRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransitionTemplateCommitRequest")
            .field("target_state", &self.target_state)
            .field("reason", &self.reason)
            .field("signature_meaning", &self.signature_meaning)
            .field(
                "reauth_token",
                &self.reauth_token.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Append-only central audit ledger record chained via 64-byte `SHA-512`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditLedgerEntry {
    /// Strictly monotonic ledger sequence number.
    pub seq_no: i64,
    /// Unique event identifier.
    pub event_id: String,
    /// Structured event type identifier.
    pub event_type: String,
    /// RFC 3339 event timestamp.
    pub occurred_at: String,
    /// Principal identifier that triggered the event.
    pub actor_id: String,
    /// Principal category (`BREAK_GLASS`, `USER`, `SYSTEM`).
    pub actor_kind: String,
    /// JSON-serialized event metadata payload.
    pub payload_json: String,
    /// Hex-encoded 64-byte `SHA-512` hash of the previous ledger entry.
    pub prev_entry_hash_hex: String,
    /// Hex-encoded 64-byte `SHA-512` hash of this ledger entry.
    pub entry_hash_hex: String,
}

/// Health check response payload for `GET /healthz`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    /// Service health status (`ok`).
    pub status: String,
    /// Ordered list of applied PostgreSQL migration versions.
    pub migrations: Vec<u32>,
}

/// Request payload to bootstrap the encrypted local break-glass administrator.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakGlassBootstrapRequest {
    /// Username for the break-glass administrator account.
    pub username: String,
    /// Initial break-glass password (redacted in `Debug` output).
    pub password: String,
}

impl Debug for BreakGlassBootstrapRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BreakGlassBootstrapRequest")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// Request payload to authenticate as the local break-glass administrator.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakGlassLoginRequest {
    /// Break-glass administrator username.
    pub username: String,
    /// Break-glass administrator password (redacted in `Debug` output).
    pub password: String,
}

impl Debug for BreakGlassLoginRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BreakGlassLoginRequest")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

/// Request payload to rotate the local break-glass administrator password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakGlassRotateRequest {
    /// Current break-glass password (redacted in `Debug` output).
    pub current_password: String,
    /// Replacement break-glass password (redacted in `Debug` output).
    pub new_password: String,
}

impl Debug for BreakGlassRotateRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BreakGlassRotateRequest")
            .field("current_password", &"[REDACTED]")
            .field("new_password", &"[REDACTED]")
            .finish()
    }
}

/// Issued bearer session token with redacted `Debug` formatting.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthSessionToken {
    /// Opaque bearer token (redacted in `Debug` output).
    pub token: String,
    /// Authenticated user identifier.
    pub user_id: String,
    /// Whether this session belongs to the break-glass administrator.
    pub is_break_glass: bool,
    /// RFC 3339 expiration timestamp.
    pub expires_at: String,
}

impl Debug for AuthSessionToken {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthSessionToken")
            .field("token", &"[REDACTED]")
            .field("user_id", &self.user_id)
            .field("is_break_glass", &self.is_break_glass)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// Reusable template fragment scoped to a tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FragmentRecord {
    /// Unique fragment identifier.
    pub id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Unique fragment slug within the tenant.
    pub slug: String,
    /// Human-readable fragment name.
    pub name: String,
    /// Currently active fragment commit identifier, if any.
    pub active_commit_id: Option<String>,
    /// Current four-state lifecycle of this fragment.
    pub lifecycle_state: LifecycleState,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Request payload to create a reusable fragment under a tenant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateFragmentRequest {
    /// Unique fragment slug within the tenant.
    pub slug: String,
    /// Human-readable fragment name.
    pub name: String,
}

/// Immutable fragment commit addressed by 64-byte `SHA-512` `content_hash`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FragmentCommitRecord {
    /// Unique fragment commit identifier.
    pub id: String,
    /// Parent fragment identifier.
    pub fragment_id: String,
    /// Optional parent commit identifier.
    pub parent_commit_id: Option<String>,
    /// 128-character lowercase hex `SHA-512` content hash.
    pub content_hash_hex: String,
    /// Four-state lifecycle of this fragment commit.
    pub lifecycle_state: LifecycleState,
    /// Author user identifier.
    pub author_id: String,
    /// Commit message.
    pub commit_message: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
}

/// Request payload to create a fragment commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateFragmentCommitRequest {
    /// Optional parent fragment commit identifier.
    pub parent_commit_id: Option<String>,
    /// Canonical IR JSON payload bytes as UTF-8 string.
    pub ir_payload: String,
    /// Optional commit message.
    pub commit_message: Option<String>,
    /// Whether to activate this commit on the parent fragment.
    pub activate: bool,
}

/// Scoped RBAC role assignment returned by `GET /api/v1/auth/me`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthMeAssignment {
    /// Assigned canonical RBAC role.
    pub role: Role,
    /// Hierarchy level of the assignment.
    pub scope_type: ScopeType,
    /// Target identifier (`*` for `GLOBAL`, or tenant/site/line ID).
    pub scope_id: String,
}

/// Authenticated principal summary returned by `GET /api/v1/auth/me`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthMeResponse {
    /// Authenticated user identifier.
    pub user_id: String,
    /// Authenticated login username.
    pub username: String,
    /// Whether this session belongs to the local break-glass administrator.
    pub is_break_glass: bool,
    /// Effective RBAC role assignments for this principal.
    pub assignments: Vec<AuthMeAssignment>,
}

/// Public non-secret SSO provider summary exposed on the login screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicSsoProviderSummary {
    /// Unique SSO provider identifier.
    pub id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// URL-safe provider slug.
    pub slug: String,
    /// Human-readable provider display name.
    pub display_name: String,
    /// Protocol connector type (`OIDC`, `SAML2`, or `LDAP`).
    pub provider_type: String,
}

/// Public authentication discovery payload returned by `GET /api/v1/auth/providers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicAuthDiscoveryResponse {
    /// Whether the local break-glass administrator has already been bootstrapped.
    pub break_glass_bootstrapped: bool,
    /// Enabled Enterprise SSO providers available for interactive sign-in.
    pub providers: Vec<PublicSsoProviderSummary>,
}
