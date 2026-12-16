//! Optical equivalence certificate: campaign metadata and verdicts in, a model out.
//!
//! The model is plain data. It holds no raster and does no I/O: the caller renders it
//! (the edge renders it to PDF) and stores the sample images beside it.
//!
//! The certificate reports what the comparator measured. Every verdict compares the
//! Zetik rendering with the reference raster of the in-house legacy interpreter; no
//! printed label is measured. [`ATTESTATION`] says so in the document itself.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};

use crate::comparator::{Equivalence, LayerResult, Tolerances};
use crate::grouping::group_by_structure;
use crate::language::LegacyLanguage;
use crate::parser::{LegacyStream, SUPPORT_MATRIX_VERSION};

/// Version of the comparison engine, printed in the certificate header.
pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Rule applied to text layers, in plain words.
pub const TEXT_RULE: &str = "Text is compared by bounding box: the box of each text block must match the \
     reference box within the text tolerance. Glyph shapes are not compared dot by dot.";

/// Statement of what the verdicts of a certificate measure.
pub const ATTESTATION: &str = "Each verdict compares the Zetik rendering of a captured legacy stream with the \
     reference raster drawn by the Zetik legacy interpreter. No physical printer output \
     was measured.";

/// One shadow sink of the campaign, as printed in the header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertificateSink {
    /// Name the administrator gave the sink.
    pub name: String,
    /// TCP port the sink listened on.
    pub tcp_port: u16,
    /// Print density of the sink, in dots per inch.
    pub dpi: u32,
    /// Printer language the sink captured.
    pub language: LegacyLanguage,
}

/// Campaign metadata printed in the certificate header.
///
/// Timestamps are opaque strings: the caller formats them, so the model reads no clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertificateScope {
    /// Identifier of the shadow campaign.
    pub campaign_id: String,
    /// Name of the shadow campaign.
    pub campaign_name: String,
    /// Site the campaign ran on.
    pub site: String,
    /// Instant the campaign opened.
    pub opened_at: String,
    /// Instant the campaign closed.
    pub closed_at: String,
    /// Instant the certificate is issued.
    pub issued_at: String,
    /// Shadow sinks of the campaign.
    pub sinks: Vec<CertificateSink>,
}

/// One shadow capture and its equivalence verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateCapture {
    /// `SHA-256` of the captured legacy stream, in lowercase hexadecimal.
    pub sha256: String,
    /// Instant the stream was captured.
    pub captured_at: String,
    /// Print density the stream was compared at, in dots per inch.
    pub dpi: u32,
    /// Verdict of the capture; a capture without a verdict is [`Equivalence::Incomplete`].
    pub outcome: Equivalence,
    /// Parsed legacy stream, used to find its label structure.
    pub stream: LegacyStream,
}

/// Capture counts of a campaign.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CertificateTotals {
    /// Captures of the campaign.
    pub captures: u64,
    /// Label structures the captures fall into.
    pub label_structures: u64,
    /// Captures with an equivalent verdict.
    pub equivalent: u64,
    /// Captures with a not equivalent verdict.
    pub not_equivalent: u64,
    /// Captures with an incomplete verdict.
    pub incomplete: u64,
}

/// Conclusion of a certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertificateOutcome {
    /// At least one capture, every capture equivalent, none incomplete.
    Certified,
    /// Equivalence is not established for every capture.
    NotEstablished,
}

/// One label structure of the campaign and its sample capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertificateStructure {
    /// Position of the structure in the certificate, starting at 1.
    pub index: u32,
    /// Printer language of the captures.
    pub language: LegacyLanguage,
    /// Print density the captures were compared at, in dots per inch.
    pub dpi: u32,
    /// Captures covered by this structure.
    pub captures: u64,
    /// Covered captures with an equivalent verdict.
    pub equivalent: u64,
    /// Covered captures with a not equivalent verdict.
    pub not_equivalent: u64,
    /// Covered captures with an incomplete verdict.
    pub incomplete: u64,
    /// `SHA-256` of the sample capture shown for this structure.
    pub sample_sha256: String,
    /// Verdict of the sample capture.
    pub sample_outcome: Equivalence,
    /// Layer table of the sample capture; empty until the caller fills it.
    pub sample_layers: Vec<LayerResult>,
}

/// One line of the hash annex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertificateAnnexEntry {
    /// `SHA-256` of the captured legacy stream.
    pub sha256: String,
    /// Instant the stream was captured.
    pub captured_at: String,
    /// Verdict of the capture.
    pub outcome: Equivalence,
    /// Index of the label structure that covers the capture.
    pub structure: u32,
}

/// Optical equivalence certificate of one closed shadow campaign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Certificate {
    /// Campaign metadata.
    pub scope: CertificateScope,
    /// Version of the comparison engine.
    pub engine_version: String,
    /// Version of the support matrix the legacy streams were parsed against.
    pub support_matrix_version: String,
    /// Print densities the captures were compared at, ascending.
    pub dpi: Vec<u32>,
    /// Tolerances of the comparison.
    pub tolerances: Tolerances,
    /// Rule applied to text layers, in plain words.
    pub text_rule: String,
    /// Statement of what the verdicts measure.
    pub attestation: String,
    /// Capture counts.
    pub totals: CertificateTotals,
    /// Conclusion drawn from the totals.
    pub outcome: CertificateOutcome,
    /// Label structures in order of first capture.
    pub structures: Vec<CertificateStructure>,
    /// Every capture of the campaign, in recording order.
    pub annex: Vec<CertificateAnnexEntry>,
}

