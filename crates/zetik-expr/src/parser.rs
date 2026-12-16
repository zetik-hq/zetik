//! Strict LL(1) tokenizer and recursive-descent parser for the `zetik-expr` DSL.

// Rust guideline compliant 2026-10-09

use std::str::FromStr;

use crate::ast::{BinaryOp, DEFAULT_MAX_DEPTH, ExprNode, Expression, UnaryOp};
use crate::decimal::FixedDecimal;
use crate::error::ExprError;

impl Expression {
    /// Parses a DSL string using [`DEFAULT_MAX_DEPTH`] as the nesting depth limit.
    ///
    /// # Errors
    /// Returns [`ExprError::ParseError`] on syntax errors,
    /// [`ExprError::InvalidDecimal`] on malformed decimal literals, or
    /// [`ExprError::MaxDepthExceeded`] if nesting exceeds [`DEFAULT_MAX_DEPTH`].
    pub fn parse(input: impl AsRef<str>) -> Result<Self, ExprError> {
        Self::parse_with_max_depth(input, DEFAULT_MAX_DEPTH)
    }

    /// Parses a DSL string with an explicit maximum AST nesting depth.
    ///
    /// # Errors
    /// Returns [`ExprError::ParseError`] on syntax errors,
    /// [`ExprError::InvalidDecimal`] on malformed decimal literals, or
    /// [`ExprError::MaxDepthExceeded`] if nesting exceeds `max_depth`.
    pub fn parse_with_max_depth(
        input: impl AsRef<str>,
        max_depth: usize,
    ) -> Result<Self, ExprError> {
        let tokens = tokenize(input.as_ref())?;
        let mut parser = Parser {
            tokens,
            cursor: 0,
            depth: 0,
            max_depth,
        };
        let root = parser.parse_expr()?;
        if let Some(trailing) = parser.peek() {
            return Err(ExprError::ParseError {
                message: format!("unexpected trailing token `{}`", trailing.kind.describe()),
                position: trailing.position,
            });
        }
        Ok(Self { root })
    }
}

