//! Decompiler: commands and print density in, IR document and import report out.
//!
//! Every resolved element becomes native IR layers when the IR can express it exactly.
//! An element the IR cannot express (it is clipped by the label edge, it inverts text, its
//! barcode module is below the normative minimum, ...) is left out, listed in the report
//! and marks the label incomplete. The IR has no inverting layer, so a reverse field is
//! imported as the set of black rectangles it leaves on the label.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zetik_ir::{
    Barcode1dLayer, Barcode1dSymbology, Canvas, DocumentId, IrVersion, LabelDocument, Layer,
    LineLayer, MediaType, Orientation, RichTextLayer, ShapeBoxLayer, TextAlign,
};
use zetik_render::{DotRect, ThermalHeadProfile};

use crate::comparator::{EquivalenceVerdict, Tolerances};
use crate::error::MigrateError;
use crate::field::{
    Element, ElementKind, LabelSize, Shape, SkipReason, SkippedCommand, TEXT_FAMILY, dots_to_um,
    ink_rects, resolve, text_ascender_dots, text_descender_dots,
};
use crate::language::LegacyLanguage;
use crate::parser::LegacyStream;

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
    pub native_elements: Vec<NativeElement>,
    /// Commands left out of the document, in source order.
    pub skipped_commands: Vec<SkippedCommand>,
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
/// and [`MigrateError::CoordinateOverflow`] when a coordinate does not fit micrometers.
/// In strict mode, returns [`MigrateError::UnknownCommand`] for the first command outside
/// the support matrix.
pub fn decompile(stream: &LegacyStream, options: &ImportOptions) -> Result<Import, MigrateError> {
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
    let resolved = resolve(stream, profile);
    let size = resolved.label_size()?;
    let mut builder = Builder {
        scale: Scale::new(profile, size)?,
        items: Vec::new(),
        skipped: resolved.skipped,
    };
    for element in &resolved.elements {
        builder.add(element);
    }
    if stream.language == LegacyLanguage::Tspl {
        name_from_source(stream, &mut builder.skipped);
    }
    builder.skipped.sort_by_key(|s| s.offset);

    let mut counters: BTreeMap<ElementKind, u32> = BTreeMap::new();
    let mut layers = Vec::new();
    let mut native_elements = Vec::new();
    for item in &builder.items {
        let counter = counters.entry(item.kind).or_insert(0);
        *counter += 1;
        let base_id = format!("{}_{counter}", kind_prefix(item.kind));
        let item_layers = builder.scale.layers(item, &base_id)?;
        native_elements.push(NativeElement {
            kind: item.kind,
            layer_ids: item_layers.iter().map(layer_id).collect(),
            offset: item.offset,
            line: item.line,
        });
        layers.extend(item_layers);
    }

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
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers,
    };
    let report = ImportReport {
        dpi: profile.dpi(),
        width_dots: size.width_dots,
        height_dots: size.height_dots,
        width_inferred: size.width_inferred,
        height_inferred: size.height_inferred,
        incomplete: !builder.skipped.is_empty(),
        native_elements,
        skipped_commands: builder.skipped,
        verdict: None,
    };
    Ok(Import { document, report })
}

const fn kind_prefix(kind: ElementKind) -> &'static str {
    match kind {
        ElementKind::Text => "text",
        ElementKind::Line => "line",
        ElementKind::Box => "box",
        ElementKind::ReverseArea => "reverse",
        ElementKind::Barcode => "barcode",
    }
}

fn layer_id(layer: &Layer) -> String {
    match layer {
        Layer::RichText(text) => text.layer_id.clone(),
        Layer::Barcode1d(barcode) => barcode.layer_id.clone(),
        Layer::ShapeBox(shape) => shape.layer_id.clone(),
        Layer::Line(line) => line.layer_id.clone(),
        _ => String::new(),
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
        height_dots: i64,
        text: String,
    },
    /// Barcode whose layer box `frame` includes both quiet zones.
    Barcode {
        frame: DotRect,
        module_dots: i64,
        data: String,
    },
}

/// One element accepted for native import.
#[derive(Debug, Clone)]
struct Item {
    kind: ElementKind,
    offset: usize,
    line: u32,
    body: Body,
}

impl Item {
    /// Rectangles that cover every dot the item may blacken.
    fn cover(&self) -> Vec<DotRect> {
        match &self.body {
            Body::Rects { ink, .. } => ink.clone(),
            Body::Text { frame, .. } | Body::Barcode { frame, .. } => vec![*frame],
        }
    }
}

