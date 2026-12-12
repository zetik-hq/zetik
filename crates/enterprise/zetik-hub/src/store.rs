//! PostgreSQL 17+ persistence, authentication, RBAC, and append-only audit ledger for `zetik-hub`.

// Rust guideline compliant 2026-10-09

use std::fmt::{Debug, Formatter};
use std::str::FromStr as _;
use std::sync::atomic::{AtomicI64, AtomicU64};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod, Runtime};
use tokio::sync::broadcast;
use tokio_postgres::config::SslMode;
use tokio_postgres::{Config as PgConfig, NoTls, Transaction};
use zetik_crypto::{
    AUDIT_HASH_LEN, AuditHash, CompositeVerifyingKey, SymmetricKey, compute_audit_entry_hash,
    compute_sha256, hash_password, verify_password,
};

use crate::compliance_key::{ComplianceSigner, initialize_compliance_key};
use crate::config::{HubConfig, PgTlsMode};
use crate::error::HubError;
use crate::ledger_ingest::LedgerIngestionHook;
use crate::license::HubLicense;
use crate::migrations::{format_unix_secs_rfc3339, now_rfc3339, run_migrations};
use crate::models::{
    AuditLedgerEntry, AuthSessionToken, BreakGlassBootstrapRequest, BreakGlassLoginRequest,
    BreakGlassRotateRequest, CreateRbacAssignmentRequest, CreateUserRequest, RbacAssignmentRecord,
    UserRecord,
};
use crate::pki::PkiRuntimeState;
use crate::pki_store::initialize_pki_state;
use crate::rbac::{Role, ScopeType};
use crate::tls::build_pg_tls_connector;

/// Minimum length for local break-glass administrator passwords.
///
/// Matches NIST SP 800-63B / industrial control-plane guidance for privileged local credentials.
pub const MIN_BREAK_GLASS_PASSWORD_LEN: usize = 12;

/// Advisory lock key serializing append-only `print_ledger` hash-chain inserts.
///
/// Derived from ASCII `ZTKHAUD1` (`0x5A54_4B48_4155_4431`) so concurrent writers
/// compute strictly monotonic `seq_no` and `prev_entry_hash` links without races.
const LEDGER_ADVISORY_LOCK_KEY: i64 = 0x5A54_4B48_4155_4431;

/// Authenticated session principal resolved from a bearer token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedPrincipal {
    /// Authenticated user identifier.
    pub user_id: String,
    /// Authenticated username.
    pub username: String,
    /// Session identifier for logout and auditing.
    pub session_id: String,
    /// Whether this session belongs to the local break-glass administrator.
    pub is_break_glass: bool,
    /// Active RBAC `(role, scope_type, scope_id)` assignments for this user.
    pub assignments: Vec<(Role, ScopeType, String)>,
}

/// Internal broadcast event notifying active Edge gRPC sync streams of Hub mutations.
#[derive(Debug, Clone)]
pub(crate) enum HubSyncEvent {
    /// A template commit transitioned to `APPROVED_PROD` and entered `template_sync_log`.
    TemplateApproved { tenant_id: String },
    /// A Range Lease was allocated for `edge_node_id` and entered `lease_sync_log`.
    LeaseAllocated { edge_node_id: String },
    /// An Edge node was revoked and any active sync stream must terminate immediately.
    NodeRevoked { edge_node_id: String },
}

/// PostgreSQL 17+ storage handle for `zetik-hub`.
#[derive(Clone)]
pub struct HubStore {
    pub(crate) pool: Pool,
    applied_migrations: Vec<u32>,
    pub(crate) session_ttl_secs: u64,
    ledger_hook: Option<Arc<dyn LedgerIngestionHook>>,
    pub(crate) pki_state: Arc<RwLock<PkiRuntimeState>>,
    pub(crate) clock_offset_secs: Arc<AtomicI64>,
    /// Base of the logical clock when frozen for tests; `0` means the wall clock.
    pub(crate) frozen_clock_base_secs: Arc<AtomicU64>,
    pub(crate) default_enrollment_token_ttl_secs: u64,
    pub(crate) leaf_cert_validity_days: u32,
    pub(crate) renewal_window_days: u32,
    pub(crate) sync_events: broadcast::Sender<HubSyncEvent>,
    pub(crate) compliance_signer: Arc<dyn ComplianceSigner>,
    pub(crate) license: Option<Arc<HubLicense>>,
    /// CA master key: encrypts the license node seed at rest.
    pub(crate) ca_master_key: Arc<SymmetricKey>,
}

impl Debug for HubStore {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubStore")
            .field("applied_migrations", &self.applied_migrations)
            .field("session_ttl_secs", &self.session_ttl_secs)
            .field("has_ledger_hook", &self.ledger_hook.is_some())
            .field("has_license", &self.license.is_some())
            .finish_non_exhaustive()
    }
}

