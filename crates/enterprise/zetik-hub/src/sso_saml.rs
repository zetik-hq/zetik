//! Pure-Rust SAML 2.0 Service Provider connector with Exclusive XML C14N and XML-DSig.

// Rust guideline compliant 2026-10-09

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{Debug, Formatter, Write as _};
use std::io::Cursor;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use roxmltree::{Document, Node, NodeId, ParsingOptions};
use rustls_pki_types::CertificateDer;
use serde::{Deserialize, Serialize};
use zetik_compliance::ReauthMethod;
use zetik_crypto::{
    JwkPublicKey, JwsAlgorithm, compute_content_hash, compute_sha256, compute_sha384,
    constant_time_eq_bytes, extract_public_key_from_x509_der, verify_jws_signature,
};

use crate::error::HubError;
use crate::four_eyes::{ReauthTarget, ReauthTokenResponse, validate_reauth_target};
use crate::migrations::format_unix_secs_rfc3339;
use crate::sso::{
    Saml2ProviderConfig, SsoAuthenticatedIdentity, SsoLoginResponse, SsoProviderType,
};
use crate::store::{AuthenticatedPrincipal, HubStore, generate_random_bytes, map_pg_err};

/// Maximum accepted decoded SAML 2.0 XML response payload in bytes (512 KiB).
///
/// Bounds untrusted XML payloads before parsing to prevent memory exhaustion.
pub const MAX_SAML_RESPONSE_XML_BYTES: usize = 524_288;

/// Maximum accepted Base64-encoded `SAMLResponse` input length in bytes (700 KiB).
///
/// Checked before Base64 decoding to reject oversized inputs without allocating.
pub const MAX_SAML_RESPONSE_B64_BYTES: usize = 716_800;

/// Maximum number of group values extracted from a single SAML 2.0 assertion.
pub const MAX_SAML_GROUPS_PER_ASSERTION: usize = 256;

/// Lifetime of an in-flight SP-initiated SAML `AuthnRequest` in seconds (5 minutes).
pub const SAML_AUTHN_REQUEST_TTL_SECS: u64 = 300;

/// Allowed clock skew in seconds when validating `NotBefore` and `NotOnOrAfter` (30 seconds).
pub const SAML_CLOCK_SKEW_SECS: u64 = 30;

/// Maximum XML node count accepted by `roxmltree` for a single SAML response.
const MAX_SAML_XML_NODES: u32 = 8_192;

const NS_SAMLP: &str = "urn:oasis:names:tc:SAML:2.0:protocol";
const NS_SAML: &str = "urn:oasis:names:tc:SAML:2.0:assertion";
const NS_DS: &str = "http://www.w3.org/2000/09/xmldsig#";
const NS_EXC_C14N: &str = "http://www.w3.org/2001/10/xml-exc-c14n#";

const STATUS_SUCCESS: &str = "urn:oasis:names:tc:SAML:2.0:status:Success";
const TRANSFORM_ENVELOPED_SIG: &str = "http://www.w3.org/2000/09/xmldsig#enveloped-signature";
const ALG_EXC_C14N: &str = "http://www.w3.org/2001/10/xml-exc-c14n#";

const DIGEST_SHA256: &str = "http://www.w3.org/2001/04/xmlenc#sha256";
const DIGEST_SHA384: &str = "http://www.w3.org/2001/04/xmldsig-more#sha384";
const DIGEST_SHA512: &str = "http://www.w3.org/2001/04/xmlenc#sha512";

const SIG_RSA_SHA256: &str = "http://www.w3.org/2001/04/xmldsig-more#rsa-sha256";
const SIG_ECDSA_SHA256: &str = "http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha256";
const SIG_ECDSA_SHA384: &str = "http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha384";
const SIG_ED25519: &str = "http://www.w3.org/2007/05/xmldsig-more#eddsa-ed25519";

/// Request payload to initiate an SP-initiated SAML 2.0 `AuthnRequest`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SamlAuthnInitRequest {
    /// Optional opaque `RelayState` returned by the `IdP` after authentication.
    #[serde(default)]
    pub relay_state: Option<String>,
}

/// Generated SAML 2.0 `AuthnRequest` metadata returned to redirect the user to the `IdP`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SamlAuthnInitResponse {
    /// Unique `NCName` request identifier bound into `InResponseTo`.
    pub request_id: String,
    /// Target `IdP` `SingleSignOnService` URL.
    pub idp_sso_url: String,
    /// Standard Base64-encoded `<samlp:AuthnRequest>` XML for HTTP-POST binding.
    pub saml_request_base64: String,
    /// Plain XML `<samlp:AuthnRequest>` document.
    pub authn_request_xml: String,
    /// Optional `RelayState` echoed back to the caller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_state: Option<String>,
    /// RFC 3339 expiration timestamp of the stored request state.
    pub expires_at: String,
}

/// Assertion Consumer Service (ACS) payload carrying a Base64-encoded `SAMLResponse`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SamlAcsRequest {
    /// Standard Base64-encoded SAML 2.0 XML `<Response>` (redacted in `Debug` output).
    pub saml_response: String,
    /// Optional `RelayState` returned by the `IdP`.
    #[serde(default)]
    pub relay_state: Option<String>,
}

impl Debug for SamlAcsRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SamlAcsRequest")
            .field("saml_response", &"[REDACTED]")
            .field("relay_state", &self.relay_state)
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum XmlDigestAlgorithm {
    Sha256,
    Sha384,
    Sha512,
}

struct VerifiedAssertionData {
    assertion_id: String,
    in_response_to: Option<String>,
    not_on_or_after_raw: String,
    external_subject: String,
    username: String,
    display_name: String,
    email: Option<String>,
    groups: Vec<String>,
    authn_instant: Option<u64>,
}

