//! Fuel-bounded deterministic evaluator for `zetik-expr` ASTs.

// Rust guideline compliant 2026-10-09

use std::cmp::Ordering;
use std::fmt::Write as _;

use crate::ast::{BinaryOp, ExprNode, Expression, UnaryOp};
use crate::context::EvalContext;
use crate::decimal::{FixedDecimal, RoundingMode};
use crate::error::ExprError;
use crate::value::Value;

/// Default fractional scale used by the DSL `/` operator on [`FixedDecimal`] operands.
///
/// Chosen as `6` fractional digits to retain sub-microunit precision before explicit
/// `round(...)` calls while staying well below [`MAX_DECIMAL_SCALE`](crate::MAX_DECIMAL_SCALE).
const DEFAULT_DSL_DIV_SCALE: u8 = 6;

impl Expression {
    /// Evaluates this expression deterministically against `ctx`.
    ///
    /// Enforces the fuel budget configured on `ctx` and performs checked integer
    /// and [`FixedDecimal`] arithmetic with zero floating-point operations.
    ///
    /// # Errors
    /// Returns [`ExprError`] on fuel exhaustion, missing variables, unknown functions,
    /// type mismatches, arithmetic overflow, division by zero, or invalid arguments.
    pub fn eval(&self, ctx: &EvalContext) -> Result<Value, ExprError> {
        let mut evaluator = Evaluator {
            ctx,
            remaining_fuel: ctx.max_fuel(),
            max_fuel: ctx.max_fuel(),
        };
        evaluator.eval_node(&self.root)
    }
}

struct Evaluator<'a> {
    ctx: &'a EvalContext,
    remaining_fuel: u64,
    max_fuel: u64,
}

