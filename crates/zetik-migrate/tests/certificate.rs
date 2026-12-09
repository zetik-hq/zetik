//! Certificate model: campaign metadata and verdicts in, totals, conclusion and annex out.
//!
//! Every expected count below is worked out by hand from the captures listed in the test.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use zetik_migrate::{
    Certificate, CertificateCapture, CertificateOutcome, CertificateScope, CertificateSink,
    Equivalence, LegacyLanguage, Tolerances, build_certificate, parse_tspl, parse_zpl,
};

fn scope() -> CertificateScope {
    CertificateScope {
        campaign_id: "campaign-1".to_owned(),
        campaign_name: "Line 4 homologation".to_owned(),
        site: "site-lyon".to_owned(),
        opened_at: "2026-12-01T00:00:00.000Z".to_owned(),
        closed_at: "2026-12-09T00:00:00.000Z".to_owned(),
        issued_at: "2026-12-09T00:00:01.000Z".to_owned(),
        sinks: vec![CertificateSink {
            name: "line-4".to_owned(),
            tcp_port: 9100,
            dpi: 203,
            language: LegacyLanguage::Zpl,
        }],
    }
}

/// A carton label: the name changes from one capture to the next, the structure does not.
fn carton(hash: char, name: &str, dpi: u32, outcome: Equivalence) -> CertificateCapture {
    let zpl = format!("^XA^PW600^LL200^FO10,50^A0N,30,30^FD{name}^FS^XZ");
    capture(hash, dpi, outcome, zpl.as_bytes(), LegacyLanguage::Zpl)
}

/// A box label: a different command list, so a different label structure.
fn boxed(hash: char, outcome: Equivalence) -> CertificateCapture {
    capture(
        hash,
        203,
        outcome,
        b"^XA^FO20,20^GB100,4,4^FS^XZ",
        LegacyLanguage::Zpl,
    )
}

fn capture(
    hash: char,
    dpi: u32,
    outcome: Equivalence,
    bytes: &[u8],
    language: LegacyLanguage,
) -> CertificateCapture {
    CertificateCapture {
        sha256: hash.to_string().repeat(64),
        captured_at: "2026-12-02T00:00:00.000Z".to_owned(),
        dpi,
        outcome,
        stream: match language {
            LegacyLanguage::Zpl => parse_zpl(bytes),
            LegacyLanguage::Tspl => parse_tspl(bytes),
        },
    }
}

fn certificate_of(captures: Vec<CertificateCapture>) -> Certificate {
    build_certificate(scope(), Tolerances::default(), captures)
}

#[test]
fn totals_count_captures_structures_and_each_verdict() {
    let certificate = certificate_of(vec![
        carton('a', "John", 203, Equivalence::Equivalent),
        boxed('b', Equivalence::NotEquivalent),
        carton('c', "Mary", 203, Equivalence::Equivalent),
        boxed('d', Equivalence::Incomplete),
        carton('e', "Zoe", 203, Equivalence::Incomplete),
    ]);

    assert_eq!(certificate.totals.captures, 5);
    assert_eq!(certificate.totals.label_structures, 2);
    assert_eq!(certificate.totals.equivalent, 2);
    assert_eq!(certificate.totals.not_equivalent, 1);
    assert_eq!(certificate.totals.incomplete, 2);

    let cartons = &certificate.structures[0];
    assert_eq!(
        (cartons.index, cartons.captures, cartons.equivalent),
        (1, 3, 2)
    );
    assert_eq!((cartons.not_equivalent, cartons.incomplete), (0, 1));
    let boxes = &certificate.structures[1];
    assert_eq!((boxes.index, boxes.captures, boxes.equivalent), (2, 2, 0));
    assert_eq!((boxes.not_equivalent, boxes.incomplete), (1, 1));
}

#[test]
fn header_carries_versions_densities_tolerances_and_the_text_rule() {
    let certificate = certificate_of(vec![
        carton('a', "John", 300, Equivalence::Equivalent),
        boxed('b', Equivalence::Equivalent),
    ]);

    assert_eq!(certificate.scope, scope());
    assert_eq!(certificate.engine_version, env!("CARGO_PKG_VERSION"));
    assert_eq!(certificate.support_matrix_version, "1.1.0");
    assert_eq!(certificate.dpi, [203, 300]);
    assert_eq!(
        (
            certificate.tolerances.shape_dots,
            certificate.tolerances.text_dots
        ),
        (1, 2)
    );
    assert!(
        certificate.text_rule.contains("compared by bounding box"),
        "{}",
        certificate.text_rule
    );
    assert!(
        certificate
            .attestation
            .contains("No physical printer output was measured"),
        "{}",
        certificate.attestation
    );
}

