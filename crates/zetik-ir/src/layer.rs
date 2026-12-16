//! Ordered visual and data layer types for `LabelDocument` v1.0.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::canvas::Orientation;
use crate::error::IrError;
use crate::fragment::rewrite_bound_identifiers;

/// Horizontal text alignment within a text box or table column.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    /// Align text to the left edge.
    #[default]
    Left,
    /// Center text horizontally.
    Center,
    /// Align text to the right edge.
    Right,
    /// Justify text across the box width.
    Justify,
}

impl TextAlign {
    /// Returns the canonical `snake_case` wire representation of this text alignment.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Justify => "justify",
        }
    }
}

/// Ink plane a layer prints on.
///
/// Every layer defaults to [`InkChannel::Black`], which is omitted from the
/// canonical JSON so `ir_version` `"1.0"` documents keep their exact bytes and
/// `commit_id`. [`InkChannel::SpotRed`] requires `ir_version` `"1.1"`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum InkChannel {
    /// Standard black thermal plane.
    #[default]
    Black,
    /// Spot red plane (for example the red border of a GHS / CLP pictogram diamond).
    SpotRed,
}

impl InkChannel {
    /// Returns the canonical `snake_case` wire representation of this ink channel.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Black => "black",
            Self::SpotRed => "spot_red",
        }
    }

    /// Returns `true` for the default [`InkChannel::Black`] plane.
    #[must_use]
    pub const fn is_black(&self) -> bool {
        matches!(self, Self::Black)
    }
}

/// Visual emphasis applied to EU INCO 1169/2011 allergens in rich text layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllergenEmphasis {
    /// Render allergens in boldface.
    Bold,
    /// Render allergens underlined.
    Underline,
    /// Render allergens in boldface and underlined.
    BoldUnderline,
    /// Render allergens in uppercase.
    Uppercase,
}

impl AllergenEmphasis {
    /// Returns the canonical `snake_case` wire representation of this allergen emphasis.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bold => "bold",
            Self::Underline => "underline",
            Self::BoldUnderline => "bold_underline",
            Self::Uppercase => "uppercase",
        }
    }
}

/// EU INCO 1169/2011 allergen formatting configuration attached to a rich-text layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IncoFormatterConfig {
    /// ISO 639-1 language code for allergen detection (`fr`, `en`, `de`, `es`, `it`, `nl`).
    pub language: String,
    /// Visual emphasis applied to detected allergen spans.
    pub emphasis: AllergenEmphasis,
}

/// Rich-text layer positioned in integer micrometers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RichTextLayer {
    /// Stable unique layer identifier within the document.
    pub layer_id: String,
    /// Left origin coordinate in micrometers (`µm`).
    pub x_um: i64,
    /// Top origin coordinate in micrometers (`µm`).
    pub y_um: i64,
    /// Bounding box width in micrometers (`µm`).
    pub width_um: i64,
    /// Bounding box height in micrometers (`µm`).
    pub height_um: i64,
    /// Embedded or logical font family name.
    pub font_family: String,
    /// Nominal font size / x-height in micrometers (`µm`).
    pub font_size_um: i64,
    /// Optional minimum font size floor in micrometers (`µm`) when auto-shrinking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_shrink_min_um: Option<i64>,
    /// Text content or DSL expression evaluated at print time.
    pub text_expr: String,
    /// Horizontal text alignment inside the bounding box.
    #[serde(default)]
    pub align: TextAlign,
    /// Optional EU INCO 1169/2011 allergen formatter configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inco_formatter: Option<IncoFormatterConfig>,
    /// Layer rotation in integer degrees (`0`, `90`, `180`, `270`).
    #[serde(default)]
    pub rotation: Orientation,
    /// Reverse print: the glyphs invert the dots that earlier layers drew below them.
    ///
    /// Over a filled box the text reads white on black. Layer order matters: only layers
    /// listed before this one are inverted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverse: bool,
    /// Ink plane the glyphs print on (`ir_version` `"1.1"` for non-black channels).
    #[serde(default, skip_serializing_if = "InkChannel::is_black")]
    pub ink_channel: InkChannel,
}

