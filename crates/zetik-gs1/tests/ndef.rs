//! Black-box tests for the NFC NDEF URI record that carries a GS1 Digital Link.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on malformed fixtures"
)]

use zetik_crypto::{ShortAuthTagKey, TagBitLength};
use zetik_gs1::{
    DigitalLinkScheme, DigitalLinkUri, Gs1Element, Gs1Error, NdefUriRecord,
    compute_auth_tag_element, verify_elements_auth_tag,
};

/// Signed Digital Link whose canonical form is
/// `https://id.gs1.org/01/09506000134352/21/SER1?91=ABCD1234EFGH5678IJKL`.
fn signed_link() -> DigitalLinkUri {
    DigitalLinkUri::builder("id.gs1.org")
        .element("01", "09506000134352")
        .element("21", "SER1")
        .element("91", "ABCD1234EFGH5678IJKL")
        .build()
        .expect("valid signed Digital Link")
}

#[test]
fn ndef_record_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<NdefUriRecord>();
}

#[test]
fn short_record_abbreviates_https_and_carries_the_kmac_tag() {
    let record = NdefUriRecord::from_digital_link(&signed_link()).expect("NDEF record");

    let mut expected = vec![
        0xD1, // MB | ME | SR, TNF = well-known (0x01)
        0x01, // type length
        0x3D, // payload length: 1 identifier byte + 60 URI bytes
        0x55, // type "U"
        0x04, // URI identifier code for "https://"
    ];
    expected.extend_from_slice(b"id.gs1.org/01/09506000134352/21/SER1?91=ABCD1234EFGH5678IJKL");

    assert_eq!(record.as_bytes(), expected.as_slice());
    assert!(record.is_short_record());
    assert_eq!(record.identifier_code(), 0x04);
    assert_eq!(
        record.uri(),
        "https://id.gs1.org/01/09506000134352/21/SER1?91=ABCD1234EFGH5678IJKL"
    );
    assert_eq!(
        record.to_hex(),
        "D1013D5504\
         69642E6773312E6F72672F30312F30393530363030303133343335322F32312F\
         534552313F39313D41424344313233344546474835363738494A4B4C"
    );
}

#[test]
fn identifier_code_takes_the_longest_matching_prefix() {
    let cases = [
        (
            DigitalLinkScheme::Https,
            "www.example.com",
            0x02,
            "example.com/01/09506000134352",
        ),
        (
            DigitalLinkScheme::Http,
            "www.example.com",
            0x01,
            "example.com/01/09506000134352",
        ),
        (
            DigitalLinkScheme::Http,
            "example.com",
            0x03,
            "example.com/01/09506000134352",
        ),
    ];

    for (scheme, domain, code, rest) in cases {
        let link = DigitalLinkUri::builder(domain)
            .scheme(scheme)
            .element("01", "09506000134352")
            .build()
            .expect("valid Digital Link");

        let record = NdefUriRecord::from_digital_link(&link).expect("NDEF record");

        assert_eq!(record.identifier_code(), code, "{domain} over {scheme:?}");
        assert_eq!(&record.as_bytes()[5..], rest.as_bytes());
    }
}

#[test]
fn long_record_uses_a_four_byte_payload_length() {
    // A 203-byte host plus a 63-byte path and query exceed the 255-byte
    // short-record payload limit.
    let label = "a".repeat(63);
    let domain = format!("{label}.{label}.{label}.example.com");
    let link = DigitalLinkUri::builder(domain.as_str())
        .element("01", "09506000134352")
        .element("10", "LOT-2027A")
        .element("21", "SER1")
        .element("91", "ABCD1234EFGH5678IJKL")
        .build()
        .expect("valid Digital Link");

    let record = NdefUriRecord::from_digital_link(&link).expect("NDEF record");

    let rest = format!("{domain}/01/09506000134352/10/LOT-2027A/21/SER1?91=ABCD1234EFGH5678IJKL");
    assert_eq!(rest.len(), 266);
    let bytes = record.as_bytes();
    assert!(!record.is_short_record());
    // MB | ME, TNF = well-known; type length 1; payload length 267 (0x010B); type "U".
    assert_eq!(&bytes[..7], &[0xC1, 0x01, 0x00, 0x00, 0x01, 0x0B, 0x55]);
    assert_eq!(bytes[7], 0x04);
    assert_eq!(&bytes[8..], rest.as_bytes());
}

