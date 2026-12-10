//! Integration tests for the `zetik-assist` inner post-quantum E2E channel.

// Rust guideline compliant 2026-12-08

use zetik_crypto::{
    AssistCipherState, AssistEdgeHandshake, AssistRole, AssistSessionKeys, AssistSupportHandshake,
    CompositeSigningKey, CryptoError, Ed25519TlsKey, EdgeHello, Pkcs8DerKey, SuiteId, SupportAuth,
    hash_password, verify_password,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn assist_channel_types_are_send_and_sync() {
    assert_send_sync::<EdgeHello>();
    assert_send_sync::<SupportAuth>();
    assert_send_sync::<AssistEdgeHandshake>();
    assert_send_sync::<AssistSessionKeys>();
    assert_send_sync::<AssistCipherState>();
    assert_send_sync::<Ed25519TlsKey>();
    assert_send_sync::<Pkcs8DerKey>();
    assert_send_sync::<zetik_crypto::AssistRole>();
    assert_send_sync::<zetik_crypto::AssistSupportHandshake>();
}

#[test]
fn mutual_pqc_handshake_and_bidirectional_stream_roundtrip() {
    let edge_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65)
        .expect("edge signing key generation must succeed");
    let support_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65)
        .expect("support signing key generation must succeed");
    let edge_verifying = edge_sk.verifying_key();
    let support_verifying = support_sk.verifying_key();

    let (edge_hs, edge_hello) =
        AssistEdgeHandshake::initiate("ZTK-482-910", &edge_sk, vec![support_verifying])
            .expect("edge handshake initiation must succeed");
    let edge_hello_wire = edge_hello.to_bytes();
    let decoded_hello = EdgeHello::from_bytes(&edge_hello_wire).expect("valid EdgeHello wire");

    let (support_keys, support_auth) = AssistSupportHandshake::respond(
        "ZTK-482-910",
        &decoded_hello,
        &support_sk,
        Some(&edge_verifying),
    )
    .expect("support handshake response must succeed");
    let support_auth_wire = support_auth.to_bytes();
    let decoded_auth = SupportAuth::from_bytes(&support_auth_wire).expect("valid SupportAuth wire");

    let edge_keys = edge_hs
        .complete(&decoded_auth)
        .expect("edge handshake completion must succeed");

    assert_eq!(edge_keys.session_id(), support_keys.session_id());

    let mut edge_stream = edge_keys
        .derive_stream_cipher(1, AssistRole::Edge)
        .expect("edge stream cipher derivation");
    let mut support_stream = support_keys
        .derive_stream_cipher(1, AssistRole::Support)
        .expect("support stream cipher derivation");

    let msg_a = b"get_recent_jobs:limit=10";
    let frame_a = support_stream
        .seal_frame(msg_a)
        .expect("support seal_frame must succeed");
    assert_ne!(frame_a.as_slice(), msg_a.as_slice());
    let decrypted_a = edge_stream
        .open_frame(&frame_a)
        .expect("edge open_frame must succeed");
    assert_eq!(decrypted_a, msg_a);

    let msg_b = b"{\"jobs\":[]}";
    let frame_b = edge_stream
        .seal_frame(msg_b)
        .expect("edge seal_frame must succeed");
    let decrypted_b = support_stream
        .open_frame(&frame_b)
        .expect("support open_frame must succeed");
    assert_eq!(decrypted_b, msg_b);
}