/// Supported 1D linear barcode symbologies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Barcode1dSymbology {
    /// GS1-128 structured Application Identifier barcode (`gs1_128`).
    #[serde(rename = "gs1_128")]
    Gs1128,
    /// Interleaved 2-of-5 14-digit carton barcode (`itf14`).
    #[serde(rename = "itf14")]
    Itf14,
    /// European Article Number 13-digit retail barcode (`ean13`).
    #[serde(rename = "ean13")]
    Ean13,
    /// Unstructured raw Code 128 barcode (`code128_raw`).
    #[serde(rename = "code128_raw")]
    Code128Raw,
    /// Code 128 barcode held in subset B from start to end (`code128_b`).
    ///
    /// One symbol character per data character: digit runs are not packed into subset C.
    /// The data is limited to printable ASCII.
    #[serde(rename = "code128_b")]
    Code128B,
}

impl Barcode1dSymbology {
    /// Returns the canonical `snake_case` wire representation of this 1D symbology.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gs1128 => "gs1_128",
            Self::Itf14 => "itf14",
            Self::Ean13 => "ean13",
            Self::Code128Raw => "code128_raw",
            Self::Code128B => "code128_b",
        }
    }

    /// Returns the normative minimum narrow bar width (X-dimension) in micrometers (`µm`).
    #[must_use]
    pub const fn min_target_module_um(self) -> i64 {
        match self {
            // GS1 General Specifications minimum X-dimension for GS1-128 (0.250 mm).
            Self::Gs1128 => 250,
            // GS1 General Specifications minimum X-dimension for ITF-14 general distribution (0.495 mm).
            Self::Itf14 => 495,
            // GS1 General Specifications 75% magnification floor for EAN-13 (0.249 mm). GS1
            // allows it under 80% (0.264 mm) for on-demand thermal and laser printing only,
            // which is the only printing Zetik drives.
            Self::Ean13 => 249,
            // ISO/IEC 15417 industrial thermal minimum X-dimension for raw Code 128 (0.190 mm).
            Self::Code128Raw | Self::Code128B => 190,
        }
    }

    /// Returns the normative minimum symmetric quiet zone width in integer modules.
    #[must_use]
    pub const fn min_quiet_zone_modules(self) -> u32 {
        match self {
            // ISO/IEC 15417 and ISO/IEC 16390 require at least 10X quiet zones on each side.
            Self::Gs1128 | Self::Itf14 | Self::Code128Raw | Self::Code128B => 10,
            // ISO/IEC 15420 requires 11X left and 7X right. GS1 keeps the 80% magnification
            // quiet zone (11 x 0.264 mm = 2.904 mm) for a symbol printed under 80%: 12X
            // reaches it from the 0.249 mm module floor.
            Self::Ean13 => 12,
        }
    }
}

/// Supported 2D matrix barcode symbologies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Barcode2dSymbology {
    /// GS1 `DataMatrix` ECC 200 symbol (`gs1_datamatrix`).
    #[serde(rename = "gs1_datamatrix")]
    Gs1DataMatrix,
    /// GS1 Digital Link URI QR Code (`gs1_digital_link_qr`).
    #[serde(rename = "gs1_digital_link_qr")]
    Gs1DigitalLinkQr,
    /// Unstructured raw QR Code (`qr_raw`).
    #[serde(rename = "qr_raw")]
    QrRaw,
    /// Unstructured raw `DataMatrix` ECC 200 symbol, without `FNC1` (`datamatrix_raw`).
    #[serde(rename = "datamatrix_raw")]
    DataMatrixRaw,
}

