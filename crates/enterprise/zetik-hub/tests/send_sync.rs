//! Compile-time `Send + Sync`, redacted `Debug`, pure-Rust TLS, and RBAC matrix tests.

use zetik_hub::{
    AllocateSerialLeaseRequest, AuditLedgerEntry, AuthSessionToken, AuthenticatedPrincipal,
    BreakGlassBootstrapRequest, BreakGlassLoginRequest, BreakGlassRotateRequest,
    CloseLeaseDisposition, CloseSerialLeaseRequest, CreateEdgeNodeRequest, CreateLineRequest,
    CreatePrinterPoolRequest, CreateRbacAssignmentRequest, CreateSerialPoolRequest,
    CreateSiteRequest, CreateTemplateCommitRequest, CreateTemplateRequest, CreateTenantRequest,
    CreateUserRequest, EdgeLedgerEntryDto, EdgeLedgerEntryRecord, EdgeLedgerSealDto,
    EdgeLedgerSegmentRecord, EdgeLedgerVerificationReport, EdgeNodeRecord,
    EnqueueRenderedPreviewRequest, FakeWormObjectInfo, GetObjectResult, HealthResponse, HubConfig,
    HubError, HubMigration, HubServer, HubServerHandle, HubStore, IngestLedgerSegmentResult,
    LedgerIngestionEvent, LedgerSegmentPayload, LifecycleState, LineRecord,
    MigrateStandalonePoolRequest, MigrateStandalonePoolResponse, ObjectLockMode,
    OutboxArtifactKind, OutboxDispatchReport, OutboxStatus, PgTlsMode, PrinterPoolRecord,
    PureRustTlsSummary, PutObjectResult, RbacAction, RbacAssignmentRecord, Role,
    S3ArchiveOutboxRecord, S3WormClient, S3WormConfig, S3WormFakeHandle, ScopeTarget, ScopeType,
    SerialLeaseRecord, SerialLeaseStatus, SerialPoolMigrationRecord, SerialPoolRecord,
    SerialScheme, SiteRecord, TemplateCommitRecord, TemplateRecord, TenantRecord,
    TransitionTemplateCommitRequest, UpdateEdgeNodeRequest, UpdateLineRequest,
    UpdatePrinterPoolRequest, UpdateSiteRequest, UpdateTenantRequest, UserRecord,
    WormDeploymentProfile, is_authorized, verify_pure_rust_tls_provider,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<AllocateSerialLeaseRequest>();
    assert_send_sync::<AuditLedgerEntry>();
    assert_send_sync::<AuthSessionToken>();
    assert_send_sync::<AuthenticatedPrincipal>();
    assert_send_sync::<BreakGlassBootstrapRequest>();
    assert_send_sync::<BreakGlassLoginRequest>();
    assert_send_sync::<BreakGlassRotateRequest>();
    assert_send_sync::<CloseLeaseDisposition>();
    assert_send_sync::<CloseSerialLeaseRequest>();
    assert_send_sync::<CreateEdgeNodeRequest>();
    assert_send_sync::<CreateLineRequest>();
    assert_send_sync::<CreatePrinterPoolRequest>();
    assert_send_sync::<CreateRbacAssignmentRequest>();
    assert_send_sync::<CreateSerialPoolRequest>();
    assert_send_sync::<CreateSiteRequest>();
    assert_send_sync::<CreateTemplateCommitRequest>();
    assert_send_sync::<CreateTemplateRequest>();
    assert_send_sync::<CreateTenantRequest>();
    assert_send_sync::<CreateUserRequest>();
    assert_send_sync::<EdgeLedgerEntryDto>();
    assert_send_sync::<EdgeLedgerEntryRecord>();
    assert_send_sync::<EdgeLedgerSealDto>();
    assert_send_sync::<EdgeLedgerSegmentRecord>();
    assert_send_sync::<EdgeLedgerVerificationReport>();
    assert_send_sync::<EdgeNodeRecord>();
    assert_send_sync::<EnqueueRenderedPreviewRequest>();
    assert_send_sync::<FakeWormObjectInfo>();
    assert_send_sync::<GetObjectResult>();
    assert_send_sync::<HealthResponse>();
    assert_send_sync::<HubConfig>();
    assert_send_sync::<HubError>();
    assert_send_sync::<HubMigration>();
    assert_send_sync::<HubServer>();
    assert_send_sync::<HubServerHandle>();
    assert_send_sync::<HubStore>();
    assert_send_sync::<IngestLedgerSegmentResult>();
    assert_send_sync::<LedgerIngestionEvent>();
    assert_send_sync::<LedgerSegmentPayload>();
    assert_send_sync::<LifecycleState>();
    assert_send_sync::<LineRecord>();
    assert_send_sync::<MigrateStandalonePoolRequest>();
    assert_send_sync::<MigrateStandalonePoolResponse>();
    assert_send_sync::<ObjectLockMode>();
    assert_send_sync::<OutboxArtifactKind>();
    assert_send_sync::<OutboxDispatchReport>();
    assert_send_sync::<OutboxStatus>();
    assert_send_sync::<PgTlsMode>();
    assert_send_sync::<PrinterPoolRecord>();
    assert_send_sync::<PureRustTlsSummary>();
    assert_send_sync::<PutObjectResult>();
    assert_send_sync::<RbacAction>();
    assert_send_sync::<RbacAssignmentRecord>();
    assert_send_sync::<Role>();
    assert_send_sync::<S3ArchiveOutboxRecord>();
    assert_send_sync::<S3WormClient>();
    assert_send_sync::<S3WormConfig>();
    assert_send_sync::<S3WormFakeHandle>();
    assert_send_sync::<ScopeTarget>();
    assert_send_sync::<ScopeType>();
    assert_send_sync::<SerialLeaseRecord>();
    assert_send_sync::<SerialLeaseStatus>();
    assert_send_sync::<SerialPoolMigrationRecord>();
    assert_send_sync::<SerialPoolRecord>();
    assert_send_sync::<SerialScheme>();
    assert_send_sync::<SiteRecord>();
    assert_send_sync::<TemplateCommitRecord>();
    assert_send_sync::<TemplateRecord>();
    assert_send_sync::<TenantRecord>();
    assert_send_sync::<TransitionTemplateCommitRequest>();
    assert_send_sync::<UpdateEdgeNodeRequest>();
    assert_send_sync::<UpdateLineRequest>();
    assert_send_sync::<UpdatePrinterPoolRequest>();
    assert_send_sync::<UpdateSiteRequest>();
    assert_send_sync::<UpdateTenantRequest>();
    assert_send_sync::<UserRecord>();
    assert_send_sync::<WormDeploymentProfile>();
}

