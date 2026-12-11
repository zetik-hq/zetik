//! Native thermal printer transpilers (ZPL II, TSPL2, SBPL, DPL, PDF/A) for Zetik.
//!
//! `zetik-backends` compiles quantized [`zetik_render::QuantizedLabel`] plans into
//! driverless native printer streams parameterized by [`PrintJobConfig`].

// Rust guideline compliant 2026-12-09

mod bicolor;
mod common;
mod config;
mod dpl;
mod error;
mod pdf;
pub mod pdfa;
mod rfid;
mod sbpl;
mod tspl;
mod warning;
mod zpl;

use zetik_render::QuantizedLabel;

use crate::bicolor::ThermalPlan;

#[doc(inline)]
pub use config::{
    A4_HEIGHT_UM, A4_WIDTH_UM, BackendTarget, BicolorMode, MAX_DARKNESS, MAX_PRINT_SPEED,
    MIN_DARKNESS, PreprintedSlot, PrintJobConfig, SheetLayout,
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
/// [`BackendError::PreprintedStockMismatch`] if a spot-red layer misses the preprinted slots,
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
/// Spot-red layers print in `#D62828` on PDF/A-2b. Thermal targets follow
/// [`PrintJobConfig::bicolor`]: they fail closed by default, send a black and a red
/// plane per label under [`BicolorMode::DualHead`], or print the black plane only
/// under [`BicolorMode::PreprintedStock`] once every red layer matches a slot.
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
        if !target.encodes_rfid() {
            warnings.push(BackendWarning::RfidIgnored { target });
        } else if rfid.read_back && !target.supports_rfid_read_back() {
            return Err(BackendError::UnsupportedFeature {
                target,
                feature: "rfid read-after-write verification",
            });
        } else if rfid.access_password.is_some() && !target.supports_rfid_lock() {
            return Err(BackendError::UnsupportedFeature {
                target,
                feature: "rfid EPC lock",
            });
        }
    }

    if target == BackendTarget::PdfA2b {
        let bytes = pdf::compile_pdf_a2b(labels, config)?;
        return Ok(CompiledStream { bytes, warnings });
    }
    let bytes = match bicolor::plan_thermal(labels, target, &config.bicolor)? {
        ThermalPlan::Unchanged => compile_thermal(labels, target, config)?,
        ThermalPlan::Planes(planes) => {
            let without_rfid = PrintJobConfig {
                rfid: None,
                ..config.clone()
            };
            let mut bytes = Vec::new();
            for plane in planes {
                let plane_config = if plane.with_rfid {
                    config
                } else {
                    &without_rfid
                };
                bytes.extend(compile_thermal(&plane.labels, target, plane_config)?);
            }
            bytes
        }
    };
    Ok(CompiledStream { bytes, warnings })
}

/// Compiles monochrome labels for a thermal `target`.
fn compile_thermal(
    labels: &[QuantizedLabel],
    target: BackendTarget,
    config: &PrintJobConfig,
) -> Result<Vec<u8>, BackendError> {
    match target {
        BackendTarget::Zpl2 => zpl::compile_zpl2(labels, config),
        BackendTarget::Tspl2 => tspl::compile_tspl2(labels, config),
        BackendTarget::Sbpl => sbpl::compile_sbpl(labels, config),
        BackendTarget::Dpl => dpl::compile_dpl(labels, config),
        BackendTarget::PdfA2b => pdf::compile_pdf_a2b(labels, config),
    }
}
