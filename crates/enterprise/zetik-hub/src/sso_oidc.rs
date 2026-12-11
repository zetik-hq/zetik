//! Pure-Rust OIDC Authorization Code + PKCE (`S256`) + JWKS connector over `rustls-pure`.

// Rust guideline compliant 2026-10-09

use std::fmt::{Debug, Formatter};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use zetik_crypto::{
    JwkPublicKey, JwsAlgorithm, compute_sha256, constant_time_eq_bytes, verify_jws_signature,
};

use zetik_compliance::ReauthMethod;

use crate::error::HubError;
use crate::four_eyes::{ReauthTarget, ReauthTokenResponse, validate_reauth_target};
use crate::migrations::format_unix_secs_rfc3339;
use crate::sso::{OidcProviderConfig, SsoAuthenticatedIdentity, SsoLoginResponse, SsoProviderType};
use crate::store::{AuthenticatedPrincipal, HubStore, generate_random_bytes, map_pg_err};
use crate::tls::parse_pem_root_store;

/// Lifetime of an in-flight OIDC authorization `state`/PKCE transaction in seconds (5 minutes).
///
/// Short enough to limit replay windows while allowing users to complete MFA prompts.
const OIDC_STATE_TTL_SECS: u64 = 300;

/// Maximum bytes accepted from an OIDC discovery, token, or JWKS HTTP response (1 MiB).
///
/// Bounds untrusted upstream `IdP` payloads before buffering in memory.
const MAX_OIDC_HTTP_RESPONSE_BYTES: usize = 1_048_576;

/// Network timeout applied to each OIDC `IdP` HTTPS call (10 seconds).
///
/// Prevents slow or unreachable `IdPs` from stalling Hub worker tasks indefinitely.
const OIDC_HTTP_TIMEOUT: Duration = Duration::from_secs(10);

/// Allowed clock skew in seconds when validating JWT `exp` and `nbf` claims (30 seconds).
const OIDC_CLOCK_SKEW_SECS: u64 = 30;

/// Request payload to initiate an OIDC Authorization Code + PKCE (`S256`) flow.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcAuthorizeRequest {
    /// Optional redirect URI override (must exactly match the configured provider redirect URI).
    #[serde(default)]
    pub redirect_uri: Option<String>,
}

/// Authorization URL and PKCE metadata returned to start an OIDC login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcAuthorizeResponse {
    /// Full `IdP` authorization URL containing `state`, `nonce`, and `S256` PKCE challenge.
    pub authorization_url: String,
    /// Single-use anti-CSRF state parameter bound to this authorization request.
    pub state: String,
    /// PKCE challenge method (`S256`).
    pub code_challenge_method: String,
    /// RFC 3339 expiration timestamp of the stored authorization state.
    pub expires_at: String,
}

/// Request payload completing an OIDC Authorization Code callback.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OidcCallbackRequest {
    /// Single-use authorization code issued by the `IdP` (redacted in `Debug` output).
    pub code: String,
    /// Anti-CSRF state token returned by the `IdP` redirect.
    pub state: String,
}

impl Debug for OidcCallbackRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OidcCallbackRequest")
            .field("code", &"[REDACTED]")
            .field("state", &self.state)
            .finish()
    }
}

#[derive(Debug, Deserialize)]
struct OidcDiscoveryDocument {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
}

#[derive(Deserialize)]
struct OidcTokenResponse {
    id_token: String,
}

impl std::fmt::Debug for OidcTokenResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OidcTokenResponse")
            .field("id_token", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Deserialize)]
struct JwsHeader {
    alg: String,
    #[serde(default)]
    kid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JwksDocument {
    keys: Vec<JwkEntry>,
}

#[derive(Debug, Deserialize)]
struct JwkEntry {
    kty: String,
    #[serde(default)]
    kid: Option<String>,
    #[serde(rename = "use", default)]
    key_use: Option<String>,
    #[serde(default)]
    crv: Option<String>,
    #[serde(default)]
    x: Option<String>,
    #[serde(default)]
    y: Option<String>,
    #[serde(default)]
    n: Option<String>,
    #[serde(default)]
    e: Option<String>,
}

struct ResolvedOidcEndpoints {
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
}

impl HubStore {
    /// Starts an OIDC Authorization Code + PKCE (`S256`) login flow for `provider_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the provider does not exist, [`HubError::InvalidInput`]
    /// if the provider is not OIDC or `redirect_uri` mismatches, [`HubError::Unauthorized`] if
    /// the provider is disabled, [`HubError::Tls`] or [`HubError::Io`] if discovery over
    /// `rustls-pure` fails, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn begin_oidc_authorization(
        &self,
        provider_id: &str,
        req: &OidcAuthorizeRequest,
    ) -> Result<OidcAuthorizeResponse, HubError> {
        self.begin_oidc_flow(provider_id, req, false).await
    }

