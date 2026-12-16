//! Reference vectors for the OPC-UA `Basic256Sha256` primitives: SHA-1, `P_SHA256`,
//! AES-256-CBC, RSA-OAEP-SHA1, and RSASSA-PKCS1-v1_5-SHA256.
//!
//! RSA fixtures under `tests/fixtures/rsa/` come from the `openssl` CLI: the
//! signature from `openssl dgst -sha256 -sign`, the ciphertext from
//! `openssl pkeyutl -encrypt -pkeyopt rsa_padding_mode:oaep -pkeyopt rsa_oaep_md:sha1`.

// Rust guideline compliant 2026-12-13

use zetik_crypto::{
    AES_BLOCK_LEN, CryptoError, MAX_P_SHA256_OUTPUT_BYTES, RsaPrivateKey, RsaPublicKey, SHA1_LEN,
    aes256_cbc_decrypt, aes256_cbc_encrypt, compute_sha1, derive_p_sha256, random_bytes,
};

const TEST_KEY_PKCS8: &[u8] = include_bytes!("fixtures/rsa/test-key.pk8.der");
const TEST_KEY_PKCS1: &[u8] = include_bytes!("fixtures/rsa/test-key.pkcs1.der");
const TEST_CERT: &[u8] = include_bytes!("fixtures/rsa/test-cert.der");
const MESSAGE: &[u8] = include_bytes!("fixtures/rsa/message.bin");
const OPENSSL_SIGNATURE: &[u8] = include_bytes!("fixtures/rsa/message.sig");
const OAEP_PLAIN: &[u8] = include_bytes!("fixtures/rsa/oaep-plain.bin");
const OPENSSL_OAEP_CIPHER: &[u8] = include_bytes!("fixtures/rsa/oaep-cipher.bin");

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap_or_default())
        .collect()
}

fn flip_bit(bytes: &[u8], index: usize) -> Vec<u8> {
    let mut out = bytes.to_vec();
    out[index] ^= 0x01;
    out
}

#[test]
fn sha1_matches_the_fips_180_abc_vector() {
    let digest = compute_sha1(b"abc");
    assert_eq!(digest.len(), SHA1_LEN);
    assert_eq!(
        digest.to_vec(),
        hex("a9993e364706816aba3e25717850c26c9cd0d89d")
    );
}

#[test]
fn p_sha256_matches_openssl_tls12_prf() -> Result<(), CryptoError> {
    // `openssl kdf -keylen 80 -kdfopt digest:SHA256 -kdfopt hexsecret:00..1f
    //  -kdfopt hexseed:20..3f TLS1-PRF`
    let secret: Vec<u8> = (0x00..=0x1f).collect();
    let seed: Vec<u8> = (0x20..=0x3f).collect();
    let expected = hex(concat!(
        "b72593c43fee5fafa0256cd6bb904ff40c066a225db95f66dd744e20858a2220",
        "ddf75067e3d76ac714c08e24eabd85ff425d7f5fb25e6e083b94b174e29db89b",
        "c513e9172274d5ed54e52a3552901ae0",
    ));
    let derived = derive_p_sha256(&secret, &seed, 80)?;
    assert_eq!(derived.as_slice(), expected.as_slice());
    let prefix = derive_p_sha256(&secret, &seed, 20)?;
    assert_eq!(prefix.as_slice(), &expected[..20]);
    Ok(())
}

#[test]
fn p_sha256_refuses_output_over_the_cap() {
    let result = derive_p_sha256(b"secret", b"seed", MAX_P_SHA256_OUTPUT_BYTES + 1);
    assert!(matches!(result, Err(CryptoError::InvalidKeyLength { .. })));
}

#[test]
fn aes256_cbc_matches_nist_sp800_38a_f25() -> Result<(), CryptoError> {
    let key = hex("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4");
    let iv = hex("000102030405060708090a0b0c0d0e0f");
    let plain = hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
    let cipher = hex("f58c4c04d6e5f1ba779eabfb5f7bfbd69cfc4e967edb808d679f777bc6702c7d");

    let mut buffer = plain.clone();
    aes256_cbc_encrypt(&key, &iv, &mut buffer)?;
    assert_eq!(buffer, cipher);
    aes256_cbc_decrypt(&key, &iv, &mut buffer)?;
    assert_eq!(buffer, plain);
    Ok(())
}

#[test]
fn aes256_cbc_rejects_bad_lengths() {
    let key = [0_u8; 32];
    let iv = [0_u8; AES_BLOCK_LEN];
    let mut partial = [0_u8; 17];
    assert!(aes256_cbc_encrypt(&key, &iv, &mut partial).is_err());
    assert!(aes256_cbc_decrypt(&key, &iv, &mut partial).is_err());
    let mut block = [0_u8; 16];
    assert!(aes256_cbc_encrypt(&key[..31], &iv, &mut block).is_err());
    assert!(aes256_cbc_encrypt(&key, &iv[..15], &mut block).is_err());
}

