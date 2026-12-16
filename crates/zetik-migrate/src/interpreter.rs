//! Legacy interpreter: commands and print density in, reference raster out.
//!
//! The interpreter is the in-house reference for what a legacy stream prints. Boxes, lines,
//! reverse areas, barcode bars and embedded graphics are drawn dot-exact. A variable field
//! is drawn with the sample data the stream carries for it. Text is drawn with the embedded
//! substitute face for the printer's scalable font, so only its bounding box is meaningful.
//! The result is a pure function of the command list and the print density.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};
use zetik_ir::Barcode1dSymbology;
use zetik_render::{Bitmap1Bit, DotRect, ThermalHeadProfile};

use crate::error::MigrateError;
use crate::field::{Element, ElementKind, LabelSize, Shape, SkippedCommand, ink_rects, resolve};
use crate::parser::LegacyStream;

/// Barcode facts the equivalence comparator matches instead of raw dots.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BarcodeDetail {
    /// Barcode symbology.
    pub symbology: Barcode1dSymbology,
    /// Encoded data.
    pub data: String,
    /// Narrow-bar (module) width in dots.
    pub module_dots: i64,
}

/// One element drawn into the reference raster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrawnElement {
    /// Kind of the element.
    pub kind: ElementKind,
    /// Bounding box of the drawn dots, before clipping to the label.
    pub bounds: DotRect,
    /// Byte offset in the source of the command that draws the element.
    pub offset: usize,
    /// One-based source line of that command.
    pub line: u32,
    /// Barcode facts, present for [`ElementKind::Barcode`] only.
    pub barcode: Option<BarcodeDetail>,
    /// `true` when the element is drawn from a raster copy of the legacy element.
    ///
    /// Set on the Zetik side for a raster fallback. The comparator then judges the pair
    /// by the dot rule whatever its kind: a rasterized text or barcode has no glyph box
    /// and no barcode facts to compare.
    #[serde(default)]
    pub rasterized: bool,
}

/// Reference rendering of one legacy label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceRender {
    /// Print density the stream was interpreted at, in dots per inch.
    pub dpi: u16,
    /// Reference raster, one bit per dot.
    pub raster: Bitmap1Bit,
    /// Drawn elements in drawing order.
    pub elements: Vec<DrawnElement>,
    /// Commands that were skipped, in source order.
    pub skipped: Vec<SkippedCommand>,
    /// `true` when at least one command was skipped.
    pub incomplete: bool,
}

/// Draws a parsed legacy stream into a reference raster.
///
/// The raster has the size declared by `^PW` and `^LL`; a missing dimension is inferred
/// from the extent of the drawn elements. Only the first label format is drawn.
///
/// # Examples
///
/// ```
/// use zetik_migrate::{interpret, parse_zpl};
/// use zetik_render::ThermalHeadProfile;
///
/// let stream = parse_zpl(b"^XA^PW40^LL30^FO5,4^GB10,6,6^FS^XZ");
/// let render = interpret(&stream, ThermalHeadProfile::Dpi203)?;
/// assert_eq!(render.raster.black_dot_count(), 60);
/// # Ok::<(), zetik_migrate::MigrateError>(())
/// ```
///
/// # Errors
///
/// Returns [`MigrateError::EmptyLabel`] when the stream declares no size and draws
/// nothing, [`MigrateError::LabelSizeOutOfRange`] when a dimension exceeds 32 000 dots,
/// [`MigrateError::RasterAreaOutOfRange`] when the label covers more than 64 000 000 dots,
/// and [`MigrateError::Raster`] when the raster cannot be allocated.
pub fn interpret(
    stream: &LegacyStream,
    profile: ThermalHeadProfile,
) -> Result<ReferenceRender, MigrateError> {
    let resolved = resolve(stream, profile);
    let size = resolved.label_size()?;
    let raster = draw(resolved.elements.iter(), size)?;

    let mut elements = Vec::with_capacity(resolved.elements.len());
    for element in &resolved.elements {
        let barcode = match &element.shape {
            Shape::Barcode {
                module_dots,
                symbology,
                data,
                ..
            } => Some(BarcodeDetail {
                symbology: *symbology,
                data: data.clone(),
                module_dots: *module_dots,
            }),
            _ => None,
        };
        elements.push(DrawnElement {
            kind: element.kind,
            bounds: element.bounds(),
            offset: element.offset,
            line: element.line,
            barcode,
            rasterized: false,
        });
    }

    let incomplete = !resolved.skipped.is_empty();
    Ok(ReferenceRender {
        dpi: profile.dpi(),
        raster,
        elements,
        skipped: resolved.skipped,
        incomplete,
    })
}

