//! Integration tests for X.509 DER SPKI extraction and `SHA-384` digests.

#![expect(
    clippy::expect_used,
    reason = "integration tests construct deterministic DER fixtures and assert exact outputs"
)]

use zetik_crypto::{
    CryptoError, Ed25519TlsKey, JwkPublicKey, JwsAlgorithm, MAX_X509_CERT_DER_BYTES, SHA384_LEN,
    compute_sha384, extract_public_key_from_x509_der, verify_jws_signature,
};

fn der_tlv(tag: u8, value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len() + 5);
    out.push(tag);
    if value.len() < 128 {
        out.push(u8::try_from(value.len()).expect("short length fits u8"));
    } else if value.len() < 256 {
        out.push(0x81);
        out.push(u8::try_from(value.len()).expect("1-byte length fits u8"));
    } else {
        out.push(0x82);
        let len_u16 = u16::try_from(value.len()).expect("2-byte length fits u16");
        out.extend_from_slice(&len_u16.to_be_bytes());
    }
    out.extend_from_slice(value);
    out
}

fn der_bit_string(bytes: &[u8]) -> Vec<u8> {
    let mut inner = Vec::with_capacity(bytes.len() + 1);
    inner.push(0x00);
    inner.extend_from_slice(bytes);
    der_tlv(0x03, &inner)
}

fn der_positive_int(bytes: &[u8]) -> Vec<u8> {
    if bytes.first().is_some_and(|&b| (b & 0x80) != 0) {
        let mut padded = Vec::with_capacity(bytes.len() + 1);
        padded.push(0x00);
        padded.extend_from_slice(bytes);
        der_tlv(0x02, &padded)
    } else {
        der_tlv(0x02, bytes)
    }
}

fn wrap_spki_in_x509(spki_der: &[u8]) -> Vec<u8> {
    let version = der_tlv(0xA0, &der_tlv(0x02, &[0x02])); // v3
    let serial = der_tlv(0x02, &[0x01]);
    let alg_id = der_tlv(0x30, &der_tlv(0x06, &[0x2B, 0x65, 0x70]));
    let empty_name = der_tlv(0x30, &[]);
    let validity = der_tlv(0x30, &[]);

    let mut tbs_body = Vec::new();
    tbs_body.extend_from_slice(&version);
    tbs_body.extend_from_slice(&serial);
    tbs_body.extend_from_slice(&alg_id);
    tbs_body.extend_from_slice(&empty_name);
    tbs_body.extend_from_slice(&validity);
    tbs_body.extend_from_slice(&empty_name);
    tbs_body.extend_from_slice(spki_der);
    let tbs = der_tlv(0x30, &tbs_body);

    let mut cert_body = Vec::new();
    cert_body.extend_from_slice(&tbs);
    cert_body.extend_from_slice(&alg_id);
    cert_body.extend_from_slice(&der_bit_string(&[0xAA_u8; 64]));
    der_tlv(0x30, &cert_body)
}

#[test]
fn sha384_matches_nist_fips_180_4_vector() {
    // FIPS 180-4 official SHA-384("abc") vector.
    let digest = compute_sha384(b"abc");
    assert_eq!(digest.len(), SHA384_LEN);
    let expected: [u8; 48] = [
        0xcb, 0x00, 0x75, 0x3f, 0x45, 0xa3, 0x5e, 0x8b, 0xb5, 0xa0, 0x3d, 0x69, 0x9a, 0xc6, 0x50,
        0x07, 0x27, 0x2c, 0x32, 0xab, 0x0e, 0xde, 0xd1, 0x63, 0x1a, 0x8b, 0x60, 0x5a, 0x43, 0xff,
        0x5b, 0xed, 0x80, 0x86, 0x07, 0x2b, 0xa1, 0xe7, 0xcc, 0x23, 0x58, 0xba, 0xec, 0xa1, 0x34,
        0xc8, 0x25, 0xa7,
    ];
    assert_eq!(digest, expected);
}

