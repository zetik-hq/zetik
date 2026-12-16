//! ERP variable scrubbing driven by `LabelDocument` hints and value heuristics.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use serde_json::{Map, Number, Value};
use zetik_gs1::{FNC1_SEPARATOR, verify_mod10_check_digit};
use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, LabelDocument, Layer, VariableSpec};

use super::{class, gs1};

/// Synthetic calendar date for `YYYY-MM-DD` variables; matches the GS1 date `291231`.
const SYNTHETIC_ISO_DATE: &str = "2029-12-31";
/// GS1 Application Identifier carrying a GTIN-14, used for GTIN-shaped hints.
const GTIN_AI: &str = "01";

/// How one top-level variable must be scrubbed.
#[derive(Debug, Clone)]
enum Hint {
    /// `YYYY-MM-DD` calendar date.
    Date,
    /// Integer with optional inclusive bounds.
    Int { min: Option<i64>, max: Option<i64> },
    /// Value encoded under this GS1 Application Identifier.
    Ai(String),
    /// Complete GS1 element string or Digital Link URI.
    ElementString,
}

/// Collects per-variable hints from a template.
fn collect_hints(template: &LabelDocument) -> BTreeMap<String, Hint> {
    let mut hints = BTreeMap::new();
    for layer in &template.layers {
        match layer {
            Layer::Barcode1d(barcode) => {
                for element in &barcode.gs1_elements {
                    insert_ai_hint(&mut hints, &element.expr, &element.ai);
                }
                if let Some(expr) = &barcode.data_expr {
                    match barcode.symbology {
                        // EAN-13 and ITF-14 carry a full Modulo-10 check digit, like AI 01.
                        Barcode1dSymbology::Ean13 | Barcode1dSymbology::Itf14 => {
                            insert_ai_hint(&mut hints, expr, GTIN_AI);
                        }
                        Barcode1dSymbology::Gs1128 => {
                            insert_hint(&mut hints, expr, Hint::ElementString);
                        }
                        _ => {}
                    }
                }
            }
            Layer::Barcode2d(barcode) => {
                for element in &barcode.gs1_elements {
                    insert_ai_hint(&mut hints, &element.expr, &element.ai);
                }
                if let Some(expr) = &barcode.data_expr
                    && matches!(
                        barcode.symbology,
                        Barcode2dSymbology::Gs1DataMatrix | Barcode2dSymbology::Gs1DigitalLinkQr
                    )
                {
                    insert_hint(&mut hints, expr, Hint::ElementString);
                }
            }
            _ => {}
        }
    }
    // Declared types win over barcode bindings.
    for (name, spec) in &template.variables {
        match spec {
            VariableSpec::Date {} => {
                hints.insert(name.clone(), Hint::Date);
            }
            VariableSpec::Int { min, max } => {
                hints.insert(
                    name.clone(),
                    Hint::Int {
                        min: *min,
                        max: *max,
                    },
                );
            }
            VariableSpec::Gs1Gtin14 {} => {
                hints.insert(name.clone(), Hint::Ai(GTIN_AI.to_owned()));
            }
            _ => {}
        }
    }
    hints
}

fn insert_ai_hint(hints: &mut BTreeMap<String, Hint>, expr: &str, ai: &str) {
    insert_hint(hints, expr, Hint::Ai(ai.to_owned()));
}

/// Records a hint when `expr` is a bare variable identifier.
fn insert_hint(hints: &mut BTreeMap<String, Hint>, expr: &str, hint: Hint) {
    let name = expr.trim();
    let is_identifier = !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        && !name.starts_with(|ch: char| ch.is_ascii_digit());
    if is_identifier {
        hints.entry(name.to_owned()).or_insert(hint);
    }
}

/// Scrubs a parsed variables document.
pub(crate) fn scrub_document(value: Value, template: Option<&LabelDocument>) -> Value {
    let hints = template.map(collect_hints).unwrap_or_default();
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| {
                    let scrubbed = scrub_value(value, hints.get(&key));
                    (key, scrubbed)
                })
                .collect::<Map<String, Value>>(),
        ),
        other => scrub_value(other, None),
    }
}

