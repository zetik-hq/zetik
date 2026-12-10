//! Multi-site central control plane, PostgreSQL persistence, and offline serial leases.

// Rust guideline compliant 2026-10-09

mod config;
mod error;
mod migrations;
mod models;
mod pki;
mod pki_store;
mod rbac;
mod server;
mod store;
mod store_org;
mod tls;

#[doc(inline)]
pub use config::{
    DEFAULT_ENROLLMENT_TOKEN_TTL_SECS, DEFAULT_HUB_BIND_ADDR, DEFAULT_LEAF_CERT_VALIDITY_DAYS,
    DEFAULT_MAX_POOL_SIZE, DEFAULT_MAX_REQUEST_BODY_BYTES, DEFAULT_RENEWAL_WINDOW_DAYS,
    DEFAULT_SESSION_TTL_SECS, HubConfig, PgTlsMode,
};
#[doc(inline)]
pub use error::HubError;
#[doc(inline)]
pub use migrations::{HUB_MIGRATIONS, HubMigration};
#[doc(inline)]
pub use models::{
    AuditLedgerEntry, AuthSessionToken, BreakGlassBootstrapRequest, BreakGlassLoginRequest,
    BreakGlassRotateRequest, CreateEdgeNodeRequest, CreateLineRequest, CreatePrinterPoolRequest,
    CreateRbacAssignmentRequest, CreateSiteRequest, CreateTemplateCommitRequest,
    CreateTemplateRequest, CreateTenantRequest, CreateUserRequest, EdgeNodeRecord, HealthResponse,
    LifecycleState, LineRecord, PrinterPoolRecord, RbacAssignmentRecord, SiteRecord,
    TemplateCommitRecord, TemplateRecord, TenantRecord, TransitionTemplateCommitRequest,
    UpdateEdgeNodeRequest, UpdateLineRequest, UpdatePrinterPoolRequest, UpdateSiteRequest,
    UpdateTenantRequest, UserRecord,
};
#[doc(inline)]
pub use pki::{
    AddByoCaRequest, ByoCaAnchorRecord, CaSigner, EDGE_SAN_URI_PREFIX, EdgeClientIdentity,
    EncryptedEd25519CaSigner, EnrollEdgeRequest, EnrollEdgeResponse, HubCaInfo,
    HubMtlsClientConfig, HubMtlsClientConnection, HubMtlsServer, HubMtlsServerHandle,
    IssuedEnrollmentToken, MAX_CA_PEM_BYTES, MAX_CERT_DER_BYTES, MAX_ENROLLMENT_TOKEN_TTL_SECS,
    MintEnrollmentTokenRequest, RenewCertificateRequest, RenewCertificateResponse,
    RevokeEdgeNodeRequest, RevokedNodeRecord, extract_edge_node_id_from_cert_der,
};
#[doc(inline)]
pub use rbac::{RbacAction, Role, ScopeTarget, ScopeType, is_authorized, scope_covers};
#[doc(inline)]
pub use server::{HubServer, HubServerHandle};
#[doc(inline)]
pub use store::{AuthenticatedPrincipal, HubStore, MIN_BREAK_GLASS_PASSWORD_LEN};
#[doc(inline)]
pub use tls::{PureRustTlsSummary, verify_pure_rust_tls_provider};
