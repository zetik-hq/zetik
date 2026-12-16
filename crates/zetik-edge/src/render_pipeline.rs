//! Real `zetik-ir` -> `zetik-expr` -> `zetik-gs1` -> `zetik-render` -> `zetik-backends` pipeline.

// Rust guideline compliant 2026-12-09

use serde::{Deserialize, Serialize};
use zetik_backends::{BackendTarget, PrintJobConfig, compile_with_warnings};
use zetik_expr::{CivilDate, EvalContext, Expression, Value};
use zetik_gs1::{validate_element, validate_gtin};
use zetik_ir::{
    Barcode1dSymbology, Barcode2dSymbology, LabelDocument, Layer, MediaType, Orientation,
    ValidationCode, ValidationProfile, ValidationSeverity, VariableSpec,
};
use zetik_render::{
    Bitmap1Bit, BuiltinAssetResolver, RenderDiagnosticSeverity, ThermalHeadProfile,
    evaluate_document_context, prepare_label, rasterize,
};
use zetik_spool::PayloadFormat;

use crate::cbor::{cbor_to_json, decode_deterministic_cbor};
use crate::error::EdgeError;
use crate::models::TemplateRecord;
use crate::pairing::encode_base64_std;

/// Supported standard industrial thermal printhead resolutions in dots per inch.
pub const SUPPORTED_THERMAL_DPI: &[u32] = &[203, 300, 600];

/// Canvas geometry summary returned in [`TemplateSchemaResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateCanvasSchema {
    /// Physical label width in integer micrometers.
    pub width_um: i64,
    /// Physical label height in integer micrometers.
    pub height_um: i64,
    /// Inter-label gap in integer micrometers.
    pub gap_um: i64,
    /// Base clockwise rotation in degrees (`0`, `90`, `180`, `270`).
    pub orientation: Orientation,
    /// Physical media transfer technology.
    pub media_type: MediaType,
}

/// Typed variable descriptor extracted from a [`LabelDocument`] for ERP field mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateVariableSchema {
    /// Variable identifier referenced by template expressions.
    pub name: String,
    /// Canonical variable type (`string`, `int`, `date`, `gs1_gtin14`, `counter_ref`).
    #[serde(rename = "type")]
    pub var_type: String,
    /// Whether callers must supply a value at print or preview time.
    pub required: bool,
    /// Optional regular expression constraint for `string` variables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regex: Option<String>,
    /// Optional maximum character length for `string` variables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u32>,
    /// Optional inclusive minimum bound for `int` variables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i64>,
    /// Optional inclusive maximum bound for `int` variables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i64>,
    /// Optional serial lease pool identifier for `counter_ref` variables.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool_id: Option<String>,
}

/// Response returned by `GET /api/v1/templates/{template_id}/schema`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateSchemaResponse {
    /// Stable template identifier.
    pub template_id: String,
    /// Human-readable URL slug.
    pub slug: String,
    /// Display name of the template.
    pub name: String,
    /// Currently active immutable commit identifier.
    pub active_commit_id: String,
    /// Intermediate representation schema version (e.g. `"1.0"`).
    pub ir_version: String,
    /// Physical canvas dimensions and media metadata.
    pub canvas: TemplateCanvasSchema,
    /// Thermal printhead DPI values supported for preview and printing.
    pub supported_dpi: Vec<u32>,
    /// Declared input variables in deterministic sorted order.
    pub variables: Vec<TemplateVariableSchema>,
    /// Names of computed expressions derived from runtime inputs.
    pub computed: Vec<String>,
}

/// Structured GS1, EU INCO, geometric, or thermal rendering diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewDiagnostic {
    /// Diagnostic domain (`inco`, `gs1`, `geometry`, `render`).
    pub category: String,
    /// Severity level (`error` or `warning`).
    pub severity: String,
    /// Machine-readable diagnostic code.
    pub code: String,
    /// Optional layer identifier or variable name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// Human-readable diagnostic explanation.
    pub message: String,
}

