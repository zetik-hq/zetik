//! Black-box integration tests for support-agnostic KMAC256 anti-counterfeit
//! tagging and verification in GS1 AI `91`.

// Rust guideline compliant 2026-10-09

use zetik_crypto::{Domain, ShortAuthTagKey, TagBitLength};
use zetik_gs1::{
    AUTH_TAG_AI, DEFAULT_TAG_BIT_LENGTH, Gs1Element, Gs1Error, canonical_auth_tag_payload,
    compute_auth_tag, compute_auth_tag_default, compute_auth_tag_element, compute_raw_auth_tag,
    verify_auth_tag, verify_elements_auth_tag, verify_raw_auth_tag,
};

fn test_key() -> ShortAuthTagKey {
    ShortAuthTagKey::from_bytes([0x42_u8; 32])
}

#[test]
fn canonical_payload_excludes_ai_91_sorts_by_ai_and_frames_with_us_and_rs() {
    let elements = vec![
        Gs1Element::new("17", "270228").expect("valid AI 17"),
        Gs1Element::new("91", "IGNORED9999999999999").expect("valid AI 91"),
        Gs1Element::new("01", "09506000134352").expect("valid AI 01"),
        Gs1Element::new("10", "LOT42").expect("valid AI 10"),
    ];

    let canonical = canonical_auth_tag_payload(&elements);
    assert_eq!(
        canonical,
        b"01\x1F09506000134352\x1E10\x1FLOT42\x1E17\x1F270228\x1E"
    );
}

#[test]
fn canonical_payload_prevents_field_boundary_collisions() {
    // Two distinct element sets whose raw concatenations "10AB21C" and "10A21BC"
    // would collide without unambiguous 0x1F / 0x1E framing.
    let first = vec![
        Gs1Element::new("10", "AB").expect("valid AI 10"),
        Gs1Element::new("21", "C").expect("valid AI 21"),
    ];
    let second = vec![
        Gs1Element::new("10", "A").expect("valid AI 10"),
        Gs1Element::new("21", "BC").expect("valid AI 21"),
    ];

    let first_bytes = canonical_auth_tag_payload(&first);
    let second_bytes = canonical_auth_tag_payload(&second);

    assert_ne!(first_bytes, second_bytes);
    assert_eq!(first_bytes, b"10\x1FAB\x1E21\x1FC\x1E");
    assert_eq!(second_bytes, b"10\x1FA\x1E21\x1FBC\x1E");
}

#[test]
fn compute_auth_tag_defaults_to_bits96_and_matches_independent_kmac256() {
    assert_eq!(AUTH_TAG_AI, "91");
    assert_eq!(DEFAULT_TAG_BIT_LENGTH, TagBitLength::Bits96);

    let key = test_key();
    let elements = vec![
        Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
        Gs1Element::new("10", "LOT42").expect("valid lot"),
        Gs1Element::new("17", "270228").expect("valid expiry"),
    ];

    let tag = compute_auth_tag_default(&key, &elements).expect("default tag");
    assert_eq!(tag.bit_length(), TagBitLength::Bits96);
    assert_eq!(tag.as_str().len(), 20);

    // Independent computation directly against zetik-crypto using the normative byte frame.
    let expected = key.compute(
        Domain::LabelTag,
        b"01\x1F09506000134352\x1E10\x1FLOT42\x1E17\x1F270228\x1E",
        TagBitLength::Bits96,
    );
    assert_eq!(tag, expected);

    // Must differ from a tag computed under a different domain.
    let wrong_domain = key.compute(
        Domain::License,
        b"01\x1F09506000134352\x1E10\x1FLOT42\x1E17\x1F270228\x1E",
        TagBitLength::Bits96,
    );
    assert_ne!(tag, wrong_domain);
}

