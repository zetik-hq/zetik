//! PostgreSQL 17+ persistence for internal Hub CA, Enrollment Tokens, renewal, revocation, and BYO-CA.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use tokio_postgres::{Client, Row, Transaction};
use zetik_crypto::{SymmetricKey, compute_sha256, decrypt_aead, encrypt_aead};

use zetik_edge::LicensePort as _;

use crate::config::HubConfig;
use crate::error::HubError;
use crate::license::count_enrolled_sites;
use crate::migrations::format_unix_secs_rfc3339;
use crate::pki::{
    AddByoCaRequest, ByoCaAnchorRecord, CaSigner, EncryptedEd25519CaSigner, EnrollEdgeRequest,
    EnrollEdgeResponse, GeneratedEdgeLeaf, HUB_SERVER_KEY_AAD, HubCaInfo, IssuedEnrollmentToken,
    MAX_ENROLLMENT_TOKEN_TTL_SECS, MintEnrollmentTokenRequest, PkiRuntimeState,
    RenewCertificateResponse, RevokeEdgeNodeRequest, RevokedNodeRecord, build_ca_params,
    build_webpki_client_verifier, generate_hub_ca_and_server_certs, issue_edge_client_leaf,
    parse_single_cert_pem,
};
use crate::store::{
    AuthenticatedPrincipal, HubStore, append_audit_in_tx, encode_hex, generate_id,
    generate_random_bytes, map_pg_err,
};

/// Singleton identifier for the internal Hub CA row in `hub_pki_ca`.
const INTERNAL_CA_ID: &str = "internal_ca_v1";

/// Default Common Name for the internal Hub root CA.
const INTERNAL_CA_COMMON_NAME: &str = "Zetik Hub Internal Root CA";

/// Advisory lock key serializing internal Hub CA bootstrap across concurrent instances.
///
/// Derived from ASCII `ZTKHPKI1` (`0x5A54_4B48_504B_4931`).
const PKI_INIT_ADVISORY_LOCK_KEY: i64 = 0x5A54_4B48_504B_4931;
/// Serializes the licensed site-cap check of concurrent Edge enrollments.
const SITE_CAP_ADVISORY_LOCK_KEY: i64 = 0x5A54_4B48_5343_4131;

/// Initializes or reloads the encrypted Hub internal CA, BYO-CA trust anchors, and denylist.
pub(crate) async fn initialize_pki_state(
    client: &mut Client,
    config: &HubConfig,
) -> Result<Arc<RwLock<PkiRuntimeState>>, HubError> {
    let master_key_bytes = config.ca_master_key.ok_or_else(|| {
        HubError::InvalidInput("ca_master_key is required to initialize Hub PKI".to_owned())
    })?;
    let master_key = SymmetricKey::from_bytes(master_key_bytes);

    let tx = client
        .transaction()
        .await
        .map_err(|err| HubError::Database(format!("begin pki init tx: {err}")))?;

    tx.execute(
        "SELECT pg_advisory_xact_lock($1)",
        &[&PKI_INIT_ADVISORY_LOCK_KEY],
    )
    .await
    .map_err(|err| HubError::Database(format!("acquire pki init advisory lock: {err}")))?;

    let existing = tx
        .query_opt(
            "SELECT id, common_name, algorithm, ca_cert_pem, ca_cert_der, ca_fingerprint_sha256,
                    ca_key_nonce, ca_key_ciphertext, server_cert_der, server_key_nonce,
                    server_key_ciphertext, created_at
             FROM hub_pki_ca
             WHERE id = $1",
            &[&INTERNAL_CA_ID],
        )
        .await
        .map_err(map_pg_err)?;

    let loaded = if let Some(row) = existing {
        load_existing_ca_row(&row, &master_key)?
    } else {
        bootstrap_new_ca_in_tx(&tx, &master_key).await?
    };

    let byo_rows = tx
        .query(
            "SELECT cert_der FROM byo_ca_anchors WHERE enabled = TRUE ORDER BY created_at, id",
            &[],
        )
        .await
        .map_err(map_pg_err)?;
    let byo_ca_ders: Vec<Vec<u8>> = byo_rows.into_iter().map(|r| r.get(0)).collect();

    let revoked_rows = tx
        .query("SELECT edge_node_id FROM revoked_nodes", &[])
        .await
        .map_err(map_pg_err)?;
    let revoked_nodes: BTreeSet<String> = revoked_rows.into_iter().map(|r| r.get(0)).collect();

    tx.commit()
        .await
        .map_err(|err| HubError::Database(format!("commit pki init tx: {err}")))?;

    let webpki_verifier = build_webpki_client_verifier(&loaded.ca_cert_der, &byo_ca_ders)?;
    let runtime = PkiRuntimeState {
        ca_info: loaded.ca_info,
        ca_cert_der: loaded.ca_cert_der,
        ca_params: loaded.ca_params,
        ca_signer: loaded.ca_signer,
        server_cert_der: loaded.server_cert_der,
        server_key_pkcs8_der: loaded.server_key_pkcs8_der,
        byo_ca_ders,
        revoked_nodes,
        webpki_verifier,
    };
    Ok(Arc::new(RwLock::new(runtime)))
}