#[test]
fn handshake_rejects_unauthorized_support_key_and_one_bit_tamper() {
    let edge_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge key");
    let authorized_support_sk =
        CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("authorized key");
    let rogue_support_sk =
        CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("rogue key");

    // 1. Unauthorized support key must be rejected.
    let (edge_hs, edge_hello) = AssistEdgeHandshake::initiate(
        "ZTK-111-222",
        &edge_sk,
        vec![authorized_support_sk.verifying_key()],
    )
    .expect("initiate");

    let (_rogue_keys, rogue_auth) = AssistSupportHandshake::respond(
        "ZTK-111-222",
        &edge_hello,
        &rogue_support_sk,
        Some(&edge_sk.verifying_key()),
    )
    .expect("rogue can construct signed response");

    let err = edge_hs
        .complete(&rogue_auth)
        .expect_err("unauthorized support key must be rejected");
    assert_eq!(err, CryptoError::UnauthorizedPeer);

    // 2. 1-bit tamper on EdgeHello must be rejected by Support.
    let (_edge_hs2, edge_hello2) = AssistEdgeHandshake::initiate(
        "ZTK-111-222",
        &edge_sk,
        vec![authorized_support_sk.verifying_key()],
    )
    .expect("initiate");
    let mut tampered_hello_bytes = edge_hello2.to_bytes();
    let mid = tampered_hello_bytes.len() / 2;
    tampered_hello_bytes[mid] ^= 0x01;
    if let Ok(tampered_hello) = EdgeHello::from_bytes(&tampered_hello_bytes) {
        let res = AssistSupportHandshake::respond(
            "ZTK-111-222",
            &tampered_hello,
            &authorized_support_sk,
            None,
        );
        assert!(res.is_err(), "1-bit tampered EdgeHello must fail");
    }

    // 3. 1-bit tamper on SupportAuth must be rejected by Edge.
    let (edge_hs3, edge_hello3) = AssistEdgeHandshake::initiate(
        "ZTK-333-444",
        &edge_sk,
        vec![authorized_support_sk.verifying_key()],
    )
    .expect("initiate");
    let (_keys3, auth3) = AssistSupportHandshake::respond(
        "ZTK-333-444",
        &edge_hello3,
        &authorized_support_sk,
        Some(&edge_sk.verifying_key()),
    )
    .expect("respond");
    let mut tampered_auth_bytes = auth3.to_bytes();
    let last = tampered_auth_bytes.len() - 1;
    tampered_auth_bytes[last] ^= 0x01;
    if let Ok(tampered_auth) = SupportAuth::from_bytes(&tampered_auth_bytes) {
        let res = edge_hs3.complete(&tampered_auth);
        assert!(res.is_err(), "1-bit tampered SupportAuth must fail");
    }
}

#[test]
fn stream_rejects_replay_tamper_and_zeroized_usage() {
    let edge_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge key");
    let support_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("support key");

    let (edge_hs, hello) =
        AssistEdgeHandshake::initiate("ZTK-555-666", &edge_sk, vec![support_sk.verifying_key()])
            .expect("initiate");
    let (support_keys, auth) = AssistSupportHandshake::respond(
        "ZTK-555-666",
        &hello,
        &support_sk,
        Some(&edge_sk.verifying_key()),
    )
    .expect("respond");
    let mut edge_keys = edge_hs.complete(&auth).expect("complete");

    let mut sender = support_keys
        .derive_stream_cipher(7, AssistRole::Support)
        .expect("sender");
    let mut receiver = edge_keys
        .derive_stream_cipher(7, AssistRole::Edge)
        .expect("receiver");

    let frame0 = sender.seal_frame(b"frame-0").expect("seal 0");
    let frame1 = sender.seal_frame(b"frame-1").expect("seal 1");

    // 1-bit tamper rejected without advancing recv_seq.
    let mut tampered = frame0.clone();
    let idx = tampered.len() - 1;
    tampered[idx] ^= 0x01;
    assert_eq!(
        receiver.open_frame(&tampered),
        Err(CryptoError::DecryptionFailed)
    );

    // Valid frame 0 succeeds.
    assert_eq!(receiver.open_frame(&frame0).expect("open 0"), b"frame-0");

    // Replaying frame 0 fails with ReplayDetected.
    assert_eq!(
        receiver.open_frame(&frame0),
        Err(CryptoError::ReplayDetected {
            expected: 1,
            actual: 0
        })
    );

    // Frame 1 succeeds.
    assert_eq!(receiver.open_frame(&frame1).expect("open 1"), b"frame-1");

    // Zeroizing receiver and master keys immediately prevents further crypto ops.
    receiver.zeroize_state();
    assert_eq!(
        receiver.open_frame(&frame1),
        Err(CryptoError::SessionDestroyed)
    );
    edge_keys.zeroize_state();
    assert_eq!(
        edge_keys
            .derive_stream_cipher(8, AssistRole::Edge)
            .expect_err("zeroized master keys must reject stream derivation"),
        CryptoError::SessionDestroyed
    );
}