impl Certificate {
    /// Returns `true` when every capture is equivalent and none is incomplete.
    ///
    /// A campaign without captures is not certified: it proves nothing.
    #[must_use]
    pub fn is_certified(&self) -> bool {
        self.outcome == CertificateOutcome::Certified
    }
}

/// Builds the certificate of a campaign from its metadata and capture verdicts.
///
/// Captures are grouped by label structure with [`group_by_structure`]; captures of one
/// structure compared at different print densities form separate structures. The sample
/// of a structure is its first capture that is not equivalent, or its first capture when
/// all are equivalent, so a failing structure shows a failing label.
///
/// # Examples
///
/// ```
/// use zetik_migrate::{
///     CertificateCapture, CertificateScope, Equivalence, Tolerances, build_certificate,
///     parse_zpl,
/// };
///
/// let scope = CertificateScope {
///     campaign_id: "c1".to_owned(),
///     campaign_name: "Line 4".to_owned(),
///     site: "site-lyon".to_owned(),
///     opened_at: "2026-12-01T00:00:00.000Z".to_owned(),
///     closed_at: "2026-12-09T00:00:00.000Z".to_owned(),
///     issued_at: "2026-12-09T00:00:00.000Z".to_owned(),
///     sinks: Vec::new(),
/// };
/// let capture = CertificateCapture {
///     sha256: "ab".repeat(32),
///     captured_at: "2026-12-02T00:00:00.000Z".to_owned(),
///     dpi: 203,
///     outcome: Equivalence::Equivalent,
///     stream: parse_zpl(b"^XA^FO20,20^GB100,4,4^FS^XZ"),
/// };
///
/// let certificate = build_certificate(scope, Tolerances::default(), vec![capture]);
/// assert!(certificate.is_certified());
/// assert_eq!(certificate.totals.label_structures, 1);
/// ```
#[must_use]
pub fn build_certificate(
    scope: CertificateScope,
    tolerances: Tolerances,
    captures: Vec<CertificateCapture>,
) -> Certificate {
    let mut streams = Vec::with_capacity(captures.len());
    let mut annex = Vec::with_capacity(captures.len());
    let mut densities = Vec::with_capacity(captures.len());
    let mut totals = CertificateTotals::default();
    for capture in captures {
        totals.captures += 1;
        *outcome_counter(
            capture.outcome,
            &mut totals.equivalent,
            &mut totals.not_equivalent,
            &mut totals.incomplete,
        ) += 1;
        streams.push(capture.stream);
        densities.push(capture.dpi);
        annex.push(CertificateAnnexEntry {
            sha256: capture.sha256,
            captured_at: capture.captured_at,
            outcome: capture.outcome,
            structure: 0,
        });
    }

    let mut structures: Vec<CertificateStructure> = Vec::new();
    for group in group_by_structure(&streams) {
        // Structures of this group, one per print density, in order of first capture.
        let mut by_density: Vec<(u32, usize)> = Vec::new();
        for position in group.streams {
            let (Some(entry), Some(&dpi)) = (annex.get_mut(position), densities.get(position))
            else {
                continue;
            };
            let slot = if let Some(&(_, slot)) = by_density.iter().find(|(d, _)| *d == dpi) {
                slot
            } else {
                let index = u32::try_from(structures.len() + 1).unwrap_or(u32::MAX);
                structures.push(CertificateStructure {
                    index,
                    language: streams
                        .get(position)
                        .map(|s| s.language)
                        .unwrap_or_default(),
                    dpi,
                    captures: 0,
                    equivalent: 0,
                    not_equivalent: 0,
                    incomplete: 0,
                    sample_sha256: entry.sha256.clone(),
                    sample_outcome: entry.outcome,
                    sample_layers: Vec::new(),
                });
                by_density.push((dpi, structures.len() - 1));
                structures.len() - 1
            };
            let Some(structure) = structures.get_mut(slot) else {
                continue;
            };
            entry.structure = structure.index;
            structure.captures += 1;
            *outcome_counter(
                entry.outcome,
                &mut structure.equivalent,
                &mut structure.not_equivalent,
                &mut structure.incomplete,
            ) += 1;
            if structure.sample_outcome == Equivalence::Equivalent
                && entry.outcome != Equivalence::Equivalent
            {
                structure.sample_sha256.clone_from(&entry.sha256);
                structure.sample_outcome = entry.outcome;
            }
        }
    }
    totals.label_structures = u64::try_from(structures.len()).unwrap_or(u64::MAX);

    densities.sort_unstable();
    densities.dedup();

    let certified = totals.captures > 0 && totals.equivalent == totals.captures;
    Certificate {
        scope,
        engine_version: ENGINE_VERSION.to_owned(),
        support_matrix_version: SUPPORT_MATRIX_VERSION.to_owned(),
        dpi: densities,
        tolerances,
        text_rule: TEXT_RULE.to_owned(),
        attestation: ATTESTATION.to_owned(),
        totals,
        outcome: if certified {
            CertificateOutcome::Certified
        } else {
            CertificateOutcome::NotEstablished
        },
        structures,
        annex,
    }
}

/// Picks the counter that matches `outcome`.
fn outcome_counter<'a>(
    outcome: Equivalence,
    equivalent: &'a mut u64,
    not_equivalent: &'a mut u64,
    incomplete: &'a mut u64,
) -> &'a mut u64 {
    match outcome {
        Equivalence::Equivalent => equivalent,
        Equivalence::NotEquivalent => not_equivalent,
        Equivalence::Incomplete => incomplete,
    }
}
