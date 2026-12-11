//! One-click Installation and Operational Qualification (IQ/OQ) for 21 CFR Part 11 audits.

// Rust guideline compliant 2026-12-11

pub(crate) mod iq;
pub(crate) mod oq;

use crate::report::ReportSection;

/// Builds the wet-ink countersignature block printed at the end of every qualification report.
pub(crate) fn countersignature_section() -> ReportSection {
    let mut lines =
        vec!["This report is valid only once countersigned by both signatories below.".to_owned()];
    for role in ["Qualified Person", "Quality Director"] {
        lines.push(String::new());
        lines.push(format!("{role} - Name: ________________________________"));
        lines.push(format!("{role} - Signature: ___________________________"));
        lines.push(format!("{role} - Date (UTC): __________________________"));
    }
    ReportSection {
        heading: "Countersignature".to_owned(),
        lines,
    }
}