/// Response returned by `POST /api/v1/preview`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewResponse {
    /// Template commit identifier that was rendered.
    pub template_commit_id: String,
    /// Thermal printhead resolution in dots per inch (`203`, `300`, or `600`).
    pub dpi: u32,
    /// Rendered thermal bitmap width in dots.
    pub width_dots: u32,
    /// Rendered thermal bitmap height in dots.
    pub height_dots: u32,
    /// Total number of paginated label pages produced.
    pub page_count: usize,
    /// Standard Base64-encoded 1-bit monochrome PNG of the first page.
    pub png_base64: String,
    /// Collected GS1, EU INCO 1169/2011, geometric, and render diagnostics.
    pub diagnostics: Vec<PreviewDiagnostic>,
}

/// Compiled native printer command stream paired with physical label dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompiledLabelStream {
    pub payload: Vec<u8>,
    pub height_um: i64,
    pub gap_um: i64,
}

/// Decodes a persisted `template_commits.ir_payload` blob into a [`LabelDocument`].
///
/// Accepts both deterministic CBOR (stored by `POST /api/v1/templates/{id}/commits`)
/// and canonical UTF-8 JSON payloads.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if the blob cannot be decoded as a valid
/// `LabelDocument` v1.0.
pub fn decode_label_document(ir_payload: &[u8]) -> Result<LabelDocument, EdgeError> {
    if let Ok(cbor) = decode_deterministic_cbor(ir_payload) {
        let json = cbor_to_json(&cbor);
        if let Ok(doc) = serde_json::from_value::<LabelDocument>(json) {
            return Ok(doc);
        }
    }
    if let Ok(text) = std::str::from_utf8(ir_payload)
        && let Ok(doc) = LabelDocument::from_json(text)
    {
        return Ok(doc);
    }
    Err(EdgeError::BadRequest(
        "template commit ir_payload is not a valid LabelDocument v1.0".to_owned(),
    ))
}

/// Maps a numeric thermal DPI (`203`, `300`, or `600`) to a [`ThermalHeadProfile`].
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] for unsupported DPI values.
pub(crate) fn thermal_profile_for_dpi(dpi: u32) -> Result<ThermalHeadProfile, EdgeError> {
    match dpi {
        203 => Ok(ThermalHeadProfile::Dpi203),
        300 => Ok(ThermalHeadProfile::Dpi300),
        600 => Ok(ThermalHeadProfile::Dpi600),
        other => Err(EdgeError::BadRequest(format!(
            "unsupported thermal DPI `{other}` (expected 203, 300, or 600)"
        ))),
    }
}

/// Maps a spooler payload format to the backend that compiles it.
pub(crate) const fn backend_target(format: PayloadFormat) -> BackendTarget {
    match format {
        PayloadFormat::Zpl2 => BackendTarget::Zpl2,
        PayloadFormat::Tspl2 => BackendTarget::Tspl2,
        PayloadFormat::Sbpl => BackendTarget::Sbpl,
        PayloadFormat::Dpl => BackendTarget::Dpl,
        PayloadFormat::Pdf => BackendTarget::PdfA2b,
    }
}

/// Extracts [`TemplateSchemaResponse`] from a template record and its active [`LabelDocument`].
#[must_use]
pub(crate) fn extract_template_schema(
    template: &TemplateRecord,
    active_commit_id: &str,
    doc: &LabelDocument,
) -> TemplateSchemaResponse {
    let variables = doc
        .variables
        .iter()
        .map(|(name, spec)| match spec {
            VariableSpec::String { regex, max_length } => TemplateVariableSchema {
                name: name.clone(),
                var_type: "string".to_owned(),
                required: true,
                regex: regex.clone(),
                max_length: *max_length,
                min: None,
                max: None,
                pool_id: None,
            },
            VariableSpec::Int { min, max } => TemplateVariableSchema {
                name: name.clone(),
                var_type: "int".to_owned(),
                required: true,
                regex: None,
                max_length: None,
                min: *min,
                max: *max,
                pool_id: None,
            },
            VariableSpec::Date {} => TemplateVariableSchema {
                name: name.clone(),
                var_type: "date".to_owned(),
                required: true,
                regex: None,
                max_length: None,
                min: None,
                max: None,
                pool_id: None,
            },
            VariableSpec::Gs1Gtin14 {} => TemplateVariableSchema {
                name: name.clone(),
                var_type: "gs1_gtin14".to_owned(),
                required: true,
                regex: None,
                max_length: None,
                min: None,
                max: None,
                pool_id: None,
            },
            VariableSpec::CounterRef { pool_id } => TemplateVariableSchema {
                name: name.clone(),
                var_type: "counter_ref".to_owned(),
                required: true,
                regex: None,
                max_length: None,
                min: None,
                max: None,
                pool_id: Some(pool_id.clone()),
            },
        })
        .collect();

    TemplateSchemaResponse {
        template_id: template.id.clone(),
        slug: template.slug.clone(),
        name: template.name.clone(),
        active_commit_id: active_commit_id.to_owned(),
        ir_version: doc.ir_version.to_string(),
        canvas: TemplateCanvasSchema {
            width_um: doc.canvas.width_um,
            height_um: doc.canvas.height_um,
            gap_um: doc.canvas.gap_um,
            orientation: doc.canvas.orientation,
            media_type: doc.canvas.media_type,
        },
        supported_dpi: SUPPORTED_THERMAL_DPI.to_vec(),
        variables,
        computed: doc.computed.keys().cloned().collect(),
    }
}