impl HubStore {
    /// Starts a SAML 2.0 step-up re-authentication bound to a governed commit transition.
    ///
    /// The `AuthnRequest` carries `ForceAuthn="true"`. Its `request_id` identifies a
    /// single-use re-authentication challenge bound to `actor` and `target`.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`HubStore::begin_saml_authn_request`], or
    /// [`HubError::InvalidInput`] for a non-governed target state.
    pub async fn begin_saml_reauth(
        &self,
        actor: &AuthenticatedPrincipal,
        provider_id: &str,
        target: &ReauthTarget,
    ) -> Result<SamlAuthnInitResponse, HubError> {
        validate_reauth_target(target)?;
        let resp = self
            .begin_saml_flow(provider_id, &SamlAuthnInitRequest::default(), true)
            .await?;
        self.create_reauth_challenge(
            &resp.request_id,
            provider_id,
            actor,
            target,
            ReauthMethod::Saml,
        )
        .await?;
        Ok(resp)
    }

    /// Completes a SAML 2.0 step-up re-authentication and issues a single-use
    /// re-authentication token.
    ///
    /// Verifies the response like a login, then requires an `InResponseTo` matching a
    /// pending challenge of `actor`, an `AuthnInstant` no older than that challenge, and a
    /// `NameID` linked to `actor`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Unauthorized`] if verification, challenge, `AuthnInstant`
    /// freshness, or identity binding fails, or the errors of [`HubStore::complete_saml_acs`].
    pub async fn complete_saml_reauth(
        &self,
        actor: &AuthenticatedPrincipal,
        provider_id: &str,
        req: &SamlAcsRequest,
    ) -> Result<ReauthTokenResponse, HubError> {
        let result = async {
            let verified = self.verify_saml_acs(provider_id, req).await?;
            let request_id = verified.in_response_to.as_deref().ok_or_else(|| {
                HubError::Unauthorized("SAML step-up response lacks InResponseTo".to_owned())
            })?;
            let (target, challenge_created) = self
                .consume_reauth_challenge(request_id, provider_id, actor, ReauthMethod::Saml)
                .await?;
            let authn_instant = verified.authn_instant.ok_or_else(|| {
                HubError::Unauthorized("SAML step-up assertion lacks AuthnInstant".to_owned())
            })?;
            if authn_instant.saturating_add(SAML_CLOCK_SKEW_SECS) < challenge_created {
                return Err(HubError::Unauthorized(
                    "SAML step-up AuthnInstant predates the re-authentication challenge".to_owned(),
                ));
            }
            let identity = verified.into_identity(provider_id);
            self.require_sso_identity_binding(actor, &identity).await?;
            Ok((target, authn_instant))
        }
        .await;
        match result {
            Ok((target, instant)) => {
                self.issue_reauth_token(actor, &target, ReauthMethod::Saml, instant)
                    .await
            }
            Err(err) => {
                self.audit_reauth_failure(actor, ReauthMethod::Saml, &err.to_string())
                    .await?;
                Err(err)
            }
        }
    }

    /// Generates and persists an SP-initiated SAML 2.0 `AuthnRequest` for `provider_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the provider does not exist, [`HubError::InvalidInput`]
    /// if the provider is not `SAML2`, [`HubError::Unauthorized`] if the provider is disabled,
    /// or [`HubError::Database`] on PostgreSQL failure.
    pub async fn begin_saml_authn_request(
        &self,
        provider_id: &str,
        req: &SamlAuthnInitRequest,
    ) -> Result<SamlAuthnInitResponse, HubError> {
        self.begin_saml_flow(provider_id, req, false).await
    }

    async fn begin_saml_flow(
        &self,
        provider_id: &str,
        req: &SamlAuthnInitRequest,
        force_authn: bool,
    ) -> Result<SamlAuthnInitResponse, HubError> {
        let (provider, _) = self.get_sso_provider_with_secret(provider_id).await?;
        if !provider.enabled {
            return Err(HubError::Unauthorized(
                "sso provider is disabled".to_owned(),
            ));
        }
        if provider.provider_type != SsoProviderType::Saml2 {
            return Err(HubError::InvalidInput(
                "sso provider is not a SAML2 provider".to_owned(),
            ));
        }
        let saml = provider
            .saml2
            .as_ref()
            .ok_or_else(|| HubError::Internal("SAML2 provider missing configuration".to_owned()))?;

        let rand_bytes = generate_random_bytes::<20>()?;
        let mut request_id = String::with_capacity(4 + 40);
        request_id.push_str("_ztk");
        for b in rand_bytes {
            let _ = write!(&mut request_id, "{b:02x}");
        }

        let now_secs = unix_now_secs();
        let issue_instant = format_unix_secs_rfc3339(now_secs);
        let expires_at =
            format_unix_secs_rfc3339(now_secs.saturating_add(SAML_AUTHN_REQUEST_TTL_SECS));

        let relay_state = req
            .relay_state
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let client = self.get_client().await?;
        client
            .execute(
                "INSERT INTO saml_authn_requests (
                    request_id, provider_id, acs_url, relay_state, created_at, expires_at, consumed_at
                 ) VALUES ($1, $2, $3, $4, $5, $6, NULL)",
                &[
                    &request_id,
                    &provider_id,
                    &saml.acs_url,
                    &relay_state,
                    &issue_instant,
                    &expires_at,
                ],
            )
            .await
            .map_err(map_pg_err)?;

        // ForceAuthn makes the IdP re-prompt for credentials during a step-up.
        let force_authn_attr = if force_authn {
            " ForceAuthn=\"true\""
        } else {
            ""
        };
        let authn_request_xml = format!(
            "<samlp:AuthnRequest xmlns:samlp=\"{NS_SAMLP}\" xmlns:saml=\"{NS_SAML}\" \
             ID=\"{}\" Version=\"2.0\" IssueInstant=\"{}\" Destination=\"{}\"{force_authn_attr} \
             AssertionConsumerServiceURL=\"{}\" \
             ProtocolBinding=\"urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST\">\
             <saml:Issuer>{}</saml:Issuer>\
             </samlp:AuthnRequest>",
            escape_xml_attr(&request_id),
            escape_xml_attr(&issue_instant),
            escape_xml_attr(&saml.idp_sso_url),
            escape_xml_attr(&saml.acs_url),
            escape_xml_text(&saml.sp_entity_id),
        );
        let saml_request_base64 = BASE64_STANDARD.encode(authn_request_xml.as_bytes());

