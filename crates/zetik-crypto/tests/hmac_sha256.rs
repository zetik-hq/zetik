//! RFC 4231 test vectors and verification checks for HMAC-SHA256.

// Rust guideline compliant 2026-12-08

use zetik_crypto::{
    HMAC_SHA1_LEN, HMAC_SHA256_LEN, compute_hmac_sha1, compute_hmac_sha256, verify_hmac_sha1,
    verify_hmac_sha256,
};

fn decode_hex(hex: &str) -> Vec<u8> {
    assert_eq!(hex.len() % 2, 0);
    let mut out = Vec::with_capacity(hex.len() / 2);
    let (chunks, remainder) = hex.as_bytes().as_chunks::<2>();
    assert_eq!(remainder, []);
    for &[hi_b, lo_b] in chunks {
        let hi = hex_nibble(hi_b);
        let lo = hex_nibble(lo_b);
        out.push((hi << 4) | lo);
    }
    out
}

fn hex_nibble(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => panic!("invalid hex byte: {b}"),
    }
}

#[test]
fn rfc4231_test_case_1() {
    let key = [0x0b_u8; 20];
    let data = b"Hi There";
    let expected = decode_hex("b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");

    let mac = compute_hmac_sha256(&key, data);
    assert_eq!(mac.len(), HMAC_SHA256_LEN);
    assert_eq!(mac.as_slice(), expected.as_slice());
    assert!(verify_hmac_sha256(&key, data, &expected));
}

#[test]
fn rfc4231_test_case_2_jefe() {
    let key = b"Jefe";
    let data = b"what do ya want for nothing?";
    let expected = decode_hex("5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");

    let mac = compute_hmac_sha256(key, data);
    assert_eq!(mac.as_slice(), expected.as_slice());
    assert!(verify_hmac_sha256(key, data, &expected));
}

#[test]
fn rfc4231_test_case_6_long_key_exceeding_block_size() {
    let key = [0xaa_u8; 131];
    let data = b"Test Using Larger Than Block-Size Key - Hash Key First";
    let expected = decode_hex("60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54");

    let mac = compute_hmac_sha256(&key, data);
    assert_eq!(mac.as_slice(), expected.as_slice());
    assert!(verify_hmac_sha256(&key, data, &expected));
}

#[test]
fn rfc4231_test_case_7_long_key_and_data() {
    let key = [0xaa_u8; 131];
    let data = b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.";
    let expected = decode_hex("9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2");

    let mac = compute_hmac_sha256(&key, data);
    assert_eq!(mac.as_slice(), expected.as_slice());
    assert!(verify_hmac_sha256(&key, data, &expected));
}

#[test]
fn verify_rejects_tampered_mac_or_wrong_length() {
    let key = b"whsec_test_secret";
    let data = b"1700000000.{\"event_type\":\"job_completed\"}";
    let mut mac = compute_hmac_sha256(key, data);
    assert!(verify_hmac_sha256(key, data, &mac));

    mac[0] ^= 0x01;
    assert!(!verify_hmac_sha256(key, data, &mac));
    assert!(!verify_hmac_sha256(key, data, &mac[..16]));
    assert!(!verify_hmac_sha256(
        b"wrong_secret",
        data,
        &compute_hmac_sha256(key, data)
    ));

    // Flip 1 bit in the authenticated message `data`.
    let valid_mac = compute_hmac_sha256(key, data);
    let mut tampered_data = data.to_vec();
    tampered_data[0] ^= 0x01;
    assert!(!verify_hmac_sha256(key, &tampered_data, &valid_mac));
}

#[test]
fn rfc2202_hmac_sha1_test_vectors_and_tamper_rejection() {
    // RFC 2202 test case 1
    let key1 = [0x0b_u8; 20];
    let data1 = b"Hi There";
    let expected1 = decode_hex("b617318655057264e28bc0b6fb378c8ef146be00");
    let mac1 = compute_hmac_sha1(&key1, data1);
    assert_eq!(mac1.len(), HMAC_SHA1_LEN);
    assert_eq!(mac1.as_slice(), expected1.as_slice());
    assert!(verify_hmac_sha1(&key1, data1, &expected1));

    // RFC 2202 test case 2
    let key2 = b"Jefe";
    let data2 = b"what do ya want for nothing?";
    let expected2 = decode_hex("effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
    let mac2 = compute_hmac_sha1(key2, data2);
    assert_eq!(mac2.as_slice(), expected2.as_slice());
    assert!(verify_hmac_sha1(key2, data2, &expected2));

    // RFC 2202 test case 6 (key longer than 64-byte block size)
    let key6 = [0xaa_u8; 80];
    let data6 = b"Test Using Larger Than Block-Size Key - Hash Key First";
    let expected6 = decode_hex("aa4ae5e15272d00e95705637ce8a3b55ed402112");
    assert_eq!(
        compute_hmac_sha1(&key6, data6).as_slice(),
        expected6.as_slice()
    );

    // 1-bit tamper rejection
    let mut bad = mac1;
    bad[0] ^= 0x01;
    assert!(!verify_hmac_sha1(&key1, data1, &bad));
    assert!(!verify_hmac_sha1(&key1, data1, &mac1[..10]));
}