/// Renders a 1-bit pixel-accurate thermal preview PNG alongside GS1/INCO compliance diagnostics.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if DPI is unsupported, variable evaluation fails,
/// or thermal rasterization/PNG encoding fails.
pub(crate) fn render_preview(
    template_commit_id: &str,
    doc: &LabelDocument,
    variables: &serde_json::Value,
    dpi: u32,
    validation_profile: ValidationProfile,
) -> Result<PreviewResponse, EdgeError> {
    let head_profile = thermal_profile_for_dpi(dpi)?;
    let mut diagnostics = collect_ir_diagnostics(doc, validation_profile);

    let (eval_ctx, var_diags) = build_eval_context(doc, variables);
    diagnostics.extend(var_diags);
    diagnostics.extend(audit_gs1_layers(doc, &eval_ctx));

    let resolver = BuiltinAssetResolver::new(head_profile);
    let quantized_pages =
        prepare_label(doc, &eval_ctx, head_profile, &resolver).map_err(|err| {
            EdgeError::BadRequest(format!("thermal layout preparation failed: {err}"))
        })?;
    let Some(first_page) = quantized_pages.first() else {
        return Err(EdgeError::BadRequest(
            "template produced zero label pages".to_owned(),
        ));
    };

    for diag in &first_page.diagnostics {
        diagnostics.push(PreviewDiagnostic {
            category: "render".to_owned(),
            severity: match diag.severity {
                RenderDiagnosticSeverity::Info => "info".to_owned(),
                RenderDiagnosticSeverity::Warning => "warning".to_owned(),
            },
            code: format!("{:?}", diag.code),
            target: Some(diag.layer_id.clone()),
            message: diag.message.clone(),
        });
    }

    let bitmap = rasterize(first_page).map_err(|err| {
        EdgeError::BadRequest(format!("1-bit thermal rasterization failed: {err}"))
    })?;
    let png_bytes = encode_bitmap_1bit_png(&bitmap)?;

    Ok(PreviewResponse {
        template_commit_id: template_commit_id.to_owned(),
        dpi,
        width_dots: bitmap.width_dots(),
        height_dots: bitmap.height_dots(),
        page_count: quantized_pages.len(),
        png_base64: encode_base64_std(&png_bytes),
        diagnostics,
    })
}

/// Compiles `doc` with `variables` into a native printer command stream (ZPL II, TSPL2, etc.).
///
/// `job_config` carries per-label hardware parameters such as the RFID encode job.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if DPI is unsupported or rendering/compilation fails.
pub(crate) fn compile_label_stream(
    doc: &LabelDocument,
    variables: &serde_json::Value,
    dpi: u32,
    format: PayloadFormat,
    job_config: &PrintJobConfig,
) -> Result<CompiledLabelStream, EdgeError> {
    let head_profile = thermal_profile_for_dpi(dpi)?;
    let (eval_ctx, _) = build_eval_context(doc, variables);
    let resolver = BuiltinAssetResolver::new(head_profile);
    let quantized_pages =
        prepare_label(doc, &eval_ctx, head_profile, &resolver).map_err(|err| {
            EdgeError::BadRequest(format!("thermal layout preparation failed: {err}"))
        })?;
    let compiled = compile_with_warnings(&quantized_pages, backend_target(format), job_config)
        .map_err(|err| {
            EdgeError::BadRequest(format!("thermal backend compilation failed: {err}"))
        })?;
    for warning in &compiled.warnings {
        tracing::warn!(%warning, "backend compiled the label with a warning");
    }

    Ok(CompiledLabelStream {
        payload: compiled.bytes,
        height_um: doc.canvas.height_um,
        gap_um: doc.canvas.gap_um,
    })
}

