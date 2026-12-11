//! JSON option schemas and deterministic `EvalContext` parsing for `zetik-wasm`.

// Rust guideline compliant 2026-10-09

use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as JsonValue};
use zetik_backends::{BackendTarget, BicolorMode, PrintJobConfig, SheetLayout};
use zetik_expr::{CivilDate, CountryCode, EvalContext, FixedDecimal, Value as ExprValue};
use zetik_gs1::{Gs1InputFormat, RegulatoryProfile};
use zetik_ir::ValidationProfile;
use zetik_render::ThermalHeadProfile;

use crate::error::WasmError;

/// Default thermal print-head resolution (`300` dpi) when `dpi` is omitted.
pub const DEFAULT_DPI: u16 = 300;

/// Options accepted by [`render_preview_rgba_inner`](crate::render_preview_rgba_inner).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewOptions {
    /// Target thermal head resolution (`203`, `300`, or `600`; defaults to `300`).
    #[serde(default = "default_dpi")]
    pub dpi: u16,
    /// Zero-based page index to rasterize for paginated labels (defaults to `0`).
    #[serde(default)]
    pub page_index: u32,
    /// Optional ISO `YYYY-MM-DD` reference date for deterministic `today()` calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_date: Option<String>,
    /// Optional two-letter European holiday country code (`FR`, `DE`, `ES`, `IT`, `NL`, `BE`, `CH`, `LU`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holiday_country: Option<String>,
    /// Optional custom RGBA ink color for heated thermal dots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink_rgba: Option<[u8; 4]>,
    /// Optional custom RGBA media color for unheated thermal stock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_rgba: Option<[u8; 4]>,
}

impl Default for PreviewOptions {
    fn default() -> Self {
        Self {
            dpi: DEFAULT_DPI,
            page_index: 0,
            reference_date: None,
            holiday_country: None,
            ink_rgba: None,
            media_rgba: None,
        }
    }
}

/// Options accepted by [`compile_to_printer_lang_inner`](crate::compile_to_printer_lang_inner).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompileOptions {
    /// Target printer language (`zpl2`, `tspl2`, `sbpl`, `dpl`, or `pdf_a2b`).
    pub target: String,
    /// Target thermal head resolution (`203`, `300`, or `600`; defaults to `300`).
    #[serde(default = "default_dpi")]
    pub dpi: u16,
    /// Number of identical copies per quantized label (`>= 1`, defaults to `1`).
    #[serde(default = "default_copies")]
    pub copies: u32,
    /// Optional print speed override in inches per second (`1..=14`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<u8>,
    /// Optional thermal darkness delta (`-30..=30`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub darkness: Option<i8>,
    /// Horizontal origin offset in integer micrometers (`i64`).
    #[serde(default)]
    pub offset_x_um: i64,
    /// Vertical origin offset in integer micrometers (`i64`).
    #[serde(default)]
    pub offset_y_um: i64,
    /// Emit full-label compressed 1-bit raster frames instead of native barcode commands.
    #[serde(default)]
    pub force_full_raster: bool,
    /// Optional A4 multi-up sheet layout consumed by the `pdf_a2b` backend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_layout: Option<SheetLayout>,
    /// Optional ISO `YYYY-MM-DD` reference date for deterministic `today()` calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_date: Option<String>,
    /// Optional two-letter European holiday country code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holiday_country: Option<String>,
    /// Spot-red ink strategy (`{"mode": "monochrome"}` by default, `dual_head`, or
    /// `preprinted_stock` with `slots`).
    #[serde(default)]
    pub bicolor: BicolorMode,
}

impl CompileOptions {
    /// Parses the configured `target` string into a [`BackendTarget`].
    ///
    /// # Errors
    /// Returns [`WasmError::InvalidOptionsJson`] if `target` is not recognized.
    pub fn backend_target(&self) -> Result<BackendTarget, WasmError> {
        BackendTarget::from_str(&self.target).map_err(|err| WasmError::InvalidOptionsJson {
            reason: err.to_string(),
        })
    }

    /// Converts these options into a [`PrintJobConfig`] for `zetik-backends`.
    #[must_use]
    pub fn to_print_job_config(&self) -> PrintJobConfig {
        PrintJobConfig {
            copies: self.copies,
            speed: self.speed,
            darkness: self.darkness,
            offset_x_um: self.offset_x_um,
            offset_y_um: self.offset_y_um,
            force_full_raster: self.force_full_raster,
            sheet_layout: self.sheet_layout,
            rfid: None,
            bicolor: self.bicolor.clone(),
        }
    }
}

