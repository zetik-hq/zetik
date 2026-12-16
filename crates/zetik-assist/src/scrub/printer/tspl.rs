//! TSPL stream scrubbing: quoted content is scrubbed, bitmaps are blanked.

// Rust guideline compliant 2026-12-11

use super::field::{FNC1, FieldBuilder, parse_decimal_triplet};
use super::parse_usize;

/// TSPL escape for a double quote inside a string.
const ESCAPED_QUOTE: &[u8] = b"\\[\"]";
/// Blank `BITMAP` byte: TSPL draws a dot for every cleared bit.
const BLANK_BITMAP_BYTE: u8 = 0xFF;
/// Commands whose quoted strings name stored files, not label content.
const FILE_COMMANDS: &[&str] = &["DOWNLOAD", "KILL", "MOVE", "PUTBMP", "PUTPCX", "RUN"];
/// Commands whose first quoted string is a font or symbology name.
const NAMED_FIRST_COMMANDS: &[&str] = &["BARCODE", "BLOCK", "TEXT"];

/// Returns the uppercased leading command word of a line.
pub(super) fn keyword(line: &[u8]) -> String {
    line.iter()
        .skip_while(|byte| byte.is_ascii_whitespace())
        .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_')
        .map(|byte| char::from(byte.to_ascii_uppercase()))
        .collect()
}

/// Scrubs a TSPL stream.
pub(super) fn scrub(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut pos = 0;
    while pos < input.len() {
        let line_end = input[pos..]
            .iter()
            .position(|&byte| byte == b'\n')
            .map_or(input.len(), |idx| pos + idx + 1);
        let line = &input[pos..line_end];
        let command = keyword(line);
        let binary = match command.as_str() {
            "BITMAP" => bitmap_payload(input, pos),
            "DOWNLOAD" => download_payload(input, pos),
            _ => None,
        };
        if let Some(payload) = binary {
            out.extend_from_slice(&input[pos..payload.start]);
            let end = payload.start.saturating_add(payload.len).min(input.len());
            out.resize(out.len() + (end - payload.start), payload.fill);
            pos = end;
            continue;
        }
        scrub_line(line, &command, &mut out);
        pos = line_end;
    }
    out
}

/// Binary data embedded after a command header.
struct Payload {
    start: usize,
    len: usize,
    fill: u8,
}

/// Index just past the `count`-th comma after `from`, or `None` past a newline.
fn after_commas(input: &[u8], from: usize, count: usize) -> Option<usize> {
    let mut seen = 0;
    for (idx, &byte) in input[from..].iter().enumerate() {
        match byte {
            b'\n' => return None,
            b',' => {
                seen += 1;
                if seen == count {
                    return Some(from + idx + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// `BITMAP x,y,width_bytes,height,mode,<data>`.
fn bitmap_payload(input: &[u8], line_start: usize) -> Option<Payload> {
    let start = after_commas(input, line_start, 5)?;
    let header = std::str::from_utf8(&input[line_start..start]).ok()?;
    let mut fields = header.split(',');
    let _x = fields.next()?;
    let _y = fields.next()?;
    let width = parse_usize(fields.next()?.as_bytes())?;
    let height = parse_usize(fields.next()?.as_bytes())?;
    Some(Payload {
        start,
        len: width.checked_mul(height)?,
        fill: BLANK_BITMAP_BYTE,
    })
}

/// `DOWNLOAD [n,]"name",size,<data>`; program downloads without a size return `None`.
fn download_payload(input: &[u8], line_start: usize) -> Option<Payload> {
    let open = input[line_start..].iter().position(|&byte| byte == b'"')? + line_start;
    let close = input[open + 1..].iter().position(|&byte| byte == b'"')? + open + 1;
    let after_name = input.get(close + 1..)?.strip_prefix(b",")?;
    let digits = after_name
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 || after_name.get(digits) != Some(&b',') {
        return None;
    }
    Some(Payload {
        start: close + 2 + digits + 1,
        len: parse_usize(&after_name[..digits])?,
        fill: 0,
    })
}

/// Symbology of a quoted string, which decides its control codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContentKind {
    Text,
    Code128,
    DataMatrix,
}

/// Copies a line, scrubbing every quoted string that carries label content.
fn scrub_line(line: &[u8], command: &str, out: &mut Vec<u8>) {
    let keep_first = NAMED_FIRST_COMMANDS.contains(&command);
    let keep_all = FILE_COMMANDS.contains(&command);
    let mut kind = if command == "DMATRIX" {
        ContentKind::DataMatrix
    } else {
        ContentKind::Text
    };

    let mut idx = 0;
    let mut quoted = 0_usize;
    while idx < line.len() {
        if line[idx] != b'"' {
            out.push(line[idx]);
            idx += 1;
            continue;
        }
        out.push(b'"');
        let start = idx + 1;
        let end = closing_quote(line, start);
        let content = &line[start..end];
        if keep_all || (keep_first && quoted == 0) {
            if command == "BARCODE" && quoted == 0 && contains_128(content) {
                kind = ContentKind::Code128;
            }
            out.extend_from_slice(content);
        } else {
            out.extend_from_slice(&scrub_content(content, kind));
        }
        quoted += 1;
        if end < line.len() {
            out.push(b'"');
        }
        idx = end + 1;
    }
}

fn contains_128(symbology: &[u8]) -> bool {
    symbology.windows(3).any(|window| window == b"128")
}

/// Finds the closing quote, skipping `\["]` escapes.
fn closing_quote(line: &[u8], from: usize) -> usize {
    let mut idx = from;
    while idx < line.len() {
        if line[idx..].starts_with(ESCAPED_QUOTE) {
            idx += ESCAPED_QUOTE.len();
        } else if line[idx] == b'"' {
            return idx;
        } else {
            idx += 1;
        }
    }
    line.len()
}

fn scrub_content(content: &[u8], kind: ContentKind) -> Vec<u8> {
    let mut builder = FieldBuilder::new();
    let mut idx = 0;
    while idx < content.len() {
        let rest = &content[idx..];
        if rest.starts_with(ESCAPED_QUOTE) {
            builder.token('"', ESCAPED_QUOTE);
            idx += ESCAPED_QUOTE.len();
            continue;
        }
        match kind {
            // `!102` is FNC1; other `!NNN` codes switch code sets.
            ContentKind::Code128
                if rest[0] == b'!' && parse_decimal_triplet(rest.get(1..4)).is_some() =>
            {
                if &rest[1..4] == b"102" {
                    builder.token(FNC1, &rest[..4]);
                } else {
                    builder.opaque(&rest[..4]);
                }
                idx += 4;
                continue;
            }
            ContentKind::DataMatrix if rest[0] == b'~' && rest.len() >= 2 => {
                idx += datamatrix_escape(&mut builder, rest);
                continue;
            }
            _ => {}
        }
        builder.literal(rest[0]);
        idx += 1;
    }
    builder.finish()
}

/// Handles `~1` (`FNC1`), `~~` (a tilde), and `~dNNN` (one ASCII character).
fn datamatrix_escape(builder: &mut FieldBuilder, rest: &[u8]) -> usize {
    match rest[1] {
        b'1' => {
            builder.token(FNC1, &rest[..2]);
            2
        }
        b'~' => {
            builder.token('~', &rest[..2]);
            2
        }
        b'd' | b'D' => {
            if let Some(value) = parse_decimal_triplet(rest.get(2..5)) {
                builder.decimal(&rest[..2], value);
                5
            } else {
                builder.opaque(&rest[..2]);
                2
            }
        }
        _ => {
            builder.opaque(&rest[..2]);
            2
        }
    }
}
