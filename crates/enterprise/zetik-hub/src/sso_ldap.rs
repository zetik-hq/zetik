//! Pure-Rust LDAP / Active Directory connector (LDAPS and `StartTLS` over `rustls-pure`).

// Rust guideline compliant 2026-10-09

use std::collections::BTreeSet;
use std::fmt::{Debug, Formatter, Write as _};
use std::sync::Arc;
use std::time::Duration;

use rustls::ClientConfig;
use rustls::pki_types::ServerName;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use zetik_compliance::ReauthMethod;

use crate::error::HubError;
use crate::four_eyes::{ReauthTarget, ReauthTokenResponse, validate_reauth_target};
use crate::sso::{
    LdapProviderConfig, LdapTlsMode, SsoAuthenticatedIdentity, SsoLoginResponse, SsoProviderType,
};
use crate::store::{AuthenticatedPrincipal, HubStore};
use crate::tls::parse_pem_root_store;

/// `LDAPv3` `StartTLS` Extended Operation OID (RFC 4511 Section 4.14).
pub const LDAP_STARTTLS_OID: &str = "1.3.6.1.4.1.1466.20037";

/// Maximum accepted BER-encoded `LDAPv3` message size in bytes (256 KiB).
///
/// Checked before allocating the message buffer to prevent untrusted server OOM.
pub const MAX_LDAP_MESSAGE_BYTES: usize = 262_144;

/// Maximum number of LDAP search result entries accepted per search operation.
pub const MAX_LDAP_SEARCH_ENTRIES: usize = 512;

/// Maximum accepted LDAP login username length in bytes.
pub const MAX_LDAP_USERNAME_LEN: usize = 256;

/// Maximum accepted LDAP login password length in bytes.
pub const MAX_LDAP_PASSWORD_LEN: usize = 1_024;

/// Network I/O timeout applied to LDAP/LDAPS/StartTLS operations (10 seconds).
const LDAP_IO_TIMEOUT: Duration = Duration::from_secs(10);

/// ASN.1 BER universal & `LDAPv3` application tags.
const TAG_BOOLEAN: u8 = 0x01;
const TAG_INTEGER: u8 = 0x02;
const TAG_OCTET_STRING: u8 = 0x04;
const TAG_ENUMERATED: u8 = 0x0A;
const TAG_SEQUENCE: u8 = 0x30;
const TAG_SET: u8 = 0x31;
const TAG_BIND_REQUEST: u8 = 0x60;
const TAG_BIND_RESPONSE: u8 = 0x61;
const TAG_UNBIND_REQUEST: u8 = 0x42;
const TAG_SEARCH_REQUEST: u8 = 0x63;
const TAG_SEARCH_RESULT_ENTRY: u8 = 0x64;
const TAG_SEARCH_RESULT_DONE: u8 = 0x65;
const TAG_SEARCH_RESULT_REF: u8 = 0x73;
const TAG_EXTENDED_REQUEST: u8 = 0x77;
const TAG_EXTENDED_RESPONSE: u8 = 0x78;

/// Request payload to authenticate a user via an LDAP / Active Directory provider.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LdapLoginRequest {
    /// Directory username (`uid`, `sAMAccountName`, or `cn`).
    pub username: String,
    /// User directory password verified by direct LDAP bind (redacted in `Debug` output).
    pub password: String,
}

impl Debug for LdapLoginRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LdapLoginRequest")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

struct LdapEntry {
    dn: String,
    attributes: Vec<(String, Vec<String>)>,
}

impl LdapEntry {
    fn first_attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .and_then(|(_, vals)| vals.first())
            .map(String::as_str)
    }

    fn all_attr_values(&self, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (k, vals) in &self.attributes {
            if k.eq_ignore_ascii_case(name) {
                out.extend(vals.iter().cloned());
            }
        }
        out
    }
}