impl Barcode2dSymbology {
    /// Returns the canonical `snake_case` wire representation of this 2D symbology.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gs1DataMatrix => "gs1_datamatrix",
            Self::Gs1DigitalLinkQr => "gs1_digital_link_qr",
            Self::QrRaw => "qr_raw",
            Self::DataMatrixRaw => "datamatrix_raw",
        }
    }

    /// Returns the normative minimum cell (module) size in micrometers (`µm`).
    #[must_use]
    pub const fn min_target_module_um(self) -> i64 {
        match self {
            // GS1 General Specifications minimum X-dimension for GS1 DataMatrix (0.255 mm).
            Self::Gs1DataMatrix => 255,
            // GS1 General Specifications minimum X-dimension for GS1 QR / Digital Link (0.375 mm).
            Self::Gs1DigitalLinkQr => 375,
            // ISO/IEC 18004 industrial thermal minimum module size for raw QR Code (0.250 mm).
            // ISO/IEC 16022 sets no absolute minimum: raw Data Matrix shares that floor.
            Self::QrRaw | Self::DataMatrixRaw => 250,
        }
    }

    /// Returns the normative minimum quiet zone margin in integer modules.
    #[must_use]
    pub const fn min_quiet_zone_modules(self) -> u32 {
        match self {
            // ISO/IEC 16022 requires at least 1X quiet zone around all four sides.
            Self::Gs1DataMatrix | Self::DataMatrixRaw => 1,
            // ISO/IEC 18004 requires at least 4X quiet zone around all four sides.
            Self::Gs1DigitalLinkQr | Self::QrRaw => 4,
        }
    }
}

/// GS1 Application Identifier element binding an AI code to a DSL expression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gs1Element {
    /// GS1 Application Identifier code (for example `"01"`, `"10"`, `"17"`).
    pub ai: String,
    /// DSL expression producing the element value.
    pub expr: String,
}

/// 1D linear barcode layer positioned in integer micrometers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Barcode1dLayer {
    /// Stable unique layer identifier within the document.
    pub layer_id: String,
    /// Left origin coordinate in micrometers (`µm`).
    pub x_um: i64,
    /// Top origin coordinate in micrometers (`µm`).
    pub y_um: i64,
    /// Bounding box width in micrometers (`µm`).
    pub width_um: i64,
    /// Bounding box height in micrometers (`µm`).
    pub height_um: i64,
    /// 1D barcode symbology.
    pub symbology: Barcode1dSymbology,
    /// Target narrow bar (X-dimension) width in micrometers (`µm`).
    pub target_module_um: i64,
    /// Quiet zone width expressed in integer modules.
    pub quiet_zone_modules: u32,
    /// Whether to render the human-readable interpretation beneath the bars.
    #[serde(default)]
    pub show_human_readable: bool,
    /// Optional raw data expression for non-GS1-element symbologies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_expr: Option<String>,
    /// Ordered GS1 Application Identifier elements for GS1-128 encoding.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gs1_elements: Vec<Gs1Element>,
    /// Layer rotation in integer degrees (`0`, `90`, `180`, `270`).
    #[serde(default)]
    pub rotation: Orientation,
}

/// 2D matrix barcode layer positioned in integer micrometers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Barcode2dLayer {
    /// Stable unique layer identifier within the document.
    pub layer_id: String,
    /// Left origin coordinate in micrometers (`µm`).
    pub x_um: i64,
    /// Top origin coordinate in micrometers (`µm`).
    pub y_um: i64,
    /// Bounding box width in micrometers (`µm`).
    pub width_um: i64,
    /// Bounding box height in micrometers (`µm`).
    pub height_um: i64,
    /// 2D barcode symbology.
    pub symbology: Barcode2dSymbology,
    /// Target cell (module) size in micrometers (`µm`).
    pub target_module_um: i64,
    /// Quiet zone margin expressed in integer modules.
    pub quiet_zone_modules: u32,
    /// Optional GS1 Digital Link resolver domain (for example `"https://id.gs1.org"` or `"id.gs1.org"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digital_link_domain: Option<String>,
    /// Optional raw data expression for `qr_raw`, `datamatrix_raw` or direct URI payloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_expr: Option<String>,
    /// Ordered GS1 Application Identifier elements for GS1 `DataMatrix` or Digital Link QR.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gs1_elements: Vec<Gs1Element>,
    /// Layer rotation in integer degrees (`0`, `90`, `180`, `270`).
    #[serde(default)]
    pub rotation: Orientation,
}

