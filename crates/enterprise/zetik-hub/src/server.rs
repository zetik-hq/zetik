//! Axum HTTP REST control-plane server for `zetik-hub`.

// Rust guideline compliant 2026-12-11

mod compliance_api;
mod fragment_api;
mod inspection_api;
mod license_api;
mod qualification_api;

use std::fmt::{Debug, Formatter};
use std::net::SocketAddr;
use std::sync::Mutex;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tracing::{Level, event};

use crate::config::HubConfig;
use crate::error::HubError;
use crate::models::{
    AuthMeAssignment, AuthMeResponse, BreakGlassBootstrapRequest, BreakGlassLoginRequest,
    BreakGlassRotateRequest, CreateEdgeNodeRequest, CreateLineRequest, CreatePrinterPoolRequest,
    CreateRbacAssignmentRequest, CreateSiteRequest, CreateTemplateCommitRequest,
    CreateTemplateRequest, CreateTenantRequest, CreateUserRequest, HealthResponse,
    PublicAuthDiscoveryResponse, TransitionTemplateCommitRequest, UpdateEdgeNodeRequest,
    UpdateLineRequest, UpdatePrinterPoolRequest, UpdateSiteRequest, UpdateTenantRequest,
};
use crate::outbox::{EnqueueRenderedPreviewRequest, OutboxStatus};
use crate::pki::{
    AddByoCaRequest, EnrollEdgeRequest, MintEnrollmentTokenRequest, RevokeEdgeNodeRequest,
};
use crate::rbac::{RbacAction, ScopeTarget, ScopeType, is_authorized};
use crate::serial_leases::{
    AllocateSerialLeaseRequest, CloseSerialLeaseRequest, CreateSerialPoolRequest,
    MigrateStandalonePoolRequest, SerialLeaseStatus, SerialPoolRecord,
};
use crate::sso::{
    CreateIdpGroupMappingRequest, CreateSsoProviderRequest, UpdateSsoProviderRequest,
};
use crate::sso_ldap::LdapLoginRequest;
use crate::sso_oidc::{OidcAuthorizeRequest, OidcCallbackRequest};
use crate::sso_saml::{SamlAcsRequest, SamlAuthnInitRequest};
use crate::store::{AuthenticatedPrincipal, HubStore};
use crate::ui_assets;

/// Shared Axum router state.
#[derive(Clone)]
struct HubAppState {
    store: HubStore,
}

/// Running `zetik-hub` HTTP server handle.
pub struct HubServerHandle {
    local_addr: SocketAddr,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Debug for HubServerHandle {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubServerHandle")
            .field("local_addr", &self.local_addr)
            .finish_non_exhaustive()
    }
}

impl HubServerHandle {
    /// Returns the actual bound socket address of the HTTP server.
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Gracefully shuts down the HTTP server and waits for its task to exit.
    pub async fn shutdown(self) {
        let tx = self.shutdown_tx.lock().ok().and_then(|mut g| g.take());
        if let Some(sender) = tx {
            let _ = sender.send(());
        }
        let handle = self.task.lock().ok().and_then(|mut g| g.take());
        if let Some(join_handle) = handle {
            let _ = join_handle.await;
        }
    }
}

/// Builder and binder for the `zetik-hub` HTTP control-plane server.
#[derive(Debug, Clone, Copy)]
pub struct HubServer;

impl HubServer {
    /// Binds `config.bind_addr` and spawns the `zetik-hub` HTTP REST server.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Io`] if binding the TCP listener fails.
    pub async fn bind(config: &HubConfig, store: HubStore) -> Result<HubServerHandle, HubError> {
        let listener = TcpListener::bind(config.bind_addr)
            .await
            .map_err(|err| HubError::Io(format!("bind {}: {err}", config.bind_addr)))?;
        let local_addr = listener
            .local_addr()
            .map_err(|err| HubError::Io(format!("resolve local_addr: {err}")))?;

        let router = build_router(HubAppState { store }, config.max_request_body_bytes);
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        event!(
            name: "hub.server.bound",
            Level::INFO,
            bind.addr = %local_addr,
            "zetik-hub HTTP server listening on {{bind.addr}}",
        );

        let task = tokio::spawn(async move {
            let serve_result = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await;
            if let Err(err) = serve_result {
                event!(
                    name: "hub.server.error",
                    Level::ERROR,
                    error.message = %err,
                    "zetik-hub HTTP server exited with error: {{error.message}}",
                );
            }
        });

        Ok(HubServerHandle {
            local_addr,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            task: Mutex::new(Some(task)),
        })
    }
}