fn collect_ir_diagnostics(
    doc: &LabelDocument,
    validation_profile: ValidationProfile,
) -> Vec<PreviewDiagnostic> {
    let report = doc.validate(validation_profile);
    report
        .diagnostics
        .into_iter()
        .map(|d| {
            let category = match d.code {
                ValidationCode::IncoFontSizeBelowMinimum
                | ValidationCode::IncoAutoShrinkBelowMinimum
                | ValidationCode::SmallPackageProfileIneligible => "inco",
                _ => "geometry",
            };
            let severity = match d.severity {
                ValidationSeverity::Error => "error",
                ValidationSeverity::Warning => "warning",
            };
            PreviewDiagnostic {
                category: category.to_owned(),
                severity: severity.to_owned(),
                code: format!("{:?}", d.code),
                target: d.layer_id.or(Some(d.path)),
                message: d.message,
            }
        })
        .collect()
}

/// Binds template variables from `variables` into an expression context.
///
/// Returns diagnostics for declared variables that are missing or invalid.
pub(crate) fn build_eval_context(
    doc: &LabelDocument,
    variables: &serde_json::Value,
) -> (EvalContext, Vec<PreviewDiagnostic>) {
    let mut ctx = EvalContext::new();
    let mut diagnostics = Vec::new();
    let obj = variables.as_object();

    for (name, spec) in &doc.variables {
        let Some(raw) = obj.and_then(|map| map.get(name)) else {
            diagnostics.push(PreviewDiagnostic {
                category: "gs1".to_owned(),
                severity: "warning".to_owned(),
                code: "missing_variable".to_owned(),
                target: Some(name.clone()),
                message: format!("required template variable `{name}` was not provided"),
            });
            continue;
        };
        bind_declared_variable(name, spec, raw, &mut ctx, &mut diagnostics);
    }

    if let Some(map) = obj {
        for (key, val) in map {
            if doc.variables.contains_key(key) {
                continue;
            }
            if let Some(n) = val.as_i64() {
                ctx.set_var(key, Value::Int(n));
            } else if let Some(b) = val.as_bool() {
                ctx.set_var(key, Value::Bool(b));
            } else {
                ctx.set_var(key, Value::Str(json_scalar_to_string(val)));
            }
        }
    }

    (ctx, diagnostics)
}

fn bind_declared_variable(
    name: &str,
    spec: &VariableSpec,
    raw: &serde_json::Value,
    ctx: &mut EvalContext,
    diagnostics: &mut Vec<PreviewDiagnostic>,
) {
    match spec {
        VariableSpec::String { max_length, .. } => {
            let s = json_scalar_to_string(raw);
            if let Some(limit) = max_length
                && s.chars().count() > usize::try_from(*limit).unwrap_or(usize::MAX)
            {
                diagnostics.push(PreviewDiagnostic {
                    category: "geometry".to_owned(),
                    severity: "warning".to_owned(),
                    code: "string_max_length_exceeded".to_owned(),
                    target: Some(name.to_owned()),
                    message: format!("variable `{name}` length exceeds max_length {limit}"),
                });
            }
            ctx.set_var(name, Value::Str(s));
        }
        VariableSpec::Int { min, max } => {
            let parsed = raw
                .as_i64()
                .or_else(|| raw.as_str().and_then(|s| s.trim().parse::<i64>().ok()));
            if let Some(n) = parsed {
                if let Some(lo) = min
                    && n < *lo
                {
                    diagnostics.push(PreviewDiagnostic {
                        category: "geometry".to_owned(),
                        severity: "warning".to_owned(),
                        code: "int_below_min".to_owned(),
                        target: Some(name.to_owned()),
                        message: format!("variable `{name}` value {n} is below min {lo}"),
                    });
                }
                if let Some(hi) = max
                    && n > *hi
                {
                    diagnostics.push(PreviewDiagnostic {
                        category: "geometry".to_owned(),
                        severity: "warning".to_owned(),
                        code: "int_above_max".to_owned(),
                        target: Some(name.to_owned()),
                        message: format!("variable `{name}` value {n} exceeds max {hi}"),
                    });
                }
                ctx.set_var(name, Value::Int(n));
            } else {
                ctx.set_var(name, Value::Str(json_scalar_to_string(raw)));
            }
        }
        VariableSpec::Date {} => {
            let raw_str = json_scalar_to_string(raw);
            match CivilDate::parse(&raw_str) {
                Ok(date) => ctx.set_var(name, Value::Date(date)),
                Err(err) => {
                    diagnostics.push(PreviewDiagnostic {
                        category: "gs1".to_owned(),
                        severity: "error".to_owned(),
                        code: "invalid_date".to_owned(),
                        target: Some(name.to_owned()),
                        message: format!("invalid date for `{name}`: {err}"),
                    });
                    ctx.set_var(name, Value::Str(raw_str));
                }
            }
        }
        VariableSpec::Gs1Gtin14 {} => {
            let raw_str = json_scalar_to_string(raw);
            if let Err(err) = validate_gtin(&raw_str) {
                diagnostics.push(PreviewDiagnostic {
                    category: "gs1".to_owned(),
                    severity: "error".to_owned(),
                    code: "invalid_gtin14".to_owned(),
                    target: Some(name.to_owned()),
                    message: format!("GS1 GTIN-14 validation failed for `{name}`: {err}"),
                });
            }
            ctx.set_var(name, Value::Str(raw_str));
        }
        VariableSpec::CounterRef { .. } => {
            if let Some(n) = raw.as_i64() {
                ctx.set_var(name, Value::Int(n));
            } else {
                ctx.set_var(name, Value::Str(json_scalar_to_string(raw)));
            }
        }
    }
}