/// Options accepted by [`audit_gs1_and_dpi_inner`](crate::audit_gs1_and_dpi_inner).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditLabelOptions {
    /// Target thermal head resolution (`203`, `300`, or `600`; defaults to `300`).
    #[serde(default = "default_dpi")]
    pub dpi: u16,
    /// Optional IR validation profile (`standard` or `small_package_inco_900um`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation_profile: Option<String>,
    /// Optional GS1 regulatory profile (`sunrise_2027`, `eu_battery_passport_2027`, or `eu_battery_passport_2027_auth_tag`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regulatory_profile: Option<String>,
    /// Optional GS1 51-year sliding century reference year.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_year: Option<i32>,
    /// Optional ISO `YYYY-MM-DD` reference date for deterministic `today()` calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_date: Option<String>,
    /// Optional two-letter European holiday country code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holiday_country: Option<String>,
}

impl Default for AuditLabelOptions {
    fn default() -> Self {
        Self {
            dpi: DEFAULT_DPI,
            validation_profile: None,
            regulatory_profile: None,
            reference_year: None,
            reference_date: None,
            holiday_country: None,
        }
    }
}

/// Options accepted by [`audit_gs1_string_inner`](crate::audit_gs1_string_inner).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditStringOptions {
    /// Optional explicit GS1 format (`raw`, `raw_element_string`, `hri`, or `digital_link`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Optional GS1 51-year sliding century reference year.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_year: Option<i32>,
    /// Optional regulatory profile (`sunrise_2027`, `eu_battery_passport_2027`, or `eu_battery_passport_2027_auth_tag`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regulatory_profile: Option<String>,
}

const fn default_dpi() -> u16 {
    DEFAULT_DPI
}

const fn default_copies() -> u32 {
    1
}

/// Parses an optional JSON options payload, treating blank strings as `{}`.
///
/// # Errors
/// Returns [`WasmError::InvalidOptionsJson`] if `options_json` cannot be deserialized into `T`.
pub(crate) fn parse_options_json<T>(options_json: &str) -> Result<T, WasmError>
where
    T: serde::de::DeserializeOwned + Default,
{
    let trimmed = options_json.trim();
    if trimmed.is_empty() {
        return Ok(T::default());
    }
    serde_json::from_str(trimmed).map_err(|err| WasmError::InvalidOptionsJson {
        reason: err.to_string(),
    })
}

/// Parses a required JSON options payload (rejects empty strings).
///
/// # Errors
/// Returns [`WasmError::InvalidOptionsJson`] if `options_json` is empty or invalid.
pub(crate) fn parse_required_options_json<T>(options_json: &str) -> Result<T, WasmError>
where
    T: serde::de::DeserializeOwned,
{
    let trimmed = options_json.trim();
    if trimmed.is_empty() {
        return Err(WasmError::InvalidOptionsJson {
            reason: "options_json must be a non-empty JSON object".to_owned(),
        });
    }
    serde_json::from_str(trimmed).map_err(|err| WasmError::InvalidOptionsJson {
        reason: err.to_string(),
    })
}

/// Maps a numeric DPI value (`203`, `300`, `600`) to a [`ThermalHeadProfile`].
///
/// # Errors
/// Returns [`WasmError::InvalidOptionsJson`] for any unsupported DPI value.
pub(crate) fn parse_thermal_profile(dpi: u16) -> Result<ThermalHeadProfile, WasmError> {
    match dpi {
        203 => Ok(ThermalHeadProfile::Dpi203),
        300 => Ok(ThermalHeadProfile::Dpi300),
        600 => Ok(ThermalHeadProfile::Dpi600),
        other => Err(WasmError::InvalidOptionsJson {
            reason: format!("unsupported thermal dpi `{other}`; expected 203, 300, or 600"),
        }),
    }
}

/// Parses an optional GS1 input format string into [`Gs1InputFormat`].
///
/// # Errors
/// Returns [`WasmError::InvalidOptionsJson`] if the format string is unrecognized.
pub(crate) fn parse_gs1_format(raw: Option<&str>) -> Result<Option<Gs1InputFormat>, WasmError> {
    let Some(s) = raw else {
        return Ok(None);
    };
    match s.trim().to_ascii_lowercase().as_str() {
        "raw" | "raw_element_string" | "element_string" => {
            Ok(Some(Gs1InputFormat::RawElementString))
        }
        "hri" | "parenthesized_hri" => Ok(Some(Gs1InputFormat::Hri)),
        "digital_link" | "digitallink" | "uri" => Ok(Some(Gs1InputFormat::DigitalLink)),
        other => Err(WasmError::InvalidOptionsJson {
            reason: format!("unsupported gs1 format `{other}`; expected raw, hri, or digital_link"),
        }),
    }
}

