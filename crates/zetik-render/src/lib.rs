//! Nanometer dot-snapping layout and 1-bit monochrome thermal rasterizer for Zetik.
//!
//! `zetik-render` quantizes printer-agnostic micrometer [`zetik_ir::LabelDocument`]
//! definitions onto exact integer thermal print-head dot grids (203, 300, and 600 dpi)
//! using pure `i64` nanometer arithmetic (`#![deny(clippy::float_arithmetic)]`) and
//! produces bit-identical 1-bit monochrome and RGBA thermal previews.

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

// Rust guideline compliant 2026-10-09

mod asset;
mod barcode;
mod bitmap;
mod dither;
mod error;
mod font;
mod geometry;
mod overlay;
mod pipeline;
mod polygon;
mod profile;
mod quantized;
mod rfid;
mod stencil;
mod table;
mod text;

#[doc(inline)]
pub use asset::{AssetResolver, EmptyAssetResolver, GrayImage, ResolvedAsset};
#[doc(inline)]
pub use barcode::{
    LinearBarcodeSymbol, MatrixBarcodeSymbol, ModuleSnapResult, encode_code128_b,
    encode_code128_raw, encode_datamatrix_raw, encode_ean13, encode_gs1_128, encode_gs1_datamatrix,
    encode_gs1_digital_link_qr, encode_itf14, encode_qr_raw, snap_barcode_module_dots,
};
#[doc(inline)]
pub use bitmap::{
    Bitmap1Bit, DEFAULT_INK_RGBA, DEFAULT_MEDIA_RGBA, MAX_BITMAP_DOTS, SPOT_RED_RGBA,
};
#[doc(inline)]
pub use dither::{dither_grayscale, quantize_asset_to_bitmap, resize_grayscale};
#[doc(inline)]
pub use error::RenderError;
#[doc(inline)]
pub use font::{EmbeddedFontFamily, FontWeight, RasterizedGlyph, rasterize_glyph};
#[doc(inline)]
pub use geometry::{
    DotPoint, DotRect, compose_orientations, oriented_dimensions, rotate_point, rotate_rect,
};
#[doc(inline)]
pub use overlay::{OverlayBox, OverlayKind};
#[doc(inline)]
pub use pipeline::{
    InkPlanes, evaluate_document_context, prepare_label, rasterize, rasterize_planes,
};
#[doc(inline)]
pub use profile::{
    NM_PER_INCH, NM_PER_UM, PITCH_203_DPI_NM, PITCH_300_DPI_NM, PITCH_600_DPI_NM,
    ThermalHeadProfile,
};
#[doc(inline)]
pub use quantized::{
    QuantizedBarcode1d, QuantizedBarcode2d, QuantizedDynamicTable, QuantizedLabel, QuantizedLayer,
    QuantizedLine, QuantizedMonochromeGraphic, QuantizedPolygon, QuantizedRichText,
    QuantizedShapeBox, QuantizedTableColumn, RenderDiagnostic, RenderDiagnosticCode,
    RenderDiagnosticSeverity, StyledTextSpan,
};
#[doc(inline)]
pub use rfid::{ResolvedEpc, RfidEpcError, resolve_rfid_epc};
#[doc(inline)]
pub use stencil::{
    B3_STENCIL_DEFAULT_SIZE_UM, BUILTIN_B3_STENCIL_URI, BuiltinAssetResolver, render_b3_stencil,
    render_b3_stencil_for_profile,
};
