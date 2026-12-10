//! Internal Hub PKI, HSM-ready CA signer trait, and pure-Rust `rustls-pure` mTLS 1.3 seam.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeSet;
use std::fmt::{Debug, Formatter};
use std::io::Cursor;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyUsagePurpose, PublicKeyData, SanType, SerialNumber, SigningKey,
};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::WebPkiClientVerifier;
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName as RustlsDn,
    NamedGroup, OtherError, RootCertStore, ServerConfig, SignatureScheme,
};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_rustls::{TlsAcceptor, TlsConnector};
use zetik_crypto::{Ed25519TlsKey, SymmetricKey, compute_sha256, decrypt_aead, encrypt_aead};

use crate::error::HubError;
use crate::migrations::format_unix_secs_rfc3339;
use crate::store::{HubStore, encode_hex, generate_random_bytes};

/// Maximum accepted PEM bundle size in bytes for CA certificates (64 KiB).
pub const MAX_CA_PEM_BYTES: usize = 64 * 1024;

/// Maximum accepted single X.509 DER certificate size in bytes (16 KiB).
pub const MAX_CERT_DER_BYTES: usize = 16 * 1024;

/// Maximum allowed enrollment token lifetime in seconds (24 hours).
pub const MAX_ENROLLMENT_TOKEN_TTL_SECS: u64 = 24 * 3600;

/// Maximum HTTP request line/header size accepted on the mTLS endpoint (8 KiB).
const MAX_MTLS_HEADER_BYTES: usize = 8 * 1024;

/// Maximum HTTP request body size accepted on the mTLS endpoint (64 KiB).
const MAX_MTLS_BODY_BYTES: usize = 64 * 1024;

/// URI Subject Alternative Name prefix binding an mTLS certificate to an `edge_node_id`.
pub const EDGE_SAN_URI_PREFIX: &str = "urn:zetik:edge:";

/// AEAD associated data domain for the encrypted Hub internal CA private key.
pub(crate) const HUB_CA_KEY_AAD: &[u8] = b"zetik-hub-ca-key-v1";

/// AEAD associated data domain for the encrypted Hub mTLS server private key.
pub(crate) const HUB_SERVER_KEY_AAD: &[u8] = b"zetik-hub-server-key-v1";

/// HSM-ready abstraction for signing X.509 certificates under the Hub internal CA.
pub trait CaSigner: Send + Sync + Debug {
    /// Returns the canonical signature algorithm identifier (e.g. `"Ed25519"`).
    fn algorithm_name(&self) -> &'static str;

    /// Returns the raw 32-byte Ed25519 public verifying key of this CA signer.
    fn public_key_bytes(&self) -> [u8; 32];

    /// Signs a DER-encoded X.509 `TBSCertificate` payload.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Internal`] if the underlying signer or HSM fails.
    fn sign_tbs(&self, tbs_der: &[u8]) -> Result<Vec<u8>, HubError>;

    /// Returns the AEAD nonce and ciphertext of the encrypted PKCS#8 key for DB persistence.
    ///
    /// Hardware-backed HSM implementations return `None` because private keys never leave
    /// the security module.
    fn encrypted_pkcs8_at_rest(&self) -> Option<(&[u8; 12], &[u8])>;
}

/// Software Ed25519 CA signer storing its PKCS#8 private key encrypted at rest via `zetik-crypto`.
pub struct EncryptedEd25519CaSigner {
    key: Ed25519TlsKey,
    public_key: [u8; 32],
    encrypted_nonce: [u8; 12],
    encrypted_pkcs8: Vec<u8>,
}

impl Debug for EncryptedEd25519CaSigner {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncryptedEd25519CaSigner")
            .field("algorithm", &"Ed25519")
            .field("public_key_hex", &encode_hex(&self.public_key))
            .field("key", &"[REDACTED]")
            .field("encrypted_nonce", &"[REDACTED]")
            .field("encrypted_pkcs8", &"[REDACTED]")
            .finish()
    }
}

impl EncryptedEd25519CaSigner {
    /// Generates a fresh Ed25519 CA keypair and encrypts its PKCS#8 material with `master_key`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Internal`] if key generation or AEAD encryption fails.
    pub fn generate(master_key: &SymmetricKey) -> Result<Self, HubError> {
        let key = Ed25519TlsKey::generate()
            .map_err(|err| HubError::Internal(format!("generate Hub CA key: {err}")))?;
        let public_key = key.public_key_bytes();
        let pkcs8 = key.to_pkcs8_der();
        let nonce = generate_random_bytes::<12>()?;
        let ciphertext = encrypt_aead(master_key, &nonce, HUB_CA_KEY_AAD, pkcs8.as_bytes())
            .map_err(|err| HubError::Internal(format!("encrypt Hub CA key: {err}")))?;

        Ok(Self {
            key,
            public_key,
            encrypted_nonce: nonce,
            encrypted_pkcs8: ciphertext,
        })
    }

    /// Decrypts a persisted Ed25519 CA signer from its AEAD nonce and ciphertext.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Internal`] if AEAD authentication or PKCS#8 parsing fails.
    pub fn from_encrypted(
        master_key: &SymmetricKey,
        nonce: [u8; 12],
        ciphertext: Vec<u8>,
    ) -> Result<Self, HubError> {
        let plaintext = decrypt_aead(master_key, &nonce, HUB_CA_KEY_AAD, &ciphertext)
            .map_err(|err| HubError::Internal(format!("decrypt Hub CA key: {err}")))?;
        let key = Ed25519TlsKey::from_pkcs8_der(&plaintext)
            .map_err(|err| HubError::Internal(format!("parse decrypted Hub CA key: {err}")))?;
        let public_key = key.public_key_bytes();

        Ok(Self {
            key,
            public_key,
            encrypted_nonce: nonce,
            encrypted_pkcs8: ciphertext,
        })
    }
}

impl CaSigner for EncryptedEd25519CaSigner {
    fn algorithm_name(&self) -> &'static str {
        "Ed25519"
    }

    fn public_key_bytes(&self) -> [u8; 32] {
        self.public_key
    }

    fn sign_tbs(&self, tbs_der: &[u8]) -> Result<Vec<u8>, HubError> {
        Ok(self.key.sign_raw(tbs_der).to_vec())
    }

    fn encrypted_pkcs8_at_rest(&self) -> Option<(&[u8; 12], &[u8])> {
        Some((&self.encrypted_nonce, &self.encrypted_pkcs8))
    }
}

/// Public metadata and PEM certificate for the Hub internal Certificate Authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubCaInfo {
    /// Internal CA identifier.
    pub id: String,
    /// X.509 Common Name of the internal Hub CA.
    pub common_name: String,
    /// Signature algorithm used by the CA signer (e.g. `Ed25519`).
    pub algorithm: String,
    /// PEM-encoded internal CA root certificate.
    pub ca_cert_pem: String,
    /// Lowercase hex SHA-256 fingerprint of the CA certificate DER.
    pub ca_fingerprint_sha256: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
}