#[test]
fn compute_auth_tag_supports_all_configured_bit_lengths_and_wraps_ai_91_element() {
    let key = test_key();
    let elements = vec![
        Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
        Gs1Element::new("21", "SN-0001").expect("valid serial"),
    ];

    let cases = [
        (TagBitLength::Bits80, 16),
        (TagBitLength::Bits96, 20),
        (TagBitLength::Bits110, 22),
        (TagBitLength::Bits128, 26),
    ];

    let mut seen = Vec::new();
    for (bit_length, expected_len) in cases {
        let tag = compute_auth_tag(&key, &elements, bit_length).expect("tag computation");
        assert_eq!(tag.bit_length(), bit_length);
        assert_eq!(tag.as_str().len(), expected_len);

        let element = compute_auth_tag_element(&key, &elements, bit_length).expect("AI 91 element");
        assert_eq!(element.ai(), "91");
        assert_eq!(element.value(), tag.as_str());

        assert!(
            !seen.contains(&tag.as_str().to_owned()),
            "distinct bit lengths must produce distinct tags"
        );
        seen.push(tag.as_str().to_owned());
    }
}

#[test]
fn cross_carrier_elements_produce_identical_auth_tags() {
    let key = test_key();

    // Digital Link QR order: primary key (01), qualifier (10), qualifier (21), query (17)
    let digital_link_elements = vec![
        Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
        Gs1Element::new("10", "BATCH-99").expect("valid lot"),
        Gs1Element::new("21", "SER12345").expect("valid serial"),
        Gs1Element::new("17", "280630").expect("valid expiry"),
    ];

    // GS1 DataMatrix / GS1-128 FNC1-optimized order: predefined-length (01, 17) then variable (21, 10)
    // plus an existing stale AI 91 that must be ignored during canonicalization.
    let datamatrix_elements = vec![
        Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
        Gs1Element::new("17", "280630").expect("valid expiry"),
        Gs1Element::new("21", "SER12345").expect("valid serial"),
        Gs1Element::new("10", "BATCH-99").expect("valid lot"),
        Gs1Element::new("91", "STALE000000000000000").expect("valid AI 91"),
    ];

    let qr_tag = compute_auth_tag_default(&key, &digital_link_elements).expect("QR tag");
    let dm_tag = compute_auth_tag_default(&key, &datamatrix_elements).expect("DataMatrix tag");
    assert_eq!(qr_tag, dm_tag);
}

#[test]
fn compute_auth_tag_rejects_empty_or_ai_91_only_element_sets() {
    let key = test_key();

    assert!(matches!(
        compute_auth_tag_default(&key, &[]),
        Err(Gs1Error::InvalidAuthTag { .. })
    ));

    let only_ai_91 = vec![Gs1Element::new("91", "00000000000000000000").expect("valid AI 91")];
    assert!(matches!(
        compute_auth_tag_default(&key, &only_ai_91),
        Err(Gs1Error::InvalidAuthTag { .. })
    ));
}

