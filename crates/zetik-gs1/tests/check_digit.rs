//! Black-box integration tests for GS1 Modulo-10 check-digit calculation and verification.

// Rust guideline compliant 2026-10-09

use zetik_gs1::{
    Gs1Error, compute_mod10_check_digit, validate_element, validate_gtin, validate_sscc,
    verify_mod10_check_digit,
};

/// Mutates a single ASCII digit at `index` to `(digit + 1) % 10`.
#[expect(clippy::expect_used, reason = "test helper mutates ASCII digits only")]
fn mutate_digit(code: &str, index: usize) -> String {
    let mut bytes = code.as_bytes().to_vec();
    let d = bytes[index] - b'0';
    bytes[index] = b'0' + (d + 1) % 10;
    String::from_utf8(bytes).expect("ASCII digits remain valid UTF-8")
}

#[test]
fn computes_and_verifies_gtin_8_12_13_14_and_sscc_18() {
    // Independent GS1 General Specifications reference vectors
    let vectors = [
        ("GTIN-8", "9638507", 4, "96385074"),
        ("GTIN-12", "03600029145", 2, "036000291452"),
        ("GTIN-13", "400638133393", 1, "4006381333931"),
        ("GTIN-14", "0950600013435", 2, "09506000134352"),
        ("SSCC-18", "37612345000001001", 5, "376123450000010015"),
    ];

    for (label, payload, expected_cd, full) in vectors {
        assert_eq!(
            compute_mod10_check_digit(payload).expect("valid payload"),
            expected_cd,
            "{label} check digit mismatch"
        );
        assert!(
            verify_mod10_check_digit(full).is_ok(),
            "{label} verification failed"
        );

        // Any single-digit mutation at any position must be immediately rejected
        for pos in 0..full.len() {
            let corrupted = mutate_digit(full, pos);
            assert!(
                matches!(
                    verify_mod10_check_digit(&corrupted),
                    Err(Gs1Error::InvalidCheckDigit { .. })
                ),
                "{label}: mutation at position {pos} ({corrupted}) must fail Modulo-10"
            );
        }
    }

    // Specialized GTIN & SSCC helpers
    assert!(validate_gtin("96385074").is_ok());
    assert!(validate_gtin("036000291452").is_ok());
    assert!(validate_gtin("4006381333931").is_ok());
    assert!(validate_gtin("09506000134352").is_ok());
    assert!(matches!(
        validate_gtin("1234567890"),
        Err(Gs1Error::InvalidCheckDigitInput { .. })
    ));
    assert!(matches!(
        validate_gtin("09506000134359"),
        Err(Gs1Error::InvalidCheckDigit {
            expected: 2,
            actual: 9,
            ..
        })
    ));

    assert!(validate_sscc("376123450000010015").is_ok());
    assert!(matches!(
        validate_sscc("376123450000010010"),
        Err(Gs1Error::InvalidCheckDigit {
            expected: 5,
            actual: 0,
            ..
        })
    ));
    assert!(matches!(
        validate_sscc("12345"),
        Err(Gs1Error::InvalidCheckDigitInput { .. })
    ));
}

#[test]
fn per_ai_validation_enforces_mod10_across_all_check_digit_ais() {
    // Full-field Modulo-10 AIs
    let valid_full_cases = [
        ("00", "376123450000010015"),
        ("01", "09506000134352"),
        ("02", "09506000134352"),
        ("402", "12345678901234560"),
        ("410", "4006381333931"),
        ("414", "4006381333931"),
        ("417", "4006381333931"),
        ("8017", "376123450000010015"),
        ("8018", "376123450000010015"),
    ];

    for (ai, val) in valid_full_cases {
        assert!(
            validate_element(ai, val).is_ok(),
            "valid AI {ai}={val} should pass"
        );
        let corrupted = mutate_digit(val, val.len() - 1);
        assert!(
            matches!(
                validate_element(ai, &corrupted),
                Err(Gs1Error::InvalidCheckDigit { .. })
            ),
            "corrupted AI {ai}={corrupted} must fail Modulo-10"
        );
    }

    // Prefix Modulo-10 AIs: GDTI (253), GCN (255), GRAI (8003), ITIP (8006/8026)
    let valid_prefix_cases = [
        ("253", "4006381333931DOC-42", 12),
        ("255", "40063813339310001", 12),
        ("8003", "04006381333931ASSET-9", 13),
        ("8006", "095060001343520102", 13),
        ("8026", "095060001343520102", 13),
    ];

    for (ai, val, check_pos) in valid_prefix_cases {
        assert!(
            validate_element(ai, val).is_ok(),
            "valid prefix Mod10 AI {ai}={val} should pass"
        );
        let corrupted = mutate_digit(val, check_pos);
        assert!(
            matches!(
                validate_element(ai, &corrupted),
                Err(Gs1Error::InvalidCheckDigit { .. })
            ),
            "corrupted prefix Mod10 AI {ai}={corrupted} must fail"
        );
    }

    // GRAI (8003) requires leading '0' per GS1 Section 3.9.3
    assert!(matches!(
        validate_element("8003", "19506000134359ASSET-1"),
        Err(Gs1Error::InvalidComponent { .. })
    ));
}