/// Request payload to mint a short-TTL single-use enrollment token for an Edge node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MintEnrollmentTokenRequest {
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Owning factory site identifier.
    pub site_id: String,
    /// Optional production line identifier within the site.
    pub line_id: Option<String>,
    /// Optional token lifetime in seconds (defaults to Hub configuration).
    pub ttl_secs: Option<u64>,
}

/// Minted single-use enrollment token with redacted `Debug` output.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuedEnrollmentToken {
    /// Unique enrollment token record identifier.
    pub id: String,
    /// Opaque single-use enrollment token secret (redacted in `Debug` output).
    pub token: String,
    /// Bound tenant identifier.
    pub tenant_id: String,
    /// Bound site identifier.
    pub site_id: String,
    /// Optional bound production line identifier.
    pub line_id: Option<String>,
    /// RFC 3339 expiration timestamp.
    pub expires_at: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
}

impl Debug for IssuedEnrollmentToken {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedEnrollmentToken")
            .field("id", &self.id)
            .field("token", &"[REDACTED]")
            .field("tenant_id", &self.tenant_id)
            .field("site_id", &self.site_id)
            .field("line_id", &self.line_id)
            .field("expires_at", &self.expires_at)
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// Request payload submitted by an Edge appliance to redeem an enrollment token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrollEdgeRequest {
    /// Single-use enrollment token minted by an administrator (redacted in `Debug` output).
    pub enrollment_token: String,
    /// Hostname reported by the enrolling Edge appliance.
    pub hostname: String,
    /// Human-readable display name for the Edge appliance.
    pub display_name: String,
}

impl Debug for EnrollEdgeRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnrollEdgeRequest")
            .field("enrollment_token", &"[REDACTED]")
            .field("hostname", &self.hostname)
            .field("display_name", &self.display_name)
            .finish()
    }
}

/// Issued Edge identity and Ed25519 mTLS client certificate bundle.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrollEdgeResponse {
    /// Newly assigned `edge_node_id` bound into the issued certificate.
    pub edge_node_id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Owning site identifier.
    pub site_id: String,
    /// Optional owning production line identifier.
    pub line_id: Option<String>,
    /// Lowercase hex SHA-256 fingerprint of the issued leaf certificate.
    pub cert_fingerprint_sha256: String,
    /// PEM-encoded Ed25519 mTLS client certificate.
    pub cert_pem: String,
    /// PEM-encoded PKCS#8 Ed25519 private key (redacted in `Debug` output).
    pub private_key_pem: String,
    /// PEM-encoded Hub internal CA certificate for verifying the Hub server.
    pub ca_cert_pem: String,
    /// RFC 3339 certificate validity start timestamp.
    pub not_before: String,
    /// RFC 3339 certificate validity end timestamp.
    pub not_after: String,
}

impl Debug for EnrollEdgeResponse {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnrollEdgeResponse")
            .field("edge_node_id", &self.edge_node_id)
            .field("tenant_id", &self.tenant_id)
            .field("site_id", &self.site_id)
            .field("line_id", &self.line_id)
            .field("cert_fingerprint_sha256", &self.cert_fingerprint_sha256)
            .field("private_key_pem", &"[REDACTED]")
            .field("not_before", &self.not_before)
            .field("not_after", &self.not_after)
            .finish_non_exhaustive()
    }
}

/// Optional request body for mTLS automatic certificate renewal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenewCertificateRequest {
    /// When `true`, forces immediate rotation even outside the default renewal window.
    #[serde(default)]
    pub force: bool,
}

/// Renewed Ed25519 mTLS client certificate bundle returned over mTLS.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenewCertificateResponse {
    /// Authenticated `edge_node_id` bound into the renewed certificate.
    pub edge_node_id: String,
    /// Lowercase hex SHA-256 fingerprint of the new leaf certificate.
    pub cert_fingerprint_sha256: String,
    /// PEM-encoded renewed Ed25519 mTLS client certificate.
    pub cert_pem: String,
    /// PEM-encoded PKCS#8 Ed25519 private key (redacted in `Debug` output).
    pub private_key_pem: String,
    /// PEM-encoded Hub internal CA certificate.
    pub ca_cert_pem: String,
    /// RFC 3339 certificate validity start timestamp.
    pub not_before: String,
    /// RFC 3339 certificate validity end timestamp.
    pub not_after: String,
}

impl Debug for RenewCertificateResponse {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenewCertificateResponse")
            .field("edge_node_id", &self.edge_node_id)
            .field("cert_fingerprint_sha256", &self.cert_fingerprint_sha256)
            .field("private_key_pem", &"[REDACTED]")
            .field("not_before", &self.not_before)
            .field("not_after", &self.not_after)
            .finish_non_exhaustive()
    }
}

/// Request payload to immediately revoke an Edge node certificate identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokeEdgeNodeRequest {
    /// Target `edge_node_id` to add to the immediate Hub revocation denylist.
    pub edge_node_id: String,
    /// Human-readable audit justification for the revocation.
    pub reason: String,
}

/// Denylist record for a revoked Edge node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokedNodeRecord {
    /// Revoked `edge_node_id`.
    pub edge_node_id: String,
    /// Recorded revocation reason.
    pub reason: String,
    /// Administrator principal identifier who performed the revocation.
    pub revoked_by: String,
    /// RFC 3339 revocation timestamp.
    pub revoked_at: String,
}

/// Request payload to register an enterprise BYO-CA trust anchor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddByoCaRequest {
    /// Unique operator-chosen label for this corporate CA trust anchor.
    pub name: String,
    /// PEM-encoded X.509 CA certificate.
    pub cert_pem: String,
}

/// Persisted enterprise BYO-CA trust anchor record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByoCaAnchorRecord {
    /// Unique BYO-CA record identifier.
    pub id: String,
    /// Unique operator-chosen CA label.
    pub name: String,
    /// Lowercase hex SHA-256 fingerprint of the CA certificate DER.
    pub fingerprint_sha256: String,
    /// PEM-encoded CA certificate.
    pub cert_pem: String,
    /// Whether this anchor is currently trusted for mTLS client verification.
    pub enabled: bool,
    /// Administrator principal identifier who added this anchor.
    pub created_by: String,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
}

/// Verified Edge identity returned by the mTLS `whoami` endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeClientIdentity {
    /// Extracted `edge_node_id` from the verified client certificate.
    pub edge_node_id: String,
    /// Lowercase hex SHA-256 fingerprint of the presented client certificate.
    pub cert_fingerprint_sha256: String,
    /// Negotiated TLS 1.3 key-exchange group (expected `"X25519MLKEM768"`).
    pub negotiated_kx_group: Option<String>,
}

