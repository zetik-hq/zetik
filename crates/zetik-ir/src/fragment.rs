//! Master Fragment documents, inclusion references, and recursive resolution.

// Rust guideline compliant 2026-10-09

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use zetik_crypto::compute_content_hash;

use crate::document::{LabelDocument, deserialize_ir_json, serialize_canonical_ir_json};
use crate::error::IrError;
use crate::id::{CommitId, DocumentId, FragmentRef, IrVersion};
use crate::layer::Layer;
use crate::variable::VariableSpec;

/// Maximum permitted Master Fragment nesting depth during recursive resolution.
///
/// Depth 1 is a fragment directly included by a `LabelDocument`. Depth 16 is the
/// deepest permitted inclusion chain; depth 17 is rejected to guarantee bounded
/// recursion across industrial template hierarchies.
pub const MAX_FRAGMENT_DEPTH: usize = 16;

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

/// Reusable, version-pinned Master Fragment document excluding canvas and RFID metadata.
///
/// Carries its own integer-micrometer bounding box (`width_um`, `height_um`), shared
/// variable declarations, computed expressions, nested fragment inclusions, and visual
/// layers. Shares the exact canonical JSON and `SHA-512` `commit_id` hashing rules of
/// [`crate::LabelDocument`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FragmentDocument {
    /// Schema version identifier (must be `"1.0"`).
    pub ir_version: IrVersion,
    /// Immutable UUID identifying this Master Fragment.
    pub id: DocumentId,
    /// Fragment bounding box width in micrometers (`µm`).
    pub width_um: i64,
    /// Fragment bounding box height in micrometers (`µm`).
    pub height_um: i64,
    /// Strongly typed ERP input variable declarations keyed by variable name.
    #[serde(default)]
    pub variables: BTreeMap<String, VariableSpec>,
    /// Computed DSL expressions keyed by derived variable name.
    #[serde(default)]
    pub computed: BTreeMap<String, String>,
    /// Ordered nested Master Fragment inclusions positioned relative to this fragment.
    #[serde(default)]
    pub fragments: Vec<FragmentInclusion>,
    /// Ordered visual and data layers positioned relative to this fragment's origin.
    #[serde(default)]
    pub layers: Vec<Layer>,
}

impl FragmentDocument {
    /// Deserializes a `FragmentDocument` v1.0 from a JSON string.
    ///
    /// Strictly rejects unknown fields (including `canvas` and `rfid`) and unsupported
    /// `ir_version` values.
    ///
    /// # Errors
    ///
    /// Returns [`IrError::UnsupportedIrVersion`] when `ir_version` is present with a
    /// string value other than `"1.0"`, or [`IrError::JsonDeserialization`] for any
    /// JSON syntax, type, missing-field, or unknown-field violation, including a
    /// polygon layer or a non-black `ink_channel` under `ir_version` `"1.0"`.
    pub fn from_json(json: impl AsRef<str>) -> Result<Self, IrError> {
        let fragment: Self = deserialize_ir_json(json.as_ref())?;
        crate::layer::check_layers_for_version(fragment.ir_version, &fragment.layers)?;
        Ok(fragment)
    }

    /// Serializes this fragment to compact, key-sorted canonical UTF-8 JSON.
    ///
    /// # Errors
    ///
    /// Returns [`IrError::JsonSerialization`] if serialization fails unexpectedly.
    pub fn to_canonical_json(&self) -> Result<String, IrError> {
        serialize_canonical_ir_json(self)
    }

    /// Computes the canonical `SHA-512` [`CommitId`] over [`Self::to_canonical_json`].
    ///
    /// # Errors
    ///
    /// Returns [`IrError::JsonSerialization`] if canonical JSON serialization fails.
    pub fn commit_id(&self) -> Result<CommitId, IrError> {
        let canonical = self.to_canonical_json()?;
        Ok(CommitId::from(compute_content_hash(canonical.as_bytes())))
    }
}

/// Store abstraction for resolving pinned Master Fragments by [`FragmentRef`].
pub trait FragmentResolver {
    /// Fetches the [`FragmentDocument`] identified by `reference`.
    ///
    /// Returns `Ok(Some(fragment))` when found, `Ok(None)` when missing, or an
    /// [`IrError`] if loading fails.
    ///
    /// # Errors
    ///
    /// Returns an [`IrError`] when the underlying fragment store encounters a failure.
    fn resolve(&self, reference: &FragmentRef) -> Result<Option<FragmentDocument>, IrError>;
}

impl<T: FragmentResolver + ?Sized> FragmentResolver for &T {
    fn resolve(&self, reference: &FragmentRef) -> Result<Option<FragmentDocument>, IrError> {
        (**self).resolve(reference)
    }
}

impl FragmentResolver for BTreeMap<FragmentRef, FragmentDocument> {
    fn resolve(&self, reference: &FragmentRef) -> Result<Option<FragmentDocument>, IrError> {
        Ok(self.get(reference).cloned())
    }
}

