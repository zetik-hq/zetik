//! Two-tier trust chain tests: Cold Root, delegation certificates, and revocation.
//!
//! SLH-DSA signing is slow, so certificates are signed once per test binary.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use zetik_crypto::cbor::{CborValue, encode_canonical};
use zetik_crypto::{Domain, SuiteId};
use zetik_edge::{LicensePort, LicenseStatus};
use zetik_license::{
    DELEGATION_MAGIC, Edition, LicenseDelegationCertificate, LicenseError, LicenseEvent,
    LicenseVerifier, MAX_DELEGATION_CERT_BYTES, TrustAnchor, ZlicEntitlementProvider,
};

use crate::support::{
    DAY_MS, ISSUED_AT, ISSUER_KEY_ID, ManualClock, binding, cold_root, flip_bit, license_key,
    other_license_key, payload, rogue_cold_root, signed_enterprise_zlic,
};

const SLH_SIG_LEN: usize = 1 + 64 + 29_792;
const SECOND_KEY_ID: &str = "la-2026-02";

fn primary_cert() -> LicenseDelegationCertificate {
    LicenseDelegationCertificate {
        cert_id: "ldc-0001".to_owned(),
        issuer_key_id: ISSUER_KEY_ID.to_owned(),
        delegate_verifying_key: license_key().verifying_key(),
        not_before_unix_ms: ISSUED_AT - DAY_MS,
        not_after_unix_ms: ISSUED_AT + 30 * DAY_MS,
        revoked_key_ids: Vec::new(),
    }
}

fn primary_cert_bytes() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| {
        primary_cert()
            .sign(cold_root())
            .expect("sign primary certificate")
    })
}

fn revoking_cert_bytes() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| {
        LicenseDelegationCertificate {
            cert_id: "ldc-0002".to_owned(),
            issuer_key_id: SECOND_KEY_ID.to_owned(),
            delegate_verifying_key: other_license_key().verifying_key(),
            not_before_unix_ms: ISSUED_AT - DAY_MS,
            not_after_unix_ms: ISSUED_AT + 365 * DAY_MS,
            revoked_key_ids: vec![ISSUER_KEY_ID.to_owned()],
        }
        .sign(cold_root())
        .expect("sign revoking certificate")
    })
}

fn cold_root_verifier() -> LicenseVerifier {
    LicenseVerifier::with_cold_root(cold_root().verifying_key()).expect("cold root verifier")
}

fn trusting_verifier() -> LicenseVerifier {
    let mut verifier = cold_root_verifier();
    verifier
        .import_delegation(primary_cert_bytes())
        .expect("import primary certificate");
    verifier
}

#[test]
fn certificate_round_trips_under_cold_root() {
    let bytes = primary_cert_bytes();
    assert_eq!(&bytes[..8], &DELEGATION_MAGIC);
    assert_eq!(bytes[8], SuiteId::Ed25519SlhDsaSha2_256s.as_byte());
    let cert = LicenseDelegationCertificate::verify(bytes, &cold_root().verifying_key())
        .expect("verify certificate");
    assert_eq!(cert, primary_cert());
}

#[test]
fn delegated_license_verifies_through_chain() {
    let verified = trusting_verifier()
        .verify(&signed_enterprise_zlic())
        .expect("verify delegated license");
    assert_eq!(verified.payload(), &payload(Edition::Enterprise));
    assert_eq!(
        verified.anchor(),
        &TrustAnchor::Delegated {
            cert_id: "ldc-0001".to_owned()
        }
    );
}

#[test]
fn one_bit_tamper_in_certificate_signature_halves_is_rejected() {
    let bytes = primary_cert_bytes();
    let sig_start = bytes.len() - SLH_SIG_LEN;
    let mut verifier = cold_root_verifier();
    assert_eq!(
        verifier
            .import_delegation(&flip_bit(bytes, sig_start + 1 + 7))
            .map(|cert| cert.cert_id),
        Err(LicenseError::SignatureInvalid),
        "Ed25519 half"
    );
    assert_eq!(
        verifier
            .import_delegation(&flip_bit(bytes, bytes.len() - 100))
            .map(|cert| cert.cert_id),
        Err(LicenseError::SignatureInvalid),
        "SLH-DSA half"
    );
    assert!(
        verifier.import_delegation(&flip_bit(bytes, 30)).is_err(),
        "payload byte"
    );
}

