//! Integration tests for RFC 6238 / RFC 4226 TOTP primitives in `zetik-crypto`.

// Rust guideline compliant 2026-10-09

use zetik_crypto::{
    CryptoError, TOTP_SECRET_LEN, TotpSecret, base32_decode, base32_encode, compute_hotp_code,
    compute_totp_code, verify_totp_code,
};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn totp_secret_is_send_sync_and_redacts_debug() {
    assert_send_sync::<TotpSecret>();

    let secret = TotpSecret::from_bytes(*b"12345678901234567890");
    let debug_str = format!("{secret:?}");
    assert!(debug_str.contains("REDACTED"));
    assert!(!debug_str.contains("1234567890"));
    assert!(!debug_str.contains(&secret.to_base32()));
}

#[test]
fn rfc4226_and_rfc6238_sha1_vectors_match() {
    // RFC 4226 Appendix D & RFC 6238 Appendix B SHA-1 test seed: "12345678901234567890"
    let seed = b"12345678901234567890";
    assert_eq!(compute_hotp_code(seed, 0), "755224");
    assert_eq!(compute_hotp_code(seed, 1), "287082");
    assert_eq!(compute_hotp_code(seed, 2), "359152");
    assert_eq!(compute_totp_code(seed, 59), "287082");
    assert_eq!(compute_totp_code(seed, 1_111_111_109), "081804");
}

#[test]
fn base32_round_trip_and_invalid_rejection() {
    let secret = TotpSecret::from_bytes(*b"12345678901234567890");
    let b32 = secret.to_base32();
    assert_eq!(b32, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
    let parsed = TotpSecret::from_base32(&b32.to_ascii_lowercase()).expect("decode base32");
    assert_eq!(parsed, secret);

    assert_eq!(base32_encode(b""), "");
    assert_eq!(
        base32_decode("invalid!char"),
        Err(CryptoError::InvalidBase32)
    );
    assert_eq!(
        TotpSecret::from_base32("MZXW6==="),
        Err(CryptoError::InvalidKeyLength {
            expected: TOTP_SECRET_LEN,
            actual: 3,
        })
    );
}

#[test]
fn verify_totp_enforces_skew_and_replay_protection() {
    let secret = TotpSecret::generate().expect("generate secret");
    let now = 1_750_000_050_i64;
    let code = compute_totp_code(secret.as_bytes(), now.cast_unsigned());

    let matched =
        verify_totp_code(secret.as_bytes(), &code, now, None).expect("fresh code must verify");
    assert_eq!(
        verify_totp_code(secret.as_bytes(), &code, now, Some(matched)),
        None
    );
    assert_eq!(
        verify_totp_code(secret.as_bytes(), "000000", now + 300, None),
        None
    );

    let uri = secret.otpauth_uri("Zetik Hub", "hubadmin");
    assert!(uri.starts_with("otpauth://totp/Zetik%20Hub:hubadmin?secret="));
    assert!(uri.contains(&format!("secret={}", secret.to_base32())));
    assert!(uri.contains("digits=6&period=30"));
}