impl HubStore {
    /// Authenticates a user against an LDAP/AD provider over `rustls-pure` LDAPS or `StartTLS`.
    ///
    /// Performs strict username/filter injection validation, establishes a verified TLS
    /// channel via `rustls-pure`, performs direct user bind authentication, resolves directory
    /// group memberships, and reconciles Zetik RBAC roles via [`HubStore::reconcile_sso_login`].
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] on empty, oversized, or injection-tainted credentials
    /// or non-LDAP provider type, [`HubError::Unauthorized`] on disabled provider or invalid
    /// directory credentials, [`HubError::Tls`] on untrusted server certificates, [`HubError::Io`]
    /// on network or protocol framing errors, [`HubError::NotFound`] if the provider does not
    /// exist, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn authenticate_ldap(
        &self,
        provider_id: &str,
        req: &LdapLoginRequest,
    ) -> Result<SsoLoginResponse, HubError> {
        let identity = self.verify_ldap_credentials(provider_id, req).await?;
        self.reconcile_sso_login(&identity).await
    }

    /// Issues a single-use re-authentication token after a fresh LDAP bind.
    ///
    /// The token is bound to `actor` and `target`.
    ///
    /// The directory DN must be linked to `actor` through a prior SSO login.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Unauthorized`] if the bind fails or the directory identity is
    /// not linked to `actor`, [`HubError::InvalidInput`] for a non-governed target state,
    /// [`HubError::TooManyAttempts`] during a step-up lockout,
    /// or the errors of [`HubStore::authenticate_ldap`].
    pub async fn reauth_ldap(
        &self,
        actor: &AuthenticatedPrincipal,
        provider_id: &str,
        target: &ReauthTarget,
        req: &LdapLoginRequest,
    ) -> Result<ReauthTokenResponse, HubError> {
        validate_reauth_target(target)?;
        self.ensure_reauth_not_locked(actor).await?;
        let result = async {
            let identity = self.verify_ldap_credentials(provider_id, req).await?;
            self.require_sso_identity_binding(actor, &identity).await
        }
        .await;
        if let Err(err) = result {
            self.audit_reauth_failure(actor, ReauthMethod::Ldap, &err.to_string())
                .await?;
            return Err(err);
        }
        let now = self.current_unix_secs();
        self.issue_reauth_token(actor, target, ReauthMethod::Ldap, now)
            .await
    }

    #[expect(
        clippy::too_many_lines,
        reason = "LDAP authentication pipeline performs validation, TLS connect, bind, and user/group search"
    )]
    async fn verify_ldap_credentials(
        &self,
        provider_id: &str,
        req: &LdapLoginRequest,
    ) -> Result<SsoAuthenticatedIdentity, HubError> {
        let username = validate_ldap_username(&req.username)?;
        if req.password.is_empty() || req.password.len() > MAX_LDAP_PASSWORD_LEN {
            return Err(HubError::InvalidInput(format!(
                "LDAP password must be between 1 and {MAX_LDAP_PASSWORD_LEN} bytes"
            )));
        }

        let (provider, service_bind_password) =
            self.get_sso_provider_with_secret(provider_id).await?;
        if !provider.enabled {
            return Err(HubError::Unauthorized(
                "sso provider is disabled".to_owned(),
            ));
        }
        if provider.provider_type != SsoProviderType::Ldap {
            return Err(HubError::InvalidInput(
                "sso provider is not an LDAP provider".to_owned(),
            ));
        }
        let ldap = provider
            .ldap
            .as_ref()
            .ok_or_else(|| HubError::Internal("LDAP provider missing configuration".to_owned()))?;

        let mut tls_stream = connect_ldap_tls(ldap).await?;
        let mut msg_id = 1_i64;

        // Resolve user DN and attributes, then perform direct user bind.
        let (user_dn, user_entry) = if let Some(bind_dn) = ldap.bind_dn.as_deref() {
            let bind_pw = service_bind_password.as_deref().unwrap_or("");
            ldap_simple_bind(&mut tls_stream, &mut msg_id, bind_dn, bind_pw).await?;

            let escaped_user = escape_ldap_filter_value(username);
            let user_filter = ldap.user_search_filter.replace("{username}", &escaped_user);
            let entries = ldap_search(
                &mut tls_stream,
                &mut msg_id,
                &ldap.base_dn,
                &user_filter,
                &[
                    ldap.email_attribute.as_str(),
                    ldap.display_name_attribute.as_str(),
                    "memberOf",
                ],
            )
            .await?;

            if entries.len() != 1 {
                let _ = ldap_unbind(&mut tls_stream, &mut msg_id).await;
                return Err(HubError::Unauthorized(
                    "invalid LDAP credentials".to_owned(),
                ));
            }
            let entry = entries
                .into_iter()
                .next()
                .ok_or_else(|| HubError::Unauthorized("invalid LDAP credentials".to_owned()))?;
            let dn = entry.dn.clone();

            // Direct user bind with the user's own DN and supplied password.
            ldap_simple_bind(&mut tls_stream, &mut msg_id, &dn, &req.password).await?;
            (dn, Some(entry))
        } else {
            let tpl = ldap.user_dn_template.as_deref().ok_or_else(|| {
                HubError::Internal(
                    "LDAP provider missing both bind_dn and user_dn_template".to_owned(),
                )
            })?;
            let escaped_dn_user = escape_ldap_dn_value(username);
            let dn = tpl.replace("{username}", &escaped_dn_user);

            // Direct user bind first.
            ldap_simple_bind(&mut tls_stream, &mut msg_id, &dn, &req.password).await?;

            let escaped_filter_user = escape_ldap_filter_value(username);
            let user_filter = ldap
                .user_search_filter
                .replace("{username}", &escaped_filter_user);
            let entries = ldap_search(
                &mut tls_stream,
                &mut msg_id,
                &ldap.base_dn,
                &user_filter,
                &[
                    ldap.email_attribute.as_str(),
                    ldap.display_name_attribute.as_str(),
                    "memberOf",
                ],
            )
            .await?;
            let entry = entries.into_iter().next();
            (dn, entry)
        };

        // Resolve group memberships from both user's memberOf and explicit group search.
        let mut group_set = BTreeSet::new();
        if let Some(entry) = &user_entry {
            for g in entry.all_attr_values("memberOf") {
                if !g.trim().is_empty() {
                    group_set.insert(g.trim().to_owned());
                }
            }
        }

        let group_base = ldap
            .group_search_base_dn
            .as_deref()
            .unwrap_or(ldap.base_dn.as_str());
        let escaped_user_dn = escape_ldap_filter_value(&user_dn);
        let escaped_user = escape_ldap_filter_value(username);
        let group_filter = ldap
            .group_search_filter
            .replace("{user_dn}", &escaped_user_dn)
            .replace("{username}", &escaped_user);

        let group_entries = ldap_search(
            &mut tls_stream,
            &mut msg_id,
            group_base,
            &group_filter,
            &[ldap.group_name_attribute.as_str()],
        )
        .await?;
        for ge in group_entries {
            for val in ge.all_attr_values(&ldap.group_name_attribute) {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    group_set.insert(trimmed.to_owned());
                }
            }
        }

        let _ = ldap_unbind(&mut tls_stream, &mut msg_id).await;

        let display_name = user_entry
            .as_ref()
            .and_then(|e| e.first_attr(&ldap.display_name_attribute))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(username)
            .to_owned();
        let email = user_entry
            .as_ref()
            .and_then(|e| e.first_attr(&ldap.email_attribute))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let identity = SsoAuthenticatedIdentity {
            provider_id: provider_id.to_owned(),
            external_subject: user_dn,
            username: username.to_owned(),
            display_name,
            email,
            groups: group_set.into_iter().collect(),
        };
        Ok(identity)
    }
}

