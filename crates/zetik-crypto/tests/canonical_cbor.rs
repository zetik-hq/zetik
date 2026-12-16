//! Integration tests for the shared deterministic RFC 8949 CBOR codec.
//!
//! Expected encodings come from RFC 8949 Appendix A and Section 4.2.1.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use zetik_crypto::cbor::{
    CborError, CborValue, DecodeLimits, decode, decode_canonical, encode_canonical,
};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<CborValue>();
    assert_send_sync::<CborError>();
    assert_send_sync::<DecodeLimits>();
};

#[expect(clippy::expect_used, reason = "integration test helper")]
fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect()
}

fn map(entries: &[(&str, CborValue)]) -> CborValue {
    CborValue::Map(
        entries
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect::<BTreeMap<_, _>>(),
    )
}

fn dec(bytes: &[u8]) -> Result<CborValue, CborError> {
    decode(bytes, &DecodeLimits::DEFAULT)
}

#[test]
fn encodes_rfc_8949_appendix_a_vectors_in_shortest_form() {
    let cases: Vec<(CborValue, &str)> = vec![
        (CborValue::Unsigned(0), "00"),
        (CborValue::Unsigned(23), "17"),
        (CborValue::Unsigned(24), "1818"),
        (CborValue::Unsigned(100), "1864"),
        (CborValue::Unsigned(1000), "1903e8"),
        (CborValue::Unsigned(1_000_000), "1a000f4240"),
        (CborValue::Unsigned(1_000_000_000_000), "1b000000e8d4a51000"),
        (CborValue::Unsigned(u64::MAX), "1bffffffffffffffff"),
        (CborValue::Integer(10), "0a"),
        (CborValue::Integer(-1), "20"),
        (CborValue::Integer(-100), "3863"),
        (CborValue::Integer(-1000), "3903e7"),
        (CborValue::Integer(i64::MIN), "3b7fffffffffffffff"),
        (CborValue::Bool(false), "f4"),
        (CborValue::Bool(true), "f5"),
        (CborValue::Null, "f6"),
        (CborValue::Bytes(vec![1, 2, 3, 4]), "4401020304"),
        (CborValue::Text(String::new()), "60"),
        (CborValue::Text("a".to_owned()), "6161"),
        (CborValue::Text("IETF".to_owned()), "6449455446"),
        (CborValue::Text("\u{00fc}".to_owned()), "62c3bc"),
        (
            CborValue::Array(vec![
                CborValue::Unsigned(1),
                CborValue::Unsigned(2),
                CborValue::Unsigned(3),
            ]),
            "83010203",
        ),
        (
            map(&[
                ("a", CborValue::Unsigned(1)),
                (
                    "b",
                    CborValue::Array(vec![CborValue::Unsigned(2), CborValue::Unsigned(3)]),
                ),
            ]),
            "a26161016162820203",
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(encode_canonical(&value), hex(expected), "{value:?}");
    }
}

#[test]
fn sorts_map_keys_by_bytewise_order_of_their_encoding() {
    // RFC 8949 Section 4.2.1: "b" (0x6162) sorts before "aa" (0x626161), unlike BTreeMap order.
    let value = map(&[
        ("aa", CborValue::Unsigned(1)),
        ("b", CborValue::Unsigned(2)),
    ]);
    assert_eq!(encode_canonical(&value), hex("a261620262616101"));
}

#[test]
fn canonical_bytes_round_trip_through_both_decoders() {
    let value = map(&[
        ("blob", CborValue::Bytes(vec![0xde, 0xad])),
        ("count", CborValue::Unsigned(300)),
        ("delta", CborValue::Integer(-42)),
        ("flag", CborValue::Bool(true)),
        ("list", CborValue::Array(vec![CborValue::Null])),
        ("name", CborValue::Text("NODE-ABCD".to_owned())),
    ]);
    let bytes = encode_canonical(&value);
    assert_eq!(dec(&bytes), Ok(value.clone()));
    assert_eq!(decode_canonical(&bytes, &DecodeLimits::DEFAULT), Ok(value));
}

#[test]
fn value_accessors_read_typed_fields() {
    let value = map(&[
        ("blob", CborValue::Bytes(vec![7])),
        ("max_sites", CborValue::Unsigned(12)),
        ("offset", CborValue::Integer(-3)),
        ("edition", CborValue::Text("ENTERPRISE".to_owned())),
        ("ok", CborValue::Bool(true)),
        (
            "mods",
            CborValue::Array(vec![CborValue::Text("a".to_owned())]),
        ),
    ]);
    assert_eq!(
        value.get("edition").and_then(CborValue::as_text),
        Some("ENTERPRISE")
    );
    assert_eq!(value.get("max_sites").and_then(CborValue::as_u64), Some(12));
    assert_eq!(value.get("max_sites").and_then(CborValue::as_i64), Some(12));
    assert_eq!(value.get("offset").and_then(CborValue::as_i64), Some(-3));
    assert_eq!(value.get("offset").and_then(CborValue::as_u64), None);
    assert_eq!(
        value.get("blob").and_then(CborValue::as_bytes),
        Some(&[7_u8][..])
    );
    assert_eq!(value.get("ok").and_then(CborValue::as_bool), Some(true));
    assert_eq!(
        value
            .get("mods")
            .and_then(CborValue::as_array)
            .map(<[_]>::len),
        Some(1)
    );
    assert!(value.as_map().is_some());
    assert_eq!(value.get("missing"), None);
    assert_eq!(CborValue::Unsigned(1).get("edition"), None);
    assert_eq!(CborValue::Unsigned(u64::MAX).as_i64(), None);
}

#[test]
fn rejects_floating_point_numbers() {
    for float in ["f93c00", "fa47c35000", "fb3ff199999999999a"] {
        assert_eq!(dec(&hex(float)), Err(CborError::FloatRejected), "{float}");
    }
    // Floats nested inside a map are rejected too.
    assert_eq!(dec(&hex("a16161f93c00")), Err(CborError::FloatRejected));
}

#[test]
fn rejects_indefinite_lengths_tags_and_unassigned_simple_values() {
    assert_eq!(dec(&hex("9f01ff")), Err(CborError::IndefiniteLength));
    assert_eq!(dec(&hex("5f4101ff")), Err(CborError::IndefiniteLength));
    assert_eq!(dec(&hex("c11a514b67b0")), Err(CborError::TagRejected));
    assert_eq!(dec(&hex("f7")), Err(CborError::UnsupportedSimple(0xf7)));
    assert_eq!(
        dec(&hex("1c")),
        Err(CborError::ReservedAdditionalInfo(0x1c))
    );
}

#[test]
fn rejects_oversized_input_before_decoding() {
    let limits = DecodeLimits::new(4, 64);
    let bytes = hex("6449455446");
    assert_eq!(
        decode(&bytes, &limits),
        Err(CborError::InputTooLarge { len: 5, max: 4 })
    );
    assert_eq!(
        decode_canonical(&bytes, &limits),
        Err(CborError::InputTooLarge { len: 5, max: 4 })
    );
    assert!(decode(&bytes, &DecodeLimits::new(5, 64)).is_ok());
}

#[test]
fn rejects_nesting_deeper_than_the_limit() {
    let nested = |depth: usize| {
        let mut bytes = vec![0x81; depth];
        bytes.push(0x00);
        bytes
    };
    let limits = DecodeLimits::new(1024, 8);
    assert!(decode(&nested(8), &limits).is_ok());
    assert_eq!(
        decode(&nested(9), &limits),
        Err(CborError::DepthExceeded { max: 8 })
    );
    // A hostile 100k-deep payload fails without exhausting the stack.
    assert_eq!(
        dec(&nested(100_000)),
        Err(CborError::DepthExceeded {
            max: DecodeLimits::DEFAULT.max_depth
        })
    );
}

#[test]
fn rejects_forged_lengths_truncation_and_trailing_bytes() {
    assert_eq!(dec(&hex("9bffffffffffffffff")), Err(CborError::Truncated));
    assert_eq!(dec(&hex("5bffffffffffffffff")), Err(CborError::Truncated));
    assert_eq!(dec(&hex("1903")), Err(CborError::Truncated));
    assert_eq!(dec(&[]), Err(CborError::Truncated));
    assert_eq!(
        dec(&hex("0000")),
        Err(CborError::TrailingBytes { remaining: 1 })
    );
}

#[test]
fn rejects_malformed_maps_text_and_integers() {
    assert_eq!(dec(&hex("a1010a")), Err(CborError::NonTextMapKey));
    assert_eq!(dec(&hex("a2616101616102")), Err(CborError::DuplicateMapKey));
    assert_eq!(dec(&hex("62c328")), Err(CborError::InvalidUtf8));
    assert_eq!(
        dec(&hex("3bffffffffffffffff")),
        Err(CborError::IntegerOverflow)
    );
}

#[test]
fn canonical_decoder_rejects_non_deterministic_encodings() {
    let limits = DecodeLimits::DEFAULT;
    // Valid CBOR but not shortest form: 5 encoded with a 1-byte argument.
    assert_eq!(dec(&hex("1805")), Ok(CborValue::Unsigned(5)));
    assert_eq!(
        decode_canonical(&hex("1805"), &limits),
        Err(CborError::NonCanonical)
    );
    // Valid CBOR but keys not in bytewise order of their encodings.
    assert!(dec(&hex("a262616101616202")).is_ok());
    assert_eq!(
        decode_canonical(&hex("a262616101616202"), &limits),
        Err(CborError::NonCanonical)
    );
    assert_eq!(
        decode_canonical(&hex("a261620262616101"), &limits),
        Ok(map(&[
            ("aa", CborValue::Unsigned(1)),
            ("b", CborValue::Unsigned(2))
        ]))
    );
}

#[test]
fn errors_render_human_readable_messages() {
    assert_eq!(
        CborError::InputTooLarge { len: 9, max: 4 }.to_string(),
        "CBOR input of 9 bytes exceeds the 4-byte limit"
    );
    assert!(
        CborError::FloatRejected
            .to_string()
            .contains("floating-point")
    );
}