    /// Starts an OIDC step-up re-authentication bound to a governed commit transition.
    ///
    /// The authorization URL forces a fresh login (`prompt=login`, `max_age=0`). The
    /// returned `state` identifies a single-use re-authentication challenge bound to
    /// `actor` and `target`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`HubStore::begin_oidc_authorization`], or
    /// [`HubError::InvalidInput`] for a non-governed target state.
    pub async fn begin_oidc_reauth(
        &self,
        actor: &AuthenticatedPrincipal,
        provider_id: &str,
        target: &ReauthTarget,
    ) -> Result<OidcAuthorizeResponse, HubError> {
        validate_reauth_target(target)?;
        let resp = self
            .begin_oidc_flow(provider_id, &OidcAuthorizeRequest::default(), true)
            .await?;
        self.create_reauth_challenge(&resp.state, provider_id, actor, target, ReauthMethod::Oidc)
            .await?;
        Ok(resp)
    }

    /// Completes an OIDC step-up re-authentication and issues a single-use re-authentication
    /// token.
    ///
    /// Verifies the ID token like a login, then requires an `auth_time` claim no older than
    /// the challenge and an `IdP` subject linked to `actor`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Unauthorized`] if the challenge, ID token, `auth_time` freshness,
    /// or identity binding is invalid, or the errors of [`HubStore::complete_oidc_callback`].
    pub async fn complete_oidc_reauth(
        &self,
        actor: &AuthenticatedPrincipal,
        provider_id: &str,
        req: &OidcCallbackRequest,
    ) -> Result<ReauthTokenResponse, HubError> {
        let result = async {
            let (target, challenge_created) = self
                .consume_reauth_challenge(req.state.trim(), provider_id, actor, ReauthMethod::Oidc)
                .await?;
            let (claims, identity) = self.verify_oidc_callback(provider_id, req).await?;
            let auth_time = claims
                .get("auth_time")
                .and_then(Value::as_u64)
                .ok_or_else(|| {
                    HubError::Unauthorized("OIDC step-up ID token lacks auth_time".to_owned())
                })?;
            if auth_time.saturating_add(OIDC_CLOCK_SKEW_SECS) < challenge_created {
                return Err(HubError::Unauthorized(
                    "OIDC step-up auth_time predates the re-authentication challenge".to_owned(),
                ));
            }
            self.require_sso_identity_binding(actor, &identity).await?;
            Ok((target, auth_time))
        }
        .await;
        match result {
            Ok((target, auth_time)) => {
                self.issue_reauth_token(actor, &target, ReauthMethod::Oidc, auth_time)
                    .await
            }
            Err(err) => {
                self.audit_reauth_failure(actor, ReauthMethod::Oidc, &err.to_string())
                    .await?;
                Err(err)
            }
        }
    }

    async fn begin_oidc_flow(
        &self,
        provider_id: &str,
        req: &OidcAuthorizeRequest,
        step_up: bool,
    ) -> Result<OidcAuthorizeResponse, HubError> {
        let (provider, _) = self.get_sso_provider_with_secret(provider_id).await?;
        if !provider.enabled {
            return Err(HubError::Unauthorized(
                "sso provider is disabled".to_owned(),
            ));
        }
        if provider.provider_type != SsoProviderType::Oidc {
            return Err(HubError::InvalidInput(
                "sso provider is not an OIDC provider".to_owned(),
            ));
        }
        let oidc = provider
            .oidc
            .as_ref()
            .ok_or_else(|| HubError::Internal("OIDC provider missing configuration".to_owned()))?;

        if let Some(requested_uri) = req.redirect_uri.as_deref()
            && requested_uri.trim() != oidc.redirect_uri
        {
            return Err(HubError::InvalidInput(
                "redirect_uri does not match configured provider redirect_uri".to_owned(),
            ));
        }

        let endpoints = resolve_oidc_endpoints(oidc).await?;
        let state = encode_base64url(&generate_random_bytes::<32>()?);
        let nonce = encode_base64url(&generate_random_bytes::<32>()?);
        let code_verifier = encode_base64url(&generate_random_bytes::<32>()?);
        let code_challenge = encode_base64url(&compute_sha256(code_verifier.as_bytes()));

        let now_secs = unix_now_secs();
        let created_at = format_unix_secs_rfc3339(now_secs);
        let expires_at = format_unix_secs_rfc3339(now_secs.saturating_add(OIDC_STATE_TTL_SECS));

        let client = self.get_client().await?;
        client
            .execute(
                "INSERT INTO oidc_auth_states (
                    state, provider_id, nonce, code_verifier, redirect_uri, created_at, expires_at, consumed_at
                 ) VALUES ($1, $2, $3, $4, $5, $6, $7, NULL)",
                &[
                    &state,
                    &provider_id,
                    &nonce,
                    &code_verifier,
                    &oidc.redirect_uri,
                    &created_at,
                    &expires_at,
                ],
            )
            .await
            .map_err(map_pg_err)?;

