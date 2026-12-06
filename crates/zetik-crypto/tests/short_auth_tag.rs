//! Integration tests for `KMAC256` Base32 Crockford short anti-counterfeit tags.

#![expect(
    clippy::expect_used,
    reason = "integration tests assert fallible results with expect"
)]

// Rust guideline compliant 2026-10-09

use zetik_crypto::{CryptoError, Domain, ShortAuthTag, ShortAuthTagKey, TagBitLength};

const CROCKFORD_ALPHABET: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<ShortAuthTagKey>();
    assert_send_sync::<TagBitLength>();
    assert_send_sync::<ShortAuthTag>();
};

#[test]
fn short_auth_tag_key_debug_is_redacted() {
    let key = ShortAuthTagKey::from_bytes([0xCD_u8; 32]);
    let rendered = format!("{key:?}");
    assert!(rendered.contains("ShortAuthTagKey"));
    assert!(!rendered.contains("205"));
    assert!(!rendered.contains("cd"));
}

#[test]
fn generates_expected_crockford_lengths_and_alphabet() {
    let key = ShortAuthTagKey::from_bytes([0x33_u8; 32]);
    let payload = b"https://id.zetik.io/01/03760123456789/21/SN00042";

    let cases = [
        (TagBitLength::Bits80, 16_usize),
        (TagBitLength::Bits96, 20_usize),
        (TagBitLength::Bits110, 22_usize),
        (TagBitLength::Bits128, 26_usize),
    ];

    assert_eq!(TagBitLength::default(), TagBitLength::Bits96);

    for (bits, expected_len) in cases {
        let tag = key.compute(Domain::LabelTag, payload, bits);
        let text = tag.as_str();
        assert_eq!(text.len(), expected_len);
        assert_eq!(tag.to_string(), text);
        assert!(
            text.chars().all(|c| CROCKFORD_ALPHABET.contains(c)),
            "tag `{text}` contains non-Crockford character"
        );
        key.verify(Domain::LabelTag, payload, bits, text)
            .expect("exact tag must verify");
    }
}

#[test]
fn accepts_crockford_human_entry_normalization() {
    let key = ShortAuthTagKey::from_bytes([0x77_u8; 32]);
    let payload = b"GS1-AI-91-ANTI-COUNTERFEIT";
    let tag = key.compute(Domain::LabelTag, payload, TagBitLength::Bits96);
    let canonical = tag.as_str();

    // Lowercase + hyphens + Crockford lookalikes ('0' -> 'o', '1' -> 'i'/'l')
    let mut human_entered = String::new();
    for (idx, ch) in canonical.chars().enumerate() {
        if idx > 0 && idx % 4 == 0 {
            human_entered.push('-');
        }
        let mapped = match ch {
            '0' => 'o',
            '1' if idx % 2 == 0 => 'i',
            '1' => 'L',
            other => other.to_ascii_lowercase(),
        };
        human_entered.push(mapped);
    }

    key.verify(
        Domain::LabelTag,
        payload,
        TagBitLength::Bits96,
        &human_entered,
    )
    .expect("normalized Crockford tag must verify");
}

#[test]
fn rejects_tampering_wrong_key_wrong_domain_and_invalid_crockford() {
    let key = ShortAuthTagKey::from_bytes([0x55_u8; 32]);
    let other_key = ShortAuthTagKey::from_bytes([0x56_u8; 32]);
    let payload = b"010376012345678921SERIAL999";

    let tag = key.compute(Domain::LabelTag, payload, TagBitLength::Bits96);
    let mut tampered = tag.as_str().as_bytes().to_vec();
    tampered[0] = if tampered[0] == b'0' { b'1' } else { b'0' };
    let tampered_str = String::from_utf8(tampered).expect("ascii");

    // 1-char tamper fails
    assert_eq!(
        key.verify(
            Domain::LabelTag,
            payload,
            TagBitLength::Bits96,
            &tampered_str
        ),
        Err(CryptoError::VerificationFailed)
    );

    // Wrong key fails
    assert_eq!(
        other_key.verify(
            Domain::LabelTag,
            payload,
            TagBitLength::Bits96,
            tag.as_str()
        ),
        Err(CryptoError::VerificationFailed)
    );

    // Wrong payload fails
    assert_eq!(
        key.verify(
            Domain::LabelTag,
            b"other-payload",
            TagBitLength::Bits96,
            tag.as_str()
        ),
        Err(CryptoError::VerificationFailed)
    );

    // Wrong domain fails
    assert_eq!(
        key.verify(Domain::License, payload, TagBitLength::Bits96, tag.as_str()),
        Err(CryptoError::VerificationFailed)
    );

    // Forbidden Crockford character 'U' fails with InvalidBase32
    let bad_char = format!("U{}", &tag.as_str()[1..]);
    assert_eq!(
        key.verify(Domain::LabelTag, payload, TagBitLength::Bits96, &bad_char),
        Err(CryptoError::InvalidBase32)
    );

    // Wrong length fails with InvalidBase32
    assert_eq!(
        key.verify(
            Domain::LabelTag,
            payload,
            TagBitLength::Bits96,
            "0123456789"
        ),
        Err(CryptoError::InvalidBase32)
    );
}
