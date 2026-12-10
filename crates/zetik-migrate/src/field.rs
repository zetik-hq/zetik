//! Field resolution shared by the legacy interpreter and the decompiler.
//!
//! Walks a parsed command list once, tracks the printer state the supported subset needs
//! (label size, label home, default font, barcode defaults, the open field) and produces
//! resolved elements in dot coordinates plus the list of skipped commands. Both the
//! interpreter and the decompiler consume this single resolution so they can never
//! disagree on what a stream means.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zetik_backends::decode_zpl_gfa;
use zetik_gs1::{EncodedGs1, audit_gs1};
use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, Orientation};
use zetik_render::{
    Bitmap1Bit, DotRect, EmbeddedFontFamily, FontWeight, ThermalHeadProfile, encode_code128_b,
    encode_code128_raw, encode_gs1_128, encode_gs1_datamatrix, rasterize_glyph,
};

use crate::error::MigrateError;
use crate::language::LegacyLanguage;
use crate::parser::{LegacyCommand, LegacyStream, SupportLevel};

/// Largest label dimension and field coordinate accepted, in dots (the ZPL `^LL` limit).
pub(crate) const MAX_DOTS: i64 = 32_000;
/// Largest label area, and largest total of glyph and graphic dots in one label.
///
/// A raster holds one bit per dot, so this is 8 MB: a 8 x 13 inch label at 600 dpi
/// fits, while two legal `^PW`/`^LL` values can no longer ask for a 128 MB raster.
pub(crate) const MAX_RASTER_AREA_DOTS: i64 = 64_000_000;
/// Skip detail of an element that does not fit the raster budget of its label.
pub(crate) const RASTER_BUDGET_DETAIL: &str =
    "the label holds more raster data than the import accepts";
/// Skip detail of a text the substitute font cannot draw.
pub(crate) const UNDRAWABLE_TEXT_DETAIL: &str =
    "the text holds a character the substitute font cannot draw";
/// Substitute for the printer's scalable font 0: the embedded narrow sans face.
pub(crate) const TEXT_FAMILY: EmbeddedFontFamily = EmbeddedFontFamily::LiberationSansNarrow;
/// Ascender of the substitute face in font units (`hhea.ascender`).
const TEXT_ASCENDER_UNITS: i128 = 1916;
/// Descender depth of the substitute face in font units (`-hhea.descender`).
const TEXT_DESCENDER_UNITS: i128 = 434;
/// Units per em of the substitute face (`head.unitsPerEm`).
const TEXT_UNITS_PER_EM: i128 = 2048;
/// Modules in one Code 128 symbol character.
const CODE128_CHAR_MODULES: usize = 11;
/// Modules in the Code 128 stop pattern.
const CODE128_STOP_MODULES: usize = 13;
/// Code 128 Start B pattern (symbol value 104), `true` = bar.
const CODE128_START_B: [bool; CODE128_CHAR_MODULES] = [
    true, true, false, true, false, false, true, false, false, false, false,
];
/// Code 128 Start C pattern (symbol value 105), `true` = bar.
const CODE128_START_C: [bool; CODE128_CHAR_MODULES] = [
    true, true, false, true, false, false, true, true, true, false, false,
];
/// `^FH` default character that introduces a hexadecimal byte.
const DEFAULT_HEX_INDICATOR: char = '_';
/// `^FB` field data sequence that breaks the line.
const BLOCK_LINE_BREAK: &str = "\\&";
/// Most lines a `^FB` field block may declare (the printer limit).
/// Largest `^BX` module size, in dots.
const MAX_MATRIX_MODULE_DOTS: i64 = 100;

const MAX_BLOCK_LINES: i64 = 9_999;
/// `^BC` field data prefix that selects Start C and adds FNC1: a GS1-128 symbol.
const ZPL_GS1_128_PREFIX: &str = ">;>8";
/// Printer default narrow-bar width in dots (`^BY` default).
const DEFAULT_MODULE_DOTS: i64 = 2;
/// Printer default bar height in dots (`^BY` default).
const DEFAULT_BAR_HEIGHT_DOTS: i64 = 10;
/// Largest narrow-bar width a barcode accepts (ZPL `^BY`, TSPL `BARCODE`), in dots.
pub(crate) const MAX_MODULE_DOTS: i64 = 10;
/// Largest field number `^FN` accepts.
const MAX_FIELD_NUMBER: u32 = 9_999;

/// Kind of a drawn or imported label element.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementKind {
    /// Text in a scalable font.
    Text,
    /// Horizontal or vertical line.
    Line,
    /// Filled or outlined box.
    Box,
    /// Box printed in reverse: it inverts the dots already below it.
    ReverseArea,
    /// Linear barcode.
    Barcode,
    /// Two-dimensional matrix barcode.
    Matrix,
    /// Bitmap image carried by the stream itself, such as `^GF` data.
    Graphic,
}

/// Why a legacy command was skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// The command is outside the support matrix.
    UnknownCommand,
    /// The command is supported, but not with these parameters.
    UnsupportedParameters,
    /// The command belongs to a field whose type or format command was skipped.
    DependsOnSkipped,
    /// The command comes after the end of the first label format.
    OutsideFormat,
    /// The element is drawn in the reference raster but has no native IR equivalent.
    NotNative,
}

/// One skipped legacy command with its source position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedCommand {
    /// Command name including its prefix, such as `^GF`.
    pub name: String,
    /// Byte offset of the command prefix in the source.
    pub offset: usize,
    /// One-based source line of the command.
    pub line: u32,
    /// Why the command was skipped.
    pub reason: SkipReason,
    /// Human-readable detail for the migration report.
    pub detail: String,
}

impl SkippedCommand {
    pub(crate) fn new(cmd: &LegacyCommand, reason: SkipReason, detail: &str) -> Self {
        Self {
            name: cmd.name.clone(),
            offset: cmd.offset,
            line: cmd.line,
            reason,
            detail: detail.to_owned(),
        }
    }
}

/// Legacy serialization settings of a counter field (`^SN` or `^SF`).
///
/// The IR only references a counter pool, so these settings are carried in the import
/// report for whoever configures that pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyCounter {
    /// Value printed on the first label.
    pub start: String,
    /// Increment or decrement applied per label, as written in the stream.
    pub increment: String,
    /// `^SF` mask string; `None` for `^SN`.
    pub mask: Option<String>,
    /// `true` when `^SN` asks for leading zeros.
    pub leading_zeros: bool,
}

/// What makes a field variable in the legacy stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Binding {
    /// `^FN` field number: the data is supplied per print.
    FieldNumber(u32),
    /// `^SN` or `^SF` serialization: the printer counts per label.
    Counter(LegacyCounter),
    /// Field data that differs across the streams of a structure group; the number is the
    /// one-based rank of the field among the data fields of the stream.
    Observed(u32),
}

/// One glyph bitmap placed relative to the field origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlacedGlyph {
    pub(crate) dx: i64,
    pub(crate) dy: i64,
    pub(crate) bitmap: Bitmap1Bit,
}

/// Human-readable line written under the bars of a linear barcode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HriLine {
    /// Blank dots between the bars and the band of the line.
    pub(crate) gap_dots: i64,
    /// Height of the band the line is written in.
    pub(crate) height_dots: i64,
    /// Distance from the left edge of the bars to the pen origin of the line.
    pub(crate) dx: i64,
    /// Glyphs of the line, placed relative to the top-left corner of the band.
    pub(crate) glyphs: Vec<PlacedGlyph>,
}

/// Nominal height of the human-readable band in micrometers, as the Zetik renderer.
const HRI_BAND_UM: i64 = 2_500;
/// Smallest height of the human-readable band in dots, as the Zetik renderer.
const MIN_HRI_BAND_DOTS: i64 = 8;

/// Lays out the human-readable line of a linear barcode the way Zetik prints it.
///
/// The band is 2.5 mm high and sits one module under the bars; the line is centered
/// in it. Zetik gives the band at most a third of the symbol height, so shorter bars
/// are refused. The line is drawn with the substitute face.
///
/// # Errors
///
/// Returns the skip detail: the bars are too short, or the line cannot be drawn.
pub(crate) fn hri_line(
    text: &str,
    module_dots: i64,
    bars: (i64, i64),
    profile: ThermalHeadProfile,
    budget_dots: &mut i64,
) -> Result<HriLine, &'static str> {
    let (bars_width, bars_height) = bars;
    let gap_dots = module_dots.max(1);
    let height_dots = profile
        .um_to_dots_round(HRI_BAND_UM)
        .map_err(|_| UNDRAWABLE_TEXT_DETAIL)?
        .max(MIN_HRI_BAND_DOTS);
    if height_dots > (bars_height + gap_dots + height_dots) / 3 {
        return Err("the bars are too short for the human-readable line");
    }
    // Three quarters of the band leave room for descenders.
    let mut font = (height_dots * 3 / 4).max(1);
    let (mut glyphs, mut advance) = shape_text(text, font, profile, budget_dots)?;
    if advance > bars_width {
        font = (font * bars_width / advance).max(1);
        (glyphs, advance) = shape_text(text, font, profile, budget_dots)?;
    }
    Ok(HriLine {
        gap_dots,
        height_dots,
        dx: ((bars_width - advance) / 2).max(0),
        glyphs,
    })
}

