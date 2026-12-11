//! Offline H / P / EUH phrase packs: six embedded languages plus custom JSON packs.

// Rust guideline compliant 2026-12-10

use std::collections::BTreeMap;

use serde::Deserialize;

use super::hazard::SignalWord;
use crate::ComplianceError;

/// Maximum number of phrases one language pack may carry.
pub const MAX_PACK_PHRASES: usize = 4_096;
/// Maximum length of one phrase, in characters.
pub const MAX_PHRASE_CHARS: usize = 1_024;
/// Maximum length of a statement code such as `"P305+P351+P338"`, in characters.
pub const MAX_STATEMENT_CODE_CHARS: usize = 64;
/// Maximum length of a language code, in characters.
pub const MAX_LANGUAGE_CHARS: usize = 16;

/// The embedded official language packs, as `(language, JSON)` pairs.
pub(crate) const EMBEDDED_PACKS: [(&str, &str); 6] = [
    ("de", include_str!("../../data/ghs/de.json")),
    ("en", include_str!("../../data/ghs/en.json")),
    ("es", include_str!("../../data/ghs/es.json")),
    ("fr", include_str!("../../data/ghs/fr.json")),
    ("it", include_str!("../../data/ghs/it.json")),
    ("nl", include_str!("../../data/ghs/nl.json")),
];

/// Localized signal words of a pack.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignalWords {
    danger: String,
    warning: String,
}

/// Wire format of a language pack.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct PackJson {
    language: String,
    #[serde(default)]
    signal_words: Option<SignalWords>,
    #[serde(default)]
    phrases: BTreeMap<String, String>,
}

/// Phrases and signal words of one language.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PhrasePack {
    signal_words: Option<SignalWords>,
    phrases: BTreeMap<String, String>,
}

impl PhrasePack {
    /// Returns the localized signal word, when the pack defines signal words.
    pub(crate) fn signal_word(&self, word: SignalWord) -> Option<&str> {
        self.signal_words.as_ref().map(|w| match word {
            SignalWord::Danger => w.danger.as_str(),
            SignalWord::Warning => w.warning.as_str(),
        })
    }

    /// Whether the pack carries signal words.
    pub(crate) const fn has_signal_words(&self) -> bool {
        self.signal_words.is_some()
    }

    /// Resolves a statement code. A combined code such as `"P305+P351+P338"` resolves to
    /// its exact entry when present, otherwise to its parts joined by a space.
    pub(crate) fn resolve(&self, code: &str) -> Option<String> {
        if let Some(text) = self.phrases.get(code) {
            return Some(text.clone());
        }
        if !code.contains('+') {
            return None;
        }
        let parts = code
            .split('+')
            .map(|part| self.phrases.get(part.trim()).map(String::as_str))
            .collect::<Option<Vec<_>>>()?;
        Some(parts.join(" "))
    }

    /// Overlays `other` on this pack: its signal words and phrases win.
    fn extend(&mut self, other: Self) {
        if other.signal_words.is_some() {
            self.signal_words = other.signal_words;
        }
        self.phrases.extend(other.phrases);
    }
}

fn invalid(reason: impl Into<String>) -> ComplianceError {
    ComplianceError::InvalidLanguagePack(reason.into())
}

/// Whether `code` looks like a statement code: `H`, `P` or `EUH` codes joined by `+`.
pub(crate) fn is_statement_code(code: &str) -> bool {
    !code.is_empty()
        && code.chars().count() <= MAX_STATEMENT_CODE_CHARS
        && code.split('+').all(|part| {
            let digits = part
                .strip_prefix("EUH")
                .or_else(|| part.strip_prefix('H'))
                .or_else(|| part.strip_prefix('P'));
            digits.is_some_and(|rest| {
                rest.len() >= 3
                    && rest.chars().take(3).all(|c| c.is_ascii_digit())
                    && rest.chars().all(|c| c.is_ascii_alphanumeric())
            })
        })
}

/// Whether `language` is a plausible BCP 47 language tag.
pub(crate) fn is_language_code(language: &str) -> bool {
    (2..=MAX_LANGUAGE_CHARS).contains(&language.len())
        && language
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Parses and validates one language pack.
///
/// # Errors
///
/// Returns [`ComplianceError::InvalidLanguagePack`] for malformed JSON, an invalid language
/// code, a malformed statement code, an empty or oversized phrase, or too many phrases.
pub(crate) fn parse_pack(json: &str) -> Result<(String, PhrasePack), ComplianceError> {
    let pack: PackJson =
        serde_json::from_str(json).map_err(|e| invalid(format!("malformed JSON: {e}")))?;
    if !is_language_code(&pack.language) {
        return Err(invalid(format!(
            "invalid language code {:?}",
            pack.language
        )));
    }
    if pack.phrases.len() > MAX_PACK_PHRASES {
        return Err(invalid(format!(
            "{} phrases exceed the limit of {MAX_PACK_PHRASES}",
            pack.phrases.len()
        )));
    }
    for (code, text) in &pack.phrases {
        if !is_statement_code(code) {
            return Err(invalid(format!("invalid statement code {code:?}")));
        }
        check_text(code, text)?;
    }
    if let Some(words) = &pack.signal_words {
        check_text("danger", &words.danger)?;
        check_text("warning", &words.warning)?;
    }
    Ok((
        pack.language.to_ascii_lowercase(),
        PhrasePack {
            signal_words: pack.signal_words,
            phrases: pack.phrases,
        },
    ))
}

fn check_text(key: &str, text: &str) -> Result<(), ComplianceError> {
    if text.trim().is_empty() || text.chars().count() > MAX_PHRASE_CHARS {
        return Err(invalid(format!(
            "{key}: phrase must hold 1 to {MAX_PHRASE_CHARS} characters"
        )));
    }
    if text.chars().any(char::is_control) {
        return Err(invalid(format!(
            "{key}: phrase contains control characters"
        )));
    }
    Ok(())
}

/// Language packs keyed by lowercase language code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PhraseLibrary {
    packs: BTreeMap<String, PhrasePack>,
}

impl PhraseLibrary {
    /// The six embedded official packs.
    pub(crate) fn embedded() -> Self {
        let mut packs = BTreeMap::new();
        for (language, json) in EMBEDDED_PACKS {
            // The embedded packs are validated by unit tests; a broken pack yields an
            // empty language rather than a panic.
            let pack = parse_pack(json).map(|(_, p)| p).unwrap_or_default();
            packs.insert(language.to_owned(), pack);
        }
        Self { packs }
    }

    /// Adds a custom pack, or overlays it on an existing language.
    pub(crate) fn load(&mut self, json: &str) -> Result<String, ComplianceError> {
        let (language, pack) = parse_pack(json)?;
        let entry = self.packs.entry(language.clone()).or_default();
        entry.extend(pack);
        if !entry.has_signal_words() {
            self.packs.remove(&language);
            return Err(invalid(format!(
                "new language {language:?} must define signal_words"
            )));
        }
        Ok(language)
    }

    /// Looks up the pack of `language` (case-insensitive).
    pub(crate) fn pack(&self, language: &str) -> Option<&PhrasePack> {
        self.packs.get(&language.to_ascii_lowercase())
    }

    /// Supported language codes, sorted.
    pub(crate) fn languages(&self) -> impl Iterator<Item = &str> {
        self.packs.keys().map(String::as_str)
    }
}
