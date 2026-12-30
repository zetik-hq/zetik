//! Integration tests for `Expression::eval`, `EvalContext`, fuel limits, and DSL operations.

// Rust guideline compliant 2026-10-09

use zetik_expr::{EvalContext, ExprError, Expression, FixedDecimal, Value};

#[test]
fn evaluates_typed_variables_and_reports_unknown_variable() {
    let ctx = EvalContext::new()
        .with_var("lot", "LOT-2026-01")
        .with_var("qty", 12_i64)
        .with_var("unit_price", FixedDecimal::parse("4.25").expect("valid"))
        .with_var("organic", true);

    let expr = Expression::parse("if organic && qty >= 10 then concat(lot, \"-\", round(unit_price * qty, 2, \"half_up\")) else lot")
        .expect("parse");
    let value = expr.eval(&ctx).expect("eval");
    assert_eq!(value, Value::Str("LOT-2026-01-51.00".to_owned()));

    let missing = Expression::parse("missing_var + 1").expect("parse");
    assert_eq!(
        missing.eval(&ctx),
        Err(ExprError::UnknownVariable {
            name: "missing_var".to_owned()
        })
    );
}

#[test]
fn short_circuits_conditionals_and_logical_operators() {
    let ctx = EvalContext::new().with_var("denom", 0_i64);

    // Unevaluated branch must not trigger division by zero.
    let cond = Expression::parse("if denom == 0 then 0 else 100 / denom").expect("parse");
    assert_eq!(cond.eval(&ctx).expect("eval"), Value::Int(0));

    let and_sc = Expression::parse("denom != 0 && (100 / denom) > 1").expect("parse");
    assert_eq!(and_sc.eval(&ctx).expect("eval"), Value::Bool(false));

    let or_sc = Expression::parse("denom == 0 || (100 / denom) > 1").expect("parse");
    assert_eq!(or_sc.eval(&ctx).expect("eval"), Value::Bool(true));
}

#[test]
fn evaluates_string_concatenation_and_helpers() {
    let ctx = EvalContext::new().with_var("raw", "  Bio Apple  ");

    let plus = Expression::parse("\"SKU:\" + upper(trim(raw))").expect("parse");
    assert_eq!(
        plus.eval(&ctx).expect("eval"),
        Value::Str("SKU:BIO APPLE".to_owned())
    );

    let lower_len = Expression::parse("concat(lower(trim(raw)), \" (\", len(trim(raw)), \")\")")
        .expect("parse");
    assert_eq!(
        lower_len.eval(&ctx).expect("eval"),
        Value::Str("bio apple (9)".to_owned())
    );
}

#[test]
fn remove_spaces_keeps_every_other_character() {
    let expr = Expression::parse("remove_spaces(raw)").expect("parse");
    for (raw, expected) in [
        ("SW1A 1AA", "SW1A1AA"),
        ("1 2  3", "123"),
        // A spreadsheet or a web form can leave a no-break space.
        ("SW1A\u{a0}1AA", "SW1A1AA"),
        ("114\u{202f}55", "11455"),
        ("\tSW1A 1AA \n", "SW1A1AA"),
        ("00-950", "00-950"),
        ("75001", "75001"),
        ("   ", ""),
        ("", ""),
    ] {
        let ctx = EvalContext::new().with_var("raw", raw);
        assert_eq!(
            expr.eval(&ctx),
            Ok(Value::Str(expected.to_owned())),
            "remove_spaces({raw:?})"
        );
    }
}

#[test]
fn remove_spaces_takes_one_string() {
    let ctx = EvalContext::new();
    for (source, actual) in [("remove_spaces()", 0), ("remove_spaces(\"a\", \"b\")", 2)] {
        let expr = Expression::parse(source).expect("parse");
        assert_eq!(
            expr.eval(&ctx),
            Err(ExprError::InvalidArgumentCount {
                function: "remove_spaces".to_owned(),
                expected: "1".to_owned(),
                actual,
            }),
            "{source}"
        );
    }

    let number = Expression::parse("remove_spaces(75001)").expect("parse");
    assert_eq!(
        number.eval(&ctx),
        Err(ExprError::TypeMismatch {
            expected: "string".to_owned(),
            actual: "int".to_owned(),
        })
    );
}

#[test]
fn evaluates_fixed_decimal_arithmetic_rounding_and_overflow_in_dsl() {
    let ctx = EvalContext::new()
        .with_var("net_kg", FixedDecimal::parse("0.350").expect("valid"))
        .with_var("price_eur", FixedDecimal::parse("4.90").expect("valid"));

    // Price per kg: 4.90 / 0.350 = 14.00
    let unit_price = Expression::parse("div(price_eur, net_kg, 2, \"half_up\")").expect("parse");
    assert_eq!(
        unit_price.eval(&ctx).expect("eval"),
        Value::Decimal(FixedDecimal::parse("14.00").expect("valid"))
    );

    // Rounding modes in DSL
    let half_up = Expression::parse("round(2.5, 0, \"half_up\")").expect("parse");
    let half_even = Expression::parse("round(2.5, 0, \"half_even\")").expect("parse");
    assert_eq!(
        half_up.eval(&ctx).expect("eval"),
        Value::Decimal(FixedDecimal::from_int(3))
    );
    assert_eq!(
        half_even.eval(&ctx).expect("eval"),
        Value::Decimal(FixedDecimal::from_int(2))
    );

    // Mixed int + decimal promotion
    let mixed = Expression::parse("net_kg * 2 + 1").expect("parse");
    assert_eq!(
        mixed.eval(&ctx).expect("eval"),
        Value::Decimal(FixedDecimal::parse("1.700").expect("valid"))
    );

    // Checked overflow on i64::MAX + 1
    let overflow_ctx = EvalContext::new().with_var("big", i64::MAX);
    let overflow = Expression::parse("big + 1").expect("parse");
    assert_eq!(
        overflow.eval(&overflow_ctx),
        Err(ExprError::ArithmeticOverflow)
    );

    // Division by zero
    let div_zero = Expression::parse("10.00 / 0.00").expect("parse");
    assert_eq!(div_zero.eval(&ctx), Err(ExprError::DivisionByZero));
}

#[test]
fn enforces_strict_fuel_budget() {
    let expr = Expression::parse("1 + 2 + 3 + 4 + 5").expect("parse");

    // 5 literals + 4 binary ops = 9 nodes -> budget of 5 must fail.
    let low_fuel = EvalContext::new().with_max_fuel(5);
    assert_eq!(
        expr.eval(&low_fuel),
        Err(ExprError::FuelExhausted { max_fuel: 5 })
    );

    // Budget of 9 succeeds.
    let exact_fuel = EvalContext::new().with_max_fuel(9);
    assert_eq!(expr.eval(&exact_fuel).expect("eval"), Value::Int(15));
}