impl Evaluator<'_> {
    fn consume_fuel(&mut self) -> Result<(), ExprError> {
        if self.remaining_fuel == 0 {
            return Err(ExprError::FuelExhausted {
                max_fuel: self.max_fuel,
            });
        }
        self.remaining_fuel -= 1;
        Ok(())
    }

    fn eval_node(&mut self, node: &ExprNode) -> Result<Value, ExprError> {
        self.consume_fuel()?;

        match node {
            ExprNode::Bool(b) => Ok(Value::Bool(*b)),
            ExprNode::Int(n) => Ok(Value::Int(*n)),
            ExprNode::Decimal(d) => Ok(Value::Decimal(*d)),
            ExprNode::Str(s) => Ok(Value::Str(s.clone())),
            ExprNode::Var(name) => self
                .ctx
                .get_var(name)
                .cloned()
                .ok_or_else(|| ExprError::UnknownVariable { name: name.clone() }),
            ExprNode::Unary { op, operand } => {
                let val = self.eval_node(operand)?;
                eval_unary(*op, &val)
            }
            ExprNode::Binary { op, left, right } => self.eval_binary(*op, left, right),
            ExprNode::If {
                condition,
                then_branch,
                else_branch,
            } => {
                let cond = self.eval_node(condition)?;
                let Some(flag) = cond.as_bool() else {
                    return Err(ExprError::TypeMismatch {
                        expected: "bool".to_owned(),
                        actual: cond.type_name().to_owned(),
                    });
                };
                if flag {
                    self.eval_node(then_branch)
                } else {
                    self.eval_node(else_branch)
                }
            }
            ExprNode::Call { name, args } => self.eval_call(name, args),
        }
    }

    fn eval_binary(
        &mut self,
        op: BinaryOp,
        left: &ExprNode,
        right: &ExprNode,
    ) -> Result<Value, ExprError> {
        match op {
            BinaryOp::And => {
                let lhs = self.eval_node(left)?;
                let Some(l) = lhs.as_bool() else {
                    return Err(ExprError::TypeMismatch {
                        expected: "bool".to_owned(),
                        actual: lhs.type_name().to_owned(),
                    });
                };
                if !l {
                    return Ok(Value::Bool(false));
                }
                let rhs = self.eval_node(right)?;
                let Some(r) = rhs.as_bool() else {
                    return Err(ExprError::TypeMismatch {
                        expected: "bool".to_owned(),
                        actual: rhs.type_name().to_owned(),
                    });
                };
                Ok(Value::Bool(r))
            }
            BinaryOp::Or => {
                let lhs = self.eval_node(left)?;
                let Some(l) = lhs.as_bool() else {
                    return Err(ExprError::TypeMismatch {
                        expected: "bool".to_owned(),
                        actual: lhs.type_name().to_owned(),
                    });
                };
                if l {
                    return Ok(Value::Bool(true));
                }
                let rhs = self.eval_node(right)?;
                let Some(r) = rhs.as_bool() else {
                    return Err(ExprError::TypeMismatch {
                        expected: "bool".to_owned(),
                        actual: rhs.type_name().to_owned(),
                    });
                };
                Ok(Value::Bool(r))
            }
            _ => {
                let lhs = self.eval_node(left)?;
                let rhs = self.eval_node(right)?;
                eval_eager_binary(op, &lhs, &rhs)
            }
        }
    }

    fn eval_call(&mut self, name: &str, args: &[ExprNode]) -> Result<Value, ExprError> {
        let mut evaluated = Vec::with_capacity(args.len());
        for arg in args {
            evaluated.push(self.eval_node(arg)?);
        }

        match name {
            "concat" => eval_concat(&evaluated),
            "upper" => eval_single_str(name, &evaluated, str::to_uppercase),
            "lower" => eval_single_str(name, &evaluated, str::to_lowercase),
            "trim" => eval_single_str(name, &evaluated, |s| s.trim().to_owned()),
            "len" => eval_len(&evaluated),
            "round" => eval_round(&evaluated),
            "div" => eval_div(&evaluated),
            "abs" => eval_abs(&evaluated),
            "min" => eval_min_max(name, &evaluated, true),
            "max" => eval_min_max(name, &evaluated, false),
            "kmac_tag" => self.eval_kmac_tag(&evaluated),
            _ => Err(ExprError::UnknownFunction {
                name: name.to_owned(),
            }),
        }
    }

    fn eval_kmac_tag(&self, args: &[Value]) -> Result<Value, ExprError> {
        if args.len() != 1 && args.len() != 2 {
            return Err(ExprError::InvalidArgumentCount {
                function: "kmac_tag".to_owned(),
                expected: "1 or 2".to_owned(),
                actual: args.len(),
            });
        }
        let Some(payload) = args[0].as_str() else {
            return Err(ExprError::TypeMismatch {
                expected: "string".to_owned(),
                actual: args[0].type_name().to_owned(),
            });
        };
        let purpose = if args.len() == 2 {
            let Some(p) = args[1].as_str() else {
                return Err(ExprError::TypeMismatch {
                    expected: "string".to_owned(),
                    actual: args[1].type_name().to_owned(),
                });
            };
            Some(p)
        } else {
            None
        };
        let provider = self
            .ctx
            .tag_provider()
            .ok_or(ExprError::MissingTagProvider)?;
        let tag = provider
            .compute_tag(payload, purpose)
            .map_err(|message| ExprError::TagProviderFailed { message })?;
        Ok(Value::Str(tag))
    }
}

fn eval_unary(op: UnaryOp, val: &Value) -> Result<Value, ExprError> {
    match op {
        UnaryOp::Neg => match val {
            Value::Int(n) => n
                .checked_neg()
                .map(Value::Int)
                .ok_or(ExprError::ArithmeticOverflow),
            Value::Decimal(d) => d.checked_neg().map(Value::Decimal),
            other => Err(ExprError::TypeMismatch {
                expected: "int or decimal".to_owned(),
                actual: other.type_name().to_owned(),
            }),
        },
        UnaryOp::Not => match val {
            Value::Bool(b) => Ok(Value::Bool(!b)),
            other => Err(ExprError::TypeMismatch {
                expected: "bool".to_owned(),
                actual: other.type_name().to_owned(),
            }),
        },
    }
}