/// Turns upright `glyphs` clockwise by `rotation` around the origin of their text.
pub(crate) fn turn_glyphs(glyphs: Vec<PlacedGlyph>, rotation: Orientation) -> Vec<PlacedGlyph> {
    if rotation == Orientation::Deg0 {
        return glyphs;
    }
    glyphs
        .into_iter()
        .map(|glyph| {
            let width = i64::from(glyph.bitmap.width_dots());
            let height = i64::from(glyph.bitmap.height_dots());
            let (dx, dy) = match rotation {
                Orientation::Deg0 => (glyph.dx, glyph.dy),
                Orientation::Deg90 => (-(glyph.dy + height), glyph.dx),
                Orientation::Deg180 => (-(glyph.dx + width), -(glyph.dy + height)),
                Orientation::Deg270 => (glyph.dy, -(glyph.dx + width)),
            };
            PlacedGlyph {
                dx,
                dy,
                bitmap: glyph.bitmap.rotated(rotation),
            }
        })
        .collect()
}

/// Geometry of a resolved element in dot coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Shape {
    /// `^GB` box: outer rectangle and border thickness.
    Rect { rect: DotRect, thickness: i64 },
    /// Single-line text whose character cell starts at `(x, y)`.
    ///
    /// `rotation` turns the text clockwise around `(x, y)`; the glyphs are stored
    /// already turned, at their final place relative to that point.
    Text {
        rotation: Orientation,
        x: i64,
        y: i64,
        height_dots: i64,
        advance_dots: i64,
        text: String,
        glyphs: Vec<PlacedGlyph>,
    },
    /// Linear barcode bars whose top-left corner is `(x, y)`.
    ///
    /// `data` is the encoded payload. `gs1` lists the `(AI, value)` pairs of a GS1-128
    /// symbol in encoding order and is empty for the other symbologies. `hri` is the
    /// human-readable line under the bars, when the command asks for one.
    Barcode {
        hri: Option<HriLine>,
        x: i64,
        y: i64,
        module_dots: i64,
        height_dots: i64,
        symbology: Barcode1dSymbology,
        data: String,
        gs1: Vec<(String, String)>,
        modules: Vec<bool>,
    },
    /// Matrix barcode whose top-left module is at `(x, y)`.
    ///
    /// `modules` lists the square modules row by row, `cols` per row. `gs1` lists the
    /// `(AI, value)` pairs of the symbol in encoding order. A symbol without GS1 structure
    /// carries its text in `data` and leaves `gs1` empty.
    Matrix {
        x: i64,
        y: i64,
        module_dots: i64,
        cols: i64,
        symbology: Barcode2dSymbology,
        data: String,
        gs1: Vec<(String, String)>,
        modules: Vec<bool>,
    },
    /// Stream-embedded bitmap whose top-left corner is `(x, y)`.
    ///
    /// `command` names the legacy command that carries the image, so another language can
    /// reuse the shape for its own bitmap commands. An `opaque` image replaces every dot
    /// of its rectangle; otherwise only its black dots are drawn.
    Graphic {
        x: i64,
        y: i64,
        bitmap: Bitmap1Bit,
        command: String,
        opaque: bool,
    },
}

/// One resolved element with the source position of the command that draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Element {
    pub(crate) kind: ElementKind,
    pub(crate) reverse: bool,
    pub(crate) offset: usize,
    pub(crate) line: u32,
    pub(crate) shape: Shape,
    /// Set when the field is variable; `None` for static fields.
    pub(crate) binding: Option<Binding>,
}

impl Element {
    /// Bounding box of the dots the element draws, before clipping to the label.
    ///
    /// Text without any ink has an empty box at its field origin.
    pub(crate) fn bounds(&self) -> DotRect {
        match &self.shape {
            Shape::Rect { rect, .. } => *rect,
            Shape::Graphic { x, y, bitmap, .. } => DotRect::new(
                *x,
                *y,
                i64::from(bitmap.width_dots()),
                i64::from(bitmap.height_dots()),
            ),
            Shape::Barcode {
                x,
                y,
                module_dots,
                height_dots,
                modules,
                hri,
                ..
            } => {
                let band = hri
                    .as_ref()
                    .map_or(0, |line| line.gap_dots + line.height_dots);
                DotRect::new(
                    *x,
                    *y,
                    module_count(modules) * module_dots,
                    *height_dots + band,
                )
            }
            Shape::Matrix {
                x,
                y,
                module_dots,
                cols,
                modules,
                ..
            } => {
                let rows = module_count(modules) / (*cols).max(1);
                DotRect::new(*x, *y, cols * module_dots, rows * module_dots)
            }
            Shape::Text { x, y, glyphs, .. } => {
                let mut ink: Option<(i64, i64, i64, i64)> = None;
                for glyph in glyphs {
                    let left = x + glyph.dx;
                    let top = y + glyph.dy;
                    let right = left + i64::from(glyph.bitmap.width_dots());
                    let bottom = top + i64::from(glyph.bitmap.height_dots());
                    ink = Some(ink.map_or((left, top, right, bottom), |(l, t, r, b)| {
                        (l.min(left), t.min(top), r.max(right), b.max(bottom))
                    }));
                }
                ink.map_or(DotRect::new(*x, *y, 0, 0), |(l, t, r, b)| {
                    DotRect::new(l, t, r - l, b - t)
                })
            }
        }
    }
}

/// Result of resolving one legacy stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved {
    pub(crate) width_dots: Option<i64>,
    pub(crate) height_dots: Option<i64>,
    pub(crate) elements: Vec<Element>,
    pub(crate) skipped: Vec<SkippedCommand>,
}

/// Label size in dots, with flags telling which dimension was inferred.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LabelSize {
    pub(crate) width_dots: i64,
    pub(crate) height_dots: i64,
    pub(crate) width_inferred: bool,
    pub(crate) height_inferred: bool,
}

impl Resolved {
    /// Returns the declared label size, falling back to the extent of the drawn elements.
    pub(crate) fn label_size(&self) -> Result<LabelSize, MigrateError> {
        let mut right = 0_i64;
        let mut bottom = 0_i64;
        for element in &self.elements {
            let bounds = element.bounds();
            right = right.max(bounds.x + bounds.width);
            bottom = bottom.max(bounds.y + bounds.height);
        }
        let width_dots = self.width_dots.unwrap_or(right);
        let height_dots = self.height_dots.unwrap_or(bottom);
        if width_dots <= 0 || height_dots <= 0 {
            return Err(MigrateError::EmptyLabel);
        }
        if width_dots > MAX_DOTS || height_dots > MAX_DOTS {
            return Err(MigrateError::LabelSizeOutOfRange {
                width_dots,
                height_dots,
                max_dots: MAX_DOTS,
            });
        }
        // Both sides are at most `MAX_DOTS`, so the product cannot overflow.
        if width_dots * height_dots > MAX_RASTER_AREA_DOTS {
            return Err(MigrateError::RasterAreaOutOfRange {
                width_dots,
                height_dots,
                max_area_dots: MAX_RASTER_AREA_DOTS,
            });
        }
        Ok(LabelSize {
            width_dots,
            height_dots,
            width_inferred: self.width_dots.is_none(),
            height_inferred: self.height_dots.is_none(),
        })
    }
}

/// Converts dots to the smallest whole micrometer count that covers them.
///
/// Rounding up keeps the value stable through both rounding and flooring back to dots,
/// because one micrometer is far below half a dot at every supported density.
pub(crate) fn dots_to_um(dots: i64, profile: ThermalHeadProfile) -> Result<i64, MigrateError> {
    let nm = i128::from(dots) * i128::from(profile.dot_pitch_nm());
    let um = nm.div_euclid(1_000) + i128::from(nm.rem_euclid(1_000) != 0);
    i64::try_from(um).map_err(|_| MigrateError::CoordinateOverflow)
}

/// Splits a `^GB` box into the disjoint rectangles it paints.
///
/// A border at least half as thick as the shorter side fills the whole box; otherwise the
/// box is four border strips around a white interior.
pub(crate) fn ink_rects(rect: DotRect, thickness: i64) -> Vec<DotRect> {
    if thickness * 2 >= rect.width.min(rect.height) {
        return vec![rect];
    }
    let inner_height = rect.height - 2 * thickness;
    vec![
        DotRect::new(rect.x, rect.y, rect.width, thickness),
        DotRect::new(
            rect.x,
            rect.y + rect.height - thickness,
            rect.width,
            thickness,
        ),
        DotRect::new(rect.x, rect.y + thickness, thickness, inner_height),
        DotRect::new(
            rect.x + rect.width - thickness,
            rect.y + thickness,
            thickness,
            inner_height,
        ),
    ]
}

