//! Deterministic structural diff for comparing `LabelDocument` revisions.

// Rust guideline compliant 2026-10-09

use core::fmt::{Display, Formatter};
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::canvas::{Canvas, MediaType};
use crate::document::LabelDocument;
use crate::fragment::FragmentInclusion;
use crate::layer::{
    AllergenEmphasis, Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology,
    DitherMode, DynamicTableLayer, Gs1Element, IncoFormatterConfig, Layer, LineLayer,
    MonochromeGraphicLayer, RichTextLayer, ShapeBoxLayer, TableColumn, TextAlign,
};
use crate::rfid::{RfidConfig, RfidScheme};
use crate::variable::VariableSpec;

/// Top-level `LabelDocument` section where a structural difference occurred.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffSection {
    /// Root document metadata (`id`, `ir_version`).
    Document,
    /// Physical canvas dimensions, stock, and orientation.
    Canvas,
    /// Declared ERP input variables.
    Variables,
    /// Computed DSL expressions.
    Computed,
    /// Ordered Master Fragment inclusions.
    Fragments,
    /// Optional RFID/EPC encoding configuration.
    Rfid,
    /// Multilingual translation dictionaries.
    Translations,
    /// Ordered visual and data layers matched by `layer_id`.
    Layers,
}

impl Display for DiffSection {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        let label = match self {
            Self::Document => "document",
            Self::Canvas => "canvas",
            Self::Variables => "variables",
            Self::Computed => "computed",
            Self::Fragments => "fragments",
            Self::Rfid => "rfid",
            Self::Translations => "translations",
            Self::Layers => "layers",
        };
        f.write_str(label)
    }
}

/// Classification of a structural change between two `LabelDocument` revisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffKind {
    /// Item, section, or optional field was added in the new revision.
    Added,
    /// Item, section, or optional field was removed in the new revision.
    Removed,
    /// Existing value changed between the old and new revisions.
    Modified,
    /// Existing keyed item (`layer` or `fragment`) changed relative order.
    Reordered,
}

impl Display for DiffKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        let label = match self {
            Self::Added => "added",
            Self::Removed => "removed",
            Self::Modified => "modified",
            Self::Reordered => "reordered",
        };
        f.write_str(label)
    }
}

/// A single deterministic structural difference between two `LabelDocument` revisions.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct DiffEntry {
    /// Document section containing the change.
    pub section: DiffSection,
    /// Canonical dot-delimited path identifying the changed item or field.
    pub path: String,
    /// Classification of the structural change.
    pub kind: DiffKind,
    /// Canonical string representation of the previous value, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// Canonical string representation of the new value, if present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

impl Display for DiffEntry {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        match (&self.before, &self.after) {
            (Some(before), Some(after)) => {
                write!(f, "[{}] {}: {before} -> {after}", self.kind, self.path)
            }
            (None, Some(after)) => write!(f, "[{}] {}: {after}", self.kind, self.path),
            (Some(before), None) => write!(f, "[{}] {}: {before}", self.kind, self.path),
            (None, None) => write!(f, "[{}] {}", self.kind, self.path),
        }
    }
}

/// Deterministic ordered structural diff between two `LabelDocument` revisions.
///
/// Produced by [`structural_diff`]. Entries are ordered canonically by [`DiffSection`],
/// then lexicographically by item key and fixed field order so output is identical
/// across runs and platforms.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DocumentDiff {
    entries: Vec<DiffEntry>,
}

impl DocumentDiff {
    /// Returns `true` when both documents are structurally identical.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the total number of structural differences.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.entries.len()
    }

    /// Borrows all ordered diff entries.
    #[must_use]
    pub fn entries(&self) -> &[DiffEntry] {
        &self.entries
    }

    /// Consumes the diff and returns the owned vector of ordered entries.
    #[must_use]
    pub fn into_entries(self) -> Vec<DiffEntry> {
        self.entries
    }

    /// Iterates over diff entries belonging to the given `section`.
    pub fn entries_in(&self, section: DiffSection) -> impl Iterator<Item = &DiffEntry> {
        self.entries
            .iter()
            .filter(move |entry| entry.section == section)
    }
}

impl Display for DocumentDiff {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        for (idx, entry) in self.entries.iter().enumerate() {
            if idx > 0 {
                f.write_str("\n")?;
            }
            write!(f, "{entry}")?;
        }
        Ok(())
    }
}

