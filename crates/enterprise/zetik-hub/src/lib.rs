//! Multi-site central control plane, PostgreSQL persistence, and offline serial leases.

// Rust guideline compliant 2026-12-11

mod compliance_key;
mod compliance_view;
mod config;
mod error;
mod four_eyes;
mod grpc_sync;
mod inspection;
mod ledger_ingest;
mod license;
mod migrations;
mod models;
mod outbox;
mod pki;
mod pki_store;
mod qualification;
mod rbac;
mod s3_worm;
mod serial_leases;
mod server;
mod sso;
mod sso_ldap;
mod sso_oidc;
mod sso_saml;
mod store;
mod store_org;
mod tls;
mod ui_assets;

#[doc(inline)]
pub use compliance_key::{ComplianceSigner, EncryptedCompositeComplianceSigner};
#[doc(inline)]
pub use compliance_view::{
    BoundingBoxView, ComplianceChangeView, ComplianceDiffResponse, FragmentCommitPayloadResponse,
    TemplateCommitPayloadResponse,
};
#[doc(inline)]
pub use config::{
    DEFAULT_ENROLLMENT_TOKEN_TTL_SECS, DEFAULT_HUB_BIND_ADDR, DEFAULT_LEAF_CERT_VALIDITY_DAYS,
    DEFAULT_MAX_POOL_SIZE, DEFAULT_MAX_REQUEST_BODY_BYTES, DEFAULT_RENEWAL_WINDOW_DAYS,
    DEFAULT_SESSION_TTL_SECS, HubConfig, PgTlsMode,
};
#[doc(inline)]
pub use error::HubError;
#[doc(inline)]
pub use four_eyes::{
    LocalReauthRequest, MAX_REAUTH_FAILURES, MIN_COMPLIANCE_PIN_LEN, REAUTH_FAILURE_WINDOW_SECS,
    REAUTH_LOCKOUT_SECS, REAUTH_TOKEN_TTL_SECS, ReauthTarget, ReauthTokenResponse,
    SetCompliancePinRequest,
};
#[doc(inline)]
pub use grpc_sync::{
    ClientHelloMsg, ClientSyncPayload, CursorAckMsg, EDGE_SYNC_GRPC_PATH, EdgeSyncCursorRecord,
    FragmentBundleMsg, GRPC_SYNC_WIRE_VERSION, HeartbeatAckMsg, HeartbeatMsg, HubGrpcSyncConfig,
    HubGrpcSyncHandle, HubGrpcSyncServer, LedgerSegmentAckMsg, MAX_GRPC_SYNC_MESSAGE_BYTES,
    MigrateStandalonePoolMsg, MigrationAckMsg, PushRangeLeaseMsg, PushTemplateBundleMsg,
    RenewCertificateMsg, RenewedCertificateMsg, RequestRangeLeaseMsg, ServerHelloMsg,
    ServerSyncPayload, SyncClientMessage, SyncErrorMsg, SyncServerMessage, UploadLedgerSegmentMsg,
    WireFrame, unwrap_cnsa_wire_frame, wrap_cnsa_wire_frame,
};
#[doc(inline)]
pub use inspection::{
    DUPLICATE_SOURCE_COMMIT_IR, DUPLICATE_SOURCE_RENDERED_PREVIEW, INDEXED_PRINT_EVENT_TYPES,
    InspectionDossier, InspectionRecord, InspectionSearchQuery, InspectionSearchResponse,
    LabelDuplicate, LedgerAnchor, MAX_INSPECTION_RESULTS, VerifiedApproval,
};
#[doc(inline)]
pub use ledger_ingest::{
    EdgeLedgerEntryDto, EdgeLedgerEntryRecord, EdgeLedgerSealDto, EdgeLedgerSegmentRecord,
    EdgeLedgerVerificationReport, IngestLedgerSegmentResult, LedgerIngestionEvent,
    LedgerIngestionHook, LedgerSegmentPayload, MAX_LEDGER_SEGMENT_COMPRESSED_BYTES,
    MAX_LEDGER_SEGMENT_DECOMPRESSED_BYTES, compress_ledger_segment_zstd, decompress_zstd_bounded,
};
#[doc(inline)]
pub use license::{
    HUB_LICENSE_SYSTEM_ACTOR, HubDelegationResponse, HubFountainFrameResponse, HubFountainProgress,
    HubHostSignalSource, HubLicense, HubLicenseConfig, HubLicenseView, spawn_hub_license_upkeep,
};
#[doc(inline)]
pub use migrations::{HUB_MIGRATIONS, HubMigration};
#[doc(inline)]
pub use models::{
    AuditLedgerEntry, AuthMeAssignment, AuthMeResponse, AuthSessionToken,
    BreakGlassBootstrapRequest, BreakGlassLoginRequest, BreakGlassRotateRequest,
    CreateEdgeNodeRequest, CreateFragmentCommitRequest, CreateFragmentRequest, CreateLineRequest,
    CreatePrinterPoolRequest, CreateRbacAssignmentRequest, CreateSiteRequest,
    CreateTemplateCommitRequest, CreateTemplateRequest, CreateTenantRequest, CreateUserRequest,
    EdgeNodeRecord, FragmentCommitRecord, FragmentRecord, HealthResponse, LifecycleState,
    LineRecord, PrinterPoolRecord, PublicAuthDiscoveryResponse, PublicSsoProviderSummary,
    RbacAssignmentRecord, SiteRecord, TemplateCommitRecord, TemplateRecord, TenantRecord,
    TransitionTemplateCommitRequest, UpdateEdgeNodeRequest, UpdateLineRequest,
    UpdatePrinterPoolRequest, UpdateSiteRequest, UpdateTenantRequest, UserRecord,
};
#[doc(inline)]
pub use outbox::{
    EnqueueRenderedPreviewRequest, MAX_OUTBOX_PAYLOAD_BYTES, OutboxArtifactKind,
    OutboxDispatchReport, OutboxStatus, S3ArchiveOutboxRecord,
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
pub use s3_worm::{
    DEFAULT_WORM_RETENTION_DAYS, FakeWormObjectInfo, GetObjectResult, MAX_S3_RESPONSE_BODY_BYTES,
    ObjectLockMode, PutObjectResult, S3WormClient, S3WormConfig, S3WormFakeHandle,
    WormDeploymentProfile,
};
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
pub use sso::{
    CreateIdpGroupMappingRequest, CreateSsoProviderRequest, IdpGroupMappingRecord,
    LdapProviderConfig, LdapTlsMode, MAX_SAML_CERTS_PER_PROVIDER, OidcProviderConfig,
    Saml2ProviderConfig, SsoAuthenticatedIdentity, SsoLoginResponse, SsoProviderRecord,
    SsoProviderType, UpdateSsoProviderRequest,
};
#[doc(inline)]
pub use sso_ldap::{
    LDAP_STARTTLS_OID, LdapLoginRequest, MAX_LDAP_MESSAGE_BYTES, MAX_LDAP_PASSWORD_LEN,
    MAX_LDAP_SEARCH_ENTRIES, MAX_LDAP_USERNAME_LEN,
};
#[doc(inline)]
pub use sso_oidc::{OidcAuthorizeRequest, OidcAuthorizeResponse, OidcCallbackRequest};
#[doc(inline)]
pub use sso_saml::{
    MAX_SAML_GROUPS_PER_ASSERTION, MAX_SAML_RESPONSE_B64_BYTES, MAX_SAML_RESPONSE_XML_BYTES,
    SAML_AUTHN_REQUEST_TTL_SECS, SAML_CLOCK_SKEW_SECS, SamlAcsRequest, SamlAuthnInitRequest,
    SamlAuthnInitResponse,
};
#[doc(inline)]
pub use store::{AuthenticatedPrincipal, HubStore, MIN_BREAK_GLASS_PASSWORD_LEN};
#[doc(inline)]
pub use tls::{PureRustTlsSummary, verify_pure_rust_tls_provider};
#[doc(inline)]
pub use zetik_compliance::{ApprovalTargetKind, ReauthMethod, SignatureMeaning};
