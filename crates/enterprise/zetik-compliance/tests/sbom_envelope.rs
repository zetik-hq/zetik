//! Detached composite PQC signature envelope over a `CycloneDX` SBOM.
//!
//! Envelope layout under test (all integers big-endian):
//! `"ZTK-SBOM"` (8) | version (1) | suite (1) | domain length (2) | domain |
//! SHA-512 of the SBOM (64) | signature length (4) | composite signature.

use std::sync::OnceLock;

use zetik_compliance::{
    ComplianceError, SBOM_ENVELOPE_VERSION, SbomCheck, SbomCheckKind, SbomCheckStatus,
    SbomSignatureEnvelope, SbomVerification, sign_sbom, verify_sbom,
};
use zetik_crypto::{CompositeSigningKey, SuiteId, compute_content_hash};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<SbomCheck>();
    assert_send_sync::<SbomCheckKind>();
    assert_send_sync::<SbomCheckStatus>();
    assert_send_sync::<SbomSignatureEnvelope>();
    assert_send_sync::<SbomVerification>();
};

const SBOM: &[u8] = br#"{"bomFormat":"CycloneDX","components":[],"metadata":{"component":{"bom-ref":"pkg:generic/zetik@0.1.0","name":"zetik","type":"application","version":"0.1.0"}},"specVersion":"1.6","version":1}"#;

const DOMAIN: &[u8] = b"zetik.v1.sig.sbom-release";
const SUITE_OFFSET: usize = 9;
const DOMAIN_OFFSET: usize = 12;
const DIGEST_OFFSET: usize = DOMAIN_OFFSET + DOMAIN.len();
const SIGNATURE_OFFSET: usize = DIGEST_OFFSET + 64 + 4;
/// Offset of a byte inside the Ed25519 half of `CompositeSignature::to_bytes()`.
const ED25519_HALF: usize = 21;
/// Offset of a byte inside the post-quantum half of `CompositeSignature::to_bytes()`.
const PQ_HALF: usize = 165;

const CHECK_ORDER: [SbomCheckKind; 6] = [
    SbomCheckKind::EnvelopeFormat,
    SbomCheckKind::SuiteId,
    SbomCheckKind::DomainContext,
    SbomCheckKind::SbomDigest,
    SbomCheckKind::VerifyingKey,
    SbomCheckKind::Signature,
];

#[expect(clippy::expect_used, reason = "test helper")]
fn key(suite: SuiteId, seed_byte: u8) -> CompositeSigningKey {
    CompositeSigningKey::from_seed(suite, &[seed_byte; 64]).expect("deterministic keygen")
}

#[expect(clippy::expect_used, reason = "test helper")]
fn signed(suite: SuiteId) -> &'static [u8] {
    static ML_DSA_87: OnceLock<Vec<u8>> = OnceLock::new();
    static SLH_DSA: OnceLock<Vec<u8>> = OnceLock::new();
    let cell = match suite {
        SuiteId::Ed25519SlhDsaSha2_256s => &SLH_DSA,
        _ => &ML_DSA_87,
    };
    cell.get_or_init(|| {
        sign_sbom(SBOM, &key(suite, 7))
            .expect("sign SBOM")
            .to_bytes()
    })
}

fn verify(suite: SuiteId, sbom: &[u8], envelope: &[u8]) -> SbomVerification {
    verify_sbom(sbom, envelope, &key(suite, 7).verifying_key())
}

fn flip(bytes: &[u8], offset: usize) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out[offset] ^= 0x01;
    out
}

/// Asserts that `failed` is the first failing check and every later check did not run.
fn assert_fails_at(verification: &SbomVerification, failed: SbomCheckKind) {
    assert!(!verification.is_valid());
    let position = CHECK_ORDER
        .iter()
        .position(|kind| *kind == failed)
        .unwrap_or(CHECK_ORDER.len());
    let expected: Vec<SbomCheck> = CHECK_ORDER
        .iter()
        .enumerate()
        .map(|(index, &kind)| SbomCheck {
            kind,
            status: match index.cmp(&position) {
                std::cmp::Ordering::Less => SbomCheckStatus::Passed,
                std::cmp::Ordering::Equal => SbomCheckStatus::Failed,
                std::cmp::Ordering::Greater => SbomCheckStatus::NotRun,
            },
        })
        .collect();
    assert_eq!(verification.checks, expected);
}