/// Internal runtime PKI state shared between `HubStore`, REST handlers, and `HubMtlsServer`.
pub(crate) struct PkiRuntimeState {
    pub(crate) ca_info: HubCaInfo,
    pub(crate) ca_cert_der: Vec<u8>,
    pub(crate) ca_params: CertificateParams,
    pub(crate) ca_signer: Arc<dyn CaSigner>,
    pub(crate) server_cert_der: Vec<u8>,
    pub(crate) server_key_pkcs8_der: Vec<u8>,
    pub(crate) byo_ca_ders: Vec<Vec<u8>>,
    pub(crate) revoked_nodes: BTreeSet<String>,
    pub(crate) webpki_verifier: Arc<dyn ClientCertVerifier>,
}

impl PkiRuntimeState {
    /// Rebuilds the cached `WebPkiClientVerifier` from internal CA + enabled BYO-CA anchors.
    pub(crate) fn rebuild_verifier(&mut self) -> Result<(), HubError> {
        self.webpki_verifier = build_webpki_client_verifier(&self.ca_cert_der, &self.byo_ca_ders)?;
        Ok(())
    }
}

/// Adapter bridging [`CaSigner`] to `rcgen`'s signing traits without exposing `rcgen` publicly.
struct RcgenCaSignerAdapter {
    signer: Arc<dyn CaSigner>,
    pub_bytes: [u8; 32],
}

impl RcgenCaSignerAdapter {
    fn new(signer: Arc<dyn CaSigner>) -> Self {
        let pub_bytes = signer.public_key_bytes();
        Self { signer, pub_bytes }
    }
}

impl PublicKeyData for RcgenCaSignerAdapter {
    fn der_bytes(&self) -> &[u8] {
        &self.pub_bytes
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ED25519
    }
}

impl SigningKey for RcgenCaSignerAdapter {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        self.signer
            .sign_tbs(msg)
            .map_err(|_| rcgen::Error::KeyGenerationUnavailable)
    }
}

/// Adapter bridging `zetik_crypto::Ed25519TlsKey` to `rcgen` for leaf certificate generation.
struct RcgenLeafKeyAdapter {
    key: Ed25519TlsKey,
    pub_bytes: [u8; 32],
}

impl RcgenLeafKeyAdapter {
    fn generate() -> Result<Self, HubError> {
        let key = Ed25519TlsKey::generate()
            .map_err(|err| HubError::Internal(format!("generate leaf Ed25519 key: {err}")))?;
        let pub_bytes = key.public_key_bytes();
        Ok(Self { key, pub_bytes })
    }
}

impl PublicKeyData for RcgenLeafKeyAdapter {
    fn der_bytes(&self) -> &[u8] {
        &self.pub_bytes
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ED25519
    }
}

impl SigningKey for RcgenLeafKeyAdapter {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        Ok(self.key.sign_raw(msg).to_vec())
    }
}

/// Generated Hub CA and Hub mTLS server certificate bundle.
pub(crate) struct GeneratedHubCaBundle {
    pub(crate) ca_params: CertificateParams,
    pub(crate) ca_cert_der: Vec<u8>,
    pub(crate) ca_cert_pem: String,
    pub(crate) ca_fingerprint_sha256: String,
    pub(crate) server_cert_der: Vec<u8>,
    pub(crate) server_cert_pem: String,
    pub(crate) server_key_pkcs8_der: Vec<u8>,
}

/// Generated Edge mTLS leaf certificate material ready to persist and return.
pub(crate) struct GeneratedEdgeLeaf {
    pub(crate) serial_hex: String,
    pub(crate) fingerprint_sha256: String,
    pub(crate) cert_pem: String,
    pub(crate) private_key_pem: String,
    pub(crate) not_before: String,
    pub(crate) not_after: String,
    pub(crate) not_after_unix: u64,
}

/// Builds deterministic `CertificateParams` for the Hub internal root CA.
pub(crate) fn build_ca_params(common_name: &str) -> CertificateParams {
    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, common_name);
    dn.push(DnType::OrganizationName, "Zetik Control Plane");
    params.distinguished_name = dn;
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let epoch = rcgen::date_time_ymd(1970, 1, 1);
    params.not_before = epoch + Duration::from_secs(1_700_000_000);
    params.not_after = epoch + Duration::from_secs(2_500_000_000);
    params
}

/// Generates a self-signed internal Hub CA certificate and Hub mTLS server certificate.
pub(crate) fn generate_hub_ca_and_server_certs(
    common_name: &str,
    ca_signer: &Arc<dyn CaSigner>,
    now_unix_secs: u64,
) -> Result<GeneratedHubCaBundle, HubError> {
    let mut ca_params = build_ca_params(common_name);
    let serial_bytes = generate_random_bytes::<16>()?;
    ca_params.serial_number = Some(SerialNumber::from_slice(&serial_bytes));
    let epoch = rcgen::date_time_ymd(1970, 1, 1);
    ca_params.not_before = epoch + Duration::from_secs(now_unix_secs.saturating_sub(300));
    ca_params.not_after =
        epoch + Duration::from_secs(now_unix_secs.saturating_add(10 * 365 * 86_400));

    let ca_adapter = RcgenCaSignerAdapter::new(Arc::clone(ca_signer));
    let ca_cert = ca_params
        .self_signed(&ca_adapter)
        .map_err(|err| HubError::Tls(format!("self-sign Hub internal CA: {err}")))?;
    let ca_cert_der = ca_cert.der().to_vec();
    let ca_cert_pem = encode_pem("CERTIFICATE", &ca_cert_der);
    let ca_fingerprint_sha256 = encode_hex(&compute_sha256(&ca_cert_der));

    // Issue Hub server certificate for loopback and `localhost` mTLS listeners.
    let issuer = Issuer::from_params(&ca_params, &ca_adapter);
    let mut server_params = CertificateParams::new(vec![
        "localhost".to_owned(),
        "127.0.0.1".to_owned(),
        "zetik-hub.local".to_owned(),
    ])
    .map_err(|err| HubError::Tls(format!("build Hub server cert params: {err}")))?;
    let mut sdn = DistinguishedName::new();
    sdn.push(DnType::CommonName, "zetik-hub");
    server_params.distinguished_name = sdn;
    server_params.is_ca = IsCa::NoCa;
    server_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    server_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let srv_serial = generate_random_bytes::<16>()?;
    server_params.serial_number = Some(SerialNumber::from_slice(&srv_serial));
    server_params.not_before = epoch + Duration::from_secs(now_unix_secs.saturating_sub(300));
    server_params.not_after =
        epoch + Duration::from_secs(now_unix_secs.saturating_add(365 * 86_400));

    let server_key = RcgenLeafKeyAdapter::generate()?;
    let server_cert = server_params
        .signed_by(&server_key, &issuer)
        .map_err(|err| HubError::Tls(format!("sign Hub server certificate: {err}")))?;
    let server_cert_der = server_cert.der().to_vec();
    let server_cert_pem = encode_pem("CERTIFICATE", &server_cert_der);
    let server_key_pkcs8_der = server_key.key.to_pkcs8_der().as_bytes().to_vec();

    Ok(GeneratedHubCaBundle {
        ca_params,
        ca_cert_der,
        ca_cert_pem,
        ca_fingerprint_sha256,
        server_cert_der,
        server_cert_pem,
        server_key_pkcs8_der,
    })
}

