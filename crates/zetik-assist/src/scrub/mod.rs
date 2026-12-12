//! Mandatory geometry-preserving PII Scrubber for Air-Gap diagnostic exports (ADR-0006).
//!
//! Every value is replaced by synthetic characters of the same class and length:
//! `A-Z` becomes `X`, `a-z` becomes `x`, `0-9` becomes `9`, and non-ASCII letters
//! become a placeholder of the same case, UTF-8 byte length and East Asian width
//! (`ä`, `ẋ`, fullwidth `ｘ`, ...). Structure that layout and replay
//! depend on is kept: GS1 Application Identifiers, `0x1D` / FNC1 separators,
//! recomputed GS1 Modulo-10 check digits, valid synthetic dates, and printer
//! command opcodes.
//!
//! The API has no bypass: no method returns its input unscrubbed.

// Rust guideline compliant 2026-12-11

mod class;
mod gs1;
mod printer;
mod variables;

use std::collections::BTreeMap;

use thiserror::Error;
use zetik_ir::LabelDocument;

/// Largest input, in bytes, that one scrubber call accepts.
///
/// Matches the 50 MB Flight Recorder ceiling, so any captured frame fits.
pub const MAX_SCRUB_INPUT_BYTES: usize = 50 * 1024 * 1024;

/// Errors returned by [`PiiScrubber`] operations.
///
/// Messages never echo input content, so an error cannot leak the data it rejects.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum ScrubError {
    /// Input exceeds [`MAX_SCRUB_INPUT_BYTES`].
    #[error("scrubber input of {actual} bytes exceeds the {max}-byte cap")]
    InputTooLarge {
        /// Byte length of the rejected input.
        actual: usize,
        /// Configured byte cap.
        max: usize,
    },

    /// Variables payload is not well-formed JSON.
    #[error("variables payload is not valid JSON (line {line}, column {column})")]
    InvalidJson {
        /// One-based line of the syntax error.
        line: usize,
        /// One-based column of the syntax error.
        column: usize,
    },
}

/// Mandatory, stateless PII Scrubber with no bypass option.
///
/// The scrubber holds no configuration, so every caller gets identical redaction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PiiScrubber {
    _sealed: (),
}

impl PiiScrubber {
    /// Creates the scrubber.
    #[must_use]
    pub const fn new() -> Self {
        Self { _sealed: () }
    }

    /// Replaces every letter and digit of free text with its class placeholder.
    ///
    /// Whitespace, punctuation, symbols, and control characters such as `0x1D` stay
    /// in place, so the result has the same character count and word boundaries.
    ///
    /// # Errors
    ///
    /// Returns [`ScrubError::InputTooLarge`] when `input` exceeds [`MAX_SCRUB_INPUT_BYTES`].
    pub fn scrub_text(&self, input: &str) -> Result<String, ScrubError> {
        ensure_within_cap(input.len())?;
        Ok(class::map_str(input))
    }

    /// Scrubs one GS1 Application Identifier value, keeping it GS1-valid.
    ///
    /// Check digits are recomputed over the synthetic digits, date AIs receive the
    /// synthetic date `291231` (or its longer `YYMMDDHHMMSS` forms), and unknown AIs
    /// fall back to the class map of [`scrub_text`](Self::scrub_text).
    ///
    /// # Errors
    ///
    /// Returns [`ScrubError::InputTooLarge`] when `value` exceeds [`MAX_SCRUB_INPUT_BYTES`].
    pub fn scrub_gs1_value(&self, ai: &str, value: &str) -> Result<String, ScrubError> {
        ensure_within_cap(ai.len().saturating_add(value.len()))?;
        Ok(gs1::scrub_value(ai, value))
    }

