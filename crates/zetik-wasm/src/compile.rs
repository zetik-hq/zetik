//! Native printer language compilation entrypoint for `zetik-wasm`.

// Rust guideline compliant 2026-10-09

use zetik_backends::compile;
use zetik_ir::LabelDocument;
use zetik_render::{BuiltinAssetResolver, prepare_label};

use crate::error::WasmError;
use crate::options::{
    CompileOptions, parse_eval_context, parse_required_options_json, parse_thermal_profile,
};

/// Compiles a JSON `LabelDocument` into raw printer bytes for the requested backend target.
///
/// Supports `zpl2`, `tspl2`, `sbpl`, `dpl`, and `pdf_a2b`, forwarding copy counts, speed,
/// darkness, physical offsets, `force_full_raster`, and optional A4 multi-up `sheet_layout`.
///
/// # Errors
/// Returns [`WasmError`] if any JSON input is invalid, thermal quantification fails, or
/// backend transpilation rejects the configuration or label content.
pub fn compile_to_printer_lang_inner(
    doc_json: &str,
    data_json: &str,
    options_json: &str,
) -> Result<Vec<u8>, WasmError> {
    let doc = LabelDocument::from_json(doc_json).map_err(|err| WasmError::InvalidDocumentJson {
        reason: err.to_string(),
    })?;
    let opts: CompileOptions = parse_required_options_json(options_json)?;
    let target = opts.backend_target()?;
    let profile = parse_thermal_profile(opts.dpi)?;
    let ctx = parse_eval_context(
        data_json,
        opts.reference_date.as_deref(),
        opts.holiday_country.as_deref(),
    )?;

    let resolver = BuiltinAssetResolver::new(profile);
    let pages = prepare_label(&doc, &ctx, profile, &resolver)?;
    let job_config = opts.to_print_job_config();
    let bytes = compile(&pages, target, &job_config)?;
    Ok(bytes)
}
