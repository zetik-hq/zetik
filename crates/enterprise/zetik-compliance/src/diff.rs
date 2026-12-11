//! Compliance structural diff with exact `i64` micrometer bounding boxes.

// Rust guideline compliant 2026-12-10

use zetik_ir::{
    DiffEntry, DiffKind, DiffSection, FragmentResolver, LabelDocument, Layer, structural_diff,
};

use crate::error::ComplianceError;

/// Axis-aligned label region in integer micrometers (`µm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BoundingBoxUm {
    /// Left edge in micrometers.
    pub x_um: i64,
    /// Top edge in micrometers.
    pub y_um: i64,
    /// Width in micrometers.
    pub width_um: i64,
    /// Height in micrometers.
    pub height_um: i64,
}

impl BoundingBoxUm {
    /// Returns the declared layout box of `layer`, before rotation.
    ///
    /// A line layer is boxed by its endpoints, and a polygon layer by its vertices,
    /// padded by half the stroke, rounded up, on every side.
    #[must_use]
    pub fn of_layer(layer: &Layer) -> Self {
        let (x_um, y_um, width_um, height_um) = match layer {
            Layer::RichText(l) => (l.x_um, l.y_um, l.width_um, l.height_um),
            Layer::Barcode1d(l) => (l.x_um, l.y_um, l.width_um, l.height_um),
            Layer::Barcode2d(l) => (l.x_um, l.y_um, l.width_um, l.height_um),
            Layer::ShapeBox(l) => (l.x_um, l.y_um, l.width_um, l.height_um),
            Layer::MonochromeGraphic(l) => (l.x_um, l.y_um, l.width_um, l.height_um),
            Layer::DynamicTable(l) => (l.x_um, l.y_um, l.width_um, l.height_um),
            Layer::Line(l) => {
                let pad = l.stroke_um.max(0).saturating_add(1) / 2;
                let left = l.x1_um.min(l.x2_um).saturating_sub(pad);
                let top = l.y1_um.min(l.y2_um).saturating_sub(pad);
                let right = l.x1_um.max(l.x2_um).saturating_add(pad);
                let bottom = l.y1_um.max(l.y2_um).saturating_add(pad);
                (
                    left,
                    top,
                    right.saturating_sub(left),
                    bottom.saturating_sub(top),
                )
            }
            Layer::Polygon(l) => {
                let pad = l.stroke_um.max(0).saturating_add(1) / 2;
                let xs = l.points.iter().map(|p| p.x_um);
                let ys = l.points.iter().map(|p| p.y_um);
                let left = xs.clone().min().unwrap_or(0).saturating_sub(pad);
                let top = ys.clone().min().unwrap_or(0).saturating_sub(pad);
                let right = xs.max().unwrap_or(0).saturating_add(pad);
                let bottom = ys.max().unwrap_or(0).saturating_add(pad);
                (
                    left,
                    top,
                    right.saturating_sub(left),
                    bottom.saturating_sub(top),
                )
            }
        };
        Self {
            x_um,
            y_um,
            width_um,
            height_um,
        }
    }

    /// Returns the smallest box enclosing both `self` and `other`.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        let left = self.x_um.min(other.x_um);
        let top = self.y_um.min(other.y_um);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        Self {
            x_um: left,
            y_um: top,
            width_um: right.saturating_sub(left),
            height_um: bottom.saturating_sub(top),
        }
    }

    const fn right(self) -> i64 {
        self.x_um.saturating_add(self.width_um)
    }

    const fn bottom(self) -> i64 {
        self.y_um.saturating_add(self.height_um)
    }
}

/// Regulatory meaning of one structural change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum ChangeCategory {
    /// Position, size, stroke, or rotation of a layer.
    Geometry,
    /// Printed text or table header content.
    Text,
    /// Computed DSL formula.
    Formula,
    /// EU INCO allergen detection language or emphasis.
    AllergenEmphasis,
    /// GS1 Application Identifier binding or Digital Link domain.
    Gs1Binding,
    /// Barcode symbology, payload expression, or quiet zone.
    Barcode,
    /// RFID / EPC encoding configuration.
    Rfid,
    /// Multilingual translation dictionary entry.
    Translation,
    /// ERP input variable declaration.
    Variable,
    /// Master Fragment pin, offset, or binding.
    MasterFragment,
    /// Physical canvas geometry or media.
    Canvas,
    /// Root document metadata.
    Document,
    /// Layer added, removed, retyped, or reordered.
    LayerStructure,
    /// Any other visual attribute such as font family or alignment.
    Style,
    /// Ink channel of a layer, such as a switch from black to a red spot ribbon.
    InkChannel,
}

