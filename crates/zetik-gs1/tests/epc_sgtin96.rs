//! Black-box tests for SGTIN-96 and raw hex EPC encoding (GS1 TDS 2.3).

// Rust guideline compliant 2026-10-09

use zetik_gs1::{
    DecodedEpc, Epc96, Gs1Error, RawEpc, Sgtin96, SgtinSerialViolation, decode_epc96,
    parse_sgtin96_serial,
};

#[test]
fn sgtin_types_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Sgtin96>();
    assert_send_sync::<RawEpc>();
    assert_send_sync::<SgtinSerialViolation>();
}

/// GS1 TDS 2.3 worked example: `urn:epc:tag:sgtin-96:3.0614141.812345.6789`.
#[test]
fn encodes_official_tds_sgtin96_example() {
    let sgtin = Sgtin96::new(3, "0614141", "812345", "6789").expect("valid SGTIN-96 input");

    assert_eq!(sgtin.encode().to_hex(), "3074257BF7194E4000001A85");
    assert_eq!(
        sgtin.pure_identity_uri(),
        "urn:epc:id:sgtin:0614141.812345.6789"
    );
    assert_eq!(
        sgtin.tag_uri(),
        "urn:epc:tag:sgtin-96:3.0614141.812345.6789"
    );
    assert_eq!(sgtin.gtin(), "80614141123458");
    assert_eq!(sgtin.serial(), 6789);
    assert_eq!(sgtin.partition(), 5);
}

#[test]
fn decodes_official_tds_sgtin96_example() {
    let epc: Epc96 = "3074257BF7194E4000001A85".parse().expect("valid EPC hex");

    let Ok(DecodedEpc::Sgtin96(sgtin)) = decode_epc96(epc) else {
        panic!("expected a decodable SGTIN-96");
    };

    assert_eq!(sgtin.filter(), 3);
    assert_eq!(sgtin.company_prefix(), "0614141");
    assert_eq!(sgtin.item_reference(), "812345");
    assert_eq!(sgtin.serial(), 6789);
    assert_eq!(sgtin.gtin(), "80614141123458");
}

#[test]
fn from_gtin_splits_indicator_prefix_and_item_reference() {
    let sgtin = Sgtin96::from_gtin(3, "0614141", "80614141123458", "6789").expect("valid GTIN");

    assert_eq!(sgtin.item_reference(), "812345");
    assert_eq!(sgtin.encode().to_hex(), "3074257BF7194E4000001A85");
}

#[test]
fn from_gtin_rejects_bad_check_digit_and_foreign_prefix() {
    assert!(Sgtin96::from_gtin(3, "0614141", "80614141123459", "6789").is_err());
    assert!(matches!(
        Sgtin96::from_gtin(3, "0614142", "80614141123458", "6789"),
        Err(Gs1Error::InvalidEpc { .. })
    ));
}

/// One vector per partition value (company prefix 12 down to 6 digits).
///
/// Every row encodes GTIN `10614141123459`, filter 1, serial 123456789.
/// Hex values were derived from the TDS 2.3 SGTIN-96 bit layout (Table 14-2)
/// with an independent reference implementation, not with `zetik-gs1`.
const PARTITION_VECTORS: [(&str, &str, &str); 7] = [
    // (company prefix, item reference incl. indicator digit, EPC hex)
    ("061414112345", "1", "3020393243F16440075BCD15"),
    ("06141411234", "15", "30242DC1CFF443C0075BCD15"),
    ("0614141123", "145", "3028249B0CC32440075BCD15"),
    ("061414112", "1345", "302C3A91AE015040075BCD15"),
    ("06141411", "12345", "30302EDAF18C0E40075BCD15"),
    ("0614141", "112345", "3034257BF46DB640075BCD15"),
    ("061414", "1112345", "30383BF9843E4640075BCD15"),
];

#[test]
fn every_partition_encodes_and_round_trips_through_hex() {
    for (prefix, item_reference, hex) in PARTITION_VECTORS {
        let sgtin =
            Sgtin96::new(1, prefix, item_reference, "123456789").expect("valid SGTIN-96 input");
        assert_eq!(sgtin.gtin(), "10614141123459", "GTIN for prefix {prefix}");
        assert_eq!(
            Sgtin96::from_gtin(1, prefix, "10614141123459", "123456789").expect("valid GTIN"),
            sgtin
        );

        let epc = sgtin.encode();
        assert_eq!(epc.to_hex(), hex, "EPC hex for prefix {prefix}");
        let Ok(DecodedEpc::Sgtin96(decoded)) = decode_epc96(epc) else {
            panic!("expected a decodable SGTIN-96");
        };
        assert_eq!(decoded, sgtin, "round-trip for prefix {prefix}");
        assert_eq!(usize::from(decoded.partition()), 12 - prefix.len());
    }
}