pub(crate) fn resolve_document_fragments(
    doc: &LabelDocument,
    resolver: &(impl FragmentResolver + ?Sized),
) -> Result<LabelDocument, IrError> {
    let mut seen_layer_ids = BTreeSet::new();
    for layer in &doc.layers {
        let layer_id = layer.layer_id().to_owned();
        if !seen_layer_ids.insert(layer_id.clone()) {
            return Err(IrError::DuplicateLayerId { layer_id });
        }
    }

    let mut ctx = ResolutionContext {
        resolver,
        active_stack: Vec::new(),
        seen_layer_ids,
        resolved: LabelDocument {
            ir_version: doc.ir_version,
            id: doc.id,
            canvas: doc.canvas.clone(),
            variables: doc.variables.clone(),
            computed: doc.computed.clone(),
            fragments: Vec::new(),
            rfid: doc.rfid.clone(),
            translations: doc.translations.clone(),
            layers: doc.layers.clone(),
        },
    };

    let empty_bound = BTreeMap::new();
    for inclusion in &doc.fragments {
        ctx.resolve_inclusion(inclusion, "", (0, 0), 1, &empty_bound)?;
    }

    Ok(ctx.resolved)
}

#[derive(Clone)]
struct BoundVariable {
    spec: VariableSpec,
    computed_key: String,
}

struct ResolutionContext<'a, R: FragmentResolver + ?Sized> {
    resolver: &'a R,
    active_stack: Vec<FragmentRef>,
    seen_layer_ids: BTreeSet<String>,
    resolved: LabelDocument,
}

impl<R: FragmentResolver + ?Sized> ResolutionContext<'_, R> {
    fn resolve_inclusion(
        &mut self,
        inclusion: &FragmentInclusion,
        parent_prefix: &str,
        parent_origin: (i64, i64),
        depth: usize,
        bound_in_scope: &BTreeMap<String, BoundVariable>,
    ) -> Result<(), IrError> {
        if !is_valid_alias(&inclusion.alias) {
            return Err(IrError::InvalidFragmentAlias {
                alias: inclusion.alias.clone(),
            });
        }

        if let Some(cycle_start) = self
            .active_stack
            .iter()
            .position(|entry| entry == &inclusion.fragment)
        {
            let mut cycle = self.active_stack[cycle_start..].to_vec();
            cycle.push(inclusion.fragment.clone());
            return Err(IrError::FragmentCycleDetected { cycle });
        }

        if depth > MAX_FRAGMENT_DEPTH {
            return Err(IrError::FragmentMaxDepthExceeded {
                max_depth: MAX_FRAGMENT_DEPTH,
                fragment: inclusion.fragment.clone(),
            });
        }

        let prefix = if parent_prefix.is_empty() {
            inclusion.alias.clone()
        } else {
            format!("{parent_prefix}/{}", inclusion.alias)
        };

        let origin = (
            parent_origin.0.checked_add(inclusion.x_um).ok_or_else(|| {
                IrError::CoordinateOverflow {
                    layer_id: prefix.clone(),
                }
            })?,
            parent_origin.1.checked_add(inclusion.y_um).ok_or_else(|| {
                IrError::CoordinateOverflow {
                    layer_id: prefix.clone(),
                }
            })?,
        );

        let fragment = self.resolver.resolve(&inclusion.fragment)?.ok_or_else(|| {
            IrError::FragmentNotFound {
                fragment: inclusion.fragment.clone(),
            }
        })?;

        let child_bound_scope =
            self.merge_variables_and_bindings(&prefix, inclusion, &fragment, bound_in_scope)?;
        let active_rewrites = rewrites_from_scope(&child_bound_scope);
        self.merge_computed(&fragment, &active_rewrites)?;

        self.active_stack.push(inclusion.fragment.clone());

        for layer in &fragment.layers {
            let translated =
                layer.prefixed_translated_and_rewritten(&prefix, origin, &active_rewrites)?;
            let layer_id = translated.layer_id().to_owned();
            if !self.seen_layer_ids.insert(layer_id.clone()) {
                return Err(IrError::DuplicateLayerId { layer_id });
            }
            self.resolved.layers.push(translated);
        }

        for nested in &fragment.fragments {
            self.resolve_inclusion(nested, &prefix, origin, depth + 1, &child_bound_scope)?;
        }

        self.active_stack.pop();
        Ok(())
    }

    fn merge_variables_and_bindings(
        &mut self,
        prefix: &str,
        inclusion: &FragmentInclusion,
        fragment: &FragmentDocument,
        bound_in_scope: &BTreeMap<String, BoundVariable>,
    ) -> Result<BTreeMap<String, BoundVariable>, IrError> {
        let parent_rewrites = rewrites_from_scope(bound_in_scope);
        let mut child_bound_scope = bound_in_scope.clone();

        for (var_name, expr) in &inclusion.bindings {
            let Some(spec) = fragment.variables.get(var_name) else {
                return Err(IrError::UnknownFragmentBinding {
                    alias: inclusion.alias.clone(),
                    variable: var_name.clone(),
                });
            };

            let scoped_key = scoped_binding_key(prefix, var_name);
            let rewritten_expr = rewrite_bound_identifiers(expr, &parent_rewrites);
            merge_computed_entry(
                &mut self.resolved.computed,
                scoped_key.clone(),
                &rewritten_expr,
            )?;
            child_bound_scope.insert(
                var_name.clone(),
                BoundVariable {
                    spec: spec.clone(),
                    computed_key: scoped_key,
                },
            );
        }

        for (var_name, spec) in &fragment.variables {
            if inclusion.bindings.contains_key(var_name) {
                continue;
            }

            if let Some(enclosing) = bound_in_scope.get(var_name) {
                if &enclosing.spec != spec {
                    return Err(IrError::VariableConflict {
                        name: var_name.clone(),
                    });
                }
                continue;
            }

            if let Some(existing) = self.resolved.variables.get(var_name) {
                if existing != spec {
                    return Err(IrError::VariableConflict {
                        name: var_name.clone(),
                    });
                }
            } else {
                self.resolved
                    .variables
                    .insert(var_name.clone(), spec.clone());
            }
        }

        Ok(child_bound_scope)
    }

    fn merge_computed(
        &mut self,
        fragment: &FragmentDocument,
        rewrites: &BTreeMap<String, String>,
    ) -> Result<(), IrError> {
        for (name, expr) in &fragment.computed {
            let rewritten = rewrite_bound_identifiers(expr, rewrites);
            merge_computed_entry(&mut self.resolved.computed, name.clone(), &rewritten)?;
        }
        Ok(())
    }
}