#[test]
fn certified_only_when_every_capture_is_equivalent() {
    let all_equivalent = certificate_of(vec![
        carton('a', "John", 203, Equivalence::Equivalent),
        boxed('b', Equivalence::Equivalent),
    ]);
    assert_eq!(all_equivalent.outcome, CertificateOutcome::Certified);
    assert!(all_equivalent.is_certified());

    let one_not_equivalent = certificate_of(vec![
        carton('a', "John", 203, Equivalence::Equivalent),
        boxed('b', Equivalence::NotEquivalent),
    ]);
    assert_eq!(
        one_not_equivalent.outcome,
        CertificateOutcome::NotEstablished
    );
    assert!(!one_not_equivalent.is_certified());

    let one_incomplete = certificate_of(vec![
        carton('a', "John", 203, Equivalence::Equivalent),
        boxed('b', Equivalence::Incomplete),
    ]);
    assert!(!one_incomplete.is_certified());

    let empty = certificate_of(Vec::new());
    assert!(!empty.is_certified(), "no capture proves nothing");
    assert_eq!(empty.totals.captures, 0);
}

#[test]
fn serialized_model_says_certified_only_when_it_is() {
    let certified = certificate_of(vec![boxed('b', Equivalence::Equivalent)]);
    let json = serde_json::to_string(&certified).expect("serialize");
    assert!(json.contains(r#""outcome":"certified""#), "{json}");

    let refused = certificate_of(vec![boxed('b', Equivalence::Incomplete)]);
    let json = serde_json::to_string(&refused).expect("serialize");
    assert!(
        !json.to_ascii_lowercase().contains("certified"),
        "the word must not appear at all: {json}"
    );
    let back: Certificate = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, refused);
}

#[test]
fn annex_lists_the_hash_of_every_capture_in_recording_order() {
    let certificate = certificate_of(vec![
        carton('a', "John", 203, Equivalence::Equivalent),
        boxed('b', Equivalence::NotEquivalent),
        carton('c', "Mary", 203, Equivalence::Equivalent),
    ]);

    let annex: Vec<(&str, Equivalence, u32)> = certificate
        .annex
        .iter()
        .map(|entry| (entry.sha256.as_str(), entry.outcome, entry.structure))
        .collect();
    let (a, b, c) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
    assert_eq!(
        annex,
        [
            (a.as_str(), Equivalence::Equivalent, 1),
            (b.as_str(), Equivalence::NotEquivalent, 2),
            (c.as_str(), Equivalence::Equivalent, 1),
        ]
    );
    assert_eq!(certificate.annex[0].captured_at, "2026-12-02T00:00:00.000Z");
}

#[test]
fn sample_of_a_structure_is_a_failing_capture_when_there_is_one() {
    let certificate = certificate_of(vec![
        carton('a', "John", 203, Equivalence::Equivalent),
        carton('b', "Mary", 203, Equivalence::NotEquivalent),
        carton('c', "Zoe", 203, Equivalence::Incomplete),
        boxed('d', Equivalence::Equivalent),
        boxed('e', Equivalence::Equivalent),
    ]);

    assert_eq!(certificate.structures[0].sample_sha256, "b".repeat(64));
    assert_eq!(
        certificate.structures[0].sample_outcome,
        Equivalence::NotEquivalent
    );
    assert_eq!(certificate.structures[1].sample_sha256, "d".repeat(64));
    assert_eq!(
        certificate.structures[1].sample_outcome,
        Equivalence::Equivalent
    );
    assert!(certificate.structures[0].sample_layers.is_empty());
}

#[test]
fn one_structure_at_two_densities_and_two_languages_are_separate_structures() {
    let certificate = certificate_of(vec![
        carton('a', "John", 203, Equivalence::Equivalent),
        carton('b', "Mary", 300, Equivalence::Equivalent),
        capture(
            'c',
            203,
            Equivalence::Equivalent,
            b"SIZE 100 mm,50 mm\r\nCLS\r\nBAR 20,20,100,4\r\nPRINT 1\r\n",
            LegacyLanguage::Tspl,
        ),
    ]);

    let seen: Vec<(u32, LegacyLanguage, u32, u64)> = certificate
        .structures
        .iter()
        .map(|s| (s.index, s.language, s.dpi, s.captures))
        .collect();
    assert_eq!(
        seen,
        [
            (1, LegacyLanguage::Zpl, 203, 1),
            (2, LegacyLanguage::Zpl, 300, 1),
            (3, LegacyLanguage::Tspl, 203, 1),
        ]
    );
    assert_eq!(certificate.totals.label_structures, 3);
}
