//! Canonical `LabelDocument` v1.0 root structure, canonical JSON, and `SHA-512` `commit_id`.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zetik_crypto::compute_content_hash;

use crate::canvas::Canvas;
use crate::error::IrError;
use crate::fragment::{FragmentInclusion, FragmentResolver, resolve_document_fragments};
use crate::id::{CommitId, DocumentId, IR_VERSION_V1_0, IR_VERSION_V1_1, IrVersion};
use crate::layer::Layer;
use crate::rfid::RfidConfig;
use crate::validate::{ValidationProfile, ValidationReport, validate_document};
use crate::variable::VariableSpec;

/// Canonical `zetik-ir` v1.0 industrial label template document.
///
/// All spatial coordinates and dimensions are represented exclusively in signed integer
/// micrometers (`i64`), and all associative maps use [`BTreeMap`] for bit-exact canonical
/// JSON serialization and `SHA-512` `commit_id` hashing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LabelDocument {
    /// Schema version identifier (`"1.0"` or the current `"1.1"`).
    pub ir_version: IrVersion,
    /// Immutable UUID identifying this label template.
    pub id: DocumentId,
    /// Physical canvas geometry, media stock, and orientation.
    pub canvas: Canvas,
    /// Strongly typed ERP input variable declarations keyed by variable name.
    #[serde(default)]
    pub variables: BTreeMap<String, VariableSpec>,
    /// Computed DSL expressions keyed by derived variable name.
    #[serde(default)]
    pub computed: BTreeMap<String, String>,
    /// Ordered Master Fragment inclusions positioned relative to the canvas.
    #[serde(default)]
    pub fragments: Vec<FragmentInclusion>,
    /// Optional RFID/EPC encoding configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rfid: Option<RfidConfig>,
    /// Optional multilingual translation dictionaries keyed by ISO language code.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub translations: BTreeMap<String, BTreeMap<String, String>>,
    /// Ordered visual and data layers painted on the label canvas.
    #[serde(default)]
    pub layers: Vec<Layer>,
}

impl LabelDocument {
    /// Deserializes a `LabelDocument` v1.0 from a JSON string.
    ///
    /// Strictly rejects unknown fields and unsupported `ir_version` values.
    ///
    /// # Errors
    ///
    /// Returns [`IrError::UnsupportedIrVersion`] when `ir_version` is present with a
    /// string value other than `"1.0"`, or [`IrError::JsonDeserialization`] for any
    /// JSON syntax, type, missing-field, or unknown-field violation.
    pub fn from_json(json: impl AsRef<str>) -> Result<Self, IrError> {
        let doc: Self = deserialize_ir_json(json.as_ref())?;
        doc.check_version_features()?;
        Ok(doc)
    }

    /// Rejects fields that the declared `ir_version` does not define.
    fn check_version_features(&self) -> Result<(), IrError> {
        if self.ir_version != IrVersion::V1_0 {
            return Ok(());
        }
        if let Some(rfid) = &self.rfid {
            let v1_1_field = if rfid.filter_value != 0 {
                Some("filter_value")
            } else if rfid.lock_epc {
                Some("lock_epc")
            } else {
                None
            };
            if let Some(field) = v1_1_field {
                return Err(IrError::JsonDeserialization {
                    message: format!("rfid.{field} requires ir_version \"1.1\""),
                });
            }
        }
        crate::layer::check_layers_for_version(self.ir_version, &self.layers)
    }

    /// Serializes this document to compact, key-sorted canonical UTF-8 JSON.
    ///
    /// Every JSON object at every nesting level has its keys sorted in lexicographical
    /// order so the resulting byte sequence is identical across platforms and independent
    /// of the key order of any original input JSON.
    ///
    /// # Errors
    ///
    /// Returns [`IrError::JsonSerialization`] if serialization fails unexpectedly.
    pub fn to_canonical_json(&self) -> Result<String, IrError> {
        serialize_canonical_ir_json(self)
    }