        Ok(SamlAuthnInitResponse {
            request_id,
            idp_sso_url: saml.idp_sso_url.clone(),
            saml_request_base64,
            authn_request_xml,
            relay_state,
            expires_at,
        })
    }

    /// Validates a SAML 2.0 ACS response, verifies XML-DSig/C14N, and reconciles RBAC login.
    ///
    /// Enforces DTD-free XML parsing, Exclusive C14N digest and signature verification against
    /// configured `IdP` X.509 certificates, XML Signature Wrapping rejection, `InResponseTo`
    /// binding, `Issuer`/`Audience`/`NotBefore`/`NotOnOrAfter` checks, and assertion replay
    /// protection before calling [`HubStore::reconcile_sso_login`].
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if the payload exceeds size caps or the provider is
    /// not `SAML2`, [`HubError::Unauthorized`] if XML validation, signature verification,
    /// conditions, `InResponseTo`, or replay checks fail, [`HubError::NotFound`] if the
    /// provider does not exist, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn complete_saml_acs(
        &self,
        provider_id: &str,
        req: &SamlAcsRequest,
    ) -> Result<SsoLoginResponse, HubError> {
        let verified = self.verify_saml_acs(provider_id, req).await?;
        self.reconcile_sso_login(&verified.into_identity(provider_id))
            .await
    }

    /// Verifies a SAML ACS response and consumes its `InResponseTo` and assertion ID.
    async fn verify_saml_acs(
        &self,
        provider_id: &str,
        req: &SamlAcsRequest,
    ) -> Result<VerifiedAssertionData, HubError> {
        if req.saml_response.len() > MAX_SAML_RESPONSE_B64_BYTES {
            return Err(HubError::InvalidInput(format!(
                "SAMLResponse exceeds maximum Base64 size of {MAX_SAML_RESPONSE_B64_BYTES} bytes"
            )));
        }

        let (provider, _) = self.get_sso_provider_with_secret(provider_id).await?;
        if !provider.enabled {
            return Err(HubError::Unauthorized(
                "sso provider is disabled".to_owned(),
            ));
        }
        if provider.provider_type != SsoProviderType::Saml2 {
            return Err(HubError::InvalidInput(
                "sso provider is not a SAML2 provider".to_owned(),
            ));
        }
        let saml = provider
            .saml2
            .as_ref()
            .ok_or_else(|| HubError::Internal("SAML2 provider missing configuration".to_owned()))?;

        let xml_bytes = decode_saml_base64(&req.saml_response)?;
        if xml_bytes.len() > MAX_SAML_RESPONSE_XML_BYTES {
            return Err(HubError::InvalidInput(format!(
                "decoded SAMLResponse exceeds maximum XML size of {MAX_SAML_RESPONSE_XML_BYTES} bytes"
            )));
        }
        let xml_str = String::from_utf8(xml_bytes)
            .map_err(|_| HubError::Unauthorized("SAMLResponse is not valid UTF-8".to_owned()))?;

        let idp_keys = load_idp_public_keys(&saml.idp_certificates_pem)?;
        let now_secs = unix_now_secs();
        let verified = verify_saml_response_xml(&xml_str, saml, &idp_keys, now_secs)?;

        let now_str = format_unix_secs_rfc3339(now_secs);
        let client = self.get_client().await?;

        // Enforce SP-initiated InResponseTo single-use state consumption.
        if let Some(in_response_to) = verified.in_response_to.as_deref() {
            let consumed = client
                .query_opt(
                    "UPDATE saml_authn_requests
                     SET consumed_at = $1
                     WHERE request_id = $2
                       AND provider_id = $3
                       AND consumed_at IS NULL
                       AND expires_at > $1
                     RETURNING request_id",
                    &[&now_str, &in_response_to, &provider_id],
                )
                .await
                .map_err(map_pg_err)?;
            if consumed.is_none() {
                return Err(HubError::Unauthorized(
                    "invalid, expired, or already-consumed SAML InResponseTo".to_owned(),
                ));
            }
        } else if !saml.allow_idp_initiated {
            return Err(HubError::Unauthorized(
                "SAML response missing required InResponseTo".to_owned(),
            ));
        }

        // Enforce single-use assertion replay protection.
        let inserted = client
            .execute(
                "INSERT INTO saml_consumed_assertions (
                    provider_id, assertion_id, consumed_at, not_on_or_after
                 ) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (provider_id, assertion_id) DO NOTHING",
                &[
                    &provider_id,
                    &verified.assertion_id,
                    &now_str,
                    &verified.not_on_or_after_raw,
                ],
            )
            .await
            .map_err(map_pg_err)?;
        if inserted == 0 {
            return Err(HubError::Unauthorized(
                "replayed SAML assertion ID rejected".to_owned(),
            ));
        }

        Ok(verified)
    }
}

impl VerifiedAssertionData {
    fn into_identity(self, provider_id: &str) -> SsoAuthenticatedIdentity {
        SsoAuthenticatedIdentity {
            provider_id: provider_id.to_owned(),
            external_subject: self.external_subject,
            username: self.username,
            display_name: self.display_name,
            email: self.email,
            groups: self.groups,
        }
    }
}

fn decode_saml_base64(input: &str) -> Result<Vec<u8>, HubError> {
    let cleaned: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Err(HubError::Unauthorized(
            "empty SAMLResponse payload".to_owned(),
        ));
    }
    BASE64_STANDARD
        .decode(cleaned.as_bytes())
        .map_err(|_| HubError::Unauthorized("malformed Base64 in SAMLResponse".to_owned()))
}

fn load_idp_public_keys(pems: &[String]) -> Result<Vec<JwkPublicKey>, HubError> {
    let mut keys = Vec::new();
    for pem in pems {
        let mut reader = Cursor::new(pem.as_bytes());
        for item in rustls_pki_types::pem::PemObject::pem_reader_iter(&mut reader) {
            let cert: CertificateDer<'static> = item
                .map_err(|err| HubError::Internal(format!("stored SAML2 cert PEM error: {err}")))?;
            let pk = extract_public_key_from_x509_der(cert.as_ref()).map_err(|_| {
                HubError::Internal("stored SAML2 cert SPKI extraction failed".to_owned())
            })?;
            keys.push(pk);
        }
    }
    if keys.is_empty() {
        return Err(HubError::Internal(
            "SAML2 provider has no usable IdP public keys".to_owned(),
        ));
    }
    Ok(keys)
}

