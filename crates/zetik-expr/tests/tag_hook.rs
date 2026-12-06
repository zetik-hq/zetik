//! Integration tests for `kmac_tag(...)`, `AntiCounterfeitTagProvider`, and `Send + Sync` bounds.

// Rust guideline compliant 2026-10-09

use zetik_expr::{
    AntiCounterfeitTagProvider, EvalContext, ExprError, Expression, FixedDecimal, RoundingMode,
    Value,
};

const fn assert_send_sync<T: Send + Sync>() {}

const _: () = {
    assert_send_sync::<EvalContext>();
    assert_send_sync::<ExprError>();
    assert_send_sync::<Expression>();
    assert_send_sync::<FixedDecimal>();
    assert_send_sync::<RoundingMode>();
    assert_send_sync::<Value>();
};

#[derive(Debug)]
struct DeterministicTagDouble {
    prefix: &'static str,
}

impl AntiCounterfeitTagProvider for DeterministicTagDouble {
    fn compute_tag(&self, payload: &str, purpose: Option<&str>) -> Result<String, String> {
        if payload.is_empty() {
            return Err("payload must not be empty".to_owned());
        }
        match purpose {
            Some(domain) => Ok(format!("{}:{domain}:{payload}", self.prefix)),
            None => Ok(format!("{}:{payload}", self.prefix)),
        }
    }
}

#[test]
fn invokes_tag_provider_for_one_and_two_arg_kmac_tag() {
    let ctx = EvalContext::new()
        .with_var("serial", "SN00042")
        .with_tag_provider(DeterministicTagDouble { prefix: "KMAC" });

    assert!(ctx.has_tag_provider());

    let one_arg = Expression::parse("kmac_tag(serial)").expect("parse");
    assert_eq!(
        one_arg.eval(&ctx).expect("eval"),
        Value::Str("KMAC:SN00042".to_owned())
    );

    let two_arg = Expression::parse("kmac_tag(serial, \"pallet\")").expect("parse");
    assert_eq!(
        two_arg.eval(&ctx).expect("eval"),
        Value::Str("KMAC:pallet:SN00042".to_owned())
    );
}

#[test]
fn returns_typed_error_when_tag_provider_missing_or_fails() {
    let ctx_without = EvalContext::new().with_var("serial", "SN00042");
    assert!(!ctx_without.has_tag_provider());

    let expr = Expression::parse("kmac_tag(serial)").expect("parse");
    assert_eq!(expr.eval(&ctx_without), Err(ExprError::MissingTagProvider));

    let ctx_with = EvalContext::new()
        .with_var("serial", "")
        .with_tag_provider(DeterministicTagDouble { prefix: "KMAC" });
    assert_eq!(
        expr.eval(&ctx_with),
        Err(ExprError::TagProviderFailed {
            message: "payload must not be empty".to_owned(),
        })
    );
}
