//! Decompiler: commands and print density in, IR document and import report out.
//!
//! Every resolved element becomes native IR layers when the IR can express it exactly.
//! An element the IR cannot express (it is clipped by the label edge, it inverts a
//! barcode, its barcode module is below the normative minimum, ...) becomes one raster
//! layer that covers only the element: a raster fallback, cut out of the reference raster
//! and listed in the report.
//!
//! The only inverting IR layer is reverse text. A reverse box is imported as the set of
//! black rectangles it leaves on the label. Reverse text over boxes is a reverse text
//! layer. A reverse box over a text that touches nothing else is the box followed by the
//! same text in reverse.
//!
//! Layers composite by darkening, so a raster fallback is exact as long as no native layer
//! is black where the label is white. A reverse fallback therefore takes over the area it
//! inverts: boxes lose that area and other elements under it fall back too.
//!
//! A stream-embedded image (`^GF`, `^XG`) is a graphic layer of its own and is reported
//! apart from fallbacks. A `^FN` field becomes a string variable and a serialized field a
//! counter reference; a variable field is never frozen into a raster.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zetik_ir::{
    Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology, Canvas, DitherMode,
    DocumentId, Gs1Element, InkChannel, IrVersion, LabelDocument, Layer, LineLayer, MediaType,
    MonochromeGraphicLayer, Orientation, RichTextLayer, ShapeBoxLayer, TextAlign, VariableSpec,
};
use zetik_render::{Bitmap1Bit, DotRect, ResolvedAsset, ThermalHeadProfile};

use crate::comparator::{EquivalenceVerdict, Tolerances};
use crate::error::MigrateError;
use crate::field::{
    Binding, Element, ElementKind, LabelSize, LegacyCounter, Shape, SkipReason, SkippedCommand,
    TEXT_FAMILY, dots_to_um, ink_rects, resolve_observed, text_ascender_dots, text_descender_dots,
};
use crate::interpreter::draw;
use crate::language::LegacyLanguage;
use crate::parser::{LegacyStream, SUPPORT_MATRIX_VERSION};

/// Options of one legacy import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportOptions {
    /// Print density the legacy stream was written for.
    pub profile: ThermalHeadProfile,
    /// Identifier given to the imported document.
    pub document_id: DocumentId,
    /// `true` to refuse a stream that holds a command outside the support matrix.
    pub strict: bool,
    /// Tolerances of the equivalence verdict.
    pub tolerances: Tolerances,
}

impl ImportOptions {
    /// Creates lenient options for 203 dpi with the default tolerances.
    #[must_use]
    pub const fn new(document_id: DocumentId) -> Self {
        Self {
            profile: ThermalHeadProfile::Dpi203,
            document_id,
            strict: false,
            tolerances: Tolerances::STARTING,
        }
    }

    /// Sets the print density the legacy stream was written for.
    #[must_use]
    pub const fn with_profile(mut self, profile: ThermalHeadProfile) -> Self {
        self.profile = profile;
        self
    }

    /// Turns strict mode on or off.
    ///
    /// In strict mode the first command outside the support matrix is an error. In
    /// lenient mode, the default, it is skipped and marks the label incomplete.
    #[must_use]
    pub const fn with_strict(mut self, strict: bool) -> Self {
        self.strict = strict;
        self
    }

    /// Sets the tolerances of the equivalence verdict.
    #[must_use]
    pub const fn with_tolerances(mut self, tolerances: Tolerances) -> Self {
        self.tolerances = tolerances;
        self
    }
}

/// One legacy element imported as native IR layers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeElement {
    /// Kind of the legacy element.
    pub kind: ElementKind,
    /// Identifiers of the IR layers that draw the element.
    ///
    /// Empty when a later reverse field erased the element completely.
    pub layer_ids: Vec<String>,
    /// Byte offset in the source of the command that draws the element.
    pub offset: usize,
    /// One-based source line of that command.
    pub line: u32,
}

/// One legacy element imported as a raster layer because the IR cannot express it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RasterFallback {
    /// Kind of the legacy element.
    pub kind: ElementKind,
    /// Legacy command that draws the element, such as `^GB` or `^BC`.
    pub command: String,
    /// Why the element has no native equivalent.
    pub reason: String,
    /// Identifier of the graphic layer that holds the raster.
    pub layer_id: String,
    /// Asset reference of the raster, a key of [`Import::assets`].
    pub asset_ref: String,
    /// Area the raster covers, in dots: the element bounds clipped to the label.
    pub bounds: DotRect,
    /// Byte offset in the source of the command that draws the element.
    pub offset: usize,
    /// One-based source line of that command.
    pub line: u32,
}

/// One image the legacy stream carries itself, imported as a graphic layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddedImage {
    /// Legacy command that draws the image, such as `^GF` or `^XG`.
    pub command: String,
    /// Identifier of the graphic layer that holds the image.
    pub layer_id: String,
    /// Asset reference of the image, a key of [`Import::assets`].
    pub asset_ref: String,
    /// Area the image covers, in dots.
    pub bounds: DotRect,
    /// Byte offset in the source of the command that draws the image.
    pub offset: usize,
    /// One-based source line of that command.
    pub line: u32,
}

/// How an imported variable gets its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariableKind {
    /// String supplied per print, from a `^FN` field.
    String,
    /// Reference to a counter pool, from a serialized field.
    Counter,
}