struct LoadedCaMaterial {
    ca_info: HubCaInfo,
    ca_cert_der: Vec<u8>,
    ca_params: rcgen::CertificateParams,
    ca_signer: Arc<dyn CaSigner>,
    server_cert_der: Vec<u8>,
    server_key_pkcs8_der: Vec<u8>,
}

fn load_existing_ca_row(
    row: &Row,
    master_key: &SymmetricKey,
) -> Result<LoadedCaMaterial, HubError> {
    let id: String = row.get(0);
    let common_name: String = row.get(1);
    let algorithm: String = row.get(2);
    let ca_cert_pem: String = row.get(3);
    let ca_cert_der: Vec<u8> = row.get(4);
    let ca_fingerprint_sha256: String = row.get(5);
    let ca_key_nonce_vec: Vec<u8> = row.get(6);
    let ca_key_ciphertext: Vec<u8> = row.get(7);
    let server_cert_der: Vec<u8> = row.get(8);
    let server_key_nonce_vec: Vec<u8> = row.get(9);
    let server_key_ciphertext: Vec<u8> = row.get(10);
    let created_at: String = row.get(11);

    let ca_nonce: [u8; 12] = ca_key_nonce_vec
        .try_into()
        .map_err(|_| HubError::Internal("stored CA key nonce length invalid".to_owned()))?;
    let signer = EncryptedEd25519CaSigner::from_encrypted(master_key, ca_nonce, ca_key_ciphertext)?;
    let ca_signer: Arc<dyn CaSigner> = Arc::new(signer);

    let srv_nonce: [u8; 12] = server_key_nonce_vec
        .try_into()
        .map_err(|_| HubError::Internal("stored server key nonce length invalid".to_owned()))?;
    let server_key_pkcs8_der = decrypt_aead(
        master_key,
        &srv_nonce,
        HUB_SERVER_KEY_AAD,
        &server_key_ciphertext,
    )
    .map_err(|err| HubError::Internal(format!("decrypt Hub server key: {err}")))?;

    let ca_params = build_ca_params(&common_name);
    Ok(LoadedCaMaterial {
        ca_info: HubCaInfo {
            id,
            common_name,
            algorithm,
            ca_cert_pem,
            ca_fingerprint_sha256,
            created_at,
        },
        ca_cert_der,
        ca_params,
        ca_signer,
        server_cert_der,
        server_key_pkcs8_der,
    })
}

async fn bootstrap_new_ca_in_tx(
    tx: &Transaction<'_>,
    master_key: &SymmetricKey,
) -> Result<LoadedCaMaterial, HubError> {
    let now_unix = wall_unix_secs();
    let now = format_unix_secs_rfc3339(now_unix);
    let signer = EncryptedEd25519CaSigner::generate(master_key)?;
    let ca_signer: Arc<dyn CaSigner> = Arc::new(signer);
    let bundle = generate_hub_ca_and_server_certs(INTERNAL_CA_COMMON_NAME, &ca_signer, now_unix)?;

    let (ca_nonce, ca_ciphertext) = ca_signer
        .encrypted_pkcs8_at_rest()
        .ok_or_else(|| HubError::Internal("software CA signer missing encrypted key".to_owned()))?;
    let srv_nonce = generate_random_bytes::<12>()?;
    let srv_ciphertext = encrypt_aead(
        master_key,
        &srv_nonce,
        HUB_SERVER_KEY_AAD,
        &bundle.server_key_pkcs8_der,
    )
    .map_err(|err| HubError::Internal(format!("encrypt Hub server key: {err}")))?;

    let ca_nonce_slice: &[u8] = ca_nonce;
    let srv_nonce_slice: &[u8] = &srv_nonce;
    let algo = ca_signer.algorithm_name();

    tx.execute(
        "INSERT INTO hub_pki_ca (
            id, common_name, algorithm, ca_cert_pem, ca_cert_der, ca_fingerprint_sha256,
            ca_key_nonce, ca_key_ciphertext, server_cert_pem, server_cert_der,
            server_key_nonce, server_key_ciphertext, created_at, updated_at
         ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $13)",
        &[
            &INTERNAL_CA_ID,
            &INTERNAL_CA_COMMON_NAME,
            &algo,
            &bundle.ca_cert_pem,
            &bundle.ca_cert_der,
            &bundle.ca_fingerprint_sha256,
            &ca_nonce_slice,
            &ca_ciphertext,
            &bundle.server_cert_pem,
            &bundle.server_cert_der,
            &srv_nonce_slice,
            &srv_ciphertext,
            &now,
        ],
    )
    .await
    .map_err(map_pg_err)?;

    Ok(LoadedCaMaterial {
        ca_info: HubCaInfo {
            id: INTERNAL_CA_ID.to_owned(),
            common_name: INTERNAL_CA_COMMON_NAME.to_owned(),
            algorithm: algo.to_owned(),
            ca_cert_pem: bundle.ca_cert_pem,
            ca_fingerprint_sha256: bundle.ca_fingerprint_sha256,
            created_at: now,
        },
        ca_cert_der: bundle.ca_cert_der,
        ca_params: bundle.ca_params,
        ca_signer,
        server_cert_der: bundle.server_cert_der,
        server_key_pkcs8_der: bundle.server_key_pkcs8_der,
    })
}

