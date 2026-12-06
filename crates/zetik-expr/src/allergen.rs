//! EU Regulation 1169/2011 (INCO) 14-allergen formatter for `zetik-expr`.
//!
//! Recognizes all 14 official European allergen families and common derivatives
//! across French (`FR`), English (`EN`), German (`DE`), Spanish (`ES`), Italian (`IT`),
//! and Dutch (`NL`). Emits render-neutral [`StyledSpan`] segments whose concatenated
//! text reproduces the original ingredient string byte-for-byte.

// Rust guideline compliant 2026-10-09

use std::fmt;
use std::str::FromStr;

use unicode_normalization::char::{decompose_compatible, is_combining_mark};

use crate::allergen_lexicon::{compound_stems, exact_terms, exclusion_terms};
use crate::context::EvalContext;
use crate::error::ExprError;

/// Supported target languages for EU INCO 1169/2011 allergen formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AllergenLanguage {
    /// French (`FR`).
    Fr,
    /// English (`EN`).
    En,
    /// German (`DE`).
    De,
    /// Spanish (`ES`).
    Es,
    /// Italian (`IT`).
    It,
    /// Dutch (`NL`).
    Nl,
}

impl AllergenLanguage {
    /// All six supported EU INCO allergen formatting languages.
    pub const ALL: [Self; 6] = [Self::Fr, Self::En, Self::De, Self::Es, Self::It, Self::Nl];

    /// Returns the uppercase ISO 639-1 two-letter language code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Fr => "FR",
            Self::En => "EN",
            Self::De => "DE",
            Self::Es => "ES",
            Self::It => "IT",
            Self::Nl => "NL",
        }
    }
}

impl fmt::Display for AllergenLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl FromStr for AllergenLanguage {
    type Err = ExprError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_uppercase().as_str() {
            "FR" => Ok(Self::Fr),
            "EN" => Ok(Self::En),
            "DE" => Ok(Self::De),
            "ES" => Ok(Self::Es),
            "IT" => Ok(Self::It),
            "NL" => Ok(Self::Nl),
            _ => Err(ExprError::InvalidArgument {
                function: "format_eu_inco_allergens".to_owned(),
                message: format!("unsupported allergen language `{s}`"),
            }),
        }
    }
}

/// Official EU Regulation 1169/2011 Annex II allergen families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AllergenFamily {
    /// Cereals containing gluten (wheat, rye, barley, oats, spelt, kamut).
    GlutenCereals,
    /// Crustaceans and products thereof.
    Crustaceans,
    /// Eggs and products thereof.
    Eggs,
    /// Fish and products thereof.
    Fish,
    /// Peanuts and products thereof.
    Peanuts,
    /// Soybeans and products thereof.
    Soybeans,
    /// Milk and products thereof (including lactose).
    Milk,
    /// Tree nuts (almonds, hazelnuts, walnuts, cashews, pecans, Brazil nuts, pistachios, macadamia).
    TreeNuts,
    /// Celery and products thereof.
    Celery,
    /// Mustard and products thereof.
    Mustard,
    /// Sesame seeds and products thereof.
    Sesame,
    /// Sulphur dioxide and sulphites at concentrations above 10 mg/kg or 10 mg/L.
    Sulphites,
    /// Lupin and products thereof.
    Lupin,
    /// Molluscs and products thereof.
    Molluscs,
}

impl AllergenFamily {
    /// All 14 official EU Regulation 1169/2011 Annex II allergen families.
    pub const ALL: [Self; 14] = [
        Self::GlutenCereals,
        Self::Crustaceans,
        Self::Eggs,
        Self::Fish,
        Self::Peanuts,
        Self::Soybeans,
        Self::Milk,
        Self::TreeNuts,
        Self::Celery,
        Self::Mustard,
        Self::Sesame,
        Self::Sulphites,
        Self::Lupin,
        Self::Molluscs,
    ];
}

