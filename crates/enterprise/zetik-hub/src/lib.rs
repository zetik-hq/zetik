//! Multi-site central control plane, PostgreSQL persistence, and offline serial leases.

// Rust guideline compliant 2026-10-09

mod config;
mod error;
mod migrations;
mod models;
mod rbac;
mod serial_leases;
mod server;
mod store;
mod store_org;
mod tls;

#[doc(inline)]
pub use config::{
    DEFAULT_HUB_BIND_ADDR, DEFAULT_MAX_POOL_SIZE, DEFAULT_MAX_REQUEST_BODY_BYTES,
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
pub use rbac::{RbacAction, Role, ScopeTarget, ScopeType, is_authorized, scope_covers};
#[doc(inline)]
pub use serial_leases::{
    AllocateSerialLeaseRequest, CloseLeaseDisposition, CloseSerialLeaseRequest,
    CreateSerialPoolRequest, DEFAULT_LEASE_ADVISORY_TTL_SECS, DEFAULT_SLICE_SIZE,
    DEFAULT_WATERMARK_PCT, MAX_CLOSE_REASON_LEN, MAX_SERIAL_POOL_NAME_LEN, MAX_SERIAL_PREFIX_LEN,
    MigrateStandalonePoolRequest, MigrateStandalonePoolResponse, SerialLeaseRecord,
    SerialLeaseStatus, SerialPoolMigrationRecord, SerialPoolRecord, SerialScheme,
};
#[doc(inline)]
pub use server::{HubServer, HubServerHandle};
#[doc(inline)]
pub use store::{AuthenticatedPrincipal, HubStore, MIN_BREAK_GLASS_PASSWORD_LEN};
#[doc(inline)]
pub use tls::{PureRustTlsSummary, verify_pure_rust_tls_provider};
