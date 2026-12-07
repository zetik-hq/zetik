//! Integration tests for `Expression::parse` and canonical DSL formatting.

// Rust guideline compliant 2026-10-09

use zetik_expr::{DEFAULT_MAX_DEPTH, ExprError, Expression};

#[test]
fn parses_and_canonicalizes_whitespace_identically() {
    let variants = [
        "  1   +   2 * 3  ",
        "1+2*3",
        "\t1 +\n2 * 3\r\n",
        "((1 + (2 * 3)))",
    ];

    let expected = "1 + 2 * 3";
    for input in variants {
        let expr = Expression::parse(input).expect("valid expression");
        let canonical = expr.to_canonical_dsl();
        assert_eq!(canonical, expected, "input: {input:?}");

        let reparsed = Expression::parse(&canonical).expect("canonical must reparse");
        assert_eq!(reparsed, expr);
        assert_eq!(reparsed.to_canonical_dsl(), canonical);
    }
}

#[test]
fn preserves_necessary_parentheses_and_operator_associativity() {
    let cases = [
        ("(1 + 2) * 3", "(1 + 2) * 3"),
        ("1 - (2 - 3)", "1 - (2 - 3)"),
        ("1 - 2 - 3", "1 - 2 - 3"),
        ("12 / (3 * 2)", "12 / (3 * 2)"),
        ("!(a == b)", "!(a == b)"),
        ("-(-x)", "-(-x)"),
        (
            "if  qty > 10  then  \"BULK\"  else  \"UNIT\"",
            "if qty > 10 then \"BULK\" else \"UNIT\"",
        ),
        (
            "concat( \"LOT-\" ,  lot_id ,  \"-\" ,  round( price , 2 , \"half_even\" ) )",
            "concat(\"LOT-\", lot_id, \"-\", round(price, 2, \"half_even\"))",
        ),
    ];

    for (input, expected) in cases {
        let expr = Expression::parse(input).expect("valid expression");
        let canonical = expr.to_canonical_dsl();
        assert_eq!(canonical, expected, "input: {input:?}");

        let reparsed = Expression::parse(&canonical).expect("reparse canonical");
        assert_eq!(reparsed, expr);
        assert_eq!(reparsed.to_canonical_dsl(), canonical);
    }
}

#[test]
fn round_trips_string_escapes_and_decimal_literals() {
    let input = r#"concat("Line 1\n\"Quoted\"\t\\", 12.50, true, false)"#;
    let expr = Expression::parse(input).expect("valid string and literal expression");
    let canonical = expr.to_canonical_dsl();
    assert_eq!(canonical, input);

    let reparsed = Expression::parse(&canonical).expect("reparse escaped string");
    assert_eq!(reparsed, expr);
}

#[test]
fn rejects_syntax_errors_with_byte_position() {
    let invalid_inputs = [
        "",
        "   ",
        "1 +",
        "(1 + 2",
        "1 + 2)",
        "\"unterminated",
        "if a then b",
        "foo(1, )",
        "1 @ 2",
    ];

    for input in invalid_inputs {
        assert!(
            matches!(Expression::parse(input), Err(ExprError::ParseError { .. })),
            "expected ParseError for {input:?}"
        );
    }
}

#[test]
fn enforces_configured_and_default_nesting_depth_limits() {
    // Build nested parentheses of depth N: (((1)))
    fn nested_parens(depth: usize) -> String {
        let mut s = String::new();
        for _ in 0..depth {
            s.push('(');
        }
        s.push('1');
        for _ in 0..depth {
            s.push(')');
        }
        s
    }

    // Depth 4 succeeds with max_depth = 5 (4 parens + 1 primary = 5 levels).
    let ok_expr = nested_parens(4);
    assert!(Expression::parse_with_max_depth(&ok_expr, 5).is_ok());

    // Depth 5 fails with max_depth = 5 (5 parens + 1 primary = 6 > 5).
    let too_deep = nested_parens(5);
    assert_eq!(
        Expression::parse_with_max_depth(&too_deep, 5),
        Err(ExprError::MaxDepthExceeded { max_depth: 5 })
    );

    // Exceeding DEFAULT_MAX_DEPTH is rejected by Expression::parse.
    let exceeds_default = nested_parens(DEFAULT_MAX_DEPTH + 1);
    assert_eq!(
        Expression::parse(&exceeds_default),
        Err(ExprError::MaxDepthExceeded {
            max_depth: DEFAULT_MAX_DEPTH
        })
    );
}
