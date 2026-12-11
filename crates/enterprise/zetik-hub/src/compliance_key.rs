//! Encrypted-at-rest Compliance PQC Authority Key that signs Four-Eyes `ApprovalManifest`s,
//! seals qualification reports, and signs the embedded SBOM.

// Rust guideline compliant 2026-12-11

use std::fmt::{Debug, Formatter};
use std::sync::Arc;

use tokio_postgres::{Client, Transaction};
use zetik_compliance::{
    ApprovalManifest, ComplianceError, ComplianceReport, SbomSignatureEnvelope,
    SealedComplianceReport, SignedApprovalManifest, sign_sbom,
};
use zetik_crypto::{
    CompositeSigningKey, CompositeVerifyingKey, SuiteId, SymmetricKey, compute_content_hash,
    compute_sha256, decrypt_aead, encrypt_aead,
};

use crate::config::HubConfig;
use crate::error::HubError;
use crate::migrations::now_rfc3339;
use crate::store::{encode_hex, generate_random_bytes, map_pg_err};

/// AEAD associated data binding the encrypted compliance key seed to its purpose.
const COMPLIANCE_KEY_AAD: &[u8] = b"zetik-hub-compliance-key-v1";

/// Composite suite used for newly bootstrapped Compliance PQC Authority Keys.
const COMPLIANCE_KEY_SUITE: SuiteId = SuiteId::Ed25519MlDsa65;

/// Composite suite of the SBOM signing key derived from the compliance seed.
///
/// SBOM envelopes require a release-grade suite (`ML-DSA-87` or `SLH-DSA`).
const SBOM_KEY_SUITE: SuiteId = SuiteId::Ed25519MlDsa87;

/// Derivation label separating the SBOM signing seed from the compliance seed.
const SBOM_KEY_DERIVATION_LABEL: &[u8] = b"zetik-hub-sbom-signing-key-v1";

/// Advisory lock key serializing compliance key bootstrap across concurrent Hub instances.
///
/// Derived from ASCII `ZTKHCMP1` (`0x5A54_4B48_434D_5031`).
const COMPLIANCE_KEY_ADVISORY_LOCK_KEY: i64 = 0x5A54_4B48_434D_5031;

/// HSM-ready abstraction over the Compliance PQC Authority Key.
pub trait ComplianceSigner: Send + Sync + Debug {
    /// Returns the stable key identifier recorded in every signed manifest.
    fn key_id(&self) -> &str;

    /// Returns the public composite verifying key.
    fn verifying_key(&self) -> CompositeVerifyingKey;

    /// Signs one canonical `ApprovalManifest`.
    ///
    /// # Errors
    ///
    /// Returns [`ComplianceError`] if the manifest is invalid or signing fails.
    fn sign_manifest(
        &self,
        manifest: &ApprovalManifest,
    ) -> Result<SignedApprovalManifest, ComplianceError>;

    /// Renders `report` as `PDF/A-2b` and seals the bytes under `Domain::ComplianceReport`.
    ///
    /// # Errors
    ///
    /// Returns [`ComplianceError`] if the report text is invalid or signing fails.
    fn seal_report(
        &self,
        report: &ComplianceReport,
    ) -> Result<SealedComplianceReport, ComplianceError>;

    /// Returns the verifying key of the SBOM signing key.
    fn sbom_verifying_key(&self) -> CompositeVerifyingKey;

    /// Signs `CycloneDX` SBOM bytes into a detached PQC envelope.
    ///
    /// # Errors
    ///
    /// Returns [`ComplianceError`] if signing fails.
    fn sign_sbom(&self, sbom: &[u8]) -> Result<SbomSignatureEnvelope, ComplianceError>;

    /// Returns the AEAD nonce and ciphertext this signer's seed was decrypted from.
    ///
    /// `None` for a signer whose key never leaves its device (an HSM backend).
    fn sealed_seed(&self) -> Option<(&[u8; 12], &[u8])> {
        None
    }
}

