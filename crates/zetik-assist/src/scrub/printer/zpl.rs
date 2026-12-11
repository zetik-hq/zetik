//! ZPL II stream scrubbing with the default `^` and `~` command prefixes.

// Rust guideline compliant 2026-12-11

use super::field::{FNC1, FieldBuilder, parse_decimal_triplet, parse_hex_pair};
use super::{map_bytes, map_text, parse_usize};

/// Default `^FH` hexadecimal escape character.
const DEFAULT_HEX_ESCAPE: u8 = b'_';
/// Default `^BX` escape sequence control character.
const DEFAULT_DATAMATRIX_ESCAPE: u8 = b'~';

/// Symbology of the current field, which decides the control codes in `^FD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldKind {
    Text,
    Code128,
    DataMatrix(u8),
    Qr,
}

#[derive(Debug, Clone, Copy)]
struct FieldState {
    kind: FieldKind,
    hex_escape: Option<u8>,
}

impl FieldState {
    const fn new() -> Self {
        Self {
            kind: FieldKind::Text,
            hex_escape: None,
        }
    }
}

/// Scrubs a ZPL II stream.
pub(super) fn scrub(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let first = next_command(input, 0);
    out.extend_from_slice(&map_bytes(&input[..first]));

    let mut state = FieldState::new();
    let mut pos = first;
    while pos < input.len() {
        let Some(name) = input.get(pos + 1..pos + 3) else {
            out.extend_from_slice(&input[pos..]);
            break;
        };
        let name = name.to_ascii_uppercase();
        let params_start = pos + 3;
        let prefix = input[pos];
        out.extend_from_slice(&input[pos..params_start]);

        pos = match (prefix, name.as_slice()) {
            (b'^', b"FD" | b"FV") => {
                let end = next_caret(input, params_start);
                out.extend_from_slice(&scrub_field_data(&input[params_start..end], state));
                end
            }
            (b'^', b"FX") => {
                let end = next_caret(input, params_start);
                out.extend_from_slice(&map_text(&input[params_start..end]));
                end
            }
            (b'^', b"GF") => blank_graphic_field(input, params_start, &mut out),
            (b'~', b"DG") => blank_download_graphic(input, params_start, &mut out),
            _ => {
                let end = next_command(input, params_start);
                let params = &input[params_start..end];
                update_state(&mut state, prefix, &name, params);
                out.extend_from_slice(&scrub_params(prefix, &name, params));
                end
            }
        };
    }
    out
}

/// Finds the next command prefix at or after `from`.
///
/// A `~` starts a command only before a letter, so a `~` parameter such as the `^BX`
/// escape character stays part of its command.
fn next_command(input: &[u8], from: usize) -> usize {
    (from..input.len())
        .find(|&idx| match input[idx] {
            b'^' => true,
            b'~' => input.get(idx + 1).is_some_and(u8::is_ascii_alphabetic),
            _ => false,
        })
        .unwrap_or(input.len())
}

/// Finds the next `^`; field data may hold `~` as a barcode escape.
fn next_caret(input: &[u8], from: usize) -> usize {
    input[from..]
        .iter()
        .position(|&byte| byte == b'^')
        .map_or(input.len(), |idx| from + idx)
}

fn update_state(state: &mut FieldState, prefix: u8, name: &[u8], params: &[u8]) {
    if prefix != b'^' {
        return;
    }
    match name {
        b"FS" => *state = FieldState::new(),
        b"FH" => {
            state.hex_escape = Some(first_param_byte(params).unwrap_or(DEFAULT_HEX_ESCAPE));
        }
        b"BC" => state.kind = FieldKind::Code128,
        b"BX" => {
            let escape = params
                .split(|&byte| byte == b',')
                .nth(6)
                .and_then(first_param_byte)
                .unwrap_or(DEFAULT_DATAMATRIX_ESCAPE);
            state.kind = FieldKind::DataMatrix(escape);
        }
        b"BQ" => state.kind = FieldKind::Qr,
        [b'B', _] => state.kind = FieldKind::Text,
        _ => {}
    }
}