        let scope = oidc.scopes.join(" ");
        let sep = if endpoints.authorization_endpoint.contains('?') {
            '&'
        } else {
            '?'
        };
        let mut authorization_url = format!(
            "{}{sep}response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&nonce={}&code_challenge={}&code_challenge_method=S256",
            endpoints.authorization_endpoint,
            percent_encode(&oidc.client_id),
            percent_encode(&oidc.redirect_uri),
            percent_encode(&scope),
            percent_encode(&state),
            percent_encode(&nonce),
            percent_encode(&code_challenge),
        );
        if step_up {
            // Force the IdP to re-prompt for credentials instead of reusing its session.
            authorization_url.push_str("&prompt=login&max_age=0");
        }

        Ok(OidcAuthorizeResponse {
            authorization_url,
            state,
            code_challenge_method: "S256".to_owned(),
            expires_at,
        })
    }

    /// Completes an OIDC Authorization Code callback, validating PKCE, JWKS, and claims.
    ///
    /// Exchanges the authorization code over `rustls-pure`, verifies the ID token signature
    /// against the provider's JWKS, validates `state`, `nonce`, `iss`, `aud`, and `exp`,
    /// recomputes RBAC assignments from current `IdP` groups, and issues a Hub session token.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Unauthorized`] if `state`, PKCE exchange, JWKS signature, or ID token
    /// claims are invalid or expired, [`HubError::NotFound`] if the provider does not exist,
    /// [`HubError::Tls`] or [`HubError::Io`] on upstream transport failure, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn complete_oidc_callback(
        &self,
        provider_id: &str,
        req: &OidcCallbackRequest,
    ) -> Result<SsoLoginResponse, HubError> {
        let (_, identity) = self.verify_oidc_callback(provider_id, req).await?;
        self.reconcile_sso_login(&identity).await
    }

    /// Consumes the OIDC `state`, exchanges the code, and verifies the ID token.
    ///
    /// Returns the validated ID token claims and the mapped `IdP` identity.
    async fn verify_oidc_callback(
        &self,
        provider_id: &str,
        req: &OidcCallbackRequest,
    ) -> Result<(Value, SsoAuthenticatedIdentity), HubError> {
        let code = req.code.trim();
        let state = req.state.trim();
        if code.is_empty() || state.is_empty() {
            return Err(HubError::Unauthorized(
                "OIDC callback requires non-empty code and state".to_owned(),
            ));
        }

        let (provider, client_secret) = self.get_sso_provider_with_secret(provider_id).await?;
        if !provider.enabled {
            return Err(HubError::Unauthorized(
                "sso provider is disabled".to_owned(),
            ));
        }
        if provider.provider_type != SsoProviderType::Oidc {
            return Err(HubError::InvalidInput(
                "sso provider is not an OIDC provider".to_owned(),
            ));
        }
        let oidc = provider
            .oidc
            .as_ref()
            .ok_or_else(|| HubError::Internal("OIDC provider missing configuration".to_owned()))?;

        let now_secs = unix_now_secs();
        let now_str = format_unix_secs_rfc3339(now_secs);

        // Atomically consume the single-use anti-CSRF state and retrieve PKCE verifier + nonce.
        let client = self.get_client().await?;
        let state_row = client
            .query_opt(
                "UPDATE oidc_auth_states
                 SET consumed_at = $1
                 WHERE state = $2
                   AND provider_id = $3
                   AND consumed_at IS NULL
                   AND expires_at > $1
                 RETURNING nonce, code_verifier, redirect_uri",
                &[&now_str, &state, &provider_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| {
                HubError::Unauthorized("invalid, expired, or already-used OIDC state".to_owned())
            })?;

        let expected_nonce: String = state_row.get(0);
        let code_verifier: String = state_row.get(1);
        let redirect_uri: String = state_row.get(2);

        let endpoints = resolve_oidc_endpoints(oidc).await?;

        // Exchange authorization code + PKCE code_verifier at the IdP token endpoint over rustls-pure.
        let mut form = format!(
            "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
            percent_encode(code),
            percent_encode(&redirect_uri),
            percent_encode(&oidc.client_id),
            percent_encode(&code_verifier),
        );
        if let Some(secret) = client_secret.as_deref() {
            form.push_str("&client_secret=");
            form.push_str(&percent_encode(secret));
        }

        let (token_status, token_body) = https_request_pure_rust(
            "POST",
            &endpoints.token_endpoint,
            Some(("application/x-www-form-urlencoded", form.as_bytes())),
            oidc.ca_pem.as_deref(),
        )
        .await?;
        if !(200..300).contains(&token_status) {
            return Err(HubError::Unauthorized(format!(
                "OIDC token endpoint rejected code exchange (HTTP {token_status})"
            )));
        }
        let token_resp: OidcTokenResponse = serde_json::from_slice(&token_body).map_err(|err| {
            HubError::Unauthorized(format!("malformed OIDC token response JSON: {err}"))
        })?;

        // Fetch JWKS over rustls-pure and verify ID token signature + claims.
        let (jwks_status, jwks_body) =
            https_request_pure_rust("GET", &endpoints.jwks_uri, None, oidc.ca_pem.as_deref())
                .await?;
        if !(200..300).contains(&jwks_status) {
            return Err(HubError::Unauthorized(format!(
                "OIDC JWKS endpoint returned HTTP {jwks_status}"
            )));
        }
        let jwks: JwksDocument = serde_json::from_slice(&jwks_body).map_err(|err| {
            HubError::Unauthorized(format!("malformed OIDC JWKS document: {err}"))
        })?;

        let claims = verify_and_validate_id_token(
            &token_resp.id_token,
            &jwks,
            oidc,
            &expected_nonce,
            unix_now_secs(),
        )?;

        let identity = extract_identity_from_claims(provider_id, &claims, &oidc.groups_claim)?;
        Ok((claims, identity))
    }
}