fn build_router(state: HubAppState, max_body_bytes: usize) -> Router {
    Router::new()
        .route("/healthz", get(handle_healthz))
        // Auth discovery & current session identity
        .route("/api/v1/auth/providers", get(handle_auth_providers))
        .route("/api/v1/auth/me", get(handle_auth_me))
        // Break-glass & session auth
        .route(
            "/api/v1/auth/break-glass/bootstrap",
            post(handle_break_glass_bootstrap),
        )
        .route(
            "/api/v1/auth/break-glass/login",
            post(handle_break_glass_login),
        )
        .route(
            "/api/v1/auth/break-glass/rotate",
            post(handle_break_glass_rotate),
        )
        .route("/api/v1/auth/logout", post(handle_logout))
        // Users & RBAC
        .route(
            "/api/v1/users",
            post(handle_create_user).get(handle_list_users),
        )
        .route(
            "/api/v1/users/{user_id}/sessions",
            post(handle_issue_user_session),
        )
        .route(
            "/api/v1/rbac/assignments",
            post(handle_create_rbac_assignment).get(handle_list_rbac_assignments),
        )
        .route(
            "/api/v1/rbac/assignments/{id}",
            delete(handle_delete_rbac_assignment),
        )
        // Tenants
        .route(
            "/api/v1/tenants",
            post(handle_create_tenant).get(handle_list_tenants),
        )
        .route(
            "/api/v1/tenants/{id}",
            get(handle_get_tenant).patch(handle_update_tenant),
        )
        // Sites
        .route(
            "/api/v1/tenants/{tenant_id}/sites",
            post(handle_create_site).get(handle_list_sites),
        )
        .route(
            "/api/v1/sites/{id}",
            get(handle_get_site).patch(handle_update_site),
        )
        // Lines
        .route(
            "/api/v1/sites/{site_id}/lines",
            post(handle_create_line).get(handle_list_lines),
        )
        .route(
            "/api/v1/lines/{id}",
            get(handle_get_line).patch(handle_update_line),
        )
        // Edge nodes
        .route(
            "/api/v1/sites/{site_id}/edge-nodes",
            post(handle_create_edge_node).get(handle_list_edge_nodes),
        )
        .route(
            "/api/v1/sites/{site_id}/edge-sync-status",
            get(handle_list_site_edge_sync_status),
        )
        .route(
            "/api/v1/edge-nodes/{id}",
            get(handle_get_edge_node).patch(handle_update_edge_node),
        )
        // Printer pools
        .route(
            "/api/v1/sites/{site_id}/printer-pools",
            post(handle_create_printer_pool).get(handle_list_printer_pools),
        )
        .route(
            "/api/v1/printer-pools/{id}",
            get(handle_get_printer_pool).patch(handle_update_printer_pool),
        )
        // Templates & commits lifecycle
        .route(
            "/api/v1/tenants/{tenant_id}/templates",
            post(handle_create_template).get(handle_list_templates),
        )
        .route("/api/v1/templates/{id}", get(handle_get_template))
        .route(
            "/api/v1/templates/{template_id}/commits",
            post(handle_create_template_commit).get(handle_list_template_commits),
        )
        .route(
            "/api/v1/template-commits/{commit_id}/transition",
            post(handle_transition_template_commit),
        )
        // Serial pools & Range Leases
        .merge(serial_lease_routes())
        // Central append-only audit ledger, consolidated Edge ledger inspection & WORM outbox
        .merge(audit_and_ledger_routes())
        // Enterprise SSO providers, IdP group mappings & OIDC auth flow
        .merge(sso_routes())
        // Hub PKI, enrollment tokens, revocations & BYO-CA trust anchors
        .merge(pki_routes())
        .merge(compliance_routes())
        .fallback(ui_assets::serve_spa_fallback)
        .layer(DefaultBodyLimit::max(max_body_bytes))
        .with_state(state)
}

/// Four-Eyes compliance payloads, diffs, fragment lifecycle, step-up
/// re-authentication, sanitary inspection, IQ/OQ qualification and `.zlic` licensing.
fn compliance_routes() -> Router<HubAppState> {
    Router::new()
        .merge(compliance_api::routes())
        .merge(fragment_api::routes())
        .merge(inspection_api::routes())
        .merge(license_api::routes())
        .merge(qualification_api::routes())
}

fn audit_and_ledger_routes() -> Router<HubAppState> {
    Router::new()
        .route("/api/v1/audit/ledger", get(handle_list_audit_ledger))
        .route("/api/v1/audit/outbox", get(handle_list_s3_outbox))
        .route(
            "/api/v1/audit/rendered-previews",
            post(handle_enqueue_rendered_preview),
        )
        .route(
            "/api/v1/ledger/edge-nodes/{edge_node_id}/entries",
            get(handle_list_edge_ledger_entries),
        )
        .route(
            "/api/v1/ledger/edge-nodes/{edge_node_id}/segments",
            get(handle_list_edge_ledger_segments).post(handle_ingest_edge_ledger_segment),
        )
        .route(
            "/api/v1/ledger/edge-nodes/{edge_node_id}/verify",
            get(handle_verify_edge_ledger),
        )
}

fn serial_lease_routes() -> Router<HubAppState> {
    Router::new()
        .route(
            "/api/v1/tenants/{tenant_id}/serial-pools",
            post(handle_create_serial_pool).get(handle_list_serial_pools),
        )
        .route("/api/v1/serial-pools/{id}", get(handle_get_serial_pool))
        .route(
            "/api/v1/serial-pools/{pool_id}/leases",
            post(handle_allocate_serial_lease).get(handle_list_serial_leases),
        )
        .route("/api/v1/serial-leases/{id}", get(handle_get_serial_lease))
        .route(
            "/api/v1/serial-leases/{id}/close",
            post(handle_close_serial_lease),
        )
        .route(
            "/api/v1/serial-pools/{pool_id}/migrations",
            post(handle_migrate_standalone_pool).get(handle_list_serial_pool_migrations),
        )
}

fn sso_routes() -> Router<HubAppState> {
    Router::new()
        .route(
            "/api/v1/tenants/{tenant_id}/sso/providers",
            post(handle_create_sso_provider).get(handle_list_sso_providers),
        )
        .route(
            "/api/v1/sso/providers/{id}",
            get(handle_get_sso_provider)
                .patch(handle_update_sso_provider)
                .delete(handle_delete_sso_provider),
        )
        .route(
            "/api/v1/sso/providers/{provider_id}/group-mappings",
            post(handle_create_idp_group_mapping).get(handle_list_idp_group_mappings),
        )
        .route(
            "/api/v1/sso/group-mappings/{id}",
            delete(handle_delete_idp_group_mapping),
        )
        .route(
            "/api/v1/auth/sso/oidc/{provider_id}/authorize",
            post(handle_oidc_authorize),
        )
        .route(
            "/api/v1/auth/sso/oidc/{provider_id}/callback",
            post(handle_oidc_callback),
        )
        .route(
            "/api/v1/auth/sso/saml/{provider_id}/authorize",
            post(handle_saml_authorize),
        )
        .route(
            "/api/v1/auth/sso/saml/{provider_id}/acs",
            post(handle_saml_acs),
        )
        .route(
            "/api/v1/auth/sso/ldap/{provider_id}/login",
            post(handle_ldap_login),
        )
}

