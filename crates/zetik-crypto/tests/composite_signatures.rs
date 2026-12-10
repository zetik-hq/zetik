//! Integration tests for `Ed25519 + ML-DSA-65` and `Ed25519 + ML-DSA-87` composite signatures.

// Rust guideline compliant 2026-10-09

use zetik_crypto::{
    CompositeSignature, CompositeSigningKey, CompositeVerifyingKey, CryptoError, Domain, SuiteId,
};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<CompositeSigningKey>();
    assert_send_sync::<CompositeVerifyingKey>();
    assert_send_sync::<CompositeSignature>();
};

#[expect(clippy::expect_used, reason = "integration test helper")]
fn test_composite_suite(suite: SuiteId, seed: [u8; 64]) {
    let sk =
        CompositeSigningKey::from_seed(suite, &seed).expect("deterministic keygen must succeed");
    let vk = sk.verifying_key();
    assert_eq!(sk.suite(), suite);
    assert_eq!(vk.suite(), suite);

    // Public key wire round-trip
    let vk_bytes = vk.to_bytes();
    assert_eq!(vk_bytes[0], suite.as_byte());
    let vk_parsed =
        CompositeVerifyingKey::from_bytes(&vk_bytes).expect("valid vk bytes must parse");
    assert_eq!(vk_parsed, vk);

    // Sign and verify valid message
    let message = b"zetik-ir-commit-sha512-deadbeef";
    let sig = sk
        .sign(Domain::TemplateApproval, message)
        .expect("composite signing must succeed");
    assert_eq!(sig.suite(), suite);

    let sig_bytes = sig.to_bytes();
    assert_eq!(sig_bytes[0], suite.as_byte());
    let sig_parsed =
        CompositeSignature::from_bytes(&sig_bytes).expect("valid sig bytes must parse");
    assert_eq!(sig_parsed, sig);

    vk_parsed
        .verify(Domain::TemplateApproval, message, &sig_parsed)
        .expect("valid composite signature must verify");

    // Negative 1: 1-bit flip in the classical Ed25519 half (bytes 1..65)
    let mut tampered_ed = sig_bytes.clone();
    tampered_ed[1] ^= 0x01;
    let sig_ed = CompositeSignature::from_bytes(&tampered_ed).expect("wire length unchanged");
    assert_eq!(
        vk_parsed.verify(Domain::TemplateApproval, message, &sig_ed),
        Err(CryptoError::VerificationFailed)
    );

    // Negative 2: 1-bit flip in the post-quantum ML-DSA half (bytes 65..)
    let mut tampered_pq = sig_bytes.clone();
    let pq_offset = 1 + 64 + 10;
    tampered_pq[pq_offset] ^= 0x80;
    if let Ok(sig_pq) = CompositeSignature::from_bytes(&tampered_pq) {
        assert_eq!(
            vk_parsed.verify(Domain::TemplateApproval, message, &sig_pq),
            Err(CryptoError::VerificationFailed)
        );
    }

    // Negative 3: 1-bit flip in message
    let mut tampered_msg = message.to_vec();
    tampered_msg[0] ^= 0x01;
    assert_eq!(
        vk_parsed.verify(Domain::TemplateApproval, &tampered_msg, &sig_parsed),
        Err(CryptoError::VerificationFailed)
    );

    // Negative 4: wrong domain (strict domain separation)
    assert_eq!(
        vk_parsed.verify(Domain::License, message, &sig_parsed),
        Err(CryptoError::VerificationFailed)
    );

    // Negative 5: wrong verifying key
    let mut other_seed = seed;
    other_seed[0] ^= 0xFF;
    let other_vk = CompositeSigningKey::from_seed(suite, &other_seed)
        .expect("other keygen")
        .verifying_key();
    assert_eq!(
        other_vk.verify(Domain::TemplateApproval, message, &sig_parsed),
        Err(CryptoError::VerificationFailed)
    );
}

#[test]
fn ed25519_ml_dsa_65_sign_verify_and_negative_tamper() {
    test_composite_suite(SuiteId::Ed25519MlDsa65, [0x42_u8; 64]);
}

#[test]
fn ed25519_ml_dsa_87_sign_verify_and_negative_tamper() {
    test_composite_suite(SuiteId::Ed25519MlDsa87, [0x7A_u8; 64]);
}

#[test]
fn compliance_report_and_sbom_signatures_do_not_replay_across_domains() {
    let sk =
        CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x5C_u8; 64]).expect("keygen");
    let vk = sk.verifying_key();
    let message = b"compliance-report-sha512";

    for (signed, others) in [
        (
            Domain::ComplianceReport,
            [
                Domain::SbomRelease,
                Domain::TemplateApproval,
                Domain::AuditSeal,
            ],
        ),
        (
            Domain::SbomRelease,
            [
                Domain::ComplianceReport,
                Domain::License,
                Domain::ColdRelease,
            ],
        ),
        (
            Domain::TemplateApproval,
            [
                Domain::ComplianceReport,
                Domain::SbomRelease,
                Domain::License,
            ],
        ),
    ] {
        let sig = sk.sign(signed, message).expect("sign");
        vk.verify(signed, message, &sig)
            .expect("signature verifies in its own domain");
        for other in others {
            assert_eq!(
                vk.verify(other, message, &sig),
                Err(CryptoError::VerificationFailed),
                "{signed} signature replayed under {other}"
            );
        }
    }
}

#[test]
fn random_generate_and_suite_mismatch_rejection() {
    let sk65 = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("keygen 65");
    let sk87 = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa87).expect("keygen 87");

    let sig65 = sk65.sign(Domain::License, b"zlic-v1").expect("sign 65");
    assert_eq!(
        sk87.verifying_key()
            .verify(Domain::License, b"zlic-v1", &sig65),
        Err(CryptoError::SuiteMismatch {
            expected: SuiteId::Ed25519MlDsa87,
            actual: SuiteId::Ed25519MlDsa65,
        })
    );

    assert_eq!(
        CompositeSigningKey::generate(SuiteId::X25519MlKem768Aes256Gcm).err(),
        Some(CryptoError::UnsupportedSuite(
            SuiteId::X25519MlKem768Aes256Gcm
        ))
    );
}

#[test]
fn signing_key_debug_is_redacted() {
    let seed = [0xAB_u8; 64];
    let sk = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &seed).expect("keygen");
    let rendered = format!("{sk:?}");
    assert!(rendered.contains("CompositeSigningKey"));
    assert!(rendered.contains("Ed25519+ML-DSA-65"));
    assert!(!rendered.contains("171"));
    assert!(!rendered.contains("ab"));
}

#[test]
fn rejects_truncated_verifying_key_and_signature() {
    assert!(matches!(
        CompositeVerifyingKey::from_bytes([SuiteId::Ed25519MlDsa65.as_byte(), 1, 2, 3]),
        Err(CryptoError::InvalidKeyLength { .. })
    ));
    assert!(matches!(
        CompositeSignature::from_bytes([SuiteId::Ed25519MlDsa65.as_byte(), 1, 2, 3]),
        Err(CryptoError::InvalidSignatureLength { .. })
    ));
    assert_eq!(
        CompositeVerifyingKey::from_bytes([]),
        Err(CryptoError::InvalidKeyLength {
            expected: 1,
            actual: 0
        })
    );
}