async fn resolve_oidc_endpoints(
    oidc: &OidcProviderConfig,
) -> Result<ResolvedOidcEndpoints, HubError> {
    if let (Some(auth), Some(token), Some(jwks)) = (
        oidc.authorization_endpoint.as_ref(),
        oidc.token_endpoint.as_ref(),
        oidc.jwks_uri.as_ref(),
    ) {
        return Ok(ResolvedOidcEndpoints {
            authorization_endpoint: auth.clone(),
            token_endpoint: token.clone(),
            jwks_uri: jwks.clone(),
        });
    }

    let discovery_url = oidc.discovery_url.as_deref().ok_or_else(|| {
        HubError::InvalidInput(
            "OIDC provider missing discovery_url and explicit endpoints".to_owned(),
        )
    })?;
    let (status, body) =
        https_request_pure_rust("GET", discovery_url, None, oidc.ca_pem.as_deref()).await?;
    if !(200..300).contains(&status) {
        return Err(HubError::Unauthorized(format!(
            "OIDC discovery endpoint returned HTTP {status}"
        )));
    }
    let doc: OidcDiscoveryDocument = serde_json::from_slice(&body).map_err(|err| {
        HubError::Unauthorized(format!("malformed OIDC discovery document: {err}"))
    })?;
    if doc.issuer != oidc.issuer {
        return Err(HubError::Unauthorized(format!(
            "OIDC discovery issuer mismatch: expected `{}`, got `{}`",
            oidc.issuer, doc.issuer
        )));
    }

    Ok(ResolvedOidcEndpoints {
        authorization_endpoint: oidc
            .authorization_endpoint
            .clone()
            .unwrap_or(doc.authorization_endpoint),
        token_endpoint: oidc.token_endpoint.clone().unwrap_or(doc.token_endpoint),
        jwks_uri: oidc.jwks_uri.clone().unwrap_or(doc.jwks_uri),
    })
}

