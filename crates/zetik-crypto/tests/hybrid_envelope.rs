//! Integration tests for `X25519 + ML-KEM-768/1024` hybrid KEM and `AES-256-GCM` envelopes.

#![expect(
    clippy::expect_used,
    reason = "integration tests assert fallible results with expect"
)]

// Rust guideline compliant 2026-10-09

use zetik_crypto::{
    CryptoError, Domain, HybridDecapsulationKey, HybridEncapsulationKey, HybridEnvelope, SuiteId,
    SymmetricKey, decrypt_aead, encrypt_aead,
};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<SymmetricKey>();
    assert_send_sync::<HybridDecapsulationKey>();
    assert_send_sync::<HybridEncapsulationKey>();
    assert_send_sync::<HybridEnvelope>();
};

#[test]
fn standalone_aes_256_gcm_round_trip_and_tamper_rejection() {
    let key = SymmetricKey::from_bytes([0x5A_u8; 32]);
    let rendered = format!("{key:?}");
    assert!(rendered.contains("SymmetricKey"));
    assert!(!rendered.contains("90"));
    assert!(!rendered.contains("5a"));

    let nonce = [0x11_u8; 12];
    let aad = b"ZTK\x01DIAG";
    let plaintext = b"1000 scrubbed thermal print frames";

    let ciphertext = encrypt_aead(&key, &nonce, aad, plaintext).expect("encrypt must succeed");
    let decrypted = decrypt_aead(&key, &nonce, aad, &ciphertext).expect("decrypt must succeed");
    assert_eq!(decrypted, plaintext);

    // 1-bit flip in ciphertext fails
    let mut bad_ct = ciphertext.clone();
    bad_ct[0] ^= 0x01;
    assert_eq!(
        decrypt_aead(&key, &nonce, aad, &bad_ct),
        Err(CryptoError::DecryptionFailed)
    );

    // Wrong AAD fails
    assert_eq!(
        decrypt_aead(&key, &nonce, b"ZTK\x01DIFF", &ciphertext),
        Err(CryptoError::DecryptionFailed)
    );

    // Wrong nonce fails
    let mut bad_nonce = nonce;
    bad_nonce[11] ^= 0x01;
    assert_eq!(
        decrypt_aead(&key, &bad_nonce, aad, &ciphertext),
        Err(CryptoError::DecryptionFailed)
    );
}

fn test_hybrid_suite(suite: SuiteId, seed: [u8; 64]) {
    let dk = HybridDecapsulationKey::from_seed(suite, &seed).expect("hybrid keygen must succeed");
    assert_eq!(dk.suite(), suite);

    let rendered = format!("{dk:?}");
    assert!(rendered.contains("HybridDecapsulationKey"));
    assert!(!rendered.contains("33"));

    let ek = dk.encapsulation_key();
    assert_eq!(ek.suite(), suite);
    let ek_bytes = ek.to_bytes();
    assert_eq!(ek_bytes[0], suite.as_byte());
    let ek_parsed = HybridEncapsulationKey::from_bytes(&ek_bytes).expect("ek bytes must parse");
    assert_eq!(ek_parsed, ek);

    let aad = b"ZTK\x01DIAG-site-lyon-01";
    let plaintext = b"air-gap blackbox payload";

    let envelope = ek_parsed
        .seal(Domain::Envelope, aad, plaintext)
        .expect("hybrid seal must succeed");
    assert_eq!(envelope.suite(), suite);

    let env_bytes = envelope.to_bytes();
    assert_eq!(env_bytes[0], suite.as_byte());
    let env_parsed = HybridEnvelope::from_bytes(&env_bytes).expect("envelope bytes must parse");

    let opened = dk
        .open(Domain::Envelope, aad, &env_parsed)
        .expect("hybrid open must succeed");
    assert_eq!(opened, plaintext);

    // Negative 1: 1-bit flip in ephemeral X25519 public key (bytes 1..33)
    let mut bad_x25519 = env_bytes.clone();
    bad_x25519[1] ^= 0x01;
    let env_bad_x = HybridEnvelope::from_bytes(&bad_x25519).expect("wire len unchanged");
    assert_eq!(
        dk.open(Domain::Envelope, aad, &env_bad_x),
        Err(CryptoError::DecryptionFailed)
    );

    // Negative 2: 1-bit flip in ML-KEM ciphertext (bytes 33..)
    let mut bad_kem = env_bytes.clone();
    bad_kem[1 + 32 + 16] ^= 0x80;
    let env_bad_kem = HybridEnvelope::from_bytes(&bad_kem).expect("wire len unchanged");
    assert_eq!(
        dk.open(Domain::Envelope, aad, &env_bad_kem),
        Err(CryptoError::DecryptionFailed)
    );

    // Negative 3: 1-bit flip in AES-256-GCM ciphertext / tag (last byte)
    let mut bad_aead = env_bytes.clone();
    let last = bad_aead.len() - 1;
    bad_aead[last] ^= 0x01;
    let env_bad_aead = HybridEnvelope::from_bytes(&bad_aead).expect("wire len unchanged");
    assert_eq!(
        dk.open(Domain::Envelope, aad, &env_bad_aead),
        Err(CryptoError::DecryptionFailed)
    );

    // Negative 4: wrong domain
    assert_eq!(
        dk.open(Domain::License, aad, &env_parsed),
        Err(CryptoError::DecryptionFailed)
    );

    // Negative 5: wrong AAD
    assert_eq!(
        dk.open(Domain::Envelope, b"wrong-aad", &env_parsed),
        Err(CryptoError::DecryptionFailed)
    );

    // Negative 6: wrong recipient key
    let mut other_seed = seed;
    other_seed[0] ^= 0xFF;
    let other_dk = HybridDecapsulationKey::from_seed(suite, &other_seed).expect("other keygen");
    assert_eq!(
        other_dk.open(Domain::Envelope, aad, &env_parsed),
        Err(CryptoError::DecryptionFailed)
    );
}

#[test]
fn x25519_ml_kem_768_seal_open_and_negative_tamper() {
    test_hybrid_suite(SuiteId::X25519MlKem768Aes256Gcm, [0x21_u8; 64]);
}

#[test]
fn x25519_ml_kem_1024_seal_open_and_negative_tamper() {
    test_hybrid_suite(SuiteId::X25519MlKem1024Aes256Gcm, [0x22_u8; 64]);
}

#[test]
fn reserved_cnsa_suite_returns_unsupported_cleanly() {
    assert_eq!(
        HybridDecapsulationKey::generate(SuiteId::SecP384r1MlKem1024Aes256Gcm).err(),
        Some(CryptoError::UnsupportedSuite(
            SuiteId::SecP384r1MlKem1024Aes256Gcm
        ))
    );
    assert_eq!(
        HybridDecapsulationKey::generate(SuiteId::Ed25519MlDsa65).err(),
        Some(CryptoError::UnsupportedSuite(SuiteId::Ed25519MlDsa65))
    );
}
