//! License Delegation Certificate: Cold Root authorization of an operational issuing key.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use zetik_crypto::cbor::CborValue;
use zetik_crypto::{CompositeSigningKey, CompositeVerifyingKey, Domain, SuiteId};

use crate::error::LicenseError;
use crate::wire::{
    ArtifactKind, FieldReader, SLH_DSA_256S_SIGNATURE_LEN, id_array, suite_name, validate_id,
};

/// Eight-byte magic header that opens every License Delegation Certificate.
pub const DELEGATION_MAGIC: [u8; 8] = *b"ZTK\x01LDC\x00";

/// Largest accepted certificate, in bytes (the SLH-DSA signature alone is 29 857 bytes).
pub const MAX_DELEGATION_CERT_BYTES: usize = 64 * 1024;

/// Largest accepted number of entries in `revoked_key_ids`.
pub const MAX_REVOKED_KEY_IDS: usize = 256;

pub(crate) const DELEGATION_KIND: ArtifactKind = ArtifactKind {
    magic: &DELEGATION_MAGIC,
    suite: SuiteId::Ed25519SlhDsaSha2_256s,
    domain: Domain::LicenseDelegation,
    signature_len: SLH_DSA_256S_SIGNATURE_LEN,
    max_bytes: MAX_DELEGATION_CERT_BYTES,
};

const ALLOWED_KEYS: &[&str] = &[
    "cert_id",
    "issuer_key_id",
    "delegate_verifying_key",
    "not_before_utc",
    "not_after_utc",
    "revoked_key_ids",
];

/// Cold-Root-signed authorization of one `Ed25519 + ML-DSA-87` License Authority key.
///
/// Timestamps are Unix epoch milliseconds (UTC). `revoked_key_ids` lists operational
/// key ids that the verifier must refuse from now on, whichever certificate named them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenseDelegationCertificate {
    /// Unique certificate identifier.
    pub cert_id: String,
    /// Identifier that `.zlic` files carry in `issuer_key_id` to select this key.
    pub issuer_key_id: String,
    /// The delegated `Ed25519 + ML-DSA-87` verifying key.
    pub delegate_verifying_key: CompositeVerifyingKey,
    /// Start of the delegation window, in Unix milliseconds.
    pub not_before_unix_ms: i64,
    /// End of the delegation window, in Unix milliseconds.
    pub not_after_unix_ms: i64,
    /// Operational key ids revoked by this certificate.
    pub revoked_key_ids: Vec<String>,
}

impl LicenseDelegationCertificate {
    /// Signs the certificate with the Cold Root and returns its wire bytes.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::WrongKeySuite`] unless `cold_root` is
    /// `Ed25519 + SLH-DSA-SHA2-256s` and the delegate key is `Ed25519 + ML-DSA-87`, or
    /// [`LicenseError::InvalidField`] if a field violates the schema.
    pub fn sign(&self, cold_root: &CompositeSigningKey) -> Result<Vec<u8>, LicenseError> {
        self.validate()?;
        DELEGATION_KIND.seal(&self.to_cbor(), cold_root)
    }

    /// Verifies `bytes` against the pinned Cold Root and decodes the certificate.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::InputTooLarge`] above [`MAX_DELEGATION_CERT_BYTES`],
    /// [`LicenseError::SignatureInvalid`] on any signature failure, or a framing or
    /// schema error for malformed input.
    pub fn verify(bytes: &[u8], cold_root: &CompositeVerifyingKey) -> Result<Self, LicenseError> {
        let map = DELEGATION_KIND.open(bytes, cold_root)?;
        Self::from_cbor(map)
    }

    /// Returns whether `issued_at_unix_ms` lies inside the delegation window.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::DelegationNotYetValid`] or
    /// [`LicenseError::DelegationExpired`] when it lies outside.
    pub fn check_window(&self, issued_at_unix_ms: i64) -> Result<(), LicenseError> {
        if issued_at_unix_ms < self.not_before_unix_ms {
            Err(LicenseError::DelegationNotYetValid)
        } else if issued_at_unix_ms > self.not_after_unix_ms {
            Err(LicenseError::DelegationExpired)
        } else {
            Ok(())
        }
    }

    fn validate(&self) -> Result<(), LicenseError> {
        validate_id("cert_id", &self.cert_id)?;
        validate_id("issuer_key_id", &self.issuer_key_id)?;
        for revoked in &self.revoked_key_ids {
            validate_id("revoked_key_ids", revoked)?;
        }
        if self.revoked_key_ids.len() > MAX_REVOKED_KEY_IDS {
            return Err(LicenseError::InvalidField {
                field: "revoked_key_ids",
                reason: "has too many entries",
            });
        }
        if self.delegate_verifying_key.suite() != SuiteId::Ed25519MlDsa87 {
            return Err(LicenseError::WrongKeySuite {
                expected: suite_name(SuiteId::Ed25519MlDsa87),
                actual: self.delegate_verifying_key.suite().to_string(),
            });
        }
        if self.not_after_unix_ms <= self.not_before_unix_ms {
            return Err(LicenseError::InvalidField {
                field: "not_after_utc",
                reason: "must be later than not_before_utc",
            });
        }
        Ok(())
    }

    fn to_cbor(&self) -> CborValue {
        let mut map = BTreeMap::new();
        map.insert("cert_id".to_owned(), CborValue::Text(self.cert_id.clone()));
        map.insert(
            "issuer_key_id".to_owned(),
            CborValue::Text(self.issuer_key_id.clone()),
        );
        map.insert(
            "delegate_verifying_key".to_owned(),
            CborValue::Bytes(self.delegate_verifying_key.to_bytes()),
        );
        map.insert(
            "not_before_utc".to_owned(),
            CborValue::Integer(self.not_before_unix_ms),
        );
        map.insert(
            "not_after_utc".to_owned(),
            CborValue::Integer(self.not_after_unix_ms),
        );
        map.insert(
            "revoked_key_ids".to_owned(),
            id_array(&self.revoked_key_ids),
        );
        CborValue::Map(map)
    }

    fn from_cbor(map: BTreeMap<String, CborValue>) -> Result<Self, LicenseError> {
        let reader = FieldReader::new(map, ALLOWED_KEYS)?;
        let delegate_verifying_key = CompositeVerifyingKey::from_bytes(
            reader.bytes("delegate_verifying_key")?,
        )
        .map_err(|_| LicenseError::InvalidField {
            field: "delegate_verifying_key",
            reason: "is not a valid composite verifying key",
        })?;
        let cert = Self {
            cert_id: reader.id("cert_id")?,
            issuer_key_id: reader.id("issuer_key_id")?,
            delegate_verifying_key,
            not_before_unix_ms: reader.i64("not_before_utc")?,
            not_after_unix_ms: reader.i64("not_after_utc")?,
            revoked_key_ids: reader.id_list("revoked_key_ids", MAX_REVOKED_KEY_IDS)?,
        };
        cert.validate()?;
        Ok(cert)
    }
}
