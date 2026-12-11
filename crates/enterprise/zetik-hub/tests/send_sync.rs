//! Compile-time `Send + Sync`, redacted `Debug`, pure-Rust TLS, and RBAC matrix tests.

use zetik_crypto::SymmetricKey;
use zetik_hub::{
    AddByoCaRequest, AllocateSerialLeaseRequest, AuditLedgerEntry, AuthMeAssignment,
    AuthMeResponse, AuthSessionToken, AuthenticatedPrincipal, BreakGlassBootstrapRequest,
    BreakGlassLoginRequest, BreakGlassRotateRequest, ByoCaAnchorRecord, ClientHelloMsg,
    ClientSyncPayload, CloseLeaseDisposition, CloseSerialLeaseRequest, CreateEdgeNodeRequest,
    CreateFragmentCommitRequest, CreateFragmentRequest, CreateLineRequest,
    CreatePrinterPoolRequest, CreateRbacAssignmentRequest, CreateSerialPoolRequest,
    CreateSiteRequest, CreateTemplateCommitRequest, CreateTemplateRequest, CreateTenantRequest,
    CreateUserRequest, CursorAckMsg, EdgeClientIdentity, EdgeLedgerEntryDto, EdgeLedgerEntryRecord,
    EdgeLedgerSealDto, EdgeLedgerSegmentRecord, EdgeLedgerVerificationReport, EdgeNodeRecord,
    EdgeSyncCursorRecord, EncryptedEd25519CaSigner, EnqueueRenderedPreviewRequest,
    EnrollEdgeRequest, EnrollEdgeResponse, FakeWormObjectInfo, FragmentBundleMsg,
    FragmentCommitRecord, FragmentRecord, GetObjectResult, HealthResponse, HeartbeatAckMsg,
    HeartbeatMsg, HubCaInfo, HubConfig, HubError, HubGrpcSyncConfig, HubGrpcSyncHandle,
    HubGrpcSyncServer, HubMigration, HubMtlsClientConfig, HubMtlsClientConnection, HubMtlsServer,
    HubMtlsServerHandle, HubServer, HubServerHandle, HubStore, IngestLedgerSegmentResult,
    IssuedEnrollmentToken, LdapLoginRequest, LdapProviderConfig, LdapTlsMode, LedgerIngestionEvent,
    LedgerSegmentAckMsg, LedgerSegmentPayload, LifecycleState, LineRecord,
    MigrateStandalonePoolMsg, MigrateStandalonePoolRequest, MigrateStandalonePoolResponse,
    MigrationAckMsg, MintEnrollmentTokenRequest, ObjectLockMode, OutboxArtifactKind,
    OutboxDispatchReport, OutboxStatus, PgTlsMode, PrinterPoolRecord, PublicAuthDiscoveryResponse,
    PublicSsoProviderSummary, PureRustTlsSummary, PushRangeLeaseMsg, PushTemplateBundleMsg,
    PutObjectResult, RbacAction, RbacAssignmentRecord, RenewCertificateMsg,
    RenewCertificateRequest, RenewCertificateResponse, RenewedCertificateMsg, RequestRangeLeaseMsg,
    RevokeEdgeNodeRequest, RevokedNodeRecord, Role, S3ArchiveOutboxRecord, S3WormClient,
    S3WormConfig, S3WormFakeHandle, Saml2ProviderConfig, SamlAcsRequest, SamlAuthnInitRequest,
    SamlAuthnInitResponse, ScopeTarget, ScopeType, SerialLeaseRecord, SerialLeaseStatus,
    SerialPoolMigrationRecord, SerialPoolRecord, SerialScheme, ServerHelloMsg, ServerSyncPayload,
    SiteRecord, SyncClientMessage, SyncErrorMsg, SyncServerMessage, TemplateCommitRecord,
    TemplateRecord, TenantRecord, TransitionTemplateCommitRequest, UpdateEdgeNodeRequest,
    UpdateLineRequest, UpdatePrinterPoolRequest, UpdateSiteRequest, UpdateTenantRequest,
    UploadLedgerSegmentMsg, UserRecord, WireFrame, WormDeploymentProfile, is_authorized,
    verify_pure_rust_tls_provider,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn auth_discovery_types_are_send_and_sync() {
    assert_send_sync::<AuthMeAssignment>();
    assert_send_sync::<AuthMeResponse>();
    assert_send_sync::<PublicAuthDiscoveryResponse>();
    assert_send_sync::<PublicSsoProviderSummary>();
}

#[test]
fn four_eyes_types_are_send_and_sync() {
    assert_send_sync::<zetik_hub::BoundingBoxView>();
    assert_send_sync::<zetik_hub::ComplianceChangeView>();
    assert_send_sync::<zetik_hub::ComplianceDiffResponse>();
    assert_send_sync::<zetik_hub::EncryptedCompositeComplianceSigner>();
    assert_send_sync::<zetik_hub::FragmentCommitPayloadResponse>();
    assert_send_sync::<zetik_hub::LocalReauthRequest>();
    assert_send_sync::<zetik_hub::ReauthTarget>();
    assert_send_sync::<zetik_hub::ReauthTokenResponse>();
    assert_send_sync::<zetik_hub::SetCompliancePinRequest>();
    assert_send_sync::<zetik_hub::TemplateCommitPayloadResponse>();
}

#[test]
fn inspection_types_are_send_and_sync() {
    assert_send_sync::<zetik_hub::InspectionDossier>();
    assert_send_sync::<zetik_hub::InspectionRecord>();
    assert_send_sync::<zetik_hub::InspectionSearchQuery>();
    assert_send_sync::<zetik_hub::InspectionSearchResponse>();
    assert_send_sync::<zetik_hub::LabelDuplicate>();
    assert_send_sync::<zetik_hub::LedgerAnchor>();
    assert_send_sync::<zetik_hub::VerifiedApproval>();
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "single comprehensive Send+Sync assertion table for all zetik-hub public types"
)]
fn public_types_are_send_and_sync() {
    assert_send_sync::<AddByoCaRequest>();
    assert_send_sync::<AllocateSerialLeaseRequest>();
    assert_send_sync::<AuditLedgerEntry>();
    assert_send_sync::<AuthSessionToken>();
    assert_send_sync::<AuthenticatedPrincipal>();
    assert_send_sync::<BreakGlassBootstrapRequest>();
    assert_send_sync::<BreakGlassLoginRequest>();
    assert_send_sync::<BreakGlassRotateRequest>();
    assert_send_sync::<ByoCaAnchorRecord>();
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
    assert_send_sync::<EdgeClientIdentity>();
    assert_send_sync::<EdgeLedgerEntryDto>();
    assert_send_sync::<EdgeLedgerEntryRecord>();
    assert_send_sync::<EdgeLedgerSealDto>();
    assert_send_sync::<EdgeLedgerSegmentRecord>();
    assert_send_sync::<EdgeLedgerVerificationReport>();
    assert_send_sync::<EdgeNodeRecord>();
    assert_send_sync::<EncryptedEd25519CaSigner>();
    assert_send_sync::<EnqueueRenderedPreviewRequest>();
    assert_send_sync::<EnrollEdgeRequest>();
    assert_send_sync::<EnrollEdgeResponse>();
    assert_send_sync::<FakeWormObjectInfo>();
    assert_send_sync::<GetObjectResult>();
    assert_send_sync::<HealthResponse>();
    assert_send_sync::<HubCaInfo>();
    assert_send_sync::<HubConfig>();
    assert_send_sync::<HubError>();
    assert_send_sync::<HubMigration>();
    assert_send_sync::<HubMtlsClientConfig>();
    assert_send_sync::<HubMtlsClientConnection>();
    assert_send_sync::<HubMtlsServer>();
    assert_send_sync::<HubMtlsServerHandle>();
    assert_send_sync::<HubServer>();
    assert_send_sync::<HubServerHandle>();
    assert_send_sync::<HubStore>();
    assert_send_sync::<IngestLedgerSegmentResult>();
    assert_send_sync::<IssuedEnrollmentToken>();
    assert_send_sync::<LdapLoginRequest>();
    assert_send_sync::<LdapProviderConfig>();
    assert_send_sync::<LdapTlsMode>();
    assert_send_sync::<LedgerIngestionEvent>();
    assert_send_sync::<LedgerSegmentPayload>();
    assert_send_sync::<LifecycleState>();
    assert_send_sync::<LineRecord>();
    assert_send_sync::<MigrateStandalonePoolRequest>();
    assert_send_sync::<MigrateStandalonePoolResponse>();
    assert_send_sync::<MintEnrollmentTokenRequest>();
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
    assert_send_sync::<RenewCertificateRequest>();
    assert_send_sync::<RenewCertificateResponse>();
    assert_send_sync::<RevokeEdgeNodeRequest>();
    assert_send_sync::<RevokedNodeRecord>();
    assert_send_sync::<Role>();
    assert_send_sync::<S3ArchiveOutboxRecord>();
    assert_send_sync::<S3WormClient>();
    assert_send_sync::<S3WormConfig>();
    assert_send_sync::<S3WormFakeHandle>();
    assert_send_sync::<Saml2ProviderConfig>();
    assert_send_sync::<SamlAcsRequest>();
    assert_send_sync::<SamlAuthnInitRequest>();
    assert_send_sync::<SamlAuthnInitResponse>();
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
    assert_send_sync::<ClientHelloMsg>();
    assert_send_sync::<ClientSyncPayload>();
    assert_send_sync::<CreateFragmentCommitRequest>();
    assert_send_sync::<CreateFragmentRequest>();
    assert_send_sync::<CursorAckMsg>();
    assert_send_sync::<EdgeSyncCursorRecord>();
    assert_send_sync::<FragmentBundleMsg>();
    assert_send_sync::<FragmentCommitRecord>();
    assert_send_sync::<FragmentRecord>();
    assert_send_sync::<HeartbeatAckMsg>();
    assert_send_sync::<HeartbeatMsg>();
    assert_send_sync::<HubGrpcSyncConfig>();
    assert_send_sync::<HubGrpcSyncHandle>();
    assert_send_sync::<HubGrpcSyncServer>();
    assert_send_sync::<LedgerSegmentAckMsg>();
    assert_send_sync::<MigrateStandalonePoolMsg>();
    assert_send_sync::<MigrationAckMsg>();
    assert_send_sync::<PushRangeLeaseMsg>();
    assert_send_sync::<PushTemplateBundleMsg>();
    assert_send_sync::<RenewCertificateMsg>();
    assert_send_sync::<RenewedCertificateMsg>();
    assert_send_sync::<RequestRangeLeaseMsg>();
    assert_send_sync::<ServerHelloMsg>();
    assert_send_sync::<ServerSyncPayload>();
    assert_send_sync::<SyncClientMessage>();
    assert_send_sync::<SyncErrorMsg>();
    assert_send_sync::<SyncServerMessage>();
    assert_send_sync::<UploadLedgerSegmentMsg>();
    assert_send_sync::<WireFrame>();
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
fn pki_secret_types_redact_debug_output() {
    let mut cfg_with_key = HubConfig::new("postgres://zetik:pass@127.0.0.1:55432/zetik");
    cfg_with_key.ca_master_key = Some([0x7E_u8; 32]);
    let cfg_key_dbg = format!("{cfg_with_key:?}");
    assert!(!cfg_key_dbg.contains("126, 126, 126"));
    assert!(cfg_key_dbg.contains("[REDACTED]"));

    let master_key = SymmetricKey::from_bytes([0x55_u8; 32]);
    let Ok(ca_signer) = EncryptedEd25519CaSigner::generate(&master_key) else {
        panic!("CA signer generation should succeed");
    };
    let signer_dbg = format!("{ca_signer:?}");
    assert!(signer_dbg.contains("EncryptedEd25519CaSigner"));
    assert!(signer_dbg.contains("[REDACTED]"));

    let issued_tok = IssuedEnrollmentToken {
        id: "enr_1".to_owned(),
        token: "zenr_super_secret_enrollment_token".to_owned(),
        tenant_id: "ten_1".to_owned(),
        site_id: "sit_1".to_owned(),
        line_id: Some("lin_1".to_owned()),
        expires_at: "2026-12-10T20:00:00Z".to_owned(),
        created_at: "2026-12-10T19:45:00Z".to_owned(),
    };
    let issued_tok_dbg = format!("{issued_tok:?}");
    assert!(!issued_tok_dbg.contains("zenr_super_secret_enrollment_token"));
    assert!(issued_tok_dbg.contains("[REDACTED]"));

    let enroll_req = EnrollEdgeRequest {
        enrollment_token: "zenr_secret_redeem_token".to_owned(),
        hostname: "edge-01".to_owned(),
        display_name: "Edge 01".to_owned(),
    };
    let enroll_req_dbg = format!("{enroll_req:?}");
    assert!(!enroll_req_dbg.contains("zenr_secret_redeem_token"));
    assert!(enroll_req_dbg.contains("[REDACTED]"));

    let enroll_resp = EnrollEdgeResponse {
        edge_node_id: "edg_1".to_owned(),
        tenant_id: "ten_1".to_owned(),
        site_id: "sit_1".to_owned(),
        line_id: None,
        cert_fingerprint_sha256: "abcd".to_owned(),
        cert_pem: "synthetic-cert-pem".to_owned(),
        private_key_pem: "synthetic-enroll-secret-key-material".to_owned(),
        ca_cert_pem: "synthetic-ca-cert-pem".to_owned(),
        not_before: "2026-12-10T19:45:00Z".to_owned(),
        not_after: "2027-03-10T19:45:00Z".to_owned(),
    };
    let enroll_resp_dbg = format!("{enroll_resp:?}");
    assert!(!enroll_resp_dbg.contains("synthetic-enroll-secret-key-material"));
    assert!(enroll_resp_dbg.contains("[REDACTED]"));

    let renew_resp = RenewCertificateResponse {
        edge_node_id: "edg_1".to_owned(),
        cert_fingerprint_sha256: "ef01".to_owned(),
        cert_pem: "synthetic-renewed-cert-pem".to_owned(),
        private_key_pem: "synthetic-renew-secret-key-material".to_owned(),
        ca_cert_pem: "synthetic-ca-cert-pem".to_owned(),
        not_before: "2027-02-10T19:45:00Z".to_owned(),
        not_after: "2027-05-11T19:45:00Z".to_owned(),
    };
    let renew_resp_dbg = format!("{renew_resp:?}");
    assert!(!renew_resp_dbg.contains("synthetic-renew-secret-key-material"));
    assert!(renew_resp_dbg.contains("[REDACTED]"));

    let renewed_msg = RenewedCertificateMsg {
        cert_pem: "synthetic-cert".to_owned(),
        private_key_pem: "synthetic-grpc-renew-secret-key".to_owned(),
        ca_cert_pem: "synthetic-ca".to_owned(),
        not_after: "2027-05-11T19:45:00Z".to_owned(),
    };
    let renewed_msg_dbg = format!("{renewed_msg:?}");
    assert!(!renewed_msg_dbg.contains("synthetic-grpc-renew-secret-key"));
    assert!(renewed_msg_dbg.contains("[REDACTED]"));

    let saml_acs = SamlAcsRequest {
        saml_response: "sensitive-saml-assertion-payload-123".to_owned(),
        relay_state: Some("relay-ok".to_owned()),
    };
    let saml_acs_dbg = format!("{saml_acs:?}");
    assert!(!saml_acs_dbg.contains("sensitive-saml-assertion-payload-123"));
    assert!(saml_acs_dbg.contains("[REDACTED]"));

    let ldap_login = LdapLoginRequest {
        username: "jdoe".to_owned(),
        password: "super-secret-ad-password-456".to_owned(),
    };
    let ldap_login_dbg = format!("{ldap_login:?}");
    assert!(!ldap_login_dbg.contains("super-secret-ad-password-456"));
    assert!(ldap_login_dbg.contains("[REDACTED]"));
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
