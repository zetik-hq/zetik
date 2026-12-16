//! Integration tests for pure-Rust 1D barcode encoders (Code 128, GS1-128, ITF-14, EAN-13).

// Rust guideline compliant 2026-10-09

use zetik_gs1::Gs1Builder;
use zetik_render::{
    RenderError, encode_code128_b, encode_code128_raw, encode_ean13, encode_gs1_128, encode_itf14,
};

fn bits_to_string(bits: &[bool]) -> String {
    bits.iter().map(|&b| if b { '1' } else { '0' }).collect()
}

#[test]
fn ean13_encodes_exact_iso_15420_95_module_pattern() {
    // Classic ISO/IEC 15420 example: 5901234123457
    // d0 = 5 -> parity LGGLLG for digits 9,0,1,2,3,4
    // Left guard: 101
    // 9 (L): 0001011
    // 0 (G): 0100111
    // 1 (G): 0110011
    // 2 (L): 0010011
    // 3 (L): 0111101
    // 4 (G): 0011101
    // Center guard: 01010
    // 1 (R): 1100110
    // 2 (R): 1101100
    // 3 (R): 1000010
    // 4 (R): 1011100
    // 5 (R): 1001110
    // 7 (R): 1000100
    // Right guard: 101
    let expected = concat!(
        "101", "0001011", "0100111", "0110011", "0010011", "0111101", "0011101", "01010",
        "1100110", "1101100", "1000010", "1011100", "1001110", "1000100", "101",
    );
    assert_eq!(expected.len(), 95);

    let sym = encode_ean13("ean_layer", "5901234123457").expect("valid EAN-13");
    assert_eq!(sym.modules.len(), 95);
    assert_eq!(bits_to_string(&sym.modules), expected);
    assert_eq!(sym.hri, "5901234123457");
    assert_eq!(sym.payload, "5901234123457");
}

#[test]
fn ean13_rejects_invalid_length_or_check_digit() {
    assert!(matches!(
        encode_ean13("ean", "5901234123458"),
        Err(RenderError::BarcodeEncoding {
            symbology: "ean13",
            ..
        })
    ));
    assert!(matches!(
        encode_ean13("ean", "123456789012"),
        Err(RenderError::BarcodeEncoding {
            symbology: "ean13",
            ..
        })
    ));
}

#[test]
fn itf14_encodes_exact_135_module_pattern_at_3_to_1_ratio() {
    // Valid GTIN-14: 10012345678902 (check digit: 2)
    // Verify start (1010), stop (11101), total length = 4 + 7*18 + 5 = 135.
    let sym = encode_itf14("itf_layer", "10012345678902").expect("valid ITF-14");
    assert_eq!(sym.modules.len(), 135);
    let bits = bits_to_string(&sym.modules);
    assert!(bits.starts_with("1010"), "ITF-14 must start with 1010");
    assert!(bits.ends_with("11101"), "ITF-14 must end with 11101");

    // Verify first interleaved pair (1, 0):
    // 1 = WnnnW (bars: 3, 1, 1, 1, 3)
    // 0 = nnWWn (spaces: 1, 1, 3, 3, 1)
    // Interleaved: 111 0 1 0 1 000 1 000 111 0
    assert_eq!(&bits[4..22], "111010100010001110");
    assert_eq!(sym.hri, "10012345678902");
}

#[test]
fn itf14_rejects_invalid_check_digit_or_length() {
    assert!(matches!(
        encode_itf14("itf", "10012345678909"),
        Err(RenderError::BarcodeEncoding {
            symbology: "itf14",
            ..
        })
    ));
    assert!(matches!(
        encode_itf14("itf", "1234567890123"),
        Err(RenderError::BarcodeEncoding {
            symbology: "itf14",
            ..
        })
    ));
}