#[test]
fn certificate_from_rogue_root_is_rejected() {
    let mut verifier =
        LicenseVerifier::with_cold_root(rogue_cold_root().verifying_key()).expect("verifier");
    assert_eq!(
        verifier
            .import_delegation(primary_cert_bytes())
            .map(|cert| cert.cert_id),
        Err(LicenseError::SignatureInvalid)
    );
}

#[test]
fn certificate_signed_under_wrong_domain_is_rejected() {
    let mut map = BTreeMap::new();
    map.insert("cert_id".to_owned(), CborValue::Text("ldc-x".to_owned()));
    map.insert(
        "issuer_key_id".to_owned(),
        CborValue::Text(ISSUER_KEY_ID.to_owned()),
    );
    map.insert(
        "delegate_verifying_key".to_owned(),
        CborValue::Bytes(license_key().verifying_key().to_bytes()),
    );
    map.insert("not_before_utc".to_owned(), CborValue::Integer(0));
    map.insert(
        "not_after_utc".to_owned(),
        CborValue::Integer(ISSUED_AT * 2),
    );
    map.insert("revoked_key_ids".to_owned(), CborValue::Array(Vec::new()));
    let mut message = DELEGATION_MAGIC.to_vec();
    message.push(SuiteId::Ed25519SlhDsaSha2_256s.as_byte());
    message.extend_from_slice(&encode_canonical(&CborValue::Map(map)));
    let signature = cold_root()
        .sign(Domain::License, &message)
        .expect("sign under wrong domain");
    message.extend_from_slice(&signature.to_bytes());

    assert_eq!(
        cold_root_verifier()
            .import_delegation(&message)
            .map(|cert| cert.cert_id),
        Err(LicenseError::SignatureInvalid)
    );
}

#[test]
fn certificate_one_byte_over_cap_is_rejected() {
    let oversized = vec![0_u8; MAX_DELEGATION_CERT_BYTES + 1];
    assert_eq!(
        cold_root_verifier()
            .import_delegation(&oversized)
            .map(|cert| cert.cert_id),
        Err(LicenseError::InputTooLarge {
            len: MAX_DELEGATION_CERT_BYTES + 1,
            max: MAX_DELEGATION_CERT_BYTES,
        })
    );
}

#[test]
fn delegate_key_must_be_ml_dsa_87() {
    let mut cert = primary_cert();
    cert.delegate_verifying_key = rogue_cold_root().verifying_key();
    assert!(matches!(
        cert.sign(cold_root()),
        Err(LicenseError::WrongKeySuite { .. })
    ));
}

#[test]
fn cold_root_must_be_slh_dsa() {
    assert!(matches!(
        LicenseVerifier::with_cold_root(license_key().verifying_key()),
        Err(LicenseError::WrongKeySuite { .. })
    ));
}

#[test]
fn license_issued_outside_delegation_window_is_rejected() {
    let verifier = trusting_verifier();

    let mut early = payload(Edition::Enterprise);
    early.issued_at_unix_ms = ISSUED_AT - 2 * DAY_MS;
    let early = early.sign(license_key()).expect("sign early license");
    assert_eq!(
        verifier.verify(&early),
        Err(LicenseError::DelegationNotYetValid)
    );

    let mut late = payload(Edition::Enterprise);
    late.issued_at_unix_ms = ISSUED_AT + 31 * DAY_MS;
    let late = late.sign(license_key()).expect("sign late license");
    assert_eq!(verifier.verify(&late), Err(LicenseError::DelegationExpired));
}

#[test]
fn license_from_undelegated_key_is_rejected() {
    assert_eq!(
        cold_root_verifier().verify(&signed_enterprise_zlic()),
        Err(LicenseError::UnknownIssuerKey(ISSUER_KEY_ID.to_owned()))
    );
}