#[expect(
    clippy::too_many_lines,
    reason = "SAML verification pipeline checks DTD, unique IDs, XSW, XML-DSig, conditions, and attributes sequentially"
)]
fn verify_saml_response_xml(
    xml: &str,
    config: &Saml2ProviderConfig,
    idp_keys: &[JwkPublicKey],
    now_secs: u64,
) -> Result<VerifiedAssertionData, HubError> {
    // 1. Explicit pre-parse DTD/XXE/Entity rejection (case-insensitive ASCII scan).
    let upper = xml.to_ascii_uppercase();
    if upper.contains("<!DOCTYPE") || upper.contains("<!ENTITY") {
        return Err(HubError::Unauthorized(
            "SAML XML DTD/ENTITY declarations are forbidden".to_owned(),
        ));
    }

    // 2. Strict DTD-free parsing with bounded node count.
    let doc = Document::parse_with_options(
        xml,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_SAML_XML_NODES,
        },
    )
    .map_err(|err| HubError::Unauthorized(format!("malformed SAML XML: {err}")))?;

    // 3. Enforce unique IDs across the entire document and forbid comment-splitting in sensitive elements.
    let id_map = collect_and_verify_unique_ids(&doc)?;

    // 4. Validate root <samlp:Response>.
    let response = doc.root_element();
    if !is_elem(response, NS_SAMLP, "Response") {
        return Err(HubError::Unauthorized(
            "SAML root element must be samlp:Response".to_owned(),
        ));
    }

    if let Some(dest) = response.attribute("Destination")
        && dest.trim() != config.acs_url
    {
        return Err(HubError::Unauthorized(
            "SAML Response Destination does not match ACS URL".to_owned(),
        ));
    }

    let response_in_response_to = response
        .attribute("InResponseTo")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    // Optional Response-level <saml:Issuer> must match if present.
    if let Some(resp_issuer) = find_direct_child(response, NS_SAML, "Issuer") {
        let issuer_val = strict_element_text(resp_issuer)?;
        if issuer_val != config.idp_entity_id {
            return Err(HubError::Unauthorized(
                "SAML Response Issuer does not match configured IdP".to_owned(),
            ));
        }
    }

    // Validate <samlp:Status><samlp:StatusCode Value="...Success"/>.
    let status = find_direct_child(response, NS_SAMLP, "Status")
        .ok_or_else(|| HubError::Unauthorized("SAML Response missing Status element".to_owned()))?;
    let status_code = find_direct_child(status, NS_SAMLP, "StatusCode").ok_or_else(|| {
        HubError::Unauthorized("SAML Status missing StatusCode element".to_owned())
    })?;
    if status_code.attribute("Value") != Some(STATUS_SUCCESS) {
        return Err(HubError::Unauthorized(
            "SAML Response status is not Success".to_owned(),
        ));
    }

    // 5. Anti-XSW: there MUST be exactly one <saml:Assertion> in the entire document,
    //    and it MUST be a direct child of the root <samlp:Response>.
    let all_assertions: Vec<Node<'_, '_>> = doc
        .descendants()
        .filter(|n| is_elem(*n, NS_SAML, "Assertion"))
        .collect();
    if all_assertions.len() != 1 {
        return Err(HubError::Unauthorized(format!(
            "SAML Response must contain exactly one Assertion (found {})",
            all_assertions.len()
        )));
    }
    let assertion = all_assertions[0];
    if assertion.parent() != Some(response) {
        return Err(HubError::Unauthorized(
            "SAML Assertion must be a direct child of Response (XSW rejected)".to_owned(),
        ));
    }

    // 6. Anti-XSW Signature placement: every <ds:Signature> in the document must be a direct
    //    child of either <Response> or <Assertion>, and at least one valid signature must exist.
    let all_signatures: Vec<Node<'_, '_>> = doc
        .descendants()
        .filter(|n| is_elem(*n, NS_DS, "Signature"))
        .collect();
    if all_signatures.is_empty() {
        return Err(HubError::Unauthorized(
            "SAML Response contains no XML-DSig Signature".to_owned(),
        ));
    }

    let mut verified_sig_count = 0_usize;
    for sig_node in &all_signatures {
        let parent = sig_node.parent();
        if parent == Some(assertion) {
            verify_enveloped_xml_signature(assertion, *sig_node, &id_map, idp_keys)?;
            verified_sig_count += 1;
        } else if parent == Some(response) {
            verify_enveloped_xml_signature(response, *sig_node, &id_map, idp_keys)?;
            verified_sig_count += 1;
        } else {
            return Err(HubError::Unauthorized(
                "unexpected ds:Signature placement outside Response or Assertion (XSW rejected)"
                    .to_owned(),
            ));
        }
    }
    if verified_sig_count == 0 {
        return Err(HubError::Unauthorized(
            "no verified XML-DSig signature covers the SAML Assertion".to_owned(),
        ));
    }

    // 7. Validate Assertion ID, Issuer, Subject, Conditions, and Audience.
    let assertion_id = assertion
        .attribute("ID")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| HubError::Unauthorized("SAML Assertion missing ID attribute".to_owned()))?
        .to_owned();

    let assertion_issuer = find_direct_child(assertion, NS_SAML, "Issuer")
        .ok_or_else(|| HubError::Unauthorized("SAML Assertion missing Issuer".to_owned()))?;
    if strict_element_text(assertion_issuer)? != config.idp_entity_id {
        return Err(HubError::Unauthorized(
            "SAML Assertion Issuer does not match configured IdP".to_owned(),
        ));
    }

    let subject = find_direct_child(assertion, NS_SAML, "Subject")
        .ok_or_else(|| HubError::Unauthorized("SAML Assertion missing Subject".to_owned()))?;
    let name_id_node = find_direct_child(subject, NS_SAML, "NameID")
        .ok_or_else(|| HubError::Unauthorized("SAML Subject missing NameID".to_owned()))?;
    let name_id = strict_element_text(name_id_node)?;
    if name_id.is_empty() {
        return Err(HubError::Unauthorized(
            "SAML Subject NameID must not be empty".to_owned(),
        ));
    }

    // Validate SubjectConfirmationData if present (Recipient, InResponseTo, NotOnOrAfter).
    let mut subject_in_response_to: Option<String> = None;
    for sc in subject
        .children()
        .filter(|c| is_elem(*c, NS_SAML, "SubjectConfirmation"))
    {
        if let Some(scd) = find_direct_child(sc, NS_SAML, "SubjectConfirmationData") {
            if let Some(recipient) = scd.attribute("Recipient")
                && recipient.trim() != config.acs_url
            {
                return Err(HubError::Unauthorized(
                    "SAML SubjectConfirmationData Recipient does not match ACS URL".to_owned(),
                ));
            }
            if let Some(irt) = scd
                .attribute("InResponseTo")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                subject_in_response_to = Some(irt.to_owned());
            }
            if let Some(nooa) = scd.attribute("NotOnOrAfter") {
                let ts = parse_saml_timestamp_unix_secs(nooa)?;
                if now_secs >= ts.saturating_add(SAML_CLOCK_SKEW_SECS) {
                    return Err(HubError::Unauthorized(
                        "SAML SubjectConfirmationData NotOnOrAfter has expired".to_owned(),
                    ));
                }
            }
        }
    }

    let in_response_to = match (response_in_response_to, subject_in_response_to) {
        (Some(r), Some(s)) if r != s => {
            return Err(HubError::Unauthorized(
                "SAML Response and SubjectConfirmationData InResponseTo mismatch".to_owned(),
            ));
        }
        (Some(r), _) => Some(r),
        (None, Some(s)) => Some(s),
        (None, None) => None,
    };

    // Validate <saml:Conditions> (NotBefore, NotOnOrAfter, AudienceRestriction).
    let conditions = find_direct_child(assertion, NS_SAML, "Conditions")
        .ok_or_else(|| HubError::Unauthorized("SAML Assertion missing Conditions".to_owned()))?;
    if let Some(nb) = conditions.attribute("NotBefore") {
        let nb_secs = parse_saml_timestamp_unix_secs(nb)?;
        if now_secs.saturating_add(SAML_CLOCK_SKEW_SECS) < nb_secs {
            return Err(HubError::Unauthorized(
                "SAML Assertion NotBefore is in the future".to_owned(),
            ));
        }
    }
    let nooa_raw = conditions
        .attribute("NotOnOrAfter")
        .ok_or_else(|| {
            HubError::Unauthorized("SAML Conditions missing required NotOnOrAfter".to_owned())
        })?
        .trim()
        .to_owned();
    let nooa_secs = parse_saml_timestamp_unix_secs(&nooa_raw)?;
    if now_secs >= nooa_secs.saturating_add(SAML_CLOCK_SKEW_SECS) {
        return Err(HubError::Unauthorized(
            "SAML Assertion NotOnOrAfter has expired".to_owned(),
        ));
    }

    let mut audience_matched = false;
    for ar in conditions
        .children()
        .filter(|c| is_elem(*c, NS_SAML, "AudienceRestriction"))
    {
        for aud in ar.children().filter(|c| is_elem(*c, NS_SAML, "Audience")) {
            if strict_element_text(aud)? == config.sp_entity_id {
                audience_matched = true;
            }
        }
    }
    if !audience_matched {
        return Err(HubError::Unauthorized(
            "SAML Assertion Audience does not match configured SP EntityID".to_owned(),
        ));
    }

    // 8. Extract attributes (username, display_name, email, groups).
    let mut groups = Vec::new();
    let mut username_attr: Option<String> = None;
    let mut display_name_attr: Option<String> = None;
    let mut email_attr: Option<String> = None;

    for stmt in assertion
        .children()
        .filter(|c| is_elem(*c, NS_SAML, "AttributeStatement"))
    {
        for attr in stmt
            .children()
            .filter(|c| is_elem(*c, NS_SAML, "Attribute"))
        {
            let attr_name = attr.attribute("Name").unwrap_or("").trim();
            let friendly = attr.attribute("FriendlyName").unwrap_or("").trim();

            let is_groups =
                attr_name == config.groups_attribute || friendly == config.groups_attribute;
            let is_username = config
                .username_attribute
                .as_deref()
                .is_some_and(|n| attr_name == n || friendly == n);
            let is_display = config
                .display_name_attribute
                .as_deref()
                .is_some_and(|n| attr_name == n || friendly == n);
            let is_email = config
                .email_attribute
                .as_deref()
                .is_some_and(|n| attr_name == n || friendly == n);

            for val_node in attr
                .children()
                .filter(|c| is_elem(*c, NS_SAML, "AttributeValue"))
            {
                let val = strict_element_text(val_node)?;
                if val.is_empty() {
                    continue;
                }
                if is_groups {
                    if groups.len() >= MAX_SAML_GROUPS_PER_ASSERTION {
                        return Err(HubError::InvalidInput(format!(
                            "SAML Assertion exceeds maximum of {MAX_SAML_GROUPS_PER_ASSERTION} groups"
                        )));
                    }
                    groups.push(val);
                } else if is_username && username_attr.is_none() {
                    username_attr = Some(val);
                } else if is_display && display_name_attr.is_none() {
                    display_name_attr = Some(val);
                } else if is_email && email_attr.is_none() {
                    email_attr = Some(val);
                }
            }
        }
    }

    let username = username_attr.unwrap_or_else(|| name_id.clone());
    let display_name = display_name_attr.unwrap_or_else(|| username.clone());

    // AuthnInstant of the first AuthnStatement proves when the IdP authenticated the user.
    let authn_instant = match assertion
        .children()
        .find(|c| is_elem(*c, NS_SAML, "AuthnStatement"))
        .and_then(|stmt| stmt.attribute("AuthnInstant"))
    {
        Some(raw) => Some(parse_saml_timestamp_unix_secs(raw.trim())?),
        None => None,
    };

    Ok(VerifiedAssertionData {
        assertion_id,
        in_response_to,
        not_on_or_after_raw: nooa_raw,
        external_subject: name_id,
        username,
        display_name,
        email: email_attr,
        groups,
        authn_instant,
    })
}