/// Issues a fresh Ed25519 mTLS client certificate bound to `edge_node_id`.
pub(crate) fn issue_edge_client_leaf(
    ca_params: &CertificateParams,
    ca_signer: &Arc<dyn CaSigner>,
    edge_node_id: &str,
    validity_days: u32,
    wall_now_unix_secs: u64,
    logical_now_unix_secs: u64,
) -> Result<GeneratedEdgeLeaf, HubError> {
    if edge_node_id.trim().is_empty() {
        return Err(HubError::InvalidInput(
            "edge_node_id must not be empty".to_owned(),
        ));
    }

    let ca_adapter = RcgenCaSignerAdapter::new(Arc::clone(ca_signer));
    let issuer = Issuer::from_params(ca_params, &ca_adapter);

    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, edge_node_id);
    dn.push(DnType::OrganizationName, "Zetik Edge Fleet");
    params.distinguished_name = dn;
    params.is_ca = IsCa::NoCa;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];

    let san_uri = format!("{EDGE_SAN_URI_PREFIX}{edge_node_id}");
    let ia5_uri = san_uri
        .try_into()
        .map_err(|err| HubError::InvalidInput(format!("invalid edge SAN URI: {err}")))?;
    params.subject_alt_names = vec![SanType::URI(ia5_uri)];

    let serial_bytes = generate_random_bytes::<16>()?;
    let serial_hex = encode_hex(&serial_bytes);
    params.serial_number = Some(SerialNumber::from_slice(&serial_bytes));

    let validity_secs = u64::from(validity_days.max(1)).saturating_mul(86_400);
    // Keep X.509 validity anchored to wall-clock time so real `rustls` handshakes succeed
    // even when tests advance the logical store clock to exercise renewal windows.
    let x509_not_before = wall_now_unix_secs.saturating_sub(300);
    let x509_not_after = wall_now_unix_secs.saturating_add(validity_secs);
    let epoch = rcgen::date_time_ymd(1970, 1, 1);
    params.not_before = epoch + Duration::from_secs(x509_not_before);
    params.not_after = epoch + Duration::from_secs(x509_not_after);

    let leaf_key = RcgenLeafKeyAdapter::generate()?;
    let leaf_cert = params
        .signed_by(&leaf_key, &issuer)
        .map_err(|err| HubError::Tls(format!("sign edge client certificate: {err}")))?;
    let cert_der = leaf_cert.der().to_vec();
    let fingerprint_sha256 = encode_hex(&compute_sha256(&cert_der));
    let cert_pem = encode_pem("CERTIFICATE", &cert_der);
    let pkcs8 = leaf_key.key.to_pkcs8_der();
    let private_key_pem = encode_pem("PRIVATE KEY", pkcs8.as_bytes());

    let logical_not_after = logical_now_unix_secs.saturating_add(validity_secs);

    Ok(GeneratedEdgeLeaf {
        serial_hex,
        fingerprint_sha256,
        cert_pem,
        private_key_pem,
        not_before: format_unix_secs_rfc3339(logical_now_unix_secs),
        not_after: format_unix_secs_rfc3339(logical_not_after),
        not_after_unix: logical_not_after,
    })
}

/// Parses a single PEM-encoded X.509 certificate into bounded DER bytes.
pub(crate) fn parse_single_cert_pem(pem: &str) -> Result<Vec<u8>, HubError> {
    if pem.len() > MAX_CA_PEM_BYTES {
        return Err(HubError::InvalidInput(format!(
            "PEM certificate exceeds maximum allowed size of {MAX_CA_PEM_BYTES} bytes"
        )));
    }
    let mut reader = Cursor::new(pem.as_bytes());
    let mut certs = Vec::new();
    for item in CertificateDer::pem_reader_iter(&mut reader) {
        let cert =
            item.map_err(|err| HubError::InvalidInput(format!("invalid PEM cert: {err}")))?;
        if cert.as_ref().len() > MAX_CERT_DER_BYTES {
            return Err(HubError::InvalidInput(format!(
                "DER certificate exceeds maximum allowed size of {MAX_CERT_DER_BYTES} bytes"
            )));
        }
        certs.push(cert.as_ref().to_vec());
    }
    if certs.len() != 1 {
        return Err(HubError::InvalidInput(format!(
            "expected exactly 1 PEM certificate, found {}",
            certs.len()
        )));
    }
    certs
        .into_iter()
        .next()
        .ok_or_else(|| HubError::InvalidInput("missing PEM certificate".to_owned()))
}

/// Builds a pure-Rust `WebPkiClientVerifier` trusting internal CA plus enabled BYO-CA anchors.
pub(crate) fn build_webpki_client_verifier(
    internal_ca_der: &[u8],
    byo_ca_ders: &[Vec<u8>],
) -> Result<Arc<dyn ClientCertVerifier>, HubError> {
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(internal_ca_der.to_vec()))
        .map_err(|err| HubError::Tls(format!("load internal Hub CA into trust store: {err}")))?;
    for der in byo_ca_ders {
        roots
            .add(CertificateDer::from(der.clone()))
            .map_err(|err| HubError::Tls(format!("load BYO-CA into trust store: {err}")))?;
    }
    let provider = Arc::new(rustls_pure::provider());
    WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider)
        .build()
        .map_err(|err| HubError::Tls(format!("build WebPkiClientVerifier: {err}")))
}

/// Custom `rustls` client certificate verifier enforcing the live per-node revocation denylist.
pub(crate) struct RevocationAwareClientVerifier {
    pub(crate) pki_state: Arc<RwLock<PkiRuntimeState>>,
}

impl Debug for RevocationAwareClientVerifier {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RevocationAwareClientVerifier")
            .finish_non_exhaustive()
    }
}

impl ClientCertVerifier for RevocationAwareClientVerifier {
    fn root_hint_subjects(&self) -> &[RustlsDn] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        let (inner_verifier, revoked_snapshot) = {
            let guard = self.pki_state.read().map_err(|_| {
                rustls::Error::General("PKI runtime state lock poisoned".to_owned())
            })?;
            (
                Arc::clone(&guard.webpki_verifier),
                guard.revoked_nodes.clone(),
            )
        };

        // 1. Verify full X.509 chain, expiry, and clientAuth EKU against Hub CA + BYO-CA roots.
        inner_verifier.verify_client_cert(end_entity, intermediates, now)?;

