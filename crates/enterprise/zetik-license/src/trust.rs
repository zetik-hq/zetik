//! Two-tier trust chain: pinned Cold Root, delegated issuing keys, and `.zlic` verification.

// Rust guideline compliant 2026-12-11

use std::collections::{BTreeMap, BTreeSet};

use zetik_crypto::{CompositeVerifyingKey, SuiteId};

use crate::delegation::LicenseDelegationCertificate;
use crate::error::LicenseError;
use crate::wire::{suite_name, validate_id};
use crate::zlic::{LicensePayload, open_zlic, peek_issuer_key_id};

/// Largest number of delegation certificates one verifier holds.
pub const MAX_TRUSTED_DELEGATIONS: usize = 64;

/// How a verified license was anchored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustAnchor {
    /// Signed by a key delegated through the certificate with this `cert_id`.
    Delegated {
        /// Identifier of the delegation certificate.
        cert_id: String,
    },
    /// Signed by a directly pinned issuing key (tests and bootstrap only).
    DirectKey,
}

/// A `.zlic` whose signature chain verified; only [`LicenseVerifier`] creates one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedLicense {
    payload: LicensePayload,
    anchor: TrustAnchor,
}

impl VerifiedLicense {
    /// Returns the verified payload.
    #[must_use]
    pub const fn payload(&self) -> &LicensePayload {
        &self.payload
    }

    /// Returns how the license was anchored.
    #[must_use]
    pub const fn anchor(&self) -> &TrustAnchor {
        &self.anchor
    }
}

#[derive(Debug, Clone)]
enum Mode {
    ColdRoot {
        cold_root: CompositeVerifyingKey,
        delegations: BTreeMap<String, LicenseDelegationCertificate>,
    },
    Direct {
        key_id: String,
        key: CompositeVerifyingKey,
    },
}

/// Verifies `.zlic` files against a pinned trust anchor.
///
/// Production pins the offline Cold Root (`Ed25519 + SLH-DSA-SHA2-256s`) and imports
/// License Delegation Certificates. Tests may pin one issuing key directly.
#[derive(Debug, Clone)]
pub struct LicenseVerifier {
    mode: Mode,
}

impl LicenseVerifier {
    /// Creates a verifier pinned to the Cold Root.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::WrongKeySuite`] unless `cold_root` is
    /// `Ed25519 + SLH-DSA-SHA2-256s`.
    pub fn with_cold_root(cold_root: CompositeVerifyingKey) -> Result<Self, LicenseError> {
        require_suite(&cold_root, SuiteId::Ed25519SlhDsaSha2_256s)?;
        Ok(Self {
            mode: Mode::ColdRoot {
                cold_root,
                delegations: BTreeMap::new(),
            },
        })
    }

    /// Creates a verifier pinned directly to one issuing key, bypassing delegation.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::WrongKeySuite`] unless `key` is `Ed25519 + ML-DSA-87`, or
    /// [`LicenseError::InvalidField`] for a malformed `key_id`.
    pub fn with_direct_license_key(
        key_id: &str,
        key: CompositeVerifyingKey,
    ) -> Result<Self, LicenseError> {
        validate_id("issuer_key_id", key_id)?;
        require_suite(&key, SuiteId::Ed25519MlDsa87)?;
        Ok(Self {
            mode: Mode::Direct {
                key_id: key_id.to_owned(),
                key,
            },
        })
    }

    /// Verifies and stores a delegation certificate, replacing one with the same key id.
    ///
    /// # Errors
    ///
    /// Returns any [`LicenseDelegationCertificate::verify`] error, or
    /// [`LicenseError::InvalidState`] in direct-key mode or when the store is full.
    pub fn import_delegation(
        &mut self,
        bytes: &[u8],
    ) -> Result<LicenseDelegationCertificate, LicenseError> {
        let Mode::ColdRoot {
            cold_root,
            delegations,
        } = &mut self.mode
        else {
            return Err(LicenseError::InvalidState(
                "delegation certificates need a Cold Root verifier",
            ));
        };
        let cert = LicenseDelegationCertificate::verify(bytes, cold_root)?;
        if !delegations.contains_key(&cert.issuer_key_id)
            && delegations.len() >= MAX_TRUSTED_DELEGATIONS
        {
            return Err(LicenseError::InvalidState(
                "too many trusted delegation certificates",
            ));
        }
        delegations.insert(cert.issuer_key_id.clone(), cert.clone());
        Ok(cert)
    }

    /// Returns the issuing key ids revoked by any imported certificate.
    #[must_use]
    pub fn revoked_key_ids(&self) -> BTreeSet<String> {
        match &self.mode {
            Mode::ColdRoot { delegations, .. } => delegations
                .values()
                .flat_map(|cert| cert.revoked_key_ids.iter().cloned())
                .collect(),
            Mode::Direct { .. } => BTreeSet::new(),
        }
    }

    /// Verifies a `.zlic` file and returns its payload.
    ///
    /// The delegation window is checked at the license's `issued_at_utc`, not at the
    /// current time, so an expired certificate never invalidates licenses it issued.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::UnknownIssuerKey`], [`LicenseError::IssuerKeyRevoked`],
    /// [`LicenseError::DelegationNotYetValid`], [`LicenseError::DelegationExpired`],
    /// [`LicenseError::SignatureInvalid`], or a framing or schema error.
    pub fn verify(&self, zlic: &[u8]) -> Result<VerifiedLicense, LicenseError> {
        let issuer = peek_issuer_key_id(zlic)?;
        match &self.mode {
            Mode::Direct { key_id, key } => {
                if &issuer != key_id {
                    return Err(LicenseError::UnknownIssuerKey(issuer));
                }
                let payload = open_zlic(zlic, key)?;
                Ok(VerifiedLicense {
                    payload,
                    anchor: TrustAnchor::DirectKey,
                })
            }
            Mode::ColdRoot { delegations, .. } => {
                if self.revoked_key_ids().contains(&issuer) {
                    return Err(LicenseError::IssuerKeyRevoked(issuer));
                }
                let cert = delegations
                    .get(&issuer)
                    .ok_or_else(|| LicenseError::UnknownIssuerKey(issuer.clone()))?;
                let payload = open_zlic(zlic, &cert.delegate_verifying_key)?;
                cert.check_window(payload.issued_at_unix_ms)?;
                Ok(VerifiedLicense {
                    payload,
                    anchor: TrustAnchor::Delegated {
                        cert_id: cert.cert_id.clone(),
                    },
                })
            }
        }
    }
}

fn require_suite(key: &CompositeVerifyingKey, expected: SuiteId) -> Result<(), LicenseError> {
    if key.suite() == expected {
        Ok(())
    } else {
        Err(LicenseError::WrongKeySuite {
            expected: suite_name(expected),
            actual: key.suite().to_string(),
        })
    }
}