/// Rectangular box shape layer positioned in integer micrometers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShapeBoxLayer {
    /// Stable unique layer identifier within the document.
    pub layer_id: String,
    /// Left origin coordinate in micrometers (`µm`).
    pub x_um: i64,
    /// Top origin coordinate in micrometers (`µm`).
    pub y_um: i64,
    /// Box width in micrometers (`µm`).
    pub width_um: i64,
    /// Box height in micrometers (`µm`).
    pub height_um: i64,
    /// Border stroke thickness in micrometers (`µm`).
    pub stroke_um: i64,
    /// Corner radius in micrometers (`µm`), or `0` for sharp corners.
    #[serde(default)]
    pub corner_radius_um: i64,
    /// Whether the rectangle interior is filled solid.
    #[serde(default)]
    pub filled: bool,
    /// Ink plane the box prints on (`ir_version` `"1.1"` for non-black channels).
    #[serde(default, skip_serializing_if = "InkChannel::is_black")]
    pub ink_channel: InkChannel,
}

/// Straight line segment layer defined by integer micrometer endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineLayer {
    /// Stable unique layer identifier within the document.
    pub layer_id: String,
    /// Start X coordinate in micrometers (`µm`).
    pub x1_um: i64,
    /// Start Y coordinate in micrometers (`µm`).
    pub y1_um: i64,
    /// End X coordinate in micrometers (`µm`).
    pub x2_um: i64,
    /// End Y coordinate in micrometers (`µm`).
    pub y2_um: i64,
    /// Line stroke thickness in micrometers (`µm`).
    pub stroke_um: i64,
    /// Ink plane the line prints on (`ir_version` `"1.1"` for non-black channels).
    #[serde(default, skip_serializing_if = "InkChannel::is_black")]
    pub ink_channel: InkChannel,
}

/// Single polygon vertex in integer micrometers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PointUm {
    /// X coordinate in micrometers (`µm`).
    pub x_um: i64,
    /// Y coordinate in micrometers (`µm`).
    pub y_um: i64,
}

/// Closed polygon outline or filled polygon defined by integer micrometer vertices.
///
/// The neutral primitive behind GHS / CLP hazard diamonds. Requires `ir_version` `"1.1"`.
/// The outline is stroked centered on each edge; a filled polygon paints its interior
/// with the even-odd rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolygonLayer {
    /// Stable unique layer identifier within the document.
    pub layer_id: String,
    /// Ordered vertices (`>= 3`); the last vertex connects back to the first.
    pub points: Vec<PointUm>,
    /// Outline stroke thickness in micrometers (`µm`), or `0` for a fill only.
    pub stroke_um: i64,
    /// Whether the polygon interior is filled solid.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub filled: bool,
    /// Ink plane the polygon prints on.
    #[serde(default, skip_serializing_if = "InkChannel::is_black")]
    pub ink_channel: InkChannel,
}

