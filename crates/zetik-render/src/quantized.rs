//! Quantized intermediate label plan (`QuantizedLabel`) and diagnostic metadata.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};
use zetik_gs1::EncodedGs1;
use zetik_ir::{
    Barcode1dSymbology, Barcode2dSymbology, DitherMode, DocumentId, InkChannel, Orientation,
    TextAlign,
};

use crate::bitmap::Bitmap1Bit;
use crate::font::EmbeddedFontFamily;
use crate::geometry::{DotPoint, DotRect};
use crate::overlay::OverlayBox;
use crate::profile::ThermalHeadProfile;

/// Severity level for a non-fatal [`RenderDiagnostic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderDiagnosticSeverity {
    /// Informational audit note (for example, smart Dot-Snapping promotion).
    Info,
    /// Advisory warning that does not block printing.
    Warning,
}

/// Machine-readable code identifying a [`RenderDiagnostic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RenderDiagnosticCode {
    /// Barcode module width was promoted from `floor` to `ceil` to preserve GS1 floor.
    ModulePromotedToCeil,
    /// Layer was partially clipped against the physical thermal canvas bounds.
    ClippedToCanvas,
    /// Rich text font size was reduced via `auto_shrink` to fit its bounding box.
    TextAutoShrunk,
}

/// Structured audit diagnostic emitted during [`prepare_label`](crate::prepare_label).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderDiagnostic {
    /// Source layer identifier (or `"canvas"`).
    pub layer_id: String,
    /// Diagnostic severity.
    pub severity: RenderDiagnosticSeverity,
    /// Machine-readable diagnostic code.
    pub code: RenderDiagnosticCode,
    /// Human-readable explanation.
    pub message: String,
}

/// Quantized rectangular box layer in final post-orientation thermal dot coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantizedShapeBox {
    /// Source IR `layer_id`.
    pub layer_id: String,
    /// Final bounding box in thermal dots.
    pub bounds: DotRect,
    /// Border stroke thickness in thermal dots (`0` when unfilled or borderless).
    pub stroke_dots: i64,
    /// Corner radius in thermal dots (`0` for sharp 90-degree corners).
    pub corner_radius_dots: i64,
    /// Whether the interior of the box is filled solid black.
    pub filled: bool,
    /// Ink plane the box prints on.
    #[serde(default, skip_serializing_if = "InkChannel::is_black")]
    pub ink_channel: InkChannel,
}

/// Quantized line segment layer in final post-orientation thermal dot coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantizedLine {
    /// Source IR `layer_id`.
    pub layer_id: String,
    /// Start endpoint in thermal dots.
    pub start: DotPoint,
    /// End endpoint in thermal dots.
    pub end: DotPoint,
    /// Stroke thickness in thermal dots.
    pub stroke_dots: i64,
    /// Ink plane the line prints on.
    #[serde(default, skip_serializing_if = "InkChannel::is_black")]
    pub ink_channel: InkChannel,
}

/// Quantized closed polygon layer in final post-orientation thermal dot coordinates.
///
/// The `raster` is computed in integer nanometers against each dot center, so it keeps
/// sub-dot vertex precision; `points` are the same vertices rounded to dots for vector
/// consumers such as PDF/A.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantizedPolygon {
    /// Source IR `layer_id`.
    pub layer_id: String,
    /// Final bounding box of the painted dots (clipped to the canvas) in thermal dots.
    pub bounds: DotRect,
    /// Post-orientation vertices rounded to thermal dots.
    pub points: Vec<DotPoint>,
    /// Outline stroke thickness in thermal dots (`0` for a fill only).
    pub stroke_dots: i64,
    /// Whether the polygon interior is filled solid.
    pub filled: bool,
    /// Ink plane the polygon prints on.
    #[serde(default, skip_serializing_if = "InkChannel::is_black")]
    pub ink_channel: InkChannel,
    /// Pre-rasterized 1-bit bitmap matching `bounds`.
    pub raster: Bitmap1Bit,
}

/// Styled text run produced after evaluating expressions and EU INCO allergen formatting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyledTextSpan {
    /// Text content of this styled run.
    pub text: String,
    /// Whether this run renders in boldface.
    pub bold: bool,
    /// Whether this run renders with a baseline underline.
    pub underline: bool,
}