/// Validates an LDAP login username against RFC 4515 filter and RFC 4514 DN injection characters.
fn validate_ldap_username(raw: &str) -> Result<&str, HubError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_LDAP_USERNAME_LEN {
        return Err(HubError::InvalidInput(format!(
            "LDAP username must be between 1 and {MAX_LDAP_USERNAME_LEN} bytes"
        )));
    }
    for ch in trimmed.chars() {
        if ch.is_control()
            || matches!(
                ch,
                '\0' | '(' | ')' | '*' | '\\' | ',' | '+' | '"' | '<' | '>' | ';' | '=' | '/'
            )
        {
            return Err(HubError::InvalidInput(
                "LDAP username contains forbidden filter or DN injection characters".to_owned(),
            ));
        }
    }
    Ok(trimmed)
}

/// Escapes an assertion value according to RFC 4515 Section 3.
fn escape_ldap_filter_value(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'\\' => out.push_str("\\5c"),
            b'*' => out.push_str("\\2a"),
            b'(' => out.push_str("\\28"),
            b')' => out.push_str("\\29"),
            0x00 => out.push_str("\\00"),
            b if b < 0x20 || b == 0x7F => {
                let _ = write!(&mut out, "\\{b:02x}");
            }
            b => out.push(char::from(b)),
        }
    }
    out
}