/// Parses an optional regulatory profile string into [`RegulatoryProfile`].
///
/// # Errors
/// Returns [`WasmError::InvalidOptionsJson`] if the profile string is unrecognized.
pub(crate) fn parse_regulatory_profile(
    raw: Option<&str>,
) -> Result<Option<RegulatoryProfile>, WasmError> {
    let Some(s) = raw else {
        return Ok(None);
    };
    match s.trim().to_ascii_lowercase().as_str() {
        "sunrise_2027" | "sunrise2027" => Ok(Some(RegulatoryProfile::Sunrise2027)),
        "eu_battery_passport_2027" | "eu_battery_passport" => {
            Ok(Some(RegulatoryProfile::EuBatteryPassport2027 {
                require_auth_tag_91: false,
            }))
        }
        "eu_battery_passport_2027_auth_tag" | "eu_battery_passport_auth_tag" => {
            Ok(Some(RegulatoryProfile::EuBatteryPassport2027 {
                require_auth_tag_91: true,
            }))
        }
        other => Err(WasmError::InvalidOptionsJson {
            reason: format!(
                "unsupported regulatory_profile `{other}`; expected sunrise_2027, eu_battery_passport_2027, or eu_battery_passport_2027_auth_tag"
            ),
        }),
    }
}

/// Parses an optional IR validation profile string into [`ValidationProfile`].
///
/// # Errors
/// Returns [`WasmError::InvalidOptionsJson`] if the profile string is unrecognized.
pub(crate) fn parse_validation_profile(raw: Option<&str>) -> Result<ValidationProfile, WasmError> {
    let Some(s) = raw else {
        return Ok(ValidationProfile::Standard);
    };
    match s.trim().to_ascii_lowercase().as_str() {
        "standard" => Ok(ValidationProfile::Standard),
        "small_package_inco_900um" | "small_package" => {
            Ok(ValidationProfile::SmallPackageInco900Um)
        }
        other => Err(WasmError::InvalidOptionsJson {
            reason: format!(
                "unsupported validation_profile `{other}`; expected standard or small_package_inco_900um"
            ),
        }),
    }
}

/// Parses a JSON runtime data object and optional date/country overrides into an [`EvalContext`].
///
/// # Errors
/// Returns [`WasmError::InvalidDataJson`] if `data_json` is not a JSON object (or blank), or
/// [`WasmError::InvalidOptionsJson`] if `reference_date` or `holiday_country` is invalid.
pub(crate) fn parse_eval_context(
    data_json: &str,
    reference_date: Option<&str>,
    holiday_country: Option<&str>,
) -> Result<EvalContext, WasmError> {
    let mut ctx = EvalContext::new();

    let trimmed = data_json.trim();
    if !trimmed.is_empty() {
        let parsed: JsonValue =
            serde_json::from_str(trimmed).map_err(|err| WasmError::InvalidDataJson {
                reason: err.to_string(),
            })?;
        let obj: Map<String, JsonValue> = match parsed {
            JsonValue::Object(map) => map,
            _ => {
                return Err(WasmError::InvalidDataJson {
                    reason: "data_json must be a JSON object".to_owned(),
                });
            }
        };

        for (key, value) in obj {
            if let Some(expr_val) = json_value_to_expr_value(value)? {
                ctx.set_var(key, expr_val);
            }
        }
    }

    if let Some(date_str) = reference_date {
        let date = CivilDate::from_str(date_str).map_err(|err| WasmError::InvalidOptionsJson {
            reason: format!("invalid reference_date `{date_str}`: {err}"),
        })?;
        ctx = ctx.with_reference_date(date);
    }

    if let Some(country_str) = holiday_country {
        let country =
            CountryCode::parse(country_str).map_err(|err| WasmError::InvalidOptionsJson {
                reason: format!("invalid holiday_country `{country_str}`: {err}"),
            })?;
        ctx = ctx.with_holiday_country(country);
    }

    Ok(ctx)
}

fn json_value_to_expr_value(value: JsonValue) -> Result<Option<ExprValue>, WasmError> {
    match value {
        JsonValue::Null => Ok(None),
        JsonValue::Bool(b) => Ok(Some(ExprValue::Bool(b))),
        JsonValue::Number(num) => {
            if let Some(i) = num.as_i64() {
                Ok(Some(ExprValue::Int(i)))
            } else {
                let raw = num.to_string();
                if let Ok(dec) = FixedDecimal::from_str(&raw) {
                    Ok(Some(ExprValue::Decimal(dec)))
                } else {
                    Ok(Some(ExprValue::Str(raw)))
                }
            }
        }
        JsonValue::String(s) => Ok(Some(ExprValue::Str(s))),
        JsonValue::Array(_) | JsonValue::Object(_) => {
            let encoded =
                serde_json::to_string(&value).map_err(|err| WasmError::InvalidDataJson {
                    reason: err.to_string(),
                })?;
            Ok(Some(ExprValue::Str(encoded)))
        }
    }
}