impl HubStore {
    /// Connects to PostgreSQL 17+ using pure-Rust TLS and applies embedded migrations.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `config.database_url` is malformed,
    /// [`HubError::Tls`] if the `rustls-pure` TLS connector cannot be built, or
    /// [`HubError::Database`] if connecting or running migrations fails.
    pub async fn connect(config: &HubConfig) -> Result<Self, HubError> {
        let mut pg_config = PgConfig::from_str(&config.database_url)
            .map_err(|err| HubError::InvalidInput(format!("invalid database_url: {err}")))?;

        let mgr_cfg = ManagerConfig {
            recycling_method: RecyclingMethod::Fast,
        };

        let manager = match config.pg_tls_mode {
            PgTlsMode::Disable => {
                pg_config.ssl_mode(SslMode::Disable);
                Manager::from_config(pg_config, NoTls, mgr_cfg)
            }
            PgTlsMode::Prefer => {
                pg_config.ssl_mode(SslMode::Prefer);
                let tls = build_pg_tls_connector(config.pg_ca_pem.as_deref())?;
                Manager::from_config(pg_config, tls, mgr_cfg)
            }
            PgTlsMode::Require => {
                pg_config.ssl_mode(SslMode::Require);
                let tls = build_pg_tls_connector(config.pg_ca_pem.as_deref())?;
                Manager::from_config(pg_config, tls, mgr_cfg)
            }
        };

        let pool = Pool::builder(manager)
            .max_size(config.max_pool_size.max(1))
            .runtime(Runtime::Tokio1)
            .build()
            .map_err(|err| HubError::Database(format!("build postgres pool: {err}")))?;

        let mut client = pool
            .get()
            .await
            .map_err(|err| HubError::Database(format!("connect to postgres: {err}")))?;

        let applied_migrations = run_migrations(&mut client).await?;
        let pki_state = initialize_pki_state(&mut client, config).await?;
        let compliance_signer = initialize_compliance_key(&mut client, config).await?;
        let ca_master_key = config
            .ca_master_key
            .map(SymmetricKey::from_bytes)
            .ok_or_else(|| {
                HubError::InvalidInput("ca_master_key is required to open the Hub store".to_owned())
            })?;
        let (sync_events, _) = broadcast::channel(256);

        Ok(Self {
            pool,
            applied_migrations,
            session_ttl_secs: config.session_ttl_secs,
            ledger_hook: None,
            pki_state,
            clock_offset_secs: Arc::new(AtomicI64::new(0)),
            frozen_clock_base_secs: Arc::new(AtomicU64::new(0)),
            default_enrollment_token_ttl_secs: config.default_enrollment_token_ttl_secs,
            leaf_cert_validity_days: config.leaf_cert_validity_days,
            renewal_window_days: config.renewal_window_days,
            sync_events,
            compliance_signer,
            license: None,
            ca_master_key: Arc::new(ca_master_key),
        })
    }

    /// Attaches the `.zlic` license runtime: license routes and `max_sites` enforcement.
    ///
    /// Without a license runtime the Hub serves a community license view and does
    /// not cap Edge enrollments.
    #[must_use]
    pub fn with_license(mut self, license: Arc<HubLicense>) -> Self {
        self.license = Some(license);
        self
    }

    /// Returns the attached `.zlic` license runtime, if any.
    #[must_use]
    pub fn license(&self) -> Option<&Arc<HubLicense>> {
        self.license.as_ref()
    }

    /// Returns the identifier of the active Compliance PQC Authority Key.
    #[must_use]
    pub fn compliance_key_id(&self) -> &str {
        self.compliance_signer.key_id()
    }

    /// Returns the public verifying key of the active Compliance PQC Authority Key.
    #[must_use]
    pub fn compliance_verifying_key(&self) -> CompositeVerifyingKey {
        self.compliance_signer.verifying_key()
    }

    pub(crate) fn set_ledger_hook(&mut self, hook: Option<Arc<dyn LedgerIngestionHook>>) {
        self.ledger_hook = hook;
    }

    pub(crate) fn ledger_hook(&self) -> Option<&Arc<dyn LedgerIngestionHook>> {
        self.ledger_hook.as_ref()
    }

    /// Returns the sorted list of embedded migration versions applied to this database.
    #[must_use]
    pub fn applied_migrations(&self) -> &[u32] {
        &self.applied_migrations
    }

