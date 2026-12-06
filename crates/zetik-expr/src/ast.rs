//! Bounded abstract syntax tree and canonical DSL formatter for `zetik-expr`.

// Rust guideline compliant 2026-10-09

use std::fmt::{self, Write as _};

use crate::decimal::FixedDecimal;

/// Default maximum AST nesting depth permitted by [`Expression::parse`].
///
/// Chosen as `32` to comfortably accommodate industrial expiry, pricing, and
/// conditional label formulas while preventing stack exhaustion on untrusted inputs.
pub const DEFAULT_MAX_DEPTH: usize = 32;

/// Parsed, immutable expression in the `zetik-expr` sandboxed DSL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expression {
    pub(crate) root: ExprNode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExprNode {
    Bool(bool),
    Int(i64),
    Decimal(FixedDecimal),
    Str(String),
    Var(String),
    Unary {
        op: UnaryOp,
        operand: Box<Self>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Self>,
        right: Box<Self>,
    },
    If {
        condition: Box<Self>,
        then_branch: Box<Self>,
        else_branch: Box<Self>,
    },
    Call {
        name: String,
        args: Vec<Self>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnaryOp {
    Neg,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinaryOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
}

impl Expression {
    /// Formats this expression into its canonical, deterministic DSL string.
    ///
    /// Whitespace and redundant parentheses are normalized so semantically
    /// identical expressions with cosmetic formatting differences produce
    /// identical canonical strings.
    #[must_use]
    pub fn to_canonical_dsl(&self) -> String {
        let mut out = String::new();
        format_node(&self.root, &mut out);
        out
    }
}

impl fmt::Display for Expression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_canonical_dsl())
    }
}

const fn precedence(node: &ExprNode) -> u8 {
    match node {
        ExprNode::If { .. } => 0,
        ExprNode::Binary { op, .. } => op_precedence(*op),
        ExprNode::Unary { .. } => 7,
        ExprNode::Bool(_)
        | ExprNode::Int(_)
        | ExprNode::Decimal(_)
        | ExprNode::Str(_)
        | ExprNode::Var(_)
        | ExprNode::Call { .. } => 8,
    }
}

const fn op_precedence(op: BinaryOp) -> u8 {
    match op {
        BinaryOp::Or => 1,
        BinaryOp::And => 2,
        BinaryOp::Eq | BinaryOp::Ne => 3,
        BinaryOp::Lt | BinaryOp::Le | BinaryOp::Gt | BinaryOp::Ge => 4,
        BinaryOp::Add | BinaryOp::Sub => 5,
        BinaryOp::Mul | BinaryOp::Div => 6,
    }
}

const fn binary_op_str(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Or => "||",
        BinaryOp::And => "&&",
        BinaryOp::Eq => "==",
        BinaryOp::Ne => "!=",
        BinaryOp::Lt => "<",
        BinaryOp::Le => "<=",
        BinaryOp::Gt => ">",
        BinaryOp::Ge => ">=",
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
    }
}

fn format_node(node: &ExprNode, out: &mut String) {
    match node {
        ExprNode::Bool(b) => {
            out.push_str(if *b { "true" } else { "false" });
        }
        ExprNode::Int(n) => {
            let _ = write!(out, "{n}");
        }
        ExprNode::Decimal(d) => {
            let _ = write!(out, "{d}");
        }
        ExprNode::Str(s) => {
            format_escaped_string(s, out);
        }
        ExprNode::Var(name) => {
            out.push_str(name);
        }
        ExprNode::Unary { op, operand } => {
            let symbol = match op {
                UnaryOp::Neg => '-',
                UnaryOp::Not => '!',
            };
            out.push(symbol);
            let needs_parens = precedence(operand) < 7
                || matches!(
                    (op, operand.as_ref()),
                    (
                        UnaryOp::Neg,
                        ExprNode::Unary {
                            op: UnaryOp::Neg,
                            ..
                        }
                    )
                );
            if needs_parens {
                out.push('(');
                format_node(operand, out);
                out.push(')');
            } else {
                format_node(operand, out);
            }
        }
        ExprNode::Binary { op, left, right } => {
            let prec = op_precedence(*op);
            if precedence(left) < prec {
                out.push('(');
                format_node(left, out);
                out.push(')');
            } else {
                format_node(left, out);
            }
            out.push(' ');
            out.push_str(binary_op_str(*op));
            out.push(' ');
            if precedence(right) <= prec {
                out.push('(');
                format_node(right, out);
                out.push(')');
            } else {
                format_node(right, out);
            }
        }
        ExprNode::If {
            condition,
            then_branch,
            else_branch,
        } => {
            out.push_str("if ");
            format_node(condition, out);
            out.push_str(" then ");
            format_node(then_branch, out);
            out.push_str(" else ");
            format_node(else_branch, out);
        }
        ExprNode::Call { name, args } => {
            out.push_str(name);
            out.push('(');
            for (index, arg) in args.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                format_node(arg, out);
            }
            out.push(')');
        }
    }
}

fn format_escaped_string(value: &str, out: &mut String) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
}