/// Software composite signer whose 64-byte seed is AEAD-encrypted under the Hub master key.
pub struct EncryptedCompositeComplianceSigner {
    key_id: String,
    key: CompositeSigningKey,
    sbom_key: CompositeSigningKey,
    seed_nonce: [u8; 12],
    seed_ciphertext: Vec<u8>,
}

impl Debug for EncryptedCompositeComplianceSigner {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncryptedCompositeComplianceSigner")
            .field("key_id", &self.key_id)
            .field("suite", &self.key.suite())
            .field("key", &"[REDACTED]")
            .field("sbom_key", &"[REDACTED]")
            .field("seed_nonce", &"[REDACTED]")
            .field("seed_ciphertext", &"[REDACTED]")
            .finish()
    }
}

impl EncryptedCompositeComplianceSigner {
    /// Generates a fresh composite key and encrypts its seed with `master_key`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Internal`] if randomness, key derivation, or AEAD encryption fails.
    pub fn generate(master_key: &SymmetricKey) -> Result<Self, HubError> {
        let seed = generate_random_bytes::<64>()?;
        let key = CompositeSigningKey::from_seed(COMPLIANCE_KEY_SUITE, &seed)
            .map_err(|err| HubError::Internal(format!("derive compliance key: {err}")))?;
        let seed_nonce = generate_random_bytes::<12>()?;
        let seed_ciphertext = encrypt_aead(master_key, &seed_nonce, COMPLIANCE_KEY_AAD, seed)
            .map_err(|err| HubError::Internal(format!("encrypt compliance key: {err}")))?;
        let key_id = derive_key_id(&key.verifying_key());
        let sbom_key = derive_sbom_key(&seed)?;
        Ok(Self {
            key_id,
            key,
            sbom_key,
            seed_nonce,
            seed_ciphertext,
        })
    }

    /// Decrypts a persisted compliance key seed.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Internal`] if AEAD authentication or key derivation fails.
    pub fn from_encrypted(
        master_key: &SymmetricKey,
        suite: SuiteId,
        seed_nonce: [u8; 12],
        seed_ciphertext: Vec<u8>,
    ) -> Result<Self, HubError> {
        let plaintext = decrypt_aead(
            master_key,
            &seed_nonce,
            COMPLIANCE_KEY_AAD,
            &seed_ciphertext,
        )
        .map_err(|err| HubError::Internal(format!("decrypt compliance key: {err}")))?;
        let seed: [u8; 64] = plaintext
            .as_slice()
            .try_into()
            .map_err(|_| HubError::Internal("compliance key seed must be 64 bytes".to_owned()))?;
        let key = CompositeSigningKey::from_seed(suite, &seed)
            .map_err(|err| HubError::Internal(format!("derive compliance key: {err}")))?;
        let key_id = derive_key_id(&key.verifying_key());
        let sbom_key = derive_sbom_key(&seed)?;
        Ok(Self {
            key_id,
            key,
            sbom_key,
            seed_nonce,
            seed_ciphertext,
        })
    }
}

impl ComplianceSigner for EncryptedCompositeComplianceSigner {
    fn key_id(&self) -> &str {
        &self.key_id
    }

    fn verifying_key(&self) -> CompositeVerifyingKey {
        self.key.verifying_key()
    }

    fn sign_manifest(
        &self,
        manifest: &ApprovalManifest,
    ) -> Result<SignedApprovalManifest, ComplianceError> {
        manifest.sign(&self.key)
    }

    fn seal_report(
        &self,
        report: &ComplianceReport,
    ) -> Result<SealedComplianceReport, ComplianceError> {
        report.seal(&self.key)
    }

    fn sbom_verifying_key(&self) -> CompositeVerifyingKey {
        self.sbom_key.verifying_key()
    }

    fn sign_sbom(&self, sbom: &[u8]) -> Result<SbomSignatureEnvelope, ComplianceError> {
        sign_sbom(sbom, &self.sbom_key)
    }

    fn sealed_seed(&self) -> Option<(&[u8; 12], &[u8])> {
        Some((&self.seed_nonce, &self.seed_ciphertext))
    }
}