    /// Bootstraps the single encrypted local break-glass administrator account.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for an empty username or short password,
    /// [`HubError::Conflict`] if a break-glass administrator already exists, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn bootstrap_break_glass(
        &self,
        req: &BreakGlassBootstrapRequest,
    ) -> Result<UserRecord, HubError> {
        let username = req.username.trim();
        if username.is_empty() {
            return Err(HubError::InvalidInput(
                "break-glass username must not be empty".to_owned(),
            ));
        }
        if req.password.len() < MIN_BREAK_GLASS_PASSWORD_LEN {
            return Err(HubError::InvalidInput(format!(
                "break-glass password must be at least {MIN_BREAK_GLASS_PASSWORD_LEN} characters"
            )));
        }

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin bootstrap tx: {err}")))?;

        let existing: i64 = tx
            .query_one(
                "SELECT COUNT(*) FROM hub_users WHERE is_break_glass = TRUE",
                &[],
            )
            .await
            .map_err(|err| HubError::Database(format!("check break-glass count: {err}")))?
            .get(0);

        if existing > 0 {
            return Err(HubError::Conflict(
                "break-glass administrator is already bootstrapped".to_owned(),
            ));
        }

        let user_id = generate_id("usr")?;
        let now = now_rfc3339();
        let salt = generate_random_bytes::<16>()?;
        let password_hash = hash_password_blocking(req.password.clone(), salt).await?;

        tx.execute(
            "INSERT INTO hub_users (id, username, display_name, email, is_break_glass, disabled, created_at, updated_at)
             VALUES ($1, $2, $3, NULL, TRUE, FALSE, $4, $4)",
            &[&user_id, &username, &"Break-Glass Administrator", &now],
        )
        .await
        .map_err(map_pg_err)?;

        let salt_slice: &[u8] = &salt;
        let hash_slice: &[u8] = &password_hash;
        tx.execute(
            "INSERT INTO break_glass_credentials (user_id, password_salt, password_hash, rotated_at, created_at)
             VALUES ($1, $2, $3, $4, $4)",
            &[&user_id, &salt_slice, &hash_slice, &now],
        )
        .await
        .map_err(map_pg_err)?;

        let assign_id = generate_id("rbac")?;
        tx.execute(
            "INSERT INTO rbac_assignments (id, user_id, role, scope_type, scope_id, granted_by, created_at)
             VALUES ($1, $2, 'SUPER_ADMIN', 'GLOBAL', '*', $2, $3)",
            &[&assign_id, &user_id, &now],
        )
        .await
        .map_err(map_pg_err)?;

        let payload = serde_json::json!({
            "username": username,
            "action": "break_glass_bootstrap",
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "BREAK_GLASS_BOOTSTRAPPED",
            &user_id,
            "BREAK_GLASS",
            &payload,
            None,
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit bootstrap tx: {err}")))?;

        Ok(UserRecord {
            id: user_id,
            username: username.to_owned(),
            display_name: "Break-Glass Administrator".to_owned(),
            email: None,
            is_break_glass: true,
            disabled: false,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Returns whether the local break-glass administrator has been bootstrapped.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] if the PostgreSQL query fails.
    pub async fn is_break_glass_bootstrapped(&self) -> Result<bool, HubError> {
        let client = self.get_client().await?;
        let count: i64 = client
            .query_one(
                "SELECT COUNT(*) FROM hub_users WHERE is_break_glass = TRUE",
                &[],
            )
            .await
            .map_err(|err| HubError::Database(format!("check break-glass count: {err}")))?
            .get(0);
        Ok(count > 0)
    }

    /// Lists enabled SSO providers with non-secret metadata for the login screen.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] if the PostgreSQL query fails.
    pub async fn list_enabled_sso_providers_public(
        &self,
    ) -> Result<Vec<crate::models::PublicSsoProviderSummary>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, tenant_id, slug, display_name, provider_type
                 FROM sso_providers
                 WHERE enabled = TRUE
                 ORDER BY display_name ASC, id ASC",
                &[],
            )
            .await
            .map_err(|err| HubError::Database(format!("list public sso providers: {err}")))?;

        Ok(rows
            .into_iter()
            .map(|row| crate::models::PublicSsoProviderSummary {
                id: row.get(0),
                tenant_id: row.get(1),
                slug: row.get(2),
                display_name: row.get(3),
                provider_type: row.get(4),
            })
            .collect())
    }

    /// Authenticates the local break-glass administrator and records the attempt in the audit ledger.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Unauthorized`] if credentials are invalid or the account is disabled,
    /// or [`HubError::Database`] on PostgreSQL failure.
    pub async fn login_break_glass(
        &self,
        req: &BreakGlassLoginRequest,
    ) -> Result<AuthSessionToken, HubError> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin login tx: {err}")))?;

        let row = tx
            .query_opt(
                "SELECT u.id, u.disabled, c.password_salt, c.password_hash
                 FROM hub_users u
                 JOIN break_glass_credentials c ON c.user_id = u.id
                 WHERE u.username = $1 AND u.is_break_glass = TRUE",
                &[&req.username],
            )
            .await
            .map_err(map_pg_err)?;

        let Some(row) = row else {
            let payload = serde_json::json!({
                "username": req.username,
                "reason": "unknown_break_glass_user",
            })
            .to_string();
            append_audit_in_tx(
                &tx,
                "BREAK_GLASS_LOGIN_FAILED",
                &req.username,
                "BREAK_GLASS",
                &payload,
                None,
                None,
                None,
            )
            .await?;
            tx.commit()
                .await
                .map_err(|err| HubError::Database(format!("commit failed login audit: {err}")))?;
            return Err(HubError::Unauthorized(
                "invalid break-glass credentials".to_owned(),
            ));
        };

        let user_id: String = row.get(0);
        let disabled: bool = row.get(1);
        let salt_bytes: Vec<u8> = row.get(2);
        let hash_bytes: Vec<u8> = row.get(3);

        let salt: [u8; 16] = salt_bytes
            .try_into()
            .map_err(|_| HubError::Internal("stored break-glass salt length invalid".to_owned()))?;
        let expected_hash: [u8; 32] = hash_bytes
            .try_into()
            .map_err(|_| HubError::Internal("stored break-glass hash length invalid".to_owned()))?;

        let password_ok = !disabled
            && verify_password_blocking(req.password.clone(), salt, expected_hash).await?;
        if !password_ok {
            let payload = serde_json::json!({
                "username": req.username,
                "reason": if disabled { "account_disabled" } else { "invalid_password" },
            })
            .to_string();
            append_audit_in_tx(
                &tx,
                "BREAK_GLASS_LOGIN_FAILED",
                &user_id,
                "BREAK_GLASS",
                &payload,
                None,
                None,
                None,
            )
            .await?;
            tx.commit()
                .await
                .map_err(|err| HubError::Database(format!("commit failed login audit: {err}")))?;
            return Err(HubError::Unauthorized(
                "invalid break-glass credentials".to_owned(),
            ));
        }

        let token = issue_session_in_tx(&tx, &user_id, true, self.session_ttl_secs).await?;

        let payload = serde_json::json!({
            "username": req.username,
            "action": "break_glass_login",
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "BREAK_GLASS_LOGIN_SUCCEEDED",
            &user_id,
            "BREAK_GLASS",
            &payload,
            None,
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit login tx: {err}")))?;

        Ok(token)
    }

    /// Rotates the break-glass administrator password, revokes prior sessions, and audits the rotation.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Forbidden`] if `principal` is not a break-glass session,
    /// [`HubError::Unauthorized`] if `current_password` does not match,
    /// [`HubError::InvalidInput`] if `new_password` is too short, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn rotate_break_glass_password(
        &self,
        principal: &AuthenticatedPrincipal,
        req: &BreakGlassRotateRequest,
    ) -> Result<AuthSessionToken, HubError> {
        if !principal.is_break_glass {
            return Err(HubError::Forbidden(
                "only the local break-glass session can rotate break-glass credentials".to_owned(),
            ));
        }
        if req.new_password.len() < MIN_BREAK_GLASS_PASSWORD_LEN {
            return Err(HubError::InvalidInput(format!(
                "new break-glass password must be at least {MIN_BREAK_GLASS_PASSWORD_LEN} characters"
            )));
        }

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin rotate tx: {err}")))?;

        let row = tx
            .query_opt(
                "SELECT password_salt, password_hash FROM break_glass_credentials WHERE user_id = $1",
                &[&principal.user_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound("break-glass credential record not found".to_owned()))?;

        let salt: [u8; 16] = row
            .get::<_, Vec<u8>>(0)
            .try_into()
            .map_err(|_| HubError::Internal("stored break-glass salt length invalid".to_owned()))?;
        let expected_hash: [u8; 32] = row
            .get::<_, Vec<u8>>(1)
            .try_into()
            .map_err(|_| HubError::Internal("stored break-glass hash length invalid".to_owned()))?;

        if !verify_password_blocking(req.current_password.clone(), salt, expected_hash).await? {
            return Err(HubError::Unauthorized(
                "current break-glass password is incorrect".to_owned(),
            ));
        }

        let now = now_rfc3339();
        let new_salt = generate_random_bytes::<16>()?;
        let new_hash = hash_password_blocking(req.new_password.clone(), new_salt).await?;
        let new_salt_slice: &[u8] = &new_salt;
        let new_hash_slice: &[u8] = &new_hash;

        tx.execute(
            "UPDATE break_glass_credentials
             SET password_salt = $2, password_hash = $3, rotated_at = $4
             WHERE user_id = $1",
            &[&principal.user_id, &new_salt_slice, &new_hash_slice, &now],
        )
        .await
        .map_err(map_pg_err)?;

        tx.execute(
            "UPDATE hub_sessions SET revoked_at = $2 WHERE user_id = $1 AND revoked_at IS NULL",
            &[&principal.user_id, &now],
        )
        .await
        .map_err(map_pg_err)?;

        let fresh_token =
            issue_session_in_tx(&tx, &principal.user_id, true, self.session_ttl_secs).await?;

        let payload = serde_json::json!({
            "username": principal.username,
            "action": "break_glass_password_rotated",
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "BREAK_GLASS_CREDENTIAL_ROTATED",
            &principal.user_id,
            "BREAK_GLASS",
            &payload,
            None,
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit rotate tx: {err}")))?;

        Ok(fresh_token)
    }

    /// Resolves a bearer token into an [`AuthenticatedPrincipal`] with its RBAC assignments.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Unauthorized`] if the token is unknown, revoked, expired, or disabled,
    /// or [`HubError::Database`] on PostgreSQL failure.
    pub async fn authenticate_bearer(
        &self,
        raw_token: &str,
    ) -> Result<AuthenticatedPrincipal, HubError> {
        if raw_token.is_empty() {
            return Err(HubError::Unauthorized("missing bearer token".to_owned()));
        }
        let token_hash = compute_sha256(raw_token.as_bytes());
        let token_hash_slice: &[u8] = &token_hash;
        let now = now_rfc3339();

        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT s.id, s.user_id, s.is_break_glass, s.expires_at, s.revoked_at,
                        u.username, u.disabled
                 FROM hub_sessions s
                 JOIN hub_users u ON u.id = s.user_id
                 WHERE s.token_hash = $1",
                &[&token_hash_slice],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::Unauthorized("invalid session token".to_owned()))?;

        let session_id: String = row.get(0);
        let user_id: String = row.get(1);
        let is_break_glass: bool = row.get(2);
        let expires_at: String = row.get(3);
        let revoked_at: Option<String> = row.get(4);
        let username: String = row.get(5);
        let disabled: bool = row.get(6);

        if disabled || revoked_at.is_some() || expires_at <= now {
            return Err(HubError::Unauthorized(
                "session expired, revoked, or user disabled".to_owned(),
            ));
        }

        let _ = client
            .execute(
                "UPDATE hub_sessions SET last_seen_at = $2 WHERE id = $1",
                &[&session_id, &now],
            )
            .await;

        let assign_rows = client
            .query(
                "SELECT role, scope_type, scope_id FROM rbac_assignments WHERE user_id = $1",
                &[&user_id],
            )
            .await
            .map_err(map_pg_err)?;

        let mut assignments = Vec::with_capacity(assign_rows.len());
        for arow in assign_rows {
            let role = Role::parse(arow.get::<_, &str>(0))?;
            let scope_type = ScopeType::parse(arow.get::<_, &str>(1))?;
            let scope_id: String = arow.get(2);
            assignments.push((role, scope_type, scope_id));
        }

        Ok(AuthenticatedPrincipal {
            user_id,
            username,
            session_id,
            is_break_glass,
            assignments,
        })
    }

    /// Revokes an active session by its session identifier.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn revoke_session(&self, session_id: &str) -> Result<(), HubError> {
        let now = now_rfc3339();
        let client = self.get_client().await?;
        client
            .execute(
                "UPDATE hub_sessions SET revoked_at = $2 WHERE id = $1 AND revoked_at IS NULL",
                &[&session_id, &now],
            )
            .await
            .map_err(map_pg_err)?;
        Ok(())
    }

    /// Creates a non-break-glass control-plane user.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for an empty username, [`HubError::Conflict`] for
    /// duplicate usernames, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn create_user(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &CreateUserRequest,
    ) -> Result<UserRecord, HubError> {
        let username = req.username.trim();
        if username.is_empty() {
            return Err(HubError::InvalidInput(
                "username must not be empty".to_owned(),
            ));
        }
        let display_name = if req.display_name.trim().is_empty() {
            username
        } else {
            req.display_name.trim()
        };

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin create_user tx: {err}")))?;

        let id = generate_id("usr")?;
        let now = now_rfc3339();

        tx.execute(
            "INSERT INTO hub_users (id, username, display_name, email, is_break_glass, disabled, created_at, updated_at)
             VALUES ($1, $2, $3, $4, FALSE, FALSE, $5, $5)",
            &[&id, &username, &display_name, &req.email, &now],
        )
        .await
        .map_err(map_pg_err)?;

        if actor.is_break_glass {
            let payload = serde_json::json!({
                "action": "create_user",
                "target_user_id": id,
                "username": username,
            })
            .to_string();
            append_audit_in_tx(
                &tx,
                "BREAK_GLASS_ACTION",
                &actor.user_id,
                "BREAK_GLASS",
                &payload,
                None,
                None,
                None,
            )
            .await?;
        }

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit create_user tx: {err}")))?;

        Ok(UserRecord {
            id,
            username: username.to_owned(),
            display_name: display_name.to_owned(),
            email: req.email.clone(),
            is_break_glass: false,
            disabled: false,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Lists all registered control-plane users.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_users(&self) -> Result<Vec<UserRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, username, display_name, email, is_break_glass, disabled, created_at, updated_at
                 FROM hub_users ORDER BY created_at, id",
                &[],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows
            .into_iter()
            .map(|r| UserRecord {
                id: r.get(0),
                username: r.get(1),
                display_name: r.get(2),
                email: r.get(3),
                is_break_glass: r.get(4),
                disabled: r.get(5),
                created_at: r.get(6),
                updated_at: r.get(7),
            })
            .collect())
    }

    /// Issues an authenticated bearer session token for an existing user.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if `user_id` does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn issue_user_session(
        &self,
        actor: &AuthenticatedPrincipal,
        user_id: &str,
    ) -> Result<AuthSessionToken, HubError> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin issue_user_session tx: {err}")))?;

        let row = tx
            .query_opt(
                "SELECT is_break_glass, disabled FROM hub_users WHERE id = $1",
                &[&user_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("user not found: {user_id}")))?;

        let is_break_glass: bool = row.get(0);
        let disabled: bool = row.get(1);
        if disabled {
            return Err(HubError::Conflict(format!("user is disabled: {user_id}")));
        }

        let token =
            issue_session_in_tx(&tx, user_id, is_break_glass, self.session_ttl_secs).await?;

        if actor.is_break_glass {
            let payload = serde_json::json!({
                "action": "issue_user_session",
                "target_user_id": user_id,
            })
            .to_string();
            append_audit_in_tx(
                &tx,
                "BREAK_GLASS_ACTION",
                &actor.user_id,
                "BREAK_GLASS",
                &payload,
                None,
                None,
                None,
            )
            .await?;
        }

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit issue_user_session tx: {err}")))?;

        Ok(token)
    }

    /// Grants an RBAC role assignment to a user at the specified hierarchy scope.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `scope_id` is empty or incompatible with `scope_type`,
    /// [`HubError::NotFound`] if the user or scope target does not exist, [`HubError::Conflict`]
    /// on duplicate assignment, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn create_rbac_assignment(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &CreateRbacAssignmentRequest,
    ) -> Result<RbacAssignmentRecord, HubError> {
        let scope_id = req.scope_id.trim();
        if scope_id.is_empty() {
            return Err(HubError::InvalidInput(
                "scope_id must not be empty".to_owned(),
            ));
        }
        if req.scope_type == ScopeType::Global && scope_id != "*" {
            return Err(HubError::InvalidInput(
                "GLOBAL scope_type requires scope_id '*'".to_owned(),
            ));
        }

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin rbac assignment tx: {err}")))?;

        let id = generate_id("rbac")?;
        let now = now_rfc3339();
        let role_str = req.role.as_str();
        let scope_str = req.scope_type.as_str();

        tx.execute(
            "INSERT INTO rbac_assignments (id, user_id, role, scope_type, scope_id, granted_by, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
            &[&id, &req.user_id, &role_str, &scope_str, &scope_id, &actor.user_id, &now],
        )
        .await
        .map_err(map_pg_err)?;

        let event_type = if actor.is_break_glass {
            "BREAK_GLASS_RBAC_GRANTED"
        } else {
            "RBAC_ASSIGNMENT_CREATED"
        };
        let actor_kind = if actor.is_break_glass {
            "BREAK_GLASS"
        } else {
            "USER"
        };
        let payload = serde_json::json!({
            "assignment_id": id,
            "target_user_id": req.user_id,
            "role": role_str,
            "scope_type": scope_str,
            "scope_id": scope_id,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            event_type,
            &actor.user_id,
            actor_kind,
            &payload,
            None,
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit rbac assignment tx: {err}")))?;

        Ok(RbacAssignmentRecord {
            id,
            user_id: req.user_id.clone(),
            role: req.role,
            scope_type: req.scope_type,
            scope_id: scope_id.to_owned(),
            granted_by: actor.user_id.clone(),
            created_at: now,
        })
    }

    /// Lists RBAC assignments, optionally filtered by `user_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_rbac_assignments(
        &self,
        user_id: Option<&str>,
    ) -> Result<Vec<RbacAssignmentRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = if let Some(uid) = user_id {
            client
                .query(
                    "SELECT id, user_id, role, scope_type, scope_id, granted_by, created_at
                     FROM rbac_assignments WHERE user_id = $1 ORDER BY created_at, id",
                    &[&uid],
                )
                .await
                .map_err(map_pg_err)?
        } else {
            client
                .query(
                    "SELECT id, user_id, role, scope_type, scope_id, granted_by, created_at
                     FROM rbac_assignments ORDER BY created_at, id",
                    &[],
                )
                .await
                .map_err(map_pg_err)?
        };

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(RbacAssignmentRecord {
                id: row.get(0),
                user_id: row.get(1),
                role: Role::parse(row.get::<_, &str>(2))?,
                scope_type: ScopeType::parse(row.get::<_, &str>(3))?,
                scope_id: row.get(4),
                granted_by: row.get(5),
                created_at: row.get(6),
            });
        }
        Ok(out)
    }

    /// Deletes an RBAC assignment by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the assignment does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn delete_rbac_assignment(
        &self,
        actor: &AuthenticatedPrincipal,
        assignment_id: &str,
    ) -> Result<(), HubError> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin delete rbac tx: {err}")))?;

        let affected = tx
            .execute(
                "DELETE FROM rbac_assignments WHERE id = $1",
                &[&assignment_id],
            )
            .await
            .map_err(map_pg_err)?;
        if affected == 0 {
            return Err(HubError::NotFound(format!(
                "rbac assignment not found: {assignment_id}"
            )));
        }

        let event_type = if actor.is_break_glass {
            "BREAK_GLASS_RBAC_REVOKED"
        } else {
            "RBAC_ASSIGNMENT_DELETED"
        };
        let actor_kind = if actor.is_break_glass {
            "BREAK_GLASS"
        } else {
            "USER"
        };
        let payload = serde_json::json!({ "assignment_id": assignment_id }).to_string();
        append_audit_in_tx(
            &tx,
            event_type,
            &actor.user_id,
            actor_kind,
            &payload,
            None,
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit delete rbac tx: {err}")))?;
        Ok(())
    }

    /// Lists entries from the central append-only `print_ledger` in ascending `seq_no` order.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_audit_ledger(&self, limit: i64) -> Result<Vec<AuditLedgerEntry>, HubError> {
        let capped = limit.clamp(1, 1_000);
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT seq_no, event_id, event_type, occurred_at, actor_id, actor_kind,
                        payload_json, prev_entry_hash, entry_hash
                 FROM print_ledger
                 ORDER BY seq_no ASC
                 LIMIT $1",
                &[&capped],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows
            .into_iter()
            .map(|r| {
                let prev_bytes: Vec<u8> = r.get(7);
                let hash_bytes: Vec<u8> = r.get(8);
                AuditLedgerEntry {
                    seq_no: r.get(0),
                    event_id: r.get(1),
                    event_type: r.get(2),
                    occurred_at: r.get(3),
                    actor_id: r.get(4),
                    actor_kind: r.get(5),
                    payload_json: r.get(6),
                    prev_entry_hash_hex: encode_hex(&prev_bytes),
                    entry_hash_hex: encode_hex(&hash_bytes),
                }
            })
            .collect())
    }

    pub(crate) async fn get_client(&self) -> Result<deadpool_postgres::Client, HubError> {
        self.pool
            .get()
            .await
            .map_err(|err| HubError::Database(format!("acquire postgres connection: {err}")))
    }
}

