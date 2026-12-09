//! Black-box tests for SSCC-96 EPC binary encoding and decoding (GS1 TDS 2.3).

// Rust guideline compliant 2026-10-09

use zetik_gs1::{DecodedEpc, Epc96, Gs1Error, Sscc96, decode_epc96};

#[test]
fn epc_types_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Epc96>();
    assert_send_sync::<Sscc96>();
    assert_send_sync::<DecodedEpc>();
}

/// GS1 TDS 2.3 worked example: `urn:epc:tag:sscc-96:3.0614141.1234567890`.
#[test]
fn encodes_official_tds_sscc96_example() {
    let sscc = Sscc96::new(3, "0614141", "1234567890").expect("valid SSCC-96 input");

    assert_eq!(sscc.encode().to_hex(), "3174257BF4499602D2000000");
    assert_eq!(
        sscc.pure_identity_uri(),
        "urn:epc:id:sscc:0614141.1234567890"
    );
    assert_eq!(sscc.tag_uri(), "urn:epc:tag:sscc-96:3.0614141.1234567890");
    assert_eq!(sscc.sscc(), "106141412345678908");
}

#[test]
fn decodes_official_tds_sscc96_example() {
    let epc: Epc96 = "3174257BF4499602D2000000".parse().expect("valid EPC hex");

    let Ok(DecodedEpc::Sscc96(sscc)) = decode_epc96(epc) else {
        panic!("expected a decodable SSCC-96");
    };

    assert_eq!(sscc.filter(), 3);
    assert_eq!(sscc.company_prefix(), "0614141");
    assert_eq!(sscc.serial_reference(), "1234567890");
    assert_eq!(sscc.partition(), 5);
    assert_eq!(sscc.sscc(), "106141412345678908");
}

/// One vector per partition value (company prefix 12 down to 6 digits).
///
/// Hex values were derived by hand from the TDS 2.3 SSCC-96 bit layout
/// (Table 14-3) with an independent reference implementation, not with
/// `zetik-gs1`.
const PARTITION_VECTORS: [(&str, &str, &str, &str); 7] = [
    // (company prefix, serial reference incl. extension digit, SSCC-18, EPC hex)
    // Filter value 1 for every row.
    (
        "061414100000",
        "12345",
        "106141410000023452",
        "312039324330803039000000",
    ),
    (
        "06141410000",
        "123456",
        "106141410000234568",
        "31242DC1CF5A01E240000000",
    ),
    (
        "0614141000",
        "1234567",
        "106141410002345675",
        "3128249B0C4812D687000000",
    ),
    (
        "061414100",
        "12345678",
        "106141410023456787",
        "312C3A91AD40BC614E000000",
    ),
    (
        "06141410",
        "123456789",
        "106141410234567890",
        "31302EDAF1075BCD15000000",
    ),
    (
        "0614141",
        "1234567890",
        "106141412345678908",
        "3134257BF4499602D2000000",
    ),
    (
        "061414",
        "12345678901",
        "106141423456789018",
        "31383BF982DFDC1C35000000",
    ),
];

#[test]
fn every_partition_encodes_and_round_trips_through_hex() {
    for (prefix, serial_reference, sscc18, hex) in PARTITION_VECTORS {
        let sscc = Sscc96::new(1, prefix, serial_reference).expect("valid SSCC-96 input");
        assert_eq!(sscc.sscc(), sscc18, "SSCC-18 for prefix {prefix}");

        let epc = sscc.encode();
        assert_eq!(epc.to_hex(), hex, "EPC hex for prefix {prefix}");
        let reparsed: Epc96 = epc.to_hex().parse().expect("hex round-trips");
        let Ok(DecodedEpc::Sscc96(decoded)) = decode_epc96(reparsed) else {
            panic!("expected a decodable SSCC-96");
        };

        assert_eq!(decoded, sscc, "round-trip for prefix {prefix}");
        assert_eq!(usize::from(decoded.partition()), 12 - prefix.len());
    }
}

#[test]
fn from_sscc18_splits_extension_digit_and_serial_reference() {
    let sscc = Sscc96::from_sscc(3, "0614141", "106141412345678908").expect("valid SSCC");

    assert_eq!(sscc.serial_reference(), "1234567890");
    assert_eq!(sscc.encode().to_hex(), "3174257BF4499602D2000000");
}

#[test]
fn from_sscc18_rejects_mismatched_prefix_and_bad_check_digit() {
    assert!(matches!(
        Sscc96::from_sscc(3, "0614142", "106141412345678908"),
        Err(Gs1Error::InvalidEpc { .. })
    ));
    assert!(Sscc96::from_sscc(3, "0614141", "106141412345678909").is_err());
}

#[test]
fn rejects_out_of_range_inputs() {
    assert!(matches!(
        Sscc96::new(8, "0614141", "1234567890"),
        Err(Gs1Error::InvalidEpc { .. })
    ));
    assert!(matches!(
        Sscc96::new(0, "06141", "123456789012"),
        Err(Gs1Error::InvalidEpc { .. })
    ));
    assert!(matches!(
        Sscc96::new(0, "0614141", "123456789"),
        Err(Gs1Error::InvalidEpc { .. })
    ));
    assert!(matches!(
        Sscc96::new(0, "06141A1", "1234567890"),
        Err(Gs1Error::InvalidEpc { .. })
    ));
}

#[test]
fn decode_rejects_foreign_header_and_bad_partition() {
    // Header 0x35 (GID-96) is not a supported scheme.
    let gid: Epc96 = "3574257BF7194E4000001A85".parse().expect("valid hex");
    assert!(matches!(
        decode_epc96(gid),
        Err(Gs1Error::InvalidEpc { .. })
    ));

    // Partition 7 is reserved for SSCC-96.
    let bad_partition: Epc96 = "317C00000000000000000000".parse().expect("valid hex");
    assert!(matches!(
        decode_epc96(bad_partition),
        Err(Gs1Error::InvalidEpc { .. })
    ));
}

#[test]
fn hex_parsing_rejects_wrong_length_and_non_hex() {
    assert!("3174257BF4499602D200000".parse::<Epc96>().is_err());
    assert!("3174257BF4499602D200000G".parse::<Epc96>().is_err());
    assert_eq!(
        "3174257bf4499602d2000000"
            .parse::<Epc96>()
            .expect("lowercase hex")
            .to_hex(),
        "3174257BF4499602D2000000"
    );
}