fn collect_and_verify_unique_ids(doc: &Document<'_>) -> Result<BTreeMap<String, NodeId>, HubError> {
    let mut id_map = BTreeMap::new();
    for node in doc.descendants() {
        if !node.is_element() {
            continue;
        }
        // Reject XML comments inside any SAML identity, condition, or signature metadata element
        // to eliminate comment-splitting attacks (e.g. CVE-2017-11427).
        if matches!(
            node.tag_name().name(),
            "NameID"
                | "Issuer"
                | "Audience"
                | "AttributeValue"
                | "DigestValue"
                | "SignatureValue"
                | "SignedInfo"
                | "Reference"
                | "StatusCode"
        ) && node.children().any(|c| c.is_comment())
        {
            return Err(HubError::Unauthorized(
                "XML comments inside SAML identity or signature elements are forbidden".to_owned(),
            ));
        }

        for attr in node.attributes() {
            if attr.namespace().is_none() && matches!(attr.name(), "ID" | "Id" | "id") {
                let val = attr.value().trim();
                if val.is_empty() {
                    return Err(HubError::Unauthorized(
                        "SAML XML element contains empty ID attribute".to_owned(),
                    ));
                }
                if id_map.insert(val.to_owned(), node.id()).is_some() {
                    return Err(HubError::Unauthorized(format!(
                        "duplicate XML ID attribute `{val}` rejected (XSW defense)"
                    )));
                }
            }
        }
    }
    Ok(id_map)
}

