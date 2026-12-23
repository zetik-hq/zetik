//! JavaScript entry points of the WebAssembly module.
//!
//! The result is a JSON array of [`DecodedSymbol`]. For example:
//!
//! ```json
//! [{
//!   "symbology": "gs1_128",
//!   "payload": "010950600013435210LOT42\u001d21SER7",
//!   "bounds": { "x": 16, "y": 16, "width": 700, "height": 170 }
//! }]
//! ```

// Rust guideline compliant 2026-10-09

use wasm_bindgen::prelude::{JsError, wasm_bindgen};

use crate::{DecodeError, DecodedSymbol, MAX_DIMENSION_PX, decode_luma, decode_rgba};

/// Decodes every barcode in a grayscale image, and returns the symbols as JSON.
///
/// # Errors
/// Returns a `JsError` if the image is outside the input limits.
#[wasm_bindgen]
pub fn decode_luma_json(pixels: &[u8], width: u32, height: u32) -> Result<String, JsError> {
    to_json(decode_luma(pixels, width, height))
}

/// Decodes every barcode in an RGBA image, and returns the symbols as JSON.
///
/// The pixels have the layout of `ImageData.data`.
///
/// # Errors
/// Returns a `JsError` if the image is outside the input limits.
#[wasm_bindgen]
pub fn decode_rgba_json(pixels: &[u8], width: u32, height: u32) -> Result<String, JsError> {
    to_json(decode_rgba(pixels, width, height))
}

/// Returns the longest accepted image side, in pixels.
///
/// The JavaScript glue copies the pixels into WebAssembly memory before any limit is
/// checked. Compare the image size with this value first, and scale down if needed.
#[wasm_bindgen]
#[must_use]
pub fn max_dimension_px() -> u32 {
    MAX_DIMENSION_PX
}

/// Converts a decoder result to the values that JavaScript receives.
fn to_json(result: Result<Vec<DecodedSymbol>, DecodeError>) -> Result<String, JsError> {
    let symbols = result.map_err(|error| JsError::new(&error.to_string()))?;
    serde_json::to_string(&symbols).map_err(|error| JsError::new(&error.to_string()))
}