struct Builder {
    scale: Scale,
    items: Vec<Item>,
    skipped: Vec<SkippedCommand>,
}

impl Builder {
    fn add(&mut self, element: &Element) {
        match self.body(element) {
            Ok(body) => self.items.push(Item {
                kind: element.kind,
                offset: element.offset,
                line: element.line,
                body,
            }),
            Err(detail) => self.skipped.push(SkippedCommand {
                name: command_name(element).to_owned(),
                offset: element.offset,
                line: element.line,
                reason: SkipReason::NotNative,
                detail: detail.to_owned(),
            }),
        }
    }

    /// Builds the native body of `element`, or tells why the IR cannot express it.
    fn body(&mut self, element: &Element) -> Result<Body, &'static str> {
        let label = DotRect::new(
            0,
            0,
            self.scale.size.width_dots,
            self.scale.size.height_dots,
        );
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
            Shape::Text {
                x,
                y,
                height_dots,
                advance_dots,
                text,
                ..
            } => {
                if text.starts_with(char::is_whitespace) {
                    return Err("text starting with a space has no exact native placement");
                }
                let ink = element.bounds();
                if ink.x < *x || ink.y < *y {
                    return Err("the text draws left of or above its field origin");
                }
                let font_um = dots_to_um(*height_dots, self.scale.profile)
                    .map_err(|_| "the font size is out of range")?;
                let cell_height = text_ascender_dots(font_um, self.scale.profile)
                    + text_descender_dots(font_um, self.scale.profile);
                let width = (*advance_dots).max(ink.x + ink.width - x).max(1);
                let height = cell_height.max(ink.y + ink.height - y).max(1);
                let frame = DotRect::new(*x, *y, width, height);
                if !contains(label, frame) {
                    return Err("the text cell extends past the label edge");
                }
                if element.reverse && self.touches_ink(frame) {
                    return Err("reverse text over other elements has no native equivalent");
                }
                Ok(Body::Text {
                    frame,
                    height_dots: *height_dots,
                    text: text.clone(),
                })
            }
            Shape::Barcode {
                module_dots, data, ..
            } => {
                let symbology = Barcode1dSymbology::Code128Raw;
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
                    data: data.clone(),
                })
            }
        }
    }

    /// Applies a reverse box: earlier boxes lose the overlap, the box keeps the rest.
    fn reverse_rects(
        &mut self,
        rect: DotRect,
        thickness: i64,
        own: &[DotRect],
    ) -> Result<Body, &'static str> {
        let inverts_glyphs = self.items.iter().any(|item| match &item.body {
            Body::Text { frame, .. } | Body::Barcode { frame, .. } => {
                own.iter().any(|strip| intersects(*strip, *frame))
            }
            Body::Rects { .. } => false,
        });
        if inverts_glyphs {
            return Err("a reverse box over text or a barcode has no native equivalent");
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

    fn touches_ink(&self, frame: DotRect) -> bool {
        self.items
            .iter()
            .any(|item| item.cover().iter().any(|rect| intersects(*rect, frame)))
    }
}

/// Name of the command that draws `element`, for the report.
const fn command_name(element: &Element) -> &'static str {
    match element.shape {
        Shape::Rect { .. } => "^GB",
        Shape::Text { .. } => "^FD",
        Shape::Barcode { .. } => "^BC",
    }
}

/// Gives each element without a native equivalent the name of its source command.
///
/// [`command_name`] knows ZPL only; a TSPL element is named after the command found at
/// its source offset.
fn name_from_source(stream: &LegacyStream, skipped: &mut [SkippedCommand]) {
    for entry in skipped
        .iter_mut()
        .filter(|entry| entry.reason == SkipReason::NotNative)
    {
        if let Some(cmd) = stream.commands.iter().find(|c| c.offset == entry.offset) {
            entry.name.clone_from(&cmd.name);
        }
    }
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
        }))
    }

    /// Builds the IR layers of one accepted element.
    fn layers(&self, item: &Item, base_id: &str) -> Result<Vec<Layer>, MigrateError> {
        match &item.body {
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
                height_dots,
                text,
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
                    text_expr: string_literal(text),
                    align: TextAlign::Left,
                    inco_formatter: None,
                    rotation: Orientation::Deg0,
                })])
            }
            Body::Barcode {
                frame,
                module_dots,
                data,
            } => {
                let symbology = Barcode1dSymbology::Code128Raw;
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
                    show_human_readable: false,
                    data_expr: Some(string_literal(data)),
                    gs1_elements: Vec::new(),
                    rotation: Orientation::Deg0,
                })])
            }
        }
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