/// Scales a font-unit distance of the substitute face to dots at `font_size_um`.
fn font_units_to_dots(units: i128, font_size_um: i64, profile: ThermalHeadProfile) -> i64 {
    let num = units * i128::from(font_size_um) * 1_000;
    let den = TEXT_UNITS_PER_EM * i128::from(profile.dot_pitch_nm());
    let rounded = (2 * num + den).div_euclid(2 * den);
    i64::try_from(rounded).unwrap_or(i64::MAX)
}

/// Distance from the top of a text cell to its baseline, in dots.
pub(crate) fn text_ascender_dots(font_size_um: i64, profile: ThermalHeadProfile) -> i64 {
    font_units_to_dots(TEXT_ASCENDER_UNITS, font_size_um, profile).max(1)
}

/// Distance from the baseline to the bottom of a text cell, in dots.
pub(crate) fn text_descender_dots(font_size_um: i64, profile: ThermalHeadProfile) -> i64 {
    font_units_to_dots(TEXT_DESCENDER_UNITS, font_size_um, profile).max(0)
}

pub(crate) fn module_count(modules: &[bool]) -> i64 {
    i64::try_from(modules.len()).unwrap_or(i64::MAX)
}

/// How `^BC` selects Code 128 subsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubsetMode {
    /// Mode N: the printer stays in subset B unless the data switches explicitly.
    PlainB,
    /// Mode A: the printer packs the data automatically.
    Automatic,
}

#[derive(Debug, Clone)]
enum Content<'a> {
    Rect {
        cmd: &'a LegacyCommand,
        width: i64,
        height: i64,
        thickness: i64,
    },
    Barcode {
        cmd: &'a LegacyCommand,
        height: i64,
        mode: SubsetMode,
    },
    Graphic {
        cmd: &'a LegacyCommand,
        bitmap: Bitmap1Bit,
    },
    /// `^BX` Data Matrix. `spec` holds the module size in dots and the character that
    /// introduces FNC1 in the data.
    Matrix {
        cmd: &'a LegacyCommand,
        spec: (i64, char),
    },
}

/// Horizontal placement of the lines of a `^FB` field block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockAlign {
    Left,
    Center,
    Right,
}

/// `^FB` field block: text wraps at `width` dots on at most `max_lines` lines.
#[derive(Debug, Clone, Copy)]
struct Block {
    width: i64,
    max_lines: usize,
    /// Dots added to the font height between two lines.
    spacing: i64,
    align: BlockAlign,
}

/// Serialization command of the open field.
#[derive(Debug, Clone)]
struct Serial<'a> {
    cmd: &'a LegacyCommand,
    counter: LegacyCounter,
}

impl<'a> Content<'a> {
    /// The command that declared the content.
    fn command(&self) -> &'a LegacyCommand {
        match self {
            Content::Rect { cmd, .. }
            | Content::Barcode { cmd, .. }
            | Content::Graphic { cmd, .. }
            | Content::Matrix { cmd, .. } => cmd,
        }
    }
}

#[derive(Debug, Clone)]
struct OpenField<'a> {
    x: i64,
    y: i64,
    /// `^FT`: `y` is the baseline of a text and the bottom edge of anything else.
    typeset: bool,
    reverse: bool,
    poisoned: bool,
    font_height: Option<i64>,
    block: Option<Block>,
    /// `^FH`: character that introduces a two-digit hexadecimal byte in the field data.
    hex: Option<char>,
    content: Option<Content<'a>>,
    data: Option<&'a LegacyCommand>,
    number: Option<(u32, &'a LegacyCommand)>,
    serial: Option<Serial<'a>>,
}

struct Resolver<'a> {
    /// Data commands whose field is variable by observation, by byte offset.
    observed: &'a BTreeMap<usize, u32>,
    profile: ThermalHeadProfile,
    width_dots: Option<i64>,
    height_dots: Option<i64>,
    home: (i64, i64),
    /// `^POI` command when the label prints turned half a turn.
    inverted: Option<&'a LegacyCommand>,
    /// `^LRY`: every field is reversed.
    label_reverse: bool,
    default_font_height: Option<i64>,
    module_dots: i64,
    bar_height_dots: i64,
    field: Option<OpenField<'a>>,
    orphan_poison: bool,
    /// Graphics downloaded by `~DG`, by normalized object name.
    graphics: BTreeMap<String, Bitmap1Bit>,
    /// Glyph and graphic dots this label may still hold.
    raster_budget_dots: i64,
    elements: Vec<Element>,
    skipped: Vec<SkippedCommand>,
}

/// Resolves a parsed stream into drawable elements and skipped commands.
///
/// A TSPL stream is resolved by the TSPL module; the rest of this function is ZPL.
/// Only the first label format (up to the first `^XZ`) is resolved; later commands are
/// reported as [`SkipReason::OutsideFormat`].
pub(crate) fn resolve(stream: &LegacyStream, profile: ThermalHeadProfile) -> Resolved {
    resolve_observed(stream, profile, &BTreeMap::new())
}

/// Resolves a stream like [`resolve`] and binds the fields listed in `observed`.
///
/// `observed` maps the byte offset of a data command (`^FD`, or a TSPL `TEXT` or
/// `BARCODE`) to the rank of its field. Such a field becomes [`Binding::Observed`] unless
/// the stream already makes it variable with `^FN`, `^SN` or `^SF`.
pub(crate) fn resolve_observed(
    stream: &LegacyStream,
    profile: ThermalHeadProfile,
    observed: &BTreeMap<usize, u32>,
) -> Resolved {
    if stream.language == LegacyLanguage::Tspl {
        return crate::tspl::resolve_tspl(stream, profile, observed);
    }
    let mut resolver = Resolver {
        observed,
        profile,
        width_dots: None,
        height_dots: None,
        home: (0, 0),
        inverted: None,
        label_reverse: false,
        default_font_height: None,
        module_dots: DEFAULT_MODULE_DOTS,
        bar_height_dots: DEFAULT_BAR_HEIGHT_DOTS,
        field: None,
        orphan_poison: false,
        graphics: BTreeMap::new(),
        raster_budget_dots: MAX_RASTER_AREA_DOTS,
        elements: Vec::new(),
        skipped: Vec::new(),
    };
    let mut ended = false;
    // Elements and skipped commands when the current format started.
    let mut format_start = (0, 0);
    for (index, cmd) in stream.commands.iter().enumerate() {
        if ended {
            if cmd.support != SupportLevel::Ignored && !in_setup_format(&stream.commands, index) {
                resolver.skip(
                    cmd,
                    SkipReason::OutsideFormat,
                    "after the first label format",
                );
            }
            continue;
        }
        match cmd.support {
            SupportLevel::Ignored => {}
            SupportLevel::Unsupported => {
                resolver.skip(
                    cmd,
                    SkipReason::UnknownCommand,
                    "outside the support matrix",
                );
                resolver.poison();
            }
            SupportLevel::Native => {
                if cmd.name == "^XZ" {
                    resolver.close_field();
                    // A format without any field prints no label: it only sets state.
                    let now = (resolver.elements.len(), resolver.skipped.len());
                    ended = now != format_start || !in_setup_format(&stream.commands, index);
                    format_start = now;
                } else {
                    resolver.apply(cmd);
                }
            }
        }
    }
    resolver.close_field();
    resolver.invert_label();
    resolver.skipped.sort_by_key(|s| s.offset);
    Resolved {
        width_dots: resolver.width_dots,
        height_dots: resolver.height_dots,
        elements: resolver.elements,
        skipped: resolver.skipped,
    }
}

impl<'a> Resolver<'a> {
    fn skip(&mut self, cmd: &LegacyCommand, reason: SkipReason, detail: &str) {
        self.skipped.push(SkippedCommand::new(cmd, reason, detail));
    }

    /// Marks the open field (or the next implicitly opened one) as not drawable.
    fn poison(&mut self) {
        match &mut self.field {
            Some(field) => field.poisoned = true,
            None => self.orphan_poison = true,
        }
    }

    fn reject(&mut self, cmd: &LegacyCommand, detail: &str) {
        self.skip(cmd, SkipReason::UnsupportedParameters, detail);
        self.poison();
    }