/// Computes a deterministic structural diff between `old` and `new` `LabelDocument` revisions.
///
/// Compares root metadata, `canvas`, `variables`, `computed`, `fragments` (matched by `alias`),
/// `rfid`, `translations`, and `layers` (matched by `layer_id`, including relative reordering).
///
/// # Examples
///
/// ```
/// use zetik_ir::{LabelDocument, structural_diff};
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
/// let old = LabelDocument::from_json(raw)?;
/// let mut new = old.clone();
/// new.canvas.width_um += 1;
///
/// let diff = structural_diff(&old, &new);
/// assert!(!diff.is_empty());
/// # Ok::<(), zetik_ir::IrError>(())
/// ```
#[must_use]
pub fn structural_diff(old: &LabelDocument, new: &LabelDocument) -> DocumentDiff {
    let mut entries = Vec::new();
    diff_document_meta(&mut entries, old, new);
    diff_canvas(&mut entries, &old.canvas, &new.canvas);
    diff_variables(&mut entries, &old.variables, &new.variables);
    diff_string_map(
        &mut entries,
        DiffSection::Computed,
        "computed",
        &old.computed,
        &new.computed,
    );
    diff_fragments(&mut entries, &old.fragments, &new.fragments);
    diff_rfid(&mut entries, old.rfid.as_ref(), new.rfid.as_ref());
    diff_translations(&mut entries, &old.translations, &new.translations);
    diff_layers(&mut entries, &old.layers, &new.layers);
    DocumentDiff { entries }
}

fn canonical_json_string<T: Serialize + core::fmt::Debug>(value: &T) -> String {
    serde_json::to_value(value)
        .and_then(|json_value| serde_json::to_string(&json_value))
        .unwrap_or_else(|_| format!("{value:?}"))
}

fn push_added(
    entries: &mut Vec<DiffEntry>,
    section: DiffSection,
    path: impl Into<String>,
    after: impl Into<String>,
) {
    entries.push(DiffEntry {
        section,
        path: path.into(),
        kind: DiffKind::Added,
        before: None,
        after: Some(after.into()),
    });
}

fn push_removed(
    entries: &mut Vec<DiffEntry>,
    section: DiffSection,
    path: impl Into<String>,
    before: impl Into<String>,
) {
    entries.push(DiffEntry {
        section,
        path: path.into(),
        kind: DiffKind::Removed,
        before: Some(before.into()),
        after: None,
    });
}

fn push_reordered(
    entries: &mut Vec<DiffEntry>,
    section: DiffSection,
    path: impl Into<String>,
    old_index: usize,
    new_index: usize,
) {
    entries.push(DiffEntry {
        section,
        path: path.into(),
        kind: DiffKind::Reordered,
        before: Some(old_index.to_string()),
        after: Some(new_index.to_string()),
    });
}

