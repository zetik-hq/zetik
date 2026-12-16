//! Comparator: two rasters and their element lists in, an equivalence verdict out.
//!
//! The comparison runs on the native dot grid of the legacy stream, one layer at a time.
//! Elements of the two sides are paired by the source offset of the legacy command that
//! draws them. Each pair is judged by the rule of its kind:
//!
//! - text: the four edges of the bounding boxes differ by at most
//!   [`Tolerances::text_dots`];
//! - barcodes: identical symbology, encoded data, module width and bounding box. The
//!   facts come from the legacy stream and from the IR; no barcode image is decoded;
//! - every other kind (lines, boxes, reverse areas, graphics): inside the bounding boxes
//!   of the pair, every black dot of one raster has a black dot of the other raster at
//!   most [`Tolerances::shape_dots`] away, in both directions.
//!
//! Dots that belong to a text or a barcode are left out of the dot rule of the shapes
//! around them: they are judged by their own layer.
//!
//! Ink that lies outside every element of both sides is compared too, by the dot rule
//! over the whole raster. One such dot without a counterpart makes the label not
//! equivalent ([`EquivalenceVerdict::stray_dots_outside_elements`]).
//!
//! An element one side draws from a raster copy ([`DrawnElement::rasterized`], set for a
//! raster fallback) is judged by the dot rule whatever its kind, and masks nothing.

// Rust guideline compliant 2026-12-09

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use zetik_render::{Bitmap1Bit, DotRect};

use crate::field::ElementKind;
use crate::interpreter::{DrawnElement, ReferenceRender};

/// Starting tolerance of the dot rule, in dots.
///
/// Set by the equivalence specification; it is calibrated on the golden corpus before the
/// first certificate is issued. Changing it invalidates every certificate issued with the
/// previous value.
const DEFAULT_SHAPE_DOTS: u32 = 1;
/// Starting tolerance of the text bounding-box rule, in dots.
///
/// Set by the equivalence specification, with the same calibration and certificate
/// constraints as [`DEFAULT_SHAPE_DOTS`].
const DEFAULT_TEXT_DOTS: u32 = 2;

/// Tolerances of the equivalence rules, in dots of the legacy grid.
///
/// # Examples
///
/// ```
/// use zetik_migrate::Tolerances;
///
/// let tolerances = Tolerances::default();
/// assert_eq!((tolerances.shape_dots, tolerances.text_dots), (1, 2));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tolerances {
    /// Largest distance between a black dot and its counterpart for shapes, reverse areas
    /// and graphics. The distance is the larger of the horizontal and vertical offsets.
    pub shape_dots: u32,
    /// Largest offset of each edge of a text bounding box.
    pub text_dots: u32,
}

impl Tolerances {
    /// Starting values of the specification: 1 dot for shapes, 2 dots for text.
    pub(crate) const STARTING: Self = Self {
        shape_dots: DEFAULT_SHAPE_DOTS,
        text_dots: DEFAULT_TEXT_DOTS,
    };
}

impl Default for Tolerances {
    /// Returns the starting values of the specification: 1 dot for shapes, 2 for text.
    fn default() -> Self {
        Self::STARTING
    }
}

/// One side of a comparison: a raster and the elements drawn into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LabelSide<'a> {
    /// Raster of the label, one bit per dot.
    pub raster: &'a Bitmap1Bit,
    /// Elements drawn into the raster.
    pub elements: &'a [DrawnElement],
    /// `true` when part of the label is missing from this side.
    pub incomplete: bool,
}

impl ReferenceRender {
    /// Returns the reference rendering as one side of a comparison.
    #[must_use]
    pub fn side(&self) -> LabelSide<'_> {
        LabelSide {
            raster: &self.raster,
            elements: &self.elements,
            incomplete: self.incomplete,
        }
    }
}

/// Outcome of an equivalence verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Equivalence {
    /// Both sides are complete and every layer passes its rule.
    Equivalent,
    /// Both sides are complete and at least one layer fails its rule.
    NotEquivalent,
    /// Part of the label was not understood; the label can never be equivalent.
    Incomplete,
}

/// Rule a layer was judged by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerRule {
    /// Black dots matched within [`Tolerances::shape_dots`].
    Dots,
    /// Bounding box matched within [`Tolerances::text_dots`].
    TextBox,
    /// Identical symbology, encoded data, module width and position.
    BarcodeData,
}