impl FromStr for Expression {
    type Err = ExprError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Token {
    kind: TokenKind,
    position: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokenKind {
    Bool(bool),
    Int(i64),
    Decimal(FixedDecimal),
    Str(String),
    Ident(String),
    If,
    Then,
    Else,
    Plus,
    Minus,
    Star,
    Slash,
    Bang,
    EqEq,
    BangEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    AndAnd,
    OrOr,
    LParen,
    RParen,
    Comma,
}

impl TokenKind {
    fn describe(&self) -> &'static str {
        match self {
            Self::Bool(_) => "boolean literal",
            Self::Int(_) => "integer literal",
            Self::Decimal(_) => "decimal literal",
            Self::Str(_) => "string literal",
            Self::Ident(_) => "identifier",
            Self::If => "if",
            Self::Then => "then",
            Self::Else => "else",
            Self::Plus => "+",
            Self::Minus => "-",
            Self::Star => "*",
            Self::Slash => "/",
            Self::Bang => "!",
            Self::EqEq => "==",
            Self::BangEq => "!=",
            Self::Lt => "<",
            Self::LtEq => "<=",
            Self::Gt => ">",
            Self::GtEq => ">=",
            Self::AndAnd => "&&",
            Self::OrOr => "||",
            Self::LParen => "(",
            Self::RParen => ")",
            Self::Comma => ",",
        }
    }
}

fn tokenize(input: &str) -> Result<Vec<Token>, ExprError> {
    let bytes = input.as_bytes();
    let mut pos = 0;
    let mut tokens = Vec::new();

    while pos < bytes.len() {
        let byte = bytes[pos];
        if byte.is_ascii_whitespace() {
            pos += 1;
            continue;
        }

        let start = pos;
        let (kind, next_pos) = match byte {
            b'"' => {
                let (text, next) = lex_string(input, start)?;
                (TokenKind::Str(text), next)
            }
            b'0'..=b'9' => lex_number(input, start)?,
            b'A'..=b'Z' | b'a'..=b'z' | b'_' => lex_ident(input, start),
            _ => lex_symbol(input, start)?,
        };
        tokens.push(Token {
            kind,
            position: start,
        });
        pos = next_pos;
    }

    Ok(tokens)
}

fn lex_ident(input: &str, start: usize) -> (TokenKind, usize) {
    let bytes = input.as_bytes();
    let mut end = start + 1;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    let word = &input[start..end];
    let kind = match word {
        "if" => TokenKind::If,
        "then" => TokenKind::Then,
        "else" => TokenKind::Else,
        "true" => TokenKind::Bool(true),
        "false" => TokenKind::Bool(false),
        _ => TokenKind::Ident(word.to_owned()),
    };
    (kind, end)
}

fn lex_symbol(input: &str, start: usize) -> Result<(TokenKind, usize), ExprError> {
    let bytes = input.as_bytes();
    let next = bytes.get(start + 1).copied();
    match (bytes[start], next) {
        (b'+', _) => Ok((TokenKind::Plus, start + 1)),
        (b'-', _) => Ok((TokenKind::Minus, start + 1)),
        (b'*', _) => Ok((TokenKind::Star, start + 1)),
        (b'/', _) => Ok((TokenKind::Slash, start + 1)),
        (b'(', _) => Ok((TokenKind::LParen, start + 1)),
        (b')', _) => Ok((TokenKind::RParen, start + 1)),
        (b',', _) => Ok((TokenKind::Comma, start + 1)),
        (b'!', Some(b'=')) => Ok((TokenKind::BangEq, start + 2)),
        (b'!', _) => Ok((TokenKind::Bang, start + 1)),
        (b'=', Some(b'=')) => Ok((TokenKind::EqEq, start + 2)),
        (b'=', _) => Err(ExprError::ParseError {
            message: "unexpected `=`; use `==` for equality".to_owned(),
            position: start,
        }),
        (b'<', Some(b'=')) => Ok((TokenKind::LtEq, start + 2)),
        (b'<', _) => Ok((TokenKind::Lt, start + 1)),
        (b'>', Some(b'=')) => Ok((TokenKind::GtEq, start + 2)),
        (b'>', _) => Ok((TokenKind::Gt, start + 1)),
        (b'&', Some(b'&')) => Ok((TokenKind::AndAnd, start + 2)),
        (b'&', _) => Err(ExprError::ParseError {
            message: "unexpected `&`; use `&&` for logical AND".to_owned(),
            position: start,
        }),
        (b'|', Some(b'|')) => Ok((TokenKind::OrOr, start + 2)),
        (b'|', _) => Err(ExprError::ParseError {
            message: "unexpected `|`; use `||` for logical OR".to_owned(),
            position: start,
        }),
        _ => Err(ExprError::ParseError {
            message: format!(
                "unexpected character `{}`",
                input[start..].chars().next().unwrap_or('?')
            ),
            position: start,
        }),
    }
}

fn lex_string(input: &str, start: usize) -> Result<(String, usize), ExprError> {
    let mut out = String::new();
    let mut chars = input[start + 1..].char_indices();

    while let Some((offset, ch)) = chars.next() {
        match ch {
            '"' => {
                return Ok((out, start + 1 + offset + 1));
            }
            '\\' => {
                let Some((_, escaped)) = chars.next() else {
                    return Err(ExprError::ParseError {
                        message: "unterminated escape sequence in string literal".to_owned(),
                        position: start + 1 + offset,
                    });
                };
                match escaped {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => {
                        return Err(ExprError::ParseError {
                            message: format!("unsupported escape sequence `\\{other}`"),
                            position: start + 1 + offset,
                        });
                    }
                }
            }
            other => out.push(other),
        }
    }

    Err(ExprError::ParseError {
        message: "unterminated string literal".to_owned(),
        position: start,
    })
}

fn lex_number(input: &str, start: usize) -> Result<(TokenKind, usize), ExprError> {
    let bytes = input.as_bytes();
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }

    if bytes.get(end) == Some(&b'.') {
        end += 1;
        let frac_start = end;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end == frac_start {
            return Err(ExprError::ParseError {
                message: "expected digits after decimal point".to_owned(),
                position: end,
            });
        }
        let dec = FixedDecimal::parse(&input[start..end])?;
        Ok((TokenKind::Decimal(dec), end))
    } else {
        let int_val = input[start..end]
            .parse::<i64>()
            .map_err(|_| ExprError::ParseError {
                message: format!("integer literal out of range: `{}`", &input[start..end]),
                position: start,
            })?;
        Ok((TokenKind::Int(int_val), end))
    }
}

