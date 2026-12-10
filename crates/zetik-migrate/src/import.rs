//! Single import: decompile a stream, render both sides and put the verdict in the report.
//!
//! The legacy side is the reference rendering of the stream. The Zetik side is the
//! imported document rendered by the Zetik engine; its elements are rebuilt from the
//! quantized layers, so barcode facts come from the IR and not from the legacy stream.

// Rust guideline compliant 2026-10-09

use zetik_expr::EvalContext;
use zetik_render::{
    Bitmap1Bit, DotRect, QuantizedLabel, QuantizedLayer, RenderError, ThermalHeadProfile,
    prepare_label, rasterize,
};

use crate::comparator::{LabelSide, compare, union};
use crate::decompiler::{Import, ImportOptions, NativeElement, decompile};
use crate::error::MigrateError;
use crate::interpreter::{BarcodeDetail, DrawnElement, interpret};
use crate::parser::LegacyStream;

/// Imported document rendered by the Zetik engine, with the elements it draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrRender {
    /// Raster of the first page of the document.
    pub raster: Bitmap1Bit,
    /// One element per native element and per raster fallback of the import report, in
    /// drawing order.
    pub elements: Vec<DrawnElement>,
    /// `true` when the import left part of the label out of the document.
    pub incomplete: bool,
}

impl IrRender {
    /// Returns the rendering as one side of a comparison.
    #[must_use]
    pub fn side(&self) -> LabelSide<'_> {
        LabelSide {
            raster: &self.raster,
            elements: &self.elements,
            incomplete: self.incomplete,
        }
    }
}

/// Renders an imported document and lists the elements its layers draw.
///
/// The document is rendered with the assets of the import (embedded images and fallback
/// rasters) and with one value per imported variable: the start value of a counter, the
/// data the legacy stream prints for a `^FN` field, or an empty string when the stream
/// carries none. Each native element of the report becomes one element, measured on the
/// quantized layers:
///
/// - text: bounding box of the black dots of the text block;
/// - barcode: bar area without quiet zones, with the symbology, encoded data and module
///   width of the layer;
/// - other kinds: bounding box of the layers that draw the element. A line is grown by
///   its stroke on every side, which covers its dots whatever its direction.
///
/// Each raster fallback of the report becomes one element with the kind and the bounds
/// of the legacy element and [`DrawnElement::rasterized`] set, so the comparator judges
/// it by the dot rule.
///
/// # Examples
///
/// ```
/// use zetik_ir::DocumentId;
/// use zetik_migrate::{ImportOptions, decompile, parse_zpl, render_ir};
/// use zetik_render::{DotRect, ThermalHeadProfile};
///
/// let stream = parse_zpl(b"^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ");
/// let import = decompile(&stream, &ImportOptions::new(DocumentId::from_bytes([1; 16])))?;
/// let render = render_ir(&import, ThermalHeadProfile::Dpi203)?;
/// assert_eq!(render.elements[0].bounds, DotRect::new(5, 4, 10, 6));
/// assert_eq!(render.raster.black_dot_count(), 60);
/// # Ok::<(), zetik_migrate::MigrateError>(())
/// ```
///
/// # Errors
///
/// Returns [`MigrateError::IrRender`] when the Zetik engine rejects the document or
/// produces no page.
pub fn render_ir(import: &Import, profile: ThermalHeadProfile) -> Result<IrRender, MigrateError> {
    let mut context = EvalContext::new();
    for variable in &import.report.variables {
        let value = variable
            .counter
            .as_ref()
            .map(|counter| counter.start.as_str())
            .or(variable.sample.as_deref())
            .unwrap_or_default();
        context.set_var(variable.name.as_str(), value);
    }
    let pages =
        prepare_label(&import.document, &context, profile, &import.assets).map_err(render_error)?;
    let page = pages.first().ok_or_else(|| MigrateError::IrRender {
        reason: "the document has no page".to_owned(),
    })?;
    let raster = rasterize(page).map_err(render_error)?;
    let mut elements: Vec<DrawnElement> = import
        .report
        .native_elements
        .iter()
        .map(|native| drawn_element(native, page))
        .collect();
    elements.extend(
        import
            .report
            .raster_fallbacks
            .iter()
            .map(|fallback| DrawnElement {
                kind: fallback.kind,
                bounds: fallback.bounds,
                offset: fallback.offset,
                line: fallback.line,
                barcode: None,
                rasterized: true,
            }),
    );
    // Source order is drawing order for both lists.
    elements.sort_by_key(|element| element.offset);
    Ok(IrRender {
        raster,
        elements,
        incomplete: import.report.incomplete,
    })
}