        // 2. Extract bound `edge_node_id` from verified certificate SAN URI or Subject CN.
        let edge_node_id =
            extract_edge_node_id_from_cert_der(end_entity.as_ref()).map_err(|_| {
                rustls::Error::InvalidCertificate(CertificateError::Other(OtherError(Arc::new(
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "client certificate missing edge_node_id",
                    ),
                ))))
            })?;

        // 3. Enforce immediate revocation denylist keyed by `edge_node_id`.
        if revoked_snapshot.contains(&edge_node_id) {
            return Err(rustls::Error::InvalidCertificate(CertificateError::Revoked));
        }

        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        let inner = self
            .pki_state
            .read()
            .map_err(|_| rustls::Error::General("PKI runtime state lock poisoned".to_owned()))?
            .webpki_verifier
            .clone();
        inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        let inner = self
            .pki_state
            .read()
            .map_err(|_| rustls::Error::General("PKI runtime state lock poisoned".to_owned()))?
            .webpki_verifier
            .clone();
        inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls_pure::provider()
            .signature_verification_algorithms
            .supported_schemes()
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }
}

/// Pure-Rust `rustls-pure` TLS 1.3 mTLS listener for Edge identity verification and renewal.
#[derive(Debug, Clone, Copy)]
pub struct HubMtlsServer;

/// Running handle for the `zetik-hub` pure-Rust mTLS 1.3 listener.
pub struct HubMtlsServerHandle {
    local_addr: SocketAddr,
    shutdown_tx: Mutex<Option<oneshot::Sender<()>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl Debug for HubMtlsServerHandle {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubMtlsServerHandle")
            .field("local_addr", &self.local_addr)
            .finish_non_exhaustive()
    }
}

impl HubMtlsServerHandle {
    /// Returns the actual bound socket address of the mTLS 1.3 listener.
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Gracefully shuts down the mTLS 1.3 listener and waits for its task to exit.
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

impl HubMtlsServer {
    /// Binds `bind_addr` and serves pure-Rust `rustls-pure` TLS 1.3 mTLS endpoints.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Tls`] if the TLS 1.3 server configuration cannot be built,
    /// or [`HubError::Io`] if binding the TCP listener fails.
    pub async fn bind(
        bind_addr: SocketAddr,
        store: HubStore,
    ) -> Result<HubMtlsServerHandle, HubError> {
        let (server_cert_der, server_key_der) = store.server_tls_identity()?;
        let verifier = Arc::new(RevocationAwareClientVerifier {
            pki_state: store.pki_runtime_state(),
        });

        let provider = Arc::new(rustls_pure::provider());
        let key_der = PrivateKeyDer::try_from(server_key_der)
            .map_err(|err| HubError::Tls(format!("invalid Hub server private key DER: {err}")))?;
        let mut server_config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|err| HubError::Tls(format!("configure TLS 1.3 versions: {err}")))?
            .with_client_cert_verifier(verifier)
            .with_single_cert(vec![CertificateDer::from(server_cert_der)], key_der)
            .map_err(|err| HubError::Tls(format!("configure Hub mTLS server cert: {err}")))?;
        // Disable TLS 1.3 session tickets so every new mTLS handshake enforces the live denylist.
        server_config.send_tls13_tickets = 0;
        server_config.session_storage = Arc::new(rustls::server::NoServerSessionStorage {});

        let acceptor = TlsAcceptor::from(Arc::new(server_config));
        let listener = TcpListener::bind(bind_addr)
            .await
            .map_err(|err| HubError::Io(format!("bind mTLS {bind_addr}: {err}")))?;
        let local_addr = listener
            .local_addr()
            .map_err(|err| HubError::Io(format!("resolve mTLS local_addr: {err}")))?;

        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accept_res = listener.accept() => {
                        let Ok((tcp, _peer)) = accept_res else {
                            continue;
                        };
                        let acceptor_clone = acceptor.clone();
                        let store_clone = store.clone();
                        tokio::spawn(async move {
                            handle_mtls_connection(tcp, acceptor_clone, store_clone).await;
                        });
                    }
                }
            }
        });

        Ok(HubMtlsServerHandle {
            local_addr,
            shutdown_tx: Mutex::new(Some(shutdown_tx)),
            task: Mutex::new(Some(task)),
        })
    }
}

enum ParsedMtlsRequest {
    Request {
        method: String,
        path: String,
        body: Vec<u8>,
        close: bool,
    },
    Error {
        status: u16,
        reason: &'static str,
        body: &'static str,
    },
    Closed,
}

enum BoundedLine {
    Eof,
    Line(String),
    TooLong,
}

async fn read_line_bounded<R>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<BoundedLine, std::io::Error>
where
    R: tokio::io::AsyncBufRead + Unpin,
{
    let limit = u64::try_from(max_bytes.saturating_add(1)).unwrap_or(u64::MAX);
    let mut line = String::new();
    let n = tokio::io::AsyncReadExt::take(reader, limit)
        .read_line(&mut line)
        .await?;
    if n == 0 {
        return Ok(BoundedLine::Eof);
    }
    if n > max_bytes {
        return Ok(BoundedLine::TooLong);
    }
    Ok(BoundedLine::Line(line))
}

async fn read_mtls_http_request(
    reader: &mut BufReader<tokio_rustls::server::TlsStream<TcpStream>>,
) -> ParsedMtlsRequest {
    let request_line = match read_line_bounded(reader, MAX_MTLS_HEADER_BYTES).await {
        Ok(BoundedLine::Line(line)) => line,
        Ok(BoundedLine::TooLong) => {
            return ParsedMtlsRequest::Error {
                status: 400,
                reason: "Bad Request",
                body: r#"{"error":"request line too large"}"#,
            };
        }
        Ok(BoundedLine::Eof) | Err(_) => return ParsedMtlsRequest::Closed,
    };

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    if method.is_empty() || path.is_empty() {
        return ParsedMtlsRequest::Closed;
    }

    let mut content_length: usize = 0;
    let mut close = false;
    let mut total_header_bytes = request_line.len();
    loop {
        let remaining = MAX_MTLS_HEADER_BYTES.saturating_sub(total_header_bytes);
        let line = match read_line_bounded(reader, remaining).await {
            Ok(BoundedLine::Line(line)) => line,
            Ok(BoundedLine::TooLong) => {
                return ParsedMtlsRequest::Error {
                    status: 400,
                    reason: "Bad Request",
                    body: r#"{"error":"headers too large"}"#,
                };
            }
            Ok(BoundedLine::Eof) | Err(_) => return ParsedMtlsRequest::Closed,
        };
        total_header_bytes = total_header_bytes.saturating_add(line.len());
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, val)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = val.trim().parse::<usize>().unwrap_or(usize::MAX);
            } else if name.eq_ignore_ascii_case("connection")
                && val.trim().eq_ignore_ascii_case("close")
            {
                close = true;
            }
        }
    }

    if content_length > MAX_MTLS_BODY_BYTES {
        return ParsedMtlsRequest::Error {
            status: 413,
            reason: "Payload Too Large",
            body: r#"{"error":"request body exceeds limit"}"#,
        };
    }

    let mut body = vec![0_u8; content_length];
    if content_length > 0 && reader.read_exact(&mut body).await.is_err() {
        return ParsedMtlsRequest::Closed;
    }

    ParsedMtlsRequest::Request {
        method,
        path,
        body,
        close,
    }
}