async fn insert_edge_cert_in_tx(
    tx: &Transaction<'_>,
    edge_node_id: &str,
    leaf: &GeneratedEdgeLeaf,
    now_rfc3339: &str,
) -> Result<(), HubError> {
    let cert_id = generate_id("crt")?;
    let not_after_unix_i64 = i64::try_from(leaf.not_after_unix)
        .map_err(|_| HubError::Internal("not_after timestamp exceeds i64".to_owned()))?;
    tx.execute(
        "INSERT INTO edge_certificates (
            id, edge_node_id, serial_hex, fingerprint_sha256, cert_pem,
            not_before, not_after, not_after_unix, issuer_kind, status, created_at
         ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'HUB_CA', 'ACTIVE', $9)",
        &[
            &cert_id,
            &edge_node_id,
            &leaf.serial_hex,
            &leaf.fingerprint_sha256,
            &leaf.cert_pem,
            &leaf.not_before,
            &leaf.not_after,
            &not_after_unix_i64,
            &now_rfc3339,
        ],
    )
    .await
    .map_err(map_pg_err)?;
    Ok(())
}

fn wall_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_u64, |d| d.as_secs())
}

async fn lock_and_validate_enrollment_token(
    tx: &Transaction<'_>,
    token_hash_slice: &[u8],
    now_unix: u64,
) -> Result<(String, String, String, Option<String>), HubError> {
    let row = tx
        .query_opt(
            "SELECT id, tenant_id, site_id, line_id, expires_at_unix, consumed_at
             FROM enrollment_tokens
             WHERE token_hash = $1
             FOR UPDATE",
            &[&token_hash_slice],
        )
        .await
        .map_err(map_pg_err)?
        .ok_or_else(|| HubError::Unauthorized("invalid enrollment token".to_owned()))?;

    let token_id: String = row.get(0);
    let tenant_id: String = row.get(1);
    let site_id: String = row.get(2);
    let line_id: Option<String> = row.get(3);
    let expires_at_unix: i64 = row.get(4);
    let consumed_at: Option<String> = row.get(5);

    if consumed_at.is_some() {
        return Err(HubError::Unauthorized(
            "enrollment token has already been consumed".to_owned(),
        ));
    }
    let now_unix_i64 = i64::try_from(now_unix)
        .map_err(|_| HubError::Internal("clock timestamp exceeds i64".to_owned()))?;
    if expires_at_unix <= now_unix_i64 {
        return Err(HubError::Unauthorized(
            "enrollment token has expired".to_owned(),
        ));
    }
    Ok((token_id, tenant_id, site_id, line_id))
}

impl HubStore {
    /// Advances the logical PKI clock offset by `delta_secs` seconds for deterministic testing.
    pub fn advance_clock_secs(&self, delta_secs: i64) {
        self.clock_offset_secs
            .fetch_add(delta_secs, Ordering::SeqCst);
    }