#[test]
fn extract_ed25519_spki_and_verify_signature() {
    let key = Ed25519TlsKey::from_seed([0x42_u8; 32]);
    let pk_bytes = key.public_key_bytes();
    let alg = der_tlv(0x30, &der_tlv(0x06, &[0x2B, 0x65, 0x70]));
    let mut spki_inner = alg;
    spki_inner.extend_from_slice(&der_bit_string(&pk_bytes));
    let spki = der_tlv(0x30, &spki_inner);
    let cert_der = wrap_spki_in_x509(&spki);

    let extracted = extract_public_key_from_x509_der(&cert_der).expect("extract Ed25519 SPKI");
    assert_eq!(
        extracted,
        JwkPublicKey::Ed25519 {
            public_key: pk_bytes
        }
    );

    let msg = b"<ds:SignedInfo>canonical</ds:SignedInfo>";
    let sig = key.sign_raw(msg);
    verify_jws_signature(JwsAlgorithm::EdDsa, &extracted, msg, sig)
        .expect("Ed25519 signature must verify with extracted X.509 SPKI");
}

#[test]
fn extract_p256_p384_and_rsa_spki() {
    // P-256 SPKI
    let x256 = [0x11_u8; 32];
    let y256 = [0x22_u8; 32];
    let mut point256 = vec![0x04_u8];
    point256.extend_from_slice(&x256);
    point256.extend_from_slice(&y256);
    let mut ec_alg256 = der_tlv(0x06, &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01]);
    ec_alg256.extend_from_slice(&der_tlv(
        0x06,
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07],
    ));
    let mut spki256_inner = der_tlv(0x30, &ec_alg256);
    spki256_inner.extend_from_slice(&der_bit_string(&point256));
    let cert256 = wrap_spki_in_x509(&der_tlv(0x30, &spki256_inner));
    assert_eq!(
        extract_public_key_from_x509_der(&cert256).expect("extract P-256"),
        JwkPublicKey::P256 { x: x256, y: y256 }
    );

    // P-384 SPKI
    let x384 = [0x33_u8; 48];
    let y384 = [0x44_u8; 48];
    let mut point384 = vec![0x04_u8];
    point384.extend_from_slice(&x384);
    point384.extend_from_slice(&y384);
    let mut ec_alg384 = der_tlv(0x06, &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01]);
    ec_alg384.extend_from_slice(&der_tlv(0x06, &[0x2B, 0x81, 0x04, 0x00, 0x22]));
    let mut spki384_inner = der_tlv(0x30, &ec_alg384);
    spki384_inner.extend_from_slice(&der_bit_string(&point384));
    let cert384 = wrap_spki_in_x509(&der_tlv(0x30, &spki384_inner));
    assert_eq!(
        extract_public_key_from_x509_der(&cert384).expect("extract P-384"),
        JwkPublicKey::P384 { x: x384, y: y384 }
    );

    // RSA SPKI (2048-bit modulus with high bit set to verify leading 0x00 stripping)
    let modulus = vec![0xD5_u8; 256];
    let exponent = vec![0x01_u8, 0x00, 0x01];
    let mut rsa_seq_inner = der_positive_int(&modulus);
    rsa_seq_inner.extend_from_slice(&der_positive_int(&exponent));
    let rsa_pub_der = der_tlv(0x30, &rsa_seq_inner);
    let mut rsa_alg = der_tlv(
        0x06,
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01],
    );
    rsa_alg.extend_from_slice(&[0x05, 0x00]); // NULL
    let mut spki_rsa_inner = der_tlv(0x30, &rsa_alg);
    spki_rsa_inner.extend_from_slice(&der_bit_string(&rsa_pub_der));
    let cert_rsa = wrap_spki_in_x509(&der_tlv(0x30, &spki_rsa_inner));
    assert_eq!(
        extract_public_key_from_x509_der(&cert_rsa).expect("extract RSA"),
        JwkPublicKey::Rsa {
            modulus_be: modulus,
            exponent_be: exponent,
        }
    );
}

#[test]
fn rejects_over_cap_empty_and_malformed_x509_der() {
    assert_eq!(
        extract_public_key_from_x509_der([]),
        Err(CryptoError::KeyParsingFailed)
    );
    let over_cap = vec![0x30_u8; MAX_X509_CERT_DER_BYTES + 1];
    assert_eq!(
        extract_public_key_from_x509_der(&over_cap),
        Err(CryptoError::KeyParsingFailed)
    );
    // Indefinite length must be rejected.
    assert_eq!(
        extract_public_key_from_x509_der([0x30, 0x80, 0x00, 0x00]),
        Err(CryptoError::KeyParsingFailed)
    );
}