fn eval_eager_binary(op: BinaryOp, lhs: &Value, rhs: &Value) -> Result<Value, ExprError> {
    match op {
        BinaryOp::Eq => Ok(Value::Bool(values_equal(lhs, rhs)?)),
        BinaryOp::Ne => Ok(Value::Bool(!values_equal(lhs, rhs)?)),
        BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => {
            let ord = compare_values(lhs, rhs)?;
            let result = match op {
                BinaryOp::Lt => ord == Ordering::Less,
                BinaryOp::Le => ord != Ordering::Greater,
                BinaryOp::Gt => ord == Ordering::Greater,
                BinaryOp::Ge => ord != Ordering::Less,
                _ => unreachable!(),
            };
            Ok(Value::Bool(result))
        }
        BinaryOp::Add => eval_add(lhs, rhs),
        BinaryOp::Sub => eval_sub(lhs, rhs),
        BinaryOp::Mul => eval_mul(lhs, rhs),
        BinaryOp::Div => eval_div_op(lhs, rhs),
        BinaryOp::And | BinaryOp::Or => unreachable!(),
    }
}

fn values_equal(lhs: &Value, rhs: &Value) -> Result<bool, ExprError> {
    match (lhs, rhs) {
        (Value::Bool(a), Value::Bool(b)) => Ok(a == b),
        (Value::Int(a), Value::Int(b)) => Ok(a == b),
        (Value::Decimal(a), Value::Decimal(b)) => Ok(a == b),
        (Value::Int(a), Value::Decimal(b)) => Ok(&FixedDecimal::from_int(*a) == b),
        (Value::Decimal(a), Value::Int(b)) => Ok(a == &FixedDecimal::from_int(*b)),
        (Value::Str(a), Value::Str(b)) => Ok(a == b),
        _ => Err(ExprError::TypeMismatch {
            expected: lhs.type_name().to_owned(),
            actual: rhs.type_name().to_owned(),
        }),
    }
}

fn compare_values(lhs: &Value, rhs: &Value) -> Result<Ordering, ExprError> {
    match (lhs, rhs) {
        (Value::Int(a), Value::Int(b)) => Ok(a.cmp(b)),
        (Value::Decimal(a), Value::Decimal(b)) => Ok(a.cmp(b)),
        (Value::Int(a), Value::Decimal(b)) => Ok(FixedDecimal::from_int(*a).cmp(b)),
        (Value::Decimal(a), Value::Int(b)) => Ok(a.cmp(&FixedDecimal::from_int(*b))),
        (Value::Str(a), Value::Str(b)) => Ok(a.cmp(b)),
        _ => Err(ExprError::TypeMismatch {
            expected: "comparable operands of matching type".to_owned(),
            actual: format!("{} and {}", lhs.type_name(), rhs.type_name()),
        }),
    }
}

fn eval_add(lhs: &Value, rhs: &Value) -> Result<Value, ExprError> {
    match (lhs, rhs) {
        (Value::Int(a), Value::Int(b)) => a
            .checked_add(*b)
            .map(Value::Int)
            .ok_or(ExprError::ArithmeticOverflow),
        (Value::Decimal(a), Value::Decimal(b)) => a.checked_add(*b).map(Value::Decimal),
        (Value::Int(a), Value::Decimal(b)) => FixedDecimal::from_int(*a)
            .checked_add(*b)
            .map(Value::Decimal),
        (Value::Decimal(a), Value::Int(b)) => a
            .checked_add(FixedDecimal::from_int(*b))
            .map(Value::Decimal),
        (Value::Str(a), Value::Str(b)) => {
            let mut out = String::with_capacity(a.len() + b.len());
            out.push_str(a);
            out.push_str(b);
            Ok(Value::Str(out))
        }
        _ => Err(ExprError::TypeMismatch {
            expected: "matching numeric or string operands".to_owned(),
            actual: format!("{} and {}", lhs.type_name(), rhs.type_name()),
        }),
    }
}

fn eval_sub(lhs: &Value, rhs: &Value) -> Result<Value, ExprError> {
    match (lhs, rhs) {
        (Value::Int(a), Value::Int(b)) => a
            .checked_sub(*b)
            .map(Value::Int)
            .ok_or(ExprError::ArithmeticOverflow),
        (Value::Decimal(a), Value::Decimal(b)) => a.checked_sub(*b).map(Value::Decimal),
        (Value::Int(a), Value::Decimal(b)) => FixedDecimal::from_int(*a)
            .checked_sub(*b)
            .map(Value::Decimal),
        (Value::Decimal(a), Value::Int(b)) => a
            .checked_sub(FixedDecimal::from_int(*b))
            .map(Value::Decimal),
        _ => Err(ExprError::TypeMismatch {
            expected: "numeric operands".to_owned(),
            actual: format!("{} and {}", lhs.type_name(), rhs.type_name()),
        }),
    }
}