fn rewrites_from_scope(scope: &BTreeMap<String, BoundVariable>) -> BTreeMap<String, String> {
    scope
        .iter()
        .map(|(name, bound)| (name.clone(), bound.computed_key.clone()))
        .collect()
}

fn scoped_binding_key(prefix: &str, var_name: &str) -> String {
    let mut out = String::from("__zetik_frag_");
    for byte in prefix.bytes() {
        if byte.is_ascii_alphanumeric() {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "_{byte:02x}");
        }
    }
    out.push_str("__");
    for byte in var_name.bytes() {
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "_{byte:02x}");
        }
    }
    out
}

pub(crate) fn rewrite_bound_identifiers(expr: &str, rewrites: &BTreeMap<String, String>) -> String {
    if rewrites.is_empty() {
        return expr.to_owned();
    }

    let bytes = expr.as_bytes();
    let mut out = String::with_capacity(expr.len());
    let mut idx = 0;

    while idx < bytes.len() {
        let byte = bytes[idx];

        if byte == b'\'' || byte == b'"' {
            let quote = byte;
            let start = idx;
            idx += 1;
            while idx < bytes.len() {
                let current = bytes[idx];
                if current == b'\\' {
                    idx += 1;
                    if idx < bytes.len() {
                        let ch_len = expr[idx..].chars().next().map_or(1, char::len_utf8);
                        idx += ch_len;
                    }
                    continue;
                }
                if current == quote {
                    idx += 1;
                    break;
                }
                let ch_len = expr[idx..].chars().next().map_or(1, char::len_utf8);
                idx += ch_len;
            }
            out.push_str(&expr[start..idx]);
            continue;
        }

        if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = idx;
            idx += 1;
            while idx < bytes.len() && (bytes[idx].is_ascii_alphanumeric() || bytes[idx] == b'_') {
                idx += 1;
            }
            let ident = &expr[start..idx];

            let mut lookahead = idx;
            while lookahead < bytes.len() && bytes[lookahead].is_ascii_whitespace() {
                lookahead += 1;
            }
            let is_fn_call = lookahead < bytes.len() && bytes[lookahead] == b'(';

            match rewrites.get(ident) {
                Some(replacement) if !is_fn_call => out.push_str(replacement),
                _ => out.push_str(ident),
            }
            continue;
        }

        let ch_len = expr[idx..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&expr[idx..idx + ch_len]);
        idx += ch_len;
    }

    out
}

fn merge_computed_entry(
    computed: &mut BTreeMap<String, String>,
    name: String,
    expr: &str,
) -> Result<(), IrError> {
    if let Some(existing) = computed.get(&name) {
        if existing != expr {
            return Err(IrError::ComputedConflict { name });
        }
    } else {
        computed.insert(name, expr.to_owned());
    }
    Ok(())
}

fn is_valid_alias(alias: &str) -> bool {
    !alias.is_empty() && !alias.chars().any(|ch| ch == '/' || ch.is_whitespace())
}