/// Deterministic xorshift64 generator so the property test is reproducible.
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn digits(&mut self, count: usize) -> String {
        (0..count)
            .map(|_| char::from(b'0' + u8::try_from(self.next() % 10).unwrap_or(0)))
            .collect()
    }
}

#[test]
fn random_identities_round_trip_through_encode_and_decode() {
    let mut rng = XorShift(0x5EED_2026_0079_0001);
    for _ in 0..2_000 {
        let prefix_len = 6 + usize::try_from(rng.next() % 7).expect("small");
        let filter = u8::try_from(rng.next() % 8).expect("small");
        let prefix = rng.digits(prefix_len);
        let item_reference = rng.digits(13 - prefix_len);
        let serial = (rng.next() % (1 << 38)).to_string();

        let sgtin = Sgtin96::new(filter, &prefix, &item_reference, &serial).expect("valid input");
        let hex = sgtin.encode().to_hex();
        let reparsed: Epc96 = hex.parse().expect("hex round-trips");
        let Ok(DecodedEpc::Sgtin96(decoded)) = decode_epc96(reparsed) else {
            panic!("expected a decodable SGTIN-96 for {hex}");
        };
        assert_eq!(decoded, sgtin, "round-trip for {hex}");
        assert_eq!(decoded.serial().to_string(), serial);
        let from_gtin =
            Sgtin96::from_gtin(filter, &prefix, &sgtin.gtin(), &serial).expect("valid GTIN");
        assert_eq!(from_gtin, sgtin);
    }
}

#[test]
fn serial_validation_returns_typed_violations() {
    assert_eq!(parse_sgtin96_serial("0"), Ok(0));
    assert_eq!(parse_sgtin96_serial("274877906943"), Ok(274_877_906_943));

    let violation = |serial: &str| match parse_sgtin96_serial(serial) {
        Err(Gs1Error::InvalidSgtinSerial { violation, .. }) => violation,
        other => panic!("expected a typed serial error for {serial:?}, got {other:?}"),
    };
    assert_eq!(violation("12A4"), SgtinSerialViolation::NonNumeric);
    assert_eq!(violation(""), SgtinSerialViolation::NonNumeric);
    assert_eq!(violation("0042"), SgtinSerialViolation::LeadingZero);
    assert_eq!(violation("274877906944"), SgtinSerialViolation::TooLarge);
    assert_eq!(
        violation("99999999999999999999999"),
        SgtinSerialViolation::TooLarge
    );
}

#[test]
fn constructor_surfaces_the_typed_serial_error() {
    assert!(matches!(
        Sgtin96::new(3, "0614141", "812345", "0042"),
        Err(Gs1Error::InvalidSgtinSerial {
            violation: SgtinSerialViolation::LeadingZero,
            ..
        })
    ));
}

#[test]
fn rejects_out_of_range_fields() {
    assert!(matches!(
        Sgtin96::new(8, "0614141", "812345", "1"),
        Err(Gs1Error::InvalidEpc { .. })
    ));
    assert!(matches!(
        Sgtin96::new(0, "06141", "81234567", "1"),
        Err(Gs1Error::InvalidEpc { .. })
    ));
    assert!(matches!(
        Sgtin96::new(0, "0614141", "81234", "1"),
        Err(Gs1Error::InvalidEpc { .. })
    ));
    assert!(matches!(
        Sgtin96::new(0, "06141A1", "812345", "1"),
        Err(Gs1Error::InvalidEpc { .. })
    ));
}

#[test]
fn decode_rejects_reserved_partition() {
    let bad_partition: Epc96 = "303C00000000000000000000".parse().expect("valid hex");
    assert!(matches!(
        decode_epc96(bad_partition),
        Err(Gs1Error::InvalidEpc { .. })
    ));
}

#[test]
fn raw_hex_accepts_whole_words_and_normalizes_case() {
    let raw: RawEpc = "3074257bf7194e4000001a85".parse().expect("valid raw hex");

    assert_eq!(raw.to_hex(), "3074257BF7194E4000001A85");
    assert_eq!(raw.bit_len(), 96);
    assert_eq!(raw.raw_uri(), "urn:epc:raw:96.x3074257BF7194E4000001A85");

    let one_word: RawEpc = "ABCD".parse().expect("one 16-bit word");
    assert_eq!(one_word.bit_len(), 16);
}

#[test]
fn raw_hex_rejects_partial_words_non_hex_and_oversize() {
    for bad in ["", "ABC", "ABCDE", "ABCG", "AB CD", &"0".repeat(128)] {
        assert!(
            matches!(bad.parse::<RawEpc>(), Err(Gs1Error::InvalidEpc { .. })),
            "expected {bad:?} to be rejected"
        );
    }
    assert!("0".repeat(124).parse::<RawEpc>().is_ok());
}