async fn handle_mtls_connection(tcp: TcpStream, acceptor: TlsAcceptor, store: HubStore) {
    let Ok(tls_stream) = acceptor.accept(tcp).await else {
        return;
    };

    let (edge_node_id, cert_fingerprint_sha256, negotiated_kx_group) = {
        let (_, conn) = tls_stream.get_ref();
        let Some(certs) = conn.peer_certificates() else {
            return;
        };
        let Some(leaf) = certs.first() else {
            return;
        };
        let Ok(node_id) = extract_edge_node_id_from_cert_der(leaf.as_ref()) else {
            return;
        };
        let fp = encode_hex(&compute_sha256(leaf.as_ref()));
        let kx = conn
            .negotiated_key_exchange_group()
            .map(|g| format_named_group(g.name()));
        (node_id, fp, kx)
    };

    let mut reader = BufReader::new(tls_stream);
    loop {
        let (method, path, body_bytes, close_requested) =
            match read_mtls_http_request(&mut reader).await {
                ParsedMtlsRequest::Closed => break,
                ParsedMtlsRequest::Error {
                    status,
                    reason,
                    body,
                } => {
                    let _ = write_http_json(reader.get_mut(), status, reason, true, body).await;
                    break;
                }
                ParsedMtlsRequest::Request {
                    method,
                    path,
                    body,
                    close,
                } => (method, path, body, close),
            };

        // Enforce immediate revocation on active connections before dispatching any request.
        if store.is_edge_node_revoked(&edge_node_id) {
            let _ = write_http_json(
                reader.get_mut(),
                403,
                "Forbidden",
                true,
                r#"{"error":"edge node certificate has been revoked"}"#,
            )
            .await;
            break;
        }

        let (status, reason, resp_body) = dispatch_mtls_request(
            &store,
            &edge_node_id,
            &cert_fingerprint_sha256,
            negotiated_kx_group.as_deref(),
            &method,
            &path,
            &body_bytes,
        )
        .await;

        if write_http_json(
            reader.get_mut(),
            status,
            reason,
            close_requested,
            &resp_body,
        )
        .await
        .is_err()
        {
            break;
        }
        if close_requested {
            break;
        }
    }
}

async fn dispatch_mtls_request(
    store: &HubStore,
    edge_node_id: &str,
    cert_fingerprint_sha256: &str,
    negotiated_kx_group: Option<&str>,
    method: &str,
    path: &str,
    body_bytes: &[u8],
) -> (u16, &'static str, String) {
    match (method, path) {
        ("GET", "/api/v1/pki/whoami") => {
            let ident = EdgeClientIdentity {
                edge_node_id: edge_node_id.to_owned(),
                cert_fingerprint_sha256: cert_fingerprint_sha256.to_owned(),
                negotiated_kx_group: negotiated_kx_group.map(ToOwned::to_owned),
            };
            match serde_json::to_string(&ident) {
                Ok(json) => (200, "OK", json),
                Err(err) => (
                    500,
                    "Internal Server Error",
                    serde_json::json!({"error": err.to_string()}).to_string(),
                ),
            }
        }
        ("POST", "/api/v1/pki/renew") => {
            let req: RenewCertificateRequest = if body_bytes.is_empty() {
                RenewCertificateRequest::default()
            } else {
                match serde_json::from_slice(body_bytes) {
                    Ok(parsed) => parsed,
                    Err(err) => {
                        return (
                            400,
                            "Bad Request",
                            serde_json::json!({"error": format!("invalid JSON: {err}")})
                                .to_string(),
                        );
                    }
                }
            };
            match store.renew_edge_certificate(edge_node_id, req.force).await {
                Ok(renewed) => match serde_json::to_string(&renewed) {
                    Ok(json) => (200, "OK", json),
                    Err(err) => (
                        500,
                        "Internal Server Error",
                        serde_json::json!({"error": err.to_string()}).to_string(),
                    ),
                },
                Err(HubError::Forbidden(msg)) => (
                    403,
                    "Forbidden",
                    serde_json::json!({"error": msg}).to_string(),
                ),
                Err(HubError::Conflict(msg)) => (
                    409,
                    "Conflict",
                    serde_json::json!({"error": msg}).to_string(),
                ),
                Err(HubError::NotFound(msg)) => (
                    404,
                    "Not Found",
                    serde_json::json!({"error": msg}).to_string(),
                ),
                Err(err) => (
                    500,
                    "Internal Server Error",
                    serde_json::json!({"error": err.to_string()}).to_string(),
                ),
            }
        }
        _ => (404, "Not Found", r#"{"error":"not found"}"#.to_owned()),
    }
}

async fn write_http_json<W: AsyncWriteExt + Unpin>(
    writer: &mut W,
    status: u16,
    reason: &str,
    close: bool,
    body: &str,
) -> std::io::Result<()> {
    let conn_hdr = if close { "close" } else { "keep-alive" };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: {conn_hdr}\r\n\r\n",
        body.len()
    );
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(body.as_bytes()).await?;
    writer.flush().await
}

/// Owned pure-Rust `rustls-pure` TLS 1.3 client configuration for mTLS Edge connections.
#[derive(Clone)]
pub struct HubMtlsClientConfig {
    inner: Arc<ClientConfig>,
}

impl Debug for HubMtlsClientConfig {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubMtlsClientConfig")
            .field("provider", &"rustls-pure")
            .field("credentials", &"[REDACTED]")
            .finish()
    }
}

impl HubMtlsClientConfig {
    /// Builds a pure-Rust TLS 1.3 mTLS client configuration from PEM certificates and key.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] or [`HubError::Tls`] if any PEM block is invalid
    /// or `rustls-pure` rejects the client certificate chain.
    pub fn from_pem(
        ca_cert_pem: &str,
        client_cert_pem: &str,
        client_key_pem: &str,
    ) -> Result<Self, HubError> {
        let ca_der = parse_single_cert_pem(ca_cert_pem)?;
        let client_cert_der = parse_single_cert_pem(client_cert_pem)?;
        if client_key_pem.len() > MAX_CA_PEM_BYTES {
            return Err(HubError::InvalidInput(
                "client private key PEM exceeds maximum size".to_owned(),
            ));
        }
        let mut key_reader = Cursor::new(client_key_pem.as_bytes());
        let key_der = PrivateKeyDer::from_pem_reader(&mut key_reader).map_err(|err| {
            HubError::InvalidInput(format!("invalid client private key PEM: {err}"))
        })?;

        let mut roots = RootCertStore::empty();
        roots
            .add(CertificateDer::from(ca_der))
            .map_err(|err| HubError::Tls(format!("invalid Hub CA DER: {err}")))?;

        let provider = Arc::new(rustls_pure::provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|err| HubError::Tls(format!("configure TLS 1.3 client: {err}")))?
            .with_root_certificates(roots)
            .with_client_auth_cert(vec![CertificateDer::from(client_cert_der)], key_der)
            .map_err(|err| HubError::Tls(format!("configure mTLS client cert: {err}")))?;

        Ok(Self {
            inner: Arc::new(config),
        })
    }