#[test]
fn code128_b_keeps_one_symbol_character_per_data_character() {
    // Start B + 10 digits + check + stop = 12 * 11 + 13 = 145 modules, where the raw
    // encoder packs the same digits into 90.
    let sym = encode_code128_b("c128_b", "0123456789").expect("valid Code 128");
    assert_eq!(sym.modules.len(), 145);
    let bits = bits_to_string(&sym.modules);
    // Start B (104) = 11010010000, then "0" (value 16) = 10011101100.
    assert!(bits.starts_with("1101001000010011101100"));
    assert!(bits.ends_with("1100011101011"));
    assert_eq!(sym.hri, "0123456789");

    // "Ab": values 33 and 66, check (104 + 33 + 2 * 66) % 103 = 63 = 10100110000.
    let short = bits_to_string(&encode_code128_b("c128_b", "Ab").expect("valid").modules);
    assert_eq!(
        short,
        "11010010000101000110001001000011010100110000".to_owned() + "1100011101011"
    );

    // Subset B holds no control character.
    assert!(encode_code128_b("c128_b", "").is_err());
    assert!(encode_code128_b("c128_b", "A\x00").is_err());
    assert!(encode_code128_b("c128_b", "A\x7F").is_err());
    assert!(encode_code128_b("c128_b", "café").is_err());
}

#[test]
fn code128_raw_optimizes_subset_c_numeric_compaction_and_stop_pattern() {
    // 10 digits: Subset C encodes as StartC + 5 digit pairs + checksum + Stop = 7*11 + 13 = 90 modules
    // (Subset B would take StartB + 10 chars + checksum + Stop = 12*11 + 13 = 145 modules!)
    let sym = encode_code128_raw("c128_num", "0123456789").expect("valid Code 128");
    assert_eq!(sym.modules.len(), 90);
    let bits = bits_to_string(&sym.modules);
    // Start C (105) = 11010011100
    assert!(bits.starts_with("11010011100"));
    // Stop (106) = 1100011101011
    assert!(bits.ends_with("1100011101011"));

    // Mixed ASCII with control char (Subset A) and lowercase (Subset B)
    let sym_mixed = encode_code128_raw("c128_mix", "AB\x00cd123456").expect("valid mixed Code 128");
    assert!(bits_to_string(&sym_mixed.modules).ends_with("1100011101011"));
    assert_eq!(sym_mixed.hri, "AB\x00cd123456");

    // Reject empty and non-ASCII
    assert!(encode_code128_raw("c128", "").is_err());
    assert!(encode_code128_raw("c128", "café").is_err());
}

#[test]
fn gs1_128_starts_with_fnc1_and_compacts_gtin_plus_lot_optimally() {
    let encoded = Gs1Builder::new()
        .ai("01", "09506000134352")
        .ai("10", "LOT42")
        .build()
        .expect("valid GS1");

    let sym = encode_gs1_128("gs1_layer", &encoded).expect("valid GS1-128");
    let bits = bits_to_string(&sym.modules);
    // Start C (105) = 11010011100 immediately followed by FNC1 (102) = 11110101110
    assert!(
        bits.starts_with("1101001110011110101110"),
        "GS1-128 starting with numeric GTIN must begin with StartC + FNC1"
    );
    assert!(bits.ends_with("1100011101011"));
    assert_eq!(sym.hri, "(01)09506000134352(10)LOT42");
    assert_eq!(sym.payload, "010950600013435210LOT42");

    // Verify FNC1 separator between variable-length AIs (10 + 21) is preserved
    let encoded_sep = Gs1Builder::new()
        .ai("01", "09506000134352")
        .ai("10", "BATCH1")
        .ai("21", "SER99")
        .build()
        .expect("valid GS1 with separator");
    let sym_sep = encode_gs1_128("gs1_sep", &encoded_sep).expect("valid GS1-128 with FNC1 sep");
    assert_eq!(sym_sep.hri, "(01)09506000134352(10)BATCH1(21)SER99");
    assert_eq!(sym_sep.payload, "010950600013435210BATCH1\x1D21SER99");
    assert!(bits_to_string(&sym_sep.modules).ends_with("1100011101011"));
}