    /// Returns the open field, opening one at the label home when none is open.
    fn field(&mut self) -> &mut OpenField<'a> {
        let home = self.home;
        let poisoned = std::mem::take(&mut self.orphan_poison);
        self.field.get_or_insert(OpenField {
            x: home.0,
            y: home.1,
            typeset: false,
            reverse: self.label_reverse,
            poisoned,
            font_height: None,
            block: None,
            hex: None,
            content: None,
            data: None,
            number: None,
            serial: None,
        })
    }

    fn apply(&mut self, cmd: &'a LegacyCommand) {
        let parts: Vec<&str> = cmd.params.split(',').map(str::trim).collect();
        match cmd.name.as_str() {
            "^PW" => match int_at(&parts, 0) {
                Ok(Some(width)) if width > 0 => self.width_dots = Some(width),
                _ => self.skip(
                    cmd,
                    SkipReason::UnsupportedParameters,
                    "invalid print width",
                ),
            },
            "^LL" => match int_at(&parts, 0) {
                Ok(Some(height)) if height > 0 => self.height_dots = Some(height),
                _ => self.skip(
                    cmd,
                    SkipReason::UnsupportedParameters,
                    "invalid label length",
                ),
            },
            "^LH" => match origin(&parts) {
                Some(home) => self.home = home,
                None => self.skip(cmd, SkipReason::UnsupportedParameters, "invalid label home"),
            },
            "^FO" | "^FT" => {
                self.close_field();
                self.orphan_poison = false;
                let home = self.home;
                let at = origin(&parts);
                let field = self.field();
                field.typeset = cmd.name == "^FT";
                if let Some((x, y)) = at {
                    field.x = home.0 + x;
                    field.y = home.1 + y;
                } else {
                    field.poisoned = true;
                    self.skip(
                        cmd,
                        SkipReason::UnsupportedParameters,
                        "invalid field origin",
                    );
                }
            }
            "^FR" => self.field().reverse = true,
            "^FD" => self.field().data = Some(cmd),
            "^FS" => {
                self.field();
                self.close_field();
            }
            "^FB" => self.apply_field_block(cmd, &parts),
            "^FH" => self.apply_field_hex(cmd),
            "^CF" => self.apply_default_font(cmd, &parts),
            "^A" => self.apply_font(cmd, &parts),
            "^GB" => self.apply_box(cmd, &parts),
            "^BY" => self.apply_barcode_defaults(cmd, &parts),
            "^BC" => self.apply_code128(cmd, &parts),
            "^BX" => self.apply_datamatrix(cmd, &parts),
            "^FN" => self.apply_field_number(cmd),
            "^SN" => self.apply_serial_number(cmd, &parts),
            "^SF" => self.apply_serial_format(cmd, &parts),
            "^GF" => self.apply_graphic_field(cmd),
            "~DG" => self.apply_download_graphic(cmd),
            "^XG" => self.apply_recall_graphic(cmd, &parts),
            "^ID" => {
                let name = graphic_name(parts.first().copied().unwrap_or_default());
                self.graphics.remove(&name);
            }
            "^PO" => match setup_flag(&parts, 'I') {
                Some(inverted) => self.inverted = inverted.then_some(cmd),
                None => self.skip(
                    cmd,
                    SkipReason::UnsupportedParameters,
                    "invalid print orientation",
                ),
            },
            "^LR" => match setup_flag(&parts, 'Y') {
                Some(reverse) => self.label_reverse = reverse,
                None => self.skip(
                    cmd,
                    SkipReason::UnsupportedParameters,
                    "invalid label reverse setting",
                ),
            },
            "^PM" if setup_flag(&parts, 'Y') != Some(false) => self.skip(
                cmd,
                SkipReason::UnsupportedParameters,
                "mirrored labels are not supported",
            ),
            "^JM" if setup_flag(&parts, 'B') != Some(false) => self.skip(
                cmd,
                SkipReason::UnsupportedParameters,
                "only the resolution of the print head is supported",
            ),
            "^LS" if !matches!(int_at(&parts, 0), Ok(None | Some(0))) => self.skip(
                cmd,
                SkipReason::UnsupportedParameters,
                "a label shift is not supported",
            ),
            _ => {}
        }
    }

    /// Turns the resolved label half a turn when `^POI` is set.
    ///
    /// The turn is made around the center of the label, declared or inferred. Boxes and
    /// graphics are turned. A text or a barcode is left out and `^PO` is reported, because
    /// glyphs and bars would have to be laid out again.
    fn invert_label(&mut self) {
        let Some(orientation) = self.inverted else {
            return;
        };
        let mut right = 0_i64;
        let mut bottom = 0_i64;
        for element in &self.elements {
            let bounds = element.bounds();
            right = right.max(bounds.x + bounds.width);
            bottom = bottom.max(bounds.y + bounds.height);
        }
        let width = self.width_dots.unwrap_or(right);
        let height = self.height_dots.unwrap_or(bottom);
        let total = self.elements.len();
        let mut kept = Vec::with_capacity(total);
        for mut element in std::mem::take(&mut self.elements) {
            let bounds = element.bounds();
            let turned_x = width - bounds.x - bounds.width;
            let turned_y = height - bounds.y - bounds.height;
            match &mut element.shape {
                Shape::Rect { rect, .. } => {
                    rect.x = turned_x;
                    rect.y = turned_y;
                }
                Shape::Graphic { x, y, bitmap, .. } => {
                    *x = turned_x;
                    *y = turned_y;
                    *bitmap = bitmap.rotated(Orientation::Deg180);
                }
                Shape::Text { .. } | Shape::Barcode { .. } | Shape::Matrix { .. } => continue,
            }
            kept.push(element);
        }
        if kept.len() < total {
            self.skip(
                orientation,
                SkipReason::UnsupportedParameters,
                "text and barcodes on an inverted label are not supported",
            );
        }
        self.elements = kept;
    }

    fn apply_default_font(&mut self, cmd: &LegacyCommand, parts: &[&str]) {
        let height = int_at(parts, 1).ok().flatten().or(self.default_font_height);
        let width = int_at(parts, 2);
        let scalable = parts.first().is_some_and(|font| *font == "0");
        match (scalable, height, width) {
            (true, Some(h), Ok(w)) if valid_font_size(h, w) => self.default_font_height = Some(h),
            _ => {
                self.default_font_height = None;
                self.skip(
                    cmd,
                    SkipReason::UnsupportedParameters,
                    "only scalable font 0 with equal height and width is supported",
                );
            }
        }
    }

    fn apply_font(&mut self, cmd: &LegacyCommand, parts: &[&str]) {
        let designator = parts.first().copied().unwrap_or_default();
        let mut chars = designator.chars();
        let font = chars.next();
        let orientation = chars.as_str();
        let height = int_at(parts, 1).ok().flatten().or(self.default_font_height);
        let width = int_at(parts, 2);
        let upright = orientation.is_empty() || orientation.eq_ignore_ascii_case("N");
        match (font, upright, height, width) {
            (Some('0'), true, Some(h), Ok(w)) if valid_font_size(h, w) => {
                self.field().font_height = Some(h);
            }
            _ => {
                self.field();
                self.reject(
                    cmd,
                    "only upright scalable font 0 with equal height and width is supported",
                );
            }
        }
    }

    fn apply_field_hex(&mut self, cmd: &LegacyCommand) {
        let mut chars = cmd.params.chars();
        match (chars.next().unwrap_or(DEFAULT_HEX_INDICATOR), chars.next()) {
            (indicator, None) if indicator.is_ascii_graphic() => {
                self.field().hex = Some(indicator);
            }
            _ => {
                self.field();
                self.reject(cmd, "invalid hexadecimal indicator");
            }
        }
    }

    fn apply_field_block(&mut self, cmd: &LegacyCommand, parts: &[&str]) {
        let width = int_at(parts, 0);
        let max_lines = int_at(parts, 1);
        let spacing = int_at(parts, 2);
        let align = match parts.get(3).copied().unwrap_or_default() {
            "" | "L" | "l" => Some(BlockAlign::Left),
            "C" | "c" => Some(BlockAlign::Center),
            "R" | "r" => Some(BlockAlign::Right),
            _ => None,
        };
        let indent = int_at(parts, 4);
        self.field();
        match (width, max_lines, spacing, align, indent) {
            (Ok(Some(width)), Ok(lines), Ok(spacing), Some(align), Ok(None | Some(0)))
                if (1..=MAX_DOTS).contains(&width)
                    && (1..=MAX_BLOCK_LINES).contains(&lines.unwrap_or(1))
                    && (-MAX_DOTS..=MAX_DOTS).contains(&spacing.unwrap_or(0)) =>
            {
                self.field().block = Some(Block {
                    width,
                    max_lines: usize::try_from(lines.unwrap_or(1)).unwrap_or(1),
                    spacing: spacing.unwrap_or(0),
                    align,
                });
            }
            _ => self.reject(
                cmd,
                "only a field block with a width, left, center or right alignment and no \
                 hanging indent is supported",
            ),
        }
    }

    fn apply_box(&mut self, cmd: &'a LegacyCommand, parts: &[&str]) {
        self.field();
        let (Ok(width), Ok(height), Ok(thickness), Ok(rounding)) = (
            int_at(parts, 0),
            int_at(parts, 1),
            int_at(parts, 2),
            int_at(parts, 4),
        ) else {
            self.reject(cmd, "invalid box dimensions");
            return;
        };
        let color = parts.get(3).copied().unwrap_or_default();
        if !(color.is_empty() || color.eq_ignore_ascii_case("B")) {
            self.reject(cmd, "white boxes are not supported");
            return;
        }
        if rounding.unwrap_or(0) != 0 {
            self.reject(cmd, "rounded corners are not supported");
            return;
        }
        let thickness = thickness.unwrap_or(1);
        let width = width.unwrap_or(thickness).max(thickness);
        let height = height.unwrap_or(thickness).max(thickness);
        if thickness < 1 || width > MAX_DOTS || height > MAX_DOTS {
            self.reject(cmd, "box dimensions out of range");
            return;
        }
        self.field().content = Some(Content::Rect {
            cmd,
            width,
            height,
            thickness,
        });
    }

    fn apply_barcode_defaults(&mut self, cmd: &LegacyCommand, parts: &[&str]) {
        let (Ok(module), Ok(height)) = (int_at(parts, 0), int_at(parts, 2)) else {
            self.skip(
                cmd,
                SkipReason::UnsupportedParameters,
                "invalid barcode defaults",
            );
            return;
        };
        let module = module.unwrap_or(self.module_dots);
        let height = height.unwrap_or(self.bar_height_dots);
        if !(1..=MAX_MODULE_DOTS).contains(&module) || !(1..=MAX_DOTS).contains(&height) {
            self.skip(
                cmd,
                SkipReason::UnsupportedParameters,
                "barcode defaults out of range",
            );
            return;
        }
        self.module_dots = module;
        self.bar_height_dots = height;
    }

    fn apply_code128(&mut self, cmd: &'a LegacyCommand, parts: &[&str]) {
        self.field();
        let flag = |idx: usize| {
            parts
                .get(idx)
                .copied()
                .unwrap_or_default()
                .to_ascii_uppercase()
        };
        let Ok(height) = int_at(parts, 1) else {
            self.reject(cmd, "invalid bar height");
            return;
        };
        let height = height.unwrap_or(self.bar_height_dots);
        if !(1..=MAX_DOTS).contains(&height) {
            self.reject(cmd, "bar height out of range");
            return;
        }
        if !matches!(flag(0).as_str(), "" | "N") {
            self.reject(cmd, "rotated barcodes are not supported");
            return;
        }
        // The interpretation line prints by default; only an explicit `N` turns it off.
        if flag(2) != "N" {
            self.reject(cmd, "the interpretation line is not supported");
            return;
        }
        if !matches!(flag(4).as_str(), "" | "N") {
            self.reject(cmd, "the UCC check digit is not supported");
            return;
        }
        let mode = match flag(5).as_str() {
            "" | "N" => SubsetMode::PlainB,
            "A" => SubsetMode::Automatic,
            _ => {
                self.reject(cmd, "only subset modes N and A are supported");
                return;
            }
        };
        self.field().content = Some(Content::Barcode { cmd, height, mode });
    }

    /// `^BX orientation,module,quality,columns,rows,format,escape,aspect`: Data Matrix.
    ///
    /// Only an upright ECC 200 symbol whose size the printer picks is accepted, with an
    /// explicit escape character: the default one changed across firmware versions.
    fn apply_datamatrix(&mut self, cmd: &'a LegacyCommand, parts: &[&str]) {
        self.field();
        let part = |idx: usize| parts.get(idx).copied().unwrap_or_default();
        if !matches!(part(0), "" | "N" | "n") {
            self.reject(cmd, "rotated barcodes are not supported");
            return;
        }
        let module_dots = match int_at(parts, 1) {
            Ok(Some(dots)) if (1..=MAX_MATRIX_MODULE_DOTS).contains(&dots) => dots,
            _ => {
                self.reject(cmd, "the module size must be given, from 1 to 100 dots");
                return;
            }
        };
        if part(2) != "200" {
            self.reject(cmd, "only quality level 200 (ECC 200) is supported");
            return;
        }
        if !matches!(part(3), "" | "0") || !matches!(part(4), "" | "0") {
            self.reject(cmd, "a fixed symbol size is not supported");
            return;
        }
        if !matches!(part(5), "" | "6") {
            self.reject(cmd, "only format 6 is supported");
            return;
        }
        let mut chars = part(6).chars();
        let (Some(escape), None) = (chars.next().filter(char::is_ascii_graphic), chars.next())
        else {
            self.reject(cmd, "an explicit escape character is required");
            return;
        };
        if !matches!(part(7), "" | "1") {
            self.reject(cmd, "only square symbols are supported");
            return;
        }
        self.field().content = Some(Content::Matrix {
            cmd,
            spec: (module_dots, escape),
        });
    }

    /// `^FN<n>`: the field takes its data per print. A quoted prompt after the number is
    /// dropped.
    fn apply_field_number(&mut self, cmd: &'a LegacyCommand) {
        let digits: String = cmd
            .params
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        match digits.parse::<u32>() {
            Ok(number) if number <= MAX_FIELD_NUMBER => {
                self.field().number = Some((number, cmd));
            }
            _ => {
                self.field();
                self.reject(cmd, "invalid field number");
            }
        }
    }

    /// `^SN start,increment,leading zeros`: the start value is the field data.
    fn apply_serial_number(&mut self, cmd: &'a LegacyCommand, parts: &[&str]) {
        let start = parts.first().copied().unwrap_or_default();
        if start.is_empty() {
            self.field();
            self.reject(cmd, "serialization without a start value");
            return;
        }
        let increment = parts.get(1).copied().filter(|p| !p.is_empty());
        let leading_zeros = parts.get(2).is_some_and(|z| z.eq_ignore_ascii_case("Y"));
        self.field().serial = Some(Serial {
            cmd,
            counter: LegacyCounter {
                start: start.to_owned(),
                increment: increment.unwrap_or("1").to_owned(),
                mask: None,
                leading_zeros,
            },
        });
    }

    /// `^SF mask,increment`: serializes the `^FD` data of the same field.
    fn apply_serial_format(&mut self, cmd: &'a LegacyCommand, parts: &[&str]) {
        let mask = parts.first().copied().unwrap_or_default();
        if mask.is_empty() {
            self.field();
            self.reject(cmd, "serialization without a mask");
            return;
        }
        let increment = parts.get(1).copied().filter(|p| !p.is_empty());
        self.field().serial = Some(Serial {
            cmd,
            counter: LegacyCounter {
                start: String::new(),
                increment: increment.unwrap_or("1").to_owned(),
                mask: Some(mask.to_owned()),
                leading_zeros: false,
            },
        });
    }

    /// `^GF format,binary bytes,field bytes,bytes per row,data`.
    fn apply_graphic_field(&mut self, cmd: &'a LegacyCommand) {
        self.field();
        let mut parts = cmd.params.splitn(5, ',');
        let mut next = || parts.next().map(str::trim).unwrap_or_default();
        let (format, _binary, total, per_row, data) = (next(), next(), next(), next(), next());
        if !format.eq_ignore_ascii_case("A") {
            self.reject(
                cmd,
                "only ASCII hexadecimal graphics (format A) are supported",
            );
            return;
        }
        match decode_graphic(data, total, per_row, &mut self.raster_budget_dots) {
            Ok(bitmap) => self.field().content = Some(Content::Graphic { cmd, bitmap }),
            Err(detail) => self.reject(cmd, &detail),
        }
    }

    /// `~DG name,total bytes,bytes per row,data`: stores a graphic for a later `^XG`.
    fn apply_download_graphic(&mut self, cmd: &LegacyCommand) {
        let mut parts = cmd.params.splitn(4, ',');
        let mut next = || parts.next().map(str::trim).unwrap_or_default();
        let (name, total, per_row, data) = (next(), next(), next(), next());
        match decode_graphic(data, total, per_row, &mut self.raster_budget_dots) {
            Ok(bitmap) => {
                self.graphics.insert(graphic_name(name), bitmap);
            }
            Err(detail) => self.skip(cmd, SkipReason::UnsupportedParameters, &detail),
        }
    }

    /// `^XG name,x magnification,y magnification`: draws a graphic stored by `~DG`.
    fn apply_recall_graphic(&mut self, cmd: &'a LegacyCommand, parts: &[&str]) {
        self.field();
        let unscaled = |idx: usize| matches!(int_at(parts, idx), Ok(None | Some(1)));
        if !(unscaled(1) && unscaled(2)) {
            self.reject(cmd, "magnified graphics are not supported");
            return;
        }
        let name = graphic_name(parts.first().copied().unwrap_or_default());
        let Some(stored) = self.graphics.get(&name) else {
            self.reject(cmd, "the graphic is not downloaded in this stream");
            return;
        };
        // Each recall holds its own copy of the graphic.
        let area = i64::from(stored.width_dots()) * i64::from(stored.height_dots());
        if area > self.raster_budget_dots {
            self.reject(cmd, RASTER_BUDGET_DETAIL);
            return;
        }
        self.raster_budget_dots -= area;
        let bitmap = stored.clone();
        self.field().content = Some(Content::Graphic { cmd, bitmap });
    }

    /// Distance from the top of the open field's content to the row `^FT` names.
    fn typeset_rise(&self, field: &OpenField<'_>) -> i64 {
        match &field.content {
            Some(Content::Rect { height, .. } | Content::Barcode { height, .. }) => *height,
            Some(Content::Graphic { bitmap, .. }) => i64::from(bitmap.height_dots()),
            // The symbol height depends on the data: `push_matrix` refuses the field.
            Some(Content::Matrix { .. }) => 0,
            None => field
                .font_height
                .or(self.default_font_height)
                .and_then(|height| dots_to_um(height, self.profile).ok())
                .map_or(0, |size| text_ascender_dots(size, self.profile)),
        }
    }

    fn close_field(&mut self) {
        let Some(mut field) = self.field.take() else {
            return;
        };
        if field.typeset {
            field.y -= self.typeset_rise(&field);
        }
        let content_cmd = field.content.as_ref().map(Content::command);
        let serial_cmd = field.serial.as_ref().map(|serial| serial.cmd);
        if field.poisoned {
            for cmd in content_cmd.into_iter().chain(field.data).chain(serial_cmd) {
                self.skip(
                    cmd,
                    SkipReason::DependsOnSkipped,
                    "its field holds a skipped command",
                );
            }
            return;
        }
        // Field data and what makes it variable. `^SN` carries its own data; `^SF`
        // serializes the `^FD` data; a bare `^FN` field has no data in this stream.
        let (data, binding): (Option<(&LegacyCommand, &str)>, Option<Binding>) =
            match (&field.serial, field.data, field.number) {
                (Some(serial), fd, _) if serial.counter.mask.is_none() || fd.is_some() => {
                    let mut counter = serial.counter.clone();
                    let source = match fd.filter(|_| counter.mask.is_some()) {
                        Some(fd) => {
                            counter.start.clone_from(&fd.params);
                            fd
                        }
                        None => serial.cmd,
                    };
                    let text = if counter.mask.is_some() {
                        source.params.as_str()
                    } else {
                        serial.counter.start.as_str()
                    };
                    (Some((source, text)), Some(Binding::Counter(counter)))
                }
                (_, Some(fd), number) => (
                    Some((fd, fd.params.as_str())),
                    number.map(|(n, _)| Binding::FieldNumber(n)).or_else(|| {
                        self.observed
                            .get(&fd.offset)
                            .map(|rank| Binding::Observed(*rank))
                    }),
                ),
                (_, None, Some((n, cmd))) => (Some((cmd, "")), Some(Binding::FieldNumber(n))),
                (_, None, None) => (None, None),
            };
        let decoded;
        let data = match (field.hex, data) {
            (Some(indicator), Some((cmd, text))) => {
                let Some(text) = decode_hex_escapes(text, indicator) else {
                    self.skip(
                        cmd,
                        SkipReason::UnsupportedParameters,
                        "a hexadecimal escape is not two hexadecimal digits or the data is not \
                         UTF-8",
                    );
                    return;
                };
                decoded = text;
                Some((cmd, decoded.as_str()))
            }
            (_, data) => data,
        };
        if let (Some(serial), false) = (&field.serial, matches!(binding, Some(Binding::Counter(_))))
        {
            self.skip(
                serial.cmd,
                SkipReason::UnsupportedParameters,
                "serialization without field data",
            );
        }
        match (&field.content, data) {
            (
                Some(Content::Rect {
                    cmd,
                    width,
                    height,
                    thickness,
                }),
                _,
            ) => self.push_rect(&field, cmd, *width, *height, *thickness),
            (Some(Content::Graphic { cmd, bitmap }), _) => self.push_graphic(&field, cmd, bitmap),
            (Some(Content::Barcode { cmd, height, mode }), Some((data, text))) => {
                self.push_barcode(&field, cmd, data, text, binding, (*height, *mode));
            }
            (Some(Content::Matrix { cmd, spec }), Some((data, text))) => {
                self.push_matrix(&field, cmd, data, text, binding.as_ref(), *spec);
            }
            (None, Some((data, text))) => self.push_text(&field, data, text, binding),
            (Some(Content::Barcode { .. } | Content::Matrix { .. }) | None, None) => {}
        }
    }

    fn push_graphic(&mut self, field: &OpenField<'_>, cmd: &LegacyCommand, bitmap: &Bitmap1Bit) {
        if !in_range(field.x, field.y) {
            self.skip(
                cmd,
                SkipReason::UnsupportedParameters,
                "field origin out of range",
            );
            return;
        }
        self.elements.push(Element {
            kind: ElementKind::Graphic,
            reverse: field.reverse,
            offset: cmd.offset,
            line: cmd.line,
            shape: Shape::Graphic {
                x: field.x,
                y: field.y,
                bitmap: bitmap.clone(),
                command: cmd.name.clone(),
                opaque: false,
            },
            binding: None,
        });
    }

    fn push_rect(
        &mut self,
        field: &OpenField<'_>,
        cmd: &LegacyCommand,
        width: i64,
        height: i64,
        thickness: i64,
    ) {
        if !in_range(field.x, field.y) {
            self.skip(
                cmd,
                SkipReason::UnsupportedParameters,
                "field origin out of range",
            );
            return;
        }
        self.elements.push(Element {
            kind: rect_kind(width, height, thickness, field.reverse),
            reverse: field.reverse,
            offset: cmd.offset,
            line: cmd.line,
            shape: Shape::Rect {
                rect: DotRect::new(field.x, field.y, width, height),
                thickness,
            },
            binding: None,
        });
    }

    fn push_barcode(
        &mut self,
        field: &OpenField<'_>,
        cmd: &LegacyCommand,
        data: &LegacyCommand,
        text: &str,
        binding: Option<Binding>,
        (height, mode): (i64, SubsetMode),
    ) {
        if text.is_empty() && binding.is_some() {
            self.skip(
                cmd,
                SkipReason::UnsupportedParameters,
                "a variable barcode needs sample data to be sized",
            );
            return;
        }
        let reject = |this: &mut Self, detail: &str| {
            this.skip(cmd, SkipReason::UnsupportedParameters, detail);
            this.skip(
                data,
                SkipReason::DependsOnSkipped,
                "its barcode was skipped",
            );
        };
        if !in_range(field.x, field.y) {
            reject(self, "field origin out of range");
            return;
        }
        if let Some(digits) = text.strip_prefix(ZPL_GS1_128_PREFIX) {
            if binding.is_some() {
                reject(self, "a variable GS1-128 barcode is not supported");
                return;
            }
            match gs1_128_symbol(digits) {
                Ok(Gs1Symbol { elements, modules }) => self.elements.push(Element {
                    kind: ElementKind::Barcode,
                    reverse: field.reverse,
                    offset: cmd.offset,
                    line: cmd.line,
                    shape: Shape::Barcode {
                        hri: None,
                        x: field.x,
                        y: field.y,
                        module_dots: self.module_dots,
                        height_dots: height,
                        symbology: Barcode1dSymbology::Gs1128,
                        data: digits.to_owned(),
                        gs1: elements,
                        modules,
                    },
                    binding: None,
                }),
                Err(detail) => reject(self, detail),
            }
            return;
        }
        // `>` introduces subset and function codes in Code 128 field data.
        let plain = !text.is_empty()
            && text
                .bytes()
                .all(|b| (0x20..=0x7E).contains(&b) && b != b'>');
        if !plain {
            reject(
                self,
                "barcode data must be printable ASCII without `>` codes",
            );
            return;
        }
        let Ok(mut symbol) = encode_code128_raw("legacy", text) else {
            reject(self, "barcode data cannot be encoded");
            return;
        };
        let mut symbology = Barcode1dSymbology::Code128Raw;
        // Mode N keeps subset B. Where the raw encoder would pack digits into subset C,
        // the layer asks for subset B by name.
        if mode == SubsetMode::PlainB && !is_plain_subset_b(text, &symbol.modules) {
            let Ok(plain) = encode_code128_b("legacy", text) else {
                reject(self, "barcode data cannot be encoded");
                return;
            };
            symbol = plain;
            symbology = Barcode1dSymbology::Code128B;
        }
        self.elements.push(Element {
            kind: ElementKind::Barcode,
            reverse: field.reverse,
            offset: cmd.offset,
            line: cmd.line,
            shape: Shape::Barcode {
                hri: None,
                x: field.x,
                y: field.y,
                module_dots: self.module_dots,
                height_dots: height,
                symbology,
                data: text.to_owned(),
                gs1: Vec::new(),
                modules: symbol.modules,
            },
            binding,
        });
    }

    /// Draws a `^BX` field whose data starts with FNC1: a GS1 Data Matrix symbol.
    fn push_matrix(
        &mut self,
        field: &OpenField<'_>,
        cmd: &LegacyCommand,
        data: &LegacyCommand,
        text: &str,
        binding: Option<&Binding>,
        (module_dots, escape): (i64, char),
    ) {
        let refusal = if binding.is_some() {
            Err("a variable Data Matrix symbol is not supported")
        } else if field.typeset {
            Err("a Data Matrix symbol placed with ^FT is not supported")
        } else if !in_range(field.x, field.y) {
            Err("field origin out of range")
        } else {
            gs1_datamatrix_symbol(text, escape)
        };
        match refusal {
            Ok((gs1, cols, modules)) => self.elements.push(Element {
                kind: ElementKind::Matrix,
                reverse: field.reverse,
                offset: cmd.offset,
                line: cmd.line,
                shape: Shape::Matrix {
                    x: field.x,
                    y: field.y,
                    module_dots,
                    cols,
                    symbology: Barcode2dSymbology::Gs1DataMatrix,
                    data: String::new(),
                    gs1,
                    modules,
                },
                binding: None,
            }),
            Err(detail) => {
                self.skip(cmd, SkipReason::UnsupportedParameters, detail);
                self.skip(
                    data,
                    SkipReason::DependsOnSkipped,
                    "its barcode was skipped",
                );
            }
        }
    }

    fn push_text(
        &mut self,
        field: &OpenField<'_>,
        data: &LegacyCommand,
        text: &str,
        mut binding: Option<Binding>,
    ) {
        if text.is_empty() && binding.is_none() {
            return;
        }
        let Some(height) = field.font_height.or(self.default_font_height) else {
            self.skip(
                data,
                SkipReason::UnsupportedParameters,
                "no scalable font is selected for this text",
            );
            return;
        };
        if !in_range(field.x, field.y) {
            self.skip(
                data,
                SkipReason::UnsupportedParameters,
                "field origin out of range",
            );
            return;
        }
        // A field block becomes one single-line text per line; a plain field is one line.
        let lines = match field.block {
            None => Ok(vec![BlockLine {
                dx: 0,
                dy: 0,
                text: text.to_owned(),
            }]),
            Some(_) if binding.is_some() => Err("a variable field block is not supported"),
            Some(block) if field.typeset && block.max_lines > 1 => {
                Err("a field block of several lines placed by ^FT is not supported")
            }
            Some(block) => block_lines(text, block, height, self.profile, self.raster_budget_dots),
        };
        let mut shapes = Vec::new();
        let outcome = lines.and_then(|lines| {
            for line in lines {
                let (glyphs, advance_dots) = shape_text(
                    &line.text,
                    height,
                    self.profile,
                    &mut self.raster_budget_dots,
                )?;
                shapes.push(Shape::Text {
                    rotation: Orientation::Deg0,
                    x: field.x + line.dx,
                    y: field.y + line.dy,
                    height_dots: height,
                    advance_dots,
                    text: line.text,
                    glyphs,
                });
            }
            Ok(())
        });
        if let Err(detail) = outcome {
            self.skip(data, SkipReason::UnsupportedParameters, detail);
            return;
        }
        // Elements are paired across renderings by offset, so each line of a block needs
        // its own: the line index is added. A line holds at least one byte of the field
        // data, so the offset stays below the one of the next command.
        for (index, shape) in shapes.into_iter().enumerate() {
            self.elements.push(Element {
                kind: ElementKind::Text,
                reverse: field.reverse,
                offset: data.offset + index,
                line: data.line,
                shape,
                // Only a plain field is bound, and it is one line.
                binding: binding.take(),
            });
        }
    }
}