/// Appends one `SHA-512`-chained entry to `print_ledger` inside an active transaction.
#[expect(
    clippy::too_many_arguments,
    reason = "audit row requires explicit hierarchy scope columns"
)]
pub(crate) async fn append_audit_in_tx(
    tx: &Transaction<'_>,
    event_type: &str,
    actor_id: &str,
    actor_kind: &str,
    payload_json: &str,
    tenant_id: Option<&str>,
    site_id: Option<&str>,
    line_id: Option<&str>,
) -> Result<i64, HubError> {
    tx.execute(
        "SELECT pg_advisory_xact_lock($1)",
        &[&LEDGER_ADVISORY_LOCK_KEY],
    )
    .await
    .map_err(|err| HubError::Database(format!("acquire ledger advisory lock: {err}")))?;

    let prev_row = tx
        .query_opt(
            "SELECT seq_no, entry_hash FROM print_ledger ORDER BY seq_no DESC LIMIT 1",
            &[],
        )
        .await
        .map_err(map_pg_err)?;

    let (seq_num, prev_hash) = if let Some(row) = prev_row {
        let last_seq: i64 = row.get(0);
        let last_seq_u64 = u64::try_from(last_seq)
            .map_err(|_| HubError::Internal("negative seq_no in print_ledger".to_owned()))?;
        let next_seq = last_seq_u64
            .checked_add(1)
            .ok_or_else(|| HubError::Internal("print_ledger seq_no overflow".to_owned()))?;
        let prev_bytes: [u8; AUDIT_HASH_LEN] =
            row.get::<_, Vec<u8>>(1).try_into().map_err(|_| {
                HubError::Internal("invalid entry_hash length in print_ledger".to_owned())
            })?;
        (next_seq, AuditHash::from_bytes(prev_bytes))
    } else {
        (1_u64, AuditHash::GENESIS)
    };

    let entry_hash = compute_audit_entry_hash(seq_num, &prev_hash, payload_json.as_bytes());
    let db_seq_no = i64::try_from(seq_num)
        .map_err(|_| HubError::Internal("print_ledger seq_no exceeds i64".to_owned()))?;
    let event_id = generate_id("evt")?;
    let occurred_at = now_rfc3339();
    let prev_slice: &[u8] = prev_hash.as_bytes();
    let hash_slice: &[u8] = entry_hash.as_bytes();

    tx.execute(
        "INSERT INTO print_ledger (
            seq_no, event_id, event_type, occurred_at, tenant_id, site_id, line_id,
            edge_node_id, job_id, actor_id, actor_kind, payload_json, prev_entry_hash, entry_hash
         ) VALUES ($1, $2, $3, $4, $5, $6, $7, NULL, NULL, $8, $9, $10, $11, $12)",
        &[
            &db_seq_no,
            &event_id,
            &event_type,
            &occurred_at,
            &tenant_id,
            &site_id,
            &line_id,
            &actor_id,
            &actor_kind,
            &payload_json,
            &prev_slice,
            &hash_slice,
        ],
    )
    .await
    .map_err(map_pg_err)?;

    Ok(db_seq_no)
}