fn pki_routes() -> Router<HubAppState> {
    Router::new()
        .route("/api/v1/pki/ca", get(handle_get_pki_ca))
        .route(
            "/api/v1/pki/enrollment-tokens",
            post(handle_mint_enrollment_token),
        )
        .route("/api/v1/pki/enroll", post(handle_enroll_edge))
        .route(
            "/api/v1/pki/revocations",
            post(handle_revoke_edge_node).get(handle_list_revoked_nodes),
        )
        .route(
            "/api/v1/pki/byo-ca",
            post(handle_add_byo_ca).get(handle_list_byo_ca),
        )
        .route("/api/v1/pki/byo-ca/{id}", delete(handle_delete_byo_ca))
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

struct ApiError(HubError);

impl From<HubError> for ApiError {
    fn from(value: HubError) -> Self {
        Self(value)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            HubError::InvalidInput(_) => StatusCode::BAD_REQUEST,
            HubError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            HubError::Forbidden(_) => StatusCode::FORBIDDEN,
            HubError::TooManyAttempts(_) => StatusCode::TOO_MANY_REQUESTS,
            HubError::NotFound(_) => StatusCode::NOT_FOUND,
            HubError::Conflict(_) => StatusCode::CONFLICT,
            HubError::Database(_) | HubError::Tls(_) | HubError::Io(_) | HubError::Internal(_) => {
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        (
            status,
            Json(ErrorBody {
                error: self.0.to_string(),
            }),
        )
            .into_response()
    }
}

async fn authenticate(
    state: &HubAppState,
    headers: &HeaderMap,
) -> Result<AuthenticatedPrincipal, ApiError> {
    let raw_header = headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            ApiError(HubError::Unauthorized(
                "missing Authorization header".to_owned(),
            ))
        })?;
    let token = raw_header
        .strip_prefix("Bearer ")
        .or_else(|| raw_header.strip_prefix("bearer "))
        .ok_or_else(|| {
            ApiError(HubError::Unauthorized(
                "Authorization header must use Bearer scheme".to_owned(),
            ))
        })?;
    state
        .store
        .authenticate_bearer(token.trim())
        .await
        .map_err(ApiError)
}

fn require_rbac(
    principal: &AuthenticatedPrincipal,
    action: RbacAction,
    target: &ScopeTarget,
) -> Result<(), ApiError> {
    if is_authorized(&principal.assignments, action, target) {
        Ok(())
    } else {
        Err(ApiError(HubError::Forbidden(format!(
            "principal `{}` lacks permission `{action:?}` on requested scope",
            principal.username
        ))))
    }
}

async fn resolve_assignment_scope(
    store: &HubStore,
    scope_type: ScopeType,
    scope_id: &str,
) -> Result<ScopeTarget, HubError> {
    match scope_type {
        ScopeType::Global => Ok(ScopeTarget::global()),
        ScopeType::Tenant => {
            let tenant = store.get_tenant(scope_id).await?;
            Ok(ScopeTarget::tenant(tenant.id))
        }
        ScopeType::Site => {
            let site = store.get_site(scope_id).await?;
            Ok(ScopeTarget::site(site.tenant_id, site.id))
        }
        ScopeType::Line => {
            let line = store.get_line(scope_id).await?;
            Ok(ScopeTarget::line(line.tenant_id, line.site_id, line.id))
        }
    }
}

async fn handle_healthz(State(state): State<HubAppState>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_owned(),
        migrations: state.store.applied_migrations().to_vec(),
    })
}

async fn handle_auth_providers(
    State(state): State<HubAppState>,
) -> Result<impl IntoResponse, ApiError> {
    let break_glass_bootstrapped = state.store.is_break_glass_bootstrapped().await?;
    let providers = state.store.list_enabled_sso_providers_public().await?;
    Ok(Json(PublicAuthDiscoveryResponse {
        break_glass_bootstrapped,
        providers,
    }))
}

async fn handle_auth_me(
    State(state): State<HubAppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let assignments = principal
        .assignments
        .into_iter()
        .map(|(role, scope_type, scope_id)| AuthMeAssignment {
            role,
            scope_type,
            scope_id,
        })
        .collect();
    Ok(Json(AuthMeResponse {
        user_id: principal.user_id,
        username: principal.username,
        is_break_glass: principal.is_break_glass,
        assignments,
    }))
}

async fn handle_break_glass_bootstrap(
    State(state): State<HubAppState>,
    Json(req): Json<BreakGlassBootstrapRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let user = state.store.bootstrap_break_glass(&req).await?;
    Ok((StatusCode::CREATED, Json(user)))
}

async fn handle_break_glass_login(
    State(state): State<HubAppState>,
    Json(req): Json<BreakGlassLoginRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let session = state.store.login_break_glass(&req).await?;
    Ok((StatusCode::OK, Json(session)))
}

async fn handle_break_glass_rotate(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Json(req): Json<BreakGlassRotateRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let fresh = state
        .store
        .rotate_break_glass_password(&principal, &req)
        .await?;
    Ok((StatusCode::OK, Json(fresh)))
}