/// Decodes `^GF`/`~DG` ASCII hexadecimal data into a bitmap `bytes per row * 8` dots wide.
///
/// The graphic is charged to `budget_dots`; one that does not fit is refused before
/// its data is decoded.
fn decode_graphic(
    data: &str,
    total: &str,
    per_row: &str,
    budget_dots: &mut i64,
) -> Result<Bitmap1Bit, String> {
    let invalid = || "invalid graphic size".to_owned();
    let total: usize = total.parse().map_err(|_| invalid())?;
    let per_row: usize = per_row.parse().map_err(|_| invalid())?;
    if per_row == 0 || total == 0 || !total.is_multiple_of(per_row) {
        return Err(invalid());
    }
    let rows = total / per_row;
    let width = u32::try_from(per_row * 8).map_err(|_| invalid())?;
    let height = u32::try_from(rows).map_err(|_| invalid())?;
    if i64::from(width) > MAX_DOTS || i64::from(height) > MAX_DOTS {
        return Err("graphic size out of range".to_owned());
    }
    let area = i64::from(width) * i64::from(height);
    if area > *budget_dots {
        return Err(RASTER_BUDGET_DETAIL.to_owned());
    }
    *budget_dots -= area;
    let bytes = decode_zpl_gfa(data, per_row, rows).map_err(|err| err.to_string())?;
    let mut bitmap = Bitmap1Bit::new(width, height).map_err(|err| err.to_string())?;
    for (row, line) in (0_i64..).zip(bytes.chunks_exact(per_row)) {
        for (col, byte) in (0_i64..).zip(line) {
            for bit in 0..8_u8 {
                // The most significant bit is the leftmost dot.
                if byte & (0x80 >> bit) != 0 {
                    bitmap.set_dot(col * 8 + i64::from(bit), row, true);
                }
            }
        }
    }
    Ok(bitmap)
}

