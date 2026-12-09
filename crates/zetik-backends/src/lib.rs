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
mod warning;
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
    DEFAULT_RFID_MAX_ATTEMPTS, MAX_RFID_ATTEMPTS, MAX_RFID_WRITE_POWER, RfidAccessPassword,
    RfidEncodeJob, is_valid_encode_position,
};
#[doc(inline)]
pub use warning::{BackendWarning, CompiledStream};
#[doc(inline)]
pub use zpl::{decode_zpl_gfa, encode_zpl_gfa};

/// Compiles quantized labels into a native printer stream for `target`.
///
/// Accepts one or more paginated [`QuantizedLabel`] plans produced by
/// [`zetik_render::prepare_label`] and emits a deterministic byte stream according
/// to `config`. Non-fatal warnings are dropped; use [`compile_with_warnings`] to
/// receive them.
///
/// # Errors
/// Returns [`BackendError::EmptyLabelBatch`] if `labels` is empty,
/// [`BackendError::InvalidJobConfig`] if `config` fails validation,
/// [`BackendError::UnsupportedFeature`] if `target` cannot honor a requested feature,
/// [`BackendError::UnsupportedBackend`] if `target` is not yet implemented, or
/// [`BackendError::Render`] / [`BackendError::Encoding`] on rasterization or encoding failure.
pub fn compile(
    labels: &[QuantizedLabel],
    target: BackendTarget,
    config: &PrintJobConfig,
) -> Result<Vec<u8>, BackendError> {
    compile_with_warnings(labels, target, config).map(|stream| stream.bytes)
}

/// Compiles quantized labels and reports the parts of the job `target` ignored.
///
/// RFID support depends on the target:
/// - ZPL II writes the EPC, retries natively, strikes VOID, can read the tag back
///   and can lock the EPC bank behind an access password.
/// - TSPL2, SBPL and DPL write the EPC and rely on the printer's native VOID.
///   Read-after-write verification ([`RfidEncodeJob::read_back`]) and the EPC lock
///   ([`RfidEncodeJob::access_password`]) are rejected there.
/// - PDF/A-2b has no encoder: the RFID job is ignored with [`BackendWarning::RfidIgnored`].
///
/// # Errors
/// Same as [`compile`].
pub fn compile_with_warnings(
    labels: &[QuantizedLabel],
    target: BackendTarget,
    config: &PrintJobConfig,
) -> Result<CompiledStream, BackendError> {
    if labels.is_empty() {
        return Err(BackendError::EmptyLabelBatch);
    }
    config.validate()?;

    let mut warnings = Vec::new();
    if let Some(rfid) = &config.rfid {
        match target {
            BackendTarget::Tspl2 | BackendTarget::Sbpl | BackendTarget::Dpl if rfid.read_back => {
                return Err(BackendError::UnsupportedFeature {
                    target,
                    feature: "rfid read-after-write verification",
                });
            }
            BackendTarget::Tspl2 | BackendTarget::Sbpl | BackendTarget::Dpl
                if rfid.access_password.is_some() =>
            {
                return Err(BackendError::UnsupportedFeature {
                    target,
                    feature: "rfid EPC lock",
                });
            }
            BackendTarget::PdfA2b => warnings.push(BackendWarning::RfidIgnored { target }),
            _ => {}
        }
    }

    let bytes = match target {
        BackendTarget::Zpl2 => zpl::compile_zpl2(labels, config),
        BackendTarget::Tspl2 => tspl::compile_tspl2(labels, config),
        BackendTarget::Sbpl => sbpl::compile_sbpl(labels, config),
        BackendTarget::Dpl => dpl::compile_dpl(labels, config),
        BackendTarget::PdfA2b => pdf::compile_pdf_a2b(labels, config),
    }?;
    Ok(CompiledStream { bytes, warnings })
}