fn strict_element_text(node: Node<'_, '_>) -> Result<String, HubError> {
    if node.children().any(|c| c.is_comment() || c.is_element()) {
        return Err(HubError::Unauthorized(format!(
            "SAML element <{}> must contain plain text only (no comments or nested elements)",
            node.tag_name().name()
        )));
    }
    let mut out = String::new();
    for child in node.children() {
        if let Some(t) = child.text() {
            out.push_str(t);
        }
    }
    Ok(out.trim().to_owned())
}

#[expect(
    clippy::too_many_lines,
    reason = "enveloped XML-DSig verification validates SignedInfo, Reference URI, transforms, digest, and signature sequentially"
)]
fn verify_enveloped_xml_signature(
    signed_element: Node<'_, '_>,
    sig_node: Node<'_, '_>,
    id_map: &BTreeMap<String, NodeId>,
    idp_keys: &[JwkPublicKey],
) -> Result<(), HubError> {
    let signed_elem_id = signed_element
        .attribute("ID")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            HubError::Unauthorized("signed SAML element missing ID attribute".to_owned())
        })?;

    let signed_info = find_direct_child(sig_node, NS_DS, "SignedInfo")
        .ok_or_else(|| HubError::Unauthorized("ds:Signature missing ds:SignedInfo".to_owned()))?;
    let sig_value_node = find_direct_child(sig_node, NS_DS, "SignatureValue").ok_or_else(|| {
        HubError::Unauthorized("ds:Signature missing ds:SignatureValue".to_owned())
    })?;

    // Check CanonicalizationMethod == xml-exc-c14n#
    let c14n_method =
        find_direct_child(signed_info, NS_DS, "CanonicalizationMethod").ok_or_else(|| {
            HubError::Unauthorized("ds:SignedInfo missing ds:CanonicalizationMethod".to_owned())
        })?;
    if c14n_method.attribute("Algorithm") != Some(ALG_EXC_C14N) {
        return Err(HubError::Unauthorized(
            "unsupported XML CanonicalizationMethod (only xml-exc-c14n# is permitted)".to_owned(),
        ));
    }
    let signed_info_inclusive = extract_inclusive_prefixes(c14n_method);

    // Check SignatureMethod
    let sig_method = find_direct_child(signed_info, NS_DS, "SignatureMethod").ok_or_else(|| {
        HubError::Unauthorized("ds:SignedInfo missing ds:SignatureMethod".to_owned())
    })?;
    let jws_alg = match sig_method.attribute("Algorithm") {
        Some(SIG_RSA_SHA256) => JwsAlgorithm::Rs256,
        Some(SIG_ECDSA_SHA256) => JwsAlgorithm::Es256,
        Some(SIG_ECDSA_SHA384) => JwsAlgorithm::Es384,
        Some(SIG_ED25519) => JwsAlgorithm::EdDsa,
        _ => {
            return Err(HubError::Unauthorized(
                "unsupported XML-DSig SignatureMethod".to_owned(),
            ));
        }
    };

    // Enforce exactly one <ds:Reference> bound strictly to signed_element's ID.
    let refs: Vec<Node<'_, '_>> = signed_info
        .children()
        .filter(|c| is_elem(*c, NS_DS, "Reference"))
        .collect();
    if refs.len() != 1 {
        return Err(HubError::Unauthorized(format!(
            "ds:SignedInfo must contain exactly one ds:Reference (found {})",
            refs.len()
        )));
    }
    let reference = refs[0];
    let uri = reference
        .attribute("URI")
        .ok_or_else(|| HubError::Unauthorized("ds:Reference missing URI attribute".to_owned()))?;
    let Some(target_id) = uri.strip_prefix('#') else {
        return Err(HubError::Unauthorized(
            "ds:Reference URI must be a same-document #ID fragment".to_owned(),
        ));
    };
    if target_id != signed_elem_id {
        return Err(HubError::Unauthorized(
            "ds:Reference URI does not match signed element ID (XSW rejected)".to_owned(),
        ));
    }
    if id_map.get(target_id) != Some(&signed_element.id()) {
        return Err(HubError::Unauthorized(
            "ds:Reference URI does not uniquely resolve to signed element".to_owned(),
        ));
    }

    // Validate Transforms: must contain enveloped-signature and xml-exc-c14n# only.
    let transforms_node = find_direct_child(reference, NS_DS, "Transforms")
        .ok_or_else(|| HubError::Unauthorized("ds:Reference missing ds:Transforms".to_owned()))?;
    let mut has_enveloped = false;
    let mut has_exc_c14n = false;
    let mut ref_inclusive = BTreeSet::new();
    for tr in transforms_node
        .children()
        .filter(|c| is_elem(*c, NS_DS, "Transform"))
    {
        match tr.attribute("Algorithm") {
            Some(TRANSFORM_ENVELOPED_SIG) => has_enveloped = true,
            Some(ALG_EXC_C14N) => {
                has_exc_c14n = true;
                ref_inclusive.extend(extract_inclusive_prefixes(tr));
            }
            _ => {
                return Err(HubError::Unauthorized(
                    "unsupported ds:Transform algorithm rejected".to_owned(),
                ));
            }
        }
    }
    if !has_enveloped || !has_exc_c14n {
        return Err(HubError::Unauthorized(
            "ds:Transforms must include both enveloped-signature and xml-exc-c14n#".to_owned(),
        ));
    }

    // Validate DigestMethod & DigestValue over canonicalized signed_element (excluding sig_node).
    let digest_method = find_direct_child(reference, NS_DS, "DigestMethod")
        .ok_or_else(|| HubError::Unauthorized("ds:Reference missing ds:DigestMethod".to_owned()))?;
    let digest_alg = match digest_method.attribute("Algorithm") {
        Some(DIGEST_SHA256) => XmlDigestAlgorithm::Sha256,
        Some(DIGEST_SHA384) => XmlDigestAlgorithm::Sha384,
        Some(DIGEST_SHA512) => XmlDigestAlgorithm::Sha512,
        _ => {
            return Err(HubError::Unauthorized(
                "unsupported XML-DSig DigestMethod (require SHA-256, SHA-384, or SHA-512)"
                    .to_owned(),
            ));
        }
    };

    let digest_value_node = find_direct_child(reference, NS_DS, "DigestValue")
        .ok_or_else(|| HubError::Unauthorized("ds:Reference missing ds:DigestValue".to_owned()))?;
    let expected_digest = decode_base64_xml_text(&strict_element_text(digest_value_node)?)?;

    let canonical_target =
        canonicalize_exclusive(signed_element, Some(sig_node.id()), &ref_inclusive);
    let actual_digest: Vec<u8> = match digest_alg {
        XmlDigestAlgorithm::Sha256 => compute_sha256(canonical_target.as_bytes()).to_vec(),
        XmlDigestAlgorithm::Sha384 => compute_sha384(canonical_target.as_bytes()).to_vec(),
        XmlDigestAlgorithm::Sha512 => compute_content_hash(canonical_target.as_bytes())
            .as_bytes()
            .to_vec(),
    };
    if !constant_time_eq_bytes(&actual_digest, &expected_digest) {
        return Err(HubError::Unauthorized(
            "SAML XML-DSig DigestValue mismatch".to_owned(),
        ));
    }

    // Canonicalize <ds:SignedInfo> and verify <ds:SignatureValue> against configured IdP keys.
    let canonical_signed_info = canonicalize_exclusive(signed_info, None, &signed_info_inclusive);
    let sig_bytes = decode_base64_xml_text(&strict_element_text(sig_value_node)?)?;

    let verified = idp_keys.iter().any(|pk| {
        verify_jws_signature(jws_alg, pk, canonical_signed_info.as_bytes(), &sig_bytes).is_ok()
    });
    if !verified {
        return Err(HubError::Unauthorized(
            "SAML XML-DSig SignatureValue verification failed against configured IdP certificates"
                .to_owned(),
        ));
    }
    Ok(())
}

