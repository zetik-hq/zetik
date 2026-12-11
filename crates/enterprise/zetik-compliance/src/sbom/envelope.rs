//! Detached composite PQC signature envelope for a `CycloneDX` SBOM.
//!
//! Wire layout, all integers big-endian:
//!
//! | Field              | Size     | Content                                    |
//! |--------------------|----------|--------------------------------------------|
//! | magic              | 8        | `ZTK-SBOM`                                 |
//! | version            | 1        | [`SBOM_ENVELOPE_VERSION`]                  |
//! | suite              | 1        | [`SuiteId`] byte                           |
//! | domain length      | 2        | `u16`                                      |
//! | domain             | variable | `zetik.v1.sig.sbom-release`                |
//! | SBOM digest        | 64       | SHA-512 of the SBOM bytes                  |
//! | signature length   | 4        | `u32`                                      |
//! | signature          | variable | [`CompositeSignature::to_bytes`]           |
//!
//! The signature covers the SBOM bytes under [`Domain::SbomRelease`]. The suite,
//! domain, and digest fields duplicate signed context so that a verifier can name
//! the exact field that was tampered with before running the costly PQ check.

// Rust guideline compliant 2026-12-10

use serde::Serialize;
use serde::ser::SerializeStruct;
use zetik_crypto::{
    CONTENT_HASH_LEN, CompositeSignature, CompositeSigningKey, CompositeVerifyingKey, ContentHash,
    Domain, SuiteId, compute_content_hash,
};

use crate::error::ComplianceError;

/// Version byte of the SBOM signature envelope wire format.
pub const SBOM_ENVELOPE_VERSION: u8 = 0x01;

const MAGIC: &[u8; 8] = b"ZTK-SBOM";

/// Detached signature over a `CycloneDX` SBOM, signed under [`Domain::SbomRelease`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbomSignatureEnvelope {
    sbom_sha512: ContentHash,
    signature: CompositeSignature,
}

impl SbomSignatureEnvelope {
    /// Returns the composite suite of the signature.
    #[must_use]
    pub const fn suite(&self) -> SuiteId {
        self.signature.suite()
    }

    /// Returns the SHA-512 digest of the signed SBOM bytes.
    #[must_use]
    pub const fn sbom_sha512(&self) -> &ContentHash {
        &self.sbom_sha512
    }

    /// Returns the composite signature.
    #[must_use]
    pub const fn signature(&self) -> &CompositeSignature {
        &self.signature
    }

    /// Encodes the envelope in its self-describing wire form.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let domain = Domain::SbomRelease.as_bytes();
        let signature = self.signature.to_bytes();
        let mut out = Vec::with_capacity(
            MAGIC.len() + 4 + domain.len() + CONTENT_HASH_LEN + 4 + signature.len(),
        );
        out.extend_from_slice(MAGIC);
        out.push(SBOM_ENVELOPE_VERSION);
        out.push(self.suite().as_byte());
        out.extend_from_slice(&length_u16(domain.len()).to_be_bytes());
        out.extend_from_slice(domain);
        out.extend_from_slice(self.sbom_sha512.as_bytes());
        out.extend_from_slice(&length_u32(signature.len()).to_be_bytes());
        out.extend_from_slice(&signature);
        out
    }

    /// Parses and fully validates an envelope's structure, suite, and domain.
    ///
    /// This does not check the signature; use [`verify_sbom`] for that.
    ///
    /// # Errors
    /// Returns [`ComplianceError::InvalidSbom`] when the envelope is malformed, carries a
    /// suite other than ML-DSA-87 or SLH-DSA-256s, or a domain other than `SbomRelease`.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ComplianceError> {
        let raw = RawEnvelope::parse(bytes)
            .ok_or_else(|| ComplianceError::InvalidSbom("malformed SBOM envelope".to_owned()))?;
        if raw.checked_suite().is_none() {
            return Err(ComplianceError::InvalidSbom(
                "SBOM envelope suite is not accepted".to_owned(),
            ));
        }
        if raw.domain != Domain::SbomRelease.as_bytes() {
            return Err(ComplianceError::InvalidSbom(
                "SBOM envelope domain is not sbom-release".to_owned(),
            ));
        }
        let signature = CompositeSignature::from_bytes(raw.signature)?;
        Ok(Self {
            sbom_sha512: ContentHash::from_bytes(raw.digest),
            signature,
        })
    }
}

/// Signs `sbom` with a composite key under [`Domain::SbomRelease`].
///
/// # Errors
/// Returns [`ComplianceError::UnsupportedSuite`] unless the key uses
/// [`SuiteId::Ed25519MlDsa87`] or [`SuiteId::Ed25519SlhDsaSha2_256s`], or
/// [`ComplianceError::Crypto`] when signing fails.
pub fn sign_sbom(
    sbom: &[u8],
    key: &CompositeSigningKey,
) -> Result<SbomSignatureEnvelope, ComplianceError> {
    let suite = key.suite();
    if !is_release_suite(suite) {
        return Err(ComplianceError::UnsupportedSuite(suite));
    }
    let signature = key.sign(Domain::SbomRelease, sbom)?;
    Ok(SbomSignatureEnvelope {
        sbom_sha512: compute_content_hash(sbom),
        signature,
    })
}