struct Parser {
    tokens: Vec<Token>,
    cursor: usize,
    depth: usize,
    max_depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.cursor)
    }

    fn current_pos(&self) -> usize {
        self.peek()
            .map(|t| t.position)
            .or_else(|| self.tokens.last().map(|t| t.position + 1))
            .unwrap_or(0)
    }

    fn advance(&mut self) -> Option<Token> {
        if self.cursor < self.tokens.len() {
            let tok = self.tokens[self.cursor].clone();
            self.cursor += 1;
            Some(tok)
        } else {
            None
        }
    }

    fn enter_depth(&mut self) -> Result<(), ExprError> {
        self.depth += 1;
        if self.depth > self.max_depth {
            return Err(ExprError::MaxDepthExceeded {
                max_depth: self.max_depth,
            });
        }
        Ok(())
    }

    fn leave_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn parse_expr(&mut self) -> Result<ExprNode, ExprError> {
        self.enter_depth()?;
        let result = self.parse_conditional();
        self.leave_depth();
        result
    }

    fn parse_conditional(&mut self) -> Result<ExprNode, ExprError> {
        if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::If)) {
            self.advance();
            let condition = self.parse_expr()?;
            self.expect_token(
                &TokenKind::Then,
                "expected `then` in conditional expression",
            )?;
            let then_branch = self.parse_expr()?;
            self.expect_token(
                &TokenKind::Else,
                "expected `else` in conditional expression",
            )?;
            let else_branch = self.parse_expr()?;
            return Ok(ExprNode::If {
                condition: Box::new(condition),
                then_branch: Box::new(then_branch),
                else_branch: Box::new(else_branch),
            });
        }
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<ExprNode, ExprError> {
        let mut node = self.parse_and()?;
        let mut chain_depth = 0_usize;
        while matches!(self.peek().map(|t| &t.kind), Some(TokenKind::OrOr)) {
            chain_depth += 1;
            if self.depth + chain_depth > self.max_depth {
                return Err(ExprError::MaxDepthExceeded {
                    max_depth: self.max_depth,
                });
            }
            self.advance();
            let right = self.parse_and()?;
            node = ExprNode::Binary {
                op: BinaryOp::Or,
                left: Box::new(node),
                right: Box::new(right),
            };
        }
        Ok(node)
    }

    fn parse_and(&mut self) -> Result<ExprNode, ExprError> {
        let mut node = self.parse_equality()?;
        let mut chain_depth = 0_usize;
        while matches!(self.peek().map(|t| &t.kind), Some(TokenKind::AndAnd)) {
            chain_depth += 1;
            if self.depth + chain_depth > self.max_depth {
                return Err(ExprError::MaxDepthExceeded {
                    max_depth: self.max_depth,
                });
            }
            self.advance();
            let right = self.parse_equality()?;
            node = ExprNode::Binary {
                op: BinaryOp::And,
                left: Box::new(node),
                right: Box::new(right),
            };
        }
        Ok(node)
    }

    fn parse_equality(&mut self) -> Result<ExprNode, ExprError> {
        let mut node = self.parse_comparison()?;
        let mut chain_depth = 0_usize;
        loop {
            let op = match self.peek().map(|t| &t.kind) {
                Some(TokenKind::EqEq) => BinaryOp::Eq,
                Some(TokenKind::BangEq) => BinaryOp::Ne,
                _ => break,
            };
            chain_depth += 1;
            if self.depth + chain_depth > self.max_depth {
                return Err(ExprError::MaxDepthExceeded {
                    max_depth: self.max_depth,
                });
            }
            self.advance();
            let right = self.parse_comparison()?;
            node = ExprNode::Binary {
                op,
                left: Box::new(node),
                right: Box::new(right),
            };
        }
        Ok(node)
    }

    fn parse_comparison(&mut self) -> Result<ExprNode, ExprError> {
        let mut node = self.parse_additive()?;
        let mut chain_depth = 0_usize;
        loop {
            let op = match self.peek().map(|t| &t.kind) {
                Some(TokenKind::Lt) => BinaryOp::Lt,
                Some(TokenKind::LtEq) => BinaryOp::Le,
                Some(TokenKind::Gt) => BinaryOp::Gt,
                Some(TokenKind::GtEq) => BinaryOp::Ge,
                _ => break,
            };
            chain_depth += 1;
            if self.depth + chain_depth > self.max_depth {
                return Err(ExprError::MaxDepthExceeded {
                    max_depth: self.max_depth,
                });
            }
            self.advance();
            let right = self.parse_additive()?;
            node = ExprNode::Binary {
                op,
                left: Box::new(node),
                right: Box::new(right),
            };
        }
        Ok(node)
    }

    fn parse_additive(&mut self) -> Result<ExprNode, ExprError> {
        let mut node = self.parse_multiplicative()?;
        let mut chain_depth = 0_usize;
        loop {
            let op = match self.peek().map(|t| &t.kind) {
                Some(TokenKind::Plus) => BinaryOp::Add,
                Some(TokenKind::Minus) => BinaryOp::Sub,
                _ => break,
            };
            chain_depth += 1;
            if self.depth + chain_depth > self.max_depth {
                return Err(ExprError::MaxDepthExceeded {
                    max_depth: self.max_depth,
                });
            }
            self.advance();
            let right = self.parse_multiplicative()?;
            node = ExprNode::Binary {
                op,
                left: Box::new(node),
                right: Box::new(right),
            };
        }
        Ok(node)
    }

    fn parse_multiplicative(&mut self) -> Result<ExprNode, ExprError> {
        let mut node = self.parse_unary()?;
        let mut chain_depth = 0_usize;
        loop {
            let op = match self.peek().map(|t| &t.kind) {
                Some(TokenKind::Star) => BinaryOp::Mul,
                Some(TokenKind::Slash) => BinaryOp::Div,
                _ => break,
            };
            chain_depth += 1;
            if self.depth + chain_depth > self.max_depth {
                return Err(ExprError::MaxDepthExceeded {
                    max_depth: self.max_depth,
                });
            }
            self.advance();
            let right = self.parse_unary()?;
            node = ExprNode::Binary {
                op,
                left: Box::new(node),
                right: Box::new(right),
            };
        }
        Ok(node)
    }

    fn parse_unary(&mut self) -> Result<ExprNode, ExprError> {
        let op = match self.peek().map(|t| &t.kind) {
            Some(TokenKind::Minus) => Some(UnaryOp::Neg),
            Some(TokenKind::Bang) => Some(UnaryOp::Not),
            _ => None,
        };
        if let Some(op) = op {
            self.advance();
            self.enter_depth()?;
            let operand = self.parse_unary();
            self.leave_depth();
            return Ok(ExprNode::Unary {
                op,
                operand: Box::new(operand?),
            });
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<ExprNode, ExprError> {
        let Some(token) = self.advance() else {
            return Err(ExprError::ParseError {
                message: "unexpected end of input".to_owned(),
                position: self.current_pos(),
            });
        };

        match token.kind {
            TokenKind::Bool(b) => Ok(ExprNode::Bool(b)),
            TokenKind::Int(n) => Ok(ExprNode::Int(n)),
            TokenKind::Decimal(d) => Ok(ExprNode::Decimal(d)),
            TokenKind::Str(s) => Ok(ExprNode::Str(s)),
            TokenKind::Ident(name) => {
                if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::LParen)) {
                    self.advance();
                    let mut args = Vec::new();
                    if !matches!(self.peek().map(|t| &t.kind), Some(TokenKind::RParen)) {
                        loop {
                            args.push(self.parse_expr()?);
                            if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Comma)) {
                                self.advance();
                            } else {
                                break;
                            }
                        }
                    }
                    self.expect_token(&TokenKind::RParen, "expected `)` after function arguments")?;
                    Ok(ExprNode::Call { name, args })
                } else {
                    Ok(ExprNode::Var(name))
                }
            }
            TokenKind::LParen => {
                let inner = self.parse_expr()?;
                self.expect_token(&TokenKind::RParen, "expected closing `)`")?;
                Ok(inner)
            }
            other => Err(ExprError::ParseError {
                message: format!("unexpected token `{}`", other.describe()),
                position: token.position,
            }),
        }
    }

    fn expect_token(&mut self, expected: &TokenKind, message: &str) -> Result<(), ExprError> {
        match self.peek() {
            Some(tok) if &tok.kind == expected => {
                self.advance();
                Ok(())
            }
            Some(tok) => Err(ExprError::ParseError {
                message: format!("{message}, found `{}`", tok.kind.describe()),
                position: tok.position,
            }),
            None => Err(ExprError::ParseError {
                message: message.to_owned(),
                position: self.current_pos(),
            }),
        }
    }
}
