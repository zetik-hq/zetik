//! GS1 structure-aware scrubbing: AIs, `FNC1` separators, check digits, and dates survive.

// Rust guideline compliant 2026-12-11

use zetik_gs1::{
    AiSpec, CheckDigitSpec, DateFormat, FNC1_SEPARATOR, Gs1InputFormat, compute_mod10_check_digit,
    detect_gs1_format, lookup_ai, match_ai_prefix,
};

use super::class;

/// Synthetic `YYMMDDHHMMSS` timestamp; every GS1 date format is one of its prefixes.
const SYNTHETIC_TIMESTAMP: &str = "291231235959";
/// Synthetic `YYMMDDYYMMDD` range for the twelve-digit form of AI `7007`.
const SYNTHETIC_RANGE: &str = "291231291231";

/// Scrubs one AI value, keeping its length and GS1 validity.
///
/// Unknown AIs fall back to the plain class map.
pub(crate) fn scrub_value(ai: &str, value: &str) -> String {
    match lookup_ai(ai) {
        Some(spec) => scrub_known_value(ai, spec, value),
        None => class::map_str(value),
    }
}

fn scrub_known_value(ai: &str, spec: AiSpec, value: &str) -> String {
    if let Some(date) = synthetic_date(spec.date_format(), value) {
        return date.to_owned();
    }

    let mut out: Vec<char> = value.chars().map(class::map_char).collect();
    // AI 8003 (GRAI) requires a literal leading zero.
    if ai == "8003"
        && value.starts_with('0')
        && let Some(first) = out.first_mut()
    {
        *first = '0';
    }

    let len = out.len();
    match spec.check_digit() {
        CheckDigitSpec::FullMod10 => recompute_check_digit(&mut out, len),
        CheckDigitSpec::PrefixMod10 { prefix_len } => recompute_check_digit(&mut out, prefix_len),
        CheckDigitSpec::None => {}
    }
    out.into_iter().collect()
}

/// Returns a synthetic date for a well-formed date value, or `None` to class-map it.
fn synthetic_date(format: DateFormat, value: &str) -> Option<&'static str> {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let len = value.len();
    let valid = match format {
        DateFormat::None => false,
        DateFormat::YyMmDd => len == 6,
        DateFormat::YyMmDdRange => len == 6 || len == 12,
        DateFormat::YyMmDdHhMm => len == 10,
        DateFormat::YyMmDdOptHhMm => len == 6 || len == 10,
        DateFormat::YyMmDdHhOptMmSs => matches!(len, 8 | 10 | 12),
    };
    if !valid {
        return None;
    }
    if format == DateFormat::YyMmDdRange && len == 12 {
        return Some(SYNTHETIC_RANGE);
    }
    SYNTHETIC_TIMESTAMP.get(..len)
}

/// Rewrites the check digit at `covered - 1` from the digits before it.
fn recompute_check_digit(chars: &mut [char], covered: usize) {
    if covered < 2 || chars.len() < covered {
        return;
    }
    let payload: String = chars[..covered - 1].iter().collect();
    if let Ok(digit) = compute_mod10_check_digit(&payload) {
        chars[covered - 1] = char::from(b'0' + digit);
    }
}

/// Scrubs a raw, HRI, or Digital Link GS1 string.
pub(crate) fn scrub_element_string(input: &str) -> String {
    match detect_gs1_format(input) {
        Gs1InputFormat::Hri => scrub_hri(input),
        Gs1InputFormat::DigitalLink => scrub_digital_link(input),
        _ => scrub_raw(input),
    }
}

/// Splits a leading three-character AIM symbology identifier such as `]C1`.
fn split_aim_prefix(input: &str) -> (&str, &str) {
    if input.starts_with(']') {
        if let Some((idx, _)) = input.char_indices().nth(3) {
            return input.split_at(idx);
        }
        return (input, "");
    }
    ("", input)
}

/// Scrubs a raw `0x1D`-delimited element string with an optional AIM prefix.
pub(crate) fn scrub_raw(input: &str) -> String {
    let (aim, body) = split_aim_prefix(input);
    let mut out = String::with_capacity(input.len());
    out.push_str(aim);

    let mut rest = body;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix(FNC1_SEPARATOR) {
            out.push(FNC1_SEPARATOR);
            rest = after;
            continue;
        }
        let Some((ai, spec)) = match_ai_prefix(rest) else {
            // Unknown AI: class-map up to the next separator.
            let end = rest.find(FNC1_SEPARATOR).unwrap_or(rest.len());
            class::push_mapped(&mut out, &rest[..end]);
            rest = &rest[end..];
            continue;
        };
        out.push_str(ai);
        let value_area = &rest[ai.len()..];
        let sep = value_area.find(FNC1_SEPARATOR).unwrap_or(value_area.len());
        let end = if spec.is_predefined_length() {
            value_area
                .char_indices()
                .nth(spec.max_len())
                .map_or(sep, |(idx, _)| idx.min(sep))
        } else {
            sep
        };
        out.push_str(&scrub_known_value(ai, spec, &value_area[..end]));
        rest = &value_area[end..];
    }
    out
}