/// One verification step of [`verify_sbom`], in execution order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SbomCheckKind {
    /// Magic, version, and length fields are well-formed with no trailing bytes.
    EnvelopeFormat,
    /// The suite is ML-DSA-87 or SLH-DSA-256s and matches the signature's suite byte.
    SuiteId,
    /// The domain context is `zetik.v1.sig.sbom-release`.
    DomainContext,
    /// The SHA-512 of the SBOM bytes equals the recorded digest.
    SbomDigest,
    /// The verifying key uses the envelope suite.
    VerifyingKey,
    /// Both the classical and the post-quantum signature halves verify.
    Signature,
}

/// Outcome of one [`SbomCheckKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SbomCheckStatus {
    /// The check passed.
    Passed,
    /// The check failed; verification stopped here.
    Failed,
    /// An earlier check failed, so this one did not run.
    NotRun,
}

/// Status of one verification step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct SbomCheck {
    /// Verification step.
    pub kind: SbomCheckKind,
    /// Outcome of the step.
    pub status: SbomCheckStatus,
}

/// Per-check result of [`verify_sbom`]; serializes as `{"checks":[...],"valid":bool}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbomVerification {
    /// Every check in execution order.
    pub checks: Vec<SbomCheck>,
}

impl SbomVerification {
    /// Returns `true` when every check passed.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.checks.is_empty()
            && self
                .checks
                .iter()
                .all(|check| check.status == SbomCheckStatus::Passed)
    }
}

impl Serialize for SbomVerification {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("SbomVerification", 2)?;
        state.serialize_field("checks", &self.checks)?;
        state.serialize_field("valid", &self.is_valid())?;
        state.end()
    }
}

const CHECK_ORDER: [SbomCheckKind; 6] = [
    SbomCheckKind::EnvelopeFormat,
    SbomCheckKind::SuiteId,
    SbomCheckKind::DomainContext,
    SbomCheckKind::SbomDigest,
    SbomCheckKind::VerifyingKey,
    SbomCheckKind::Signature,
];

/// Verifies a detached SBOM envelope against `sbom` and a pinned verifying key.
///
/// Checks run in [`SbomCheckKind`] order and stop at the first failure, so a 1-bit
/// change in the SBOM, the suite, the domain, or either signature half is reported
/// at the step that owns that field. Signature verification is always over the
/// SBOM bytes, never over the recorded digest.
#[must_use]
pub fn verify_sbom(
    sbom: &[u8],
    envelope: &[u8],
    verifying_key: &CompositeVerifyingKey,
) -> SbomVerification {
    let failed_at = first_failure(sbom, envelope, verifying_key);
    let checks = CHECK_ORDER
        .iter()
        .enumerate()
        .map(|(index, &kind)| SbomCheck {
            kind,
            status: match failed_at {
                Some(failed) if index == failed => SbomCheckStatus::Failed,
                Some(failed) if index > failed => SbomCheckStatus::NotRun,
                _ => SbomCheckStatus::Passed,
            },
        })
        .collect();
    SbomVerification { checks }
}

/// Returns the index in [`CHECK_ORDER`] of the first failing check.
fn first_failure(
    sbom: &[u8],
    envelope: &[u8],
    verifying_key: &CompositeVerifyingKey,
) -> Option<usize> {
    let Some(raw) = RawEnvelope::parse(envelope) else {
        return Some(0);
    };
    let Some(suite) = raw.checked_suite() else {
        return Some(1);
    };
    if raw.domain != Domain::SbomRelease.as_bytes() {
        return Some(2);
    }
    if compute_content_hash(sbom).as_bytes() != &raw.digest {
        return Some(3);
    }
    if verifying_key.suite() != suite {
        return Some(4);
    }
    let verified = CompositeSignature::from_bytes(raw.signature)
        .and_then(|signature| verifying_key.verify(Domain::SbomRelease, sbom, &signature));
    verified.is_err().then_some(5)
}

const fn is_release_suite(suite: SuiteId) -> bool {
    matches!(
        suite,
        SuiteId::Ed25519MlDsa87 | SuiteId::Ed25519SlhDsaSha2_256s
    )
}

/// Structurally parsed envelope whose suite and domain are not yet trusted.
struct RawEnvelope<'a> {
    suite: u8,
    domain: &'a [u8],
    digest: [u8; CONTENT_HASH_LEN],
    signature: &'a [u8],
}

impl<'a> RawEnvelope<'a> {
    fn parse(bytes: &'a [u8]) -> Option<Self> {
        let rest = bytes.strip_prefix(MAGIC.as_slice())?;
        let (&version, rest) = rest.split_first()?;
        if version != SBOM_ENVELOPE_VERSION {
            return None;
        }
        let (&suite, rest) = rest.split_first()?;
        let (domain_len, rest) = rest.split_first_chunk::<2>()?;
        let (domain, rest) = rest.split_at_checked(usize::from(u16::from_be_bytes(*domain_len)))?;
        let (digest, rest) = rest.split_first_chunk::<CONTENT_HASH_LEN>()?;
        let (signature_len, signature) = rest.split_first_chunk::<4>()?;
        let signature_len = usize::try_from(u32::from_be_bytes(*signature_len)).ok()?;
        if signature.len() != signature_len || signature.is_empty() {
            return None;
        }
        Some(Self {
            suite,
            domain,
            digest: *digest,
            signature,
        })
    }

    /// Returns the suite when it is a release suite equal to the signature's suite byte.
    fn checked_suite(&self) -> Option<SuiteId> {
        let suite = SuiteId::from_byte(self.suite).ok()?;
        (is_release_suite(suite) && self.signature.first() == Some(&self.suite)).then_some(suite)
    }
}

fn length_u16(len: usize) -> u16 {
    u16::try_from(len).unwrap_or(u16::MAX)
}

fn length_u32(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}
