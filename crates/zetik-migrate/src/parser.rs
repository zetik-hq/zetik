//! Legacy ZPL parser: printer bytes in, positioned commands out.
//!
//! The parser never fails. It splits a byte stream on the ZPL command prefixes (`^` for
//! format commands, `~` for control commands), records where each command starts, and tags
//! each one with its [`SupportLevel`] from the support matrix. Commands outside the matrix
//! are kept in the stream so later stages can report them instead of dropping them.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};

use crate::language::LegacyLanguage;

/// Format command prefix byte.
const CARET: u8 = b'^';
/// Control command prefix byte.
const TILDE: u8 = b'~';

/// How the import pipeline treats one legacy command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportLevel {
    /// The command is interpreted and can become native IR.
    Native,
    /// The command has no effect on the printed dots and is dropped without a report entry.
    Ignored,
    /// The command is outside the support matrix; it is skipped and reported.
    Unsupported,
}

/// One legacy command with its position in the source bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyCommand {
    /// Byte offset of the command prefix (`^` or `~`) in the source.
    pub offset: usize,
    /// One-based source line of the command prefix.
    pub line: u32,
    /// Upper-case command name including its prefix, such as `^FO` or `~HS`.
    pub name: String,
    /// Raw parameter text up to the next command, without line breaks.
    pub params: String,
    /// Support level of the command name in the support matrix.
    pub support: SupportLevel,
}

/// Ordered commands parsed from one legacy byte stream.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LegacyStream {
    /// Language the commands were parsed as.
    #[serde(default)]
    pub language: LegacyLanguage,
    /// Commands in source order.
    pub commands: Vec<LegacyCommand>,
}

impl LegacyStream {
    /// Iterates over the commands that fall outside the support matrix.
    pub fn unsupported(&self) -> impl Iterator<Item = &LegacyCommand> {
        self.commands
            .iter()
            .filter(|c| c.support == SupportLevel::Unsupported)
    }
}

/// Returns the support level of an upper-case command name such as `^GB`.
///
/// The native set covers label framing and size (`^XA`, `^XZ`, `^PW`, `^LL`, `^LH`), fields
/// (`^FO`, `^FD`, `^FS`, `^FR`), scalable text (`^A`, `^CF`), boxes and lines (`^GB`) and
/// Code 128 (`^BY`, `^BC`). Comments, print quantity and the character set selection
/// (`^FX`, `^PQ`, `^CI`) never change the printed dots of the supported subset and are
/// ignored. Every other name is unsupported.
#[must_use]
pub fn support_level(name: &str) -> SupportLevel {
    match name {
        "^XA" | "^XZ" | "^PW" | "^LL" | "^LH" | "^FO" | "^FD" | "^FS" | "^FR" | "^A" | "^CF"
        | "^GB" | "^BY" | "^BC" => SupportLevel::Native,
        "^FX" | "^PQ" | "^CI" => SupportLevel::Ignored,
        _ => SupportLevel::Unsupported,
    }
}

/// Parses legacy ZPL bytes into positioned commands.
///
/// Bytes before the first command prefix are not part of any command and are dropped.
/// Parameter bytes that are not valid UTF-8 are replaced with U+FFFD. Line breaks are
/// removed from parameters; surrounding blanks are trimmed except in field data (`^FD`),
/// where they print.
///
/// # Examples
///
/// ```
/// use zetik_migrate::parse_zpl;
///
/// let stream = parse_zpl(b"^XA^FO10,20^GB100,4,4^FS^XZ");
/// assert_eq!(stream.commands[1].name, "^FO");
/// assert_eq!(stream.commands[1].params, "10,20");
/// assert_eq!(stream.commands[1].offset, 3);
/// ```
#[must_use]
pub fn parse_zpl(bytes: &[u8]) -> LegacyStream {
    let mut commands = Vec::new();
    let mut line = 1_u32;
    let mut scanned = 0_usize;
    let mut idx = 0_usize;

    while idx < bytes.len() {
        if !is_prefix(bytes[idx]) {
            idx += 1;
            continue;
        }
        line = line.saturating_add(count_line_feeds(&bytes[scanned..idx]));
        scanned = idx;

        let name_end = name_end(bytes, idx);
        let params_end = bytes[name_end..]
            .iter()
            .position(|b| is_prefix(*b))
            .map_or(bytes.len(), |rel| name_end + rel);

        let name = String::from_utf8_lossy(&bytes[idx..name_end]).to_ascii_uppercase();
        let raw = String::from_utf8_lossy(&bytes[name_end..params_end]);
        let unbroken: String = raw.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
        let params = if name == "^FD" {
            unbroken
        } else {
            unbroken.trim().to_owned()
        };
        let support = support_level(&name);
        commands.push(LegacyCommand {
            offset: idx,
            line,
            name,
            params,
            support,
        });
        idx = params_end;
    }

    LegacyStream {
        language: LegacyLanguage::Zpl,
        commands,
    }
}

const fn is_prefix(byte: u8) -> bool {
    byte == CARET || byte == TILDE
}

/// Returns the exclusive end of the command name that starts at `start`.
///
/// Names are the prefix plus two characters, except the font command `^A`, whose second
/// character is a font designator and belongs to the parameters (`^A@` is a distinct name).
fn name_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start + 1;
    while end < bytes.len() && end < start + 3 && !is_prefix(bytes[end]) {
        end += 1;
    }
    let is_font = bytes[start] == CARET
        && bytes
            .get(start + 1)
            .is_some_and(|b| b.eq_ignore_ascii_case(&b'A'))
        && bytes.get(start + 2).is_none_or(|b| *b != b'@');
    if is_font { start + 2 } else { end }
}

fn count_line_feeds(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |count: u32, byte| {
        count.saturating_add(u32::from(*byte == b'\n'))
    })
}