/// Escapes an RDN attribute value according to RFC 4514 Section 2.4.
fn escape_ldap_dn_value(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for (idx, ch) in input.chars().enumerate() {
        let is_leading_special = idx == 0 && (ch == ' ' || ch == '#');
        let is_trailing_space = idx + ch.len_utf8() == input.len() && ch == ' ';
        if is_leading_special
            || is_trailing_space
            || matches!(ch, ',' | '+' | '"' | '\\' | '<' | '>' | ';' | '=')
        {
            out.push('\\');
            out.push(ch);
        } else if ch.is_control() {
            for b in ch.to_string().as_bytes() {
                let _ = write!(&mut out, "\\{b:02x}");
            }
        } else {
            out.push(ch);
        }
    }
    out
}

async fn connect_ldap_tls(
    config: &LdapProviderConfig,
) -> Result<tokio_rustls::client::TlsStream<TcpStream>, HubError> {
    let tls_config = build_strict_rustls_client_config(&config.ca_pem)?;
    let server_name = ServerName::try_from(config.host.clone())
        .map_err(|_| HubError::Tls(format!("invalid LDAP TLS server name `{}`", config.host)))?;

    let mut tcp = timeout(
        LDAP_IO_TIMEOUT,
        TcpStream::connect((config.host.as_str(), config.port)),
    )
    .await
    .map_err(|_| HubError::Io("LDAP TCP connect timed out".to_owned()))?
    .map_err(|err| HubError::Io(format!("LDAP TCP connect failed: {err}")))?;

    if config.tls_mode == LdapTlsMode::StartTls {
        send_starttls_extended_request(&mut tcp).await?;
    }

    let connector = TlsConnector::from(Arc::new(tls_config));
    timeout(LDAP_IO_TIMEOUT, connector.connect(server_name, tcp))
        .await
        .map_err(|_| HubError::Tls("LDAP TLS handshake timed out".to_owned()))?
        .map_err(|err| HubError::Tls(format!("LDAP rustls-pure handshake failed: {err}")))
}

fn build_strict_rustls_client_config(ca_pem: &str) -> Result<ClientConfig, HubError> {
    let provider = Arc::new(rustls_pure::provider());
    let root_store = parse_pem_root_store(ca_pem)?;
    ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| HubError::Tls(format!("rustls protocol version error: {err}")))
        .map(|b| b.with_root_certificates(root_store).with_no_client_auth())
}

async fn send_starttls_extended_request(tcp: &mut TcpStream) -> Result<(), HubError> {
    let req_name = ber_encode_tlv(0x80, LDAP_STARTTLS_OID.as_bytes());
    let ext_req = ber_encode_tlv(TAG_EXTENDED_REQUEST, &req_name);
    let msg_id = ber_encode_int(1);
    let msg = ber_encode_sequence(&[&msg_id, &ext_req]);

    timeout(LDAP_IO_TIMEOUT, tcp.write_all(&msg))
        .await
        .map_err(|_| HubError::Io("LDAP StartTLS write timed out".to_owned()))?
        .map_err(|err| HubError::Io(format!("LDAP StartTLS write failed: {err}")))?;

    let resp_bytes = read_ber_message(tcp).await?;
    let (resp_id, op_tag, op_body) = parse_ldap_message(&resp_bytes)?;
    if resp_id != 1 || op_tag != TAG_EXTENDED_RESPONSE {
        return Err(HubError::Tls(
            "unexpected LDAP response to StartTLS ExtendedRequest".to_owned(),
        ));
    }
    let result_code = parse_ldap_result_code(op_body)?;
    if result_code != 0 {
        return Err(HubError::Tls(format!(
            "LDAP server rejected StartTLS upgrade (resultCode={result_code})"
        )));
    }
    Ok(())
}

async fn ldap_simple_bind<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    msg_id_counter: &mut i64,
    dn: &str,
    password: &str,
) -> Result<(), HubError> {
    let id = *msg_id_counter;
    *msg_id_counter += 1;

    let ver = ber_encode_int(3);
    let name = ber_encode_octet_string(dn.as_bytes());
    let auth = ber_encode_tlv(0x80, password.as_bytes());
    let mut bind_body = Vec::with_capacity(ver.len() + name.len() + auth.len());
    bind_body.extend_from_slice(&ver);
    bind_body.extend_from_slice(&name);
    bind_body.extend_from_slice(&auth);
    let bind_req = ber_encode_tlv(TAG_BIND_REQUEST, &bind_body);
    let id_ber = ber_encode_int(id);
    let msg = ber_encode_sequence(&[&id_ber, &bind_req]);

    write_all_timeout(stream, &msg).await?;
    let resp_bytes = read_ber_message(stream).await?;
    let (resp_id, op_tag, op_body) = parse_ldap_message(&resp_bytes)?;
    if resp_id != id || op_tag != TAG_BIND_RESPONSE {
        return Err(HubError::Io(
            "unexpected LDAP BindResponse framing".to_owned(),
        ));
    }
    let result_code = parse_ldap_result_code(op_body)?;
    if result_code != 0 {
        return Err(HubError::Unauthorized(
            "invalid LDAP credentials".to_owned(),
        ));
    }
    Ok(())
}