/// Derives the `ML-DSA-87` SBOM signing key as `SHA-512(label || seed)`.
fn derive_sbom_key(seed: &[u8; 64]) -> Result<CompositeSigningKey, HubError> {
    let mut material = Vec::with_capacity(SBOM_KEY_DERIVATION_LABEL.len() + seed.len());
    material.extend_from_slice(SBOM_KEY_DERIVATION_LABEL);
    material.extend_from_slice(seed);
    let sbom_seed = compute_content_hash(&material).into_bytes();
    CompositeSigningKey::from_seed(SBOM_KEY_SUITE, &sbom_seed)
        .map_err(|err| HubError::Internal(format!("derive SBOM signing key: {err}")))
}

/// Derives `ckey_<hex16>` from the `SHA-256` of the serialized verifying key.
fn derive_key_id(verifying_key: &CompositeVerifyingKey) -> String {
    let digest = compute_sha256(verifying_key.to_bytes());
    format!("ckey_{}", encode_hex(&digest[..16]))
}

/// Loads the ACTIVE compliance key or bootstraps and persists a new one.
pub(crate) async fn initialize_compliance_key(
    client: &mut Client,
    config: &HubConfig,
) -> Result<Arc<dyn ComplianceSigner>, HubError> {
    let master_key_bytes = config.ca_master_key.ok_or_else(|| {
        HubError::InvalidInput(
            "ca_master_key is required to initialize the compliance key".to_owned(),
        )
    })?;
    let master_key = SymmetricKey::from_bytes(master_key_bytes);

    let tx = client
        .transaction()
        .await
        .map_err(|err| HubError::Database(format!("begin compliance key tx: {err}")))?;
    tx.execute(
        "SELECT pg_advisory_xact_lock($1)",
        &[&COMPLIANCE_KEY_ADVISORY_LOCK_KEY],
    )
    .await
    .map_err(|err| HubError::Database(format!("acquire compliance key lock: {err}")))?;

    let existing = tx
        .query_opt(
            "SELECT suite_id, seed_nonce, seed_ciphertext
             FROM hub_compliance_keys WHERE status = 'ACTIVE'",
            &[],
        )
        .await
        .map_err(map_pg_err)?;

    let signer = if let Some(row) = existing {
        let suite_raw: i32 = row.get(0);
        let suite = u8::try_from(suite_raw)
            .ok()
            .and_then(|b| SuiteId::from_byte(b).ok())
            .ok_or_else(|| HubError::Internal(format!("unknown compliance suite {suite_raw}")))?;
        let nonce_vec: Vec<u8> = row.get(1);
        let nonce: [u8; 12] = nonce_vec
            .as_slice()
            .try_into()
            .map_err(|_| HubError::Internal("compliance key nonce must be 12 bytes".to_owned()))?;
        EncryptedCompositeComplianceSigner::from_encrypted(&master_key, suite, nonce, row.get(2))?
    } else {
        let signer = EncryptedCompositeComplianceSigner::generate(&master_key)?;
        persist_signer_in_tx(&tx, &signer).await?;
        signer
    };

    tx.commit()
        .await
        .map_err(|err| HubError::Database(format!("commit compliance key tx: {err}")))?;
    Ok(Arc::new(signer))
}

async fn persist_signer_in_tx(
    tx: &Transaction<'_>,
    signer: &EncryptedCompositeComplianceSigner,
) -> Result<(), HubError> {
    let suite_id = i32::from(signer.key.suite().as_byte());
    tx.execute(
        "INSERT INTO hub_compliance_keys
            (key_id, suite_id, seed_nonce, seed_ciphertext, verifying_key, status, created_at)
         VALUES ($1, $2, $3, $4, $5, 'ACTIVE', $6)",
        &[
            &signer.key_id,
            &suite_id,
            &signer.seed_nonce.as_slice(),
            &signer.seed_ciphertext,
            &signer.key.verifying_key().to_bytes(),
            &now_rfc3339(),
        ],
    )
    .await
    .map_err(map_pg_err)?;
    Ok(())
}