fn index_by_key<'a, T>(
    items: &'a [T],
    key_fn: impl Fn(&'a T) -> &'a str,
) -> (Vec<String>, BTreeMap<String, (usize, &'a T)>) {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    let mut ordered_keys = Vec::with_capacity(items.len());
    let mut map = BTreeMap::new();
    for (idx, item) in items.iter().enumerate() {
        let base_key = key_fn(item);
        let occurrence = seen.entry(base_key).or_insert(0);
        let key = if *occurrence == 0 {
            base_key.to_owned()
        } else {
            format!("{base_key}#{}", *occurrence)
        };
        *occurrence += 1;
        ordered_keys.push(key.clone());
        map.insert(key, (idx, item));
    }
    (ordered_keys, map)
}

fn common_relative_ranks(
    old_keys: &[String],
    new_keys: &[String],
    old_map: &BTreeMap<String, usize>,
    new_map: &BTreeMap<String, usize>,
) -> (BTreeMap<String, usize>, BTreeMap<String, usize>) {
    let old_ranks: BTreeMap<String, usize> = old_keys
        .iter()
        .filter(|key| new_map.contains_key(key.as_str()))
        .enumerate()
        .map(|(rank, key)| (key.clone(), rank))
        .collect();
    let new_ranks: BTreeMap<String, usize> = new_keys
        .iter()
        .filter(|key| old_map.contains_key(key.as_str()))
        .enumerate()
        .map(|(rank, key)| (key.clone(), rank))
        .collect();
    (old_ranks, new_ranks)
}

fn diff_fragments(
    entries: &mut Vec<DiffEntry>,
    old: &[FragmentInclusion],
    new: &[FragmentInclusion],
) {
    let (old_order, old_map) = index_by_key(old, |frag| frag.alias.as_str());
    let (new_order, new_map) = index_by_key(new, |frag| frag.alias.as_str());
    let old_indices: BTreeMap<String, usize> = old_map
        .iter()
        .map(|(k, (idx, _))| (k.clone(), *idx))
        .collect();
    let new_indices: BTreeMap<String, usize> = new_map
        .iter()
        .map(|(k, (idx, _))| (k.clone(), *idx))
        .collect();
    let (old_ranks, new_ranks) =
        common_relative_ranks(&old_order, &new_order, &old_indices, &new_indices);

    let all_keys: BTreeSet<&str> = old_map
        .keys()
        .chain(new_map.keys())
        .map(String::as_str)
        .collect();

    for key in all_keys {
        let base_path = format!("fragments.{key}");
        match (old_map.get(key), new_map.get(key)) {
            (None, Some((_, after))) => {
                push_added(
                    entries,
                    DiffSection::Fragments,
                    base_path,
                    canonical_json_string(after),
                );
            }
            (Some((_, before)), None) => {
                push_removed(
                    entries,
                    DiffSection::Fragments,
                    base_path,
                    canonical_json_string(before),
                );
            }
            (Some((old_idx, old_frag)), Some((new_idx, new_frag))) => {
                if old_ranks.get(key) != new_ranks.get(key) {
                    push_reordered(
                        entries,
                        DiffSection::Fragments,
                        format!("{base_path}.index"),
                        *old_idx,
                        *new_idx,
                    );
                }
                if old_frag.fragment != new_frag.fragment {
                    push_modified(
                        entries,
                        DiffSection::Fragments,
                        format!("{base_path}.fragment"),
                        old_frag.fragment.to_string(),
                        new_frag.fragment.to_string(),
                    );
                }
                if old_frag.x_um != new_frag.x_um {
                    push_modified(
                        entries,
                        DiffSection::Fragments,
                        format!("{base_path}.x_um"),
                        old_frag.x_um.to_string(),
                        new_frag.x_um.to_string(),
                    );
                }
                if old_frag.y_um != new_frag.y_um {
                    push_modified(
                        entries,
                        DiffSection::Fragments,
                        format!("{base_path}.y_um"),
                        old_frag.y_um.to_string(),
                        new_frag.y_um.to_string(),
                    );
                }
                diff_string_map(
                    entries,
                    DiffSection::Fragments,
                    &format!("{base_path}.bindings"),
                    &old_frag.bindings,
                    &new_frag.bindings,
                );
            }
            (None, None) => {}
        }
    }
}

const fn rfid_scheme_str(scheme: RfidScheme) -> &'static str {
    match scheme {
        RfidScheme::Sscc96 => "sscc_96",
        RfidScheme::Sgtin96 => "sgtin_96",
        RfidScheme::RawHex => "raw_hex",
    }
}

fn diff_rfid(entries: &mut Vec<DiffEntry>, old: Option<&RfidConfig>, new: Option<&RfidConfig>) {
    match (old, new) {
        (None, None) => {}
        (None, Some(after)) => {
            push_added(
                entries,
                DiffSection::Rfid,
                "rfid",
                canonical_json_string(after),
            );
        }
        (Some(before), None) => {
            push_removed(
                entries,
                DiffSection::Rfid,
                "rfid",
                canonical_json_string(before),
            );
        }
        (Some(old_rfid), Some(new_rfid)) => {
            if old_rfid.scheme != new_rfid.scheme {
                push_modified(
                    entries,
                    DiffSection::Rfid,
                    "rfid.scheme",
                    rfid_scheme_str(old_rfid.scheme),
                    rfid_scheme_str(new_rfid.scheme),
                );
            }
            diff_option_string(
                entries,
                DiffSection::Rfid,
                "rfid.gs1_company_prefix",
                old_rfid.gs1_company_prefix.clone(),
                new_rfid.gs1_company_prefix.clone(),
            );
            if old_rfid.serial_expr != new_rfid.serial_expr {
                push_modified(
                    entries,
                    DiffSection::Rfid,
                    "rfid.serial_expr",
                    old_rfid.serial_expr.clone(),
                    new_rfid.serial_expr.clone(),
                );
            }
            if old_rfid.verify_after_write != new_rfid.verify_after_write {
                push_modified(
                    entries,
                    DiffSection::Rfid,
                    "rfid.verify_after_write",
                    old_rfid.verify_after_write.to_string(),
                    new_rfid.verify_after_write.to_string(),
                );
            }
            if old_rfid.void_pattern_on_fail != new_rfid.void_pattern_on_fail {
                push_modified(
                    entries,
                    DiffSection::Rfid,
                    "rfid.void_pattern_on_fail",
                    old_rfid.void_pattern_on_fail.to_string(),
                    new_rfid.void_pattern_on_fail.to_string(),
                );
            }
        }
    }
}