fn decode_base64_xml_text(text: &str) -> Result<Vec<u8>, HubError> {
    let compact: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    BASE64_STANDARD
        .decode(compact.as_bytes())
        .map_err(|_| HubError::Unauthorized("malformed Base64 in XML-DSig element".to_owned()))
}

fn extract_inclusive_prefixes(parent: Node<'_, '_>) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for child in parent.children() {
        if is_elem(child, NS_EXC_C14N, "InclusiveNamespaces")
            && let Some(list) = child.attribute("PrefixList")
        {
            for token in list.split_whitespace() {
                if token == "#default" {
                    set.insert(String::new());
                } else {
                    set.insert(token.to_owned());
                }
            }
        }
    }
    set
}

/// Pure-Rust W3C Exclusive XML Canonicalization 1.0 (`http://www.w3.org/2001/10/xml-exc-c14n#`).
fn canonicalize_exclusive(
    root: Node<'_, '_>,
    exclude_id: Option<NodeId>,
    inclusive_prefixes: &BTreeSet<String>,
) -> String {
    let mut out = String::new();
    let rendered_ns: BTreeMap<String, String> = BTreeMap::new();
    c14n_write_node(root, exclude_id, inclusive_prefixes, &rendered_ns, &mut out);
    out
}

#[expect(
    clippy::too_many_lines,
    reason = "Exclusive XML C14N writes element namespaces, sorted attributes, and children in a single recursive pass"
)]
fn c14n_write_node(
    node: Node<'_, '_>,
    exclude_id: Option<NodeId>,
    inclusive_prefixes: &BTreeSet<String>,
    parent_rendered_ns: &BTreeMap<String, String>,
    out: &mut String,
) {
    if exclude_id == Some(node.id()) {
        return;
    }

    if node.is_text() {
        if let Some(text) = node.text() {
            out.push_str(&escape_c14n_text(text));
        }
        return;
    }

    if node.is_pi() {
        if let Some(pi) = node.pi() {
            out.push_str("<?");
            out.push_str(pi.target);
            if let Some(val) = pi.value
                && !val.is_empty()
            {
                out.push(' ');
                out.push_str(val);
            }
            out.push_str("?>");
        }
        return;
    }

    if !node.is_element() {
        // Comments are excluded in xml-exc-c14n# (without comments).
        return;
    }

    let elem_prefix = element_prefix(node);
    let qname = format_qname(elem_prefix, node.tag_name().name());

    // Determine visibly utilized namespace prefixes for this element.
    let mut utilized: BTreeSet<String> = BTreeSet::new();
    utilized.insert(elem_prefix.unwrap_or("").to_owned());
    for attr in node.attributes() {
        if let Some(attr_ns) = attr.namespace()
            && attr_ns != "http://www.w3.org/XML/1998/namespace"
            && let Some(p) = node.lookup_prefix(attr_ns)
            && !p.is_empty()
        {
            utilized.insert(p.to_owned());
        }
    }
    for inc in inclusive_prefixes {
        utilized.insert(inc.clone());
    }

    let mut current_rendered_ns = parent_rendered_ns.clone();
    let mut ns_decls: Vec<(String, String)> = Vec::new();
    for prefix in utilized {
        if prefix.is_empty() {
            let in_scope_uri = node.lookup_namespace_uri(None).unwrap_or("");
            let rendered_uri = current_rendered_ns.get("").map_or("", String::as_str);
            if in_scope_uri != rendered_uri {
                ns_decls.push((String::new(), in_scope_uri.to_owned()));
                current_rendered_ns.insert(String::new(), in_scope_uri.to_owned());
            }
        } else if let Some(in_scope_uri) = node.lookup_namespace_uri(Some(&prefix)) {
            let already = current_rendered_ns.get(&prefix).map(String::as_str);
            if already != Some(in_scope_uri) {
                ns_decls.push((prefix.clone(), in_scope_uri.to_owned()));
                current_rendered_ns.insert(prefix, in_scope_uri.to_owned());
            }
        }
    }

    // Collect and sort non-namespace attributes by (namespace_uri, local_name).
    let mut attrs: Vec<(&str, &str, String, &str)> = Vec::new();
    for attr in node.attributes() {
        let ns_uri = attr.namespace().unwrap_or("");
        let attr_qname = if ns_uri == "http://www.w3.org/XML/1998/namespace" {
            format!("xml:{}", attr.name())
        } else if let Some(ns) = attr.namespace() {
            let p = node.lookup_prefix(ns).filter(|s| !s.is_empty());
            format_qname(p, attr.name())
        } else {
            attr.name().to_owned()
        };
        attrs.push((ns_uri, attr.name(), attr_qname, attr.value()));
    }
    attrs.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));

    out.push('<');
    out.push_str(&qname);
    for (prefix, uri) in &ns_decls {
        if prefix.is_empty() {
            out.push_str(" xmlns=\"");
        } else {
            out.push_str(" xmlns:");
            out.push_str(prefix);
            out.push_str("=\"");
        }
        out.push_str(&escape_c14n_attr(uri));
        out.push('"');
    }
    for (_, _, attr_qname, val) in &attrs {
        out.push(' ');
        out.push_str(attr_qname);
        out.push_str("=\"");
        out.push_str(&escape_c14n_attr(val));
        out.push('"');
    }
    out.push('>');

    for child in node.children() {
        c14n_write_node(
            child,
            exclude_id,
            inclusive_prefixes,
            &current_rendered_ns,
            out,
        );
    }

    out.push_str("</");
    out.push_str(&qname);
    out.push('>');
}