#[test]
fn verify_auth_tag_accepts_crockford_case_hyphens_and_lookalikes() {
    let key = test_key();
    let elements = vec![
        Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
        Gs1Element::new("10", "LOT-2027").expect("valid lot"),
        Gs1Element::new("21", "UNIT-0042").expect("valid serial"),
    ];

    let tag = compute_auth_tag_default(&key, &elements).expect("valid tag");
    let canonical = tag.as_str();

    // Exact canonical uppercase tag
    verify_auth_tag(&key, &elements, canonical, TagBitLength::Bits96)
        .expect("canonical tag verifies");

    // Lowercase tag
    verify_auth_tag(
        &key,
        &elements,
        canonical.to_ascii_lowercase(),
        TagBitLength::Bits96,
    )
    .expect("lowercase tag verifies");

    // Hyphen-grouped human transcription format
    let hyphenated = format!(
        "{}-{}-{}-{}-{}",
        &canonical[0..4],
        &canonical[4..8],
        &canonical[8..12],
        &canonical[12..16],
        &canonical[16..20]
    );
    verify_auth_tag(&key, &elements, &hyphenated, TagBitLength::Bits96)
        .expect("hyphenated tag verifies");

    // Lookalike substitutions: '0' -> 'O', '1' -> 'I' or 'l'
    let lookalike: String = canonical
        .chars()
        .enumerate()
        .map(|(idx, ch)| match ch {
            '0' => 'O',
            '1' if idx % 2 == 0 => 'I',
            '1' => 'l',
            other => other,
        })
        .collect();
    verify_auth_tag(&key, &elements, &lookalike, TagBitLength::Bits96)
        .expect("lookalike-substituted tag verifies");

    // Embedded AI 91 verification across reordered carrier elements
    let mut embedded = vec![
        Gs1Element::new("21", "UNIT-0042").expect("valid serial"),
        Gs1Element::new("91", canonical).expect("valid AI 91"),
        Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
        Gs1Element::new("10", "LOT-2027").expect("valid lot"),
    ];
    verify_elements_auth_tag(&key, &embedded, TagBitLength::Bits96)
        .expect("embedded AI 91 verifies");

    // Duplicate AI 91 must be rejected
    embedded.push(Gs1Element::new("91", canonical).expect("duplicate AI 91"));
    assert!(matches!(
        verify_elements_auth_tag(&key, &embedded, TagBitLength::Bits96),
        Err(Gs1Error::InvalidAuthTag { .. })
    ));

    // Missing AI 91 must be rejected
    assert!(matches!(
        verify_elements_auth_tag(&key, &elements, TagBitLength::Bits96),
        Err(Gs1Error::InvalidAuthTag { .. })
    ));
}

#[test]
fn verify_auth_tag_rejects_every_tamper_and_mismatch_vector() {
    let key = test_key();
    let elements = vec![
        Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
        Gs1Element::new("10", "LOT100").expect("valid lot"),
        Gs1Element::new("21", "SER200").expect("valid serial"),
        Gs1Element::new("17", "271231").expect("valid expiry"),
    ];

    let tag = compute_auth_tag_default(&key, &elements).expect("valid tag");

    // 1. Modified AI value
    let mut modified_lot = elements.clone();
    modified_lot[1] = Gs1Element::new("10", "LOT101").expect("valid modified lot");
    assert_eq!(
        verify_auth_tag(&key, &modified_lot, tag.as_str(), TagBitLength::Bits96),
        Err(Gs1Error::AuthTagVerificationFailed)
    );

    // 2. Swapped field values (AI 10 <-> AI 21)
    let swapped = vec![
        Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
        Gs1Element::new("10", "SER200").expect("valid lot"),
        Gs1Element::new("21", "LOT100").expect("valid serial"),
        Gs1Element::new("17", "271231").expect("valid expiry"),
    ];
    assert_eq!(
        verify_auth_tag(&key, &swapped, tag.as_str(), TagBitLength::Bits96),
        Err(Gs1Error::AuthTagVerificationFailed)
    );

    // 3. Missing field
    let missing_field = &elements[..3];
    assert_eq!(
        verify_auth_tag(&key, missing_field, tag.as_str(), TagBitLength::Bits96),
        Err(Gs1Error::AuthTagVerificationFailed)
    );

    // 4. Extra added field
    let mut extra_field = elements.clone();
    extra_field.push(Gs1Element::new("30", "12").expect("valid variable count"));
    assert_eq!(
        verify_auth_tag(&key, &extra_field, tag.as_str(), TagBitLength::Bits96),
        Err(Gs1Error::AuthTagVerificationFailed)
    );

    // 5. Wrong key (1-bit flip)
    let mut wrong_key_bytes = [0x42_u8; 32];
    wrong_key_bytes[31] ^= 0x01;
    let wrong_key = ShortAuthTagKey::from_bytes(wrong_key_bytes);
    assert_eq!(
        verify_auth_tag(&wrong_key, &elements, tag.as_str(), TagBitLength::Bits96),
        Err(Gs1Error::AuthTagVerificationFailed)
    );

    // 6. Single-character tamper at every position of the 20-character tag
    for pos in 0..tag.as_str().len() {
        let mut chars: Vec<char> = tag.as_str().chars().collect();
        chars[pos] = if chars[pos] == '0' { '1' } else { '0' };
        let tampered: String = chars.into_iter().collect();
        assert_eq!(
            verify_auth_tag(&key, &elements, &tampered, TagBitLength::Bits96),
            Err(Gs1Error::AuthTagVerificationFailed),
            "tamper at position {pos} must be rejected"
        );
    }

    // 7. Tag computed under a different zetik-crypto domain
    let payload = canonical_auth_tag_payload(&elements);
    let wrong_domain_tag = key.compute(Domain::License, &payload, TagBitLength::Bits96);
    assert_eq!(
        verify_auth_tag(
            &key,
            &elements,
            wrong_domain_tag.as_str(),
            TagBitLength::Bits96
        ),
        Err(Gs1Error::AuthTagVerificationFailed)
    );

    // 8. Wrong bit length / malformed Base32 / invalid AI 91 syntax
    assert!(matches!(
        verify_auth_tag(&key, &elements, tag.as_str(), TagBitLength::Bits128),
        Err(Gs1Error::InvalidAuthTag { .. })
    ));
    assert!(matches!(
        verify_auth_tag(
            &key,
            &elements,
            "UUUUUUUUUUUUUUUUUUUU",
            TagBitLength::Bits96
        ),
        Err(Gs1Error::InvalidAuthTag { .. })
    ));
    assert!(matches!(
        verify_auth_tag(&key, &elements, "", TagBitLength::Bits96),
        Err(Gs1Error::InvalidAuthTag { .. })
    ));
    assert!(matches!(
        verify_auth_tag(
            &key,
            &elements,
            "ABC\x1DDEF0123456789012",
            TagBitLength::Bits96
        ),
        Err(Gs1Error::InvalidAuthTag { .. })
    ));
}

