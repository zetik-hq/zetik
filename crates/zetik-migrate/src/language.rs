//! Legacy printer languages and detection of the language of a byte stream.
//!
//! A `.prn` spool capture carries no language in its name, so the import reads the
//! content: a ZPL II stream starts a label format with `^XA`, a TSPL stream is made of
//! lines that begin with a TSPL command word. The earliest of these markers decides.

// Rust guideline compliant 2026-10-09

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::parser::{LegacyStream, SupportLevel, parse_zpl};
use crate::tspl::{parse_tspl, tspl_support_level};

/// ZPL II command that opens a label format.
const ZPL_FORMAT_START: &[u8] = b"^XA";

/// Legacy printer language of a stream to import.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum LegacyLanguage {
    /// Zebra ZPL II.
    #[default]
    Zpl,
    /// TSC TSPL and TSPL2.
    Tspl,
}

impl fmt::Display for LegacyLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Zpl => "ZPL II",
            Self::Tspl => "TSPL",
        })
    }
}

/// Detects the legacy language of a byte stream from its content.
///
/// The stream is ZPL II when `^XA` comes before any TSPL command line, and TSPL when a
/// line that begins with a known TSPL command word (such as `SIZE` or `CLS`) comes first.
/// Returns `None` when the stream holds neither marker.
///
/// # Examples
///
/// ```
/// use zetik_migrate::{LegacyLanguage, detect_language};
///
/// assert_eq!(detect_language(b"^XA^FO10,10^GB20,20,20^FS^XZ"), Some(LegacyLanguage::Zpl));
/// assert_eq!(detect_language(b"SIZE 50 mm,30 mm\r\nCLS\r\n"), Some(LegacyLanguage::Tspl));
/// assert_eq!(detect_language(b"hello"), None);
/// ```
#[must_use]
pub fn detect_language(bytes: &[u8]) -> Option<LegacyLanguage> {
    let zpl_at = bytes
        .windows(ZPL_FORMAT_START.len())
        .position(|window| window.eq_ignore_ascii_case(ZPL_FORMAT_START));
    let tspl_at = first_tspl_line(bytes);
    match (zpl_at, tspl_at) {
        (Some(zpl), Some(tspl)) if tspl < zpl => Some(LegacyLanguage::Tspl),
        (Some(_), _) => Some(LegacyLanguage::Zpl),
        (None, Some(_)) => Some(LegacyLanguage::Tspl),
        (None, None) => None,
    }
}

/// Parses legacy bytes with the parser of `language`.
///
/// # Examples
///
/// ```
/// use zetik_migrate::{LegacyLanguage, parse_legacy};
///
/// let stream = parse_legacy(b"CLS\r\nBAR 5,4,10,6\r\n", LegacyLanguage::Tspl);
/// assert_eq!(stream.commands[1].name, "BAR");
/// ```
#[must_use]
pub fn parse_legacy(bytes: &[u8], language: LegacyLanguage) -> LegacyStream {
    match language {
        LegacyLanguage::Zpl => parse_zpl(bytes),
        LegacyLanguage::Tspl => parse_tspl(bytes),
    }
}

/// Returns the offset of the first line that begins with a known TSPL command word.
fn first_tspl_line(bytes: &[u8]) -> Option<usize> {
    let mut start = 0_usize;
    for line in bytes.split(|byte| *byte == b'\n') {
        let blanks = line
            .iter()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count();
        let word_len = line[blanks..]
            .iter()
            .take_while(|byte| byte.is_ascii_alphabetic())
            .count();
        let word = &line[blanks..blanks + word_len];
        let ends_cleanly = line
            .get(blanks + word_len)
            .is_none_or(|byte| matches!(byte, b' ' | b'\t' | b'\r'));
        if ends_cleanly && !word.is_empty() {
            let name = String::from_utf8_lossy(word).to_ascii_uppercase();
            if tspl_support_level(&name) != SupportLevel::Unsupported {
                return Some(start + blanks);
            }
        }
        start += line.len() + 1;
    }
    None
}
