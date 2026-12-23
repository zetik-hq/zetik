//! Barcode symbols reported to the caller.

// Rust guideline compliant 2026-10-09

use rxing::{BarcodeFormat, RXingResult, RXingResultMetadataType, RXingResultMetadataValue};
use serde::Serialize;

/// Barcode format of a decoded symbol.
///
/// The JSON name is the variant name in snake case, such as `gs1_data_matrix`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Symbology {
    /// Code 128 that starts with `FNC1`, which marks GS1 element strings.
    Gs1_128,
    /// Code 128 without the GS1 marker.
    Code128,
    /// Data Matrix that starts with `FNC1`, which marks GS1 element strings.
    Gs1DataMatrix,
    /// Data Matrix without the GS1 marker.
    DataMatrix,
    /// QR Code, including one that carries a GS1 Digital Link URI.
    QrCode,
    /// EAN-13, with its check digit in the payload.
    Ean13,
    /// EAN-8, with its check digit in the payload.
    Ean8,
    /// UPC-A, with its check digit in the payload.
    UpcA,
    /// UPC-E, with its check digit in the payload.
    UpcE,
    /// Interleaved 2 of 5, including ITF-14.
    Itf,
}

/// Axis-aligned box around a symbol, in pixels of the submitted image.
///
/// The box comes from the key points that the detector located. It is close to the
/// printed symbol but not exact, so use it to highlight a symbol, not to measure it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SymbolBounds {
    /// Distance from the left image edge to the box.
    pub x: u32,
    /// Distance from the top image edge to the box.
    pub y: u32,
    /// Horizontal size of the box.
    pub width: u32,
    /// Vertical size of the box.
    pub height: u32,
}

/// One barcode read from an image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct DecodedSymbol {
    /// Barcode format of the symbol.
    pub symbology: Symbology,
    /// Encoded text, where the byte `0x1D` stands for each `FNC1` separator.
    pub payload: String,
    /// Location of the symbol, or `None` if the detector gave no key points.
    pub bounds: Option<SymbolBounds>,
}

/// Converts a detector coordinate to a pixel index on an axis of `size` pixels.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the float is clamped to the image, whose sides are at most 4096 pixels"
)]
pub(crate) fn clamp_to_axis(value: f32, size: u32) -> u32 {
    (value.max(0.0) as u32).min(size - 1)
}

/// Converts a decoder result to the symbology and payload of this crate.
///
/// Returns `None` for a format that this crate does not report.
pub(crate) fn symbology_and_payload(result: &RXingResult) -> Option<(Symbology, String)> {
    let identifier = match result
        .getRXingResultMetadata()
        .get(&RXingResultMetadataType::SYMBOLOGY_IDENTIFIER)
    {
        Some(RXingResultMetadataValue::SymbologyIdentifier(identifier)) => identifier.as_str(),
        _ => "",
    };
    let text = result.getText();
    match (result.getBarcodeFormat(), identifier) {
        // The reader writes the leading FNC1 as this prefix. It is not label data.
        (BarcodeFormat::CODE_128, "]C1") => Some((
            Symbology::Gs1_128,
            text.strip_prefix("]C1").unwrap_or(text).to_owned(),
        )),
        (BarcodeFormat::CODE_128, _) => Some((Symbology::Code128, text.to_owned())),
        (BarcodeFormat::DATA_MATRIX, "]d2") => Some((Symbology::Gs1DataMatrix, text.to_owned())),
        (BarcodeFormat::DATA_MATRIX, _) => Some((Symbology::DataMatrix, text.to_owned())),
        (BarcodeFormat::QR_CODE, _) => Some((Symbology::QrCode, text.to_owned())),
        (BarcodeFormat::EAN_13, _) => Some((Symbology::Ean13, text.to_owned())),
        (BarcodeFormat::EAN_8, _) => Some((Symbology::Ean8, text.to_owned())),
        (BarcodeFormat::UPC_A, _) => Some((Symbology::UpcA, text.to_owned())),
        (BarcodeFormat::UPC_E, _) => Some((Symbology::UpcE, text.to_owned())),
        (BarcodeFormat::ITF, _) => Some((Symbology::Itf, text.to_owned())),
        _ => None,
    }
}