/// Quantized rich-text layer with resolved font size, styled spans, and 1-bit monochrome block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantizedRichText {
    /// Source IR `layer_id`.
    pub layer_id: String,
    /// Final post-orientation bounding box in thermal dots.
    pub bounds: DotRect,
    /// Resolved embedded font family.
    pub font_family: EmbeddedFontFamily,
    /// Final resolved font size in micrometers after optional `auto_shrink`.
    pub resolved_font_size_um: i64,
    /// Horizontal alignment applied to each wrapped line.
    pub align: TextAlign,
    /// Effective clockwise rotation combining layer and canvas orientation.
    pub effective_rotation: Orientation,
    /// Ordered styled text spans (preserving EU INCO allergen emphasis for PDF/A and raster).
    pub spans: Vec<StyledTextSpan>,
    /// Pre-rasterized 1-bit monochrome bitmap in final post-orientation dot coordinates.
    pub raster: Bitmap1Bit,
    /// Whether the glyph dots invert the dots below them instead of blackening them.
    pub reverse: bool,
    /// Ink plane the glyphs print on.
    #[serde(default, skip_serializing_if = "InkChannel::is_black")]
    pub ink_channel: InkChannel,
}

/// Quantized column header and width definition for a [`QuantizedDynamicTable`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantizedTableColumn {
    /// Column header label text.
    pub header: String,
    /// Snapped column width in thermal dots.
    pub width_dots: i64,
    /// Horizontal text alignment inside this column.
    pub align: TextAlign,
}

/// Quantized single-page slice of a paginated [`zetik_ir::DynamicTableLayer`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantizedDynamicTable {
    /// Source IR `layer_id`.
    pub layer_id: String,
    /// Final post-orientation bounding box in thermal dots.
    pub bounds: DotRect,
    /// Grid border stroke thickness in thermal dots.
    pub stroke_dots: i64,
    /// Snapped header row height in thermal dots.
    pub header_height_dots: i64,
    /// Snapped data row height in thermal dots.
    pub row_height_dots: i64,
    /// Ordered column metadata.
    pub columns: Vec<QuantizedTableColumn>,
    /// Row cell values rendered on this page (each row aligns with `columns`).
    pub rows: Vec<Vec<String>>,
    /// Pre-rasterized 1-bit monochrome table bitmap in final post-orientation dot coordinates.
    pub raster: Bitmap1Bit,
}

/// Quantized 1D linear barcode layer in final post-orientation thermal dot coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantizedBarcode1d {
    /// Source IR `layer_id`.
    pub layer_id: String,
    /// 1D barcode symbology.
    pub symbology: Barcode1dSymbology,
    /// Outer layer bounding box including redistributed Quiet Zones in thermal dots.
    pub bounds: DotRect,
    /// Active encoded bar area excluding Quiet Zones and HRI in thermal dots.
    pub symbol_bounds: DotRect,
    /// Reserved Human Readable Interpretation bounding box when `show_human_readable` is enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hri_bounds: Option<DotRect>,
    /// Effective composed rotation (layer rotation composed with canvas orientation).
    pub rotation: Orientation,
    /// Snapped narrow bar (X-dimension) width in integer thermal dots.
    pub module_dots: i64,
    /// Whether smart Dot-Snapping promoted the module width from `floor` to `ceil`.
    pub promoted_to_ceil: bool,
    /// Redistributed left Quiet Zone width in local barcode thermal dots.
    pub quiet_zone_left_dots: i64,
    /// Redistributed right Quiet Zone width in local barcode thermal dots.
    pub quiet_zone_right_dots: i64,
    /// Whether the Human Readable Interpretation should be rendered below the bars.
    pub show_human_readable: bool,
    /// Human Readable Interpretation string for the encoded barcode.
    pub hri: String,
    /// Canonical encoded payload string (raw `0x1D` element string for GS1-128).
    pub payload: String,
    /// Validated GS1 payload contract when the symbology is GS1-128.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gs1: Option<EncodedGs1>,
    /// Encoded 1D bar pattern (`true` = heated black bar, `false` = white space).
    pub modules: Vec<bool>,
}