/// Render-neutral text style emitted by [`format_eu_inco_allergens`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SpanStyle {
    /// Regular non-allergen ingredient text.
    Normal,
    /// Allergen text requiring typographic emphasis under EU Regulation 1169/2011.
    AllergenEmphasis,
}

/// Render-neutral text segment preserving exact source slicing and styling.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StyledSpan {
    /// Exact slice of the original input string with casing and punctuation preserved.
    pub text: String,
    /// Render-neutral emphasis style for this segment.
    pub style: SpanStyle,
}

impl StyledSpan {
    /// Creates a new [`StyledSpan`] with explicit `text` and `style`.
    #[must_use]
    pub fn new(text: impl Into<String>, style: SpanStyle) -> Self {
        Self {
            text: text.into(),
            style,
        }
    }

    /// Creates a [`SpanStyle::Normal`] span.
    #[must_use]
    pub fn normal(text: impl Into<String>) -> Self {
        Self::new(text, SpanStyle::Normal)
    }

    /// Creates a [`SpanStyle::AllergenEmphasis`] span.
    #[must_use]
    pub fn allergen(text: impl Into<String>) -> Self {
        Self::new(text, SpanStyle::AllergenEmphasis)
    }
}

impl fmt::Display for StyledSpan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// Minimum normalized character length for a single-word custom allergen addition
/// to participate in Germanic/Dutch compound-word substring matching.
///
/// Chosen as `4` characters so short custom roots (such as 2- or 3-letter terms)
/// match only as whole words and do not trigger accidental substring false positives
/// inside unrelated compound nouns.
const MIN_CUSTOM_COMPOUND_STEM_LEN: usize = 4;

/// Formats an ingredient string according to EU Regulation 1169/2011 (INCO).
///
/// Recognizes all 14 official EU allergen families and common derivatives for
/// `language` using Unicode NFKD accent- and case-insensitive normalization,
/// Germanic/Dutch compound-word detection, legal false-positive exclusions,
/// and optional custom overrides from `ctx`.
///
/// Concatenating the `text` fields of the returned [`StyledSpan`] vector always
/// reproduces `input` byte-for-byte.
///
/// # Examples
///
/// ```
/// use zetik_expr::{AllergenLanguage, EvalContext, SpanStyle, format_eu_inco_allergens};
///
/// let ctx = EvalContext::new();
/// let spans = format_eu_inco_allergens("Eau, Crème fraîche, œufs (12%)", AllergenLanguage::Fr, &ctx);
/// let round_trip: String = spans.iter().map(|s| s.text.as_str()).collect();
/// assert_eq!(round_trip, "Eau, Crème fraîche, œufs (12%)");
/// assert!(spans.iter().any(|s| s.style == SpanStyle::AllergenEmphasis && s.text == "œufs"));
/// ```
#[must_use]
pub fn format_eu_inco_allergens(
    input: &str,
    language: AllergenLanguage,
    ctx: &EvalContext,
) -> Vec<StyledSpan> {
    if input.is_empty() {
        return Vec::new();
    }

    let norm = normalize_with_offsets(input);
    if norm.is_empty() {
        return vec![StyledSpan::normal(input)];
    }

    let words = word_spans(&norm);
    let is_compound_lang = matches!(language, AllergenLanguage::De | AllergenLanguage::Nl);

    let mut excluded = vec![false; norm.len()];
    for &excl in exclusion_terms(language) {
        mark_exclusion(&norm, &words, is_compound_lang, excl, &mut excluded);
    }
    for custom_excl in ctx.allergen_exclusions(language) {
        let normalized_excl = normalize_term(custom_excl);
        if !normalized_excl.is_empty() {
            mark_exclusion(
                &norm,
                &words,
                is_compound_lang,
                &normalized_excl,
                &mut excluded,
            );
        }
    }

    let mut intervals: Vec<(usize, usize)> = Vec::new();
    for &term in exact_terms(language) {
        let term_chars: Vec<char> = term.chars().collect();
        find_whole_word_matches(&norm, &term_chars, |ns, ne| {
            if !is_range_excluded(&excluded, ns, ne) {
                intervals.push((norm[ns].orig_start, norm[ne - 1].orig_end));
            }
        });
    }

    let custom_additions: Vec<Vec<char>> = ctx
        .allergen_additions(language)
        .map(|term| normalize_term(term).chars().collect::<Vec<char>>())
        .filter(|chars| !chars.is_empty())
        .collect();

    for term_chars in &custom_additions {
        find_whole_word_matches(&norm, term_chars, |ns, ne| {
            if !is_range_excluded(&excluded, ns, ne) {
                intervals.push((norm[ns].orig_start, norm[ne - 1].orig_end));
            }
        });
    }

    if is_compound_lang {
        let stems = compound_stems(language);
        for &(w_start, w_end) in &words {
            if is_range_excluded(&excluded, w_start, w_end) {
                continue;
            }
            let matched_embedded = stems.iter().any(|&stem| {
                let stem_chars: Vec<char> = stem.chars().collect();
                has_unexcluded_substring(&norm, &excluded, w_start, w_end, &stem_chars)
            });
            let matched_custom = custom_additions.iter().any(|term_chars| {
                term_chars.len() >= MIN_CUSTOM_COMPOUND_STEM_LEN
                    && !term_chars.contains(&' ')
                    && has_unexcluded_substring(&norm, &excluded, w_start, w_end, term_chars)
            });
            if matched_embedded || matched_custom {
                intervals.push((norm[w_start].orig_start, norm[w_end - 1].orig_end));
            }
        }
    }

    build_spans(input, intervals)
}

