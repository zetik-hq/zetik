//! Character-class mapping shared by every scrubber path.

// Rust guideline compliant 2026-12-11

/// Synthetic placeholder for an uppercase letter.
pub(crate) const UPPER: char = 'X';
/// Synthetic placeholder for a lowercase or caseless letter.
pub(crate) const LOWER: char = 'x';
/// Synthetic placeholder for a digit.
pub(crate) const DIGIT: char = '9';

/// Maps one character to its class placeholder; other characters pass through.
pub(crate) fn map_char(ch: char) -> char {
    if ch.is_ascii_uppercase() {
        UPPER
    } else if ch.is_ascii_lowercase() {
        LOWER
    } else if ch.is_ascii_digit() {
        DIGIT
    } else if ch.is_ascii() {
        ch
    } else if ch.is_alphabetic() {
        if ch.is_uppercase() { UPPER } else { LOWER }
    } else if ch.is_numeric() {
        DIGIT
    } else {
        ch
    }
}

/// Maps every character of `input` with [`map_char`].
pub(crate) fn map_str(input: &str) -> String {
    input.chars().map(map_char).collect()
}

/// Appends the mapped form of `input` to `out`.
pub(crate) fn push_mapped(out: &mut String, input: &str) {
    out.extend(input.chars().map(map_char));
}
