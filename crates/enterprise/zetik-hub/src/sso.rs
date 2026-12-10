//! Enterprise SSO providers, `IdP` group-to-RBAC mappings, and session reconciliation.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeSet;
use std::fmt::{Debug, Display, Formatter};

use serde::{Deserialize, Serialize};
use tokio_postgres::Row;

use crate::error::HubError;
use crate::migrations::now_rfc3339;
use crate::models::{AuthSessionToken, RbacAssignmentRecord, UserRecord};
use crate::rbac::{Role, ScopeType};
use crate::store::{HubStore, append_audit_in_tx, generate_id, issue_session_in_tx, map_pg_err};

/// Default OIDC scopes requested when a provider omits `scopes`.
const DEFAULT_OIDC_SCOPES: &[&str] = &["openid", "profile", "email", "groups"];

/// Default JWT claim name carrying `IdP` group memberships.
const DEFAULT_OIDC_GROUPS_CLAIM: &str = "groups";

/// Supported Enterprise SSO protocol connectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SsoProviderType {
    /// `OpenID` Connect Authorization Code + PKCE (`S256`) + JWKS connector.
    Oidc,
    /// SAML 2.0 Service Provider connector.
    Saml2,
    /// LDAP / Active Directory bind and group sync connector.
    Ldap,
}

impl SsoProviderType {
    /// Canonical database and API string representation of this provider type.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Oidc => "OIDC",
            Self::Saml2 => "SAML2",
            Self::Ldap => "LDAP",
        }
    }

    /// Parses a canonical SSO provider type name.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `value` is not `OIDC`, `SAML2`, or `LDAP`.
    pub fn parse(value: &str) -> Result<Self, HubError> {
        match value {
            "OIDC" => Ok(Self::Oidc),
            "SAML2" => Ok(Self::Saml2),
            "LDAP" => Ok(Self::Ldap),
            other => Err(HubError::InvalidInput(format!(
                "unknown sso provider_type: {other}"
            ))),
        }
    }
}

