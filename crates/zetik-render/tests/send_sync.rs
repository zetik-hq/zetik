//! Compile-time `Send + Sync` verification for all public types in `zetik-render` (`M-TYPES-SEND`).

// Rust guideline compliant 2026-10-09

use zetik_render::{
    Bitmap1Bit, BuiltinAssetResolver, DotPoint, DotRect, EmbeddedFontFamily, EmptyAssetResolver,
    FontWeight, GrayImage, LinearBarcodeSymbol, MatrixBarcodeSymbol, ModuleSnapResult, OverlayBox,
    OverlayKind, QuantizedBarcode1d, QuantizedBarcode2d, QuantizedDynamicTable, QuantizedLabel,
    QuantizedLayer, QuantizedLine, QuantizedMonochromeGraphic, QuantizedRichText,
    QuantizedShapeBox, QuantizedTableColumn, RasterizedGlyph, RenderDiagnostic,
    RenderDiagnosticCode, RenderDiagnosticSeverity, RenderError, ResolvedAsset, StyledTextSpan,
    ThermalHeadProfile,
};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<Bitmap1Bit>();
    assert_send_sync::<BuiltinAssetResolver>();
    assert_send_sync::<DotPoint>();
    assert_send_sync::<DotRect>();
    assert_send_sync::<EmbeddedFontFamily>();
    assert_send_sync::<EmptyAssetResolver>();
    assert_send_sync::<FontWeight>();
    assert_send_sync::<GrayImage>();
    assert_send_sync::<LinearBarcodeSymbol>();
    assert_send_sync::<MatrixBarcodeSymbol>();
    assert_send_sync::<ModuleSnapResult>();
    assert_send_sync::<OverlayBox>();
    assert_send_sync::<OverlayKind>();
    assert_send_sync::<QuantizedBarcode1d>();
    assert_send_sync::<QuantizedBarcode2d>();
    assert_send_sync::<QuantizedDynamicTable>();
    assert_send_sync::<QuantizedLabel>();
    assert_send_sync::<QuantizedLayer>();
    assert_send_sync::<QuantizedLine>();
    assert_send_sync::<QuantizedMonochromeGraphic>();
    assert_send_sync::<QuantizedRichText>();
    assert_send_sync::<QuantizedShapeBox>();
    assert_send_sync::<QuantizedTableColumn>();
    assert_send_sync::<RasterizedGlyph>();
    assert_send_sync::<RenderDiagnostic>();
    assert_send_sync::<RenderDiagnosticCode>();
    assert_send_sync::<RenderDiagnosticSeverity>();
    assert_send_sync::<RenderError>();
    assert_send_sync::<ResolvedAsset>();
    assert_send_sync::<StyledTextSpan>();
    assert_send_sync::<ThermalHeadProfile>();
}