fn eval_mul(lhs: &Value, rhs: &Value) -> Result<Value, ExprError> {
    match (lhs, rhs) {
        (Value::Int(a), Value::Int(b)) => a
            .checked_mul(*b)
            .map(Value::Int)
            .ok_or(ExprError::ArithmeticOverflow),
        (Value::Decimal(a), Value::Decimal(b)) => a.checked_mul(*b).map(Value::Decimal),
        (Value::Int(a), Value::Decimal(b)) => FixedDecimal::from_int(*a)
            .checked_mul(*b)
            .map(Value::Decimal),
        (Value::Decimal(a), Value::Int(b)) => a
            .checked_mul(FixedDecimal::from_int(*b))
            .map(Value::Decimal),
        _ => Err(ExprError::TypeMismatch {
            expected: "numeric operands".to_owned(),
            actual: format!("{} and {}", lhs.type_name(), rhs.type_name()),
        }),
    }
}

fn eval_div_op(lhs: &Value, rhs: &Value) -> Result<Value, ExprError> {
    match (lhs, rhs) {
        (Value::Int(a), Value::Int(b)) => {
            if *b == 0 {
                return Err(ExprError::DivisionByZero);
            }
            a.checked_div(*b)
                .map(Value::Int)
                .ok_or(ExprError::ArithmeticOverflow)
        }
        (Value::Decimal(a), Value::Decimal(b)) => {
            let scale = a.scale().max(b.scale()).max(DEFAULT_DSL_DIV_SCALE);
            a.checked_div(*b, scale, RoundingMode::HalfEven)
                .map(|d| Value::Decimal(d.normalize()))
        }
        (Value::Int(a), Value::Decimal(b)) => {
            let scale = b.scale().max(DEFAULT_DSL_DIV_SCALE);
            FixedDecimal::from_int(*a)
                .checked_div(*b, scale, RoundingMode::HalfEven)
                .map(|d| Value::Decimal(d.normalize()))
        }
        (Value::Decimal(a), Value::Int(b)) => {
            let scale = a.scale().max(DEFAULT_DSL_DIV_SCALE);
            a.checked_div(FixedDecimal::from_int(*b), scale, RoundingMode::HalfEven)
                .map(|d| Value::Decimal(d.normalize()))
        }
        _ => Err(ExprError::TypeMismatch {
            expected: "numeric operands".to_owned(),
            actual: format!("{} and {}", lhs.type_name(), rhs.type_name()),
        }),
    }
}

fn eval_concat(args: &[Value]) -> Result<Value, ExprError> {
    if args.is_empty() {
        return Err(ExprError::InvalidArgumentCount {
            function: "concat".to_owned(),
            expected: "at least 1".to_owned(),
            actual: 0,
        });
    }
    let mut out = String::new();
    for arg in args {
        let _ = write!(out, "{arg}");
    }
    Ok(Value::Str(out))
}

fn eval_single_str(
    name: &str,
    args: &[Value],
    transform: impl FnOnce(&str) -> String,
) -> Result<Value, ExprError> {
    if args.len() != 1 {
        return Err(ExprError::InvalidArgumentCount {
            function: name.to_owned(),
            expected: "1".to_owned(),
            actual: args.len(),
        });
    }
    let Some(s) = args[0].as_str() else {
        return Err(ExprError::TypeMismatch {
            expected: "string".to_owned(),
            actual: args[0].type_name().to_owned(),
        });
    };
    Ok(Value::Str(transform(s)))
}

fn eval_len(args: &[Value]) -> Result<Value, ExprError> {
    if args.len() != 1 {
        return Err(ExprError::InvalidArgumentCount {
            function: "len".to_owned(),
            expected: "1".to_owned(),
            actual: args.len(),
        });
    }
    let Some(s) = args[0].as_str() else {
        return Err(ExprError::TypeMismatch {
            expected: "string".to_owned(),
            actual: args[0].type_name().to_owned(),
        });
    };
    let count = i64::try_from(s.chars().count()).map_err(|_| ExprError::ArithmeticOverflow)?;
    Ok(Value::Int(count))
}