#[test]
fn record_round_trips_back_to_the_digital_link() {
    let link = signed_link();
    let record = NdefUriRecord::from_digital_link(&link).expect("NDEF record");

    let decoded = NdefUriRecord::parse(record.as_bytes()).expect("parse NDEF record");

    assert_eq!(decoded, record);
    let round_trip = decoded.to_digital_link().expect("Digital Link");
    assert_eq!(round_trip, link);
    assert_eq!(
        round_trip.get("91").map(Gs1Element::value),
        Some("ABCD1234EFGH5678IJKL")
    );
}

#[test]
fn long_record_round_trips_back_to_the_digital_link() {
    let label = "b".repeat(63);
    let link = DigitalLinkUri::builder(format!("www.{label}.{label}.{label}.example.org"))
        .element("01", "09506000134352")
        .element("10", "LOT-2027A")
        .element("21", "SER-99")
        .element("91", "ABCD1234EFGH5678IJKL")
        .build()
        .expect("valid Digital Link");
    let record = NdefUriRecord::from_digital_link(&link).expect("NDEF record");
    assert!(!record.is_short_record());

    let decoded = NdefUriRecord::parse(record.as_bytes()).expect("parse NDEF record");

    assert_eq!(decoded.identifier_code(), 0x02);
    assert_eq!(decoded.to_digital_link().expect("Digital Link"), link);
}

#[test]
fn kmac_tag_still_verifies_after_the_ndef_round_trip() {
    let key = ShortAuthTagKey::from_bytes([0x42_u8; 32]);
    let elements = vec![
        Gs1Element::new("01", "09506000134352").expect("valid AI 01"),
        Gs1Element::new("21", "SER1").expect("valid AI 21"),
    ];
    let tag = compute_auth_tag_element(&key, &elements, TagBitLength::Bits96).expect("AI 91");
    let link = DigitalLinkUri::builder("id.gs1.org")
        .elements(elements)
        .validated_element(tag)
        .build()
        .expect("valid signed Digital Link");

    let record = NdefUriRecord::from_digital_link(&link).expect("NDEF record");
    let decoded = NdefUriRecord::parse(record.as_bytes())
        .expect("parse NDEF record")
        .to_digital_link()
        .expect("Digital Link");

    verify_elements_auth_tag(&key, &decoded.elements(), TagBitLength::Bits96)
        .expect("KMAC tag verifies after the NDEF round trip");
}

#[test]
fn parse_accepts_an_unabbreviated_uri() {
    let mut bytes = vec![0xD1, 0x01, 0x00, 0x55, 0x00];
    let uri = b"https://id.gs1.org/01/09506000134352";
    bytes.extend_from_slice(uri);
    bytes[2] = u8::try_from(uri.len() + 1).expect("short payload");

    let record = NdefUriRecord::parse(&bytes).expect("parse NDEF record");

    assert_eq!(record.identifier_code(), 0x00);
    assert_eq!(record.uri(), "https://id.gs1.org/01/09506000134352");
}

#[test]
fn parse_rejects_malformed_records() {
    let valid = NdefUriRecord::from_digital_link(&signed_link())
        .expect("NDEF record")
        .as_bytes()
        .to_vec();

    let mut wrong_tnf = valid.clone();
    wrong_tnf[0] = 0xD2;
    let mut wrong_type = valid.clone();
    wrong_type[3] = b'T';
    let mut not_single = valid.clone();
    not_single[0] = 0x91;
    let mut chunked = valid.clone();
    chunked[0] = 0xF1;
    let mut wrong_length = valid.clone();
    wrong_length[2] = 0x3E;
    let mut unsupported_code = valid.clone();
    unsupported_code[4] = 0x05;
    let mut non_utf8 = valid.clone();
    non_utf8.push(0xFF);
    non_utf8[2] = 0x3E;

    let cases: [(&str, &[u8]); 9] = [
        ("empty", &[]),
        ("truncated header", &valid[..3]),
        ("wrong TNF", &wrong_tnf),
        ("wrong type", &wrong_type),
        ("not a single-record message", &not_single),
        ("chunked record", &chunked),
        ("payload length mismatch", &wrong_length),
        ("unsupported identifier code", &unsupported_code),
        ("non UTF-8 URI", &non_utf8),
    ];

    for (name, bytes) in cases {
        let err = NdefUriRecord::parse(bytes).expect_err(name);
        assert!(
            matches!(err, Gs1Error::InvalidNdef { .. }),
            "{name}: unexpected error {err:?}"
        );
    }
}

#[test]
fn to_digital_link_rejects_a_uri_that_is_not_a_digital_link() {
    let mut bytes = vec![0xD1, 0x01, 0x00, 0x55, 0x04];
    bytes.extend_from_slice(b"example.com/not-a-link");
    bytes[2] = 23;

    let record = NdefUriRecord::parse(&bytes).expect("well-formed NDEF URI record");

    assert!(record.to_digital_link().is_err());
}