    /// Connects to `addr` and completes a pure-Rust `rustls-pure` TLS 1.3 mTLS handshake.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for an invalid `server_name`, [`HubError::Io`] on
    /// TCP connection failure, or [`HubError::Tls`] if the mTLS 1.3 handshake is rejected.
    pub async fn connect(
        &self,
        addr: SocketAddr,
        server_name: &str,
    ) -> Result<HubMtlsClientConnection, HubError> {
        let sni = ServerName::try_from(server_name.to_owned())
            .map_err(|err| HubError::InvalidInput(format!("invalid TLS server_name: {err}")))?;
        let tcp = TcpStream::connect(addr)
            .await
            .map_err(|err| HubError::Io(format!("connect mTLS {addr}: {err}")))?;
        let connector = TlsConnector::from(Arc::clone(&self.inner));
        let tls_stream = connector
            .connect(sni, tcp)
            .await
            .map_err(|err| HubError::Tls(format!("mTLS 1.3 handshake failed: {err}")))?;

        let negotiated_kx = tls_stream
            .get_ref()
            .1
            .negotiated_key_exchange_group()
            .map(|g| format_named_group(g.name()));

        Ok(HubMtlsClientConnection {
            stream: BufReader::new(tls_stream),
            negotiated_kx,
        })
    }
}

/// Active keep-alive `rustls-pure` TLS 1.3 mTLS client connection to `zetik-hub`.
pub struct HubMtlsClientConnection {
    stream: BufReader<tokio_rustls::client::TlsStream<TcpStream>>,
    negotiated_kx: Option<String>,
}

impl Debug for HubMtlsClientConnection {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HubMtlsClientConnection")
            .field("negotiated_kx", &self.negotiated_kx)
            .finish_non_exhaustive()
    }
}

impl HubMtlsClientConnection {
    /// Returns the negotiated TLS 1.3 key-exchange group name (e.g. `"X25519MLKEM768"`).
    #[must_use]
    pub fn negotiated_kx_group(&self) -> Option<&str> {
        self.negotiated_kx.as_deref()
    }

    /// Sends one HTTP/1.1 JSON request over this active keep-alive mTLS 1.3 connection.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Io`] or [`HubError::Tls`] if the connection is closed or fails.
    pub async fn send_json_request(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<(u16, String), HubError> {
        let payload = body.unwrap_or("");
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: keep-alive\r\nContent-Length: {}\r\n",
            payload.len()
        );
        if body.is_some() {
            req.push_str("Content-Type: application/json\r\n");
        }
        req.push_str("\r\n");
        req.push_str(payload);

        self.stream
            .get_mut()
            .write_all(req.as_bytes())
            .await
            .map_err(|err| HubError::Io(format!("write mTLS request: {err}")))?;
        self.stream
            .get_mut()
            .flush()
            .await
            .map_err(|err| HubError::Io(format!("flush mTLS request: {err}")))?;

        let status_line = match read_line_bounded(&mut self.stream, MAX_MTLS_HEADER_BYTES)
            .await
            .map_err(|err| HubError::Tls(format!("read mTLS response status: {err}")))?
        {
            BoundedLine::Line(line) => line,
            BoundedLine::TooLong => {
                return Err(HubError::Io(
                    "mTLS response status line exceeds limit".to_owned(),
                ));
            }
            BoundedLine::Eof => {
                return Err(HubError::Io("mTLS connection closed by peer".to_owned()));
            }
        };

        let status_code: u16 = status_line
            .split_whitespace()
            .nth(1)
            .ok_or_else(|| HubError::Io("malformed HTTP status line".to_owned()))?
            .parse()
            .map_err(|_| HubError::Io("non-numeric HTTP status code".to_owned()))?;

        let mut content_length: usize = 0;
        let mut total_header_bytes = status_line.len();
        loop {
            let remaining = MAX_MTLS_HEADER_BYTES.saturating_sub(total_header_bytes);
            let line = match read_line_bounded(&mut self.stream, remaining)
                .await
                .map_err(|err| HubError::Io(format!("read mTLS response header: {err}")))?
            {
                BoundedLine::Line(line) => line,
                BoundedLine::TooLong => {
                    return Err(HubError::Io(
                        "mTLS response headers exceed limit".to_owned(),
                    ));
                }
                BoundedLine::Eof => break,
            };
            total_header_bytes = total_header_bytes.saturating_add(line.len());
            if line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((name, val)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                content_length = val.trim().parse::<usize>().unwrap_or(0);
            }
        }

        if content_length > MAX_MTLS_BODY_BYTES {
            return Err(HubError::Io("mTLS response body exceeds limit".to_owned()));
        }
        let mut resp_bytes = vec![0_u8; content_length];
        if content_length > 0 {
            self.stream
                .read_exact(&mut resp_bytes)
                .await
                .map_err(|err| HubError::Io(format!("read mTLS response body: {err}")))?;
        }
        let body_text = String::from_utf8(resp_bytes)
            .map_err(|err| HubError::Io(format!("invalid UTF-8 mTLS response body: {err}")))?;
        Ok((status_code, body_text))
    }
}