fn audit_gs1_layers(doc: &LabelDocument, data_ctx: &EvalContext) -> Vec<PreviewDiagnostic> {
    let resolved = evaluate_document_context(doc, data_ctx).unwrap_or_else(|_| data_ctx.clone());
    let mut diagnostics = Vec::new();

    for layer in &doc.layers {
        let (layer_id, gs1_elements) = match layer {
            Layer::Barcode1d(b) if b.symbology == Barcode1dSymbology::Gs1128 => {
                (b.layer_id.as_str(), b.gs1_elements.as_slice())
            }
            Layer::Barcode2d(b)
                if matches!(
                    b.symbology,
                    Barcode2dSymbology::Gs1DataMatrix | Barcode2dSymbology::Gs1DigitalLinkQr
                ) =>
            {
                (b.layer_id.as_str(), b.gs1_elements.as_slice())
            }
            _ => continue,
        };

        for elem in gs1_elements {
            let evaluated =
                match Expression::parse(&elem.expr).and_then(|expr| expr.eval(&resolved)) {
                    Ok(val) => value_to_string(&val),
                    Err(_) => continue,
                };
            if let Err(err) = validate_element(&elem.ai, &evaluated) {
                diagnostics.push(PreviewDiagnostic {
                    category: "gs1".to_owned(),
                    severity: "error".to_owned(),
                    code: format!("gs1_ai_{}_invalid", elem.ai),
                    target: Some(layer_id.to_owned()),
                    message: format!("GS1 AI ({}) violation: {err}", elem.ai),
                });
            }
        }
    }

    diagnostics
}

fn json_scalar_to_string(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn value_to_string(val: &Value) -> String {
    match val {
        Value::Str(s) => s.clone(),
        Value::Int(i) => i.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Date(d) => d.to_string(),
        Value::Decimal(dec) => dec.to_string(),
        other => other.to_string(),
    }
}

/// Encodes a [`Bitmap1Bit`] as a genuine 1-bit monochrome PNG (`Grayscale`, `BitDepth::One`).
fn encode_bitmap_1bit_png(bitmap: &Bitmap1Bit) -> Result<Vec<u8>, EdgeError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, bitmap.width_dots(), bitmap.height_dots());
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::One);
        let mut writer = encoder
            .write_header()
            .map_err(|err| EdgeError::Storage(format!("PNG header encoding failed: {err}")))?;

        // Bitmap1Bit uses 1 = heated (black), 0 = white media; PNG 1-bit Grayscale uses 0 = black, 1 = white.
        let inverted: Vec<u8> = bitmap.as_bytes().iter().map(|&b| !b).collect();
        writer
            .write_image_data(&inverted)
            .map_err(|err| EdgeError::Storage(format!("PNG image encoding failed: {err}")))?;
    }
    Ok(out)
}
