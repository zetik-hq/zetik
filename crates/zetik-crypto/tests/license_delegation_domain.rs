//! Integration tests for the `Domain::LicenseDelegation` signature domain.
//!
//! The two-tier `.zlic` trust chain signs License Delegation Certificates under this
//! domain; signatures made under it must never verify under `Domain::License` or
//! `Domain::ColdRelease`, and the reverse.

// Rust guideline compliant 2026-12-11

use zetik_crypto::{CompositeSignature, CompositeSigningKey, CryptoError, Domain, SuiteId};

/// Offset of the first post-quantum signature byte: suite byte + 64-byte Ed25519 half.
const PQ_OFFSET: usize = 1 + 64;

const PAYLOAD: &[u8] = b"cert_id=ldc-2026-01;issuer_key_id=zetik-cold-root-1";

#[test]
fn license_delegation_domain_uses_its_specified_wire_label() {
    assert_eq!(
        Domain::LicenseDelegation.as_bytes(),
        b"zetik.v1.sig.license-delegation"
    );
    assert_eq!(
        Domain::LicenseDelegation.to_string(),
        "zetik.v1.sig.license-delegation"
    );
    assert_ne!(Domain::LicenseDelegation, Domain::License);
}

#[expect(clippy::expect_used, reason = "integration test helper")]
fn assert_domain_contract(suite: SuiteId, seed_byte: u8) {
    let sk = CompositeSigningKey::from_seed(suite, &[seed_byte; 64]).expect("keygen");
    let vk = sk.verifying_key();

    let sig = sk
        .sign(Domain::LicenseDelegation, PAYLOAD)
        .expect("sign under LicenseDelegation");
    vk.verify(Domain::LicenseDelegation, PAYLOAD, &sig)
        .expect("valid LicenseDelegation signature verifies");

    // Cross-domain replay: a delegation signature is not a license or cold-release signature.
    for other in [Domain::License, Domain::ColdRelease] {
        assert_eq!(
            vk.verify(other, PAYLOAD, &sig),
            Err(CryptoError::VerificationFailed),
            "{suite}: LicenseDelegation signature replayed under {other}"
        );
        let foreign = sk.sign(other, PAYLOAD).expect("sign under other domain");
        assert_eq!(
            vk.verify(Domain::LicenseDelegation, PAYLOAD, &foreign),
            Err(CryptoError::VerificationFailed),
            "{suite}: {other} signature replayed under LicenseDelegation"
        );
    }

    // 1-bit tamper on the classical Ed25519 half, then on the post-quantum half.
    let wire = sig.to_bytes();
    for (offset, half) in [(1, "Ed25519"), (PQ_OFFSET + 32, "post-quantum")] {
        let mut tampered = wire.clone();
        tampered[offset] ^= 0x01;
        let tampered = CompositeSignature::from_bytes(&tampered).expect("length unchanged");
        assert_eq!(
            vk.verify(Domain::LicenseDelegation, PAYLOAD, &tampered),
            Err(CryptoError::VerificationFailed),
            "{suite}: 1-bit flip in the {half} half must fail"
        );
    }

    // 1-bit tamper on the signed payload.
    let mut payload = PAYLOAD.to_vec();
    payload[0] ^= 0x01;
    assert_eq!(
        vk.verify(Domain::LicenseDelegation, &payload, &sig),
        Err(CryptoError::VerificationFailed)
    );
}

#[test]
fn cold_root_suite_signs_license_delegation_certificates() {
    assert_domain_contract(SuiteId::Ed25519SlhDsaSha2_256s, 0x5a);
}

#[test]
fn high_assurance_suite_signs_under_license_delegation() {
    assert_domain_contract(SuiteId::Ed25519MlDsa87, 0xa5);
}