/// Scrubs a parenthesized HRI string such as `(01)...(10)...`.
fn scrub_hri(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        let Some(ai_len) = hri_ai_len(rest) else {
            // Malformed remainder: class-map it whole.
            class::push_mapped(&mut out, rest);
            break;
        };
        let ai = &rest[1..=ai_len];
        out.push_str(&rest[..ai_len + 2]);
        let value_area = &rest[ai_len + 2..];
        let end = next_hri_ai_start(value_area).unwrap_or(value_area.len());
        out.push_str(&scrub_value(ai, &value_area[..end]));
        rest = &value_area[end..];
    }
    out
}

/// Returns the digit count of a leading `(NN..)` AI marker of 2 to 4 digits.
fn hri_ai_len(input: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    if bytes.first() != Some(&b'(') {
        return None;
    }
    let digits = bytes[1..]
        .iter()
        .take(4)
        .take_while(|b| b.is_ascii_digit())
        .count();
    ((2..=4).contains(&digits) && bytes.get(digits + 1) == Some(&b')')).then_some(digits)
}

/// Finds the next `(NN..)` AI marker, leaving parentheses inside values alone.
fn next_hri_ai_start(input: &str) -> Option<usize> {
    input
        .char_indices()
        .find(|&(idx, ch)| ch == '(' && hri_ai_len(&input[idx..]).is_some())
        .map(|(idx, _)| idx)
}

/// Scrubs a GS1 Digital Link URI, keeping the scheme, path AIs, and query AI keys.
fn scrub_digital_link(input: &str) -> String {
    let Some(scheme_end) = input.find("://").map(|idx| idx + 3) else {
        return class::map_str(input);
    };
    let mut out = String::with_capacity(input.len());
    out.push_str(&input[..scheme_end]);
    let after_scheme = &input[scheme_end..];

    let (before_fragment, fragment) = match after_scheme.find('#') {
        Some(idx) => after_scheme.split_at(idx),
        None => (after_scheme, ""),
    };
    let (before_query, query) = match before_fragment.find('?') {
        Some(idx) => before_fragment.split_at(idx),
        None => (before_fragment, ""),
    };
    let (host, path) = match before_query.find('/') {
        Some(idx) => before_query.split_at(idx),
        None => (before_query, ""),
    };

    // Hostnames identify the brand owner's resolver: class-map them.
    class::push_mapped(&mut out, host);
    scrub_dl_path(&mut out, path);
    scrub_dl_query(&mut out, query);
    push_percent_aware(&mut out, fragment);
    out
}

fn scrub_dl_path(out: &mut String, path: &str) {
    let mut pending_ai: Option<&str> = None;
    for (idx, segment) in path.split('/').enumerate() {
        if idx > 0 {
            out.push('/');
        }
        if let Some(ai) = pending_ai.take() {
            push_dl_value(out, ai, segment);
        } else if is_numeric_ai(segment) {
            out.push_str(segment);
            pending_ai = Some(segment);
        } else {
            push_percent_aware(out, segment);
        }
    }
}

fn scrub_dl_query(out: &mut String, query: &str) {
    let Some(params) = query.strip_prefix('?') else {
        return;
    };
    out.push('?');
    for (idx, pair) in params.split('&').enumerate() {
        if idx > 0 {
            out.push('&');
        }
        match pair.split_once('=') {
            Some((key, value)) => {
                out.push_str(key);
                out.push('=');
                if is_numeric_ai(key) {
                    push_dl_value(out, key, value);
                } else {
                    push_percent_aware(out, value);
                }
            }
            None => push_percent_aware(out, pair),
        }
    }
}

fn is_numeric_ai(segment: &str) -> bool {
    (2..=4).contains(&segment.len())
        && segment.bytes().all(|b| b.is_ascii_digit())
        && lookup_ai(segment).is_some()
}

/// Scrubs a Digital Link value; percent-encoded values fall back to the class map.
fn push_dl_value(out: &mut String, ai: &str, value: &str) {
    if value.contains('%') {
        push_percent_aware(out, value);
    } else {
        out.push_str(&scrub_value(ai, value));
    }
}

/// Class-maps text while keeping `%XX` triplets of ASCII punctuation verbatim.
///
/// Triplets that encode letters, digits, or non-ASCII bytes become the encoded placeholder.
fn push_percent_aware(out: &mut String, text: &str) {
    let mut rest = text;
    while let Some(idx) = rest.find('%') {
        class::push_mapped(out, &rest[..idx]);
        let triplet = rest.get(idx..idx + 3);
        if let Some((t, byte)) =
            triplet.and_then(|t| u8::from_str_radix(&t[1..], 16).ok().map(|b| (t, b)))
        {
            out.push_str(&percent_placeholder(t, byte));
            rest = &rest[idx + 3..];
        } else {
            out.push('%');
            rest = &rest[idx + 1..];
        }
    }
    class::push_mapped(out, rest);
}

fn percent_placeholder(triplet: &str, byte: u8) -> String {
    if byte.is_ascii_uppercase() {
        "%58".to_owned()
    } else if byte.is_ascii_lowercase() || !byte.is_ascii() {
        "%78".to_owned()
    } else if byte.is_ascii_digit() {
        "%39".to_owned()
    } else {
        triplet.to_owned()
    }
}