fn diff_translations(
    entries: &mut Vec<DiffEntry>,
    old: &BTreeMap<String, BTreeMap<String, String>>,
    new: &BTreeMap<String, BTreeMap<String, String>>,
) {
    let empty = BTreeMap::new();
    let langs: BTreeSet<&str> = old.keys().chain(new.keys()).map(String::as_str).collect();
    for lang in langs {
        match (old.get(lang), new.get(lang)) {
            (None, Some(after)) if after.is_empty() => {
                push_added(
                    entries,
                    DiffSection::Translations,
                    format!("translations.{lang}"),
                    "{}",
                );
            }
            (Some(before), None) if before.is_empty() => {
                push_removed(
                    entries,
                    DiffSection::Translations,
                    format!("translations.{lang}"),
                    "{}",
                );
            }
            (old_dict, new_dict) => {
                diff_string_map(
                    entries,
                    DiffSection::Translations,
                    &format!("translations.{lang}"),
                    old_dict.unwrap_or(&empty),
                    new_dict.unwrap_or(&empty),
                );
            }
        }
    }
}

fn diff_option_string(
    entries: &mut Vec<DiffEntry>,
    section: DiffSection,
    path: impl Into<String>,
    old: Option<String>,
    new: Option<String>,
) {
    match (old, new) {
        (None, Some(after)) => push_added(entries, section, path, after),
        (Some(before), None) => push_removed(entries, section, path, before),
        (Some(before), Some(after)) if before != after => {
            push_modified(entries, section, path, before, after);
        }
        (None, None) | (Some(_), Some(_)) => {}
    }
}

fn diff_string_map(
    entries: &mut Vec<DiffEntry>,
    section: DiffSection,
    prefix: &str,
    old: &BTreeMap<String, String>,
    new: &BTreeMap<String, String>,
) {
    let keys: BTreeSet<&str> = old.keys().chain(new.keys()).map(String::as_str).collect();
    for key in keys {
        let path = format!("{prefix}.{key}");
        match (old.get(key), new.get(key)) {
            (None, Some(after)) => push_added(entries, section, path, after.clone()),
            (Some(before), None) => push_removed(entries, section, path, before.clone()),
            (Some(before), Some(after)) if before != after => {
                push_modified(entries, section, path, before.clone(), after.clone());
            }
            _ => {}
        }
    }
}

fn diff_variables(
    entries: &mut Vec<DiffEntry>,
    old: &BTreeMap<String, VariableSpec>,
    new: &BTreeMap<String, VariableSpec>,
) {
    let keys: BTreeSet<&str> = old.keys().chain(new.keys()).map(String::as_str).collect();
    for key in keys {
        let base_path = format!("variables.{key}");
        match (old.get(key), new.get(key)) {
            (None, Some(after)) => {
                push_added(
                    entries,
                    DiffSection::Variables,
                    base_path,
                    canonical_json_string(after),
                );
            }
            (Some(before), None) => {
                push_removed(
                    entries,
                    DiffSection::Variables,
                    base_path,
                    canonical_json_string(before),
                );
            }
            (Some(before), Some(after)) if before != after => {
                diff_variable_spec(entries, &base_path, before, after);
            }
            _ => {}
        }
    }
}

fn diff_variable_spec(
    entries: &mut Vec<DiffEntry>,
    base_path: &str,
    old: &VariableSpec,
    new: &VariableSpec,
) {
    match (old, new) {
        (
            VariableSpec::String {
                regex: old_regex,
                max_length: old_max,
            },
            VariableSpec::String {
                regex: new_regex,
                max_length: new_max,
            },
        ) => {
            diff_option_string(
                entries,
                DiffSection::Variables,
                format!("{base_path}.regex"),
                old_regex.clone(),
                new_regex.clone(),
            );
            diff_option_string(
                entries,
                DiffSection::Variables,
                format!("{base_path}.max_length"),
                old_max.map(|v| v.to_string()),
                new_max.map(|v| v.to_string()),
            );
        }
        (
            VariableSpec::Int {
                min: old_min,
                max: old_max,
            },
            VariableSpec::Int {
                min: new_min,
                max: new_max,
            },
        ) => {
            diff_option_string(
                entries,
                DiffSection::Variables,
                format!("{base_path}.min"),
                old_min.map(|v| v.to_string()),
                new_min.map(|v| v.to_string()),
            );
            diff_option_string(
                entries,
                DiffSection::Variables,
                format!("{base_path}.max"),
                old_max.map(|v| v.to_string()),
                new_max.map(|v| v.to_string()),
            );
        }
        (
            VariableSpec::CounterRef { pool_id: old_pool },
            VariableSpec::CounterRef { pool_id: new_pool },
        ) => {
            if old_pool != new_pool {
                push_modified(
                    entries,
                    DiffSection::Variables,
                    format!("{base_path}.pool_id"),
                    old_pool.clone(),
                    new_pool.clone(),
                );
            }
        }
        _ => {
            push_modified(
                entries,
                DiffSection::Variables,
                base_path,
                canonical_json_string(old),
                canonical_json_string(new),
            );
        }
    }
}