impl Display for SsoProviderType {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Non-secret `OpenID` Connect provider metadata persisted in `sso_providers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcProviderConfig {
    /// Expected OIDC issuer identifier (`iss` claim).
    pub issuer: String,
    /// OAuth 2.0 / OIDC client identifier (`aud` claim).
    pub client_id: String,
    /// Optional OIDC discovery document URL (`.well-known/openid-configuration`).
    #[serde(default)]
    pub discovery_url: Option<String>,
    /// Optional explicit authorization endpoint URL.
    #[serde(default)]
    pub authorization_endpoint: Option<String>,
    /// Optional explicit token endpoint URL.
    #[serde(default)]
    pub token_endpoint: Option<String>,
    /// Optional explicit JWKS endpoint URL.
    #[serde(default)]
    pub jwks_uri: Option<String>,
    /// Registered redirect URI returned to the `IdP` during Authorization Code flow.
    pub redirect_uri: String,
    /// OIDC scopes requested during authorization (defaults to `openid profile email groups`).
    #[serde(default)]
    pub scopes: Vec<String>,
    /// ID token claim name containing `IdP` group names (defaults to `groups`).
    #[serde(default)]
    pub groups_claim: String,
    /// Optional PEM-encoded CA certificate bundle for `rustls-pure` TLS verification.
    #[serde(default)]
    pub ca_pem: Option<String>,
}

impl OidcProviderConfig {
    /// Validates and normalizes OIDC provider metadata.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if required fields are empty or endpoints are missing.
    pub fn normalized(&self) -> Result<Self, HubError> {
        let issuer = self.issuer.trim();
        let client_id = self.client_id.trim();
        let redirect_uri = self.redirect_uri.trim();
        if issuer.is_empty() {
            return Err(HubError::InvalidInput(
                "oidc.issuer must not be empty".to_owned(),
            ));
        }
        if client_id.is_empty() {
            return Err(HubError::InvalidInput(
                "oidc.client_id must not be empty".to_owned(),
            ));
        }
        if redirect_uri.is_empty() {
            return Err(HubError::InvalidInput(
                "oidc.redirect_uri must not be empty".to_owned(),
            ));
        }

        let discovery_url = normalize_opt_str(self.discovery_url.as_deref());
        let authorization_endpoint = normalize_opt_str(self.authorization_endpoint.as_deref());
        let token_endpoint = normalize_opt_str(self.token_endpoint.as_deref());
        let jwks_uri = normalize_opt_str(self.jwks_uri.as_deref());

        let has_explicit =
            authorization_endpoint.is_some() && token_endpoint.is_some() && jwks_uri.is_some();
        if discovery_url.is_none() && !has_explicit {
            return Err(HubError::InvalidInput(
                "oidc provider requires discovery_url or all of authorization_endpoint, token_endpoint, and jwks_uri".to_owned(),
            ));
        }

        let mut scopes: Vec<String> = self
            .scopes
            .iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        if scopes.is_empty() {
            scopes = DEFAULT_OIDC_SCOPES
                .iter()
                .map(|s| (*s).to_owned())
                .collect();
        } else if !scopes.iter().any(|s| s == "openid") {
            scopes.insert(0, "openid".to_owned());
        }

        let groups_claim = if self.groups_claim.trim().is_empty() {
            DEFAULT_OIDC_GROUPS_CLAIM.to_owned()
        } else {
            self.groups_claim.trim().to_owned()
        };

        Ok(Self {
            issuer: issuer.to_owned(),
            client_id: client_id.to_owned(),
            discovery_url,
            authorization_endpoint,
            token_endpoint,
            jwks_uri,
            redirect_uri: redirect_uri.to_owned(),
            scopes,
            groups_claim,
            ca_pem: normalize_opt_str(self.ca_pem.as_deref()),
        })
    }
}

/// Persisted Enterprise SSO provider record (never exposes client secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsoProviderRecord {
    /// Unique SSO provider identifier.
    pub id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// URL-safe slug unique within the tenant.
    pub slug: String,
    /// Human-readable provider display name.
    pub display_name: String,
    /// Protocol connector type (`OIDC`, `SAML2`, or `LDAP`).
    pub provider_type: SsoProviderType,
    /// Whether this provider accepts logins.
    pub enabled: bool,
    /// Indicates whether a confidential client secret is stored.
    pub has_client_secret: bool,
    /// Typed OIDC metadata when `provider_type` is `OIDC`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oidc: Option<OidcProviderConfig>,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Request payload to create an Enterprise SSO provider under a tenant.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSsoProviderRequest {
    /// URL-safe slug unique within the tenant.
    pub slug: String,
    /// Human-readable provider display name.
    pub display_name: String,
    /// Protocol connector type (`OIDC`, `SAML2`, or `LDAP`).
    pub provider_type: SsoProviderType,
    /// Whether this provider is initially enabled (defaults to `true`).
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Optional confidential client secret (redacted in `Debug` output).
    #[serde(default)]
    pub client_secret: Option<String>,
    /// OIDC metadata required when `provider_type` is `OIDC`.
    #[serde(default)]
    pub oidc: Option<OidcProviderConfig>,
    /// Optional raw JSON configuration for non-OIDC providers.
    #[serde(default)]
    pub raw_config_json: Option<String>,
}

impl Debug for CreateSsoProviderRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreateSsoProviderRequest")
            .field("slug", &self.slug)
            .field("display_name", &self.display_name)
            .field("provider_type", &self.provider_type)
            .field("enabled", &self.enabled)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("oidc", &self.oidc)
            .finish_non_exhaustive()
    }
}

/// Request payload to update an existing Enterprise SSO provider.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSsoProviderRequest {
    /// Optional updated provider display name.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Optional updated enabled flag.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Optional replacement confidential client secret (redacted in `Debug` output).
    #[serde(default)]
    pub client_secret: Option<String>,
    /// Optional replacement OIDC configuration.
    #[serde(default)]
    pub oidc: Option<OidcProviderConfig>,
}

impl Debug for UpdateSsoProviderRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateSsoProviderRequest")
            .field("display_name", &self.display_name)
            .field("enabled", &self.enabled)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("oidc", &self.oidc)
            .finish()
    }
}

/// Mapping from an external `IdP` group identifier to a scoped Zetik RBAC role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdpGroupMappingRecord {
    /// Unique group mapping identifier.
    pub id: String,
    /// Owning SSO provider identifier.
    pub provider_id: String,
    /// External `IdP` group name or DN matched against login assertions.
    pub idp_group: String,
    /// Canonical Zetik RBAC role granted when the group is present.
    pub role: Role,
    /// Hierarchy level of the granted scope (`GLOBAL`, `TENANT`, `SITE`, `LINE`).
    pub scope_type: ScopeType,
    /// Target resource identifier (`*` for `GLOBAL`).
    pub scope_id: String,
    /// Administrator who created this mapping.
    pub created_by: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
}

/// Request payload to map an external `IdP` group to a scoped RBAC role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateIdpGroupMappingRequest {
    /// External `IdP` group identifier.
    pub idp_group: String,
    /// Canonical Zetik RBAC role to grant.
    pub role: Role,
    /// Hierarchy level of the granted scope.
    pub scope_type: ScopeType,
    /// Target resource identifier (`*` for `GLOBAL`).
    pub scope_id: String,
}

/// Protocol-agnostic authenticated SSO identity passed to RBAC reconciliation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SsoAuthenticatedIdentity {
    /// SSO provider identifier that authenticated the user.
    pub provider_id: String,
    /// Stable external subject identifier (`sub`, `NameID`, or LDAP DN).
    pub external_subject: String,
    /// Preferred username for JIT user provisioning.
    pub username: String,
    /// Human-readable display name for the user profile.
    pub display_name: String,
    /// Optional email address reported by the `IdP`.
    pub email: Option<String>,
    /// Current external `IdP` group identifiers asserted at login time.
    pub groups: Vec<String>,
}

/// Response returned after completing an Enterprise SSO login.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsoLoginResponse {
    /// Issued bearer session token (redacted in `Debug` output).
    pub session: AuthSessionToken,
    /// Provisioned or updated `zetik-hub` user record.
    pub user: UserRecord,
    /// SSO provider identifier used for authentication.
    pub provider_id: String,
    /// External `IdP` subject identifier.
    pub external_subject: String,
    /// External `IdP` groups asserted during this login.
    pub groups: Vec<String>,
    /// Effective RBAC assignments active after dynamic recomputation.
    pub effective_assignments: Vec<RbacAssignmentRecord>,
}

impl Debug for SsoLoginResponse {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SsoLoginResponse")
            .field("session", &self.session)
            .field("user", &self.user)
            .field("provider_id", &self.provider_id)
            .field("external_subject", &self.external_subject)
            .field("groups", &self.groups)
            .field("effective_assignments", &self.effective_assignments)
            .finish()
    }
}

impl HubStore {
    /// Creates an Enterprise SSO provider under `tenant_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] on invalid configuration, [`HubError::Conflict`]
    /// on duplicate slug within the tenant, [`HubError::NotFound`] if the tenant does not
    /// exist, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn create_sso_provider(
        &self,
        tenant_id: &str,
        req: &CreateSsoProviderRequest,
        actor_id: &str,
    ) -> Result<SsoProviderRecord, HubError> {
        let slug = req.slug.trim();
        let display_name = req.display_name.trim();
        if slug.is_empty() || display_name.is_empty() {
            return Err(HubError::InvalidInput(
                "sso provider slug and display_name must not be empty".to_owned(),
            ));
        }

        let (config_json, oidc_normalized) = match req.provider_type {
            SsoProviderType::Oidc => {
                let cfg = req
                    .oidc
                    .as_ref()
                    .ok_or_else(|| {
                        HubError::InvalidInput("oidc configuration is required for OIDC".to_owned())
                    })?
                    .normalized()?;
                let json = serde_json::to_string(&cfg)
                    .map_err(|err| HubError::Internal(format!("serialize oidc config: {err}")))?;
                (json, Some(cfg))
            }
            SsoProviderType::Saml2 | SsoProviderType::Ldap => {
                let raw = req.raw_config_json.as_deref().unwrap_or("{}");
                let _: serde_json::Value = serde_json::from_str(raw).map_err(|err| {
                    HubError::InvalidInput(format!("invalid raw_config_json: {err}"))
                })?;
                (raw.to_owned(), None)
            }
        };

        let enabled = req.enabled.unwrap_or(true);
        let client_secret = normalize_opt_str(req.client_secret.as_deref());
        let id = generate_id("sso")?;
        let now = now_rfc3339();
        let provider_type_str = req.provider_type.as_str();

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin create sso provider tx: {err}")))?;

        tx.execute(
            "INSERT INTO sso_providers (
                id, tenant_id, slug, display_name, provider_type, enabled,
                config_json, client_secret, created_at, updated_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9)",
            &[
                &id,
                &tenant_id,
                &slug,
                &display_name,
                &provider_type_str,
                &enabled,
                &config_json,
                &client_secret,
                &now,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        let payload = serde_json::json!({
            "provider_id": id,
            "tenant_id": tenant_id,
            "slug": slug,
            "provider_type": provider_type_str,
            "enabled": enabled,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "SSO_PROVIDER_CREATED",
            actor_id,
            "USER",
            &payload,
            Some(tenant_id),
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit create sso provider tx: {err}")))?;

        Ok(SsoProviderRecord {
            id,
            tenant_id: tenant_id.to_owned(),
            slug: slug.to_owned(),
            display_name: display_name.to_owned(),
            provider_type: req.provider_type,
            enabled,
            has_client_secret: client_secret.is_some(),
            oidc: oidc_normalized,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Lists all Enterprise SSO providers configured for `tenant_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_sso_providers(
        &self,
        tenant_id: &str,
    ) -> Result<Vec<SsoProviderRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, tenant_id, slug, display_name, provider_type, enabled,
                        config_json, (client_secret IS NOT NULL) AS has_secret,
                        created_at, updated_at
                 FROM sso_providers
                 WHERE tenant_id = $1
                 ORDER BY created_at ASC, id ASC",
                &[&tenant_id],
            )
            .await
            .map_err(map_pg_err)?;

        rows.iter().map(row_to_sso_provider).collect()
    }

    /// Fetches one Enterprise SSO provider by `id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the provider does not exist or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn get_sso_provider(&self, id: &str) -> Result<SsoProviderRecord, HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT id, tenant_id, slug, display_name, provider_type, enabled,
                        config_json, (client_secret IS NOT NULL) AS has_secret,
                        created_at, updated_at
                 FROM sso_providers
                 WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("sso provider `{id}` not found")))?;

        row_to_sso_provider(&row)
    }

    /// Updates an Enterprise SSO provider's metadata, enabled flag, or client secret.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the provider does not exist, [`HubError::InvalidInput`]
    /// on invalid OIDC metadata, or [`HubError::Database`] on PostgreSQL failure.
    #[expect(
        clippy::too_many_lines,
        reason = "transactional provider update validates config, updates row, and appends audit"
    )]
    pub async fn update_sso_provider(
        &self,
        id: &str,
        req: &UpdateSsoProviderRequest,
        actor_id: &str,
    ) -> Result<SsoProviderRecord, HubError> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin update sso provider tx: {err}")))?;

        let existing = tx
            .query_opt(
                "SELECT id, tenant_id, slug, display_name, provider_type, enabled,
                        config_json, client_secret, created_at
                 FROM sso_providers
                 WHERE id = $1
                 FOR UPDATE",
                &[&id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("sso provider `{id}` not found")))?;

        let tenant_id: String = existing.get(1);
        let slug: String = existing.get(2);
        let cur_display: String = existing.get(3);
        let provider_type_str: String = existing.get(4);
        let provider_type = SsoProviderType::parse(&provider_type_str)?;
        let cur_enabled: bool = existing.get(5);
        let cur_config_json: String = existing.get(6);
        let cur_secret: Option<String> = existing.get(7);
        let created_at: String = existing.get(8);

        let next_display = match req.display_name.as_deref() {
            Some(name) => {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    return Err(HubError::InvalidInput(
                        "sso provider display_name must not be empty".to_owned(),
                    ));
                }
                trimmed.to_owned()
            }
            None => cur_display,
        };
        let next_enabled = req.enabled.unwrap_or(cur_enabled);
        let next_secret = match req.client_secret.as_deref() {
            Some(secret) => normalize_opt_str(Some(secret)),
            None => cur_secret,
        };
        let (next_config_json, oidc_cfg) = if let Some(oidc) = &req.oidc {
            if provider_type != SsoProviderType::Oidc {
                return Err(HubError::InvalidInput(
                    "oidc config update is only valid for OIDC providers".to_owned(),
                ));
            }
            let normalized = oidc.normalized()?;
            let serialized = serde_json::to_string(&normalized)
                .map_err(|err| HubError::Internal(format!("serialize oidc config: {err}")))?;
            (serialized, Some(normalized))
        } else if provider_type == SsoProviderType::Oidc {
            let parsed: OidcProviderConfig = serde_json::from_str(&cur_config_json)
                .map_err(|err| HubError::Internal(format!("parse stored oidc config: {err}")))?;
            (cur_config_json, Some(parsed))
        } else {
            (cur_config_json, None)
        };

        let now = now_rfc3339();
        tx.execute(
            "UPDATE sso_providers
             SET display_name = $1, enabled = $2, config_json = $3, client_secret = $4, updated_at = $5
             WHERE id = $6",
            &[
                &next_display,
                &next_enabled,
                &next_config_json,
                &next_secret,
                &now,
                &id,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        let payload = serde_json::json!({
            "provider_id": id,
            "enabled": next_enabled,
            "secret_rotated": req.client_secret.is_some(),
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "SSO_PROVIDER_UPDATED",
            actor_id,
            "USER",
            &payload,
            Some(&tenant_id),
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit update sso provider tx: {err}")))?;

        Ok(SsoProviderRecord {
            id: id.to_owned(),
            tenant_id,
            slug,
            display_name: next_display,
            provider_type,
            enabled: next_enabled,
            has_client_secret: next_secret.is_some(),
            oidc: oidc_cfg,
            created_at,
            updated_at: now,
        })
    }

    /// Deletes an Enterprise SSO provider and cascades its mappings and SSO-derived assignments.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the provider does not exist or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn delete_sso_provider(&self, id: &str, actor_id: &str) -> Result<(), HubError> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin delete sso provider tx: {err}")))?;

        let row = tx
            .query_opt("SELECT tenant_id FROM sso_providers WHERE id = $1", &[&id])
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("sso provider `{id}` not found")))?;
        let tenant_id: String = row.get(0);

        tx.execute("DELETE FROM sso_providers WHERE id = $1", &[&id])
            .await
            .map_err(map_pg_err)?;

        let payload = serde_json::json!({ "provider_id": id }).to_string();
        append_audit_in_tx(
            &tx,
            "SSO_PROVIDER_DELETED",
            actor_id,
            "USER",
            &payload,
            Some(&tenant_id),
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit delete sso provider tx: {err}")))?;
        Ok(())
    }

    /// Creates an `idp_group -> (role, scope_type, scope_id)` mapping under `provider_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for invalid group or scope values, [`HubError::NotFound`]
    /// if the provider or target scope resource does not exist within the provider's tenant,
    /// [`HubError::Conflict`] on duplicate mapping, or [`HubError::Database`] on PostgreSQL failure.
    #[expect(
        clippy::too_many_lines,
        reason = "transactional group mapping validates scope ancestry, inserts row, and appends audit"
    )]
    pub async fn create_idp_group_mapping(
        &self,
        provider_id: &str,
        req: &CreateIdpGroupMappingRequest,
        actor_id: &str,
    ) -> Result<IdpGroupMappingRecord, HubError> {
        let idp_group = req.idp_group.trim();
        let scope_id = req.scope_id.trim();
        if idp_group.is_empty() || scope_id.is_empty() {
            return Err(HubError::InvalidInput(
                "idp_group and scope_id must not be empty".to_owned(),
            ));
        }
        if req.scope_type == ScopeType::Global && scope_id != "*" {
            return Err(HubError::InvalidInput(
                "GLOBAL scope mappings must use scope_id = \"*\"".to_owned(),
            ));
        }

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin create group mapping tx: {err}")))?;

        let prov = tx
            .query_opt(
                "SELECT tenant_id FROM sso_providers WHERE id = $1",
                &[&provider_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("sso provider `{provider_id}` not found")))?;
        let tenant_id: String = prov.get(0);

        match req.scope_type {
            ScopeType::Global => {}
            ScopeType::Tenant => {
                if scope_id != tenant_id {
                    return Err(HubError::InvalidInput(
                        "TENANT scope_id must match the SSO provider's tenant_id".to_owned(),
                    ));
                }
            }
            ScopeType::Site => {
                let exists = tx
                    .query_opt(
                        "SELECT id FROM sites WHERE id = $1 AND tenant_id = $2",
                        &[&scope_id, &tenant_id],
                    )
                    .await
                    .map_err(map_pg_err)?;
                if exists.is_none() {
                    return Err(HubError::NotFound(format!(
                        "site `{scope_id}` not found in tenant `{tenant_id}`"
                    )));
                }
            }
            ScopeType::Line => {
                let exists = tx
                    .query_opt(
                        "SELECT id FROM lines WHERE id = $1 AND tenant_id = $2",
                        &[&scope_id, &tenant_id],
                    )
                    .await
                    .map_err(map_pg_err)?;
                if exists.is_none() {
                    return Err(HubError::NotFound(format!(
                        "line `{scope_id}` not found in tenant `{tenant_id}`"
                    )));
                }
            }
        }

        let id = generate_id("igmp")?;
        let now = now_rfc3339();
        let role_str = req.role.as_str();
        let scope_type_str = req.scope_type.as_str();

        tx.execute(
            "INSERT INTO idp_group_mappings (
                id, provider_id, idp_group, role, scope_type, scope_id, created_by, created_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            &[
                &id,
                &provider_id,
                &idp_group,
                &role_str,
                &scope_type_str,
                &scope_id,
                &actor_id,
                &now,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        let payload = serde_json::json!({
            "mapping_id": id,
            "provider_id": provider_id,
            "idp_group": idp_group,
            "role": role_str,
            "scope_type": scope_type_str,
            "scope_id": scope_id,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "SSO_GROUP_MAPPING_CREATED",
            actor_id,
            "USER",
            &payload,
            Some(&tenant_id),
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit create group mapping tx: {err}")))?;

        Ok(IdpGroupMappingRecord {
            id,
            provider_id: provider_id.to_owned(),
            idp_group: idp_group.to_owned(),
            role: req.role,
            scope_type: req.scope_type,
            scope_id: scope_id.to_owned(),
            created_by: actor_id.to_owned(),
            created_at: now,
        })
    }

    /// Lists all `IdP` group-to-RBAC mappings configured for `provider_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_idp_group_mappings(
        &self,
        provider_id: &str,
    ) -> Result<Vec<IdpGroupMappingRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, provider_id, idp_group, role, scope_type, scope_id, created_by, created_at
                 FROM idp_group_mappings
                 WHERE provider_id = $1
                 ORDER BY idp_group ASC, created_at ASC",
                &[&provider_id],
            )
            .await
            .map_err(map_pg_err)?;

        rows.iter().map(row_to_group_mapping).collect()
    }

    /// Fetches one `IdP` group mapping by `id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the mapping does not exist or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn get_idp_group_mapping(&self, id: &str) -> Result<IdpGroupMappingRecord, HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT id, provider_id, idp_group, role, scope_type, scope_id, created_by, created_at
                 FROM idp_group_mappings
                 WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("idp group mapping `{id}` not found")))?;

        row_to_group_mapping(&row)
    }

    /// Deletes one `IdP` group-to-RBAC mapping by `id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the mapping does not exist or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn delete_idp_group_mapping(&self, id: &str, actor_id: &str) -> Result<(), HubError> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin delete group mapping tx: {err}")))?;

        let row = tx
            .query_opt(
                "SELECT m.provider_id, p.tenant_id
                 FROM idp_group_mappings m
                 JOIN sso_providers p ON p.id = m.provider_id
                 WHERE m.id = $1",
                &[&id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("idp group mapping `{id}` not found")))?;
        let provider_id: String = row.get(0);
        let tenant_id: String = row.get(1);

        tx.execute("DELETE FROM idp_group_mappings WHERE id = $1", &[&id])
            .await
            .map_err(map_pg_err)?;

        let payload = serde_json::json!({
            "mapping_id": id,
            "provider_id": provider_id,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "SSO_GROUP_MAPPING_DELETED",
            actor_id,
            "USER",
            &payload,
            Some(&tenant_id),
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit delete group mapping tx: {err}")))?;
        Ok(())
    }

    /// Reconciles an authenticated SSO identity, recomputing RBAC assignments and issuing a session.
    ///
    /// Shared across all Enterprise SSO connectors (`OIDC`, `SAML2`, `LDAP`) so every login
    /// atomically grants newly mapped scopes, revokes removed scopes, and records an audit entry.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the provider does not exist, [`HubError::Unauthorized`]
    /// if the provider is disabled or the linked user is disabled or break-glass, or
    /// [`HubError::Database`] on PostgreSQL failure.
    #[expect(
        clippy::too_many_lines,
        reason = "atomic SSO login transaction reconciles user, RBAC assignments, session, and audit"
    )]
    pub async fn reconcile_sso_login(
        &self,
        identity: &SsoAuthenticatedIdentity,
    ) -> Result<SsoLoginResponse, HubError> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin sso login tx: {err}")))?;

        let prov_row = tx
            .query_opt(
                "SELECT tenant_id, enabled FROM sso_providers WHERE id = $1",
                &[&identity.provider_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| {
                HubError::NotFound(format!("sso provider `{}` not found", identity.provider_id))
            })?;
        let tenant_id: String = prov_row.get(0);
        let enabled: bool = prov_row.get(1);
        if !enabled {
            return Err(HubError::Unauthorized(
                "sso provider is disabled".to_owned(),
            ));
        }

        let now = now_rfc3339();
        let existing_link = tx
            .query_opt(
                "SELECT u.id, u.username, u.display_name, u.email, u.is_break_glass, u.disabled, u.created_at
                 FROM sso_identities si
                 JOIN hub_users u ON u.id = si.user_id
                 WHERE si.provider_id = $1 AND si.external_subject = $2
                 FOR UPDATE OF u",
                &[&identity.provider_id, &identity.external_subject],
            )
            .await
            .map_err(map_pg_err)?;

        let user = if let Some(row) = existing_link {
            let user_id: String = row.get(0);
            let username: String = row.get(1);
            let is_break_glass: bool = row.get(4);
            let disabled: bool = row.get(5);
            let created_at: String = row.get(6);
            if is_break_glass {
                return Err(HubError::Unauthorized(
                    "break-glass account cannot be linked to SSO".to_owned(),
                ));
            }
            if disabled {
                return Err(HubError::Unauthorized(
                    "user account is disabled".to_owned(),
                ));
            }
            let display_name = if identity.display_name.trim().is_empty() {
                username.clone()
            } else {
                identity.display_name.trim().to_owned()
            };
            tx.execute(
                "UPDATE hub_users SET display_name = $1, email = $2, updated_at = $3 WHERE id = $4",
                &[&display_name, &identity.email, &now, &user_id],
            )
            .await
            .map_err(map_pg_err)?;
            UserRecord {
                id: user_id,
                username,
                display_name,
                email: identity.email.clone(),
                is_break_glass: false,
                disabled: false,
                created_at,
                updated_at: now.clone(),
            }
        } else {
            let user_id = generate_id("usr")?;
            let base_username = identity.username.trim();
            let preferred = if base_username.is_empty() {
                format!("sso_{}", identity.external_subject.trim())
            } else {
                base_username.to_owned()
            };
            // Avoid colliding with an existing local or break-glass username.
            let collision = tx
                .query_opt(
                    "SELECT id FROM hub_users WHERE username = $1",
                    &[&preferred],
                )
                .await
                .map_err(map_pg_err)?;
            let final_username = if collision.is_some() {
                format!("{preferred}_{}", &user_id[..12.min(user_id.len())])
            } else {
                preferred
            };
            let display_name = if identity.display_name.trim().is_empty() {
                final_username.clone()
            } else {
                identity.display_name.trim().to_owned()
            };

            tx.execute(
                "INSERT INTO hub_users (
                    id, username, display_name, email, is_break_glass, disabled, created_at, updated_at
                 ) VALUES ($1, $2, $3, $4, FALSE, FALSE, $5, $5)",
                &[&user_id, &final_username, &display_name, &identity.email, &now],
            )
            .await
            .map_err(map_pg_err)?;

            let link_id = generate_id("ssid")?;
            let groups_json = serde_json::to_string(&identity.groups)
                .map_err(|err| HubError::Internal(format!("serialize groups: {err}")))?;
            tx.execute(
                "INSERT INTO sso_identities (
                    id, provider_id, external_subject, user_id, last_groups_json, last_login_at, created_at
                 ) VALUES ($1, $2, $3, $4, $5, $6, $6)",
                &[
                    &link_id,
                    &identity.provider_id,
                    &identity.external_subject,
                    &user_id,
                    &groups_json,
                    &now,
                ],
            )
            .await
            .map_err(map_pg_err)?;

            UserRecord {
                id: user_id,
                username: final_username,
                display_name,
                email: identity.email.clone(),
                is_break_glass: false,
                disabled: false,
                created_at: now.clone(),
                updated_at: now.clone(),
            }
        };

        // Update cached IdP groups and last login timestamp.
        let dedup_groups: Vec<String> = identity
            .groups
            .iter()
            .map(|g| g.trim().to_owned())
            .filter(|g| !g.is_empty())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let groups_json = serde_json::to_string(&dedup_groups)
            .map_err(|err| HubError::Internal(format!("serialize groups: {err}")))?;
        tx.execute(
            "UPDATE sso_identities
             SET last_groups_json = $1, last_login_at = $2
             WHERE provider_id = $3 AND external_subject = $4",
            &[
                &groups_json,
                &now,
                &identity.provider_id,
                &identity.external_subject,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        // Dynamic RBAC recomputation: revoke all previous SSO-derived assignments for this provider,
        // then insert the exact set of assignments matching the user's current IdP groups.
        tx.execute(
            "DELETE FROM rbac_assignments WHERE user_id = $1 AND source_provider_id = $2",
            &[&user.id, &identity.provider_id],
        )
        .await
        .map_err(map_pg_err)?;

        if !dedup_groups.is_empty() {
            let mapping_rows = tx
                .query(
                    "SELECT DISTINCT role, scope_type, scope_id
                     FROM idp_group_mappings
                     WHERE provider_id = $1 AND idp_group = ANY($2)",
                    &[&identity.provider_id, &dedup_groups],
                )
                .await
                .map_err(map_pg_err)?;

            let granted_by = format!("sso:{}", identity.provider_id);
            for mrow in mapping_rows {
                let role_str: String = mrow.get(0);
                let scope_type_str: String = mrow.get(1);
                let scope_id: String = mrow.get(2);
                let assign_id = generate_id("rbac")?;
                tx.execute(
                    "INSERT INTO rbac_assignments (
                        id, user_id, role, scope_type, scope_id, granted_by, created_at, source_provider_id
                     ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                     ON CONFLICT (user_id, role, scope_type, scope_id) DO NOTHING",
                    &[
                        &assign_id,
                        &user.id,
                        &role_str,
                        &scope_type_str,
                        &scope_id,
                        &granted_by,
                        &now,
                        &identity.provider_id,
                    ],
                )
                .await
                .map_err(map_pg_err)?;
            }
        }

        let effective_rows = tx
            .query(
                "SELECT id, user_id, role, scope_type, scope_id, granted_by, created_at
                 FROM rbac_assignments
                 WHERE user_id = $1
                 ORDER BY created_at ASC, id ASC",
                &[&user.id],
            )
            .await
            .map_err(map_pg_err)?;

        let mut effective_assignments = Vec::with_capacity(effective_rows.len());
        for erow in effective_rows {
            let role_str: String = erow.get(2);
            let scope_type_str: String = erow.get(3);
            effective_assignments.push(RbacAssignmentRecord {
                id: erow.get(0),
                user_id: erow.get(1),
                role: Role::parse(&role_str)?,
                scope_type: ScopeType::parse(&scope_type_str)?,
                scope_id: erow.get(4),
                granted_by: erow.get(5),
                created_at: erow.get(6),
            });
        }

        let session = issue_session_in_tx(&tx, &user.id, false, self.session_ttl_secs).await?;

        let payload = serde_json::json!({
            "provider_id": identity.provider_id,
            "external_subject": identity.external_subject,
            "groups": dedup_groups,
            "effective_assignment_count": effective_assignments.len(),
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "SSO_LOGIN_SUCCEEDED",
            &user.id,
            "SSO_USER",
            &payload,
            Some(&tenant_id),
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit sso login tx: {err}")))?;

        Ok(SsoLoginResponse {
            session,
            user,
            provider_id: identity.provider_id.clone(),
            external_subject: identity.external_subject.clone(),
            groups: dedup_groups,
            effective_assignments,
        })
    }

    pub(crate) async fn get_sso_provider_with_secret(
        &self,
        id: &str,
    ) -> Result<(SsoProviderRecord, Option<String>), HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT id, tenant_id, slug, display_name, provider_type, enabled,
                        config_json, client_secret, created_at, updated_at
                 FROM sso_providers
                 WHERE id = $1",
                &[&id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("sso provider `{id}` not found")))?;

        let provider_type = SsoProviderType::parse(row.get(4))?;
        let config_json: String = row.get(6);
        let client_secret: Option<String> = row.get(7);
        let oidc = if provider_type == SsoProviderType::Oidc {
            Some(
                serde_json::from_str::<OidcProviderConfig>(&config_json)
                    .map_err(|err| HubError::Internal(format!("parse oidc config: {err}")))?,
            )
        } else {
            None
        };

        let record = SsoProviderRecord {
            id: row.get(0),
            tenant_id: row.get(1),
            slug: row.get(2),
            display_name: row.get(3),
            provider_type,
            enabled: row.get(5),
            has_client_secret: client_secret.is_some(),
            oidc,
            created_at: row.get(8),
            updated_at: row.get(9),
        };
        Ok((record, client_secret))
    }
}

