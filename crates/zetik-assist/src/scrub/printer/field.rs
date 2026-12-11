//! Field-data codec: decodes printer escapes, scrubs the logical text, re-encodes it.

// Rust guideline compliant 2026-12-11

use crate::scrub::{class, variables};

/// GS1 `FNC1` as it appears in the logical text of a field.
pub(super) const FNC1: char = '\u{1d}';

/// Encoding of a decoded character, used to write its replacement back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Latin1,
}

/// How a logical character was written in the stream.
#[derive(Debug, Clone)]
enum Origin {
    /// Plain bytes.
    Literal(Encoding),
    /// Hexadecimal escapes such as ZPL `^FH` `_41`, one per byte.
    Hex(u8, Encoding),
    /// Three-digit decimal escape after `prefix`, such as `~d065`.
    Decimal(Vec<u8>),
    /// Control token kept verbatim, such as `>8` for `FNC1`.
    Token(Vec<u8>),
}

#[derive(Debug, Clone, Copy)]
enum ByteOrigin {
    Literal,
    Hex(u8),
}

#[derive(Debug, Clone)]
enum Piece {
    Opaque(Vec<u8>),
    Char(char, Origin),
}

/// Collects one field's bytes and control tokens, then scrubs them as a whole.
#[derive(Debug, Default)]
pub(super) struct FieldBuilder {
    pieces: Vec<Piece>,
    pending: Vec<(u8, ByteOrigin)>,
}

impl FieldBuilder {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Adds one plain byte.
    pub(super) fn literal(&mut self, byte: u8) {
        self.pending.push((byte, ByteOrigin::Literal));
    }

    /// Adds one byte written as `escape` followed by two hex digits.
    pub(super) fn hex(&mut self, escape: u8, byte: u8) {
        self.pending.push((byte, ByteOrigin::Hex(escape)));
    }

    /// Adds a control token that stands for the logical character `ch`.
    pub(super) fn token(&mut self, ch: char, raw: &[u8]) {
        self.flush();
        self.pieces
            .push(Piece::Char(ch, Origin::Token(raw.to_vec())));
    }

    /// Adds a decimal escape `prefix` + `NNN` that stands for `byte`.
    pub(super) fn decimal(&mut self, prefix: &[u8], byte: u8) {
        self.flush();
        self.pieces.push(Piece::Char(
            char::from(byte),
            Origin::Decimal(prefix.to_vec()),
        ));
    }

    /// Adds bytes that carry no field data, such as a code-set switch.
    pub(super) fn opaque(&mut self, raw: &[u8]) {
        self.flush();
        self.pieces.push(Piece::Opaque(raw.to_vec()));
    }

    /// Decodes pending bytes as UTF-8, or as Latin-1 when they are not valid UTF-8.
    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let bytes: Vec<u8> = self.pending.iter().map(|(byte, _)| *byte).collect();
        match std::str::from_utf8(&bytes) {
            Ok(text) => {
                for (idx, ch) in text.char_indices() {
                    let origin = origin_for(self.pending[idx].1, Encoding::Utf8);
                    self.pieces.push(Piece::Char(ch, origin));
                }
            }
            Err(_) => {
                for (byte, byte_origin) in &self.pending {
                    let origin = origin_for(*byte_origin, Encoding::Latin1);
                    self.pieces.push(Piece::Char(char::from(*byte), origin));
                }
            }
        }
        self.pending.clear();
    }

    /// Scrubs the logical text and writes it back with the original escapes and tokens.
    pub(super) fn finish(mut self) -> Vec<u8> {
        self.flush();
        let logical: String = self
            .pieces
            .iter()
            .filter_map(|piece| match piece {
                Piece::Char(ch, _) => Some(*ch),
                Piece::Opaque(_) => None,
            })
            .collect();
        let scrubbed = variables::scrub_unhinted_string(&logical);
        let mut replacements: Vec<char> = scrubbed.chars().collect();
        if replacements.len() != logical.chars().count() {
            // Every scrub rule keeps the character count; stay safe if one ever does not.
            replacements = logical.chars().map(class::map_char).collect();
        }

        let mut out = Vec::new();
        let mut next = replacements.into_iter();
        for piece in self.pieces {
            match piece {
                Piece::Opaque(raw) => out.extend_from_slice(&raw),
                Piece::Char(original, origin) => {
                    let ch = next.next().unwrap_or(original);
                    write_char(&mut out, ch, &origin);
                }
            }
        }
        out
    }
}

fn origin_for(byte_origin: ByteOrigin, encoding: Encoding) -> Origin {
    match byte_origin {
        ByteOrigin::Literal => Origin::Literal(encoding),
        ByteOrigin::Hex(escape) => Origin::Hex(escape, encoding),
    }
}

fn encode(ch: char, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => ch.to_string().into_bytes(),
        Encoding::Latin1 => vec![u8::try_from(u32::from(ch)).unwrap_or(b'x')],
    }
}

fn write_char(out: &mut Vec<u8>, ch: char, origin: &Origin) {
    match origin {
        Origin::Literal(encoding) => out.extend_from_slice(&encode(ch, *encoding)),
        Origin::Hex(escape, encoding) => {
            for byte in encode(ch, *encoding) {
                out.push(*escape);
                out.extend_from_slice(format!("{byte:02X}").as_bytes());
            }
        }
        Origin::Decimal(prefix) => {
            let byte = u8::try_from(u32::from(ch)).unwrap_or(b'x');
            out.extend_from_slice(prefix);
            out.extend_from_slice(format!("{byte:03}").as_bytes());
        }
        Origin::Token(raw) => out.extend_from_slice(raw),
    }
}

/// Parses two ASCII hex digits.
pub(super) fn parse_hex_pair(pair: Option<&[u8]>) -> Option<u8> {
    let pair = std::str::from_utf8(pair?).ok()?;
    if pair.len() != 2 || !pair.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u8::from_str_radix(pair, 16).ok()
}

/// Parses three ASCII decimal digits into a byte value.
pub(super) fn parse_decimal_triplet(digits: Option<&[u8]>) -> Option<u8> {
    let digits = digits?;
    if digits.len() != 3 || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse::<u8>().ok()
}