#[test]
fn pkcs1_sha256_signature_matches_openssl_for_both_key_encodings() -> Result<(), CryptoError> {
    let from_pkcs8 = RsaPrivateKey::from_pkcs8_der(TEST_KEY_PKCS8)?;
    let from_pkcs1 = RsaPrivateKey::from_pkcs1_der(TEST_KEY_PKCS1)?;
    assert_eq!(from_pkcs8.modulus_len(), 256);
    assert_eq!(from_pkcs8.sign_pkcs1v15_sha256(MESSAGE)?, OPENSSL_SIGNATURE);
    assert_eq!(from_pkcs1.sign_pkcs1v15_sha256(MESSAGE)?, OPENSSL_SIGNATURE);
    Ok(())
}

#[test]
fn certificate_public_key_verifies_and_rejects_tampering() -> Result<(), CryptoError> {
    let public = RsaPublicKey::from_x509_der(TEST_CERT)?;
    assert_eq!(public.modulus_len(), 256);
    assert!(public.verify_pkcs1v15_sha256(MESSAGE, OPENSSL_SIGNATURE));
    assert!(!public.verify_pkcs1v15_sha256(&flip_bit(MESSAGE, 0), OPENSSL_SIGNATURE));
    assert!(!public.verify_pkcs1v15_sha256(MESSAGE, &flip_bit(OPENSSL_SIGNATURE, 100)));
    assert!(!public.verify_pkcs1v15_sha256(MESSAGE, &OPENSSL_SIGNATURE[1..]));

    let private = RsaPrivateKey::from_pkcs8_der(TEST_KEY_PKCS8)?;
    assert_eq!(private.public_key(), public);
    Ok(())
}

#[test]
fn oaep_sha1_decrypts_openssl_ciphertext_and_rejects_tampering() -> Result<(), CryptoError> {
    let private = RsaPrivateKey::from_pkcs8_der(TEST_KEY_PKCS8)?;
    assert_eq!(
        private.decrypt_oaep_sha1(OPENSSL_OAEP_CIPHER)?.as_slice(),
        OAEP_PLAIN
    );
    assert!(matches!(
        private.decrypt_oaep_sha1(&flip_bit(OPENSSL_OAEP_CIPHER, 200)),
        Err(CryptoError::DecryptionFailed)
    ));
    assert!(
        private
            .decrypt_oaep_sha1(&OPENSSL_OAEP_CIPHER[1..])
            .is_err()
    );
    Ok(())
}

#[test]
fn oaep_sha1_round_trips_and_caps_the_plaintext() -> Result<(), CryptoError> {
    let private = RsaPrivateKey::from_pkcs8_der(TEST_KEY_PKCS8)?;
    let public = RsaPublicKey::from_x509_der(TEST_CERT)?;
    // RFC 8017 7.1.1: mLen <= k - 2hLen - 2, so 256 - 42 = 214 for SHA-1.
    assert_eq!(public.oaep_sha1_max_plaintext_len(), 214);
    let plain = vec![0xA5_u8; 214];
    let first = public.encrypt_oaep_sha1(&plain)?;
    let second = public.encrypt_oaep_sha1(&plain)?;
    assert_eq!(first.len(), 256);
    assert_ne!(first, second, "OAEP draws a fresh random seed");
    assert_eq!(private.decrypt_oaep_sha1(&first)?.as_slice(), plain);
    assert!(public.encrypt_oaep_sha1(&[0_u8; 215]).is_err());
    Ok(())
}

#[test]
fn wrong_key_and_wrong_input_are_refused() {
    assert!(RsaPrivateKey::from_pkcs8_der(TEST_CERT).is_err());
    assert!(RsaPrivateKey::from_pkcs1_der(TEST_KEY_PKCS8).is_err());
    assert!(RsaPublicKey::from_x509_der(TEST_KEY_PKCS8).is_err());
    assert!(RsaPublicKey::from_x509_der(&TEST_CERT[..TEST_CERT.len() - 1]).is_err());
}

#[test]
fn private_key_debug_is_redacted() -> Result<(), CryptoError> {
    let private = RsaPrivateKey::from_pkcs8_der(TEST_KEY_PKCS8)?;
    let debug = format!("{private:?}");
    assert!(debug.contains("REDACTED"));
    assert!(!debug.contains("modulus"));
    Ok(())
}

#[test]
fn random_bytes_are_fresh() -> Result<(), CryptoError> {
    let first = random_bytes(32)?;
    let second = random_bytes(32)?;
    assert_eq!(first.len(), 32);
    assert_ne!(first, second);
    Ok(())
}

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn rsa_key_types_are_send_and_sync() {
    assert_send_sync::<RsaPrivateKey>();
    assert_send_sync::<RsaPublicKey>();
}