/// One variable the import declared in the document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedVariable {
    /// Name of the variable in the document.
    pub name: String,
    /// How the variable gets its value.
    pub kind: VariableKind,
    /// Legacy command that makes the field variable: `^FN`, `^SN` or `^SF`. For a variable
    /// found by comparing the streams of a batch, the command that prints the field.
    pub command: String,
    /// Field number, for a `^FN` variable.
    pub field_number: Option<u32>,
    /// Data the legacy stream prints for the field, when it carries some.
    pub sample: Option<String>,
    /// Legacy serialization settings, for a counter.
    pub counter: Option<LegacyCounter>,
    /// Identifiers of the layers that print the variable.
    pub layer_ids: Vec<String>,
    /// Byte offset in the source of the first field that uses the variable.
    pub offset: usize,
    /// One-based source line of that field.
    pub line: u32,
}

/// Report of one legacy import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    /// Print density used for the import, in dots per inch.
    pub dpi: u16,
    /// Label width in dots.
    pub width_dots: i64,
    /// Label height in dots.
    pub height_dots: i64,
    /// `true` when the width was inferred because the stream has no `^PW`.
    pub width_inferred: bool,
    /// `true` when the height was inferred because the stream has no `^LL`.
    pub height_inferred: bool,
    /// `true` when at least one command was skipped: the document misses part of the label.
    pub incomplete: bool,
    /// Elements imported as native layers, in drawing order.
    ///
    /// Embedded images are listed here and in `embedded_images`; raster fallbacks are not.
    pub native_elements: Vec<NativeElement>,
    /// Elements imported as raster layers because the IR cannot express them.
    pub raster_fallbacks: Vec<RasterFallback>,
    /// Images the stream carries itself, imported as graphic layers.
    pub embedded_images: Vec<EmbeddedImage>,
    /// Variables declared in the document, in drawing order.
    pub variables: Vec<ImportedVariable>,
    /// Commands left out of the document, in source order.
    pub skipped_commands: Vec<SkippedCommand>,
    /// Version of the support matrix the import was made with.
    pub support_matrix_version: String,
    /// Equivalence verdict with the result per layer.
    ///
    /// Filled by [`import`](crate::import); `None` when the document was not compared
    /// with the legacy stream.
    #[serde(default)]
    pub verdict: Option<EquivalenceVerdict>,
}

/// Result of one legacy import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    /// Native IR document.
    pub document: LabelDocument,
    /// What was imported and what was skipped.
    pub report: ImportReport,
    /// Rasters of the graphic layers, by asset reference.
    ///
    /// The map is an asset resolver for `zetik_render::prepare_label`. Each raster has
    /// exactly the dot size of its layer at the import print density.
    pub assets: BTreeMap<String, ResolvedAsset>,
}

/// Maps a parsed legacy stream to a native IR document and an import report.
///
/// # Examples
///
/// ```
/// use zetik_ir::DocumentId;
/// use zetik_migrate::{ImportOptions, decompile, parse_zpl};
///
/// let stream = parse_zpl(b"^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ");
/// let options = ImportOptions::new(DocumentId::from_bytes([1; 16]));
/// let import = decompile(&stream, &options)?;
/// assert_eq!(import.document.layers.len(), 1);
/// assert!(!import.report.incomplete);
/// # Ok::<(), zetik_migrate::MigrateError>(())
/// ```
///
/// # Errors
///
/// Returns [`MigrateError::EmptyLabel`] when the stream declares no size and draws
/// nothing, [`MigrateError::LabelSizeOutOfRange`] when a dimension exceeds 32 000 dots,
/// [`MigrateError::RasterAreaOutOfRange`] when the label covers more than 64 000 000 dots,
/// and [`MigrateError::CoordinateOverflow`] when a coordinate does not fit micrometers.
/// In strict mode, returns [`MigrateError::UnknownCommand`] for the first command outside
/// the support matrix.
pub fn decompile(stream: &LegacyStream, options: &ImportOptions) -> Result<Import, MigrateError> {
    decompile_observed(stream, options, &BTreeMap::new())
}

/// Decompiles a stream like [`decompile`] with the fields of `observed` as variables.
///
/// `observed` maps the byte offset of a data command to the one-based rank of its field;
/// see [`resolve_observed`]. Such a field becomes the string variable `field_<rank>`.
pub(crate) fn decompile_observed(
    stream: &LegacyStream,
    options: &ImportOptions,
    observed: &BTreeMap<usize, u32>,
) -> Result<Import, MigrateError> {
    if options.strict
        && let Some(unknown) = stream.unsupported().next()
    {
        return Err(MigrateError::UnknownCommand {
            name: unknown.name.clone(),
            offset: unknown.offset,
            line: unknown.line,
        });
    }
    let profile = options.profile;
    let resolved = resolve_observed(stream, profile, observed);
    let size = resolved.label_size()?;
    let mut builder = Builder {
        scale: Scale::new(profile, size)?,
        items: Vec::new(),
        skipped: resolved.skipped,
        counters: 0,
        reversed_texts: Vec::new(),
    };
    for element in &resolved.elements {
        builder.add(element, command_name(stream, element));
    }
    builder.skipped.sort_by_key(|s| s.offset);

    // Fallbacks are cut out of the label as the legacy stream prints it, without the
    // variable fields: their data changes per print.
    let has_fallback = builder
        .items
        .iter()
        .any(|item| matches!(item.body, Body::Fallback { .. }));
    let fixed_raster = if has_fallback {
        let fixed = resolved.elements.iter().filter(|e| e.binding.is_none());
        Some(draw(fixed, size)?)
    } else {
        None
    };

    let mut output = Output {
        counters: BTreeMap::new(),
        layers: Vec::new(),
        assets: BTreeMap::new(),
        variables: BTreeMap::new(),
        report: ImportReport {
            dpi: profile.dpi(),
            width_dots: size.width_dots,
            height_dots: size.height_dots,
            width_inferred: size.width_inferred,
            height_inferred: size.height_inferred,
            incomplete: !builder.skipped.is_empty(),
            native_elements: Vec::new(),
            raster_fallbacks: Vec::new(),
            embedded_images: Vec::new(),
            variables: Vec::new(),
            skipped_commands: Vec::new(),
            support_matrix_version: SUPPORT_MATRIX_VERSION.to_owned(),
            verdict: None,
        },
    };
    for item in &builder.items {
        output.emit(&builder.scale, item, fixed_raster.as_ref())?;
    }
    let Output {
        layers,
        assets,
        variables,
        mut report,
        ..
    } = output;
    report.skipped_commands = builder.skipped;

    let document = LabelDocument {
        ir_version: IrVersion::V1_0,
        id: options.document_id,
        canvas: Canvas {
            width_um: builder.scale.canvas_width_um,
            height_um: builder.scale.canvas_height_um,
            corner_radius_um: 0,
            gap_um: 0,
            media_type: MediaType::DirectThermal,
            orientation: Orientation::Deg0,
        },
        variables,
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers,
    };
    Ok(Import {
        document,
        report,
        assets,
    })
}