fn scrub_value(value: Value, hint: Option<&Hint>) -> Value {
    match value {
        Value::Null | Value::Bool(_) => value,
        Value::String(text) => Value::String(scrub_string(&text, hint)),
        Value::Number(number) => Value::Number(scrub_number(&number, hint)),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| scrub_value(item, None))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| (key, scrub_value(value, None)))
                .collect(),
        ),
    }
}

fn scrub_string(text: &str, hint: Option<&Hint>) -> String {
    match hint {
        Some(Hint::Date) if is_iso_date(text) => SYNTHETIC_ISO_DATE.to_owned(),
        Some(Hint::Ai(ai)) => gs1::scrub_value(ai, text),
        Some(Hint::ElementString) => gs1::scrub_element_string(text),
        Some(Hint::Int { min, max }) => match text.trim().parse::<i64>() {
            Ok(number) if text.trim() == text => synthetic_int(number, *min, *max).to_string(),
            _ => class::map_str(text),
        },
        _ => scrub_unhinted_string(text),
    }
}

/// Applies value heuristics to a string with no template hint.
pub(crate) fn scrub_unhinted_string(text: &str) -> String {
    if is_iso_date(text) {
        return SYNTHETIC_ISO_DATE.to_owned();
    }
    if is_check_digit_identifier(text) {
        return gs1::scrub_value(GTIN_AI, text);
    }
    if looks_like_gs1(text) {
        return gs1::scrub_element_string(text);
    }
    class::map_str(text)
}

/// Matches `YYYY-MM-DD` by shape.
fn is_iso_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(idx, byte)| match idx {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// Matches GTIN-8/12/13/14 and SSCC-18 shaped digit strings with a valid check digit.
fn is_check_digit_identifier(text: &str) -> bool {
    matches!(text.len(), 8 | 12 | 13 | 14 | 18)
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && verify_mod10_check_digit(text).is_ok()
}

fn looks_like_gs1(text: &str) -> bool {
    let lower_prefix = text
        .get(..8)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    text.starts_with("]C1")
        || text.starts_with("]d2")
        || text.starts_with("]Q3")
        || text.contains(FNC1_SEPARATOR)
        || lower_prefix.starts_with("https://")
        || lower_prefix.starts_with("http://")
        || (text.starts_with('(')
            && text
                .get(1..3)
                .is_some_and(|ai| ai.bytes().all(|b| b.is_ascii_digit())))
}

fn scrub_number(number: &Number, hint: Option<&Hint>) -> Number {
    if let Some(value) = number.as_i64() {
        let (min, max) = match hint {
            Some(Hint::Int { min, max }) => (*min, *max),
            _ => (None, None),
        };
        return Number::from(synthetic_int(value, min, max));
    }
    // u64 above i64::MAX, or a float: map the decimal digits and parse back.
    let mapped = class::map_str(&number.to_string());
    if let Ok(value) = mapped.parse::<u64>() {
        return Number::from(value);
    }
    mapped
        .parse::<f64>()
        .ok()
        .and_then(Number::from_f64)
        .unwrap_or_else(|| Number::from(0))
}

/// Replaces every digit with `9`, keeping sign and digit count, then clamps to the bounds.
fn synthetic_int(value: i64, min: Option<i64>, max: Option<i64>) -> i64 {
    let digits = value
        .unsigned_abs()
        .checked_ilog10()
        .map_or(1, |log| log + 1);
    let nines = 10_i64
        .checked_pow(digits)
        .map_or(i64::MAX, |power| power - 1);
    let mut synthetic = if value < 0 { -nines } else { nines };
    if let Some(max) = max {
        synthetic = synthetic.min(max);
    }
    if let Some(min) = min {
        synthetic = synthetic.max(min);
    }
    synthetic
}