/// Normalizes a stored graphic name: no device prefix, no `.GRF` extension, upper case.
fn graphic_name(raw: &str) -> String {
    let upper = raw.trim().to_ascii_uppercase();
    let object = upper.rsplit(':').next().unwrap_or_default();
    object.strip_suffix(".GRF").unwrap_or(object).to_owned()
}

/// Names the kind of a rectangle from its size, border thickness and reverse flag.
///
/// A rectangle no thicker than its border in one direction only is a line.
pub(crate) fn rect_kind(width: i64, height: i64, thickness: i64, reverse: bool) -> ElementKind {
    let is_line =
        (height <= thickness && width > thickness) || (width <= thickness && height > thickness);
    if reverse {
        ElementKind::ReverseArea
    } else if is_line {
        ElementKind::Line
    } else {
        ElementKind::Box
    }
}

/// Rasterizes one line of text and returns its glyphs and total advance in dots.
///
/// Each glyph is charged to `budget_dots`. Before a glyph is rasterized, twice the
/// square of the font height must fit the budget: no glyph of the substitute face
/// covers more, so a glyph the budget cannot hold is never allocated.
///
/// # Errors
///
/// Returns the skip detail: a character is a control character or cannot be
/// rasterized, or the glyphs do not fit the budget.
pub(crate) fn shape_text(
    text: &str,
    height_dots: i64,
    profile: ThermalHeadProfile,
    budget_dots: &mut i64,
) -> Result<(Vec<PlacedGlyph>, i64), &'static str> {
    let font_size_um = dots_to_um(height_dots, profile).map_err(|_| UNDRAWABLE_TEXT_DETAIL)?;
    let baseline = text_ascender_dots(font_size_um, profile);
    let glyph_bound = height_dots
        .checked_mul(height_dots)
        .and_then(|square| square.checked_mul(2))
        .ok_or(RASTER_BUDGET_DETAIL)?;
    let mut glyphs = Vec::new();
    let mut pen_x = 0_i64;
    for ch in text.chars() {
        if ch.is_control() || ch == char::REPLACEMENT_CHARACTER {
            return Err(UNDRAWABLE_TEXT_DETAIL);
        }
        if glyph_bound > *budget_dots {
            return Err(RASTER_BUDGET_DETAIL);
        }
        let glyph = rasterize_glyph(TEXT_FAMILY, FontWeight::Regular, ch, font_size_um, profile)
            .map_err(|_| UNDRAWABLE_TEXT_DETAIL)?;
        if let Some(bitmap) = glyph.bitmap {
            *budget_dots -= i64::from(bitmap.width_dots()) * i64::from(bitmap.height_dots());
            glyphs.push(PlacedGlyph {
                dx: pen_x + glyph.bearing_x_dots,
                dy: baseline + glyph.offset_y_dots,
                bitmap,
            });
        }
        pen_x += glyph.advance_dots;
    }
    Ok((glyphs, pen_x))
}