/// Extracts the bound `edge_node_id` from a DER-encoded X.509 client certificate.
///
/// Prefers the Subject Alternative Name URI `urn:zetik:edge:<edge_node_id>`, falling back
/// to the Subject Common Name (`CN`) for enterprise BYO-CA certificates.
///
/// # Errors
///
/// Returns [`HubError::Tls`] if the DER structure is malformed or contains no valid identity.
pub fn extract_edge_node_id_from_cert_der(cert_der: &[u8]) -> Result<String, HubError> {
    if cert_der.is_empty() || cert_der.len() > MAX_CERT_DER_BYTES {
        return Err(HubError::Tls("invalid DER certificate length".to_owned()));
    }

    let (tag, cert_body, _) = read_der_tlv(cert_der)?;
    if tag != 0x30 {
        return Err(HubError::Tls(
            "certificate is not a DER SEQUENCE".to_owned(),
        ));
    }
    let (tbs_tag, mut tbs, _) = read_der_tlv(cert_body)?;
    if tbs_tag != 0x30 {
        return Err(HubError::Tls(
            "TBSCertificate is not a DER SEQUENCE".to_owned(),
        ));
    }

    // Optional [0] version
    if tbs.first() == Some(&0xA0) {
        let (_, _, rest) = read_der_tlv(tbs)?;
        tbs = rest;
    }
    // serialNumber, signature, issuer, validity
    for _ in 0..4 {
        let (_, _, rest) = read_der_tlv(tbs)?;
        tbs = rest;
    }
    // subject
    let (subj_tag, subject_der, mut rest) = read_der_tlv(tbs)?;
    if subj_tag != 0x30 {
        return Err(HubError::Tls("subject is not a DER SEQUENCE".to_owned()));
    }
    let cn_fallback = extract_cn_from_name(subject_der);

    // subjectPublicKeyInfo
    let (_, _, after_spki) = read_der_tlv(rest)?;
    rest = after_spki;

    // Optional [1] issuerUniqueID, [2] subjectUniqueID, [3] extensions
    let mut san_edge_id: Option<String> = None;
    while !rest.is_empty() {
        let (field_tag, field_val, next) = read_der_tlv(rest)?;
        rest = next;
        if field_tag == 0xA3 {
            san_edge_id = extract_edge_uri_from_extensions(field_val);
            break;
        }
    }

    let candidate = san_edge_id.or(cn_fallback).ok_or_else(|| {
        HubError::Tls("certificate contains neither edge SAN URI nor Subject CN".to_owned())
    })?;
    let trimmed = candidate.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err(HubError::Tls(
            "extracted edge_node_id is empty or contains control characters".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

fn extract_edge_uri_from_extensions(ext_wrapper: &[u8]) -> Option<String> {
    // OID 2.5.29.17 (SubjectAltName)
    const SAN_OID: &[u8] = &[0x55, 0x1D, 0x11];

    let (seq_tag, mut exts, _) = read_der_tlv(ext_wrapper).ok()?;
    if seq_tag != 0x30 {
        return None;
    }
    while !exts.is_empty() {
        let (ext_tag, mut ext_body, next_ext) = read_der_tlv(exts).ok()?;
        exts = next_ext;
        if ext_tag != 0x30 {
            continue;
        }
        let (oid_tag, oid_val, after_oid) = read_der_tlv(ext_body).ok()?;
        ext_body = after_oid;
        if oid_tag != 0x06 || oid_val != SAN_OID {
            continue;
        }
        // Optional critical BOOLEAN (0x01)
        if ext_body.first() == Some(&0x01) {
            let (_, _, after_bool) = read_der_tlv(ext_body).ok()?;
            ext_body = after_bool;
        }
        let (oct_tag, oct_val, _) = read_der_tlv(ext_body).ok()?;
        if oct_tag != 0x04 {
            continue;
        }
        let (gn_tag, mut general_names, _) = read_der_tlv(oct_val).ok()?;
        if gn_tag != 0x30 {
            continue;
        }
        while !general_names.is_empty() {
            let (name_tag, name_val, next_gn) = read_der_tlv(general_names).ok()?;
            general_names = next_gn;
            // Context-specific primitive tag [6] = uniformResourceIdentifier (IA5String)
            if name_tag == 0x86
                && let Ok(uri) = std::str::from_utf8(name_val)
                && let Some(edge_id) = uri.strip_prefix(EDGE_SAN_URI_PREFIX)
                && !edge_id.is_empty()
            {
                return Some(edge_id.to_owned());
            }
        }
    }
    None
}

fn extract_cn_from_name(mut name_der: &[u8]) -> Option<String> {
    // OID 2.5.4.3 (id-at-commonName)
    const CN_OID: &[u8] = &[0x55, 0x04, 0x03];

    while !name_der.is_empty() {
        let (rdn_tag, mut rdn_body, next_rdn) = read_der_tlv(name_der).ok()?;
        name_der = next_rdn;
        if rdn_tag != 0x31 {
            continue;
        }
        while !rdn_body.is_empty() {
            let (atv_tag, atv_body, next_atv) = read_der_tlv(rdn_body).ok()?;
            rdn_body = next_atv;
            if atv_tag != 0x30 {
                continue;
            }
            let (oid_tag, oid_val, after_oid) = read_der_tlv(atv_body).ok()?;
            if oid_tag != 0x06 || oid_val != CN_OID {
                continue;
            }
            let (val_tag, val_bytes, _) = read_der_tlv(after_oid).ok()?;
            if matches!(val_tag, 0x0C | 0x13 | 0x16)
                && let Ok(cn) = std::str::from_utf8(val_bytes)
                && !cn.is_empty()
            {
                return Some(cn.to_owned());
            }
        }
    }
    None
}

fn read_der_tlv(input: &[u8]) -> Result<(u8, &[u8], &[u8]), HubError> {
    let (&tag, rest) = input
        .split_first()
        .ok_or_else(|| HubError::Tls("truncated DER tag".to_owned()))?;
    let (&len_byte, mut rest) = rest
        .split_first()
        .ok_or_else(|| HubError::Tls("truncated DER length".to_owned()))?;
    let len = if len_byte & 0x80 == 0 {
        usize::from(len_byte)
    } else {
        let num_bytes = usize::from(len_byte & 0x7F);
        if num_bytes == 0 || num_bytes > 4 || rest.len() < num_bytes {
            return Err(HubError::Tls("invalid DER long-form length".to_owned()));
        }
        let mut acc: usize = 0;
        for &b in &rest[..num_bytes] {
            acc = (acc << 8) | usize::from(b);
        }
        rest = &rest[num_bytes..];
        acc
    };
    if rest.len() < len {
        return Err(HubError::Tls("truncated DER value".to_owned()));
    }
    let (val, tail) = rest.split_at(len);
    Ok((tag, val, tail))
}

/// Encodes DER bytes into standard 64-column PEM format with zero external crates.
pub(crate) fn encode_pem(label: &str, der: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::with_capacity(der.len().div_ceil(3) * 4);
    for chunk in der.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        b64.push(char::from(TABLE[((triple >> 18) & 0x3F) as usize]));
        b64.push(char::from(TABLE[((triple >> 12) & 0x3F) as usize]));
        if chunk.len() > 1 {
            b64.push(char::from(TABLE[((triple >> 6) & 0x3F) as usize]));
        } else {
            b64.push('=');
        }
        if chunk.len() > 2 {
            b64.push(char::from(TABLE[(triple & 0x3F) as usize]));
        } else {
            b64.push('=');
        }
    }

    let mut out = String::with_capacity(b64.len() + label.len() * 2 + 64);
    out.push_str("-----BEGIN ");
    out.push_str(label);
    out.push_str("-----\n");
    for line in b64.as_bytes().chunks(64) {
        if let Ok(s) = std::str::from_utf8(line) {
            out.push_str(s);
            out.push('\n');
        }
    }
    out.push_str("-----END ");
    out.push_str(label);
    out.push_str("-----\n");
    out
}

pub(crate) fn format_named_group(group: NamedGroup) -> String {
    match group {
        NamedGroup::X25519MLKEM768 => "X25519MLKEM768".to_owned(),
        NamedGroup::X25519 => "X25519".to_owned(),
        NamedGroup::secp256r1 => "secp256r1".to_owned(),
        NamedGroup::secp384r1 => "secp384r1".to_owned(),
        other => format!("{other:?}"),
    }
}