/// Draws `elements` in order into a blank raster of the label size.
pub(crate) fn draw<'a>(
    elements: impl Iterator<Item = &'a Element>,
    size: LabelSize,
) -> Result<Bitmap1Bit, MigrateError> {
    let out_of_range = || MigrateError::LabelSizeOutOfRange {
        width_dots: size.width_dots,
        height_dots: size.height_dots,
        max_dots: crate::field::MAX_DOTS,
    };
    let width = u32::try_from(size.width_dots).map_err(|_| out_of_range())?;
    let height = u32::try_from(size.height_dots).map_err(|_| out_of_range())?;
    let mut raster = Bitmap1Bit::new(width, height).map_err(|err| MigrateError::Raster {
        reason: err.to_string(),
    })?;
    for element in elements {
        match &element.shape {
            Shape::Rect { rect, thickness } => {
                for strip in ink_rects(*rect, *thickness) {
                    paint_rect(&mut raster, strip, element.reverse);
                }
            }
            Shape::Text { x, y, glyphs, .. } => {
                for glyph in glyphs {
                    paint_bitmap(
                        &mut raster,
                        &glyph.bitmap,
                        x + glyph.dx,
                        y + glyph.dy,
                        element.reverse,
                    );
                }
            }
            Shape::Barcode {
                x,
                y,
                module_dots,
                height_dots,
                modules,
                hri,
                ..
            } => {
                if let Some(line) = hri {
                    let top = y + height_dots + line.gap_dots;
                    for glyph in &line.glyphs {
                        let left = x + line.dx + glyph.dx;
                        paint_bitmap(
                            &mut raster,
                            &glyph.bitmap,
                            left,
                            top + glyph.dy,
                            element.reverse,
                        );
                    }
                }
                let mut left = *x;
                for module in modules {
                    if *module {
                        let bar = DotRect::new(left, *y, *module_dots, *height_dots);
                        paint_rect(&mut raster, bar, element.reverse);
                    }
                    left += module_dots;
                }
            }
            Shape::Matrix {
                x,
                y,
                module_dots,
                cols,
                modules,
                ..
            } => {
                let cells = (0_i64..).flat_map(|row| (0..*cols).map(move |col| (col, row)));
                for ((col, row), _) in cells.zip(modules).filter(|(_, module)| **module) {
                    let cell = DotRect::new(
                        x + col * module_dots,
                        y + row * module_dots,
                        *module_dots,
                        *module_dots,
                    );
                    paint_rect(&mut raster, cell, element.reverse);
                }
            }
            Shape::Graphic {
                x,
                y,
                bitmap,
                opaque,
                ..
            } => {
                if *opaque {
                    clear_rect(&mut raster, element.bounds());
                }
                paint_bitmap(&mut raster, bitmap, *x, *y, element.reverse);
            }
        }
    }
    Ok(raster)
}

/// Paints one dot: black for normal fields, inverted for reverse fields.
fn paint_dot(raster: &mut Bitmap1Bit, x: i64, y: i64, reverse: bool) {
    let black = !(reverse && raster.get_dot(x, y));
    raster.set_dot(x, y, black);
}

/// Paints the part of `rect` that lies on the label.
fn paint_rect(raster: &mut Bitmap1Bit, rect: DotRect, reverse: bool) {
    let x_end = (rect.x + rect.width).min(i64::from(raster.width_dots()));
    let y_end = (rect.y + rect.height).min(i64::from(raster.height_dots()));
    for y in rect.y.max(0)..y_end {
        for x in rect.x.max(0)..x_end {
            paint_dot(raster, x, y, reverse);
        }
    }
}

/// Whitens the part of `rect` that lies on the label.
fn clear_rect(raster: &mut Bitmap1Bit, rect: DotRect) {
    let x_end = (rect.x + rect.width).min(i64::from(raster.width_dots()));
    let y_end = (rect.y + rect.height).min(i64::from(raster.height_dots()));
    for y in rect.y.max(0)..y_end {
        for x in rect.x.max(0)..x_end {
            raster.set_dot(x, y, false);
        }
    }
}

/// Paints the black dots of `src` with its top-left corner at `(left, top)`.
fn paint_bitmap(raster: &mut Bitmap1Bit, src: &Bitmap1Bit, left: i64, top: i64, reverse: bool) {
    for sy in 0..i64::from(src.height_dots()) {
        for sx in 0..i64::from(src.width_dots()) {
            let (x, y) = (left + sx, top + sy);
            let on_label = (0..i64::from(raster.width_dots())).contains(&x)
                && (0..i64::from(raster.height_dots())).contains(&y);
            if on_label && src.get_dot(sx, sy) {
                paint_dot(raster, x, y, reverse);
            }
        }
    }
}