pub(crate) async fn issue_session_in_tx(
    tx: &Transaction<'_>,
    user_id: &str,
    is_break_glass: bool,
    session_ttl_secs: u64,
) -> Result<AuthSessionToken, HubError> {
    let raw_bytes = generate_random_bytes::<32>()?;
    let raw_token = format!("zhub_{}", encode_hex(&raw_bytes));
    let token_hash = compute_sha256(raw_token.as_bytes());
    let token_hash_slice: &[u8] = &token_hash;

    let session_id = generate_id("ses")?;
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_u64, |d| d.as_secs());
    let now = format_unix_secs_rfc3339(now_secs);
    let expires_at = format_unix_secs_rfc3339(now_secs.saturating_add(session_ttl_secs));

    tx.execute(
        "INSERT INTO hub_sessions (id, user_id, token_hash, is_break_glass, created_at, expires_at, revoked_at, last_seen_at)
         VALUES ($1, $2, $3, $4, $5, $6, NULL, $5)",
        &[&session_id, &user_id, &token_hash_slice, &is_break_glass, &now, &expires_at],
    )
    .await
    .map_err(map_pg_err)?;

    Ok(AuthSessionToken {
        token: raw_token,
        user_id: user_id.to_owned(),
        is_break_glass,
        expires_at,
    })
}