/// Imports one legacy stream and reports its equivalence verdict.
///
/// The stream is decompiled to a native document, rendered on both sides and compared
/// with the tolerances of `options`. The verdict and the result per layer are in
/// [`ImportReport::verdict`](crate::ImportReport::verdict).
///
/// # Examples
///
/// ```
/// use zetik_ir::DocumentId;
/// use zetik_migrate::{Equivalence, ImportOptions, import, parse_zpl};
///
/// let options = ImportOptions::new(DocumentId::from_bytes([1; 16]));
/// let complete = import(&parse_zpl(b"^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ"), &options)?;
/// assert_eq!(
///     complete.report.verdict.map(|verdict| verdict.outcome),
///     Some(Equivalence::Equivalent)
/// );
///
/// let unknown = parse_zpl(b"^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XX1^XZ");
/// assert_eq!(
///     import(&unknown, &options)?.report.verdict.map(|verdict| verdict.outcome),
///     Some(Equivalence::Incomplete)
/// );
/// assert!(import(&unknown, &options.with_strict(true)).is_err());
/// # Ok::<(), zetik_migrate::MigrateError>(())
/// ```
///
/// # Errors
///
/// Returns the errors of [`decompile`] and [`interpret`], including
/// [`MigrateError::UnknownCommand`] in strict mode, and [`MigrateError::IrRender`] when
/// the imported document cannot be rendered.
pub fn import(stream: &LegacyStream, options: &ImportOptions) -> Result<Import, MigrateError> {
    let mut import = decompile(stream, options)?;
    judge(&mut import, stream, options)?;
    Ok(import)
}

/// Compares `import` with the reference rendering of `stream` and stores the verdict.
///
/// The document of `import` is rendered with the samples of its report, so a template
/// shared by several streams is judged with the data of `stream` when the report is the
/// one of that stream.
pub(crate) fn judge(
    import: &mut Import,
    stream: &LegacyStream,
    options: &ImportOptions,
) -> Result<(), MigrateError> {
    let reference = interpret(stream, options.profile)?;
    let zetik = render_ir(import, options.profile)?;
    let mut verdict = compare(&reference.side(), &zetik.side(), &options.tolerances);
    for layer in &mut verdict.layers {
        if let Some(native) = import
            .report
            .native_elements
            .iter()
            .find(|native| native.offset == layer.offset)
        {
            layer.layer_ids.clone_from(&native.layer_ids);
        } else if let Some(fallback) = import
            .report
            .raster_fallbacks
            .iter()
            .find(|fallback| fallback.offset == layer.offset)
        {
            layer.layer_ids = vec![fallback.layer_id.clone()];
        }
    }
    import.report.verdict = Some(verdict);
    Ok(())
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "used as a map_err adapter, which hands the error by value"
)]
fn render_error(error: RenderError) -> MigrateError {
    MigrateError::IrRender {
        reason: error.to_string(),
    }
}

/// Measures one native element on the quantized layers that draw it.
fn drawn_element(native: &NativeElement, page: &QuantizedLabel) -> DrawnElement {
    let mut bounds = DotRect::new(0, 0, 0, 0);
    let mut barcode = None;
    let layers = page
        .layers
        .iter()
        .filter(|layer| native.layer_ids.iter().any(|id| id == layer.layer_id()));
    for layer in layers {
        let covered = match layer {
            QuantizedLayer::ShapeBox(shape) => shape.bounds,
            QuantizedLayer::Line(line) => {
                let x = line.start.x.min(line.end.x) - line.stroke_dots;
                let y = line.start.y.min(line.end.y) - line.stroke_dots;
                DotRect::new(
                    x,
                    y,
                    line.start.x.max(line.end.x) + line.stroke_dots + 1 - x,
                    line.start.y.max(line.end.y) + line.stroke_dots + 1 - y,
                )
            }
            QuantizedLayer::RichText(text) => ink_bounds(&text.raster, text.bounds),
            QuantizedLayer::Barcode1d(symbol) => {
                barcode = Some(BarcodeDetail {
                    symbology: symbol.symbology,
                    data: symbol.payload.clone(),
                    module_dots: symbol.module_dots,
                });
                // The human-readable band has the width of the bars and sits under them.
                symbol.hri_bounds.map_or(symbol.symbol_bounds, |band| {
                    let bars = symbol.symbol_bounds;
                    DotRect::new(bars.x, bars.y, bars.width, band.y + band.height - bars.y)
                })
            }
            QuantizedLayer::DynamicTable(table) => table.bounds,
            QuantizedLayer::Barcode2d(symbol) => symbol.symbol_bounds,
            QuantizedLayer::MonochromeGraphic(graphic) => graphic.bounds,
            // A layer kind this crate does not know yet may draw anywhere on the label.
            _ => DotRect::new(
                0,
                0,
                i64::from(page.width_dots),
                i64::from(page.height_dots),
            ),
        };
        bounds = union(bounds, covered);
    }
    DrawnElement {
        kind: native.kind,
        bounds,
        offset: native.offset,
        line: native.line,
        barcode,
        rasterized: false,
    }
}

/// Bounding box of the black dots of a text block placed at the origin of `frame`.
///
/// A block without any black dot has an empty box at the origin of `frame`.
fn ink_bounds(block: &Bitmap1Bit, frame: DotRect) -> DotRect {
    let mut ink: Option<(i64, i64, i64, i64)> = None;
    for y in 0..i64::from(block.height_dots()) {
        for x in 0..i64::from(block.width_dots()) {
            if block.get_dot(x, y) {
                ink = Some(ink.map_or((x, y, x, y), |(left, top, right, bottom)| {
                    (left.min(x), top.min(y), right.max(x), bottom.max(y))
                }));
            }
        }
    }
    ink.map_or(DotRect::new(frame.x, frame.y, 0, 0), |(l, t, r, b)| {
        DotRect::new(frame.x + l, frame.y + t, r - l + 1, b - t + 1)
    })
}