/// Result of one layer of an equivalence verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerResult {
    /// Kind of the legacy element, or of the Zetik element when the legacy one is missing.
    pub kind: ElementKind,
    /// Rule the layer was judged by.
    pub rule: LayerRule,
    /// Byte offset in the legacy source of the command that draws the element.
    pub offset: usize,
    /// One-based source line of that command.
    pub line: u32,
    /// Identifiers of the IR layers that draw the element.
    ///
    /// Filled by [`import`](crate::import); empty when the verdict comes from
    /// [`compare`] alone, which sees no IR document.
    pub layer_ids: Vec<String>,
    /// `true` when the layer passes its rule.
    pub passed: bool,
    /// Why the layer fails, in plain words; empty when it passes.
    pub detail: String,
}

/// Equivalence verdict of one label, with the result per layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EquivalenceVerdict {
    /// Outcome for the whole label.
    pub outcome: Equivalence,
    /// Tolerances the rules were applied with.
    pub tolerances: Tolerances,
    /// `false` when the two rasters do not have the same size in dots.
    pub label_size_matches: bool,
    /// Count of black dots outside every element that the other raster does not have
    /// within [`Tolerances::shape_dots`], both directions added. Zero when none.
    #[serde(default)]
    pub stray_dots_outside_elements: u64,
    /// Result per layer: legacy elements in drawing order, then Zetik elements that have
    /// no legacy counterpart.
    pub layers: Vec<LayerResult>,
}

/// Compares a legacy reference rendering with the Zetik rendering of the same label.
///
/// The outcome is [`Equivalence::Incomplete`] as soon as one side is incomplete, whatever
/// the layers say. Otherwise it is [`Equivalence::Equivalent`] when the rasters have the
/// same size, every layer passes and the ink outside every element matches, and
/// [`Equivalence::NotEquivalent`] in every other case. An element present on one side
/// only fails.
///
/// # Examples
///
/// ```
/// use zetik_migrate::{Equivalence, Tolerances, compare, interpret, parse_zpl};
/// use zetik_render::ThermalHeadProfile;
///
/// let stream = parse_zpl(b"^XA^PW40^LL30^FO5,4^GB10,6,6^FS^XZ");
/// let render = interpret(&stream, ThermalHeadProfile::Dpi203)?;
/// let verdict = compare(&render.side(), &render.side(), &Tolerances::default());
/// assert_eq!(verdict.outcome, Equivalence::Equivalent);
/// # Ok::<(), zetik_migrate::MigrateError>(())
/// ```
#[must_use]
pub fn compare(
    legacy: &LabelSide<'_>,
    zetik: &LabelSide<'_>,
    tolerances: &Tolerances,
) -> EquivalenceVerdict {
    let rasterized: BTreeSet<usize> = legacy
        .elements
        .iter()
        .chain(zetik.elements)
        .filter(|element| element.rasterized)
        .map(|element| element.offset)
        .collect();
    let rule = |element: &DrawnElement| {
        if rasterized.contains(&element.offset) {
            LayerRule::Dots
        } else {
            rule_of(element.kind)
        }
    };
    let masked = masked_rects(legacy, zetik, *tolerances, &rule);
    let mut unpaired: BTreeMap<usize, &DrawnElement> = zetik
        .elements
        .iter()
        .map(|element| (element.offset, element))
        .collect();

    // Rectangles a layer answers for: the dots outside all of them belong to no element.
    let mut claimed = masked.clone();
    let mut layers = Vec::with_capacity(legacy.elements.len());
    for element in legacy.elements {
        let other = unpaired.remove(&element.offset);
        claimed.push(other.map_or(element.bounds, |other| union(element.bounds, other.bounds)));
        let detail = match other {
            Some(other) => {
                let pair = Pair {
                    legacy: element,
                    zetik: other,
                    rule: rule(element),
                };
                judge(&pair, legacy, zetik, *tolerances, &masked)
            }
            None => Some("the Zetik rendering has no element for this legacy command".to_owned()),
        };
        layers.push(layer_result(element, rule(element), detail));
    }
    // Remaining Zetik elements, in source order.
    for element in unpaired.into_values() {
        claimed.push(element.bounds);
        let detail = "the legacy stream draws no element at this position".to_owned();
        layers.push(layer_result(element, rule(element), Some(detail)));
    }
    claimed.retain(|rect| !is_empty(*rect));

    let reach = i64::from(tolerances.shape_dots);
    let stray_dots_outside_elements =
        stray_dots_outside(legacy.raster, zetik.raster, reach, &claimed)
            + stray_dots_outside(zetik.raster, legacy.raster, reach, &claimed);
    let label_size_matches = legacy.raster.width_dots() == zetik.raster.width_dots()
        && legacy.raster.height_dots() == zetik.raster.height_dots();
    let outcome = if legacy.incomplete || zetik.incomplete {
        Equivalence::Incomplete
    } else if label_size_matches
        && stray_dots_outside_elements == 0
        && layers.iter().all(|layer| layer.passed)
    {
        Equivalence::Equivalent
    } else {
        Equivalence::NotEquivalent
    };
    EquivalenceVerdict {
        outcome,
        tolerances: *tolerances,
        label_size_matches,
        stray_dots_outside_elements,
        layers,
    }
}