pub(crate) fn generate_random_bytes<const N: usize>() -> Result<[u8; N], HubError> {
    let mut buf = [0_u8; N];
    getrandom::fill(&mut buf)
        .map_err(|err| HubError::Internal(format!("OS CSPRNG failure: {err}")))?;
    Ok(buf)
}

pub(crate) fn generate_id(prefix: &str) -> Result<String, HubError> {
    let raw = generate_random_bytes::<16>()?;
    Ok(format!("{prefix}_{}", encode_hex(&raw)))
}

pub(crate) fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used directly as a function pointer in Result::map_err(map_pg_err)"
)]
pub(crate) fn map_pg_err(err: tokio_postgres::Error) -> HubError {
    if let Some(db_err) = err.as_db_error() {
        match db_err.code().code() {
            "23505" => return HubError::Conflict(db_err.message().to_owned()),
            "23503" => return HubError::NotFound(db_err.message().to_owned()),
            "23514" | "22P02" => return HubError::InvalidInput(db_err.message().to_owned()),
            _ => {}
        }
    }
    HubError::Database(err.to_string())
}

pub(crate) async fn hash_password_blocking(
    password: String,
    salt: [u8; 16],
) -> Result<[u8; 32], HubError> {
    tokio::task::spawn_blocking(move || hash_password(&password, &salt))
        .await
        .map_err(|err| HubError::Internal(format!("password hashing task failed: {err}")))
}

pub(crate) async fn verify_password_blocking(
    password: String,
    salt: [u8; 16],
    expected_hash: [u8; 32],
) -> Result<bool, HubError> {
    tokio::task::spawn_blocking(move || verify_password(&password, &salt, &expected_hash))
        .await
        .map_err(|err| HubError::Internal(format!("password verification task failed: {err}")))
}