#[test]
fn raw_payload_helpers_enforce_label_tag_domain_and_ai_91_syntax() {
    let key = test_key();
    let custom_payload = b"plant=LYON|line=4|gtin=09506000134352|serial=SN99";

    let element =
        compute_raw_auth_tag(&key, custom_payload, TagBitLength::Bits96).expect("valid AI 91");
    assert_eq!(element.ai(), "91");
    assert_eq!(element.value().len(), 20);

    // Matches direct zetik-crypto call under Domain::LabelTag
    let expected = key.compute(Domain::LabelTag, custom_payload, TagBitLength::Bits96);
    assert_eq!(element.value(), expected.as_str());

    // Verifies canonical and lowercase input
    verify_raw_auth_tag(&key, custom_payload, element.value(), TagBitLength::Bits96)
        .expect("raw tag verifies");
    verify_raw_auth_tag(
        &key,
        custom_payload,
        element.value().to_ascii_lowercase(),
        TagBitLength::Bits96,
    )
    .expect("lowercase raw tag verifies");

    // Rejects 1-byte tampered raw payload
    let tampered_payload = b"plant=LYON|line=5|gtin=09506000134352|serial=SN99";
    assert_eq!(
        verify_raw_auth_tag(
            &key,
            tampered_payload,
            element.value(),
            TagBitLength::Bits96
        ),
        Err(Gs1Error::AuthTagVerificationFailed)
    );

    // Rejects wrong domain
    let wrong_domain = key.compute(Domain::AuditSeal, custom_payload, TagBitLength::Bits96);
    assert_eq!(
        verify_raw_auth_tag(
            &key,
            custom_payload,
            wrong_domain.as_str(),
            TagBitLength::Bits96
        ),
        Err(Gs1Error::AuthTagVerificationFailed)
    );

    // Rejects invalid AI 91 syntax (control character)
    assert!(matches!(
        verify_raw_auth_tag(
            &key,
            custom_payload,
            "0123456789\x00123456789",
            TagBitLength::Bits96
        ),
        Err(Gs1Error::InvalidAuthTag { .. })
    ));
}