fn verify_and_validate_id_token(
    id_token: &str,
    jwks: &JwksDocument,
    oidc: &OidcProviderConfig,
    expected_nonce: &str,
    now_secs: u64,
) -> Result<Value, HubError> {
    let mut parts = id_token.split('.');
    let Some(header_b64) = parts.next() else {
        return Err(HubError::Unauthorized(
            "malformed JWT: missing header".to_owned(),
        ));
    };
    let Some(payload_b64) = parts.next() else {
        return Err(HubError::Unauthorized(
            "malformed JWT: missing payload".to_owned(),
        ));
    };
    let Some(sig_b64) = parts.next() else {
        return Err(HubError::Unauthorized(
            "malformed JWT: missing signature".to_owned(),
        ));
    };
    if parts.next().is_some()
        || header_b64.is_empty()
        || payload_b64.is_empty()
        || sig_b64.is_empty()
    {
        return Err(HubError::Unauthorized(
            "malformed JWT: expected 3 compact JWS segments".to_owned(),
        ));
    }

    let header_bytes = decode_base64url(header_b64)?;
    let header: JwsHeader = serde_json::from_slice(&header_bytes)
        .map_err(|err| HubError::Unauthorized(format!("malformed JWS header: {err}")))?;
    let alg = JwsAlgorithm::parse_jwa(&header.alg).map_err(|_| {
        HubError::Unauthorized(format!(
            "unsupported or disallowed JWS alg `{}`",
            header.alg
        ))
    })?;

    let sig_bytes = decode_base64url(sig_b64)?;
    let signing_input = format!("{header_b64}.{payload_b64}");

    let mut verified = false;
    for entry in &jwks.keys {
        if let Some(key_use) = entry.key_use.as_deref()
            && key_use != "sig"
        {
            continue;
        }
        if let Some(expected_kid) = header.kid.as_deref()
            && entry.kid.as_deref() != Some(expected_kid)
        {
            continue;
        }
        let Ok(pub_key) = parse_jwk_public_key(entry) else {
            continue;
        };
        if verify_jws_signature(alg, &pub_key, signing_input.as_bytes(), &sig_bytes).is_ok() {
            verified = true;
            break;
        }
    }

    if !verified {
        return Err(HubError::Unauthorized(
            "ID token signature verification failed against trusted JWKS".to_owned(),
        ));
    }

    let payload_bytes = decode_base64url(payload_b64)?;
    let claims: Value = serde_json::from_slice(&payload_bytes)
        .map_err(|err| HubError::Unauthorized(format!("malformed ID token claims JSON: {err}")))?;

    validate_id_token_claims(&claims, oidc, expected_nonce, now_secs)?;
    Ok(claims)
}

fn validate_id_token_claims(
    claims: &Value,
    oidc: &OidcProviderConfig,
    expected_nonce: &str,
    now_secs: u64,
) -> Result<(), HubError> {
    // Validate issuer (iss).
    let iss = claims
        .get("iss")
        .and_then(Value::as_str)
        .ok_or_else(|| HubError::Unauthorized("ID token missing `iss` claim".to_owned()))?;
    if iss != oidc.issuer {
        return Err(HubError::Unauthorized(format!(
            "ID token `iss` mismatch: expected `{}`, got `{iss}`",
            oidc.issuer
        )));
    }

    // Validate audience (aud) and authorized party (azp).
    let aud_val = claims
        .get("aud")
        .ok_or_else(|| HubError::Unauthorized("ID token missing `aud` claim".to_owned()))?;
    let aud_matches = match aud_val {
        Value::String(s) => s == &oidc.client_id,
        Value::Array(arr) => {
            let contains = arr
                .iter()
                .any(|v| v.as_str() == Some(oidc.client_id.as_str()));
            if contains && arr.len() > 1 {
                claims.get("azp").and_then(Value::as_str) == Some(oidc.client_id.as_str())
            } else {
                contains
            }
        }
        _ => false,
    };
    if !aud_matches {
        return Err(HubError::Unauthorized(
            "ID token `aud` claim does not match configured client_id".to_owned(),
        ));
    }

    // Validate expiration (exp).
    let exp = claims
        .get("exp")
        .and_then(Value::as_u64)
        .ok_or_else(|| HubError::Unauthorized("ID token missing numeric `exp` claim".to_owned()))?;
    if now_secs >= exp.saturating_add(OIDC_CLOCK_SKEW_SECS) {
        return Err(HubError::Unauthorized("ID token has expired".to_owned()));
    }

    // Validate optional not-before (nbf).
    if let Some(nbf) = claims.get("nbf").and_then(Value::as_u64)
        && now_secs.saturating_add(OIDC_CLOCK_SKEW_SECS) < nbf
    {
        return Err(HubError::Unauthorized(
            "ID token is not yet valid (`nbf`)".to_owned(),
        ));
    }

    // Validate anti-replay nonce in constant time.
    let token_nonce = claims
        .get("nonce")
        .and_then(Value::as_str)
        .ok_or_else(|| HubError::Unauthorized("ID token missing `nonce` claim".to_owned()))?;
    if !constant_time_eq_bytes(token_nonce.as_bytes(), expected_nonce.as_bytes()) {
        return Err(HubError::Unauthorized(
            "ID token `nonce` mismatch".to_owned(),
        ));
    }

    Ok(())
}