impl PolygonLayer {
    /// Builds an outlined diamond (square rotated 45 degrees) inscribed in a bounding box.
    ///
    /// Vertices run clockwise from the top: top, right, bottom, left. Odd widths or
    /// heights put the apex on the floor of the half-extent.
    #[must_use]
    pub fn diamond(
        layer_id: impl Into<String>,
        x_um: i64,
        y_um: i64,
        width_um: i64,
        height_um: i64,
        stroke_um: i64,
        ink_channel: InkChannel,
    ) -> Self {
        let cx = x_um.saturating_add(width_um / 2);
        let cy = y_um.saturating_add(height_um / 2);
        Self {
            layer_id: layer_id.into(),
            points: vec![
                PointUm { x_um: cx, y_um },
                PointUm {
                    x_um: x_um.saturating_add(width_um),
                    y_um: cy,
                },
                PointUm {
                    x_um: cx,
                    y_um: y_um.saturating_add(height_um),
                },
                PointUm { x_um, y_um: cy },
            ],
            stroke_um,
            filled: false,
            ink_channel,
        }
    }
}

/// Monochrome thermal dithering algorithm for raster graphics.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum DitherMode {
    /// Hard luminance threshold without error diffusion.
    #[default]
    Threshold,
    /// Atkinson error-diffusion dithering for high-contrast thermal output.
    Atkinson,
    /// Floyd-Steinberg error-diffusion dithering.
    FloydSteinberg,
}

impl DitherMode {
    /// Returns the canonical `snake_case` wire representation of this dithering mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Threshold => "threshold",
            Self::Atkinson => "atkinson",
            Self::FloydSteinberg => "floyd_steinberg",
        }
    }
}

/// Monochrome bitmap or pictogram layer positioned in integer micrometers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonochromeGraphicLayer {
    /// Stable unique layer identifier within the document.
    pub layer_id: String,
    /// Left origin coordinate in micrometers (`µm`).
    pub x_um: i64,
    /// Top origin coordinate in micrometers (`µm`).
    pub y_um: i64,
    /// Target graphic width in micrometers (`µm`).
    pub width_um: i64,
    /// Target graphic height in micrometers (`µm`).
    pub height_um: i64,
    /// Content-addressed or logical asset identifier.
    pub asset_ref: String,
    /// Thermal rasterization dithering algorithm.
    #[serde(default)]
    pub dither_mode: DitherMode,
    /// Layer rotation in integer degrees (`0`, `90`, `180`, `270`).
    #[serde(default)]
    pub rotation: Orientation,
    /// Ink plane the graphic prints on (`ir_version` `"1.1"` for non-black channels).
    #[serde(default, skip_serializing_if = "InkChannel::is_black")]
    pub ink_channel: InkChannel,
}

/// Column definition inside a [`DynamicTableLayer`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableColumn {
    /// Column header label or translation key.
    pub header: String,
    /// Row object field name bound to this column.
    pub field: String,
    /// Column width in micrometers (`µm`).
    pub width_um: i64,
    /// Horizontal cell text alignment.
    #[serde(default)]
    pub align: TextAlign,
}

/// Data-driven dynamic table layer for manifests and paginated pallet lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DynamicTableLayer {
    /// Stable unique layer identifier within the document.
    pub layer_id: String,
    /// Left origin coordinate in micrometers (`µm`).
    pub x_um: i64,
    /// Top origin coordinate in micrometers (`µm`).
    pub y_um: i64,
    /// Table bounding box width in micrometers (`µm`).
    pub width_um: i64,
    /// Table bounding box height in micrometers (`µm`).
    pub height_um: i64,
    /// ERP variable name providing the row sequence.
    pub source_var: String,
    /// Height of each data row in micrometers (`µm`).
    pub row_height_um: i64,
    /// Height of the table header row in micrometers (`µm`).
    pub header_height_um: i64,
    /// Grid border stroke thickness in micrometers (`µm`).
    pub stroke_um: i64,
    /// Ordered column definitions.
    pub columns: Vec<TableColumn>,
}

