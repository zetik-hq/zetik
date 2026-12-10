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

// Rust guideline compliant 2026-12-10

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

mod diff;
mod error;
mod ghs;
mod hex;
mod manifest;
mod report;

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
pub use report::{ComplianceReport, ReportSection, SealedComplianceReport};
