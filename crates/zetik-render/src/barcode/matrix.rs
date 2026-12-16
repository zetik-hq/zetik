//! Pure-Rust 2D matrix barcode encoders (GS1 and raw `DataMatrix` ECC 200, GS1 Digital Link
//! QR, QR Raw).

// Rust guideline compliant 2026-10-09

use datamatrix::{DataMatrix, SymbolList};
use qrcodegen::{QrCode, QrCodeEcc};
use zetik_gs1::{DigitalLinkUri, EncodedGs1};

use crate::barcode::MatrixBarcodeSymbol;
use crate::error::RenderError;

/// Encodes a GS1 `DataMatrix` ECC 200 symbol with leading `FNC1` from an [`EncodedGs1`] payload.
///
/// Uses square ECC 200 symbols by default (`SymbolList::default()`) with ISO/IEC 16022
/// leading `FNC1` (`232`) and preserves all `0x1D` (`GS`) separators from `encoded`.
///
/// # Errors
/// Returns [`RenderError::BarcodeEncoding`] if the GS1 payload is empty or exceeds ECC 200
/// symbol capacity.
pub fn encode_gs1_datamatrix(
    layer_id: &str,
    encoded: &EncodedGs1,
) -> Result<MatrixBarcodeSymbol, RenderError> {
    let payload = encoded.element_string();
    if payload.is_empty() {
        return Err(RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology: "gs1_datamatrix",
            reason: "GS1 DataMatrix payload must not be empty".to_owned(),
        });
    }

    let dm = DataMatrix::encode_gs1(payload.as_bytes(), SymbolList::default()).map_err(|err| {
        RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology: "gs1_datamatrix",
            reason: format!("DataMatrix ECC 200 encoding failed: {err:?}"),
        }
    })?;

    datamatrix_symbol(&dm, payload)
}

/// Encodes non-empty ASCII text into a square `DataMatrix` ECC 200 symbol without `FNC1`.
///
/// The encoder picks the smallest square symbol that holds `data`.
///
/// # Errors
/// Returns [`RenderError::BarcodeEncoding`] if `data` is empty, holds a character outside
/// ASCII, or exceeds ECC 200 symbol capacity.
pub fn encode_datamatrix_raw(
    layer_id: &str,
    data: &str,
) -> Result<MatrixBarcodeSymbol, RenderError> {
    let refuse = |reason: String| RenderError::BarcodeEncoding {
        layer_id: layer_id.to_owned(),
        symbology: "datamatrix_raw",
        reason,
    };
    if data.is_empty() {
        return Err(refuse("DataMatrix payload must not be empty".to_owned()));
    }
    // The symbol stores Latin-1 bytes: UTF-8 outside ASCII would read back as other text.
    if !data.is_ascii() {
        return Err(refuse("DataMatrix payload must be ASCII".to_owned()));
    }
    let dm = DataMatrix::encode(data.as_bytes(), SymbolList::default().enforce_square())
        .map_err(|err| refuse(format!("DataMatrix ECC 200 encoding failed: {err:?}")))?;
    datamatrix_symbol(&dm, data)
}

/// Copies the dark modules of an encoded `DataMatrix` into a [`MatrixBarcodeSymbol`].
fn datamatrix_symbol(dm: &DataMatrix, payload: &str) -> Result<MatrixBarcodeSymbol, RenderError> {
    let bitmap = dm.bitmap();
    let cols_usize = bitmap.width();
    let rows_usize = bitmap.height();
    let cols = u32::try_from(cols_usize).map_err(|_| RenderError::ArithmeticOverflow)?;
    let rows = u32::try_from(rows_usize).map_err(|_| RenderError::ArithmeticOverflow)?;

    let mut modules = vec![false; cols_usize.saturating_mul(rows_usize)];
    for (x, y) in bitmap.pixels() {
        if x < cols_usize && y < rows_usize {
            modules[y * cols_usize + x] = true;
        }
    }

    Ok(MatrixBarcodeSymbol {
        cols,
        rows,
        modules,
        payload: payload.to_owned(),
    })
}

/// Encodes a GS1 Digital Link URI into an ECC-M QR Code.
///
/// # Errors
/// Returns [`RenderError::BarcodeEncoding`] if the URI exceeds QR Code capacity.
pub fn encode_gs1_digital_link_qr(
    layer_id: &str,
    uri: &DigitalLinkUri,
) -> Result<MatrixBarcodeSymbol, RenderError> {
    encode_qr_payload(layer_id, "gs1_digital_link_qr", uri.as_str())
}

/// Encodes arbitrary non-empty UTF-8 text into an ISO/IEC 18004 QR Code (ECC level M).
///
/// # Errors
/// Returns [`RenderError::BarcodeEncoding`] if `data` is empty or exceeds QR Code capacity.
pub fn encode_qr_raw(layer_id: &str, data: &str) -> Result<MatrixBarcodeSymbol, RenderError> {
    encode_qr_payload(layer_id, "qr_raw", data)
}

fn encode_qr_payload(
    layer_id: &str,
    symbology: &'static str,
    data: &str,
) -> Result<MatrixBarcodeSymbol, RenderError> {
    if data.is_empty() {
        return Err(RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology,
            reason: "QR Code payload must not be empty".to_owned(),
        });
    }

    let qr = QrCode::encode_text(data, QrCodeEcc::Medium).map_err(|err| {
        RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology,
            reason: format!("QR Code encoding failed: {err:?}"),
        }
    })?;

    let size_i32 = qr.size();
    let size_usize = usize::try_from(size_i32).map_err(|_| RenderError::ArithmeticOverflow)?;
    let dim_u32 = u32::try_from(size_i32).map_err(|_| RenderError::ArithmeticOverflow)?;

    let mut modules = Vec::with_capacity(size_usize.saturating_mul(size_usize));
    for y in 0..size_i32 {
        for x in 0..size_i32 {
            modules.push(qr.get_module(x, y));
        }
    }

    Ok(MatrixBarcodeSymbol {
        cols: dim_u32,
        rows: dim_u32,
        modules,
        payload: data.to_owned(),
    })
}