async fn ldap_search<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    msg_id_counter: &mut i64,
    base_dn: &str,
    filter_str: &str,
    attrs: &[&str],
) -> Result<Vec<LdapEntry>, HubError> {
    let id = *msg_id_counter;
    *msg_id_counter += 1;

    let base = ber_encode_octet_string(base_dn.as_bytes());
    let scope = ber_encode_enum(2); // wholeSubtree
    let deref = ber_encode_enum(0); // neverDerefAliases
    let size_limit = ber_encode_int(i64::try_from(MAX_LDAP_SEARCH_ENTRIES).unwrap_or(512));
    let time_limit = ber_encode_int(10);
    let types_only = ber_encode_bool(false);
    let filter_ber = encode_rfc4515_filter(filter_str)?;

    let mut attr_buf = Vec::new();
    for a in attrs {
        attr_buf.extend_from_slice(&ber_encode_octet_string(a.as_bytes()));
    }
    let attrs_seq = ber_encode_tlv(TAG_SEQUENCE, &attr_buf);

    let mut search_body = Vec::new();
    search_body.extend_from_slice(&base);
    search_body.extend_from_slice(&scope);
    search_body.extend_from_slice(&deref);
    search_body.extend_from_slice(&size_limit);
    search_body.extend_from_slice(&time_limit);
    search_body.extend_from_slice(&types_only);
    search_body.extend_from_slice(&filter_ber);
    search_body.extend_from_slice(&attrs_seq);

    let search_req = ber_encode_tlv(TAG_SEARCH_REQUEST, &search_body);
    let id_ber = ber_encode_int(id);
    let msg = ber_encode_sequence(&[&id_ber, &search_req]);
    write_all_timeout(stream, &msg).await?;

    let mut entries = Vec::new();
    loop {
        let resp_bytes = read_ber_message(stream).await?;
        let (resp_id, op_tag, op_body) = parse_ldap_message(&resp_bytes)?;
        if resp_id != id {
            return Err(HubError::Io(
                "mismatched LDAP Search response messageID".to_owned(),
            ));
        }
        match op_tag {
            TAG_SEARCH_RESULT_ENTRY => {
                if entries.len() >= MAX_LDAP_SEARCH_ENTRIES {
                    return Err(HubError::Io(format!(
                        "LDAP search exceeded maximum of {MAX_LDAP_SEARCH_ENTRIES} entries"
                    )));
                }
                entries.push(parse_search_result_entry(op_body)?);
            }
            TAG_SEARCH_RESULT_REF => {
                // Ignore search referrals safely without following untrusted hosts.
            }
            TAG_SEARCH_RESULT_DONE => {
                let code = parse_ldap_result_code(op_body)?;
                if code != 0 && code != 32 {
                    // 32 = noSuchObject (treat as empty result set).
                    return Err(HubError::Io(format!(
                        "LDAP search failed with resultCode={code}"
                    )));
                }
                break;
            }
            other => {
                return Err(HubError::Io(format!(
                    "unexpected LDAP Search response tag 0x{other:02x}"
                )));
            }
        }
    }
    Ok(entries)
}

async fn ldap_unbind<S: AsyncWrite + Unpin>(
    stream: &mut S,
    msg_id_counter: &mut i64,
) -> Result<(), HubError> {
    let id = *msg_id_counter;
    *msg_id_counter += 1;
    let id_ber = ber_encode_int(id);
    let unbind = ber_encode_tlv(TAG_UNBIND_REQUEST, &[]);
    let msg = ber_encode_sequence(&[&id_ber, &unbind]);
    write_all_timeout(stream, &msg).await
}

async fn write_all_timeout<S: AsyncWrite + Unpin>(
    stream: &mut S,
    bytes: &[u8],
) -> Result<(), HubError> {
    timeout(LDAP_IO_TIMEOUT, stream.write_all(bytes))
        .await
        .map_err(|_| HubError::Io("LDAP write timed out".to_owned()))?
        .map_err(|err| HubError::Io(format!("LDAP write failed: {err}")))?;
    timeout(LDAP_IO_TIMEOUT, stream.flush())
        .await
        .map_err(|_| HubError::Io("LDAP flush timed out".to_owned()))?
        .map_err(|err| HubError::Io(format!("LDAP flush failed: {err}")))
}

