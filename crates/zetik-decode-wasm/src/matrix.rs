//! Readers for matrix barcodes.

// Rust guideline compliant 2026-10-09

use rxing::common::HybridBinarizer;
use rxing::datamatrix::DataMatrixReader;
use rxing::multi::MultipleBarcodeReader;
use rxing::qrcode::cpp_port::QrReader;
use rxing::{BarcodeFormat, BinaryBitmap, DecodeHints, Point, RXingResult, Reader};

use crate::image::LumaImage;
use crate::symbol::{DecodedSymbol, SymbolBounds, clamp_to_axis, symbology_and_payload};

/// Upper bound on the Data Matrix symbols read from one image.
///
/// Each symbol costs a full scan, so the bound limits the work of a hostile image.
const MAX_DATA_MATRIX_SYMBOLS: usize = 64;

/// Reads the QR Code symbols of an image.
///
/// `QRCodeMultiReader` is not used here: it gives up on every symbol as soon as one
/// candidate fails its checksum, and it merges structured append parts.
pub(crate) fn scan_qr(image: &LumaImage) -> Vec<DecodedSymbol> {
    let Some(source) = image.source() else {
        return Vec::new();
    };
    let hints = DecodeHints {
        TryHarder: Some(true),
        PossibleFormats: Some([BarcodeFormat::QR_CODE].into_iter().collect()),
        ..DecodeHints::default()
    };
    QrReader
        .decode_multiple_with_hints(&mut BinaryBitmap::new(HybridBinarizer::new(source)), &hints)
        .unwrap_or_default()
        .iter()
        .filter_map(|result| to_symbol(result, image))
        .collect()
}

/// Reads the Data Matrix symbols of an image, and erases them from it.
///
/// The library reader stops at the first symbol, so each one is erased before the next
/// scan.
pub(crate) fn take_data_matrix(image: &mut LumaImage) -> Vec<DecodedSymbol> {
    let hints = DecodeHints {
        TryHarder: Some(true),
        ..DecodeHints::default()
    };
    let mut symbols = Vec::new();
    while symbols.len() < MAX_DATA_MATRIX_SYMBOLS {
        let Some(source) = image.source() else {
            break;
        };
        let mut bitmap = BinaryBitmap::new(HybridBinarizer::new(source));
        let Ok(result) = DataMatrixReader.decode_with_hints(&mut bitmap, &hints) else {
            break;
        };
        let Some(symbol) = to_symbol(&result, image) else {
            break;
        };
        let bounds = symbol.bounds;
        symbols.push(symbol);
        // A symbol without a position cannot be erased, and would be found forever.
        let Some(bounds) = bounds else {
            break;
        };
        image.erase(bounds);
    }
    symbols
}

/// Converts a reader result to a symbol with its bounds.
fn to_symbol(result: &RXingResult, image: &LumaImage) -> Option<DecodedSymbol> {
    let (symbology, payload) = symbology_and_payload(result)?;
    Some(DecodedSymbol {
        symbology,
        payload,
        bounds: bounding_box(result.getPoints(), image),
    })
}

/// Returns the box around the detector points, clamped to the image.
fn bounding_box(points: &[Point], image: &LumaImage) -> Option<SymbolBounds> {
    let columns = points
        .iter()
        .map(|point| clamp_to_axis(point.x, image.width()));
    let rows = points
        .iter()
        .map(|point| clamp_to_axis(point.y, image.height()));
    let (left, right) = (columns.clone().min()?, columns.max()?);
    let (top, bottom) = (rows.clone().min()?, rows.max()?);
    Some(SymbolBounds {
        x: left,
        y: top,
        width: right - left + 1,
        height: bottom - top + 1,
    })
}