/// Rejects layers that use an `ir_version` `"1.1"` feature inside a `"1.0"` document.
///
/// # Errors
///
/// Returns [`IrError::JsonDeserialization`] naming the first offending layer feature.
pub(crate) fn check_layers_for_version(
    version: crate::IrVersion,
    layers: &[Layer],
) -> Result<(), IrError> {
    if version != crate::IrVersion::V1_0 {
        return Ok(());
    }
    match layers.iter().find_map(Layer::v1_1_feature) {
        Some(feature) => Err(IrError::JsonDeserialization {
            message: format!("{feature} requires ir_version \"1.1\""),
        }),
        None => Ok(()),
    }
}

/// Ordered visual or data layer painted on a `LabelDocument` canvas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Layer {
    /// Rich text with optional auto-shrink and EU INCO allergen formatting.
    RichText(RichTextLayer),
    /// 1D linear barcode (`gs1_128`, `itf14`, `ean13`, `code128_raw`, `code128_b`).
    #[serde(rename = "barcode_1d")]
    Barcode1d(Barcode1dLayer),
    /// 2D matrix barcode (`gs1_datamatrix`, `gs1_digital_link_qr`, `qr_raw`, `datamatrix_raw`).
    #[serde(rename = "barcode_2d")]
    Barcode2d(Barcode2dLayer),
    /// Rectangular frame or filled box.
    ShapeBox(ShapeBoxLayer),
    /// Straight divider or rule line.
    Line(LineLayer),
    /// Monochrome logo, certification mark, or dithered raster graphic.
    MonochromeGraphic(MonochromeGraphicLayer),
    /// Dynamic multi-column data table.
    DynamicTable(DynamicTableLayer),
    /// Closed polygon outline or fill, such as a GHS / CLP hazard diamond (`ir_version` `"1.1"`).
    Polygon(PolygonLayer),
}

impl Layer {
    /// Returns the stable `layer_id` of this layer.
    #[must_use]
    pub fn layer_id(&self) -> &str {
        match self {
            Self::RichText(layer) => &layer.layer_id,
            Self::Barcode1d(layer) => &layer.layer_id,
            Self::Barcode2d(layer) => &layer.layer_id,
            Self::ShapeBox(layer) => &layer.layer_id,
            Self::Line(layer) => &layer.layer_id,
            Self::MonochromeGraphic(layer) => &layer.layer_id,
            Self::DynamicTable(layer) => &layer.layer_id,
            Self::Polygon(layer) => &layer.layer_id,
        }
    }

    /// Returns the ink plane this layer prints on.
    ///
    /// Barcodes and dynamic tables always print black.
    #[must_use]
    pub const fn ink_channel(&self) -> InkChannel {
        match self {
            Self::RichText(layer) => layer.ink_channel,
            Self::ShapeBox(layer) => layer.ink_channel,
            Self::Line(layer) => layer.ink_channel,
            Self::MonochromeGraphic(layer) => layer.ink_channel,
            Self::Polygon(layer) => layer.ink_channel,
            Self::Barcode1d(_) | Self::Barcode2d(_) | Self::DynamicTable(_) => InkChannel::Black,
        }
    }

    /// Returns the `ir_version` `"1.1"` feature this layer uses, if any.
    ///
    /// Polygons and any non-black [`InkChannel`] were introduced in `"1.1"`.
    pub(crate) fn v1_1_feature(&self) -> Option<String> {
        if let Self::Polygon(_) = self {
            return Some(format!("polygon layer '{}'", self.layer_id()));
        }
        let ink = self.ink_channel();
        (!ink.is_black()).then(|| {
            format!(
                "ink_channel \"{}\" on layer '{}'",
                ink.as_str(),
                self.layer_id()
            )
        })
    }