fn normalize_term(term: &str) -> String {
    normalize_with_offsets(term)
        .into_iter()
        .map(|nc| nc.ch)
        .collect::<String>()
        .trim()
        .to_owned()
}

#[derive(Debug, Clone, Copy)]
struct NormChar {
    ch: char,
    orig_start: usize,
    orig_end: usize,
}

fn normalize_with_offsets(input: &str) -> Vec<NormChar> {
    let mut out = Vec::with_capacity(input.len());

    for (orig_start, ch) in input.char_indices() {
        let orig_end = orig_start + ch.len_utf8();
        let mut emitted = false;

        decompose_compatible(ch, |dc| {
            if is_combining_mark(dc) {
                return;
            }
            emitted = true;
            emit_folded_char(&mut out, dc, orig_start, orig_end);
        });

        if !emitted && let Some(last) = out.last_mut() {
            last.orig_end = orig_end;
        }
    }

    out
}

fn emit_folded_char(out: &mut Vec<NormChar>, dc: char, orig_start: usize, orig_end: usize) {
    if dc.is_whitespace() || dc == '-' {
        if let Some(last) = out.last_mut()
            && last.ch == ' '
        {
            last.orig_end = orig_end;
            return;
        }
        out.push(NormChar {
            ch: ' ',
            orig_start,
            orig_end,
        });
        return;
    }

    match dc {
        'ß' | 'ẞ' => {
            out.push(NormChar {
                ch: 's',
                orig_start,
                orig_end,
            });
            out.push(NormChar {
                ch: 's',
                orig_start,
                orig_end,
            });
        }
        'œ' | 'Œ' => {
            out.push(NormChar {
                ch: 'o',
                orig_start,
                orig_end,
            });
            out.push(NormChar {
                ch: 'e',
                orig_start,
                orig_end,
            });
        }
        'æ' | 'Æ' => {
            out.push(NormChar {
                ch: 'a',
                orig_start,
                orig_end,
            });
            out.push(NormChar {
                ch: 'e',
                orig_start,
                orig_end,
            });
        }
        other => {
            for lc in other.to_lowercase() {
                out.push(NormChar {
                    ch: lc,
                    orig_start,
                    orig_end,
                });
            }
        }
    }
}