/// What the import has produced so far: layers, assets, variables and the report.
struct Output {
    /// Number of layer groups emitted per identifier prefix.
    counters: BTreeMap<&'static str, u32>,
    layers: Vec<Layer>,
    assets: BTreeMap<String, ResolvedAsset>,
    variables: BTreeMap<String, VariableSpec>,
    report: ImportReport,
}

impl Output {
    /// Emits the layers of `item` and records it in the report.
    ///
    /// `fixed_raster` is the label without its variable fields; fallbacks are cut out
    /// of it.
    fn emit(
        &mut self,
        scale: &Scale,
        item: &Item,
        fixed_raster: Option<&Bitmap1Bit>,
    ) -> Result<(), MigrateError> {
        let prefix = match item.body {
            Body::Fallback { .. } => "fallback",
            _ => kind_prefix(item.kind),
        };
        let counter = self.counters.entry(prefix).or_insert(0);
        *counter += 1;
        let base_id = format!("{prefix}_{counter}");
        let asset_ref = format!("{ASSET_PREFIX}{base_id}");
        let item_layers = scale.layers(item, &base_id)?;
        let layer_ids: Vec<String> = item_layers
            .iter()
            .map(|layer| layer.layer_id().to_owned())
            .collect();
        let native = NativeElement {
            kind: item.kind,
            layer_ids,
            offset: item.offset,
            line: item.line,
        };
        match &item.body {
            Body::Fallback { region, reason } => {
                let raster = fixed_raster
                    .map_or_else(|| Bitmap1Bit::new(1, 1), |fixed| crop(fixed, *region));
                let raster = raster.map_err(|err| MigrateError::Raster {
                    reason: err.to_string(),
                })?;
                self.assets
                    .insert(asset_ref.clone(), ResolvedAsset::Bitmap1Bit(raster));
                self.report.raster_fallbacks.push(RasterFallback {
                    kind: item.kind,
                    command: item.command.clone(),
                    reason: reason.clone(),
                    layer_id: base_id,
                    asset_ref,
                    bounds: *region,
                    offset: item.offset,
                    line: item.line,
                });
            }
            Body::Graphic { rect, bitmap } => {
                self.assets
                    .insert(asset_ref.clone(), ResolvedAsset::Bitmap1Bit(bitmap.clone()));
                self.report.embedded_images.push(EmbeddedImage {
                    command: item.command.clone(),
                    layer_id: base_id,
                    asset_ref,
                    bounds: *rect,
                    offset: item.offset,
                    line: item.line,
                });
                self.report.native_elements.push(native);
            }
            Body::Rects { .. } | Body::Text { .. } | Body::Barcode { .. } | Body::Matrix { .. } => {
                if let Some(variable) = &item.variable {
                    self.variables
                        .insert(variable.name.clone(), variable.spec());
                    declare(
                        &mut self.report.variables,
                        variable,
                        item,
                        &native.layer_ids,
                    );
                }
                self.report.native_elements.push(native);
            }
        }
        self.layers.extend(item_layers);
        Ok(())
    }
}

/// Prefix of the asset references the import creates.
const ASSET_PREFIX: &str = "legacy/";
/// Most dots the ink of a text may start left of its field origin and stay native.
const MAX_LEFT_OVERHANG_DOTS: i64 = 1;

/// Turns `rect`, relative to a text position, clockwise by `rotation` around `anchor`.
fn turned(rect: DotRect, anchor: (i64, i64), rotation: Orientation) -> DotRect {
    let (right, bottom) = (rect.x + rect.width, rect.y + rect.height);
    let (x, y, width, height) = match rotation {
        Orientation::Deg0 => (rect.x, rect.y, rect.width, rect.height),
        Orientation::Deg90 => (-bottom, rect.x, rect.height, rect.width),
        Orientation::Deg180 => (-right, -bottom, rect.width, rect.height),
        Orientation::Deg270 => (rect.y, -right, rect.height, rect.width),
    };
    DotRect::new(anchor.0 + x, anchor.1 + y, width, height)
}

/// Returns `rect` relative to `anchor` as it was before the turn [`turned`] applies.
fn upright(rect: DotRect, anchor: (i64, i64), rotation: Orientation) -> DotRect {
    let rect = DotRect::new(
        rect.x - anchor.0,
        rect.y - anchor.1,
        rect.width,
        rect.height,
    );
    let back = match rotation {
        Orientation::Deg90 => Orientation::Deg270,
        Orientation::Deg270 => Orientation::Deg90,
        same => same,
    };
    turned(rect, (0, 0), back)
}