    /// Returns a cloned layer prefixed with `prefix`, translated by `offset` (`(x_um, y_um)`),
    /// and with bound fragment variable identifiers rewritten in all expression fields.
    pub(crate) fn prefixed_translated_and_rewritten(
        &self,
        prefix: &str,
        offset: (i64, i64),
        rewrites: &BTreeMap<String, String>,
    ) -> Result<Self, IrError> {
        let resolved_id = format!("{prefix}/{}", self.layer_id());
        let overflow = || IrError::CoordinateOverflow {
            layer_id: resolved_id.clone(),
        };

        let translated = match self {
            Self::RichText(layer) => {
                let mut out = layer.clone();
                out.x_um = out.x_um.checked_add(offset.0).ok_or_else(overflow)?;
                out.y_um = out.y_um.checked_add(offset.1).ok_or_else(overflow)?;
                out.text_expr = rewrite_bound_identifiers(&out.text_expr, rewrites);
                out.layer_id = resolved_id;
                Self::RichText(out)
            }
            Self::Barcode1d(layer) => {
                let mut out = layer.clone();
                out.x_um = out.x_um.checked_add(offset.0).ok_or_else(overflow)?;
                out.y_um = out.y_um.checked_add(offset.1).ok_or_else(overflow)?;
                if let Some(expr) = &out.data_expr {
                    out.data_expr = Some(rewrite_bound_identifiers(expr, rewrites));
                }
                for element in &mut out.gs1_elements {
                    element.expr = rewrite_bound_identifiers(&element.expr, rewrites);
                }
                out.layer_id = resolved_id;
                Self::Barcode1d(out)
            }
            Self::Barcode2d(layer) => {
                let mut out = layer.clone();
                out.x_um = out.x_um.checked_add(offset.0).ok_or_else(overflow)?;
                out.y_um = out.y_um.checked_add(offset.1).ok_or_else(overflow)?;
                if let Some(expr) = &out.data_expr {
                    out.data_expr = Some(rewrite_bound_identifiers(expr, rewrites));
                }
                for element in &mut out.gs1_elements {
                    element.expr = rewrite_bound_identifiers(&element.expr, rewrites);
                }
                out.layer_id = resolved_id;
                Self::Barcode2d(out)
            }
            Self::ShapeBox(layer) => {
                let mut out = layer.clone();
                out.x_um = out.x_um.checked_add(offset.0).ok_or_else(overflow)?;
                out.y_um = out.y_um.checked_add(offset.1).ok_or_else(overflow)?;
                out.layer_id = resolved_id;
                Self::ShapeBox(out)
            }
            Self::Line(layer) => {
                let mut out = layer.clone();
                out.x1_um = out.x1_um.checked_add(offset.0).ok_or_else(overflow)?;
                out.y1_um = out.y1_um.checked_add(offset.1).ok_or_else(overflow)?;
                out.x2_um = out.x2_um.checked_add(offset.0).ok_or_else(overflow)?;
                out.y2_um = out.y2_um.checked_add(offset.1).ok_or_else(overflow)?;
                out.layer_id = resolved_id;
                Self::Line(out)
            }
            Self::MonochromeGraphic(layer) => {
                let mut out = layer.clone();
                out.x_um = out.x_um.checked_add(offset.0).ok_or_else(overflow)?;
                out.y_um = out.y_um.checked_add(offset.1).ok_or_else(overflow)?;
                out.layer_id = resolved_id;
                Self::MonochromeGraphic(out)
            }
            Self::DynamicTable(layer) => {
                let mut out = layer.clone();
                out.x_um = out.x_um.checked_add(offset.0).ok_or_else(overflow)?;
                out.y_um = out.y_um.checked_add(offset.1).ok_or_else(overflow)?;
                if let Some(replacement) = rewrites.get(&out.source_var) {
                    out.source_var = replacement.clone();
                }
                out.layer_id = resolved_id;
                Self::DynamicTable(out)
            }
            Self::Polygon(layer) => {
                let mut out = layer.clone();
                for point in &mut out.points {
                    point.x_um = point.x_um.checked_add(offset.0).ok_or_else(overflow)?;
                    point.y_um = point.y_um.checked_add(offset.1).ok_or_else(overflow)?;
                }
                out.layer_id = resolved_id;
                Self::Polygon(out)
            }
        };

        Ok(translated)
    }
}
