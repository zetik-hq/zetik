//! Strongly typed ERP input variable specifications for `LabelDocument` v1.0.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};

/// Strongly typed ERP input variable contract declared in a `LabelDocument`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum VariableSpec {
    /// Text string input with optional regular-expression and maximum-length constraints.
    String {
        /// Optional regular expression pattern enforced on input values.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        regex: Option<String>,
        /// Optional maximum character length enforced on input values.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_length: Option<u32>,
    },
    /// Signed 64-bit integer input with optional inclusive bounds.
    Int {
        /// Optional inclusive minimum bound.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<i64>,
        /// Optional inclusive maximum bound.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<i64>,
    },
    /// Calendar date input (`YYYY-MM-DD`).
    Date {},
    /// Validated 14-digit GS1 GTIN-14 identifier.
    #[serde(rename = "gs1_gtin14")]
    Gs1Gtin14 {},
    /// Serial number drawn from a named atomic counter lease pool.
    CounterRef {
        /// Identifier of the serial lease pool providing counter values.
        pool_id: String,
    },
}