    /// Freezes the logical clock at the current wall time for deterministic testing.
    ///
    /// After this call the logical clock moves only through [`Self::advance_clock_secs`],
    /// so a test can step across a deadline without racing real elapsed time.
    /// Calling it again keeps the first frozen base.
    pub fn freeze_clock(&self) {
        let _ = self.frozen_clock_base_secs.compare_exchange(
            0,
            wall_unix_secs(),
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
    }

    /// Returns the current logical Unix timestamp in seconds.
    #[must_use]
    pub fn current_unix_secs(&self) -> u64 {
        let frozen = self.frozen_clock_base_secs.load(Ordering::SeqCst);
        let base = if frozen == 0 {
            wall_unix_secs()
        } else {
            frozen
        };
        let offset = self.clock_offset_secs.load(Ordering::SeqCst);
        if offset >= 0 {
            base.saturating_add(offset.unsigned_abs())
        } else {
            base.saturating_sub(offset.unsigned_abs())
        }
    }

    /// Returns the public metadata and PEM certificate of the internal Hub CA.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Internal`] if the PKI runtime lock is poisoned.
    pub fn get_hub_ca_info(&self) -> Result<HubCaInfo, HubError> {
        let guard = self
            .pki_state
            .read()
            .map_err(|_| HubError::Internal("PKI runtime state lock poisoned".to_owned()))?;
        Ok(guard.ca_info.clone())
    }

    /// Returns whether `edge_node_id` is currently present in the immediate revocation denylist.
    #[must_use]
    pub fn is_edge_node_revoked(&self, edge_node_id: &str) -> bool {
        self.pki_state
            .read()
            .is_ok_and(|guard| guard.revoked_nodes.contains(edge_node_id))
    }

    /// Mints a short-TTL single-use enrollment token scoped to a tenant, site, and optional line.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for an invalid TTL or mismatched hierarchy scope,
    /// [`HubError::NotFound`] if the site or line does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn mint_enrollment_token(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &MintEnrollmentTokenRequest,
    ) -> Result<IssuedEnrollmentToken, HubError> {
        let ttl_secs = req
            .ttl_secs
            .unwrap_or(self.default_enrollment_token_ttl_secs);
        if ttl_secs == 0 || ttl_secs > MAX_ENROLLMENT_TOKEN_TTL_SECS {
            return Err(HubError::InvalidInput(format!(
                "enrollment token ttl_secs must be in 1..={MAX_ENROLLMENT_TOKEN_TTL_SECS}"
            )));
        }

        let site = self.get_site(&req.site_id).await?;
        if site.tenant_id != req.tenant_id {
            return Err(HubError::InvalidInput(format!(
                "site `{}` does not belong to tenant `{}`",
                req.site_id, req.tenant_id
            )));
        }
        if let Some(ref line_id) = req.line_id {
            let line = self.get_line(line_id).await?;
            if line.site_id != req.site_id || line.tenant_id != req.tenant_id {
                return Err(HubError::InvalidInput(format!(
                    "line `{line_id}` does not belong to site `{}`",
                    req.site_id
                )));
            }
        }

        let raw_bytes = generate_random_bytes::<32>()?;
        let raw_token = format!("zenr_{}", encode_hex(&raw_bytes));
        let token_hash = compute_sha256(raw_token.as_bytes());
        let token_hash_slice: &[u8] = &token_hash;

        let id = generate_id("enr")?;
        let now_unix = self.current_unix_secs();
        let expires_unix = now_unix.saturating_add(ttl_secs);
        let expires_unix_i64 = i64::try_from(expires_unix)
            .map_err(|_| HubError::Internal("expiration timestamp exceeds i64".to_owned()))?;
        let created_at = format_unix_secs_rfc3339(now_unix);
        let expires_at = format_unix_secs_rfc3339(expires_unix);

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin mint_enrollment_token tx: {err}")))?;

        tx.execute(
            "INSERT INTO enrollment_tokens (
                id, tenant_id, site_id, line_id, token_hash, created_by,
                created_at, expires_at, expires_at_unix, consumed_at, consumed_by_edge_node_id
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, NULL, NULL)",
            &[
                &id,
                &req.tenant_id,
                &req.site_id,
                &req.line_id,
                &token_hash_slice,
                &actor.user_id,
                &created_at,
                &expires_at,
                &expires_unix_i64,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        let payload = serde_json::json!({
            "enrollment_token_id": id,
            "tenant_id": req.tenant_id,
            "site_id": req.site_id,
            "line_id": req.line_id,
            "expires_at": expires_at,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "ENROLLMENT_TOKEN_MINTED",
            &actor.user_id,
            if actor.is_break_glass {
                "BREAK_GLASS"
            } else {
                "USER"
            },
            &payload,
            Some(&req.tenant_id),
            Some(&req.site_id),
            req.line_id.as_deref(),
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit mint_enrollment_token tx: {err}")))?;

        Ok(IssuedEnrollmentToken {
            id,
            token: raw_token,
            tenant_id: req.tenant_id.clone(),
            site_id: req.site_id.clone(),
            line_id: req.line_id.clone(),
            expires_at,
            created_at,
        })
    }

    /// Redeems a single-use enrollment token, registers the Edge node, and issues its mTLS cert.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for empty hostname or token,
    /// [`HubError::Unauthorized`] if the token is unknown, expired, or already consumed,
    /// [`HubError::Tls`] if certificate issuance fails, or [`HubError::Database`] on PG failure.
    pub async fn redeem_enrollment_token(
        &self,
        req: &EnrollEdgeRequest,
    ) -> Result<EnrollEdgeResponse, HubError> {
        let raw_token = req.enrollment_token.trim();
        let hostname = req.hostname.trim();
        if raw_token.is_empty() || hostname.is_empty() {
            return Err(HubError::InvalidInput(
                "enrollment_token and hostname must not be empty".to_owned(),
            ));
        }
        let display_name = if req.display_name.trim().is_empty() {
            hostname
        } else {
            req.display_name.trim()
        };

        let token_hash = compute_sha256(raw_token.as_bytes());
        let token_hash_slice: &[u8] = &token_hash;
        let now_unix = self.current_unix_secs();
        let wall_unix = wall_unix_secs();
        let now_rfc3339 = format_unix_secs_rfc3339(now_unix);

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin redeem_enrollment tx: {err}")))?;

        let (token_id, tenant_id, site_id, line_id) =
            lock_and_validate_enrollment_token(&tx, token_hash_slice, now_unix).await?;
        self.enforce_site_cap(&tx, &site_id).await?;

        let edge_node_id = generate_id("edg")?;
        let (leaf, ca_cert_pem) = self.issue_leaf_from_state(&edge_node_id, wall_unix, now_unix)?;

        tx.execute(
            "INSERT INTO edge_nodes (
                id, tenant_id, site_id, line_id, hostname, display_name, status,
                cert_fingerprint_sha256, last_seen_at, created_at, updated_at
             ) VALUES ($1, $2, $3, $4, $5, $6, 'ACTIVE', $7, $8, $8, $8)",
            &[
                &edge_node_id,
                &tenant_id,
                &site_id,
                &line_id,
                &hostname,
                &display_name,
                &leaf.fingerprint_sha256,
                &now_rfc3339,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        tx.execute(
            "UPDATE enrollment_tokens
             SET consumed_at = $2, consumed_by_edge_node_id = $3
             WHERE id = $1",
            &[&token_id, &now_rfc3339, &edge_node_id],
        )
        .await
        .map_err(map_pg_err)?;

        insert_edge_cert_in_tx(&tx, &edge_node_id, &leaf, &now_rfc3339).await?;

        let payload = serde_json::json!({
            "edge_node_id": edge_node_id,
            "enrollment_token_id": token_id,
            "cert_fingerprint_sha256": leaf.fingerprint_sha256,
            "hostname": hostname,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "EDGE_NODE_ENROLLED",
            &edge_node_id,
            "EDGE_NODE",
            &payload,
            Some(&tenant_id),
            Some(&site_id),
            line_id.as_deref(),
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit redeem_enrollment tx: {err}")))?;

        Ok(EnrollEdgeResponse {
            edge_node_id,
            tenant_id,
            site_id,
            line_id,
            cert_fingerprint_sha256: leaf.fingerprint_sha256,
            cert_pem: leaf.cert_pem,
            private_key_pem: leaf.private_key_pem,
            ca_cert_pem,
            not_before: leaf.not_before,
            not_after: leaf.not_after,
        })
    }

    /// Refuses an enrollment that would add a site beyond the licensed cap.
    ///
    /// A node joining a site that already has an active Edge node always passes. A
    /// new site needs a non-expired Enterprise license with room under `max_sites`.
    /// No check runs when the Hub has no license runtime attached.
    async fn enforce_site_cap(
        &self,
        tx: &tokio_postgres::Transaction<'_>,
        site_id: &str,
    ) -> Result<(), HubError> {
        let Some(license) = self.license.as_ref() else {
            return Ok(());
        };
        tx.execute(
            "SELECT pg_advisory_xact_lock($1)",
            &[&SITE_CAP_ADVISORY_LOCK_KEY],
        )
        .await
        .map_err(map_pg_err)?;
        let known: bool = tx
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM edge_nodes WHERE site_id = $1 AND status = 'ACTIVE')",
                &[&site_id],
            )
            .await
            .map_err(map_pg_err)?
            .get(0);
        if known {
            return Ok(());
        }
        let enrolled = count_enrolled_sites(tx).await?;
        if license.allows_new_site(enrolled) {
            return Ok(());
        }
        let provider = license.provider();
        Err(HubError::Forbidden(format!(
            "license refuses a new Edge site: status `{}`, {enrolled} of {} licensed sites enrolled",
            provider.status().as_str(),
            provider.max_sites().unwrap_or(0),
        )))
    }

    /// Automatically renews an active Edge node's mTLS client certificate before expiry.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Forbidden`] if `edge_node_id` is revoked, [`HubError::NotFound`]
    /// if the node does not exist, [`HubError::Conflict`] if the current certificate is not
    /// yet inside the renewal window and `force` is `false`, or [`HubError::Database`] on PG failure.
    pub async fn renew_edge_certificate(
        &self,
        edge_node_id: &str,
        force: bool,
    ) -> Result<RenewCertificateResponse, HubError> {
        if self.is_edge_node_revoked(edge_node_id) {
            return Err(HubError::Forbidden(format!(
                "edge node `{edge_node_id}` is revoked"
            )));
        }

        let now_unix = self.current_unix_secs();
        let wall_unix = wall_unix_secs();
        let now_rfc3339 = format_unix_secs_rfc3339(now_unix);

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin renew_cert tx: {err}")))?;

        let node_row = tx
            .query_opt(
                "SELECT tenant_id, site_id, line_id, status FROM edge_nodes WHERE id = $1 FOR UPDATE",
                &[&edge_node_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("edge node not found: {edge_node_id}")))?;

        let tenant_id: String = node_row.get(0);
        let site_id: String = node_row.get(1);
        let line_id: Option<String> = node_row.get(2);
        let status: String = node_row.get(3);
        if status == "REVOKED" {
            return Err(HubError::Forbidden(format!(
                "edge node `{edge_node_id}` is revoked"
            )));
        }

        let active_cert_row = tx
            .query_opt(
                "SELECT id, not_after_unix FROM edge_certificates
                 WHERE edge_node_id = $1 AND status = 'ACTIVE'
                 ORDER BY created_at DESC LIMIT 1",
                &[&edge_node_id],
            )
            .await
            .map_err(map_pg_err)?;

        if !force && let Some(ref cert_row) = active_cert_row {
            let not_after_unix_i64: i64 = cert_row.get(1);
            let not_after_unix = u64::try_from(not_after_unix_i64).unwrap_or(0);
            let remaining_secs = not_after_unix.saturating_sub(now_unix);
            let window_secs = u64::from(self.renewal_window_days).saturating_mul(86_400);
            if remaining_secs > window_secs {
                return Err(HubError::Conflict(format!(
                    "certificate for `{edge_node_id}` is not yet within the {}-day renewal window",
                    self.renewal_window_days
                )));
            }
        }

        let (leaf, ca_cert_pem) = self.issue_leaf_from_state(edge_node_id, wall_unix, now_unix)?;

        tx.execute(
            "UPDATE edge_certificates SET status = 'SUPERSEDED'
             WHERE edge_node_id = $1 AND status = 'ACTIVE'",
            &[&edge_node_id],
        )
        .await
        .map_err(map_pg_err)?;

        insert_edge_cert_in_tx(&tx, edge_node_id, &leaf, &now_rfc3339).await?;

        tx.execute(
            "UPDATE edge_nodes
             SET cert_fingerprint_sha256 = $2, last_seen_at = $3, updated_at = $3
             WHERE id = $1",
            &[&edge_node_id, &leaf.fingerprint_sha256, &now_rfc3339],
        )
        .await
        .map_err(map_pg_err)?;

        let payload = serde_json::json!({
            "edge_node_id": edge_node_id,
            "new_cert_fingerprint_sha256": leaf.fingerprint_sha256,
            "not_after": leaf.not_after,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "EDGE_CERT_RENEWED",
            edge_node_id,
            "EDGE_NODE",
            &payload,
            Some(&tenant_id),
            Some(&site_id),
            line_id.as_deref(),
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit renew_cert tx: {err}")))?;

        Ok(RenewCertificateResponse {
            edge_node_id: edge_node_id.to_owned(),
            cert_fingerprint_sha256: leaf.fingerprint_sha256,
            cert_pem: leaf.cert_pem,
            private_key_pem: leaf.private_key_pem,
            ca_cert_pem,
            not_before: leaf.not_before,
            not_after: leaf.not_after,
        })
    }

    /// Immediately revokes an Edge node identity and adds it to the live Hub denylist.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if the Edge node does not exist, [`HubError::Conflict`]
    /// if the node is already revoked, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn revoke_edge_node(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &RevokeEdgeNodeRequest,
    ) -> Result<RevokedNodeRecord, HubError> {
        let edge_node_id = req.edge_node_id.trim();
        if edge_node_id.is_empty() {
            return Err(HubError::InvalidInput(
                "edge_node_id must not be empty".to_owned(),
            ));
        }

        let now = format_unix_secs_rfc3339(self.current_unix_secs());
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin revoke_edge_node tx: {err}")))?;

        let node_row = tx
            .query_opt(
                "SELECT tenant_id, site_id, line_id FROM edge_nodes WHERE id = $1 FOR UPDATE",
                &[&edge_node_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("edge node not found: {edge_node_id}")))?;

        let tenant_id: String = node_row.get(0);
        let site_id: String = node_row.get(1);
        let line_id: Option<String> = node_row.get(2);

        tx.execute(
            "INSERT INTO revoked_nodes (edge_node_id, reason, revoked_by, revoked_at)
             VALUES ($1, $2, $3, $4)",
            &[&edge_node_id, &req.reason, &actor.user_id, &now],
        )
        .await
        .map_err(map_pg_err)?;

        tx.execute(
            "UPDATE edge_nodes SET status = 'REVOKED', updated_at = $2 WHERE id = $1",
            &[&edge_node_id, &now],
        )
        .await
        .map_err(map_pg_err)?;

        tx.execute(
            "UPDATE edge_certificates SET status = 'REVOKED'
             WHERE edge_node_id = $1 AND status = 'ACTIVE'",
            &[&edge_node_id],
        )
        .await
        .map_err(map_pg_err)?;

        let payload = serde_json::json!({
            "edge_node_id": edge_node_id,
            "reason": req.reason,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "EDGE_NODE_REVOKED",
            &actor.user_id,
            if actor.is_break_glass {
                "BREAK_GLASS"
            } else {
                "USER"
            },
            &payload,
            Some(&tenant_id),
            Some(&site_id),
            line_id.as_deref(),
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit revoke_edge_node tx: {err}")))?;

        // Update in-memory denylist immediately so active and subsequent mTLS checks reject it.
        if let Ok(mut guard) = self.pki_state.write() {
            guard.revoked_nodes.insert(edge_node_id.to_owned());
        }
        let _ = self
            .sync_events
            .send(crate::store::HubSyncEvent::NodeRevoked {
                edge_node_id: edge_node_id.to_owned(),
            });

        Ok(RevokedNodeRecord {
            edge_node_id: edge_node_id.to_owned(),
            reason: req.reason.clone(),
            revoked_by: actor.user_id.clone(),
            revoked_at: now,
        })
    }

    /// Lists all revoked Edge nodes currently in the Hub denylist.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_revoked_nodes(&self) -> Result<Vec<RevokedNodeRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT edge_node_id, reason, revoked_by, revoked_at
                 FROM revoked_nodes
                 ORDER BY revoked_at, edge_node_id",
                &[],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows
            .into_iter()
            .map(|r| RevokedNodeRecord {
                edge_node_id: r.get(0),
                reason: r.get(1),
                revoked_by: r.get(2),
                revoked_at: r.get(3),
            })
            .collect())
    }

    /// Registers an enterprise BYO-CA trust anchor and activates it for mTLS verification.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for an empty name or malformed/oversized PEM,
    /// [`HubError::Conflict`] for a duplicate name or certificate fingerprint, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn add_byo_ca_anchor(
        &self,
        actor: &AuthenticatedPrincipal,
        req: &AddByoCaRequest,
    ) -> Result<ByoCaAnchorRecord, HubError> {
        let name = req.name.trim();
        if name.is_empty() {
            return Err(HubError::InvalidInput(
                "BYO-CA name must not be empty".to_owned(),
            ));
        }

        let cert_der = parse_single_cert_pem(&req.cert_pem)?;
        let fingerprint_sha256 = encode_hex(&compute_sha256(&cert_der));

        // Validate that rustls accepts this certificate as a trust anchor before persisting.
        {
            let guard = self
                .pki_state
                .read()
                .map_err(|_| HubError::Internal("PKI runtime state lock poisoned".to_owned()))?;
            let mut candidate = guard.byo_ca_ders.clone();
            candidate.push(cert_der.clone());
            let _ = build_webpki_client_verifier(&guard.ca_cert_der, &candidate)?;
        }

        let id = generate_id("ca")?;
        let now = format_unix_secs_rfc3339(self.current_unix_secs());

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin add_byo_ca tx: {err}")))?;

        tx.execute(
            "INSERT INTO byo_ca_anchors (
                id, name, cert_pem, cert_der, fingerprint_sha256, enabled, created_by, created_at
             ) VALUES ($1, $2, $3, $4, $5, TRUE, $6, $7)",
            &[
                &id,
                &name,
                &req.cert_pem,
                &cert_der,
                &fingerprint_sha256,
                &actor.user_id,
                &now,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        let payload = serde_json::json!({
            "byo_ca_id": id,
            "name": name,
            "fingerprint_sha256": fingerprint_sha256,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "BYO_CA_ANCHOR_ADDED",
            &actor.user_id,
            if actor.is_break_glass {
                "BREAK_GLASS"
            } else {
                "USER"
            },
            &payload,
            None,
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit add_byo_ca tx: {err}")))?;

        {
            let mut guard = self
                .pki_state
                .write()
                .map_err(|_| HubError::Internal("PKI runtime state lock poisoned".to_owned()))?;
            guard.byo_ca_ders.push(cert_der);
            guard.rebuild_verifier()?;
        }

        Ok(ByoCaAnchorRecord {
            id,
            name: name.to_owned(),
            fingerprint_sha256,
            cert_pem: req.cert_pem.clone(),
            enabled: true,
            created_by: actor.user_id.clone(),
            created_at: now,
        })
    }

    /// Lists all configured BYO-CA trust anchors.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_byo_ca_anchors(&self) -> Result<Vec<ByoCaAnchorRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, name, fingerprint_sha256, cert_pem, enabled, created_by, created_at
                 FROM byo_ca_anchors
                 ORDER BY created_at, id",
                &[],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows
            .into_iter()
            .map(|r| ByoCaAnchorRecord {
                id: r.get(0),
                name: r.get(1),
                fingerprint_sha256: r.get(2),
                cert_pem: r.get(3),
                enabled: r.get(4),
                created_by: r.get(5),
                created_at: r.get(6),
            })
            .collect())
    }

    /// Removes a BYO-CA trust anchor and immediately refreshes the mTLS trust store.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if `id` does not exist, or [`HubError::Database`]
    /// on PostgreSQL failure.
    pub async fn delete_byo_ca_anchor(
        &self,
        actor: &AuthenticatedPrincipal,
        id: &str,
    ) -> Result<(), HubError> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin delete_byo_ca tx: {err}")))?;

        let deleted = tx
            .execute("DELETE FROM byo_ca_anchors WHERE id = $1", &[&id])
            .await
            .map_err(map_pg_err)?;
        if deleted == 0 {
            return Err(HubError::NotFound(format!("BYO-CA anchor not found: {id}")));
        }

        let remaining_rows = tx
            .query(
                "SELECT cert_der FROM byo_ca_anchors WHERE enabled = TRUE ORDER BY created_at, id",
                &[],
            )
            .await
            .map_err(map_pg_err)?;
        let remaining_ders: Vec<Vec<u8>> = remaining_rows.into_iter().map(|r| r.get(0)).collect();

        let payload = serde_json::json!({ "byo_ca_id": id }).to_string();
        append_audit_in_tx(
            &tx,
            "BYO_CA_ANCHOR_REMOVED",
            &actor.user_id,
            if actor.is_break_glass {
                "BREAK_GLASS"
            } else {
                "USER"
            },
            &payload,
            None,
            None,
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit delete_byo_ca tx: {err}")))?;

        let mut guard = self
            .pki_state
            .write()
            .map_err(|_| HubError::Internal("PKI runtime state lock poisoned".to_owned()))?;
        guard.byo_ca_ders = remaining_ders;
        guard.rebuild_verifier()?;
        Ok(())
    }

    pub(crate) fn pki_runtime_state(&self) -> Arc<RwLock<PkiRuntimeState>> {
        Arc::clone(&self.pki_state)
    }

    pub(crate) fn server_tls_identity(&self) -> Result<(Vec<u8>, Vec<u8>), HubError> {
        let guard = self
            .pki_state
            .read()
            .map_err(|_| HubError::Internal("PKI runtime state lock poisoned".to_owned()))?;
        Ok((
            guard.server_cert_der.clone(),
            guard.server_key_pkcs8_der.clone(),
        ))
    }

    fn issue_leaf_from_state(
        &self,
        edge_node_id: &str,
        wall_unix: u64,
        now_unix: u64,
    ) -> Result<(GeneratedEdgeLeaf, String), HubError> {
        let guard = self
            .pki_state
            .read()
            .map_err(|_| HubError::Internal("PKI runtime state lock poisoned".to_owned()))?;
        let issued = issue_edge_client_leaf(
            &guard.ca_params,
            &guard.ca_signer,
            edge_node_id,
            self.leaf_cert_validity_days,
            wall_unix,
            now_unix,
        )?;
        Ok((issued, guard.ca_info.ca_cert_pem.clone()))
    }
}