/// Adds `variable` to the report, or adds the layers to its existing entry.
fn declare(
    entries: &mut Vec<ImportedVariable>,
    variable: &Variable,
    item: &Item,
    layer_ids: &[String],
) {
    let sample = Some(variable.sample.clone()).filter(|sample| !sample.is_empty());
    if let Some(entry) = entries.iter_mut().find(|e| e.name == variable.name) {
        entry.layer_ids.extend_from_slice(layer_ids);
        if entry.sample.is_none() {
            entry.sample = sample;
        }
        return;
    }
    let (kind, command, field_number, counter) = match &variable.binding {
        Binding::FieldNumber(number) => (VariableKind::String, "^FN", Some(*number), None),
        // Named after the command that prints the field: no command makes it variable.
        Binding::Observed(_) => (VariableKind::String, item.command.as_str(), None, None),
        Binding::Counter(counter) => (
            VariableKind::Counter,
            if counter.mask.is_some() { "^SF" } else { "^SN" },
            None,
            Some(counter.clone()),
        ),
    };
    entries.push(ImportedVariable {
        name: variable.name.clone(),
        kind,
        command: command.to_owned(),
        field_number,
        sample,
        counter,
        layer_ids: layer_ids.to_vec(),
        offset: item.offset,
        line: item.line,
    });
}

/// Copies the dots of `region` out of `raster`.
fn crop(raster: &Bitmap1Bit, region: DotRect) -> Result<Bitmap1Bit, zetik_render::RenderError> {
    let width = u32::try_from(region.width).unwrap_or(0);
    let height = u32::try_from(region.height).unwrap_or(0);
    let mut out = Bitmap1Bit::new(width, height)?;
    for y in 0..region.height {
        for x in 0..region.width {
            if raster.get_dot(region.x + x, region.y + y) {
                out.set_dot(x, y, true);
            }
        }
    }
    Ok(out)
}

const fn kind_prefix(kind: ElementKind) -> &'static str {
    match kind {
        ElementKind::Text => "text",
        ElementKind::Line => "line",
        ElementKind::Box => "box",
        ElementKind::ReverseArea => "reverse",
        ElementKind::Barcode => "barcode",
        ElementKind::Matrix => "matrix",
        ElementKind::Graphic => "graphic",
    }
}

/// What an accepted element draws.
#[derive(Debug, Clone)]
enum Body {
    /// Box or line. `ink` is the set of disjoint rectangles still black; `pristine` tells
    /// whether it is still exactly the original `^GB` shape.
    Rects {
        rect: DotRect,
        thickness: i64,
        ink: Vec<DotRect>,
        pristine: bool,
    },
    /// Text laid out in the layer box `frame`.
    Text {
        frame: DotRect,
        rotation: Orientation,
        height_dots: i64,
        text: String,
        /// Whether the glyphs invert the dots that earlier items drew.
        reverse: bool,
    },
    /// Barcode whose layer box `frame` includes both quiet zones.
    Barcode {
        frame: DotRect,
        module_dots: i64,
        symbology: Barcode1dSymbology,
        data: String,
        gs1: Vec<(String, String)>,
        /// Whether the layer writes the human-readable line under the bars.
        readable: bool,
    },
    /// Matrix barcode whose layer box `frame` includes the quiet zone on all four sides.
    Matrix {
        frame: DotRect,
        module_dots: i64,
        symbology: Barcode2dSymbology,
        data: String,
        gs1: Vec<(String, String)>,
    },
    /// Stream-embedded image that covers `rect`.
    Graphic { rect: DotRect, bitmap: Bitmap1Bit },
    /// Raster fallback that covers `region`, for an element the IR cannot express.
    Fallback { region: DotRect, reason: String },
}

/// Variable bound to one imported field.
#[derive(Debug, Clone)]
struct Variable {
    name: String,
    binding: Binding,
    /// Data the legacy stream prints for the field; empty when it carries none.
    sample: String,
}

impl Variable {
    fn spec(&self) -> VariableSpec {
        match &self.binding {
            Binding::FieldNumber(_) | Binding::Observed(_) => VariableSpec::String {
                regex: None,
                max_length: None,
            },
            Binding::Counter(_) => VariableSpec::CounterRef {
                pool_id: format!("legacy_{}", self.name),
            },
        }
    }
}

/// One element accepted for import.
#[derive(Debug, Clone)]
struct Item {
    kind: ElementKind,
    offset: usize,
    line: u32,
    command: String,
    /// Dots the element can blacken, clipped to the label.
    region: DotRect,
    variable: Option<Variable>,
    body: Body,
}

impl Item {
    /// Rectangles that cover every dot the item may blacken.
    fn cover(&self) -> Vec<DotRect> {
        match &self.body {
            Body::Rects { ink, .. } => ink.clone(),
            Body::Text { frame, .. } | Body::Barcode { frame, .. } | Body::Matrix { frame, .. } => {
                vec![*frame]
            }
            Body::Graphic { rect, .. } => vec![*rect],
            Body::Fallback { region, .. } => vec![*region],
        }
    }
}

struct Builder {
    scale: Scale,
    items: Vec<Item>,
    skipped: Vec<SkippedCommand>,
    /// Number of counter variables named so far.
    counters: u32,
    /// Texts a reverse box inverts, to list right after that box.
    reversed_texts: Vec<Item>,
}

impl Builder {
    fn add(&mut self, element: &Element, command: String) {
        let region = clip(element.bounds(), self.label());
        if matches!(element.shape, Shape::Graphic { opaque: true, .. }) {
            self.give_way(region, "an image drawn over it replaces its dots");
        }
        let (body, variable) = match (self.body(element), &element.binding) {
            (Ok(body), binding) => (body, binding.clone().map(|b| self.variable(element, b))),
            (Err(detail), None) if region.width > 0 && region.height > 0 => {
                if element.reverse {
                    self.give_way(
                        region,
                        "a reverse field drawn over it has no native equivalent",
                    );
                }
                let reason = detail.to_owned();
                (Body::Fallback { region, reason }, None)
            }
            // Nothing of the element is on the label, or its data changes per print: a
            // raster would be empty or would freeze the data.
            (Err(detail), _) => {
                self.skip(&command, element.offset, element.line, detail);
                return;
            }
        };
        self.items.push(Item {
            kind: element.kind,
            offset: element.offset,
            line: element.line,
            command,
            region,
            variable,
            body,
        });
        self.items.append(&mut self.reversed_texts);
    }