fn extract_identity_from_claims(
    provider_id: &str,
    claims: &Value,
    groups_claim: &str,
) -> Result<SsoAuthenticatedIdentity, HubError> {
    let sub = claims
        .get("sub")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            HubError::Unauthorized("ID token missing non-empty `sub` claim".to_owned())
        })?;

    let email = claims
        .get("email")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let username = claims
        .get("preferred_username")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| email.clone())
        .unwrap_or_else(|| sub.to_owned());

    let display_name = claims
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| username.clone(), ToOwned::to_owned);

    let groups = match claims.get(groups_claim) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect(),
        Some(Value::String(single)) if !single.trim().is_empty() => {
            vec![single.trim().to_owned()]
        }
        _ => Vec::new(),
    };

    Ok(SsoAuthenticatedIdentity {
        provider_id: provider_id.to_owned(),
        external_subject: sub.to_owned(),
        username,
        display_name,
        email,
        groups,
    })
}

fn parse_jwk_public_key(entry: &JwkEntry) -> Result<JwkPublicKey, HubError> {
    match entry.kty.as_str() {
        "OKP" => {
            if entry.crv.as_deref() != Some("Ed25519") {
                return Err(HubError::Unauthorized("unsupported OKP curve".to_owned()));
            }
            let x_b64 = entry
                .x
                .as_deref()
                .ok_or_else(|| HubError::Unauthorized("OKP JWK missing `x`".to_owned()))?;
            let x_bytes = decode_base64url(x_b64)?;
            let public_key: [u8; 32] = x_bytes
                .try_into()
                .map_err(|_| HubError::Unauthorized("invalid Ed25519 JWK key length".to_owned()))?;
            Ok(JwkPublicKey::Ed25519 { public_key })
        }
        "EC" => {
            match entry.crv.as_deref() {
                Some("P-256") => {
                    let x =
                        decode_base64url(entry.x.as_deref().ok_or_else(|| {
                            HubError::Unauthorized("EC JWK missing `x`".to_owned())
                        })?)?;
                    let y =
                        decode_base64url(entry.y.as_deref().ok_or_else(|| {
                            HubError::Unauthorized("EC JWK missing `y`".to_owned())
                        })?)?;
                    let x_arr: [u8; 32] = x.try_into().map_err(|_| {
                        HubError::Unauthorized("invalid P-256 `x` length".to_owned())
                    })?;
                    let y_arr: [u8; 32] = y.try_into().map_err(|_| {
                        HubError::Unauthorized("invalid P-256 `y` length".to_owned())
                    })?;
                    Ok(JwkPublicKey::P256 { x: x_arr, y: y_arr })
                }
                Some("P-384") => {
                    let x =
                        decode_base64url(entry.x.as_deref().ok_or_else(|| {
                            HubError::Unauthorized("EC JWK missing `x`".to_owned())
                        })?)?;
                    let y =
                        decode_base64url(entry.y.as_deref().ok_or_else(|| {
                            HubError::Unauthorized("EC JWK missing `y`".to_owned())
                        })?)?;
                    let x_arr: [u8; 48] = x.try_into().map_err(|_| {
                        HubError::Unauthorized("invalid P-384 `x` length".to_owned())
                    })?;
                    let y_arr: [u8; 48] = y.try_into().map_err(|_| {
                        HubError::Unauthorized("invalid P-384 `y` length".to_owned())
                    })?;
                    Ok(JwkPublicKey::P384 { x: x_arr, y: y_arr })
                }
                _ => Err(HubError::Unauthorized(
                    "unsupported EC JWK curve".to_owned(),
                )),
            }
        }
        "RSA" => {
            let n = decode_base64url(
                entry
                    .n
                    .as_deref()
                    .ok_or_else(|| HubError::Unauthorized("RSA JWK missing `n`".to_owned()))?,
            )?;
            let e = decode_base64url(
                entry
                    .e
                    .as_deref()
                    .ok_or_else(|| HubError::Unauthorized("RSA JWK missing `e`".to_owned()))?,
            )?;
            Ok(JwkPublicKey::Rsa {
                modulus_be: n,
                exponent_be: e,
            })
        }
        _ => Err(HubError::Unauthorized("unsupported JWK `kty`".to_owned())),
    }
}

