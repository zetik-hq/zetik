//! `.zlic` framing, signature, tamper, cap, and schema tests in direct-key mode.

// Rust guideline compliant 2026-12-11

use zetik_crypto::cbor::{CborValue, DecodeLimits, decode_canonical, encode_canonical};
use zetik_crypto::{CompositeSigningKey, Domain, SuiteId};
use zetik_license::{
    DEFAULT_GRACE_DAYS, Edition, LicenseError, LicenseVerifier, MAX_GRACE_DAYS,
    MAX_LICENSE_MODULES, MAX_ZLIC_BYTES, TrustAnchor, ZLIC_MAGIC,
};

use crate::support::{
    ISSUER_KEY_ID, cold_root, flip_bit, license_key, other_license_key, payload,
    signed_enterprise_zlic,
};

const SIG_LEN: usize = 1 + 64 + 4627;

fn direct_verifier() -> LicenseVerifier {
    LicenseVerifier::with_direct_license_key(ISSUER_KEY_ID, license_key().verifying_key())
        .expect("direct verifier")
}

fn payload_map(zlic: &[u8]) -> std::collections::BTreeMap<String, CborValue> {
    let body = &zlic[9..zlic.len() - SIG_LEN];
    match decode_canonical(body, &DecodeLimits::new(body.len(), 4)).expect("canonical payload") {
        CborValue::Map(map) => map,
        other => panic!("payload is not a map: {other:?}"),
    }
}

fn frame(
    map: std::collections::BTreeMap<String, CborValue>,
    key: &CompositeSigningKey,
    domain: Domain,
) -> Vec<u8> {
    let mut message = ZLIC_MAGIC.to_vec();
    message.push(SuiteId::Ed25519MlDsa87.as_byte());
    message.extend_from_slice(&encode_canonical(&CborValue::Map(map)));
    let signature = key.sign(domain, &message).expect("sign framed payload");
    message.extend_from_slice(&signature.to_bytes());
    message
}

#[test]
fn signed_zlic_round_trips_through_direct_key_verifier() {
    let zlic = signed_enterprise_zlic();
    assert_eq!(&zlic[..8], &ZLIC_MAGIC);
    assert_eq!(zlic[8], 0x02, "suite byte is Ed25519+ML-DSA-87");
    assert!(zlic.len() < MAX_ZLIC_BYTES);

    let verified = direct_verifier().verify(&zlic).expect("verify");
    assert_eq!(verified.payload(), &payload(Edition::Enterprise));
    assert_eq!(verified.anchor(), &TrustAnchor::DirectKey);
}

#[test]
fn payload_is_canonical_cbor_with_spec_field_names() {
    let map = payload_map(&signed_enterprise_zlic());
    let keys: Vec<&str> = map.keys().map(String::as_str).collect();
    for field in [
        "license_id",
        "issuer_key_id",
        "tenant_id",
        "edition",
        "max_sites",
        "hardware_fingerprint",
        "issued_at_utc",
        "expires_at_utc",
        "grace_days",
        "partner_id",
        "modules",
    ] {
        assert!(keys.contains(&field), "missing field {field}");
    }
    assert_eq!(map["edition"].as_text(), Some("ENTERPRISE"));
}

#[test]
fn one_bit_tamper_in_any_region_is_rejected() {
    let zlic = signed_enterprise_zlic();
    let verifier = direct_verifier();
    let sig_start = zlic.len() - SIG_LEN;

    // Payload byte: either the CBOR breaks or the signature fails; both fail closed.
    assert!(verifier.verify(&flip_bit(&zlic, 20)).is_err());
    // Ed25519 half of the signature.
    assert_eq!(
        verifier.verify(&flip_bit(&zlic, sig_start + 1 + 10)),
        Err(LicenseError::SignatureInvalid)
    );
    // ML-DSA-87 half of the signature.
    assert_eq!(
        verifier.verify(&flip_bit(&zlic, zlic.len() - 10)),
        Err(LicenseError::SignatureInvalid)
    );
    // Magic and suite byte.
    assert_eq!(
        verifier.verify(&flip_bit(&zlic, 0)),
        Err(LicenseError::BadMagic)
    );
    assert_eq!(
        verifier.verify(&flip_bit(&zlic, 8)),
        Err(LicenseError::UnexpectedSuite(0x03))
    );
}

#[test]
fn tampered_payload_with_valid_cbor_fails_signature() {
    let zlic = signed_enterprise_zlic();
    let mut map = payload_map(&zlic);
    map.insert("max_sites".to_owned(), CborValue::Unsigned(9999));
    let mut forged = ZLIC_MAGIC.to_vec();
    forged.push(0x02);
    forged.extend_from_slice(&encode_canonical(&CborValue::Map(map)));
    forged.extend_from_slice(&zlic[zlic.len() - SIG_LEN..]);
    assert_eq!(
        direct_verifier().verify(&forged),
        Err(LicenseError::SignatureInvalid)
    );
}