async fn read_ber_message<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Vec<u8>, HubError> {
    let mut prefix = [0_u8; 2];
    timeout(LDAP_IO_TIMEOUT, reader.read_exact(&mut prefix))
        .await
        .map_err(|_| HubError::Io("LDAP read timed out".to_owned()))?
        .map_err(|err| HubError::Io(format!("LDAP read header failed: {err}")))?;

    if prefix[0] != TAG_SEQUENCE {
        return Err(HubError::Io(format!(
            "expected LDAP SEQUENCE tag 0x30, got 0x{:02x}",
            prefix[0]
        )));
    }

    let mut header = vec![prefix[0], prefix[1]];
    let body_len = if (prefix[1] & 0x80) == 0 {
        usize::from(prefix[1])
    } else {
        let num_octets = usize::from(prefix[1] & 0x7F);
        if num_octets == 0 || num_octets > 4 {
            return Err(HubError::Io(
                "invalid BER length in LDAP message".to_owned(),
            ));
        }
        let mut len_bytes = vec![0_u8; num_octets];
        timeout(LDAP_IO_TIMEOUT, reader.read_exact(&mut len_bytes))
            .await
            .map_err(|_| HubError::Io("LDAP read length timed out".to_owned()))?
            .map_err(|err| HubError::Io(format!("LDAP read length failed: {err}")))?;
        header.extend_from_slice(&len_bytes);
        let mut computed = 0_usize;
        for &b in &len_bytes {
            computed = (computed << 8) | usize::from(b);
        }
        computed
    };

    if header.len().saturating_add(body_len) > MAX_LDAP_MESSAGE_BYTES {
        return Err(HubError::Io(format!(
            "LDAP BER message exceeds maximum size of {MAX_LDAP_MESSAGE_BYTES} bytes"
        )));
    }

    let mut full = Vec::with_capacity(header.len() + body_len);
    full.extend_from_slice(&header);
    full.resize(header.len() + body_len, 0);
    timeout(
        LDAP_IO_TIMEOUT,
        reader.read_exact(&mut full[header.len()..]),
    )
    .await
    .map_err(|_| HubError::Io("LDAP read body timed out".to_owned()))?
    .map_err(|err| HubError::Io(format!("LDAP read body failed: {err}")))?;
    Ok(full)
}

fn parse_ldap_message(raw: &[u8]) -> Result<(i64, u8, &[u8]), HubError> {
    let mut outer = raw;
    let seq_body = ber_read_tlv_expected(&mut outer, TAG_SEQUENCE)?;
    let mut cursor = seq_body;
    let id_bytes = ber_read_tlv_expected(&mut cursor, TAG_INTEGER)?;
    let msg_id = ber_decode_int(id_bytes)?;
    let (op_tag, op_body) = ber_read_any_tlv(&mut cursor)?;
    Ok((msg_id, op_tag, op_body))
}

fn parse_ldap_result_code(op_body: &[u8]) -> Result<i64, HubError> {
    let mut cursor = op_body;
    let code_bytes = ber_read_tlv_expected(&mut cursor, TAG_ENUMERATED)?;
    ber_decode_int(code_bytes)
}

fn parse_search_result_entry(op_body: &[u8]) -> Result<LdapEntry, HubError> {
    let mut cursor = op_body;
    let dn_bytes = ber_read_tlv_expected(&mut cursor, TAG_OCTET_STRING)?;
    let dn = String::from_utf8(dn_bytes.to_vec())
        .map_err(|_| HubError::Io("non-UTF-8 DN in LDAP SearchResultEntry".to_owned()))?;
    let attrs_seq = ber_read_tlv_expected(&mut cursor, TAG_SEQUENCE)?;

    let mut attributes = Vec::new();
    let mut attr_cursor = attrs_seq;
    while !attr_cursor.is_empty() {
        let partial = ber_read_tlv_expected(&mut attr_cursor, TAG_SEQUENCE)?;
        let mut p_cursor = partial;
        let attr_type_bytes = ber_read_tlv_expected(&mut p_cursor, TAG_OCTET_STRING)?;
        let attr_type = String::from_utf8(attr_type_bytes.to_vec())
            .map_err(|_| HubError::Io("non-UTF-8 attribute name in LDAP entry".to_owned()))?;
        let vals_set = ber_read_tlv_expected(&mut p_cursor, TAG_SET)?;

        let mut vals = Vec::new();
        let mut v_cursor = vals_set;
        while !v_cursor.is_empty() {
            let v_bytes = ber_read_tlv_expected(&mut v_cursor, TAG_OCTET_STRING)?;
            if let Ok(v_str) = String::from_utf8(v_bytes.to_vec()) {
                vals.push(v_str);
            }
        }
        attributes.push((attr_type, vals));
    }

    Ok(LdapEntry { dn, attributes })
}