#[test]
fn ml_dsa_87_envelope_signs_and_verifies() {
    let verification = verify(
        SuiteId::Ed25519MlDsa87,
        SBOM,
        signed(SuiteId::Ed25519MlDsa87),
    );
    assert!(verification.is_valid(), "{verification:?}");
    assert!(
        verification
            .checks
            .iter()
            .all(|check| check.status == SbomCheckStatus::Passed)
    );
}

#[test]
fn slh_dsa_envelope_signs_and_verifies() {
    let suite = SuiteId::Ed25519SlhDsaSha2_256s;
    let verification = verify(suite, SBOM, signed(suite));
    assert!(verification.is_valid(), "{verification:?}");
}

#[test]
fn envelope_layout_records_suite_domain_and_sbom_digest() {
    let envelope = signed(SuiteId::Ed25519MlDsa87);
    assert_eq!(&envelope[..8], b"ZTK-SBOM");
    assert_eq!(envelope[8], SBOM_ENVELOPE_VERSION);
    assert_eq!(envelope[SUITE_OFFSET], 0x02);
    assert_eq!(&envelope[10..12], &[0x00, 0x19]);
    assert_eq!(&envelope[DOMAIN_OFFSET..DIGEST_OFFSET], DOMAIN);
    assert_eq!(
        &envelope[DIGEST_OFFSET..DIGEST_OFFSET + 64],
        compute_content_hash(SBOM).as_bytes()
    );
    // ML-DSA-87 composite signature: suite byte + 64-byte Ed25519 + 4627-byte ML-DSA-87.
    assert_eq!(
        &envelope[DIGEST_OFFSET + 64..SIGNATURE_OFFSET],
        &4692_u32.to_be_bytes()
    );
    assert_eq!(envelope.len(), SIGNATURE_OFFSET + 4692);
}

#[test]
fn envelope_round_trips_through_its_wire_form() {
    let bytes = signed(SuiteId::Ed25519MlDsa87);
    let envelope = SbomSignatureEnvelope::from_bytes(bytes).expect("parse envelope");
    assert_eq!(envelope.suite(), SuiteId::Ed25519MlDsa87);
    assert_eq!(envelope.sbom_sha512(), &compute_content_hash(SBOM));
    assert_eq!(envelope.signature().suite(), SuiteId::Ed25519MlDsa87);
    assert_eq!(envelope.to_bytes(), bytes);
}

#[test]
fn sign_sbom_rejects_the_ml_dsa_65_suite() {
    let err = sign_sbom(SBOM, &key(SuiteId::Ed25519MlDsa65, 7)).expect_err("ML-DSA-65 is refused");
    assert!(
        matches!(
            err,
            ComplianceError::UnsupportedSuite(SuiteId::Ed25519MlDsa65)
        ),
        "{err:?}"
    );
}

#[test]
fn one_bit_flip_in_the_sbom_fails_the_digest_check() {
    for suite in [SuiteId::Ed25519MlDsa87, SuiteId::Ed25519SlhDsaSha2_256s] {
        let tampered = flip(SBOM, 40);
        assert_fails_at(
            &verify(suite, &tampered, signed(suite)),
            SbomCheckKind::SbomDigest,
        );
    }
}

#[test]
fn tampered_sbom_with_rewritten_digest_fails_the_signature_check() {
    let tampered = flip(SBOM, 40);
    let mut envelope = signed(SuiteId::Ed25519MlDsa87).to_vec();
    envelope[DIGEST_OFFSET..DIGEST_OFFSET + 64]
        .copy_from_slice(compute_content_hash(&tampered).as_bytes());
    assert_fails_at(
        &verify(SuiteId::Ed25519MlDsa87, &tampered, &envelope),
        SbomCheckKind::Signature,
    );
}