fn first_param_byte(param: &[u8]) -> Option<u8> {
    param
        .iter()
        .copied()
        .find(|byte| !byte.is_ascii_whitespace())
}

/// Scrubs the text parameters of printer identity and network commands.
fn scrub_params(prefix: u8, name: &[u8], params: &[u8]) -> Vec<u8> {
    let scrubbed_fields = match (prefix, name) {
        // Printer name and description, SNMP names and communities.
        (b'^', b"KN" | b"NN") => 0..usize::MAX,
        // Network settings: keep the resolution mode, scrub the addresses.
        (b'^', b"NS") => 1..usize::MAX,
        // Serialization start value.
        (b'^', b"SN") => 0..1,
        _ => return params.to_vec(),
    };
    let mut out = Vec::with_capacity(params.len());
    for (idx, param) in params.split(|&byte| byte == b',').enumerate() {
        if idx > 0 {
            out.push(b',');
        }
        if scrubbed_fields.contains(&idx) {
            out.extend_from_slice(&map_text(param));
        } else {
            out.extend_from_slice(param);
        }
    }
    out
}

/// Scrubs `^FD` data, keeping `^FH` escapes and the symbology's control codes.
fn scrub_field_data(data: &[u8], state: FieldState) -> Vec<u8> {
    let mut builder = FieldBuilder::new();
    let mut idx = 0;
    if state.kind == FieldKind::Qr {
        idx = qr_prefix_len(data);
        builder.opaque(&data[..idx]);
    }
    while idx < data.len() {
        let byte = data[idx];
        if state.hex_escape == Some(byte)
            && let Some(decoded) = parse_hex_pair(data.get(idx + 1..idx + 3))
        {
            builder.hex(byte, decoded);
            idx += 3;
            continue;
        }
        let consumed = match state.kind {
            FieldKind::Code128 if byte == b'>' => code128_code(&mut builder, data, idx),
            FieldKind::DataMatrix(escape) if byte == escape => {
                datamatrix_escape(&mut builder, data, idx, escape)
            }
            _ => None,
        };
        if let Some(len) = consumed {
            idx += len;
            continue;
        }
        builder.literal(byte);
        idx += 1;
    }
    builder.finish()
}

/// Length of a `^BQ` data prefix such as `MA,` or `QM,N`.
fn qr_prefix_len(data: &[u8]) -> usize {
    let Some(comma) = data.iter().take(3).position(|&byte| byte == b',') else {
        return 0;
    };
    let mut end = comma + 1;
    // Manual input mode adds a one-character data type after the comma.
    if data
        .get(1)
        .is_some_and(|byte| byte.eq_ignore_ascii_case(&b'M'))
    {
        end += 1;
    }
    end.min(data.len())
}

/// Handles a `^BC` invocation code such as `>8` (`FNC1`) or `>;` (code set C).
fn code128_code(builder: &mut FieldBuilder, data: &[u8], idx: usize) -> Option<usize> {
    let code = *data.get(idx + 1)?;
    let raw = &data[idx..idx + 2];
    match code {
        b'8' => builder.token(FNC1, raw),
        b'>' => builder.token('>', raw),
        _ => builder.opaque(raw),
    }
    Some(2)
}

/// Handles a `^BX` escape sequence such as `~1` (`FNC1`) or `~d065`.
fn datamatrix_escape(
    builder: &mut FieldBuilder,
    data: &[u8],
    idx: usize,
    escape: u8,
) -> Option<usize> {
    let code = *data.get(idx + 1)?;
    if code == b'1' {
        builder.token(FNC1, &data[idx..idx + 2]);
        return Some(2);
    }
    if code == escape {
        builder.token(char::from(escape), &data[idx..idx + 2]);
        return Some(2);
    }
    if code.eq_ignore_ascii_case(&b'd')
        && let Some(value) = parse_decimal_triplet(data.get(idx + 2..idx + 5))
    {
        builder.decimal(&data[idx..idx + 2], value);
        return Some(5);
    }
    let len = if code == b'5' && data.len() >= idx + 5 {
        5
    } else {
        2
    };
    builder.opaque(&data[idx..idx + len]);
    Some(len)
}