    fn label(&self) -> DotRect {
        DotRect::new(
            0,
            0,
            self.scale.size.width_dots,
            self.scale.size.height_dots,
        )
    }

    fn skip(&mut self, command: &str, offset: usize, line: u32, detail: &str) {
        self.skipped.push(SkippedCommand {
            name: command.to_owned(),
            offset,
            line,
            reason: SkipReason::NotNative,
            detail: detail.to_owned(),
        });
    }

    /// Names the variable of a field: `fn_<number>`, `field_<rank>` or `counter_<rank>`.
    fn variable(&mut self, element: &Element, binding: Binding) -> Variable {
        let name = match &binding {
            Binding::FieldNumber(number) => format!("fn_{number}"),
            Binding::Observed(rank) => format!("field_{rank}"),
            Binding::Counter(_) => {
                self.counters += 1;
                format!("counter_{}", self.counters)
            }
        };
        let sample = match &element.shape {
            Shape::Text { text, .. } => text.clone(),
            Shape::Barcode { data, .. } => data.clone(),
            Shape::Rect { .. } | Shape::Graphic { .. } | Shape::Matrix { .. } => String::new(),
        };
        Variable {
            name,
            binding,
            sample,
        }
    }

    /// Hands `region` over to a reverse raster fallback or to an opaque image.
    ///
    /// The newcomer holds the final dots of the region, white ones included. Boxes lose
    /// the region; any other element that reaches into it falls back, with `detail` as the
    /// reason, so that no native layer blackens a dot the newcomer turned white.
    fn give_way(&mut self, region: DotRect, detail: &'static str) {
        let mut kept = Vec::with_capacity(self.items.len());
        for mut item in std::mem::take(&mut self.items) {
            if !item.cover().iter().any(|rect| intersects(*rect, region)) {
                kept.push(item);
                continue;
            }
            match &mut item.body {
                Body::Rects { ink, pristine, .. } => {
                    *ink = subtract_all(ink, &[region]);
                    *pristine = false;
                }
                Body::Fallback { .. } => {}
                Body::Text { .. }
                | Body::Barcode { .. }
                | Body::Matrix { .. }
                | Body::Graphic { .. } => {
                    if item.variable.is_some() {
                        self.skip(&item.command, item.offset, item.line, detail);
                        continue;
                    }
                    if item.region.width > 0 && item.region.height > 0 {
                        item.body = Body::Fallback {
                            region: item.region,
                            reason: detail.to_owned(),
                        };
                    }
                }
            }
            kept.push(item);
        }
        self.items = kept;
    }

    /// Builds the native text body of `element`, whose shape is a text.
    fn text_body(&self, element: &Element) -> Result<Body, &'static str> {
        let Shape::Text {
            rotation,
            x: anchor_x,
            y: anchor_y,
            height_dots,
            advance_dots,
            text,
            ..
        } = &element.shape
        else {
            return Err("the element is not a text");
        };
        let label = self.label();
        if text.starts_with(char::is_whitespace) {
            return Err("text starting with a space has no exact native placement");
        }
        if *rotation != Orientation::Deg0 && element.binding.is_some() {
            return Err("rotated variable text is not supported");
        }
        // The cell is built upright, as if the text position were the origin, then
        // turned with the text.
        let ink = upright(element.bounds(), (*anchor_x, *anchor_y), *rotation);

