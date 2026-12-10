//! Structured dot-space overlay bounding boxes for interactive thermal previews.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};

use crate::geometry::DotRect;

/// Semantic category of an [`OverlayBox`] exposed to preview and audit consumers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OverlayKind {
    /// Overall snapped bounding box of a layer.
    LayerBounds,
    /// Mandatory clear Quiet Zone margin surrounding a barcode symbol.
    QuietZone,
    /// Active encoded bar/module area of a 1D or 2D barcode.
    BarcodeSymbol,
    /// Quantized rectangular shape layer.
    ShapeBox,
    /// Quantized line segment bounding box.
    Line,
    /// Quantized rich text box.
    TextBox,
    /// Quantized monochrome graphic box.
    Graphic,
    /// Quantized dynamic table cell or region.
    Table,
    /// Quantized closed polygon bounding box.
    Polygon,
}

/// Structured dot-space bounding box emitted alongside a [`QuantizedLabel`](crate::QuantizedLabel).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverlayBox {
    /// Source IR `layer_id` associated with this overlay.
    pub layer_id: String,
    /// Semantic kind of overlay geometry.
    pub kind: OverlayKind,
    /// Final post-orientation bounding box in integer thermal dots.
    pub bounds: DotRect,
    /// Optional human-readable annotation for studio inspection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}