/// Quantized 2D matrix barcode layer in final post-orientation thermal dot coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantizedBarcode2d {
    /// Source IR `layer_id`.
    pub layer_id: String,
    /// 2D barcode symbology.
    pub symbology: Barcode2dSymbology,
    /// Outer layer bounding box including redistributed Quiet Zones in thermal dots.
    pub bounds: DotRect,
    /// Active encoded matrix area excluding Quiet Zones in thermal dots.
    pub symbol_bounds: DotRect,
    /// Effective composed rotation (layer rotation composed with canvas orientation).
    pub rotation: Orientation,
    /// Snapped cell (module) size in integer thermal dots.
    pub module_dots: i64,
    /// Whether smart Dot-Snapping promoted the module size from `floor` to `ceil`.
    pub promoted_to_ceil: bool,
    /// Redistributed left Quiet Zone margin in local barcode thermal dots.
    pub quiet_zone_left_dots: i64,
    /// Redistributed right Quiet Zone margin in local barcode thermal dots.
    pub quiet_zone_right_dots: i64,
    /// Redistributed top Quiet Zone margin in local barcode thermal dots.
    pub quiet_zone_top_dots: i64,
    /// Redistributed bottom Quiet Zone margin in local barcode thermal dots.
    pub quiet_zone_bottom_dots: i64,
    /// Canonical encoded payload string (GS1 element string, Digital Link URI, or raw text).
    pub payload: String,
    /// Optional Human Readable Interpretation when the symbology carries GS1 elements.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hri: Option<String>,
    /// Validated GS1 payload contract when the symbology is GS1 `DataMatrix`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gs1: Option<EncodedGs1>,
    /// Matrix width in logical modules (columns).
    pub cols: u32,
    /// Matrix height in logical modules (rows).
    pub rows: u32,
    /// Row-major encoded matrix modules (`true` = heated black cell, `false` = white cell).
    pub modules: Vec<bool>,
}

/// Quantized 1-bit monochrome graphic layer in final post-orientation thermal dot coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantizedMonochromeGraphic {
    /// Source IR `layer_id`.
    pub layer_id: String,
    /// Asset identifier from `MonochromeGraphicLayer.asset_ref`.
    pub asset_ref: String,
    /// Final bounding box in thermal dots.
    pub bounds: DotRect,
    /// Dithering algorithm applied during quantification.
    pub dither_mode: DitherMode,
    /// Final composed clockwise orientation (layer rotation plus canvas orientation).
    pub orientation: Orientation,
    /// Pre-dithered, post-orientation 1-bit monochrome bitmap matching `bounds`.
    pub bitmap: Bitmap1Bit,
    /// Ink plane the graphic prints on.
    #[serde(default, skip_serializing_if = "InkChannel::is_black")]
    pub ink_channel: InkChannel,
}

/// Resolved, dot-snapped layer ready for 1-bit rasterization or native printer transpilation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum QuantizedLayer {
    /// Rectangular or rounded box primitive.
    ShapeBox(QuantizedShapeBox),
    /// Straight line segment primitive.
    Line(QuantizedLine),
    /// Rich text block with embedded typography and EU INCO styling.
    RichText(QuantizedRichText),
    /// Paginated dynamic table slice with repeated headers and grid borders.
    DynamicTable(QuantizedDynamicTable),
    /// Linear 1D barcode primitive.
    Barcode1d(QuantizedBarcode1d),
    /// Matrix 2D barcode primitive.
    Barcode2d(QuantizedBarcode2d),
    /// Pre-dithered 1-bit monochrome graphic block.
    MonochromeGraphic(QuantizedMonochromeGraphic),
    /// Closed polygon outline or fill (for example a GHS / CLP hazard diamond).
    Polygon(QuantizedPolygon),
}

impl QuantizedLayer {
    /// Returns the source IR `layer_id` for this quantized layer.
    #[must_use]
    pub fn layer_id(&self) -> &str {
        match self {
            Self::ShapeBox(b) => &b.layer_id,
            Self::Line(l) => &l.layer_id,
            Self::RichText(rt) => &rt.layer_id,
            Self::DynamicTable(dt) => &dt.layer_id,
            Self::Barcode1d(b) => &b.layer_id,
            Self::Barcode2d(b) => &b.layer_id,
            Self::MonochromeGraphic(g) => &g.layer_id,
            Self::Polygon(p) => &p.layer_id,
        }
    }

    /// Returns the ink plane this layer prints on.
    ///
    /// Barcodes and dynamic tables always print on [`InkChannel::Black`].
    #[must_use]
    pub const fn ink_channel(&self) -> InkChannel {
        match self {
            Self::ShapeBox(b) => b.ink_channel,
            Self::Line(l) => l.ink_channel,
            Self::RichText(rt) => rt.ink_channel,
            Self::MonochromeGraphic(g) => g.ink_channel,
            Self::Polygon(p) => p.ink_channel,
            Self::DynamicTable(_) | Self::Barcode1d(_) | Self::Barcode2d(_) => InkChannel::Black,
        }
    }