fn find_whole_word_matches(
    norm: &[NormChar],
    pattern: &[char],
    mut on_match: impl FnMut(usize, usize),
) {
    if pattern.is_empty() || pattern.len() > norm.len() {
        return;
    }
    let last_start = norm.len() - pattern.len();
    for start in 0..=last_start {
        let end = start + pattern.len();
        let left_ok = start == 0 || !norm[start - 1].ch.is_alphanumeric();
        if !left_ok {
            continue;
        }
        let right_ok = end == norm.len() || !norm[end].ch.is_alphanumeric();
        if !right_ok {
            continue;
        }
        if norm[start..end]
            .iter()
            .zip(pattern.iter())
            .all(|(nc, &pc)| nc.ch == pc)
        {
            on_match(start, end);
        }
    }
}

fn word_spans(norm: &[NormChar]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < norm.len() {
        if norm[i].ch.is_alphanumeric() {
            let start = i;
            while i < norm.len() && norm[i].ch.is_alphanumeric() {
                i += 1;
            }
            spans.push((start, i));
        } else {
            i += 1;
        }
    }
    spans
}

fn mark_exclusion(
    norm: &[NormChar],
    words: &[(usize, usize)],
    is_compound_lang: bool,
    term: &str,
    excluded: &mut [bool],
) {
    let pattern: Vec<char> = term.chars().collect();
    if pattern.is_empty() {
        return;
    }

    find_whole_word_matches(norm, &pattern, |ns, ne| {
        for slot in &mut excluded[ns..ne] {
            *slot = true;
        }
    });

    if is_compound_lang && !pattern.contains(&' ') {
        for &(w_start, w_end) in words {
            for (ms, me) in find_all_substrings(&norm[w_start..w_end], &pattern) {
                for slot in &mut excluded[w_start + ms..w_start + me] {
                    *slot = true;
                }
            }
        }
    }
}

fn is_range_excluded(excluded: &[bool], start: usize, end: usize) -> bool {
    excluded[start..end].iter().any(|&flag| flag)
}

fn has_unexcluded_substring(
    norm: &[NormChar],
    excluded: &[bool],
    w_start: usize,
    w_end: usize,
    pattern: &[char],
) -> bool {
    find_all_substrings(&norm[w_start..w_end], pattern)
        .into_iter()
        .any(|(ms, me)| !is_range_excluded(excluded, w_start + ms, w_start + me))
}

fn find_all_substrings(slice: &[NormChar], pattern: &[char]) -> Vec<(usize, usize)> {
    let mut matches = Vec::new();
    if pattern.is_empty() || pattern.len() > slice.len() {
        return matches;
    }
    let last_start = slice.len() - pattern.len();
    for start in 0..=last_start {
        let end = start + pattern.len();
        if slice[start..end]
            .iter()
            .zip(pattern.iter())
            .all(|(nc, &pc)| nc.ch == pc)
        {
            matches.push((start, end));
        }
    }
    matches
}

fn build_spans(input: &str, mut intervals: Vec<(usize, usize)>) -> Vec<StyledSpan> {
    if intervals.is_empty() {
        return vec![StyledSpan::normal(input)];
    }

    intervals.sort_unstable_by_key(|&(start, end)| (start, end));
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(intervals.len());
    for (start, end) in intervals {
        if start >= end {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            if end > last.1 {
                last.1 = end;
            }
        } else {
            merged.push((start, end));
        }
    }

    let mut spans = Vec::with_capacity(merged.len() * 2 + 1);
    let mut cursor = 0;
    for (start, end) in merged {
        if cursor < start {
            spans.push(StyledSpan::normal(&input[cursor..start]));
        }
        spans.push(StyledSpan::allergen(&input[start..end]));
        cursor = end;
    }
    if cursor < input.len() {
        spans.push(StyledSpan::normal(&input[cursor..]));
    }
    spans
}