/// One line of a field block, placed relative to the field origin.
struct BlockLine {
    dx: i64,
    dy: i64,
    text: String,
}

/// Lays out `text` in a `^FB` field block.
///
/// `\&` breaks the line. Words are separated by one space and wrap when the next word
/// does not fit the block width. Lines are stacked by the font height plus the block
/// line spacing. An empty line takes its place in the stack and is not returned.
///
/// # Errors
///
/// Returns the skip detail: the text has leading, trailing or repeated spaces, a word is
/// wider than the block, the text needs more lines than the block has, or a character
/// cannot be drawn.
fn block_lines(
    text: &str,
    block: Block,
    height_dots: i64,
    profile: ThermalHeadProfile,
    budget_dots: i64,
) -> Result<Vec<BlockLine>, &'static str> {
    // Words are measured against a copy of the budget: only the final lines are charged.
    let measure = |word: &str| {
        let mut scratch = budget_dots;
        shape_text(word, height_dots, profile, &mut scratch).map(|(_, advance)| advance)
    };
    let space = measure(" ")?;
    let mut lines: Vec<(String, i64)> = Vec::new();
    for paragraph in text.split(BLOCK_LINE_BREAK) {
        let mut line = String::new();
        let mut width = 0_i64;
        if !paragraph.is_empty() {
            for word in paragraph.split(' ') {
                if word.is_empty() {
                    return Err(
                        "leading, trailing or repeated spaces in a field block are not supported",
                    );
                }
                let advance = measure(word)?;
                if advance > block.width {
                    return Err("a word is wider than its field block");
                }
                if line.is_empty() {
                    width = advance;
                } else if width + space + advance <= block.width {
                    line.push(' ');
                    width += space + advance;
                } else {
                    lines.push((std::mem::take(&mut line), width));
                    width = advance;
                }
                line.push_str(word);
            }
        }
        lines.push((line, width));
    }
    if lines.len() > block.max_lines {
        return Err("the text needs more lines than its field block has");
    }
    let pitch = height_dots + block.spacing;
    let mut placed = Vec::new();
    let mut dy = 0_i64;
    for (text, width) in lines {
        let free = block.width - width;
        let dx = match block.align {
            BlockAlign::Left => 0,
            BlockAlign::Center => free / 2,
            BlockAlign::Right => free,
        };
        if !text.is_empty() {
            placed.push(BlockLine { dx, dy, text });
        }
        dy += pitch;
    }
    Ok(placed)
}

