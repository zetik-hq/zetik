//! Error type shared by the compliance building blocks.

// Rust guideline compliant 2026-12-10

use zetik_crypto::{CryptoError, SuiteId};

use crate::ghs::GhsDiagnostic;

/// Failure raised by approval manifests, structural diffs, report composition, and SBOMs.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ComplianceError {
    /// A manifest field violates the canonical `ApprovalManifest` rules.
    #[error("invalid approval manifest: {0}")]
    InvalidManifest(String),
    /// Manifest bytes parse but are not the canonical sorted-key encoding.
    #[error("approval manifest bytes are not canonical")]
    NonCanonicalManifest,
    /// The key suite is not an `Ed25519 + ML-DSA` composite signature suite.
    #[error("unsupported compliance signature suite {0}")]
    UnsupportedSuite(SuiteId),
    /// A label document could not be resolved or validated before diffing.
    #[error("invalid label document: {0}")]
    InvalidDocument(String),
    /// A compliance report could not be composed or its seal is malformed.
    #[error("invalid compliance report: {0}")]
    InvalidReport(String),
    /// A GHS / CLP label request violates the regulation; every defect is listed.
    #[error("GHS/CLP label is not compliant: {} defect(s)", .0.len())]
    GhsNonCompliant(Vec<GhsDiagnostic>),
    /// A GHS phrase language pack is malformed or out of bounds.
    #[error("invalid GHS language pack: {0}")]
    InvalidLanguagePack(String),
    /// A lockfile, `CycloneDX` SBOM, or SBOM signature envelope is malformed.
    #[error("invalid SBOM: {0}")]
    InvalidSbom(String),
    /// Signing or verification failed inside `zetik-crypto`.
    #[error(transparent)]
    Crypto(#[from] CryptoError),
}