fn push_modified(
    entries: &mut Vec<DiffEntry>,
    section: DiffSection,
    path: impl Into<String>,
    before: impl Into<String>,
    after: impl Into<String>,
) {
    let before = before.into();
    let after = after.into();
    if before != after {
        entries.push(DiffEntry {
            section,
            path: path.into(),
            kind: DiffKind::Modified,
            before: Some(before),
            after: Some(after),
        });
    }
}

fn diff_document_meta(entries: &mut Vec<DiffEntry>, old: &LabelDocument, new: &LabelDocument) {
    if old.ir_version != new.ir_version {
        push_modified(
            entries,
            DiffSection::Document,
            "document.ir_version",
            old.ir_version.as_str(),
            new.ir_version.as_str(),
        );
    }
    if old.id != new.id {
        push_modified(
            entries,
            DiffSection::Document,
            "document.id",
            old.id.to_string(),
            new.id.to_string(),
        );
    }
}

const fn media_type_str(media: MediaType) -> &'static str {
    match media {
        MediaType::DirectThermal => "direct_thermal",
        MediaType::ThermalTransfer => "thermal_transfer",
        MediaType::ContinuousFilm => "continuous_film",
        MediaType::DieCutBicolorGhs => "die_cut_bicolor_ghs",
    }
}

fn diff_canvas(entries: &mut Vec<DiffEntry>, old: &Canvas, new: &Canvas) {
    if old.width_um != new.width_um {
        push_modified(
            entries,
            DiffSection::Canvas,
            "canvas.width_um",
            old.width_um.to_string(),
            new.width_um.to_string(),
        );
    }
    if old.height_um != new.height_um {
        push_modified(
            entries,
            DiffSection::Canvas,
            "canvas.height_um",
            old.height_um.to_string(),
            new.height_um.to_string(),
        );
    }
    if old.corner_radius_um != new.corner_radius_um {
        push_modified(
            entries,
            DiffSection::Canvas,
            "canvas.corner_radius_um",
            old.corner_radius_um.to_string(),
            new.corner_radius_um.to_string(),
        );
    }
    if old.gap_um != new.gap_um {
        push_modified(
            entries,
            DiffSection::Canvas,
            "canvas.gap_um",
            old.gap_um.to_string(),
            new.gap_um.to_string(),
        );
    }
    if old.media_type != new.media_type {
        push_modified(
            entries,
            DiffSection::Canvas,
            "canvas.media_type",
            media_type_str(old.media_type),
            media_type_str(new.media_type),
        );
    }
    if old.orientation != new.orientation {
        push_modified(
            entries,
            DiffSection::Canvas,
            "canvas.orientation",
            old.orientation.degrees().to_string(),
            new.orientation.degrees().to_string(),
        );
    }
}

fn diff_field_eq<T: PartialEq>(
    entries: &mut Vec<DiffEntry>,
    section: DiffSection,
    base_path: &str,
    field: &str,
    old: &T,
    new: &T,
    fmt: impl Fn(&T) -> String,
) {
    if old != new {
        push_modified(
            entries,
            section,
            format!("{base_path}.{field}"),
            fmt(old),
            fmt(new),
        );
    }
}

const fn text_align_str(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
        TextAlign::Justify => "justify",
    }
}

const fn allergen_emphasis_str(emphasis: AllergenEmphasis) -> &'static str {
    match emphasis {
        AllergenEmphasis::Bold => "bold",
        AllergenEmphasis::Underline => "underline",
        AllergenEmphasis::BoldUnderline => "bold_underline",
        AllergenEmphasis::Uppercase => "uppercase",
    }
}

const fn barcode_1d_symbology_str(symbology: Barcode1dSymbology) -> &'static str {
    match symbology {
        Barcode1dSymbology::Gs1128 => "gs1_128",
        Barcode1dSymbology::Itf14 => "itf14",
        Barcode1dSymbology::Ean13 => "ean13",
        Barcode1dSymbology::Code128Raw => "code128_raw",
    }
}

const fn barcode_2d_symbology_str(symbology: Barcode2dSymbology) -> &'static str {
    match symbology {
        Barcode2dSymbology::Gs1DataMatrix => "gs1_datamatrix",
        Barcode2dSymbology::Gs1DigitalLinkQr => "gs1_digital_link_qr",
        Barcode2dSymbology::QrRaw => "qr_raw",
    }
}

const fn dither_mode_str(mode: DitherMode) -> &'static str {
    match mode {
        DitherMode::Threshold => "threshold",
        DitherMode::Atkinson => "atkinson",
        DitherMode::FloydSteinberg => "floyd_steinberg",
    }
}