/// Returns the rule that judges elements of `kind`.
const fn rule_of(kind: ElementKind) -> LayerRule {
    match kind {
        ElementKind::Text => LayerRule::TextBox,
        ElementKind::Barcode => LayerRule::BarcodeData,
        _ => LayerRule::Dots,
    }
}

/// One legacy element, the Zetik element at the same offset and the rule that judges them.
struct Pair<'a> {
    legacy: &'a DrawnElement,
    zetik: &'a DrawnElement,
    rule: LayerRule,
}

fn layer_result(element: &DrawnElement, rule: LayerRule, failure: Option<String>) -> LayerResult {
    LayerResult {
        kind: element.kind,
        rule,
        offset: element.offset,
        line: element.line,
        layer_ids: Vec::new(),
        passed: failure.is_none(),
        detail: failure.unwrap_or_default(),
    }
}

/// Judges one pair of elements; returns why it fails, or `None` when it passes.
fn judge(
    pair: &Pair<'_>,
    legacy_side: &LabelSide<'_>,
    zetik_side: &LabelSide<'_>,
    tolerances: Tolerances,
    masked: &[DotRect],
) -> Option<String> {
    let (legacy, zetik) = (pair.legacy, pair.zetik);
    if legacy.kind != zetik.kind {
        return Some(format!(
            "the legacy element is a {:?}, the Zetik element is a {:?}",
            legacy.kind, zetik.kind
        ));
    }
    match pair.rule {
        LayerRule::TextBox => judge_text(legacy.bounds, zetik.bounds, tolerances.text_dots),
        LayerRule::BarcodeData => judge_barcode(legacy, zetik),
        LayerRule::Dots => {
            let region = union(legacy.bounds, zetik.bounds);
            let reach = i64::from(tolerances.shape_dots);
            let stray = stray_dots(legacy_side.raster, zetik_side.raster, region, reach, masked)
                + stray_dots(zetik_side.raster, legacy_side.raster, region, reach, masked);
            (stray > 0)
                .then(|| format!("{stray} black dot(s) have no counterpart within {reach} dot(s)"))
        }
    }
}

fn judge_text(legacy: DotRect, zetik: DotRect, text_dots: u32) -> Option<String> {
    // A text without any ink has no box to place: it passes when both sides agree.
    if is_empty(legacy) && is_empty(zetik) {
        return None;
    }
    let worst = [
        legacy.x - zetik.x,
        legacy.y - zetik.y,
        legacy.right() - zetik.right(),
        legacy.bottom() - zetik.bottom(),
    ]
    .into_iter()
    .map(i64::abs)
    .max()
    .unwrap_or(0);
    (worst > i64::from(text_dots)).then(|| {
        format!("a bounding box edge is {worst} dot(s) away, the tolerance is {text_dots}")
    })
}