/// Parsed `^GF` or `~DG` header.
struct GraphicHeader {
    /// Index of the first data byte.
    data_start: usize,
    /// Leading parameters, split on commas.
    params: Vec<Vec<u8>>,
}

/// Reads `count` comma-terminated parameters starting at `from`.
fn read_header(input: &[u8], from: usize, count: usize) -> Option<GraphicHeader> {
    let mut params = Vec::with_capacity(count);
    let mut start = from;
    while params.len() < count {
        let comma = input[start..].iter().position(|&byte| byte == b',')? + start;
        if input[start..comma]
            .iter()
            .any(|&byte| byte == b'^' || byte == b'~')
        {
            return None;
        }
        params.push(input[start..comma].to_vec());
        start = comma + 1;
    }
    Some(GraphicHeader {
        data_start: start,
        params,
    })
}

/// Writes one blank `^GFA` row per graphic row.
///
/// The row count is capped at `max_rows`, the input size: every encoded row takes at
/// least one input byte, so a forged header cannot make the output grow past it.
fn push_blank_rows(out: &mut Vec<u8>, total_bytes: usize, bytes_per_row: usize, max_rows: usize) {
    let rows = if bytes_per_row == 0 {
        0
    } else {
        total_bytes.div_ceil(bytes_per_row).min(max_rows)
    };
    out.resize(out.len().saturating_add(rows), b',');
}

/// Replaces `^GF` data with blank ASCII rows of the same size.
fn blank_graphic_field(input: &[u8], params_start: usize, out: &mut Vec<u8>) -> usize {
    let parsed = read_header(input, params_start, 4).and_then(|header| {
        let format = header.params[0].first()?.to_ascii_uppercase();
        let binary_len = parse_usize(&header.params[1])?;
        let total = parse_usize(&header.params[2])?;
        let per_row = parse_usize(&header.params[3])?;
        let data_end = match format {
            b'A' => next_command(input, header.data_start),
            b'B' | b'C' => header
                .data_start
                .saturating_add(binary_len)
                .min(input.len()),
            _ => return None,
        };
        Some((total, per_row, data_end))
    });
    match parsed {
        Some((total, per_row, data_end)) => {
            // The command name was already written; replace its parameters.
            out.extend_from_slice(format!("A,{total},{total},{per_row},").as_bytes());
            push_blank_rows(out, total, per_row, input.len());
            data_end
        }
        None => blank_hex_until_command(input, params_start, out),
    }
}

/// Replaces `~DG` data with blank ASCII rows, keeping the stored name.
fn blank_download_graphic(input: &[u8], params_start: usize, out: &mut Vec<u8>) -> usize {
    let Some(header) = read_header(input, params_start, 3) else {
        return blank_hex_until_command(input, params_start, out);
    };
    let sizes = parse_usize(&header.params[1]).zip(parse_usize(&header.params[2]));
    let Some((total, per_row)) = sizes else {
        return blank_hex_until_command(input, params_start, out);
    };
    out.extend_from_slice(&input[params_start..header.data_start]);
    push_blank_rows(out, total, per_row, input.len());
    next_command(input, header.data_start)
}

/// Fallback for malformed graphics: zeroes every hex digit up to the next command.
fn blank_hex_until_command(input: &[u8], from: usize, out: &mut Vec<u8>) -> usize {
    let end = next_command(input, from);
    out.extend(input[from..end].iter().map(
        |&byte| {
            if byte.is_ascii_hexdigit() { b'0' } else { byte }
        },
    ));
    end
}