#[test]
fn one_bit_flip_in_the_envelope_suite_id_fails_the_suite_check() {
    for suite in [SuiteId::Ed25519MlDsa87, SuiteId::Ed25519SlhDsaSha2_256s] {
        for bit in 0..8 {
            let mut envelope = signed(suite).to_vec();
            envelope[SUITE_OFFSET] ^= 1 << bit;
            assert_fails_at(&verify(suite, SBOM, &envelope), SbomCheckKind::SuiteId);
        }
    }
}

#[test]
fn one_bit_flip_in_the_signature_suite_id_fails_the_suite_check() {
    for suite in [SuiteId::Ed25519MlDsa87, SuiteId::Ed25519SlhDsaSha2_256s] {
        let envelope = flip(signed(suite), SIGNATURE_OFFSET);
        assert_fails_at(&verify(suite, SBOM, &envelope), SbomCheckKind::SuiteId);
    }
}

#[test]
fn one_bit_flip_in_the_domain_context_fails_the_domain_check() {
    for suite in [SuiteId::Ed25519MlDsa87, SuiteId::Ed25519SlhDsaSha2_256s] {
        for offset in [DOMAIN_OFFSET, DIGEST_OFFSET - 1] {
            let envelope = flip(signed(suite), offset);
            assert_fails_at(
                &verify(suite, SBOM, &envelope),
                SbomCheckKind::DomainContext,
            );
        }
    }
}

#[test]
fn one_bit_flip_in_the_classical_half_fails_the_signature_check() {
    for suite in [SuiteId::Ed25519MlDsa87, SuiteId::Ed25519SlhDsaSha2_256s] {
        let envelope = flip(signed(suite), SIGNATURE_OFFSET + ED25519_HALF);
        assert_fails_at(&verify(suite, SBOM, &envelope), SbomCheckKind::Signature);
    }
}

#[test]
fn one_bit_flip_in_the_post_quantum_half_fails_the_signature_check() {
    for suite in [SuiteId::Ed25519MlDsa87, SuiteId::Ed25519SlhDsaSha2_256s] {
        let envelope = flip(signed(suite), SIGNATURE_OFFSET + PQ_HALF);
        assert_fails_at(&verify(suite, SBOM, &envelope), SbomCheckKind::Signature);
    }
}

#[test]
fn verifying_key_of_another_suite_fails_the_key_check() {
    let verification = verify_sbom(
        SBOM,
        signed(SuiteId::Ed25519MlDsa87),
        &key(SuiteId::Ed25519SlhDsaSha2_256s, 7).verifying_key(),
    );
    assert_fails_at(&verification, SbomCheckKind::VerifyingKey);
}

#[test]
fn verifying_key_of_another_signer_fails_the_signature_check() {
    let verification = verify_sbom(
        SBOM,
        signed(SuiteId::Ed25519MlDsa87),
        &key(SuiteId::Ed25519MlDsa87, 8).verifying_key(),
    );
    assert_fails_at(&verification, SbomCheckKind::Signature);
}

#[test]
fn truncated_or_padded_envelope_fails_the_format_check() {
    let envelope = signed(SuiteId::Ed25519MlDsa87);
    let mut padded = envelope.to_vec();
    padded.push(0);
    for bytes in [&envelope[..envelope.len() - 1], &padded[..], &[][..]] {
        assert_fails_at(
            &verify(SuiteId::Ed25519MlDsa87, SBOM, bytes),
            SbomCheckKind::EnvelopeFormat,
        );
    }
    let mut wrong_magic = envelope.to_vec();
    wrong_magic[0] ^= 0x01;
    assert_fails_at(
        &verify(SuiteId::Ed25519MlDsa87, SBOM, &wrong_magic),
        SbomCheckKind::EnvelopeFormat,
    );
}

#[test]
fn verification_report_serializes_for_the_hub() {
    let verification = verify(
        SuiteId::Ed25519MlDsa87,
        SBOM,
        signed(SuiteId::Ed25519MlDsa87),
    );
    let json = serde_json::to_string(&verification).expect("serialize");
    assert!(
        json.starts_with(r#"{"checks":[{"kind":"envelope_format","status":"passed"}"#),
        "{json}"
    );
    assert!(json.ends_with(r#""valid":true}"#), "{json}");
}