/// Executes a bounded HTTPS/1.1 request exclusively over `rustls-pure`.
async fn https_request_pure_rust(
    method: &str,
    url: &str,
    body: Option<(&str, &[u8])>,
    ca_pem: Option<&str>,
) -> Result<(u16, Vec<u8>), HubError> {
    let parsed = parse_https_url(url)?;
    let tls_config = build_oidc_tls_client_config(ca_pem)?;
    let connector = TlsConnector::from(Arc::new(tls_config));
    let server_name = ServerName::try_from(parsed.host.clone()).map_err(|err| {
        HubError::Tls(format!("invalid TLS server name `{}`: {err}", parsed.host))
    })?;

    let addr = format!("{}:{}", parsed.host, parsed.port);
    let tcp = timeout(OIDC_HTTP_TIMEOUT, TcpStream::connect(&addr))
        .await
        .map_err(|_| HubError::Io(format!("OIDC HTTPS connect timeout to {addr}")))?
        .map_err(|err| HubError::Io(format!("OIDC HTTPS connect to {addr}: {err}")))?;

    let mut tls_stream = timeout(OIDC_HTTP_TIMEOUT, connector.connect(server_name, tcp))
        .await
        .map_err(|_| HubError::Tls(format!("OIDC TLS handshake timeout to {addr}")))?
        .map_err(|err| HubError::Tls(format!("OIDC TLS handshake failed for {addr}: {err}")))?;

    let payload = body.map_or(&[][..], |(_, bytes)| bytes);
    let host_header = if parsed.port == 443 {
        parsed.host.clone()
    } else {
        format!("{}:{}", parsed.host, parsed.port)
    };
    let mut request = format!(
        "{method} {} HTTP/1.1\r\nHost: {host_header}\r\nAccept: application/json\r\nConnection: close\r\nContent-Length: {}\r\n",
        parsed.path_and_query,
        payload.len()
    );
    if let Some((content_type, _)) = body {
        request.push_str("Content-Type: ");
        request.push_str(content_type);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");

    let mut wire = request.into_bytes();
    if !payload.is_empty() {
        wire.extend_from_slice(payload);
    }

    timeout(OIDC_HTTP_TIMEOUT, async {
        tls_stream.write_all(&wire).await?;
        tls_stream.flush().await
    })
    .await
    .map_err(|_| HubError::Io("OIDC HTTPS write timeout".to_owned()))?
    .map_err(|err| HubError::Io(format!("OIDC HTTPS write failed: {err}")))?;

    let raw = timeout(
        OIDC_HTTP_TIMEOUT,
        read_bounded(&mut tls_stream, MAX_OIDC_HTTP_RESPONSE_BYTES),
    )
    .await
    .map_err(|_| HubError::Io("OIDC HTTPS read timeout".to_owned()))??;

    parse_http_response(&raw)
}

fn build_oidc_tls_client_config(ca_pem: Option<&str>) -> Result<ClientConfig, HubError> {
    let pem = ca_pem.ok_or_else(|| {
        HubError::Tls(
            "OIDC HTTPS verification over rustls-pure requires a configured ca_pem trust anchor"
                .to_owned(),
        )
    })?;
    let root_store = parse_pem_root_store(pem)?;
    let provider = Arc::new(rustls_pure::provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| HubError::Tls(format!("rustls protocol version error: {err}")))?
        .with_root_certificates(root_store)
        .with_no_client_auth();
    Ok(config)
}

struct ParsedHttpsUrl {
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_https_url(url: &str) -> Result<ParsedHttpsUrl, HubError> {
    let rest = url.strip_prefix("https://").ok_or_else(|| {
        HubError::InvalidInput(format!(
            "OIDC endpoint must use https:// over rustls-pure: {url}"
        ))
    })?;
    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return Err(HubError::InvalidInput(format!(
            "OIDC endpoint missing host: {url}"
        )));
    }
    let (host, port) =
        if let Some(bracket_end) = authority.strip_prefix('[').and_then(|s| s.find(']')) {
            let h = &authority[1..=bracket_end];
            let after = &authority[bracket_end + 2..];
            let p = if let Some(port_str) = after.strip_prefix(':') {
                port_str
                    .parse::<u16>()
                    .map_err(|_| HubError::InvalidInput(format!("invalid port in URL: {url}")))?
            } else {
                443
            };
            (h.to_owned(), p)
        } else if let Some((h, p_str)) = authority.rsplit_once(':') {
            let p = p_str
                .parse::<u16>()
                .map_err(|_| HubError::InvalidInput(format!("invalid port in URL: {url}")))?;
            (h.to_owned(), p)
        } else {
            (authority.to_owned(), 443)
        };
    Ok(ParsedHttpsUrl {
        host,
        port,
        path_and_query: path_and_query.to_owned(),
    })
}

async fn read_bounded<R: tokio::io::AsyncRead + Unpin>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Vec<u8>, HubError> {
    let mut out = Vec::new();
    let mut chunk = [0_u8; 8192];
    loop {
        let read = reader
            .read(&mut chunk)
            .await
            .map_err(|err| HubError::Io(format!("OIDC HTTPS read error: {err}")))?;
        if read == 0 {
            break;
        }
        if out.len().saturating_add(read) > max_bytes {
            return Err(HubError::Io(format!(
                "OIDC HTTPS response exceeded maximum cap of {max_bytes} bytes"
            )));
        }
        out.extend_from_slice(&chunk[..read]);
    }
    Ok(out)
}

fn parse_http_response(raw: &[u8]) -> Result<(u16, Vec<u8>), HubError> {
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| HubError::Io("malformed HTTP response from OIDC IdP".to_owned()))?;
    let head = std::str::from_utf8(&raw[..sep])
        .map_err(|_| HubError::Io("non-UTF-8 HTTP headers from OIDC IdP".to_owned()))?;
    let body_raw = &raw[sep + 4..];

    let mut lines = head.lines();
    let status_line = lines
        .next()
        .ok_or_else(|| HubError::Io("missing HTTP status line from OIDC IdP".to_owned()))?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| HubError::Io("missing HTTP status code from OIDC IdP".to_owned()))?
        .parse()
        .map_err(|_| HubError::Io("non-numeric HTTP status code from OIDC IdP".to_owned()))?;

    let mut is_chunked = false;
    for line in lines {
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("transfer-encoding")
            && value.to_ascii_lowercase().contains("chunked")
        {
            is_chunked = true;
        }
    }

    let body = if is_chunked {
        decode_chunked_body(body_raw)?
    } else {
        body_raw.to_vec()
    };
    Ok((status, body))
}