fn parse_rounding_mode(function: &str, value: &Value) -> Result<RoundingMode, ExprError> {
    let Some(mode_str) = value.as_str() else {
        return Err(ExprError::TypeMismatch {
            expected: "string".to_owned(),
            actual: value.type_name().to_owned(),
        });
    };
    match mode_str {
        "half_up" => Ok(RoundingMode::HalfUp),
        "half_even" => Ok(RoundingMode::HalfEven),
        other => Err(ExprError::InvalidArgument {
            function: function.to_owned(),
            message: format!("unknown rounding mode `{other}`; expected `half_up` or `half_even`"),
        }),
    }
}

fn parse_scale_arg(function: &str, value: &Value) -> Result<u8, ExprError> {
    let Some(n) = value.as_int() else {
        return Err(ExprError::TypeMismatch {
            expected: "int".to_owned(),
            actual: value.type_name().to_owned(),
        });
    };
    u8::try_from(n).map_err(|_| ExprError::InvalidArgument {
        function: function.to_owned(),
        message: format!("scale must be a non-negative integer, got {n}"),
    })
}

fn to_decimal(value: &Value) -> Result<FixedDecimal, ExprError> {
    match value {
        Value::Decimal(d) => Ok(*d),
        Value::Int(n) => Ok(FixedDecimal::from_int(*n)),
        other => Err(ExprError::TypeMismatch {
            expected: "int or decimal".to_owned(),
            actual: other.type_name().to_owned(),
        }),
    }
}

fn eval_round(args: &[Value]) -> Result<Value, ExprError> {
    if args.len() != 2 && args.len() != 3 {
        return Err(ExprError::InvalidArgumentCount {
            function: "round".to_owned(),
            expected: "2 or 3".to_owned(),
            actual: args.len(),
        });
    }
    let decimal = to_decimal(&args[0])?;
    let scale = parse_scale_arg("round", &args[1])?;
    let mode = if args.len() == 3 {
        parse_rounding_mode("round", &args[2])?
    } else {
        RoundingMode::HalfUp
    };
    decimal.round(scale, mode).map(Value::Decimal)
}

fn eval_div(args: &[Value]) -> Result<Value, ExprError> {
    if args.len() != 3 && args.len() != 4 {
        return Err(ExprError::InvalidArgumentCount {
            function: "div".to_owned(),
            expected: "3 or 4".to_owned(),
            actual: args.len(),
        });
    }
    let lhs = to_decimal(&args[0])?;
    let rhs = to_decimal(&args[1])?;
    let scale = parse_scale_arg("div", &args[2])?;
    let mode = if args.len() == 4 {
        parse_rounding_mode("div", &args[3])?
    } else {
        RoundingMode::HalfUp
    };
    lhs.checked_div(rhs, scale, mode).map(Value::Decimal)
}

fn eval_abs(args: &[Value]) -> Result<Value, ExprError> {
    if args.len() != 1 {
        return Err(ExprError::InvalidArgumentCount {
            function: "abs".to_owned(),
            expected: "1".to_owned(),
            actual: args.len(),
        });
    }
    match &args[0] {
        Value::Int(n) => n
            .checked_abs()
            .map(Value::Int)
            .ok_or(ExprError::ArithmeticOverflow),
        Value::Decimal(d) => d.checked_abs().map(Value::Decimal),
        other => Err(ExprError::TypeMismatch {
            expected: "int or decimal".to_owned(),
            actual: other.type_name().to_owned(),
        }),
    }
}

fn eval_min_max(name: &str, args: &[Value], is_min: bool) -> Result<Value, ExprError> {
    if args.len() != 2 {
        return Err(ExprError::InvalidArgumentCount {
            function: name.to_owned(),
            expected: "2".to_owned(),
            actual: args.len(),
        });
    }
    let ord = compare_values(&args[0], &args[1])?;
    let pick_first = if is_min {
        ord != Ordering::Greater
    } else {
        ord != Ordering::Less
    };
    if pick_first {
        Ok(args[0].clone())
    } else {
        Ok(args[1].clone())
    }
}
