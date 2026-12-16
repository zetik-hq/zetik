//! Integration tests for float-free `FixedDecimal` arithmetic and rounding.

// Rust guideline compliant 2026-10-09

use std::str::FromStr;

use zetik_expr::{ExprError, FixedDecimal, MAX_DECIMAL_SCALE, RoundingMode};

#[test]
fn parses_and_formats_decimals_preserving_scale() {
    let price = FixedDecimal::parse("12.50").expect("valid decimal");
    assert_eq!(price.mantissa(), 1_250);
    assert_eq!(price.scale(), 2);
    assert_eq!(price.to_string(), "12.50");

    let neg_small = FixedDecimal::from_str("-0.05").expect("valid negative decimal");
    assert_eq!(neg_small.mantissa(), -5);
    assert_eq!(neg_small.scale(), 2);
    assert_eq!(neg_small.to_string(), "-0.05");

    let whole = FixedDecimal::parse("42").expect("valid integer decimal");
    assert_eq!(whole.mantissa(), 42);
    assert_eq!(whole.scale(), 0);
    assert_eq!(whole.to_string(), "42");
}

#[test]
fn rejects_invalid_decimal_strings_and_excessive_scale() {
    assert!(matches!(
        FixedDecimal::parse(""),
        Err(ExprError::InvalidDecimal { .. })
    ));
    assert!(matches!(
        FixedDecimal::parse("12.3.4"),
        Err(ExprError::InvalidDecimal { .. })
    ));
    assert!(matches!(
        FixedDecimal::parse("1e5"),
        Err(ExprError::InvalidDecimal { .. })
    ));
    assert!(matches!(
        FixedDecimal::new(1, MAX_DECIMAL_SCALE + 1),
        Err(ExprError::InvalidDecimal { .. })
    ));
}

#[test]
fn compares_and_normalizes_across_scales() {
    let a = FixedDecimal::parse("1.50").expect("valid");
    let b = FixedDecimal::parse("1.5").expect("valid");
    let c = FixedDecimal::parse("1.51").expect("valid");

    assert_eq!(a, b);
    assert!(a < c);
    assert_eq!(a.normalize().scale(), 1);
    assert_eq!(a.normalize().to_string(), "1.5");

    let zero = FixedDecimal::parse("0.000").expect("valid");
    assert!(zero.is_zero());
    assert_eq!(zero.normalize().scale(), 0);
    assert_eq!(zero.normalize().to_string(), "0");
}

#[test]
fn performs_checked_add_sub_mul_and_div() {
    let a = FixedDecimal::parse("12.50").expect("valid");
    let b = FixedDecimal::parse("0.755").expect("valid");

    let sum = a.checked_add(b).expect("add");
    assert_eq!(sum.to_string(), "13.255");

    let diff = a.checked_sub(b).expect("sub");
    assert_eq!(diff.to_string(), "11.745");

    let prod = FixedDecimal::parse("2.50")
        .expect("valid")
        .checked_mul(FixedDecimal::parse("1.2").expect("valid"))
        .expect("mul");
    assert_eq!(prod.to_string(), "3.000");

    let quot = FixedDecimal::parse("10.00")
        .expect("valid")
        .checked_div(
            FixedDecimal::parse("3").expect("valid"),
            4,
            RoundingMode::HalfUp,
        )
        .expect("div");
    assert_eq!(quot.to_string(), "3.3333");
}

#[test]
fn detects_overflow_and_division_by_zero() {
    let max = FixedDecimal::from_int(i64::MAX);
    let one = FixedDecimal::from_int(1);
    assert_eq!(max.checked_add(one), Err(ExprError::ArithmeticOverflow));

    let zero = FixedDecimal::from_int(0);
    assert_eq!(
        one.checked_div(zero, 2, RoundingMode::HalfUp),
        Err(ExprError::DivisionByZero)
    );
}

#[test]
fn rounds_with_half_up_and_half_even_deterministically() {
    let cases = [
        ("2.5", 0, "3", "2"),
        ("3.5", 0, "4", "4"),
        ("-2.5", 0, "-3", "-2"),
        ("-3.5", 0, "-4", "-4"),
        ("2.5001", 0, "3", "3"),
        ("1.245", 2, "1.25", "1.24"),
        ("1.255", 2, "1.26", "1.26"),
        ("-1.245", 2, "-1.25", "-1.24"),
        ("-1.255", 2, "-1.26", "-1.26"),
    ];

    for (input, scale, expected_half_up, expected_half_even) in cases {
        let dec = FixedDecimal::parse(input).expect("valid case");
        let hu = dec
            .round(scale, RoundingMode::HalfUp)
            .expect("half_up round");
        let he = dec
            .round(scale, RoundingMode::HalfEven)
            .expect("half_even round");
        assert_eq!(
            hu.to_string(),
            expected_half_up,
            "HalfUp mismatch for {input}"
        );
        assert_eq!(
            he.to_string(),
            expected_half_even,
            "HalfEven mismatch for {input}"
        );
    }
}
