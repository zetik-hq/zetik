//! Integration tests for `SuiteId`, `Domain`, and `CryptoError`.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeSet;
use zetik_crypto::{CryptoError, Domain, SuiteId, frame_domain_message};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<SuiteId>();
    assert_send_sync::<Domain>();
    assert_send_sync::<CryptoError>();
};

#[test]
fn suite_id_round_trips_every_defined_wire_byte() {
    let cases = [
        (0x01_u8, SuiteId::Ed25519MlDsa65, true),
        (0x02_u8, SuiteId::Ed25519MlDsa87, true),
        (0x03_u8, SuiteId::Ed25519SlhDsaSha2_256s, true),
        (0x11_u8, SuiteId::X25519MlKem768Aes256Gcm, true),
        (0x12_u8, SuiteId::X25519MlKem1024Aes256Gcm, true),
        (0x13_u8, SuiteId::SecP384r1MlKem1024Aes256Gcm, false),
        (0x21_u8, SuiteId::Sha512AuditChain, true),
        (0x31_u8, SuiteId::Kmac256CrockfordTag, true),
    ];

    for (byte, expected, implemented) in cases {
        let parsed = SuiteId::from_byte(byte).expect("known suite byte must parse");
        assert_eq!(parsed, expected);
        assert_eq!(parsed.as_byte(), byte);
        assert_eq!(u8::from(parsed), byte);
        assert_eq!(SuiteId::try_from(byte), Ok(expected));
        assert_eq!(parsed.is_implemented(), implemented);
        assert_ne!(parsed.to_string(), "");
    }
}

#[test]
fn suite_id_rejects_unknown_wire_bytes() {
    for unknown in [0x00_u8, 0x04, 0x10, 0x14, 0x20, 0x30, 0xFF] {
        assert_eq!(
            SuiteId::from_byte(unknown),
            Err(CryptoError::UnknownSuiteId(unknown))
        );
    }
}

#[test]
fn domains_have_unique_non_empty_tags() {
    let all = [
        Domain::TemplateApproval,
        Domain::License,
        Domain::ColdRelease,
        Domain::AuditSeal,
        Domain::Envelope,
        Domain::LabelTag,
        Domain::AssistHandshake,
        Domain::AssistStream,
        Domain::ComplianceReport,
        Domain::SbomRelease,
        Domain::LicenseDelegation,
    ];

    let mut seen = BTreeSet::new();
    for domain in all {
        let tag = domain.as_bytes();
        assert_ne!(tag, []);
        assert!(seen.insert(tag), "duplicate domain tag for {domain}");
        assert_ne!(domain.to_string(), "");
    }
}

#[test]
fn compliance_domains_use_their_specified_wire_tags() {
    assert_eq!(
        Domain::ComplianceReport.as_bytes(),
        b"zetik.v1.sig.compliance-report"
    );
    assert_eq!(Domain::SbomRelease.as_bytes(), b"zetik.v1.sig.sbom-release");
}

#[test]
fn domain_framing_is_injective_across_suite_domain_and_payload() {
    let a = frame_domain_message(
        SuiteId::Ed25519MlDsa65,
        Domain::TemplateApproval,
        b"payload",
    );
    let b = frame_domain_message(
        SuiteId::Ed25519MlDsa87,
        Domain::TemplateApproval,
        b"payload",
    );
    let c = frame_domain_message(SuiteId::Ed25519MlDsa65, Domain::License, b"payload");
    let d = frame_domain_message(
        SuiteId::Ed25519MlDsa65,
        Domain::TemplateApproval,
        b"payloaD",
    );

    assert_ne!(a, b);
    assert_ne!(a, c);
    assert_ne!(a, d);
    assert_ne!(b, c);
}