fn diff_layers(entries: &mut Vec<DiffEntry>, old: &[Layer], new: &[Layer]) {
    let (old_order, old_map) = index_by_key(old, Layer::layer_id);
    let (new_order, new_map) = index_by_key(new, Layer::layer_id);
    let old_indices: BTreeMap<String, usize> = old_map
        .iter()
        .map(|(k, (idx, _))| (k.clone(), *idx))
        .collect();
    let new_indices: BTreeMap<String, usize> = new_map
        .iter()
        .map(|(k, (idx, _))| (k.clone(), *idx))
        .collect();
    let (old_ranks, new_ranks) =
        common_relative_ranks(&old_order, &new_order, &old_indices, &new_indices);

    let all_keys: BTreeSet<&str> = old_map
        .keys()
        .chain(new_map.keys())
        .map(String::as_str)
        .collect();

    for key in all_keys {
        let base_path = format!("layers.{key}");
        match (old_map.get(key), new_map.get(key)) {
            (None, Some((_, after))) => {
                push_added(
                    entries,
                    DiffSection::Layers,
                    base_path,
                    canonical_json_string(after),
                );
            }
            (Some((_, before)), None) => {
                push_removed(
                    entries,
                    DiffSection::Layers,
                    base_path,
                    canonical_json_string(before),
                );
            }
            (Some((old_idx, old_layer)), Some((new_idx, new_layer))) => {
                if old_ranks.get(key) != new_ranks.get(key) {
                    push_reordered(
                        entries,
                        DiffSection::Layers,
                        format!("{base_path}.index"),
                        *old_idx,
                        *new_idx,
                    );
                }
                if old_layer != new_layer {
                    diff_layer_content(entries, &base_path, old_layer, new_layer);
                }
            }
            (None, None) => {}
        }
    }
}

fn diff_layer_content(entries: &mut Vec<DiffEntry>, base_path: &str, old: &Layer, new: &Layer) {
    match (old, new) {
        (Layer::RichText(a), Layer::RichText(b)) => diff_rich_text_layer(entries, base_path, a, b),
        (Layer::Barcode1d(a), Layer::Barcode1d(b)) => {
            diff_barcode_1d_layer(entries, base_path, a, b);
        }
        (Layer::Barcode2d(a), Layer::Barcode2d(b)) => {
            diff_barcode_2d_layer(entries, base_path, a, b);
        }
        (Layer::ShapeBox(a), Layer::ShapeBox(b)) => diff_shape_box_layer(entries, base_path, a, b),
        (Layer::Line(a), Layer::Line(b)) => diff_line_layer(entries, base_path, a, b),
        (Layer::MonochromeGraphic(a), Layer::MonochromeGraphic(b)) => {
            diff_monochrome_graphic_layer(entries, base_path, a, b);
        }
        (Layer::DynamicTable(a), Layer::DynamicTable(b)) => {
            diff_dynamic_table_layer(entries, base_path, a, b);
        }
        _ => {
            push_modified(
                entries,
                DiffSection::Layers,
                base_path,
                canonical_json_string(old),
                canonical_json_string(new),
            );
        }
    }
}

fn diff_inco_formatter(
    entries: &mut Vec<DiffEntry>,
    base_path: &str,
    old: Option<&IncoFormatterConfig>,
    new: Option<&IncoFormatterConfig>,
) {
    let path = format!("{base_path}.inco_formatter");
    match (old, new) {
        (None, None) => {}
        (None, Some(after)) => {
            push_added(
                entries,
                DiffSection::Layers,
                path,
                canonical_json_string(after),
            );
        }
        (Some(before), None) => {
            push_removed(
                entries,
                DiffSection::Layers,
                path,
                canonical_json_string(before),
            );
        }
        (Some(a), Some(b)) => {
            diff_field_eq(
                entries,
                DiffSection::Layers,
                &path,
                "language",
                &a.language,
                &b.language,
                Clone::clone,
            );
            diff_field_eq(
                entries,
                DiffSection::Layers,
                &path,
                "emphasis",
                &a.emphasis,
                &b.emphasis,
                |v| allergen_emphasis_str(*v).to_owned(),
            );
        }
    }
}