#[test]
fn secret_types_redact_debug_output() {
    let config = HubConfig::new("postgres://zetik:super-secret-db-pass@127.0.0.1:55432/zetik");
    let config_dbg = format!("{config:?}");
    assert!(!config_dbg.contains("super-secret-db-pass"));
    assert!(config_dbg.contains("[REDACTED]"));

    let bootstrap = BreakGlassBootstrapRequest {
        username: "admin".to_owned(),
        password: "bootstrap-secret-password-99".to_owned(),
    };
    let bootstrap_dbg = format!("{bootstrap:?}");
    assert!(!bootstrap_dbg.contains("bootstrap-secret-password-99"));
    assert!(bootstrap_dbg.contains("[REDACTED]"));

    let login = BreakGlassLoginRequest {
        username: "admin".to_owned(),
        password: "login-secret-password-88".to_owned(),
    };
    let login_dbg = format!("{login:?}");
    assert!(!login_dbg.contains("login-secret-password-88"));
    assert!(login_dbg.contains("[REDACTED]"));

    let rotate = BreakGlassRotateRequest {
        current_password: "old-secret-password-77".to_owned(),
        new_password: "new-secret-password-66".to_owned(),
    };
    let rotate_dbg = format!("{rotate:?}");
    assert!(!rotate_dbg.contains("old-secret-password-77"));
    assert!(!rotate_dbg.contains("new-secret-password-66"));
    assert!(rotate_dbg.contains("[REDACTED]"));

    let token = AuthSessionToken {
        token: "zhub_secret_bearer_token_value".to_owned(),
        user_id: "usr_1".to_owned(),
        is_break_glass: true,
        expires_at: "2026-12-10T20:00:00Z".to_owned(),
    };
    let token_dbg = format!("{token:?}");
    assert!(!token_dbg.contains("zhub_secret_bearer_token_value"));
    assert!(token_dbg.contains("[REDACTED]"));

    let mut s3_cfg = S3WormConfig::production(
        "https://s3.eu-west-1.example.invalid",
        "eu-west-1",
        "zetik-worm",
        "AKIAZETIK",
        "s3-super-secret-key-999",
    );
    s3_cfg.ca_pem =
        Some("-----BEGIN CERTIFICATE-----\nSECRET_CA\n-----END CERTIFICATE-----".to_owned());
    let s3_dbg = format!("{s3_cfg:?}");
    assert!(!s3_dbg.contains("s3-super-secret-key-999"));
    assert!(!s3_dbg.contains("SECRET_CA"));
    assert!(s3_dbg.contains("[REDACTED]"));
}

