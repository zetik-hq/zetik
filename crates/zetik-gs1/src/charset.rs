//! GS1 Application Identifier encodable character sets (GS1 Section 7.11).

// Rust guideline compliant 2026-10-09

use core::fmt;
use serde::{Deserialize, Serialize};

/// Character set permitted for a GS1 Application Identifier value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AiCharset {
    /// ASCII decimal digits (`0`–`9`).
    Numeric,
    /// GS1 AI encodable character set 82 (ISO/IEC 646 invariant subset, Table 7.11-1).
    Cset82,
    /// GS1 AI encodable character set 39 (`#`, `-`, `/`, `0`–`9`, `A`–`Z`, Table 7.11-2).
    Cset39,
    /// GS1 AI encodable character set 64 (URI-safe Base64 alphabet, Table 7.11-3).
    Cset64,
}

impl AiCharset {
    /// Returns `true` if `ch` is permitted in this GS1 character set.
    #[must_use]
    pub const fn contains(self, ch: char) -> bool {
        match self {
            Self::Numeric => ch.is_ascii_digit(),
            Self::Cset82 => is_cset82(ch),
            Self::Cset39 => is_cset39(ch),
            Self::Cset64 => is_cset64(ch),
        }
    }

    /// Returns the normative short name of this character set.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Numeric => "numeric",
            Self::Cset82 => "CSET 82",
            Self::Cset39 => "CSET 39",
            Self::Cset64 => "CSET 64",
        }
    }
}

impl fmt::Display for AiCharset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Checks membership in GS1 Table 7.11-1 (82 invariant ISO/IEC 646 characters).
const fn is_cset82(ch: char) -> bool {
    matches!(
        ch,
        '!' | '"'
            | '%'..='?'
            | 'A'..='Z'
            | '_'
            | 'a'..='z'
    )
}

/// Checks membership in GS1 Table 7.11-2 (39 characters: `#`, `-`, `/`, `0`–`9`, `A`–`Z`).
const fn is_cset39(ch: char) -> bool {
    matches!(ch, '#' | '-' | '/' | '0'..='9' | 'A'..='Z')
}

/// Checks membership in GS1 Table 7.11-3 (64 URI-safe Base64 characters).
const fn is_cset64(ch: char) -> bool {
    matches!(ch, '-' | '0'..='9' | 'A'..='Z' | '_' | 'a'..='z')
}
