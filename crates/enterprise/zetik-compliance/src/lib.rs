//! Four-Eyes 21 CFR Part 11 quality governance, GHS/CLP chemistry, and IQ/OQ reports.
//!
//! The crate provides the building blocks shared across the compliance stack:
//! - [`ApprovalManifest`]: the canonical approval statement, signed under
//!   [`zetik_crypto::Domain::TemplateApproval`] with an `Ed25519 + ML-DSA` composite key.
//! - [`compliance_diff`]: a fragment-resolved structural diff with exact `i64` micrometer boxes.
//! - [`ComplianceReport`]: a deterministic `PDF/A-2b` report, sealed under
//!   [`zetik_crypto::Domain::ComplianceReport`] as a [`SealedComplianceReport`].
//! - [`GhsEngine`]: CLP pictogram precedence, localized H/P/EUH phrases, UFI and pictogram
//!   size checks, and a compacting [`GhsPictogramGrid`] that never emits an empty diamond.
//! - [`generate_cyclonedx_sbom`]: a deterministic `CycloneDX` 1.6 SBOM of every Rust and
//!   frontend component, with Open Core classification, embedded as the Air-Gap
//!   [`SbomCatalog`] ([`embedded_sbom`]).
//! - [`sign_sbom`] and [`verify_sbom`]: a detached composite PQC envelope over an SBOM,
//!   signed under [`zetik_crypto::Domain::SbomRelease`].
//! - [`InstallationQualification`]: offline IQ probes (binary hash, signed release manifest,
//!   RAM, disk, local NTP, SBOM integrity), with a `NON-PRODUCTION` banner on dev builds.
//! - [`run_operational_qualification`]: the 45 sandboxed OQ checks, reported as a
//!   countersigned [`OperationalQualification`].

// Rust guideline compliant 2026-12-11

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

mod diff;
mod error;
mod ghs;
mod hex;
mod manifest;
mod qualification;
mod report;
mod sbom;

#[doc(inline)]
pub use diff::{BoundingBoxUm, ChangeCategory, ComplianceChange, ComplianceDiff, compliance_diff};
#[doc(inline)]
pub use error::ComplianceError;
#[doc(inline)]
pub use ghs::{
    ClassifiedHazard, GhsClassification, GhsDiagnostic, GhsEngine, GhsPictogram, GhsPictogramGrid,
    GhsPlacement, MAX_CONTAINER_VOLUME_ML, MaterializedGhsLabel, ResolvedPhrase, SdsInput,
    SignalWord, UfiDefect, minimum_pictogram_side_um, ufi_check_character, validate_ufi,
};
#[doc(inline)]
pub use manifest::{
    APPROVAL_MANIFEST_VERSION, ApprovalDecision, ApprovalManifest, ApprovalTargetKind,
    MIN_REGULATORY_REASON_CHARS, ReauthMethod, SignatureMeaning, SignedApprovalManifest,
};
#[doc(inline)]
pub use qualification::iq::{
    InstallationQualification, IqProbe, NON_PRODUCTION_BANNER, ProbeStatus, ReleaseEvidence,
    ReleaseManifest, probe_binary_sha512, probe_disk, probe_memory, probe_ntp,
    probe_release_manifest, probe_sbom_integrity,
};
#[doc(inline)]
pub use qualification::oq::{
    GovernanceOutcome, GovernanceSandbox, GovernanceScenario, OQ_CHECK_COUNT,
    OperationalQualification, OqCheck, run_operational_qualification,
};
#[doc(inline)]
pub use report::{ComplianceReport, MAX_REPORT_PAGES, ReportSection, SealedComplianceReport};
#[doc(inline)]
pub use sbom::catalog::{EMBEDDED_SBOM, SbomCatalog, SbomComponent, embedded_sbom};
#[doc(inline)]
pub use sbom::cyclonedx::{
    CLASSIFICATION_PROPERTY, COMMERCIAL_LICENSE_REF, COMMUNITY_LICENSE_ID, CYCLONEDX_SPEC_VERSION,
    ComponentClassification, ECOSYSTEM_PROPERTY, FirstPartyNpmPackage, SbomSources,
    generate_cyclonedx_sbom,
};
#[doc(inline)]
pub use sbom::envelope::{
    SBOM_ENVELOPE_VERSION, SbomCheck, SbomCheckKind, SbomCheckStatus, SbomSignatureEnvelope,
    SbomVerification, sign_sbom, verify_sbom,
};
#[doc(inline)]
pub use sbom::lockfile::{
    ComponentHash, Ecosystem, HashAlgorithm, LockedPackage, package_url, parse_cargo_lock,
    parse_pnpm_lock,
};