    /// Computes the canonical `SHA-512` [`CommitId`] over [`Self::to_canonical_json`].
    ///
    /// Delegates hashing to `zetik-crypto` with no binary domain-framing prefix so
    /// external auditors can verify the digest directly with `sha512sum`.
    ///
    /// # Examples
    ///
    /// ```
    /// use zetik_ir::LabelDocument;
    ///
    /// let raw = r#"{
    ///     "ir_version": "1.0",
    ///     "id": "0194f1a2-7b3c-7def-8012-3456789abcde",
    ///     "canvas": {
    ///         "width_um": 100000,
    ///         "height_um": 150000,
    ///         "corner_radius_um": 2000,
    ///         "gap_um": 3000,
    ///         "media_type": "thermal_transfer",
    ///         "orientation": 0
    ///     }
    /// }"#;
    /// let doc = LabelDocument::from_json(raw)?;
    /// assert_eq!(doc.commit_id()?.to_string().len(), 128);
    /// # Ok::<(), zetik_ir::IrError>(())
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`IrError::JsonSerialization`] if canonical JSON serialization fails.
    pub fn commit_id(&self) -> Result<CommitId, IrError> {
        let canonical = self.to_canonical_json()?;
        Ok(CommitId::from(compute_content_hash(canonical.as_bytes())))
    }

    /// Recursively resolves all Master Fragment inclusions into a flattened document.
    ///
    /// Nested fragment layers are translated by cumulative `(x_um, y_um)` offsets using
    /// checked `i64` arithmetic and prefixed deterministically as `<alias>/<layer_id>`.
    ///
    /// # Errors
    ///
    /// Returns an [`IrError`] if a referenced fragment is missing, a direct or indirect
    /// cycle is detected, nesting depth exceeds [`crate::MAX_FRAGMENT_DEPTH`], any
    /// coordinate addition overflows `i64`, a fragment alias or resolved `layer_id` is
    /// invalid or duplicated, or shared variables, computed expressions, or bindings
    /// conflict.
    pub fn resolve_fragments(
        &self,
        resolver: &(impl FragmentResolver + ?Sized),
    ) -> Result<Self, IrError> {
        resolve_document_fragments(self, resolver)
    }

    /// Validates geometry, barcodes, and EU INCO rules in a single exhaustive pass.
    ///
    /// Collects every blocking error and advisory warning into a [`ValidationReport`]
    /// without failing fast on the first issue.
    ///
    /// # Examples
    ///
    /// ```
    /// use zetik_ir::{LabelDocument, ValidationProfile};
    ///
    /// let raw = r#"{
    ///     "ir_version": "1.0",
    ///     "id": "0194f1a2-7b3c-7def-8012-3456789abcde",
    ///     "canvas": {
    ///         "width_um": 100000,
    ///         "height_um": 150000,
    ///         "media_type": "thermal_transfer"
    ///     }
    /// }"#;
    /// let doc = LabelDocument::from_json(raw)?;
    /// let report = doc.validate(ValidationProfile::Standard);
    /// assert!(report.is_valid());
    /// # Ok::<(), zetik_ir::IrError>(())
    /// ```
    #[must_use]
    pub fn validate(&self, profile: ValidationProfile) -> ValidationReport {
        validate_document(self, profile)
    }

    /// Resolves all Master Fragments and validates the resulting flattened document.
    ///
    /// # Errors
    ///
    /// Returns an [`IrError`] if Master Fragment resolution fails (for example,
    /// missing fragment, cycle, max depth exceeded, coordinate overflow, or
    /// conflicting shared variables).
    pub fn validate_with_fragments(
        &self,
        resolver: &(impl FragmentResolver + ?Sized),
        profile: ValidationProfile,
    ) -> Result<ValidationReport, IrError> {
        let flattened = self.resolve_fragments(resolver)?;
        Ok(flattened.validate(profile))
    }
}

pub(crate) fn deserialize_ir_json<T: for<'de> Deserialize<'de>>(raw: &str) -> Result<T, IrError> {
    match serde_json::from_str::<T>(raw) {
        Ok(doc) => Ok(doc),
        Err(err) => {
            if let Ok(serde_json::Value::Object(map)) =
                serde_json::from_str::<serde_json::Value>(raw)
                && let Some(serde_json::Value::String(version)) = map.get("ir_version")
                && version != IR_VERSION_V1_0
                && version != IR_VERSION_V1_1
            {
                return Err(IrError::UnsupportedIrVersion {
                    version: version.clone(),
                });
            }
            Err(IrError::JsonDeserialization {
                message: err.to_string(),
            })
        }
    }
}

pub(crate) fn serialize_canonical_ir_json<T: Serialize>(doc: &T) -> Result<String, IrError> {
    let value = serde_json::to_value(doc).map_err(|err| IrError::JsonSerialization {
        message: err.to_string(),
    })?;
    serde_json::to_string(&value).map_err(|err| IrError::JsonSerialization {
        message: err.to_string(),
    })
}