    /// Moves this layer to the [`InkChannel::Black`] plane.
    fn into_black(mut self) -> Self {
        match &mut self {
            Self::ShapeBox(b) => b.ink_channel = InkChannel::Black,
            Self::Line(l) => l.ink_channel = InkChannel::Black,
            Self::RichText(rt) => rt.ink_channel = InkChannel::Black,
            Self::MonochromeGraphic(g) => g.ink_channel = InkChannel::Black,
            Self::Polygon(p) => p.ink_channel = InkChannel::Black,
            Self::DynamicTable(_) | Self::Barcode1d(_) | Self::Barcode2d(_) => {}
        }
        self
    }

    /// Returns the bounding box of this layer in final thermal dots.
    #[must_use]
    pub fn bounds(&self) -> DotRect {
        match self {
            Self::ShapeBox(b) => b.bounds,
            Self::Line(l) => crate::geometry::line_bounding_rect(l.start, l.end, l.stroke_dots),
            Self::RichText(rt) => rt.bounds,
            Self::DynamicTable(dt) => dt.bounds,
            Self::Barcode1d(b) => b.bounds,
            Self::Barcode2d(b) => b.bounds,
            Self::MonochromeGraphic(g) => g.bounds,
            Self::Polygon(p) => p.bounds,
        }
    }
}

/// Resolved, integer-dot thermal label plan consumed by `rasterize()` and `zetik-backends`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuantizedLabel {
    /// Source [`DocumentId`] from the originating `LabelDocument`.
    pub document_id: DocumentId,
    /// Physical thermal head profile used for Dot-Snapping.
    pub profile: ThermalHeadProfile,
    /// Zero-based page index (for multi-page paginated labels).
    pub page_index: u32,
    /// Total number of pages produced for this label document (`>= 1`).
    pub total_pages: u32,
    /// Final post-orientation label width in thermal dots.
    pub width_dots: u32,
    /// Final post-orientation label height in thermal dots.
    pub height_dots: u32,
    /// Applied canvas orientation.
    pub canvas_orientation: Orientation,
    /// Snapped inter-label gap in thermal dots.
    pub gap_dots: u32,
    /// Ordered list of quantized layers in z-order.
    pub layers: Vec<QuantizedLayer>,
    /// Structured dot-space overlay boxes for previews and Quiet Zone inspection.
    pub overlays: Vec<OverlayBox>,
    /// Non-blocking audit diagnostics emitted during quantification.
    pub diagnostics: Vec<RenderDiagnostic>,
}

impl QuantizedLabel {
    /// Returns `true` when at least one layer prints on [`InkChannel::SpotRed`].
    #[must_use]
    pub fn has_spot_red(&self) -> bool {
        self.layers
            .iter()
            .any(|layer| layer.ink_channel() == InkChannel::SpotRed)
    }

    /// Returns a copy of this label that keeps only the layers printing on `channel`.
    ///
    /// Overlays are filtered the same way, and the kept layers are moved to
    /// [`InkChannel::Black`]. Each plane is then a regular monochrome label that any
    /// 1-bit backend can compile, which is how dual-head printers receive two
    /// synchronized planes.
    #[must_use]
    pub fn ink_plane(&self, channel: InkChannel) -> Self {
        let layers: Vec<QuantizedLayer> = self
            .layers
            .iter()
            .filter(|layer| layer.ink_channel() == channel)
            .cloned()
            .map(QuantizedLayer::into_black)
            .collect();
        let kept: std::collections::BTreeSet<&str> =
            layers.iter().map(QuantizedLayer::layer_id).collect();
        let overlays = self
            .overlays
            .iter()
            .filter(|overlay| kept.contains(overlay.layer_id.as_str()))
            .cloned()
            .collect();
        Self {
            document_id: self.document_id,
            profile: self.profile,
            page_index: self.page_index,
            total_pages: self.total_pages,
            width_dots: self.width_dots,
            height_dots: self.height_dots,
            canvas_orientation: self.canvas_orientation,
            gap_dots: self.gap_dots,
            layers,
            overlays,
            diagnostics: self.diagnostics.clone(),
        }
    }
}
