//! Integration tests for the sealed `PDF/A-2b` compliance report composer.

// Rust guideline compliant 2026-12-10

use miniz_oxide::inflate::decompress_to_vec_zlib;
use zetik_compliance::{
    ComplianceError, ComplianceReport, MAX_REPORT_PAGES, ReportSection, SealedComplianceReport,
};
use zetik_crypto::{CompositeSignature, CompositeSigningKey, CryptoError, Domain, SuiteId};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<ComplianceReport>();
    assert_send_sync::<ReportSection>();
    assert_send_sync::<SealedComplianceReport>();
};

fn section(heading: &str, lines: impl IntoIterator<Item = String>) -> ReportSection {
    ReportSection {
        heading: heading.to_owned(),
        lines: lines.into_iter().collect(),
    }
}

fn sample_report() -> ComplianceReport {
    ComplianceReport {
        title: "Template change control <QA & RA>".to_owned(),
        banner: None,
        sections: vec![section(
            "Structural diff",
            [
                "layers.title.x_um: 10000 -> 10001".to_owned(),
                "computed.best_before: date_add(produced_on, 31)".to_owned(),
            ],
        )],
    }
}

#[expect(clippy::expect_used, reason = "test helper")]
fn compose(report: &ComplianceReport) -> Vec<u8> {
    report.to_pdf_a2b().expect("report composes")
}

#[expect(clippy::expect_used, reason = "test helper")]
fn signing_key(suite: SuiteId, seed_byte: u8) -> CompositeSigningKey {
    CompositeSigningKey::from_seed(suite, &[seed_byte; 64]).expect("deterministic keygen")
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Inflates every zlib-compressed `stream ... endstream` payload.
fn inflated_streams(pdf: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(start) = find(&pdf[pos..], b"stream\n") {
        let data_start = pos + start + b"stream\n".len();
        let Some(len) = find(&pdf[data_start..], b"\nendstream") else {
            break;
        };
        if let Ok(inflated) = decompress_to_vec_zlib(&pdf[data_start..data_start + len]) {
            out.push(inflated);
        }
        pos = data_start + len + b"\nendstream".len();
    }
    out
}

fn page_count(pdf: &[u8]) -> usize {
    let text = String::from_utf8_lossy(pdf);
    let start = text.find("/Count ").map(|at| at + "/Count ".len());
    start
        .and_then(|at| {
            text[at..]
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|n| n.parse().ok())
        })
        .unwrap_or(0)
}

#[test]
fn report_is_byte_deterministic_pdf_a2b_with_binary_marker() {
    let pdf = compose(&sample_report());
    assert_eq!(pdf, compose(&sample_report()));
    assert!(pdf.starts_with(b"%PDF-1.7\n%"));
    assert_eq!(&pdf[10..14], &[0xE2, 0xE3, 0xCF, 0xD3]);
    assert!(pdf.ends_with(b"%%EOF") || pdf.ends_with(b"%%EOF\n"));
}

#[test]
fn report_embeds_flate_srgb_output_intent_and_unfiltered_xmp() {
    let pdf = compose(&sample_report());
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/OutputIntents"));
    assert!(text.contains("/S /GTS_PDFA1"));
    assert!(text.contains("/OutputConditionIdentifier (sRGB IEC61966-2.1)"));
    assert!(text.contains("/DestOutputProfile"));
    assert!(text.contains("/Type /Metadata"));

    // XMP sits in the file as plain text, so it carries no filter.
    assert!(text.contains("<pdfaid:part>2</pdfaid:part>"));
    assert!(text.contains("<pdfaid:conformance>B</pdfaid:conformance>"));
    assert!(text.contains("Template change control &lt;QA &amp; RA&gt;"));
    let xmp_at = find(&pdf, b"<?xpacket begin").expect("raw XMP packet");
    // Slice the raw bytes: lossy UTF-8 decoding shifts offsets past binary data.
    let metadata_dict = String::from_utf8_lossy(&pdf[..xmp_at]);
    let dict_start = metadata_dict.rfind("<<").expect("metadata dictionary");
    assert!(!metadata_dict[dict_start..].contains("/Filter"));

    let icc = inflated_streams(&pdf)
        .into_iter()
        .find(|s| s.len() >= 128 && &s[36..40] == b"acsp")
        .expect("Flate-compressed ICC profile");
    assert_eq!(&icc[16..20], b"RGB ");
    assert_eq!(
        u32::from_be_bytes([icc[0], icc[1], icc[2], icc[3]]) as usize,
        icc.len()
    );
}