/// Parses an RFC 4515 LDAP search filter string into BER wire bytes.
fn encode_rfc4515_filter(filter: &str) -> Result<Vec<u8>, HubError> {
    let trimmed = filter.trim();
    let (ber, rest) = parse_filter_node(trimmed)?;
    if !rest.trim().is_empty() {
        return Err(HubError::InvalidInput(
            "trailing characters in LDAP search filter".to_owned(),
        ));
    }
    Ok(ber)
}

fn parse_filter_node(input: &str) -> Result<(Vec<u8>, &str), HubError> {
    let s = input.trim_start();
    let Some(inner) = s.strip_prefix('(') else {
        return Err(HubError::InvalidInput(
            "expected '(' starting LDAP filter".to_owned(),
        ));
    };
    if let Some(mut rest) = inner.strip_prefix('&') {
        let mut children = Vec::new();
        while !rest.trim_start().starts_with(')') {
            let (child, next) = parse_filter_node(rest)?;
            children.extend_from_slice(&child);
            rest = next;
        }
        let after = rest
            .trim_start()
            .strip_prefix(')')
            .ok_or_else(|| HubError::InvalidInput("unclosed '&' LDAP filter".to_owned()))?;
        return Ok((ber_encode_tlv(0xA0, &children), after));
    }
    if let Some(mut rest) = inner.strip_prefix('|') {
        let mut children = Vec::new();
        while !rest.trim_start().starts_with(')') {
            let (child, next) = parse_filter_node(rest)?;
            children.extend_from_slice(&child);
            rest = next;
        }
        let after = rest
            .trim_start()
            .strip_prefix(')')
            .ok_or_else(|| HubError::InvalidInput("unclosed '|' LDAP filter".to_owned()))?;
        return Ok((ber_encode_tlv(0xA1, &children), after));
    }
    if let Some(rest) = inner.strip_prefix('!') {
        let (child, next) = parse_filter_node(rest)?;
        let after = next
            .trim_start()
            .strip_prefix(')')
            .ok_or_else(|| HubError::InvalidInput("unclosed '!' LDAP filter".to_owned()))?;
        return Ok((ber_encode_tlv(0xA2, &child), after));
    }

    let Some(close_idx) = inner.find(')') else {
        return Err(HubError::InvalidInput(
            "unclosed LDAP filter assertion".to_owned(),
        ));
    };
    let expr = &inner[..close_idx];
    let after = &inner[close_idx + 1..];
    let Some((attr, raw_val)) = expr.split_once('=') else {
        return Err(HubError::InvalidInput(format!(
            "invalid LDAP filter assertion `{expr}`"
        )));
    };
    let attr = attr.trim();
    if attr.is_empty() {
        return Err(HubError::InvalidInput(
            "empty attribute name in LDAP filter".to_owned(),
        ));
    }
    if raw_val == "*" {
        return Ok((ber_encode_tlv(0x87, attr.as_bytes()), after));
    }
    let val_bytes = unescape_rfc4515_value(raw_val)?;
    let mut eq_body = ber_encode_octet_string(attr.as_bytes());
    eq_body.extend_from_slice(&ber_encode_octet_string(&val_bytes));
    Ok((ber_encode_tlv(0xA3, &eq_body), after))
}

fn unescape_rfc4515_value(raw: &str) -> Result<Vec<u8>, HubError> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            if i + 2 >= bytes.len() {
                return Err(HubError::InvalidInput(
                    "truncated hex escape in LDAP filter value".to_owned(),
                ));
            }
            let hex_str = std::str::from_utf8(&bytes[i + 1..i + 3]).map_err(|_| {
                HubError::InvalidInput("invalid UTF-8 in LDAP filter hex escape".to_owned())
            })?;
            let val = u8::from_str_radix(hex_str, 16).map_err(|_| {
                HubError::InvalidInput("invalid hex escape in LDAP filter value".to_owned())
            })?;
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Ok(out)
}