fn diff_rich_text_layer(
    entries: &mut Vec<DiffEntry>,
    base_path: &str,
    old: &RichTextLayer,
    new: &RichTextLayer,
) {
    let s = DiffSection::Layers;
    diff_field_eq(
        entries,
        s,
        base_path,
        "x_um",
        &old.x_um,
        &new.x_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "y_um",
        &old.y_um,
        &new.y_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "width_um",
        &old.width_um,
        &new.width_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "height_um",
        &old.height_um,
        &new.height_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "font_family",
        &old.font_family,
        &new.font_family,
        Clone::clone,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "font_size_um",
        &old.font_size_um,
        &new.font_size_um,
        ToString::to_string,
    );
    diff_option_string(
        entries,
        s,
        format!("{base_path}.auto_shrink_min_um"),
        old.auto_shrink_min_um.map(|v| v.to_string()),
        new.auto_shrink_min_um.map(|v| v.to_string()),
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "text_expr",
        &old.text_expr,
        &new.text_expr,
        Clone::clone,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "align",
        &old.align,
        &new.align,
        |v| text_align_str(*v).to_owned(),
    );
    diff_inco_formatter(
        entries,
        base_path,
        old.inco_formatter.as_ref(),
        new.inco_formatter.as_ref(),
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "rotation",
        &old.rotation,
        &new.rotation,
        |v| v.degrees().to_string(),
    );
}

fn diff_gs1_elements(
    entries: &mut Vec<DiffEntry>,
    base_path: &str,
    old: &[Gs1Element],
    new: &[Gs1Element],
) {
    let max_len = old.len().max(new.len());
    for idx in 0..max_len {
        let elem_path = format!("{base_path}.gs1_elements.{idx}");
        match (old.get(idx), new.get(idx)) {
            (None, Some(after)) => {
                push_added(
                    entries,
                    DiffSection::Layers,
                    elem_path,
                    canonical_json_string(after),
                );
            }
            (Some(before), None) => {
                push_removed(
                    entries,
                    DiffSection::Layers,
                    elem_path,
                    canonical_json_string(before),
                );
            }
            (Some(a), Some(b)) => {
                diff_field_eq(
                    entries,
                    DiffSection::Layers,
                    &elem_path,
                    "ai",
                    &a.ai,
                    &b.ai,
                    Clone::clone,
                );
                diff_field_eq(
                    entries,
                    DiffSection::Layers,
                    &elem_path,
                    "expr",
                    &a.expr,
                    &b.expr,
                    Clone::clone,
                );
            }
            (None, None) => {}
        }
    }
}

fn diff_barcode_1d_layer(
    entries: &mut Vec<DiffEntry>,
    base_path: &str,
    old: &Barcode1dLayer,
    new: &Barcode1dLayer,
) {
    let s = DiffSection::Layers;
    diff_field_eq(
        entries,
        s,
        base_path,
        "x_um",
        &old.x_um,
        &new.x_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "y_um",
        &old.y_um,
        &new.y_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "width_um",
        &old.width_um,
        &new.width_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "height_um",
        &old.height_um,
        &new.height_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "symbology",
        &old.symbology,
        &new.symbology,
        |v| barcode_1d_symbology_str(*v).to_owned(),
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "target_module_um",
        &old.target_module_um,
        &new.target_module_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "quiet_zone_modules",
        &old.quiet_zone_modules,
        &new.quiet_zone_modules,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "show_human_readable",
        &old.show_human_readable,
        &new.show_human_readable,
        ToString::to_string,
    );
    diff_option_string(
        entries,
        s,
        format!("{base_path}.data_expr"),
        old.data_expr.clone(),
        new.data_expr.clone(),
    );
    diff_gs1_elements(entries, base_path, &old.gs1_elements, &new.gs1_elements);
    diff_field_eq(
        entries,
        s,
        base_path,
        "rotation",
        &old.rotation,
        &new.rotation,
        |v| v.degrees().to_string(),
    );
}

fn diff_barcode_2d_layer(
    entries: &mut Vec<DiffEntry>,
    base_path: &str,
    old: &Barcode2dLayer,
    new: &Barcode2dLayer,
) {
    let s = DiffSection::Layers;
    diff_field_eq(
        entries,
        s,
        base_path,
        "x_um",
        &old.x_um,
        &new.x_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "y_um",
        &old.y_um,
        &new.y_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "width_um",
        &old.width_um,
        &new.width_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "height_um",
        &old.height_um,
        &new.height_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "symbology",
        &old.symbology,
        &new.symbology,
        |v| barcode_2d_symbology_str(*v).to_owned(),
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "target_module_um",
        &old.target_module_um,
        &new.target_module_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "quiet_zone_modules",
        &old.quiet_zone_modules,
        &new.quiet_zone_modules,
        ToString::to_string,
    );
    diff_option_string(
        entries,
        s,
        format!("{base_path}.data_expr"),
        old.data_expr.clone(),
        new.data_expr.clone(),
    );
    diff_gs1_elements(entries, base_path, &old.gs1_elements, &new.gs1_elements);
    diff_field_eq(
        entries,
        s,
        base_path,
        "rotation",
        &old.rotation,
        &new.rotation,
        |v| v.degrees().to_string(),
    );
}