#[test]
fn report_text_is_vector_outlines_without_any_font_resource() {
    let pdf = compose(&sample_report());
    let text = String::from_utf8_lossy(&pdf);
    for forbidden in ["/Font", "/Type1", "/BaseFont", "/FontFile"] {
        assert!(!text.contains(forbidden), "unexpected {forbidden}");
    }
    let content: Vec<u8> = inflated_streams(&pdf).concat();
    let content = String::from_utf8_lossy(&content);
    assert!(content.contains(" c\n"), "glyph Bézier curves");
    assert!(content.contains("\nf\n"), "filled glyph paths");
    assert!(!content.contains("Tj"), "no text-showing operators");
}

#[test]
fn banner_marks_every_page_as_non_production() {
    let plain = compose(&sample_report());
    let mut report = sample_report();
    report.banner = Some("NOT FOR PRODUCTION USE".to_owned());
    let bannered = compose(&report);

    assert_ne!(plain, bannered);
    let content: Vec<u8> = inflated_streams(&bannered).concat();
    let content = String::from_utf8_lossy(&content);
    // Two light gray bands (top and bottom) per page.
    assert_eq!(content.matches("0.85 0.85 0.85 rg").count(), 2);
    let plain_content: Vec<u8> = inflated_streams(&plain).concat();
    assert!(!String::from_utf8_lossy(&plain_content).contains("0.85 0.85 0.85 rg"));
}

#[test]
fn body_paginates_at_the_a4_line_budget() {
    // A4 content area: 297 mm - 2 * 20 mm = 257 mm. Page 1 spends 12 mm on the title
    // and 7 mm on the heading, leaving 238 mm = 47 rows of 5 mm. Later pages hold 51 rows.
    let lines = |count: usize| (0..count).map(|idx| format!("Check {idx} passed"));
    let mut report = sample_report();

    report.sections = vec![section("Results", lines(47))];
    assert_eq!(page_count(&compose(&report)), 1);
    report.sections = vec![section("Results", lines(48))];
    assert_eq!(page_count(&compose(&report)), 2);
    report.sections = vec![section("Results", lines(98))];
    assert_eq!(page_count(&compose(&report)), 2);
    report.sections = vec![section("Results", lines(99))];
    assert_eq!(page_count(&compose(&report)), 3);

    // "wrap " is about 9 mm wide at 3.5 mm Inter, so 25 copies (about 225 mm) exceed
    // the 170 mm text width once and wrap onto exactly two rows.
    let long_line = "wrap ".repeat(25);
    let mut wrapped: Vec<String> = lines(96).collect();
    wrapped.push(long_line.clone());
    report.sections = vec![section("Results", wrapped)];
    assert_eq!(page_count(&compose(&report)), 2);
    let mut wrapped: Vec<String> = lines(97).collect();
    wrapped.push(long_line);
    report.sections = vec![section("Results", wrapped)];
    assert_eq!(page_count(&compose(&report)), 3);
}

#[test]
fn report_rejects_empty_title_and_control_characters() {
    let mut report = sample_report();
    report.title = "   ".to_owned();
    assert!(matches!(
        report.to_pdf_a2b(),
        Err(ComplianceError::InvalidReport(_))
    ));

    let mut report = sample_report();
    report.sections[0].lines.push("line\nbreak".to_owned());
    assert!(matches!(
        report.to_pdf_a2b(),
        Err(ComplianceError::InvalidReport(_))
    ));
}

