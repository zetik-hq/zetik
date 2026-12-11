//! `CycloneDX` 1.6 software bill of materials: lockfile readers, the deterministic
//! generator, the embedded Air-Gap catalog, and the detached PQC signature envelope.

// Rust guideline compliant 2026-12-10

pub(crate) mod catalog;
pub(crate) mod cyclonedx;
pub(crate) mod envelope;
pub(crate) mod lockfile;