        // A first glyph may hang left of the origin by its side bearing. The native
        // layer clips that column, which the text tolerance of the comparator allows.
        if ink.x < -MAX_LEFT_OVERHANG_DOTS || ink.y < 0 {
            return Err("the text draws left of or above its field origin");
        }
        let font_um = dots_to_um(*height_dots, self.scale.profile)
            .map_err(|_| "the font size is out of range")?;
        let cell_height = text_ascender_dots(font_um, self.scale.profile)
            + text_descender_dots(font_um, self.scale.profile);
        // A variable takes the rest of the line: its value can be longer than the
        // data the legacy stream carries for it.
        let width = if element.binding.is_some() {
            label.width - anchor_x
        } else {
            (*advance_dots).max(ink.x + ink.width).max(1)
        };
        let height = cell_height.max(ink.y + ink.height).max(1);
        let frame = turned(
            DotRect::new(0, 0, width, height),
            (*anchor_x, *anchor_y),
            *rotation,
        );
        if width < 1 || !contains(label, frame) {
            return Err("the text cell extends past the label edge");
        }
        // Reverse text inverts what is below it. The reverse text layer does the same,
        // as long as everything below is made of boxes, which are drawn before it.
        let over_ink = element.reverse && self.touches_ink(frame);
        if over_ink && !self.touches_only_boxes(frame) {
            return Err("reverse text over a text, a barcode or an image has no native equivalent");
        }
        Ok(Body::Text {
            frame,
            rotation: *rotation,
            height_dots: *height_dots,
            text: text.clone(),
            reverse: over_ink,
        })
    }

    /// Builds the native body of `element`, or tells why the IR cannot express it.
    fn body(&mut self, element: &Element) -> Result<Body, &'static str> {
        let label = self.label();
        match &element.shape {
            Shape::Rect { rect, thickness } => {
                if !contains(label, *rect) {
                    return Err("the box extends past the label edge");
                }
                let own = ink_rects(*rect, *thickness);
                if !element.reverse {
                    return Ok(Body::Rects {
                        rect: *rect,
                        thickness: *thickness,
                        ink: own,
                        pristine: true,
                    });
                }
                self.reverse_rects(*rect, *thickness, &own)
            }
            Shape::Text { .. } => self.text_body(element),
            Shape::Barcode {
                module_dots,
                symbology,
                data,
                gs1,
                hri,
                ..
            } => {
                let symbology = *symbology;
                let module_nm =
                    i128::from(*module_dots) * i128::from(self.scale.profile.dot_pitch_nm());
                if module_nm < i128::from(symbology.min_target_module_um()) * 1_000 {
                    return Err("the barcode module is below the normative minimum width");
                }
                let bars = element.bounds();
                let quiet = i64::from(symbology.min_quiet_zone_modules()) * module_dots;
                let frame =
                    DotRect::new(bars.x - quiet, bars.y, bars.width + 2 * quiet, bars.height);
                if !contains(label, frame) {
                    return Err("the barcode quiet zones do not fit on the label");
                }
                if element.reverse && self.touches_ink(frame) {
                    return Err("a reverse barcode over other elements has no native equivalent");
                }
                Ok(Body::Barcode {
                    frame,
                    module_dots: *module_dots,
                    symbology,
                    data: data.clone(),
                    gs1: gs1.clone(),
                    readable: hri.is_some(),
                })
            }
            Shape::Matrix {
                module_dots,
                symbology,
                data,
                gs1,
                ..
            } => self.matrix_body(element, *module_dots, *symbology, (data, gs1)),
            Shape::Graphic { bitmap, .. } => self.graphic_body(element, bitmap),
        }
    }

    fn matrix_body(
        &self,
        element: &Element,
        module_dots: i64,
        symbology: Barcode2dSymbology,
        (data, gs1): (&str, &[(String, String)]),
    ) -> Result<Body, &'static str> {
        let module_nm = i128::from(module_dots) * i128::from(self.scale.profile.dot_pitch_nm());
        if module_nm < i128::from(symbology.min_target_module_um()) * 1_000 {
            return Err("the barcode module is below the normative minimum width");
        }
        let symbol = element.bounds();
        let quiet = i64::from(symbology.min_quiet_zone_modules()) * module_dots;
        let frame = DotRect::new(
            symbol.x - quiet,
            symbol.y - quiet,
            symbol.width + 2 * quiet,
            symbol.height + 2 * quiet,
        );
        if !contains(self.label(), frame) {
            return Err("the barcode quiet zones do not fit on the label");
        }
        if element.reverse && self.touches_ink(frame) {
            return Err("a reverse barcode over other elements has no native equivalent");
        }
        Ok(Body::Matrix {
            frame,
            module_dots,
            symbology,
            data: data.to_owned(),
            gs1: gs1.to_vec(),
        })
    }

    fn graphic_body(&self, element: &Element, bitmap: &Bitmap1Bit) -> Result<Body, &'static str> {
        let rect = element.bounds();
        if !contains(self.label(), rect) {
            return Err("the graphic extends past the label edge");
        }
        if element.reverse && self.touches_ink(rect) {
            return Err("a reverse graphic over other elements has no native equivalent");
        }
        Ok(Body::Graphic {
            rect,
            bitmap: bitmap.clone(),
        })
    }

    /// Applies a reverse box: earlier boxes lose the overlap, the box keeps the rest.
    fn reverse_rects(
        &mut self,
        rect: DotRect,
        thickness: i64,
        own: &[DotRect],
    ) -> Result<Body, &'static str> {
        let inverted: Vec<usize> = (0..self.items.len())
            .filter(|&index| match &self.items[index].body {
                Body::Rects { .. } => false,
                _ => self.items[index]
                    .cover()
                    .iter()
                    .any(|frame| own.iter().any(|strip| intersects(*strip, *frame))),
            })
            .collect();
        if !inverted
            .iter()
            .all(|&index| self.is_lone_text_inside(index, own))
        {
            return Err(
                "a reverse box over a barcode, an image or text that touches another element \
                 has no native equivalent",
            );
        }
        // The box blackens its area, then each text inverts its glyphs back to white.
        for &index in inverted.iter().rev() {
            let mut item = self.items.remove(index);
            if let Body::Text { reverse, .. } = &mut item.body {
                *reverse = true;
            }
            self.reversed_texts.insert(0, item);
        }
        let mut remaining = own.to_vec();
        for item in &mut self.items {
            let Body::Rects { ink, pristine, .. } = &mut item.body else {
                continue;
            };
            if !ink.iter().any(|a| own.iter().any(|b| intersects(*a, *b))) {
                continue;
            }
            remaining = subtract_all(&remaining, ink);
            *ink = subtract_all(ink, own);
            *pristine = false;
        }
        let pristine = remaining == own;
        Ok(Body::Rects {
            rect,
            thickness,
            ink: remaining,
            pristine,
        })
    }

    /// Tells whether item `index` is a plain text inside one strip of `own` and clear of
    /// every other item.
    fn is_lone_text_inside(&self, index: usize, own: &[DotRect]) -> bool {
        let Body::Text {
            frame,
            reverse: false,
            ..
        } = &self.items[index].body
        else {
            return false;
        };
        own.iter().any(|strip| contains(*strip, *frame))
            && !self.items.iter().enumerate().any(|(other, item)| {
                other != index && item.cover().iter().any(|rect| intersects(*rect, *frame))
            })
    }

    /// Tells whether every item that reaches into `frame` is made of boxes.
    fn touches_only_boxes(&self, frame: DotRect) -> bool {
        self.items.iter().all(|item| {
            matches!(item.body, Body::Rects { .. })
                || !item.cover().iter().any(|rect| intersects(*rect, frame))
        })
    }

    fn touches_ink(&self, frame: DotRect) -> bool {
        self.items
            .iter()
            .any(|item| item.cover().iter().any(|rect| intersects(*rect, frame)))
    }
}

