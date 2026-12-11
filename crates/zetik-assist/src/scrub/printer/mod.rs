//! Printer stream scrubbing for ZPL II, TSPL, and unknown protocols.
//!
//! Commands, coordinates, and barcode control codes are kept so the stream still
//! prints the same layout; field data, comments, and bitmaps are scrubbed.

// Rust guideline compliant 2026-12-11

mod field;
mod tspl;
mod zpl;

use crate::scrub::class;

/// First-line keywords that identify a TSPL stream.
const TSPL_KEYWORDS: &[&str] = &[
    "BAR",
    "BARCODE",
    "BITMAP",
    "BLINE",
    "BLOCK",
    "BOX",
    "CLS",
    "CODEPAGE",
    "CUT",
    "DENSITY",
    "DIRECTION",
    "DMATRIX",
    "DOWNLOAD",
    "EOP",
    "FORMFEED",
    "GAP",
    "HOME",
    "KILL",
    "LIMITFEED",
    "OFFSET",
    "PRINT",
    "PUTBMP",
    "PUTPCX",
    "QRCODE",
    "REFERENCE",
    "RUN",
    "SET",
    "SHIFT",
    "SIZE",
    "SOUND",
    "SPEED",
    "TEXT",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Protocol {
    Zpl,
    Tspl,
    Unknown,
}

/// Scrubs a raw printer stream, picking the parser from its content.
pub(crate) fn scrub_stream(input: &[u8]) -> Vec<u8> {
    match detect(input) {
        Protocol::Zpl => zpl::scrub(input),
        Protocol::Tspl => tspl::scrub(input),
        Protocol::Unknown => map_bytes(input),
    }
}

fn detect(input: &[u8]) -> Protocol {
    if input
        .windows(3)
        .any(|window| window.eq_ignore_ascii_case(b"^XA"))
    {
        return Protocol::Zpl;
    }
    let first_line = input
        .split(|&byte| byte == b'\n')
        .find(|line| line.iter().any(|byte| !byte.is_ascii_whitespace()))
        .unwrap_or_default();
    if TSPL_KEYWORDS.contains(&tspl::keyword(first_line).as_str()) {
        return Protocol::Tspl;
    }
    Protocol::Unknown
}

/// Class-maps bytes without parsing: ASCII letters and digits map, other bytes above
/// `0x7F` become `x`, and control bytes and punctuation are kept.
pub(super) fn map_bytes(input: &[u8]) -> Vec<u8> {
    input
        .iter()
        .map(|&byte| {
            if byte.is_ascii_uppercase() {
                b'X'
            } else if byte.is_ascii_lowercase() || !byte.is_ascii() {
                b'x'
            } else if byte.is_ascii_digit() {
                b'9'
            } else {
                byte
            }
        })
        .collect()
}

/// Class-maps a text parameter, as UTF-8 when it decodes and byte by byte otherwise.
pub(super) fn map_text(input: &[u8]) -> Vec<u8> {
    match std::str::from_utf8(input) {
        Ok(text) => class::map_str(text).into_bytes(),
        Err(_) => map_bytes(input),
    }
}

/// Parses an ASCII decimal parameter, ignoring surrounding spaces.
pub(super) fn parse_usize(raw: &[u8]) -> Option<usize> {
    std::str::from_utf8(raw).ok()?.trim().parse().ok()
}