#[test]
fn report_rejects_text_the_embedded_font_cannot_draw() {
    // Inter has no CJK glyphs: drawing them would print blank boxes in an archival record.
    for (field, mutate) in [
        (
            "title",
            (|report: &mut ComplianceReport| report.title.push('批')) as fn(&mut _),
        ),
        ("banner", |report| {
            report.banner = Some("NOT FOR PRODUCTION 批".to_owned());
        }),
        ("heading", |report| report.sections[0].heading.push('号')),
        ("line", |report| {
            report.sections[0].lines.push("Lot 批号".to_owned());
        }),
    ] {
        let mut report = sample_report();
        mutate(&mut report);
        let err = report.to_pdf_a2b().expect_err(field);
        assert!(
            matches!(&err, ComplianceError::InvalidReport(msg) if msg.contains("U+")),
            "{field}: {err}"
        );
    }

    // Latin-1 accents and the typographic dash used in report lines stay drawable.
    let mut report = sample_report();
    report.sections[0]
        .lines
        .push("Contrôle réussi – Prüfung bestanden".to_owned());
    report.to_pdf_a2b().expect("Latin text composes");
}

#[test]
fn report_rejects_bodies_over_the_page_cap() {
    // Page 1 holds 47 body rows and every later page 51 (see the pagination test).
    // One-glyph rows keep composing hundreds of pages cheap.
    let rows_at_cap = 47 + (MAX_REPORT_PAGES - 1) * 51;
    let lines = |count: usize| std::iter::repeat_n(".".to_owned(), count);
    let mut report = sample_report();

    report.sections = vec![section("Results", lines(rows_at_cap))];
    assert_eq!(page_count(&compose(&report)), MAX_REPORT_PAGES);

    report.sections = vec![section("Results", lines(rows_at_cap + 1))];
    assert!(matches!(
        report.to_pdf_a2b(),
        Err(ComplianceError::InvalidReport(msg)) if msg.contains("pages")
    ));
}

#[expect(clippy::expect_used, reason = "test helper")]
fn assert_seal_round_trip(suite: SuiteId, seed: u8) {
    let key = signing_key(suite, seed);
    let verifying = key.verifying_key();
    let sealed = sample_report().seal(&key).expect("seal");
    assert_eq!(sealed.pdf_bytes(), compose(&sample_report()).as_slice());
    assert_eq!(sealed.signature().suite(), suite);
    sealed.verify(&verifying).expect("verifies");

    let mut pdf = sealed.pdf_bytes().to_vec();
    pdf[200] ^= 0x01;
    let forged = SealedComplianceReport::from_parts(pdf, sealed.signature().clone());
    assert_eq!(
        forged.verify(&verifying),
        Err(ComplianceError::Crypto(CryptoError::VerificationFailed))
    );

    for index in [21, 165] {
        let mut sig = sealed.signature().to_bytes();
        sig[index] ^= 0x01;
        let sig = CompositeSignature::from_bytes(&sig).expect("well-formed signature");
        let forged = SealedComplianceReport::from_parts(sealed.pdf_bytes().to_vec(), sig);
        assert_eq!(
            forged.verify(&verifying),
            Err(ComplianceError::Crypto(CryptoError::VerificationFailed)),
            "flip at {index}"
        );
    }

    // A signature over the same bytes under another domain does not replay.
    let replay = key
        .sign(Domain::TemplateApproval, sealed.pdf_bytes())
        .expect("sign");
    let forged = SealedComplianceReport::from_parts(sealed.pdf_bytes().to_vec(), replay);
    assert_eq!(
        forged.verify(&verifying),
        Err(ComplianceError::Crypto(CryptoError::VerificationFailed))
    );
}

#[test]
fn seal_verifies_with_ml_dsa_65_and_rejects_tampering() {
    assert_seal_round_trip(SuiteId::Ed25519MlDsa65, 0x51);
}

#[test]
fn seal_verifies_with_ml_dsa_87_and_rejects_tampering() {
    assert_seal_round_trip(SuiteId::Ed25519MlDsa87, 0x52);
}

#[test]
fn seal_rejects_non_ml_dsa_suites() {
    let key = signing_key(SuiteId::Ed25519SlhDsaSha2_256s, 0x53);
    assert_eq!(
        sample_report().seal(&key).map(|_| ()),
        Err(ComplianceError::UnsupportedSuite(
            SuiteId::Ed25519SlhDsaSha2_256s
        ))
    );
}