#[test]
fn wrong_key_with_same_id_is_rejected() {
    let zlic = payload(Edition::Enterprise)
        .sign(other_license_key())
        .expect("sign with other key");
    assert_eq!(
        direct_verifier().verify(&zlic),
        Err(LicenseError::SignatureInvalid)
    );
}

#[test]
fn unknown_issuer_key_id_is_rejected() {
    let mut other = payload(Edition::Pro);
    other.issuer_key_id = "la-unknown".to_owned();
    let zlic = other.sign(license_key()).expect("sign");
    assert_eq!(
        direct_verifier().verify(&zlic),
        Err(LicenseError::UnknownIssuerKey("la-unknown".to_owned()))
    );
}

#[test]
fn wrong_domain_signature_is_rejected() {
    let map = payload_map(&signed_enterprise_zlic());
    let forged = frame(map, license_key(), Domain::LicenseDelegation);
    assert_eq!(
        direct_verifier().verify(&forged),
        Err(LicenseError::SignatureInvalid)
    );
}

#[test]
fn input_one_byte_over_cap_is_rejected_before_parsing() {
    let oversized = vec![0_u8; MAX_ZLIC_BYTES + 1];
    assert_eq!(
        direct_verifier().verify(&oversized),
        Err(LicenseError::InputTooLarge {
            len: MAX_ZLIC_BYTES + 1,
            max: MAX_ZLIC_BYTES,
        })
    );
}

#[test]
fn truncated_input_is_rejected() {
    let zlic = signed_enterprise_zlic();
    assert_eq!(
        direct_verifier().verify(&zlic[..5]),
        Err(LicenseError::Truncated)
    );
    assert_eq!(
        direct_verifier().verify(&zlic[..SIG_LEN]),
        Err(LicenseError::Truncated)
    );
}

#[test]
fn unknown_payload_key_is_rejected_even_when_signed() {
    let mut map = payload_map(&signed_enterprise_zlic());
    map.insert("unlimited".to_owned(), CborValue::Bool(true));
    let forged = frame(map, license_key(), Domain::License);
    assert!(matches!(
        direct_verifier().verify(&forged),
        Err(LicenseError::InvalidField {
            field: "payload",
            ..
        })
    ));
}

#[test]
fn missing_grace_days_defaults_to_thirty() {
    let mut map = payload_map(&signed_enterprise_zlic());
    map.remove("grace_days");
    let zlic = frame(map, license_key(), Domain::License);
    let verified = direct_verifier().verify(&zlic).expect("verify");
    assert_eq!(verified.payload().grace_days, DEFAULT_GRACE_DAYS);
    assert_eq!(DEFAULT_GRACE_DAYS, 30);
}

#[test]
fn signing_requires_ml_dsa_87_key() {
    assert!(matches!(
        payload(Edition::Pro).sign(cold_root()),
        Err(LicenseError::WrongKeySuite { .. })
    ));
}

#[test]
fn schema_violations_are_refused_at_signing() {
    let mut inverted = payload(Edition::Pro);
    inverted.expires_at_unix_ms = inverted.issued_at_unix_ms;
    assert!(matches!(
        inverted.sign(license_key()),
        Err(LicenseError::InvalidField {
            field: "expires_at_utc",
            ..
        })
    ));

    let mut long_grace = payload(Edition::Pro);
    long_grace.grace_days = MAX_GRACE_DAYS + 1;
    assert!(matches!(
        long_grace.sign(license_key()),
        Err(LicenseError::InvalidField {
            field: "grace_days",
            ..
        })
    ));

    let mut no_sites = payload(Edition::Pro);
    no_sites.max_sites = 0;
    assert!(matches!(
        no_sites.sign(license_key()),
        Err(LicenseError::InvalidField {
            field: "max_sites",
            ..
        })
    ));

    let mut many_modules = payload(Edition::Pro);
    many_modules.modules = (0..=MAX_LICENSE_MODULES).map(|i| format!("m{i}")).collect();
    assert!(matches!(
        many_modules.sign(license_key()),
        Err(LicenseError::InvalidField {
            field: "modules",
            ..
        })
    ));

    let mut bad_id = payload(Edition::Pro);
    bad_id.tenant_id = "tenant with spaces".to_owned();
    assert!(matches!(
        bad_id.sign(license_key()),
        Err(LicenseError::InvalidField {
            field: "tenant_id",
            ..
        })
    ));
}

#[test]
fn direct_mode_refuses_non_ml_dsa_87_key() {
    assert!(matches!(
        LicenseVerifier::with_direct_license_key(ISSUER_KEY_ID, cold_root().verifying_key()),
        Err(LicenseError::WrongKeySuite { .. })
    ));
}