fn diff_shape_box_layer(
    entries: &mut Vec<DiffEntry>,
    base_path: &str,
    old: &ShapeBoxLayer,
    new: &ShapeBoxLayer,
) {
    let s = DiffSection::Layers;
    diff_field_eq(
        entries,
        s,
        base_path,
        "x_um",
        &old.x_um,
        &new.x_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "y_um",
        &old.y_um,
        &new.y_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "width_um",
        &old.width_um,
        &new.width_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "height_um",
        &old.height_um,
        &new.height_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "stroke_um",
        &old.stroke_um,
        &new.stroke_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "corner_radius_um",
        &old.corner_radius_um,
        &new.corner_radius_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "filled",
        &old.filled,
        &new.filled,
        ToString::to_string,
    );
}

fn diff_line_layer(
    entries: &mut Vec<DiffEntry>,
    base_path: &str,
    old: &LineLayer,
    new: &LineLayer,
) {
    let s = DiffSection::Layers;
    diff_field_eq(
        entries,
        s,
        base_path,
        "x1_um",
        &old.x1_um,
        &new.x1_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "y1_um",
        &old.y1_um,
        &new.y1_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "x2_um",
        &old.x2_um,
        &new.x2_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "y2_um",
        &old.y2_um,
        &new.y2_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "stroke_um",
        &old.stroke_um,
        &new.stroke_um,
        ToString::to_string,
    );
}

fn diff_monochrome_graphic_layer(
    entries: &mut Vec<DiffEntry>,
    base_path: &str,
    old: &MonochromeGraphicLayer,
    new: &MonochromeGraphicLayer,
) {
    let s = DiffSection::Layers;
    diff_field_eq(
        entries,
        s,
        base_path,
        "x_um",
        &old.x_um,
        &new.x_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "y_um",
        &old.y_um,
        &new.y_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "width_um",
        &old.width_um,
        &new.width_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "height_um",
        &old.height_um,
        &new.height_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "asset_ref",
        &old.asset_ref,
        &new.asset_ref,
        Clone::clone,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "dither_mode",
        &old.dither_mode,
        &new.dither_mode,
        |v| dither_mode_str(*v).to_owned(),
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "rotation",
        &old.rotation,
        &new.rotation,
        |v| v.degrees().to_string(),
    );
}

fn diff_table_columns(
    entries: &mut Vec<DiffEntry>,
    base_path: &str,
    old: &[TableColumn],
    new: &[TableColumn],
) {
    let s = DiffSection::Layers;
    let max_len = old.len().max(new.len());
    for idx in 0..max_len {
        let col_path = format!("{base_path}.columns.{idx}");
        match (old.get(idx), new.get(idx)) {
            (None, Some(after)) => {
                push_added(entries, s, col_path, canonical_json_string(after));
            }
            (Some(before), None) => {
                push_removed(entries, s, col_path, canonical_json_string(before));
            }
            (Some(a), Some(b)) => {
                diff_field_eq(
                    entries,
                    s,
                    &col_path,
                    "header",
                    &a.header,
                    &b.header,
                    Clone::clone,
                );
                diff_field_eq(
                    entries,
                    s,
                    &col_path,
                    "field",
                    &a.field,
                    &b.field,
                    Clone::clone,
                );
                diff_field_eq(
                    entries,
                    s,
                    &col_path,
                    "width_um",
                    &a.width_um,
                    &b.width_um,
                    ToString::to_string,
                );
                diff_field_eq(entries, s, &col_path, "align", &a.align, &b.align, |v| {
                    text_align_str(*v).to_owned()
                });
            }
            (None, None) => {}
        }
    }
}

fn diff_dynamic_table_layer(
    entries: &mut Vec<DiffEntry>,
    base_path: &str,
    old: &DynamicTableLayer,
    new: &DynamicTableLayer,
) {
    let s = DiffSection::Layers;
    diff_field_eq(
        entries,
        s,
        base_path,
        "x_um",
        &old.x_um,
        &new.x_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "y_um",
        &old.y_um,
        &new.y_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "width_um",
        &old.width_um,
        &new.width_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "height_um",
        &old.height_um,
        &new.height_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "source_var",
        &old.source_var,
        &new.source_var,
        Clone::clone,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "row_height_um",
        &old.row_height_um,
        &new.row_height_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "header_height_um",
        &old.header_height_um,
        &new.header_height_um,
        ToString::to_string,
    );
    diff_field_eq(
        entries,
        s,
        base_path,
        "stroke_um",
        &old.stroke_um,
        &new.stroke_um,
        ToString::to_string,
    );
    diff_table_columns(entries, base_path, &old.columns, &new.columns);
}
