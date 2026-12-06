//! Integration tests for `Ed25519 + SLH-DSA-SHA2-256s` cold root composite signatures.

#![expect(
    clippy::expect_used,
    reason = "integration tests assert fallible results with expect"
)]

// Rust guideline compliant 2026-10-09

use zetik_crypto::{
    CompositeSignature, CompositeSigningKey, CompositeVerifyingKey, CryptoError, Domain, SuiteId,
};

#[test]
fn ed25519_slh_dsa_sha2_256s_cold_sign_verify_and_negative_tamper() {
    let suite = SuiteId::Ed25519SlhDsaSha2_256s;
    let seed = [0x99_u8; 64];

    let sk = CompositeSigningKey::from_seed(suite, &seed).expect("cold keygen must succeed");
    assert_eq!(sk.suite(), suite);

    let rendered = format!("{sk:?}");
    assert!(rendered.contains("CompositeSigningKey"));
    assert!(rendered.contains("Ed25519+SLH-DSA-SHA2-256s"));
    assert!(!rendered.contains("153"));

    let vk = sk.verifying_key();
    let vk_bytes = vk.to_bytes();
    assert_eq!(vk_bytes[0], suite.as_byte());
    let vk_parsed = CompositeVerifyingKey::from_bytes(&vk_bytes).expect("cold vk must parse");
    assert_eq!(vk_parsed, vk);

    let payload = b"ZTK\x01FIX\x00patch-v1.0.0";
    let sig = sk
        .sign(Domain::ColdRelease, payload)
        .expect("cold signing must succeed");
    assert_eq!(sig.suite(), suite);

    let sig_bytes = sig.to_bytes();
    assert_eq!(sig_bytes[0], suite.as_byte());
    let sig_parsed = CompositeSignature::from_bytes(&sig_bytes).expect("cold sig must parse");

    // Valid verification
    vk_parsed
        .verify(Domain::ColdRelease, payload, &sig_parsed)
        .expect("valid cold composite signature must verify");

    // Negative 1: 1-bit flip in classical Ed25519 half
    let mut tampered_ed = sig_bytes.clone();
    tampered_ed[1] ^= 0x01;
    let sig_ed = CompositeSignature::from_bytes(&tampered_ed).expect("wire length unchanged");
    assert_eq!(
        vk_parsed.verify(Domain::ColdRelease, payload, &sig_ed),
        Err(CryptoError::VerificationFailed)
    );

    // Negative 2: 1-bit flip in post-quantum SLH-DSA half
    let mut tampered_pq = sig_bytes.clone();
    tampered_pq[1 + 64 + 32] ^= 0x04;
    let sig_pq = CompositeSignature::from_bytes(&tampered_pq).expect("wire length unchanged");
    assert_eq!(
        vk_parsed.verify(Domain::ColdRelease, payload, &sig_pq),
        Err(CryptoError::VerificationFailed)
    );

    // Negative 3: wrong domain
    assert_eq!(
        vk_parsed.verify(Domain::TemplateApproval, payload, &sig_parsed),
        Err(CryptoError::VerificationFailed)
    );
}
