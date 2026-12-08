//! Native thermal printer transpilers (ZPL II, TSPL2, SBPL, DPL, PDF/A) for Zetik.
//!
//! `zetik-backends` compiles quantized [`zetik_render::QuantizedLabel`] plans into
//! driverless native printer streams parameterized by [`PrintJobConfig`].

// Rust guideline compliant 2026-10-09

mod common;
mod config;
mod dpl;
mod error;
mod pdf;
mod rfid;
mod sbpl;
mod tspl;
mod zpl;

use zetik_render::QuantizedLabel;

#[doc(inline)]
pub use config::{
    A4_HEIGHT_UM, A4_WIDTH_UM, BackendTarget, MAX_DARKNESS, MAX_PRINT_SPEED, MIN_DARKNESS,
    PrintJobConfig, SheetLayout,
};
#[doc(inline)]
pub use error::BackendError;
#[doc(inline)]
pub use rfid::{
    DEFAULT_RFID_MAX_ATTEMPTS, MAX_RFID_ATTEMPTS, MAX_RFID_WRITE_POWER, RfidEncodeJob,
    is_valid_encode_position,
};
#[doc(inline)]
pub use zpl::{decode_zpl_gfa, encode_zpl_gfa};

/// Compiles quantized labels into a native printer stream for `target`.
///
/// Accepts one or more paginated [`QuantizedLabel`] plans produced by
/// [`zetik_render::prepare_label`] and emits a deterministic byte stream according
/// to `config`.
///
/// # Errors
/// Returns [`BackendError::EmptyLabelBatch`] if `labels` is empty,
/// [`BackendError::InvalidJobConfig`] if `config` fails validation,
/// [`BackendError::UnsupportedBackend`] if `target` is not yet implemented, or
/// [`BackendError::Render`] / [`BackendError::Encoding`] on rasterization or encoding failure.
pub fn compile(
    labels: &[QuantizedLabel],
    target: BackendTarget,
    config: &PrintJobConfig,
) -> Result<Vec<u8>, BackendError> {
    if labels.is_empty() {
        return Err(BackendError::EmptyLabelBatch);
    }
    config.validate()?;
    if config.rfid.is_some() && target != BackendTarget::Zpl2 {
        return Err(BackendError::InvalidJobConfig {
            reason: format!("rfid encoding is not supported on target {target:?} yet"),
        });
    }

    match target {
        BackendTarget::Zpl2 => zpl::compile_zpl2(labels, config),
        BackendTarget::Tspl2 => tspl::compile_tspl2(labels, config),
        BackendTarget::Sbpl => sbpl::compile_sbpl(labels, config),
        BackendTarget::Dpl => dpl::compile_dpl(labels, config),
        BackendTarget::PdfA2b => pdf::compile_pdf_a2b(labels, config),
    }
}