fn row_to_sso_provider(row: &Row) -> Result<SsoProviderRecord, HubError> {
    let provider_type = SsoProviderType::parse(row.get(4))?;
    let config_json: String = row.get(6);
    let oidc = if provider_type == SsoProviderType::Oidc {
        Some(
            serde_json::from_str::<OidcProviderConfig>(&config_json)
                .map_err(|err| HubError::Internal(format!("parse oidc config: {err}")))?,
        )
    } else {
        None
    };
    Ok(SsoProviderRecord {
        id: row.get(0),
        tenant_id: row.get(1),
        slug: row.get(2),
        display_name: row.get(3),
        provider_type,
        enabled: row.get(5),
        has_client_secret: row.get(7),
        oidc,
        created_at: row.get(8),
        updated_at: row.get(9),
    })
}

fn row_to_group_mapping(row: &Row) -> Result<IdpGroupMappingRecord, HubError> {
    let role_str: String = row.get(3);
    let scope_type_str: String = row.get(4);
    Ok(IdpGroupMappingRecord {
        id: row.get(0),
        provider_id: row.get(1),
        idp_group: row.get(2),
        role: Role::parse(&role_str)?,
        scope_type: ScopeType::parse(&scope_type_str)?,
        scope_id: row.get(5),
        created_by: row.get(6),
        created_at: row.get(7),
    })
}

fn normalize_opt_str(input: Option<&str>) -> Option<String> {
    input
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}
