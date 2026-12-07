//! Quantized intermediate label plan (`QuantizedLabel`) and diagnostic metadata.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};
use zetik_gs1::EncodedGs1;
use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, DitherMode, DocumentId, Orientation};

use crate::bitmap::Bitmap1Bit;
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
    /// Linear 1D barcode primitive.
    Barcode1d(QuantizedBarcode1d),
    /// Matrix 2D barcode primitive.
    Barcode2d(QuantizedBarcode2d),
    /// Pre-dithered 1-bit monochrome graphic block.
    MonochromeGraphic(QuantizedMonochromeGraphic),
}

impl QuantizedLayer {
    /// Returns the source IR `layer_id` for this quantized layer.
    #[must_use]
    pub fn layer_id(&self) -> &str {
        match self {
            Self::ShapeBox(b) => &b.layer_id,
            Self::Line(l) => &l.layer_id,
            Self::Barcode1d(b) => &b.layer_id,
            Self::Barcode2d(b) => &b.layer_id,
            Self::MonochromeGraphic(g) => &g.layer_id,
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