#[test]
fn secret_bearing_assist_types_redact_debug_output() {
    let edge_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge key");
    let support_sk = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("support key");

    let (edge_hs, hello) =
        AssistEdgeHandshake::initiate("ZTK-999-888", &edge_sk, vec![support_sk.verifying_key()])
            .expect("initiate");
    let hs_debug = format!("{edge_hs:?}");
    assert!(hs_debug.contains("AssistEdgeHandshake"));
    assert!(!hs_debug.contains("edge_kem_sk"));

    let (support_keys, auth) = AssistSupportHandshake::respond(
        "ZTK-999-888",
        &hello,
        &support_sk,
        Some(&edge_sk.verifying_key()),
    )
    .expect("respond");
    let edge_keys = edge_hs.complete(&auth).expect("complete");

    let keys_debug = format!("{edge_keys:?}");
    assert!(keys_debug.contains("AssistSessionKeys"));
    assert!(!keys_debug.contains("master_key"));
    assert!(!keys_debug.contains("session_id"));

    let cipher = support_keys
        .derive_stream_cipher(3, AssistRole::Support)
        .expect("derive cipher");
    let cipher_debug = format!("{cipher:?}");
    assert!(cipher_debug.contains("AssistCipherState"));
    assert!(!cipher_debug.contains("send_key"));
    assert!(!cipher_debug.contains("recv_key"));
    assert!(!cipher_debug.contains("send_salt"));
    assert!(!cipher_debug.contains("recv_salt"));

    let tls_key = Ed25519TlsKey::generate().expect("tls key");
    let pkcs8 = tls_key.to_pkcs8_der();
    assert_eq!(pkcs8.as_bytes().len(), 48);
    let tls_debug = format!("{tls_key:?}");
    let pkcs8_debug = format!("{pkcs8:?}");
    assert_eq!(tls_debug, "Ed25519TlsKey([REDACTED])");
    assert_eq!(pkcs8_debug, "Pkcs8DerKey([REDACTED])");
    let seed_slice = &pkcs8.as_bytes()[16..];
    let seed_decimal = format!("{seed_slice:?}");
    assert!(!tls_debug.contains(&seed_decimal));
    assert!(!pkcs8_debug.contains(&seed_decimal));
}

#[test]
fn password_hashing_verifies_and_rejects_one_bit_tamper() {
    let salt = [0x42_u8; 16];
    let other_salt = [0x43_u8; 16];
    let digest = hash_password("correct-horse-battery-staple", &salt);

    assert!(verify_password(
        "correct-horse-battery-staple",
        &salt,
        &digest
    ));
    assert!(!verify_password("wrong-password", &salt, &digest));
    assert!(!verify_password(
        "correct-horse-battery-staple",
        &other_salt,
        &digest
    ));

    let mut tampered = digest;
    tampered[0] ^= 0x01;
    assert!(!verify_password(
        "correct-horse-battery-staple",
        &salt,
        &tampered
    ));
}

#[test]
fn ed25519_tls_key_pkcs8_roundtrip_and_rejects_malformed_der() {
    let seed = [0xA5_u8; 32];
    let key = Ed25519TlsKey::from_seed(seed);
    let pkcs8 = key.to_pkcs8_der();
    let restored = Ed25519TlsKey::from_pkcs8_der(pkcs8.as_bytes()).expect("valid PKCS#8 DER");

    assert_eq!(key.public_key_bytes(), restored.public_key_bytes());
    assert_eq!(
        key.sign_raw(b"zetik-pki-test"),
        restored.sign_raw(b"zetik-pki-test")
    );

    assert!(Ed25519TlsKey::from_pkcs8_der(&pkcs8.as_bytes()[..47]).is_err());
    let mut bad_prefix = pkcs8.as_bytes().to_vec();
    bad_prefix[0] ^= 0x01;
    assert!(Ed25519TlsKey::from_pkcs8_der(&bad_prefix).is_err());
}