impl ChangeCategory {
    /// Returns a stable `snake_case` label for reports.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Geometry => "geometry",
            Self::Text => "text",
            Self::Formula => "formula",
            Self::AllergenEmphasis => "allergen_emphasis",
            Self::Gs1Binding => "gs1_binding",
            Self::Barcode => "barcode",
            Self::Rfid => "rfid",
            Self::Translation => "translation",
            Self::Variable => "variable",
            Self::MasterFragment => "master_fragment",
            Self::Canvas => "canvas",
            Self::Document => "document",
            Self::LayerStructure => "layer_structure",
            Self::Style => "style",
            Self::InkChannel => "ink_channel",
        }
    }
}

/// One classified change between two resolved label revisions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplianceChange {
    /// Regulatory classification of the change.
    pub category: ChangeCategory,
    /// Document section the change belongs to.
    pub section: DiffSection,
    /// Added, removed, modified, or reordered.
    pub kind: DiffKind,
    /// Dot-separated path such as `layers.title.x_um`.
    pub path: String,
    /// Resolved `layer_id` for layer changes, such as `batch/lot`.
    pub layer_id: Option<String>,
    /// Canonical value before the change.
    pub before: Option<String>,
    /// Canonical value after the change.
    pub after: Option<String>,
    /// Union of the old and new label regions touched by the change.
    pub bounding_box: Option<BoundingBoxUm>,
}

/// Ordered list of classified changes between two label revisions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ComplianceDiff {
    changes: Vec<ComplianceChange>,
}

impl ComplianceDiff {
    /// Borrows the ordered changes.
    #[must_use]
    pub fn changes(&self) -> &[ComplianceChange] {
        &self.changes
    }

    /// Returns `true` when both revisions are structurally identical.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Returns the number of changes.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.changes.len()
    }

    /// Returns the union of every change bounding box, if any change has one.
    #[must_use]
    pub fn changed_region(&self) -> Option<BoundingBoxUm> {
        self.changes
            .iter()
            .filter_map(|change| change.bounding_box)
            .reduce(BoundingBoxUm::union)
    }
}

/// Diffs two label revisions after resolving their Master Fragments.
///
/// Fragment inclusion changes (pin, offset, bindings) come first, boxed by every
/// resolved layer under the alias. Every other change is computed on the flattened
/// documents, so an edit inside a fragment is reported on its resolved `<alias>/<id>`
/// layer. All coordinates are `i64` micrometers.
///
/// Text edits are boxed by their layer. Formula, variable, RFID, translation, and
/// document changes carry no box: locating them would mean tracing which layer
/// expressions read the changed name, which this diff does not do yet. Reviewers see
/// them as unboxed rows instead of a highlighted label region.
///
/// # Errors
/// Returns [`ComplianceError::InvalidDocument`] when either revision fails fragment resolution.
pub fn compliance_diff(
    old: &LabelDocument,
    new: &LabelDocument,
    resolver: &(impl FragmentResolver + ?Sized),
) -> Result<ComplianceDiff, ComplianceError> {
    let resolve = |doc: &LabelDocument| {
        doc.resolve_fragments(resolver)
            .map_err(|err| ComplianceError::InvalidDocument(err.to_string()))
    };
    let old_flat = resolve(old)?;
    let new_flat = resolve(new)?;
    let ctx = Context {
        old: &old_flat,
        new: &new_flat,
        old_aliases: old.fragments.iter().map(|f| f.alias.as_str()).collect(),
        new_aliases: new.fragments.iter().map(|f| f.alias.as_str()).collect(),
    };

    let fragment_entries = structural_diff(old, new)
        .into_entries()
        .into_iter()
        .filter(|entry| entry.section == DiffSection::Fragments);
    let flat_entries = structural_diff(&old_flat, &new_flat).into_entries();

    let changes = fragment_entries
        .chain(flat_entries)
        .map(|entry| ctx.classify(entry))
        .collect();
    Ok(ComplianceDiff { changes })
}

struct Context<'a> {
    old: &'a LabelDocument,
    new: &'a LabelDocument,
    old_aliases: Vec<&'a str>,
    new_aliases: Vec<&'a str>,
}