/// Name of the command that draws `element`, for the report.
///
/// A TSPL element is named after the command found at its source offset; a ZPL element
/// after its shape and binding, because a ZPL field spans several commands.
fn command_name(stream: &LegacyStream, element: &Element) -> String {
    if stream.language == LegacyLanguage::Tspl
        && let Some(cmd) = stream.commands.iter().find(|c| c.offset == element.offset)
    {
        return cmd.name.clone();
    }
    let name = match (&element.shape, &element.binding) {
        (Shape::Rect { .. }, _) => "^GB",
        (Shape::Barcode { .. }, _) => "^BC",
        (Shape::Matrix { .. }, _) => "^BX",
        (Shape::Graphic { command, .. }, _) => command,
        (Shape::Text { .. }, Some(Binding::Counter(counter))) if counter.mask.is_none() => "^SN",
        (Shape::Text { text, .. }, Some(Binding::FieldNumber(_))) if text.is_empty() => "^FN",
        (Shape::Text { .. }, _) => "^FD",
    };
    name.to_owned()
}

/// Returns the part of `rect` inside `bounds`; its size is zero when they do not meet.
fn clip(rect: DotRect, bounds: DotRect) -> DotRect {
    let left = rect.x.max(bounds.x);
    let top = rect.y.max(bounds.y);
    let right = (rect.x + rect.width).min(bounds.x + bounds.width);
    let bottom = (rect.y + rect.height).min(bounds.y + bounds.height);
    DotRect::new(left, top, (right - left).max(0), (bottom - top).max(0))
}

fn contains(outer: DotRect, inner: DotRect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.width <= outer.x + outer.width
        && inner.y + inner.height <= outer.y + outer.height
}