fn ber_encode_tlv(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len() + 6);
    out.push(tag);
    if value.len() < 128 {
        if let Ok(len_u8) = u8::try_from(value.len()) {
            out.push(len_u8);
        }
    } else {
        let len_bytes = (value.len() as u64).to_be_bytes();
        let first_non_zero = len_bytes
            .iter()
            .position(|&b| b != 0)
            .unwrap_or(len_bytes.len() - 1);
        let slice = &len_bytes[first_non_zero..];
        if let Ok(n) = u8::try_from(slice.len()) {
            out.push(0x80 | n);
        }
        out.extend_from_slice(slice);
    }
    out.extend_from_slice(value);
    out
}

fn ber_encode_int(val: i64) -> Vec<u8> {
    ber_encode_tlv(TAG_INTEGER, &encode_ber_signed_bytes(val))
}

fn ber_encode_enum(val: i64) -> Vec<u8> {
    ber_encode_tlv(TAG_ENUMERATED, &encode_ber_signed_bytes(val))
}

fn ber_encode_bool(val: bool) -> Vec<u8> {
    ber_encode_tlv(TAG_BOOLEAN, &[if val { 0xFF } else { 0x00 }])
}

fn ber_encode_octet_string(bytes: &[u8]) -> Vec<u8> {
    ber_encode_tlv(TAG_OCTET_STRING, bytes)
}

fn ber_encode_sequence(parts: &[&[u8]]) -> Vec<u8> {
    let total: usize = parts.iter().map(|p| p.len()).sum();
    let mut body = Vec::with_capacity(total);
    for p in parts {
        body.extend_from_slice(p);
    }
    ber_encode_tlv(TAG_SEQUENCE, &body)
}

fn encode_ber_signed_bytes(val: i64) -> Vec<u8> {
    let be = val.to_be_bytes();
    let mut start = 0_usize;
    while start + 1 < be.len() {
        let curr = be[start];
        let next = be[start + 1];
        if (curr == 0x00 && (next & 0x80) == 0) || (curr == 0xFF && (next & 0x80) != 0) {
            start += 1;
        } else {
            break;
        }
    }
    be[start..].to_vec()
}

fn ber_decode_int(bytes: &[u8]) -> Result<i64, HubError> {
    if bytes.is_empty() || bytes.len() > 8 {
        return Err(HubError::Io("invalid BER integer length".to_owned()));
    }
    let mut acc: i64 = if (bytes[0] & 0x80) != 0 { -1 } else { 0 };
    for &b in bytes {
        acc = (acc << 8) | i64::from(b);
    }
    Ok(acc)
}

fn ber_read_tlv_expected<'a>(
    cursor: &mut &'a [u8],
    expected_tag: u8,
) -> Result<&'a [u8], HubError> {
    let (tag, val) = ber_read_any_tlv(cursor)?;
    if tag != expected_tag {
        return Err(HubError::Io(format!(
            "unexpected BER tag 0x{tag:02x}, expected 0x{expected_tag:02x}"
        )));
    }
    Ok(val)
}

fn ber_read_any_tlv<'a>(cursor: &mut &'a [u8]) -> Result<(u8, &'a [u8]), HubError> {
    let Some((&tag, rest)) = cursor.split_first() else {
        return Err(HubError::Io("truncated BER TLV header".to_owned()));
    };
    let Some((&first_len, mut after_len)) = rest.split_first() else {
        return Err(HubError::Io("truncated BER TLV length".to_owned()));
    };
    let len = if (first_len & 0x80) == 0 {
        usize::from(first_len)
    } else {
        let num_octets = usize::from(first_len & 0x7F);
        if num_octets == 0 || num_octets > 4 || after_len.len() < num_octets {
            return Err(HubError::Io("invalid BER TLV length octets".to_owned()));
        }
        let (len_bytes, tail) = after_len.split_at(num_octets);
        let mut computed = 0_usize;
        for &b in len_bytes {
            computed = (computed << 8) | usize::from(b);
        }
        after_len = tail;
        computed
    };
    if after_len.len() < len {
        return Err(HubError::Io("truncated BER TLV value".to_owned()));
    }
    let (val, remaining) = after_len.split_at(len);
    *cursor = remaining;
    Ok((tag, val))
}
