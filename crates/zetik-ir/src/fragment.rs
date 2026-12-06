//! Master Fragment inclusion references inside a `LabelDocument`.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::id::FragmentRef;

/// Version-pinned Master Fragment inclusion placed at a relative micrometer offset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FragmentInclusion {
    /// Pinned Master Fragment reference in `<fragment_id>@<commit_id>` format.
    pub fragment: FragmentRef,
    /// Deterministic local alias used to prefix resolved layer identifiers (`<alias>/<layer_id>`).
    pub alias: String,
    /// Horizontal offset in micrometers (`µm`) relative to the parent origin.
    pub x_um: i64,
    /// Vertical offset in micrometers (`µm`) relative to the parent origin.
    pub y_um: i64,
    /// Optional explicit per-inclusion variable bindings mapping fragment variable names to DSL expressions.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bindings: BTreeMap<String, String>,
}