/// Replaces each `^FH` escape (`indicator` and two hexadecimal digits) by its byte.
///
/// Returns `None` when an indicator is not followed by two hexadecimal digits or when the
/// decoded bytes are not UTF-8.
fn decode_hex_escapes(text: &str, indicator: char) -> Option<String> {
    let indicator = u8::try_from(indicator).ok()?;
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        if byte == indicator {
            let digits = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(digits, 16).ok()?);
            i += 3;
        } else {
            out.push(byte);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// GS1-128 symbol: its `(AI, value)` pairs in stream order and its modules.
struct Gs1Symbol {
    elements: Vec<(String, String)>,
    modules: Vec<bool>,
}

/// Encodes the digits that follow Start C and FNC1 as a GS1-128 symbol.
///
/// The stream keeps the
/// printer in subset C, so the digits must come in pairs, and the Zetik encoder must keep
/// both the element order and subset C: the symbol then has one character per digit pair
/// between Start C, FNC1 and the check character.
fn gs1_128_symbol(digits: &str) -> Result<Gs1Symbol, &'static str> {
    if digits.is_empty()
        || !digits.len().is_multiple_of(2)
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("GS1-128 data after Start C and FNC1 must be pairs of digits");
    }
    let report = audit_gs1(digits);
    if !report.is_valid() {
        return Err("the data after FNC1 is not a valid GS1 element string");
    }
    let Ok(encoded) = EncodedGs1::from_elements(report.elements().iter().cloned()) else {
        return Err("the data after FNC1 is not a valid GS1 element string");
    };
    if encoded.element_string() != digits {
        return Err("the Zetik encoder would order the GS1 elements differently");
    }
    let Ok(symbol) = encode_gs1_128("legacy", &encoded) else {
        return Err("barcode data cannot be encoded");
    };
    let expected = CODE128_CHAR_MODULES * (digits.len() / 2 + 3) + CODE128_STOP_MODULES;
    if symbol.modules.len() != expected || symbol.modules[..CODE128_CHAR_MODULES] != CODE128_START_C
    {
        return Err("the Zetik encoder would not keep the data in subset C");
    }
    let elements = encoded
        .elements()
        .iter()
        .map(|element| (element.ai().to_owned(), element.value().to_owned()))
        .collect();
    Ok(Gs1Symbol {
        elements,
        modules: symbol.modules,
    })
}

/// `(AI, value)` pairs, column count and row-major modules of a matrix symbol.
type MatrixSymbol = (Vec<(String, String)>, i64, Vec<bool>);

/// Encodes `^BX` field data that starts with FNC1 as a square GS1 Data Matrix symbol.
///
/// `escape` followed by `1` stands for FNC1. Only a leading FNC1 is accepted, so the data
/// holds no variable-length element before its last one.
fn gs1_datamatrix_symbol(text: &str, escape: char) -> Result<MatrixSymbol, &'static str> {
    let Some(elements) = text
        .strip_prefix(escape)
        .and_then(|rest| rest.strip_prefix('1'))
    else {
        return Err("only Data Matrix data that starts with FNC1 (GS1) is supported");
    };
    if elements.contains(escape) {
        return Err("escape sequences after the leading FNC1 are not supported");
    }
    let report = audit_gs1(elements);
    if !report.is_valid() {
        return Err("the data after FNC1 is not a valid GS1 element string");
    }
    let Ok(encoded) = EncodedGs1::from_elements(report.elements().iter().cloned()) else {
        return Err("the data after FNC1 is not a valid GS1 element string");
    };
    if encoded.element_string() != elements {
        return Err("the Zetik encoder would order the GS1 elements differently");
    }
    let Ok(symbol) = encode_gs1_datamatrix("legacy", &encoded) else {
        return Err("barcode data cannot be encoded");
    };
    if symbol.cols != symbol.rows {
        return Err("the Zetik encoder would not draw a square symbol");
    }
    let pairs = encoded
        .elements()
        .iter()
        .map(|element| (element.ai().to_owned(), element.value().to_owned()))
        .collect();
    Ok((pairs, i64::from(symbol.cols), symbol.modules))
}

/// Tells whether `modules` encodes `text` in Code 128 subset B without any subset switch.
///
/// The check uses only the encoder's output: the symbol must have exactly one character
/// per data byte, start with Start B, and every data character must carry the same bars
/// as when it is encoded alone (where no compaction is possible).
fn is_plain_subset_b(text: &str, modules: &[bool]) -> bool {
    let expected = CODE128_CHAR_MODULES * (text.len() + 2) + CODE128_STOP_MODULES;
    if modules.len() != expected || modules[..CODE128_CHAR_MODULES] != CODE128_START_B {
        return false;
    }
    text.char_indices().all(|(idx, ch)| {
        let mut buf = [0_u8; 4];
        let Ok(single) = encode_code128_raw("legacy", ch.encode_utf8(&mut buf)) else {
            return false;
        };
        let at = CODE128_CHAR_MODULES * (idx + 1);
        single
            .modules
            .get(CODE128_CHAR_MODULES..2 * CODE128_CHAR_MODULES)
            == modules.get(at..at + CODE128_CHAR_MODULES)
    })
}

/// Reads the integer at `idx`: `Ok(None)` when absent or empty, `Err` when malformed.
/// Commands a format may hold without printing a label: they set or clear printer state.
const ZPL_SETUP_COMMANDS: [&str; 15] = [
    "^XA", "^XZ", "^FS", "^ID", "^PW", "^LL", "^LH", "^CF", "^BY", "~DG", "^PO", "^LR", "^PM",
    "^JM", "^LS",
];

/// True when the format around `commands[index]` holds only setup commands.
///
/// The format runs from the command after the previous `^XZ` to the next `^XZ`, or to the
/// end of the stream.
fn in_setup_format(commands: &[LegacyCommand], index: usize) -> bool {
    let start = commands[..index]
        .iter()
        .rposition(|cmd| cmd.name == "^XZ")
        .map_or(0, |end| end + 1);
    let end = commands[index..]
        .iter()
        .position(|cmd| cmd.name == "^XZ")
        .map_or(commands.len(), |end| index + end + 1);
    commands[start..end].iter().all(|cmd| {
        cmd.support == SupportLevel::Ignored || ZPL_SETUP_COMMANDS.contains(&cmd.name.as_str())
    })
}

/// Reads a one-letter setting: `Some(true)` for `on`, `Some(false)` for any other letter
/// or no parameter, `None` when the parameter is not one letter.
fn setup_flag(parts: &[&str], on: char) -> Option<bool> {
    let raw = parts.first().copied().unwrap_or_default();
    let mut chars = raw.chars();
    match (chars.next(), chars.next()) {
        (None, _) => Some(false),
        (Some(letter), None) if letter.is_ascii_alphabetic() => {
            Some(letter.eq_ignore_ascii_case(&on))
        }
        _ => None,
    }
}

fn int_at(parts: &[&str], idx: usize) -> Result<Option<i64>, ()> {
    match parts.get(idx) {
        None | Some(&"") => Ok(None),
        Some(raw) => raw.parse::<i64>().map(Some).map_err(|_| ()),
    }
}

/// Reads an `x,y` pair that defaults to zero and must stay inside the label range.
fn origin(parts: &[&str]) -> Option<(i64, i64)> {
    let x = int_at(parts, 0).ok()?.unwrap_or(0);
    let y = int_at(parts, 1).ok()?.unwrap_or(0);
    in_range(x, y).then_some((x, y))
}

pub(crate) fn in_range(x: i64, y: i64) -> bool {
    (0..=MAX_DOTS).contains(&x) && (0..=MAX_DOTS).contains(&y)
}

/// Accepts a font height in range whose width is absent, zero or equal to the height.
fn valid_font_size(height: i64, width: Option<i64>) -> bool {
    (1..=MAX_DOTS).contains(&height) && width.is_none_or(|w| w == 0 || w == height)
}