    /// Scrubs a raw, HRI, or Digital Link GS1 string, keeping its structure.
    ///
    /// AIM prefixes (`]C1`, `]d2`, `]Q3`), Application Identifiers, `0x1D` separators,
    /// HRI parentheses, the Digital Link scheme, and path and query AI keys are kept.
    /// Every value is scrubbed with [`scrub_gs1_value`](Self::scrub_gs1_value), and the
    /// Digital Link hostname is class-mapped.
    ///
    /// # Errors
    ///
    /// Returns [`ScrubError::InputTooLarge`] when `input` exceeds [`MAX_SCRUB_INPUT_BYTES`].
    pub fn scrub_gs1_element_string(&self, input: &str) -> Result<String, ScrubError> {
        ensure_within_cap(input.len())?;
        Ok(gs1::scrub_element_string(input))
    }

    /// Scrubs an ERP variables JSON document, keeping keys and value shapes.
    ///
    /// With a template, declared types and barcode bindings choose the rule for each
    /// top-level variable: `date` becomes `2029-12-31`, `gs1_gtin14` and EAN-13 or
    /// ITF-14 data get synthetic digits with a recomputed check digit, `int` keeps its
    /// digit count inside the declared bounds, and GS1 element bindings follow
    /// [`scrub_gs1_value`](Self::scrub_gs1_value). Without a hint, ISO dates,
    /// check-digit identifiers, and GS1 strings are detected by shape, and everything
    /// else is class-mapped. Booleans, nulls, and keys are kept.
    ///
    /// # Errors
    ///
    /// Returns [`ScrubError::InputTooLarge`] when `json` exceeds [`MAX_SCRUB_INPUT_BYTES`],
    /// or [`ScrubError::InvalidJson`] when it does not parse.
    pub fn scrub_variables_json(
        &self,
        json: &str,
        template: Option<&LabelDocument>,
    ) -> Result<String, ScrubError> {
        ensure_within_cap(json.len())?;
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|error| ScrubError::InvalidJson {
                line: error.line(),
                column: error.column(),
            })?;
        let scrubbed = variables::scrub_document(value, template);
        Ok(scrubbed.to_string())
    }

    /// Scrubs a raw printer stream, keeping its commands and print geometry.
    ///
    /// ZPL II and TSPL are parsed: commands, coordinates, fonts, and barcode control
    /// codes (`FNC1`, code-set switches, `^FH` escapes) are kept, field data and
    /// comments follow the same rules as [`scrub_text`](Self::scrub_text) plus GS1,
    /// date, and check-digit detection, and bitmaps are blanked with their size kept.
    /// Other protocols get a byte-level class map.
    ///
    /// # Errors
    ///
    /// Returns [`ScrubError::InputTooLarge`] when `stream` exceeds [`MAX_SCRUB_INPUT_BYTES`].
    pub fn scrub_printer_stream(&self, stream: &[u8]) -> Result<Vec<u8>, ScrubError> {
        ensure_within_cap(stream.len())?;
        Ok(printer::scrub_stream(stream))
    }

    /// Scrubs fault metadata values while keeping every key.
    ///
    /// Use this for operator usernames, badges, emails, IP addresses, hostnames, and
    /// secret or token headers: each value is class-mapped like [`scrub_text`](Self::scrub_text).
    ///
    /// # Errors
    ///
    /// Returns [`ScrubError::InputTooLarge`] when keys and values together exceed
    /// [`MAX_SCRUB_INPUT_BYTES`].
    pub fn scrub_metadata(
        &self,
        metadata: &BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, ScrubError> {
        let total = metadata.iter().fold(0_usize, |acc, (key, value)| {
            acc.saturating_add(key.len()).saturating_add(value.len())
        });
        ensure_within_cap(total)?;
        Ok(metadata
            .iter()
            .map(|(key, value)| (key.clone(), class::map_str(value)))
            .collect())
    }
}

/// Rejects inputs above [`MAX_SCRUB_INPUT_BYTES`] before any allocation.
fn ensure_within_cap(len: usize) -> Result<(), ScrubError> {
    if len > MAX_SCRUB_INPUT_BYTES {
        return Err(ScrubError::InputTooLarge {
            actual: len,
            max: MAX_SCRUB_INPUT_BYTES,
        });
    }
    Ok(())
}