#[test]
fn license_signed_by_other_key_under_delegated_id_is_rejected() {
    let forged = payload(Edition::Enterprise)
        .sign(other_license_key())
        .expect("sign with other key");
    assert_eq!(
        trusting_verifier().verify(&forged),
        Err(LicenseError::SignatureInvalid)
    );
}

#[test]
fn revoked_issuing_key_is_rejected_and_successor_verifies() {
    let mut verifier = trusting_verifier();
    verifier
        .import_delegation(revoking_cert_bytes())
        .expect("import revoking certificate");
    assert!(verifier.revoked_key_ids().contains(ISSUER_KEY_ID));
    assert_eq!(
        verifier.verify(&signed_enterprise_zlic()),
        Err(LicenseError::IssuerKeyRevoked(ISSUER_KEY_ID.to_owned()))
    );

    let mut successor = payload(Edition::Enterprise);
    successor.issuer_key_id = SECOND_KEY_ID.to_owned();
    let successor = successor
        .sign(other_license_key())
        .expect("sign successor license");
    assert_eq!(
        verifier.verify(&successor).map(|v| v.anchor().clone()),
        Ok(TrustAnchor::Delegated {
            cert_id: "ldc-0002".to_owned()
        })
    );
}

#[test]
fn direct_verifier_refuses_certificates() {
    let mut verifier =
        LicenseVerifier::with_direct_license_key(ISSUER_KEY_ID, license_key().verifying_key())
            .expect("direct verifier");
    assert!(matches!(
        verifier.import_delegation(primary_cert_bytes()),
        Err(LicenseError::InvalidState(_))
    ));
}

#[test]
fn provider_drops_license_when_its_key_is_revoked() {
    let clock = Arc::new(ManualClock::new(ISSUED_AT + DAY_MS));
    let provider = ZlicEntitlementProvider::new(trusting_verifier(), binding(), None, clock);
    provider
        .install_license(&signed_enterprise_zlic())
        .expect("install license");
    assert!(matches!(provider.status(), LicenseStatus::Valid { .. }));
    let _ = provider.drain_events();

    provider
        .import_delegation(revoking_cert_bytes())
        .expect("import revoking certificate");
    assert_eq!(provider.status(), LicenseStatus::Community);
    assert_eq!(
        provider.drain_events(),
        vec![LicenseEvent::LicenseRevoked {
            license_id: "lic-0001".to_owned(),
            issuer_key_id: ISSUER_KEY_ID.to_owned(),
        }]
    );
}

#[test]
fn failed_persist_leaves_the_trust_set_and_the_active_license_unchanged() {
    let clock = Arc::new(ManualClock::new(ISSUED_AT + DAY_MS));
    let provider = ZlicEntitlementProvider::new(trusting_verifier(), binding(), None, clock);
    let zlic = signed_enterprise_zlic();
    assert_eq!(
        provider.verify_license(&zlic).expect("verifies").license_id,
        "lic-0001"
    );
    assert_eq!(
        provider.status(),
        LicenseStatus::Community,
        "verify installs nothing"
    );

    let refused = provider
        .install_license_with(&zlic, || Err("disk full"))
        .expect("license verifies");
    assert_eq!(refused, Err("disk full"));
    assert_eq!(provider.status(), LicenseStatus::Community);
    assert_eq!(provider.drain_events(), Vec::<LicenseEvent>::new());

    let installed = provider
        .install_license_with(&zlic, || Ok::<(), &str>(()))
        .expect("license verifies");
    assert!(matches!(installed, Ok(LicenseStatus::Valid { .. })));
    let _ = provider.drain_events();

    assert_eq!(
        provider
            .verify_delegation(revoking_cert_bytes())
            .expect("verifies")
            .cert_id,
        "ldc-0002"
    );
    let refused = provider
        .import_delegation_with(revoking_cert_bytes(), || Err("disk full"))
        .expect("certificate verifies");
    assert_eq!(refused.map(|cert| cert.cert_id), Err("disk full"));
    assert!(
        matches!(provider.status(), LicenseStatus::Valid { .. }),
        "an unpersisted revocation drops nothing"
    );
    assert_eq!(provider.drain_events(), Vec::<LicenseEvent>::new());
}