fn decode_chunked_body(mut input: &[u8]) -> Result<Vec<u8>, HubError> {
    let mut out = Vec::new();
    loop {
        let Some(crlf) = input.windows(2).position(|w| w == b"\r\n") else {
            return Err(HubError::Io("truncated chunked HTTP response".to_owned()));
        };
        let size_str = std::str::from_utf8(&input[..crlf])
            .map_err(|_| HubError::Io("invalid chunk size header".to_owned()))?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(size_str, 16)
            .map_err(|_| HubError::Io("non-hex chunk size".to_owned()))?;
        input = &input[crlf + 2..];
        if chunk_len == 0 {
            break;
        }
        if input.len() < chunk_len + 2 {
            return Err(HubError::Io("truncated chunk body".to_owned()));
        }
        if out.len().saturating_add(chunk_len) > MAX_OIDC_HTTP_RESPONSE_BYTES {
            return Err(HubError::Io(
                "chunked response exceeded size cap".to_owned(),
            ));
        }
        out.extend_from_slice(&input[..chunk_len]);
        input = &input[chunk_len + 2..];
    }
    Ok(out)
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_u64, |d| d.as_secs())
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

/// Encodes `input` using RFC 4648 URL-safe Base64 without padding.
pub(crate) fn encode_base64url(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let mut i = 0_usize;
    while i + 3 <= input.len() {
        let n =
            (u32::from(input[i]) << 16) | (u32::from(input[i + 1]) << 8) | u32::from(input[i + 2]);
        out.push(char::from(TABLE[((n >> 18) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 12) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 6) & 0x3f) as usize]));
        out.push(char::from(TABLE[(n & 0x3f) as usize]));
        i += 3;
    }
    let rem = input.len() - i;
    if rem == 1 {
        let n = u32::from(input[i]) << 16;
        out.push(char::from(TABLE[((n >> 18) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 12) & 0x3f) as usize]));
    } else if rem == 2 {
        let n = (u32::from(input[i]) << 16) | (u32::from(input[i + 1]) << 8);
        out.push(char::from(TABLE[((n >> 18) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 12) & 0x3f) as usize]));
        out.push(char::from(TABLE[((n >> 6) & 0x3f) as usize]));
    }
    out
}

fn decode_base64url(input: &str) -> Result<Vec<u8>, HubError> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc: u32 = 0;
    let mut bits: u8 = 0;
    for byte in input.bytes() {
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            b'=' => break,
            _ => {
                return Err(HubError::Unauthorized(
                    "invalid base64url character in JWT/JWK".to_owned(),
                ));
            }
        };
        acc = (acc << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}