fn judge_barcode(legacy: &DrawnElement, zetik: &DrawnElement) -> Option<String> {
    let (Some(expected), Some(actual)) = (&legacy.barcode, &zetik.barcode) else {
        return Some("the barcode facts are missing on one side".to_owned());
    };
    if expected.symbology != actual.symbology {
        return Some(format!(
            "symbology differs: {:?} in the legacy stream, {:?} in the IR",
            expected.symbology, actual.symbology
        ));
    }
    if expected.data != actual.data {
        return Some("encoded data differs between the legacy stream and the IR".to_owned());
    }
    if expected.module_dots != actual.module_dots {
        return Some(format!(
            "module width differs: {} dot(s) in the legacy stream, {} in the IR",
            expected.module_dots, actual.module_dots
        ));
    }
    (legacy.bounds != zetik.bounds).then(|| {
        format!(
            "position differs: {:?} in the legacy stream, {:?} in the IR",
            legacy.bounds, zetik.bounds
        )
    })
}

/// Rectangles whose dots belong to a text or a barcode of either side.
///
/// Text boxes are grown by the text tolerance, because a glyph may sit that far from the
/// box of the other side. A rasterized text or barcode is judged by the dot rule (`rule`
/// says so) and masks nothing.
fn masked_rects(
    legacy: &LabelSide<'_>,
    zetik: &LabelSide<'_>,
    tolerances: Tolerances,
    rule: &impl Fn(&DrawnElement) -> LayerRule,
) -> Vec<DotRect> {
    let grow = i64::from(tolerances.text_dots);
    legacy
        .elements
        .iter()
        .chain(zetik.elements)
        .filter_map(|element| match rule(element) {
            LayerRule::TextBox => Some(DotRect::new(
                element.bounds.x - grow,
                element.bounds.y - grow,
                element.bounds.width + 2 * grow,
                element.bounds.height + 2 * grow,
            )),
            LayerRule::BarcodeData => Some(element.bounds),
            LayerRule::Dots => None,
        })
        .collect()
}

const fn is_empty(rect: DotRect) -> bool {
    rect.width <= 0 || rect.height <= 0
}

/// Smallest rectangle that covers `a` and `b`; a rectangle without area is ignored.
pub(crate) fn union(a: DotRect, b: DotRect) -> DotRect {
    if is_empty(b) {
        return a;
    }
    if is_empty(a) {
        return b;
    }
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    DotRect::new(
        x,
        y,
        a.right().max(b.right()) - x,
        a.bottom().max(b.bottom()) - y,
    )
}

fn covers(rect: DotRect, x: i64, y: i64) -> bool {
    x >= rect.x && x < rect.right() && y >= rect.y && y < rect.bottom()
}

/// Counts the black dots of `from` outside every `claimed` rectangle that have no black
/// dot of `to` within `reach` dots horizontally and vertically.
fn stray_dots_outside(from: &Bitmap1Bit, to: &Bitmap1Bit, reach: i64, claimed: &[DotRect]) -> u64 {
    let stride = from.row_stride_bytes();
    if stride == 0 {
        return 0;
    }
    let width = i64::from(from.width_dots());
    let mut stray = 0_u64;
    for (y, row) in (0_i64..).zip(from.as_bytes().chunks(stride)) {
        // Most of a label is blank: only the bytes that hold ink are looked at dot by dot.
        for (first_x, _) in (0_i64..)
            .step_by(8)
            .zip(row)
            .filter(|&(_, &byte)| byte != 0)
        {
            for x in first_x..(first_x + 8).min(width) {
                if !from.get_dot(x, y) || claimed.iter().any(|rect| covers(*rect, x, y)) {
                    continue;
                }
                let matched = (y - reach..=y + reach)
                    .any(|ny| (x - reach..=x + reach).any(|nx| to.get_dot(nx, ny)));
                stray += u64::from(!matched);
            }
        }
    }
    stray
}

/// Counts the black dots of `from` inside `region` that have no black dot of `to` within
/// `reach` dots horizontally and vertically.
fn stray_dots(
    from: &Bitmap1Bit,
    to: &Bitmap1Bit,
    region: DotRect,
    reach: i64,
    masked: &[DotRect],
) -> u64 {
    let x_end = region.right().min(i64::from(from.width_dots()));
    let y_end = region.bottom().min(i64::from(from.height_dots()));
    let mut stray = 0_u64;
    for y in region.y.max(0)..y_end {
        for x in region.x.max(0)..x_end {
            if !from.get_dot(x, y) || masked.iter().any(|rect| covers(*rect, x, y)) {
                continue;
            }
            let matched = (y - reach..=y + reach)
                .any(|ny| (x - reach..=x + reach).any(|nx| to.get_dot(nx, ny)));
            stray += u64::from(!matched);
        }
    }
    stray
}