#[test]
fn pure_rust_tls_provider_initializes_without_openssl() {
    let Ok(summary) = verify_pure_rust_tls_provider() else {
        panic!("rustls-pure provider should initialize");
    };
    assert_eq!(summary.provider_name, "rustls-pure");
    assert!(summary.cipher_suite_count > 0);
    assert!(summary.kx_group_count > 0);
}

#[test]
fn rbac_matrix_enforces_downward_inheritance_and_quality_approver_only() {
    let line_a1 = ScopeTarget::line("ten_1", "sit_a", "lin_a1");
    let line_a2 = ScopeTarget::line("ten_1", "sit_a", "lin_a2");
    let site_b = ScopeTarget::site("ten_1", "sit_b");

    // Tenant-scoped QUALITY_APPROVER inherits downward to site and line in same tenant.
    let tenant_qa = vec![(Role::QualityApprover, ScopeType::Tenant, "ten_1".to_owned())];
    assert!(is_authorized(
        &tenant_qa,
        RbacAction::ApproveTemplate,
        &line_a1
    ));
    assert!(is_authorized(
        &tenant_qa,
        RbacAction::ApproveTemplate,
        &site_b
    ));
    assert!(!is_authorized(
        &tenant_qa,
        RbacAction::ApproveTemplate,
        &ScopeTarget::tenant("ten_2")
    ));

    // Only QUALITY_APPROVER can approve templates; all other 6 roles are denied even at GLOBAL scope.
    for role in [
        Role::SuperAdmin,
        Role::SiteAdmin,
        Role::Designer,
        Role::Supervisor,
        Role::Operator,
        Role::Auditor,
    ] {
        let global_grant = vec![(role, ScopeType::Global, "*".to_owned())];
        assert!(
            !is_authorized(&global_grant, RbacAction::ApproveTemplate, &line_a1),
            "role {role} must never be allowed to approve templates"
        );
    }

    // Line-scoped DESIGNER cannot access sibling line.
    let line_designer = vec![(Role::Designer, ScopeType::Line, "lin_a1".to_owned())];
    assert!(is_authorized(
        &line_designer,
        RbacAction::ManageTemplates,
        &line_a1
    ));
    assert!(!is_authorized(
        &line_designer,
        RbacAction::ManageTemplates,
        &line_a2
    ));
}