async fn handle_logout(
    State(state): State<HubAppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    state.store.revoke_session(&principal.session_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn handle_create_user(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Json(req): Json<CreateUserRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    if !principal
        .assignments
        .iter()
        .any(|(role, _, _)| role.permits(RbacAction::ManageRbac))
    {
        return Err(ApiError(HubError::Forbidden(
            "ManageRbac role required to create users".to_owned(),
        )));
    }
    let user = state.store.create_user(&principal, &req).await?;
    Ok((StatusCode::CREATED, Json(user)))
}

async fn handle_list_users(
    State(state): State<HubAppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    if !principal
        .assignments
        .iter()
        .any(|(role, _, _)| role.permits(RbacAction::ManageRbac))
    {
        return Err(ApiError(HubError::Forbidden(
            "ManageRbac role required to list users".to_owned(),
        )));
    }
    let users = state.store.list_users().await?;
    Ok(Json(users))
}

async fn handle_issue_user_session(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    if !principal
        .assignments
        .iter()
        .any(|(role, _, _)| role.permits(RbacAction::ManageRbac))
    {
        return Err(ApiError(HubError::Forbidden(
            "ManageRbac role required to issue user sessions".to_owned(),
        )));
    }
    let token = state.store.issue_user_session(&principal, &user_id).await?;
    Ok((StatusCode::CREATED, Json(token)))
}

#[derive(Deserialize)]
struct RbacListQuery {
    user_id: Option<String>,
}

async fn handle_create_rbac_assignment(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Json(req): Json<CreateRbacAssignmentRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let target = resolve_assignment_scope(&state.store, req.scope_type, &req.scope_id).await?;
    require_rbac(&principal, RbacAction::ManageRbac, &target)?;
    let created = state.store.create_rbac_assignment(&principal, &req).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

async fn handle_list_rbac_assignments(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Query(query): Query<RbacListQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    if !principal
        .assignments
        .iter()
        .any(|(role, _, _)| role.permits(RbacAction::ManageRbac))
    {
        return Err(ApiError(HubError::Forbidden(
            "ManageRbac role required to list assignments".to_owned(),
        )));
    }
    let assignments = state
        .store
        .list_rbac_assignments(query.user_id.as_deref())
        .await?;
    Ok(Json(assignments))
}

async fn handle_delete_rbac_assignment(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    if !principal
        .assignments
        .iter()
        .any(|(role, _, _)| role.permits(RbacAction::ManageRbac))
    {
        return Err(ApiError(HubError::Forbidden(
            "ManageRbac role required to delete assignments".to_owned(),
        )));
    }
    state.store.delete_rbac_assignment(&principal, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn handle_create_tenant(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Json(req): Json<CreateTenantRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(
        &principal,
        RbacAction::ManageTenants,
        &ScopeTarget::global(),
    )?;
    let tenant = state.store.create_tenant(&principal, &req).await?;
    Ok((StatusCode::CREATED, Json(tenant)))
}

async fn handle_list_tenants(
    State(state): State<HubAppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let all = state.store.list_tenants().await?;
    let visible: Vec<_> = all
        .into_iter()
        .filter(|t| {
            is_authorized(
                &principal.assignments,
                RbacAction::ReadOrg,
                &ScopeTarget::tenant(&t.id),
            )
        })
        .collect();
    Ok(Json(visible))
}

async fn handle_get_tenant(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(&principal, RbacAction::ReadOrg, &ScopeTarget::tenant(&id))?;
    let tenant = state.store.get_tenant(&id).await?;
    Ok(Json(tenant))
}

async fn handle_update_tenant(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateTenantRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(
        &principal,
        RbacAction::ManageTenants,
        &ScopeTarget::tenant(&id),
    )?;
    let updated = state.store.update_tenant(&id, &req).await?;
    Ok(Json(updated))
}

async fn handle_create_site(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(tenant_id): Path<String>,
    Json(req): Json<CreateSiteRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(
        &principal,
        RbacAction::ManageOrg,
        &ScopeTarget::tenant(&tenant_id),
    )?;
    let site = state
        .store
        .create_site(&principal, &tenant_id, &req)
        .await?;
    Ok((StatusCode::CREATED, Json(site)))
}

async fn handle_list_sites(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(tenant_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let all = state.store.list_sites(&tenant_id).await?;
    let visible: Vec<_> = all
        .into_iter()
        .filter(|s| {
            is_authorized(
                &principal.assignments,
                RbacAction::ReadOrg,
                &ScopeTarget::site(&s.tenant_id, &s.id),
            )
        })
        .collect();
    Ok(Json(visible))
}

async fn handle_get_site(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let site = state.store.get_site(&id).await?;
    require_rbac(
        &principal,
        RbacAction::ReadOrg,
        &ScopeTarget::site(&site.tenant_id, &site.id),
    )?;
    Ok(Json(site))
}

async fn handle_update_site(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateSiteRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let site = state.store.get_site(&id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageOrg,
        &ScopeTarget::site(&site.tenant_id, &site.id),
    )?;
    let updated = state.store.update_site(&id, &req).await?;
    Ok(Json(updated))
}

async fn handle_create_line(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(site_id): Path<String>,
    Json(req): Json<CreateLineRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let site = state.store.get_site(&site_id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageOrg,
        &ScopeTarget::site(&site.tenant_id, &site.id),
    )?;
    let line = state.store.create_line(&site_id, &req).await?;
    Ok((StatusCode::CREATED, Json(line)))
}

async fn handle_list_lines(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(site_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let site = state.store.get_site(&site_id).await?;
    let all = state.store.list_lines(&site.id).await?;
    let visible: Vec<_> = all
        .into_iter()
        .filter(|l| {
            is_authorized(
                &principal.assignments,
                RbacAction::ReadOrg,
                &ScopeTarget::line(&l.tenant_id, &l.site_id, &l.id),
            )
        })
        .collect();
    Ok(Json(visible))
}

async fn handle_get_line(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let line = state.store.get_line(&id).await?;
    require_rbac(
        &principal,
        RbacAction::ReadOrg,
        &ScopeTarget::line(&line.tenant_id, &line.site_id, &line.id),
    )?;
    Ok(Json(line))
}

async fn handle_update_line(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateLineRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let line = state.store.get_line(&id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageOrg,
        &ScopeTarget::line(&line.tenant_id, &line.site_id, &line.id),
    )?;
    let updated = state.store.update_line(&id, &req).await?;
    Ok(Json(updated))
}

async fn handle_create_edge_node(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(site_id): Path<String>,
    Json(req): Json<CreateEdgeNodeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let site = state.store.get_site(&site_id).await?;
    let target = ScopeTarget {
        tenant_id: Some(site.tenant_id.clone()),
        site_id: Some(site.id.clone()),
        line_id: req.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ManageOrg, &target)?;
    let node = state.store.create_edge_node(&site_id, &req).await?;
    Ok((StatusCode::CREATED, Json(node)))
}

async fn handle_list_site_edge_sync_status(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(site_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let site = state.store.get_site(&site_id).await?;
    let target = ScopeTarget {
        tenant_id: Some(site.tenant_id.clone()),
        site_id: Some(site.id.clone()),
        line_id: None,
    };
    require_rbac(&principal, RbacAction::ReadOrg, &target)?;
    let statuses = state.store.list_site_edge_sync_status(&site.id).await?;
    Ok(Json(statuses))
}

async fn handle_list_edge_nodes(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(site_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let site = state.store.get_site(&site_id).await?;
    let all = state.store.list_edge_nodes(&site.id).await?;
    let visible: Vec<_> = all
        .into_iter()
        .filter(|n| {
            let target = ScopeTarget {
                tenant_id: Some(n.tenant_id.clone()),
                site_id: Some(n.site_id.clone()),
                line_id: n.line_id.clone(),
            };
            is_authorized(&principal.assignments, RbacAction::ReadOrg, &target)
        })
        .collect();
    Ok(Json(visible))
}

async fn handle_get_edge_node(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let node = state.store.get_edge_node(&id).await?;
    let target = ScopeTarget {
        tenant_id: Some(node.tenant_id.clone()),
        site_id: Some(node.site_id.clone()),
        line_id: node.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ReadOrg, &target)?;
    Ok(Json(node))
}

async fn handle_update_edge_node(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateEdgeNodeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let node = state.store.get_edge_node(&id).await?;
    let target = ScopeTarget {
        tenant_id: Some(node.tenant_id.clone()),
        site_id: Some(node.site_id.clone()),
        line_id: node.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ManageOrg, &target)?;
    let updated = state.store.update_edge_node(&id, &req).await?;
    Ok(Json(updated))
}

async fn handle_create_printer_pool(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(site_id): Path<String>,
    Json(req): Json<CreatePrinterPoolRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let site = state.store.get_site(&site_id).await?;
    let target = ScopeTarget {
        tenant_id: Some(site.tenant_id.clone()),
        site_id: Some(site.id.clone()),
        line_id: req.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ManageOrg, &target)?;
    let pool = state.store.create_printer_pool(&site_id, &req).await?;
    Ok((StatusCode::CREATED, Json(pool)))
}

async fn handle_list_printer_pools(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(site_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let site = state.store.get_site(&site_id).await?;
    let all = state.store.list_printer_pools(&site.id).await?;
    let visible: Vec<_> = all
        .into_iter()
        .filter(|p| {
            let target = ScopeTarget {
                tenant_id: Some(p.tenant_id.clone()),
                site_id: Some(p.site_id.clone()),
                line_id: p.line_id.clone(),
            };
            is_authorized(&principal.assignments, RbacAction::ReadOrg, &target)
        })
        .collect();
    Ok(Json(visible))
}

async fn handle_get_printer_pool(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let pool = state.store.get_printer_pool(&id).await?;
    let target = ScopeTarget {
        tenant_id: Some(pool.tenant_id.clone()),
        site_id: Some(pool.site_id.clone()),
        line_id: pool.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ReadOrg, &target)?;
    Ok(Json(pool))
}

async fn handle_update_printer_pool(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdatePrinterPoolRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let pool = state.store.get_printer_pool(&id).await?;
    let target = ScopeTarget {
        tenant_id: Some(pool.tenant_id.clone()),
        site_id: Some(pool.site_id.clone()),
        line_id: pool.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ManageOrg, &target)?;
    let updated = state.store.update_printer_pool(&id, &req).await?;
    Ok(Json(updated))
}

async fn handle_create_template(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(tenant_id): Path<String>,
    Json(req): Json<CreateTemplateRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let target = ScopeTarget {
        tenant_id: Some(tenant_id.clone()),
        site_id: req.site_id.clone(),
        line_id: req.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ManageTemplates, &target)?;
    let tpl = state.store.create_template(&tenant_id, &req).await?;
    Ok((StatusCode::CREATED, Json(tpl)))
}

async fn handle_list_templates(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(tenant_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let all = state.store.list_templates(&tenant_id).await?;
    let visible: Vec<_> = all
        .into_iter()
        .filter(|t| {
            let target = ScopeTarget {
                tenant_id: Some(t.tenant_id.clone()),
                site_id: t.site_id.clone(),
                line_id: t.line_id.clone(),
            };
            is_authorized(&principal.assignments, RbacAction::ReadTemplates, &target)
        })
        .collect();
    Ok(Json(visible))
}

async fn handle_get_template(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let tpl = state.store.get_template(&id).await?;
    let target = ScopeTarget {
        tenant_id: Some(tpl.tenant_id.clone()),
        site_id: tpl.site_id.clone(),
        line_id: tpl.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ReadTemplates, &target)?;
    Ok(Json(tpl))
}

async fn handle_create_template_commit(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(template_id): Path<String>,
    Json(req): Json<CreateTemplateCommitRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let tpl = state.store.get_template(&template_id).await?;
    let target = ScopeTarget {
        tenant_id: Some(tpl.tenant_id.clone()),
        site_id: tpl.site_id.clone(),
        line_id: tpl.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ManageTemplates, &target)?;
    let commit = state
        .store
        .create_template_commit(&principal, &template_id, &req)
        .await?;
    Ok((StatusCode::CREATED, Json(commit)))
}

async fn handle_list_template_commits(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(template_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let tpl = state.store.get_template(&template_id).await?;
    let target = ScopeTarget {
        tenant_id: Some(tpl.tenant_id.clone()),
        site_id: tpl.site_id.clone(),
        line_id: tpl.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ReadTemplates, &target)?;
    let commits = state.store.list_template_commits(&template_id).await?;
    Ok(Json(commits))
}

async fn handle_transition_template_commit(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(commit_id): Path<String>,
    Json(req): Json<TransitionTemplateCommitRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    // The store enforces RBAC, Four-Eyes separation, and step-up re-authentication.
    let updated = state
        .store
        .transition_template_commit(&principal, &commit_id, &req)
        .await?;
    Ok(Json(updated))
}

#[derive(Deserialize)]
struct AuditLedgerQuery {
    limit: Option<i64>,
}

async fn handle_list_audit_ledger(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Query(query): Query<AuditLedgerQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    if !principal
        .assignments
        .iter()
        .any(|(role, _, _)| role.permits(RbacAction::ReadAuditLedger))
    {
        return Err(ApiError(HubError::Forbidden(
            "ReadAuditLedger role required".to_owned(),
        )));
    }
    let entries = state
        .store
        .list_audit_ledger(query.limit.unwrap_or(200))
        .await?;
    Ok(Json(entries))
}

#[derive(Deserialize)]
struct EdgeLedgerEntriesQuery {
    from_seq: Option<u64>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
struct OutboxQuery {
    status: Option<String>,
    tenant_id: Option<String>,
    limit: Option<i64>,
}

async fn edge_node_scope_target(
    state: &HubAppState,
    edge_node_id: &str,
) -> Result<ScopeTarget, HubError> {
    let node = state.store.get_edge_node(edge_node_id).await?;
    Ok(ScopeTarget {
        tenant_id: Some(node.tenant_id),
        site_id: Some(node.site_id),
        line_id: node.line_id,
    })
}

async fn handle_list_edge_ledger_entries(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(edge_node_id): Path<String>,
    Query(query): Query<EdgeLedgerEntriesQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let target = edge_node_scope_target(&state, &edge_node_id).await?;
    require_rbac(&principal, RbacAction::ReadAuditLedger, &target)?;
    let entries = state
        .store
        .list_edge_ledger_entries(
            &edge_node_id,
            query.from_seq.unwrap_or(1),
            query.limit.unwrap_or(200),
        )
        .await?;
    Ok(Json(entries))
}

async fn handle_list_edge_ledger_segments(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(edge_node_id): Path<String>,
    Query(query): Query<AuditLedgerQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let target = edge_node_scope_target(&state, &edge_node_id).await?;
    require_rbac(&principal, RbacAction::ReadAuditLedger, &target)?;
    let segments = state
        .store
        .list_edge_ledger_segments(&edge_node_id, query.limit.unwrap_or(200))
        .await?;
    Ok(Json(segments))
}

async fn handle_ingest_edge_ledger_segment(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(edge_node_id): Path<String>,
    body: Bytes,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let target = edge_node_scope_target(&state, &edge_node_id).await?;
    require_rbac(&principal, RbacAction::ManageOrg, &target)?;
    let result = state
        .store
        .ingest_ledger_segment(&edge_node_id, &body)
        .await?;
    let status = if result.already_ingested {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(result)))
}

async fn handle_verify_edge_ledger(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(edge_node_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let target = edge_node_scope_target(&state, &edge_node_id).await?;
    require_rbac(&principal, RbacAction::ReadAuditLedger, &target)?;
    let report = state.store.verify_edge_ledger_chain(&edge_node_id).await?;
    Ok(Json(report))
}

#[derive(Deserialize)]
struct EnqueueRenderedPreviewHttpRequest {
    tenant_id: String,
    site_id: Option<String>,
    edge_node_id: Option<String>,
    preview_ref: String,
    content_type: String,
    payload_base64: String,
}

async fn handle_enqueue_rendered_preview(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Json(req): Json<EnqueueRenderedPreviewHttpRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let target = ScopeTarget {
        tenant_id: Some(req.tenant_id.clone()),
        site_id: req.site_id.clone(),
        line_id: None,
    };
    require_rbac(&principal, RbacAction::ManageOrg, &target)?;

    let payload = BASE64_STANDARD
        .decode(req.payload_base64.trim())
        .map_err(|err| {
            ApiError(HubError::InvalidInput(format!(
                "invalid base64 payload_base64: {err}"
            )))
        })?;
    let record = state
        .store
        .enqueue_rendered_preview_archive(&EnqueueRenderedPreviewRequest {
            tenant_id: req.tenant_id,
            site_id: req.site_id,
            edge_node_id: req.edge_node_id,
            preview_ref: req.preview_ref,
            content_type: req.content_type,
            payload,
        })
        .await?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn handle_list_s3_outbox(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Query(query): Query<OutboxQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let target = match query.tenant_id.as_deref() {
        Some(tid) => ScopeTarget::tenant(tid),
        None => ScopeTarget::global(),
    };
    require_rbac(&principal, RbacAction::ReadAuditLedger, &target)?;
    let status = match query.status.as_deref() {
        Some(s) => Some(OutboxStatus::parse(s)?),
        None => None,
    };
    let records = state
        .store
        .list_s3_outbox(
            status,
            query.tenant_id.as_deref(),
            query.limit.unwrap_or(200),
        )
        .await?;
    Ok(Json(records))
}

fn serial_pool_scope(pool: &SerialPoolRecord) -> ScopeTarget {
    ScopeTarget {
        tenant_id: Some(pool.tenant_id.clone()),
        site_id: pool.site_id.clone(),
        line_id: None,
    }
}

async fn handle_create_serial_pool(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(tenant_id): Path<String>,
    Json(req): Json<CreateSerialPoolRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let target = ScopeTarget {
        tenant_id: Some(tenant_id.clone()),
        site_id: req.site_id.clone(),
        line_id: None,
    };
    require_rbac(&principal, RbacAction::ManageSerialPools, &target)?;
    let pool = state
        .store
        .create_serial_pool(&principal, &tenant_id, &req)
        .await?;
    Ok((StatusCode::CREATED, Json(pool)))
}

async fn handle_list_serial_pools(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(tenant_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let all = state.store.list_serial_pools(&tenant_id).await?;
    let visible: Vec<_> = all
        .into_iter()
        .filter(|p| {
            is_authorized(
                &principal.assignments,
                RbacAction::ReadSerialPools,
                &serial_pool_scope(p),
            )
        })
        .collect();
    Ok(Json(visible))
}

async fn handle_get_serial_pool(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let pool = state.store.get_serial_pool(&id).await?;
    require_rbac(
        &principal,
        RbacAction::ReadSerialPools,
        &serial_pool_scope(&pool),
    )?;
    Ok(Json(pool))
}

async fn handle_allocate_serial_lease(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(pool_id): Path<String>,
    Json(req): Json<AllocateSerialLeaseRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let pool = state.store.get_serial_pool(&pool_id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageSerialPools,
        &serial_pool_scope(&pool),
    )?;
    let lease = state
        .store
        .allocate_serial_lease(&principal, &pool_id, &req)
        .await?;
    Ok((StatusCode::CREATED, Json(lease)))
}

#[derive(Deserialize)]
struct ListSerialLeasesQuery {
    status: Option<String>,
}

async fn handle_list_serial_leases(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(pool_id): Path<String>,
    Query(query): Query<ListSerialLeasesQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let pool = state.store.get_serial_pool(&pool_id).await?;
    require_rbac(
        &principal,
        RbacAction::ReadSerialPools,
        &serial_pool_scope(&pool),
    )?;
    let status_filter = match query.status.as_deref() {
        Some(raw) => Some(SerialLeaseStatus::parse(raw)?),
        None => None,
    };
    let leases = state
        .store
        .list_serial_leases(&pool_id, status_filter)
        .await?;
    Ok(Json(leases))
}

async fn handle_get_serial_lease(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let lease = state.store.get_serial_lease(&id).await?;
    let pool = state.store.get_serial_pool(&lease.pool_id).await?;
    require_rbac(
        &principal,
        RbacAction::ReadSerialPools,
        &serial_pool_scope(&pool),
    )?;
    Ok(Json(lease))
}

async fn handle_close_serial_lease(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<CloseSerialLeaseRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let lease = state.store.get_serial_lease(&id).await?;
    let pool = state.store.get_serial_pool(&lease.pool_id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageSerialPools,
        &serial_pool_scope(&pool),
    )?;
    let updated = state
        .store
        .close_serial_lease(&principal, &id, &req)
        .await?;
    Ok(Json(updated))
}

async fn handle_migrate_standalone_pool(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(pool_id): Path<String>,
    Json(req): Json<MigrateStandalonePoolRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let pool = state.store.get_serial_pool(&pool_id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageSerialPools,
        &serial_pool_scope(&pool),
    )?;
    let migrated = state
        .store
        .migrate_standalone_pool(&principal, &pool_id, &req)
        .await?;
    Ok((StatusCode::CREATED, Json(migrated)))
}

async fn handle_list_serial_pool_migrations(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(pool_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let pool = state.store.get_serial_pool(&pool_id).await?;
    require_rbac(
        &principal,
        RbacAction::ReadSerialPools,
        &serial_pool_scope(&pool),
    )?;
    let migrations = state.store.list_serial_pool_migrations(&pool_id).await?;
    Ok(Json(migrations))
}

async fn handle_create_sso_provider(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(tenant_id): Path<String>,
    Json(req): Json<CreateSsoProviderRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(
        &principal,
        RbacAction::ManageRbac,
        &ScopeTarget::tenant(&tenant_id),
    )?;
    let provider = state
        .store
        .create_sso_provider(&tenant_id, &req, &principal.user_id)
        .await?;
    Ok((StatusCode::CREATED, Json(provider)))
}

async fn handle_list_sso_providers(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(tenant_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(
        &principal,
        RbacAction::ManageRbac,
        &ScopeTarget::tenant(&tenant_id),
    )?;
    let providers = state.store.list_sso_providers(&tenant_id).await?;
    Ok(Json(providers))
}

async fn handle_get_sso_provider(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let provider = state.store.get_sso_provider(&id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageRbac,
        &ScopeTarget::tenant(&provider.tenant_id),
    )?;
    Ok(Json(provider))
}

async fn handle_update_sso_provider(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(req): Json<UpdateSsoProviderRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let existing = state.store.get_sso_provider(&id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageRbac,
        &ScopeTarget::tenant(&existing.tenant_id),
    )?;
    let updated = state
        .store
        .update_sso_provider(&id, &req, &principal.user_id)
        .await?;
    Ok(Json(updated))
}

async fn handle_delete_sso_provider(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let existing = state.store.get_sso_provider(&id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageRbac,
        &ScopeTarget::tenant(&existing.tenant_id),
    )?;
    state
        .store
        .delete_sso_provider(&id, &principal.user_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn handle_create_idp_group_mapping(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
    Json(req): Json<CreateIdpGroupMappingRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let provider = state.store.get_sso_provider(&provider_id).await?;
    let target = if req.scope_type == ScopeType::Global {
        ScopeTarget::global()
    } else {
        ScopeTarget::tenant(&provider.tenant_id)
    };
    require_rbac(&principal, RbacAction::ManageRbac, &target)?;
    let mapping = state
        .store
        .create_idp_group_mapping(&provider_id, &req, &principal.user_id)
        .await?;
    Ok((StatusCode::CREATED, Json(mapping)))
}

async fn handle_list_idp_group_mappings(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(provider_id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let provider = state.store.get_sso_provider(&provider_id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageRbac,
        &ScopeTarget::tenant(&provider.tenant_id),
    )?;
    let mappings = state.store.list_idp_group_mappings(&provider_id).await?;
    Ok(Json(mappings))
}

async fn handle_delete_idp_group_mapping(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let mapping = state.store.get_idp_group_mapping(&id).await?;
    let provider = state.store.get_sso_provider(&mapping.provider_id).await?;
    require_rbac(
        &principal,
        RbacAction::ManageRbac,
        &ScopeTarget::tenant(&provider.tenant_id),
    )?;
    state
        .store
        .delete_idp_group_mapping(&id, &principal.user_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn handle_oidc_authorize(
    State(state): State<HubAppState>,
    Path(provider_id): Path<String>,
    body: Option<Json<OidcAuthorizeRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let resp = state
        .store
        .begin_oidc_authorization(&provider_id, &req)
        .await?;
    Ok(Json(resp))
}

async fn handle_oidc_callback(
    State(state): State<HubAppState>,
    Path(provider_id): Path<String>,
    Json(req): Json<OidcCallbackRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let login = state
        .store
        .complete_oidc_callback(&provider_id, &req)
        .await?;
    Ok(Json(login))
}

async fn handle_saml_authorize(
    State(state): State<HubAppState>,
    Path(provider_id): Path<String>,
    body: Option<Json<SamlAuthnInitRequest>>,
) -> Result<impl IntoResponse, ApiError> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let resp = state
        .store
        .begin_saml_authn_request(&provider_id, &req)
        .await?;
    Ok(Json(resp))
}

async fn handle_saml_acs(
    State(state): State<HubAppState>,
    Path(provider_id): Path<String>,
    Json(req): Json<SamlAcsRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let login = state.store.complete_saml_acs(&provider_id, &req).await?;
    Ok(Json(login))
}

async fn handle_ldap_login(
    State(state): State<HubAppState>,
    Path(provider_id): Path<String>,
    Json(req): Json<LdapLoginRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let login = state.store.authenticate_ldap(&provider_id, &req).await?;
    Ok(Json(login))
}

async fn handle_get_pki_ca(
    State(state): State<HubAppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let _principal = authenticate(&state, &headers).await?;
    let info = state.store.get_hub_ca_info()?;
    Ok(Json(info))
}

async fn handle_mint_enrollment_token(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Json(req): Json<MintEnrollmentTokenRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let target = ScopeTarget {
        tenant_id: Some(req.tenant_id.clone()),
        site_id: Some(req.site_id.clone()),
        line_id: req.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ManageOrg, &target)?;
    let issued = state.store.mint_enrollment_token(&principal, &req).await?;
    Ok((StatusCode::CREATED, Json(issued)))
}

async fn handle_enroll_edge(
    State(state): State<HubAppState>,
    Json(req): Json<EnrollEdgeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let enrolled = state.store.redeem_enrollment_token(&req).await?;
    Ok((StatusCode::CREATED, Json(enrolled)))
}

async fn handle_revoke_edge_node(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Json(req): Json<RevokeEdgeNodeRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    let node = state.store.get_edge_node(&req.edge_node_id).await?;
    let target = ScopeTarget {
        tenant_id: Some(node.tenant_id.clone()),
        site_id: Some(node.site_id.clone()),
        line_id: node.line_id.clone(),
    };
    require_rbac(&principal, RbacAction::ManageOrg, &target)?;
    let record = state.store.revoke_edge_node(&principal, &req).await?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn handle_list_revoked_nodes(
    State(state): State<HubAppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    if !principal
        .assignments
        .iter()
        .any(|(role, _, _)| role.permits(RbacAction::ReadOrg))
    {
        return Err(ApiError(HubError::Forbidden(
            "ReadOrg role required to list revoked nodes".to_owned(),
        )));
    }
    let records = state.store.list_revoked_nodes().await?;
    Ok(Json(records))
}

async fn handle_add_byo_ca(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Json(req): Json<AddByoCaRequest>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(
        &principal,
        RbacAction::ManageTenants,
        &ScopeTarget::global(),
    )?;
    let anchor = state.store.add_byo_ca_anchor(&principal, &req).await?;
    Ok((StatusCode::CREATED, Json(anchor)))
}

async fn handle_list_byo_ca(
    State(state): State<HubAppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    if !principal
        .assignments
        .iter()
        .any(|(role, _, _)| role.permits(RbacAction::ManageOrg))
    {
        return Err(ApiError(HubError::Forbidden(
            "ManageOrg role required to list BYO-CA trust anchors".to_owned(),
        )));
    }
    let anchors = state.store.list_byo_ca_anchors().await?;
    Ok(Json(anchors))
}

async fn handle_delete_byo_ca(
    State(state): State<HubAppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let principal = authenticate(&state, &headers).await?;
    require_rbac(
        &principal,
        RbacAction::ManageTenants,
        &ScopeTarget::global(),
    )?;
    state.store.delete_byo_ca_anchor(&principal, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}