fn intersects(a: DotRect, b: DotRect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// Returns the parts of `a` outside `b` as disjoint rectangles.
fn subtract(a: DotRect, b: DotRect) -> Vec<DotRect> {
    if !intersects(a, b) {
        return vec![a];
    }
    let top = a.y.max(b.y);
    let bottom = (a.y + a.height).min(b.y + b.height);
    let left = a.x.max(b.x);
    let right = (a.x + a.width).min(b.x + b.width);
    let candidates = [
        DotRect::new(a.x, a.y, a.width, top - a.y),
        DotRect::new(a.x, bottom, a.width, a.y + a.height - bottom),
        DotRect::new(a.x, top, left - a.x, bottom - top),
        DotRect::new(right, top, a.x + a.width - right, bottom - top),
    ];
    candidates
        .into_iter()
        .filter(|rect| rect.width > 0 && rect.height > 0)
        .collect()
}

/// Returns the parts of `rects` outside every rectangle of `holes`.
fn subtract_all(rects: &[DotRect], holes: &[DotRect]) -> Vec<DotRect> {
    let mut out = rects.to_vec();
    for hole in holes {
        out = out.iter().flat_map(|rect| subtract(*rect, *hole)).collect();
    }
    out
}

/// Dot-to-micrometer conversion bound to one label.
struct Scale {
    profile: ThermalHeadProfile,
    size: LabelSize,
    canvas_width_um: i64,
    canvas_height_um: i64,
}

impl Scale {
    fn new(profile: ThermalHeadProfile, size: LabelSize) -> Result<Self, MigrateError> {
        Ok(Self {
            profile,
            size,
            canvas_width_um: dots_to_um(size.width_dots, profile)?,
            canvas_height_um: dots_to_um(size.height_dots, profile)?,
        })
    }

    fn um(&self, dots: i64) -> Result<i64, MigrateError> {
        dots_to_um(dots, self.profile)
    }

    /// Converts a dot rectangle to `(x, y, width, height)` in micrometers.
    ///
    /// Each value rounds up, so an extent that ends on the label edge could exceed the
    /// canvas by one micrometer; it is clamped, which never changes its dot count.
    fn rect_um(&self, rect: DotRect) -> Result<(i64, i64, i64, i64), MigrateError> {
        let x = self.um(rect.x)?;
        let y = self.um(rect.y)?;
        let width = self.um(rect.width)?.min(self.canvas_width_um - x);
        let height = self.um(rect.height)?.min(self.canvas_height_um - y);
        Ok((x, y, width, height))
    }

    fn filled_box(&self, layer_id: String, rect: DotRect) -> Result<Layer, MigrateError> {
        let (x_um, y_um, width_um, height_um) = self.rect_um(rect)?;
        Ok(Layer::ShapeBox(ShapeBoxLayer {
            layer_id,
            x_um,
            y_um,
            width_um,
            height_um,
            stroke_um: 0,
            corner_radius_um: 0,
            filled: true,
            ink_channel: InkChannel::Black,
        }))
    }

    /// Builds the IR layers of one accepted element.
    fn layers(&self, item: &Item, base_id: &str) -> Result<Vec<Layer>, MigrateError> {
        let expr = |literal: &str| {
            item.variable
                .as_ref()
                .map_or_else(|| string_literal(literal), |variable| variable.name.clone())
        };
        match &item.body {
            Body::Graphic { rect, .. } | Body::Fallback { region: rect, .. } => {
                Ok(vec![self.graphic_layer(base_id, *rect)?])
            }
            Body::Matrix {
                frame,
                module_dots,
                symbology,
                data,
                gs1,
            } => Ok(vec![self.matrix_layer(
                base_id,
                *frame,
                *module_dots,
                *symbology,
                (data, gs1),
            )?]),
            Body::Rects {
                rect,
                thickness,
                ink,
                pristine,
            } => {
                if *pristine {
                    return Ok(vec![self.pristine_rect(base_id, *rect, *thickness)?]);
                }
                if let [only] = ink.as_slice() {
                    return Ok(vec![self.filled_box(base_id.to_owned(), *only)?]);
                }
                ink.iter()
                    .zip(1_u32..)
                    .map(|(piece, n)| self.filled_box(format!("{base_id}_p{n}"), *piece))
                    .collect()
            }
            Body::Text {
                frame,
                rotation,
                height_dots,
                text,
                reverse,
            } => {
                let (x_um, y_um, width_um, height_um) = self.rect_um(*frame)?;
                Ok(vec![Layer::RichText(RichTextLayer {
                    layer_id: base_id.to_owned(),
                    x_um,
                    y_um,
                    width_um,
                    height_um,
                    font_family: TEXT_FAMILY.canonical_name().to_owned(),
                    font_size_um: self.um(*height_dots)?,
                    auto_shrink_min_um: None,
                    text_expr: expr(text),
                    align: TextAlign::Left,
                    inco_formatter: None,
                    rotation: *rotation,
                    reverse: *reverse,
                    ink_channel: InkChannel::Black,
                })])
            }
            Body::Barcode {
                frame,
                module_dots,
                symbology,
                data,
                gs1,
                readable,
            } => {
                let symbology = *symbology;
                // A GS1-128 layer takes its data from the elements, the others from one
                // expression.
                let gs1_elements: Vec<Gs1Element> = gs1
                    .iter()
                    .map(|(ai, value)| Gs1Element {
                        ai: ai.clone(),
                        expr: string_literal(value),
                    })
                    .collect();
                let data_expr = gs1_elements.is_empty().then(|| expr(data));
                let (x_um, y_um, width_um, height_um) = self.rect_um(*frame)?;
                Ok(vec![Layer::Barcode1d(Barcode1dLayer {
                    layer_id: base_id.to_owned(),
                    x_um,
                    y_um,
                    width_um,
                    height_um,
                    symbology,
                    target_module_um: self.um(*module_dots)?,
                    quiet_zone_modules: symbology.min_quiet_zone_modules(),
                    show_human_readable: *readable,
                    data_expr,
                    gs1_elements,
                    rotation: Orientation::Deg0,
                })])
            }
        }
    }

    /// Builds the graphic layer that shows the asset of `layer_id` over `rect`.
    fn graphic_layer(&self, layer_id: &str, rect: DotRect) -> Result<Layer, MigrateError> {
        let (x_um, y_um, width_um, height_um) = self.rect_um(rect)?;
        Ok(Layer::MonochromeGraphic(MonochromeGraphicLayer {
            layer_id: layer_id.to_owned(),
            x_um,
            y_um,
            width_um,
            height_um,
            asset_ref: format!("{ASSET_PREFIX}{layer_id}"),
            dither_mode: DitherMode::Threshold,
            rotation: Orientation::Deg0,
            ink_channel: InkChannel::Black,
        }))
    }

    /// Builds the layer of a matrix barcode that fills `frame` with its quiet zone.
    ///
    /// A symbol with GS1 elements takes its data from them, the others from `data`.
    fn matrix_layer(
        &self,
        layer_id: &str,
        frame: DotRect,
        module_dots: i64,
        symbology: Barcode2dSymbology,
        (data, gs1): (&str, &[(String, String)]),
    ) -> Result<Layer, MigrateError> {
        let (x_um, y_um, width_um, height_um) = self.rect_um(frame)?;
        Ok(Layer::Barcode2d(Barcode2dLayer {
            layer_id: layer_id.to_owned(),
            x_um,
            y_um,
            width_um,
            height_um,
            symbology,
            target_module_um: self.um(module_dots)?,
            quiet_zone_modules: symbology.min_quiet_zone_modules(),
            digital_link_domain: None,
            data_expr: gs1.is_empty().then(|| string_literal(data)),
            gs1_elements: gs1
                .iter()
                .map(|(ai, value)| Gs1Element {
                    ai: ai.clone(),
                    expr: string_literal(value),
                })
                .collect(),
            rotation: Orientation::Deg0,
        }))
    }

    /// Builds the layer of an untouched `^GB` shape: a line, a filled box or an outline.
    fn pristine_rect(
        &self,
        layer_id: &str,
        rect: DotRect,
        thickness: i64,
    ) -> Result<Layer, MigrateError> {
        let layer_id = layer_id.to_owned();
        let horizontal = rect.height <= thickness && rect.width > thickness;
        let vertical = rect.width <= thickness && rect.height > thickness;
        if horizontal {
            let y_um = self.um(rect.y + rect.height / 2)?;
            return Ok(Layer::Line(LineLayer {
                layer_id,
                x1_um: self.um(rect.x)?,
                y1_um: y_um,
                x2_um: self.um(rect.x + rect.width - 1)?,
                y2_um: y_um,
                stroke_um: self.um(rect.height)?,
                ink_channel: InkChannel::Black,
            }));
        }
        if vertical {
            let x_um = self.um(rect.x + rect.width / 2)?;
            return Ok(Layer::Line(LineLayer {
                layer_id,
                x1_um: x_um,
                y1_um: self.um(rect.y)?,
                x2_um: x_um,
                y2_um: self.um(rect.y + rect.height - 1)?,
                stroke_um: self.um(rect.width)?,
                ink_channel: InkChannel::Black,
            }));
        }
        if thickness * 2 >= rect.width.min(rect.height) {
            return self.filled_box(layer_id, rect);
        }
        let (x_um, y_um, width_um, height_um) = self.rect_um(rect)?;
        Ok(Layer::ShapeBox(ShapeBoxLayer {
            layer_id,
            x_um,
            y_um,
            width_um,
            height_um,
            stroke_um: self.um(thickness)?,
            corner_radius_um: 0,
            filled: false,
            ink_channel: InkChannel::Black,
        }))
    }
}

/// Writes `text` as an expression string literal.
fn string_literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        if matches!(ch, '"' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}