impl Context<'_> {
    fn classify(&self, entry: DiffEntry) -> ComplianceChange {
        let (category, layer_id, bounding_box) = match entry.section {
            DiffSection::Layers => self.classify_layer(&entry),
            DiffSection::Fragments => (
                ChangeCategory::MasterFragment,
                None,
                self.fragment_box(&entry.path),
            ),
            DiffSection::Canvas => (ChangeCategory::Canvas, None, Some(self.canvas_box())),
            DiffSection::Computed => (ChangeCategory::Formula, None, None),
            DiffSection::Variables => (ChangeCategory::Variable, None, None),
            DiffSection::Rfid => (ChangeCategory::Rfid, None, None),
            DiffSection::Translations => (ChangeCategory::Translation, None, None),
            DiffSection::Document => (ChangeCategory::Document, None, None),
        };
        ComplianceChange {
            category,
            section: entry.section,
            kind: entry.kind,
            path: entry.path,
            layer_id,
            before: entry.before,
            after: entry.after,
            bounding_box,
        }
    }

    fn classify_layer(
        &self,
        entry: &DiffEntry,
    ) -> (ChangeCategory, Option<String>, Option<BoundingBoxUm>) {
        let rest = entry.path.strip_prefix("layers.").unwrap_or(&entry.path);
        let old_layer = find_layer(self.old, rest);
        let new_layer = find_layer(self.new, rest);
        let Some(layer_id) = old_layer.or(new_layer).map(Layer::layer_id) else {
            return (ChangeCategory::LayerStructure, None, None);
        };
        let field = rest[layer_id.len()..].strip_prefix('.').unwrap_or("");
        let bounding_box = old_layer
            .map(BoundingBoxUm::of_layer)
            .into_iter()
            .chain(new_layer.map(BoundingBoxUm::of_layer))
            .reduce(BoundingBoxUm::union);
        (
            layer_field_category(entry.kind, field),
            Some(layer_id.to_owned()),
            bounding_box,
        )
    }

    fn fragment_box(&self, path: &str) -> Option<BoundingBoxUm> {
        let rest = path.strip_prefix("fragments.")?;
        let alias = self
            .old_aliases
            .iter()
            .chain(&self.new_aliases)
            .filter(|alias| key_matches(rest, alias))
            .max_by_key(|alias| alias.len())?;
        let prefix = format!("{alias}/");
        self.old
            .layers
            .iter()
            .chain(&self.new.layers)
            .filter(|layer| layer.layer_id().starts_with(&prefix))
            .map(BoundingBoxUm::of_layer)
            .reduce(BoundingBoxUm::union)
    }

    fn canvas_box(&self) -> BoundingBoxUm {
        let of = |doc: &LabelDocument| BoundingBoxUm {
            x_um: 0,
            y_um: 0,
            width_um: doc.canvas.width_um,
            height_um: doc.canvas.height_um,
        };
        of(self.old).union(of(self.new))
    }
}

/// `rest` names `key` itself or one of its fields.
fn key_matches(rest: &str, key: &str) -> bool {
    rest.strip_prefix(key)
        .is_some_and(|tail| tail.is_empty() || tail.starts_with('.'))
}

/// Finds the layer whose id is the longest key prefix of `rest`.
fn find_layer<'a>(doc: &'a LabelDocument, rest: &str) -> Option<&'a Layer> {
    doc.layers
        .iter()
        .filter(|layer| key_matches(rest, layer.layer_id()))
        .max_by_key(|layer| layer.layer_id().len())
}

fn layer_field_category(kind: DiffKind, field: &str) -> ChangeCategory {
    if field.is_empty() || field == "index" || kind == DiffKind::Reordered {
        return ChangeCategory::LayerStructure;
    }
    let first = field.split('.').next().unwrap_or(field);
    let last = field.rsplit('.').next().unwrap_or(field);
    match first {
        "inco_formatter" => ChangeCategory::AllergenEmphasis,
        "gs1_elements" | "digital_link_domain" => ChangeCategory::Gs1Binding,
        "text_expr" => ChangeCategory::Text,
        "ink_channel" => ChangeCategory::InkChannel,
        "columns" if last == "header" => ChangeCategory::Text,
        "data_expr" | "symbology" | "quiet_zone_modules" | "show_human_readable" => {
            ChangeCategory::Barcode
        }
        _ if last.ends_with("_um") || last == "rotation" => ChangeCategory::Geometry,
        _ => ChangeCategory::Style,
    }
}
