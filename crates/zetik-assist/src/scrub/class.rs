//! Character-class mapping shared by every scrubber path.
//!
//! A letter or digit becomes a synthetic placeholder of the same class (uppercase,
//! lowercase or caseless, digit) with the same UTF-8 byte length and the same East
//! Asian width, so a scrubbed label keeps the byte offsets and the text geometry a
//! printer replay depends on.

// Rust guideline compliant 2026-12-12

/// Class of a character that the scrubber replaces.
#[derive(Clone, Copy)]
enum Class {
    Upper,
    Lower,
    Digit,
}

/// Inclusive code point ranges whose letters and digits render East Asian Wide or
/// Fullwidth (Hangul, CJK, kana, Yi, Tangut, fullwidth forms and the CJK planes).
const WIDE_RANGES: &[(u32, u32)] = &[
    (0x1100, 0x115F),
    (0x2E80, 0x303E),
    (0x3041, 0x33FF),
    (0x3400, 0x4DBF),
    (0x4E00, 0x9FFF),
    (0xA000, 0xA4CF),
    (0xA960, 0xA97F),
    (0xAC00, 0xD7A3),
    (0xF900, 0xFAFF),
    (0xFE30, 0xFE4F),
    (0xFF00, 0xFF60),
    (0xFFE0, 0xFFE6),
    (0x16FE0, 0x16FE4),
    (0x17000, 0x18CFF),
    (0x18D00, 0x18D08),
    (0x1AFF0, 0x1B2FF),
    (0x1F200, 0x1F2FF),
    (0x20000, 0x2FFFD),
    (0x30000, 0x3FFFD),
];

/// Returns whether `ch` renders as a double-width (Wide or Fullwidth) cell.
fn is_wide(ch: char) -> bool {
    let code = u32::from(ch);
    WIDE_RANGES
        .iter()
        .any(|&(start, end)| (start..=end).contains(&code))
}

/// Returns the placeholder of `class` with the UTF-8 length and width of `ch`.
fn placeholder(class: Class, ch: char) -> char {
    match (ch.len_utf8(), is_wide(ch), class) {
        (1, _, Class::Upper) => 'X',
        (1, _, Class::Lower) => 'x',
        (1, _, Class::Digit) => '9',
        (2, _, Class::Upper) => '\u{00C4}',
        (2, _, Class::Lower) => '\u{00E4}',
        (2, _, Class::Digit) => '\u{00B2}',
        (3, false, Class::Upper) => '\u{1E8A}',
        (3, false, Class::Lower) => '\u{1E8B}',
        (3, false, Class::Digit) => '\u{2079}',
        (3, true, Class::Upper) => '\u{FF38}',
        (3, true, Class::Lower) => '\u{FF58}',
        (3, true, Class::Digit) => '\u{FF19}',
        (_, false, Class::Upper) => '\u{1D417}',
        (_, false, Class::Lower) => '\u{1D431}',
        (_, false, Class::Digit) => '\u{1D7D7}',
        // No fullwidth Latin letter is 4 bytes long: use the first CJK Extension B
        // ideograph, a caseless wide letter.
        (_, true, _) => '\u{20000}',
    }
}

/// Maps one character to its class placeholder; other characters pass through.
pub(crate) fn map_char(ch: char) -> char {
    let class = if ch.is_ascii() {
        if ch.is_ascii_uppercase() {
            Class::Upper
        } else if ch.is_ascii_lowercase() {
            Class::Lower
        } else if ch.is_ascii_digit() {
            Class::Digit
        } else {
            return ch;
        }
    } else if ch.is_alphabetic() {
        if ch.is_uppercase() {
            Class::Upper
        } else {
            Class::Lower
        }
    } else if ch.is_numeric() {
        Class::Digit
    } else {
        return ch;
    };
    placeholder(class, ch)
}

/// Maps every character of `input` with [`map_char`].
pub(crate) fn map_str(input: &str) -> String {
    input.chars().map(map_char).collect()
}

/// Appends the mapped form of `input` to `out`.
pub(crate) fn push_mapped(out: &mut String, input: &str) {
    out.extend(input.chars().map(map_char));
}