fn element_prefix<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let ns = node.tag_name().namespace()?;
    node.lookup_prefix(ns).filter(|p| !p.is_empty())
}

fn format_qname(prefix: Option<&str>, local: &str) -> String {
    match prefix {
        Some(p) if !p.is_empty() => format!("{p}:{local}"),
        _ => local.to_owned(),
    }
}

fn escape_c14n_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#xD;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_c14n_attr(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_xml_attr(input: &str) -> String {
    escape_c14n_attr(input)
}

fn escape_xml_text(input: &str) -> String {
    escape_c14n_text(input)
}

fn is_elem(node: Node<'_, '_>, ns: &str, local: &str) -> bool {
    node.is_element() && node.tag_name().name() == local && node.tag_name().namespace() == Some(ns)
}

fn find_direct_child<'a, 'input>(
    parent: Node<'a, 'input>,
    ns: &str,
    local: &str,
) -> Option<Node<'a, 'input>> {
    parent.children().find(|c| is_elem(*c, ns, local))
}

/// Parses an ISO-8601 UTC SAML 2.0 timestamp (`YYYY-MM-DDTHH:MM:SS[.fff]Z`) into Unix seconds.
fn parse_saml_timestamp_unix_secs(input: &str) -> Result<u64, HubError> {
    let s = input.trim();
    let Some(without_z) = s.strip_suffix('Z') else {
        return Err(HubError::Unauthorized(format!(
            "SAML timestamp `{s}` must be UTC (ending in Z)"
        )));
    };
    let (main_part, _frac) = match without_z.split_once('.') {
        Some((m, f)) if !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()) => (m, Some(f)),
        Some(_) => {
            return Err(HubError::Unauthorized(format!(
                "invalid fractional seconds in SAML timestamp `{s}`"
            )));
        }
        None => (without_z, None),
    };
    if main_part.len() != 19 {
        return Err(HubError::Unauthorized(format!(
            "invalid SAML timestamp format `{s}`"
        )));
    }
    let bytes = main_part.as_bytes();
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return Err(HubError::Unauthorized(format!(
            "invalid SAML timestamp separators `{s}`"
        )));
    }

    let year: i64 = main_part[0..4]
        .parse()
        .map_err(|_| HubError::Unauthorized("invalid year in SAML timestamp".to_owned()))?;
    let month: u32 = main_part[5..7]
        .parse()
        .map_err(|_| HubError::Unauthorized("invalid month in SAML timestamp".to_owned()))?;
    let day: u32 = main_part[8..10]
        .parse()
        .map_err(|_| HubError::Unauthorized("invalid day in SAML timestamp".to_owned()))?;
    let hour: u64 = main_part[11..13]
        .parse()
        .map_err(|_| HubError::Unauthorized("invalid hour in SAML timestamp".to_owned()))?;
    let minute: u64 = main_part[14..16]
        .parse()
        .map_err(|_| HubError::Unauthorized("invalid minute in SAML timestamp".to_owned()))?;
    let second: u64 = main_part[17..19]
        .parse()
        .map_err(|_| HubError::Unauthorized("invalid second in SAML timestamp".to_owned()))?;

    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return Err(HubError::Unauthorized(format!(
            "out-of-range SAML timestamp `{s}`"
        )));
    }
    if year < 1970 {
        return Err(HubError::Unauthorized(
            "SAML timestamp predates Unix epoch".to_owned(),
        ));
    }

    // Howard Hinnant's days-from-civil algorithm (inverse of format_unix_secs_rfc3339).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = u64::try_from(y - era * 400)
        .map_err(|_| HubError::Unauthorized("invalid year".to_owned()))?;
    let m_adj = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * u64::from(m_adj) + 2) / 5 + u64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe.cast_signed() - 719_468;
    let days_u64 = u64::try_from(days)
        .map_err(|_| HubError::Unauthorized("SAML timestamp before Unix epoch".to_owned()))?;

    Ok(days_u64 * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_u64, |d| d.as_secs())
}
