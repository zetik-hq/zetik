//! Exhaustive single-pass geometric and EU INCO 1169/2011 regulatory validator.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::canvas::{Canvas, Orientation};
use crate::document::LabelDocument;
use crate::layer::{
    Barcode1dLayer, Barcode2dLayer, DynamicTableLayer, Layer, LineLayer, MonochromeGraphicLayer,
    PolygonLayer, RichTextLayer, ShapeBoxLayer,
};

/// Standard EU Regulation 1169/2011 Art. 13(2) minimum x-height (`1.2 mm = 1200 µm`).
///
/// Applies by default to every `rich_text` layer with an active INCO allergen formatter.
pub const INCO_STANDARD_MIN_FONT_UM: i64 = 1_200;

/// Reduced EU Regulation 1169/2011 Art. 13(3) minimum x-height (`0.9 mm = 900 µm`).
///
/// Permitted only when [`ValidationProfile::SmallPackageInco900Um`] is explicitly selected
/// and the physical label canvas surface area is strictly below [`INCO_SMALL_PACKAGE_MAX_AREA_UM2`].
pub const INCO_SMALL_PACKAGE_MIN_FONT_UM: i64 = 900;

/// Maximum canvas surface area (`80 cm²`) for the reduced `900 µm` INCO floor.
///
/// Per EU Regulation 1169/2011 Art. 13(3), the largest surface must be strictly less than `80 cm²`.
pub const INCO_SMALL_PACKAGE_MAX_AREA_UM2: i64 = 8_000_000_000;

/// Regulatory validation profile controlling EU INCO 1169/2011 font-size floors.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ValidationProfile {
    /// Default EU INCO 1169/2011 profile enforcing the `1200 µm` (1.2 mm) legal floor.
    #[default]
    Standard,
    /// Opt-in small-package profile permitting `900 µm` only when canvas area is `< 80 cm²`.
    SmallPackageInco900Um,
}

/// Severity level of a validation diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationSeverity {
    /// Blocking geometric or regulatory violation preventing approval or rendering.
    Error,
    /// Non-blocking advisory diagnostic that merits review.
    Warning,
}

/// Machine-readable classification of a validation diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ValidationCode {
    /// A required positive dimension was zero or negative.
    NonPositiveDimension,
    /// A non-negative dimension (corner radius, gap, or stroke) was negative.
    NegativeDimension,
    /// Checked integer micrometer arithmetic overflowed `i64`.
    CoordinateOverflow,
    /// A layer declared an empty `layer_id`.
    EmptyLayerId,
    /// Multiple layers shared the same `layer_id`.
    DuplicateLayerId,
    /// A layer or table column extended outside its containing bounds.
    OutOfBounds,
    /// A barcode's `target_module_um` was below its symbology's normative minimum.
    BarcodeModuleTooSmall,
    /// A barcode's `quiet_zone_modules` was below its symbology's normative minimum.
    BarcodeQuietZoneTooSmall,
    /// An EU INCO rich-text layer's `font_size_um` was below the legal floor.
    IncoFontSizeBelowMinimum,
    /// An EU INCO rich-text layer's `auto_shrink_min_um` was below the legal floor.
    IncoAutoShrinkBelowMinimum,
    /// A rich-text layer's `auto_shrink_min_um` exceeded its nominal `font_size_um`.
    InvalidAutoShrinkRange,
    /// `SmallPackageInco900Um` was requested for a canvas with surface area `>= 80 cm²`.
    SmallPackageProfileIneligible,
    /// A dynamic table declared no columns.
    EmptyTableColumns,
    /// Unresolved Master Fragment inclusions were not inspected during direct validation.
    UnresolvedFragments,
    /// A shape box had zero stroke and was not filled, making it invisible.
    InvisibleShapeBox,
    /// A 2D barcode's `digital_link_domain` was empty or malformed.
    InvalidDigitalLinkDomain,
    /// A polygon had fewer than 3 points, or neither a stroke nor a fill.
    InvalidPolygon,
}

/// Single geometric or regulatory diagnostic produced during document validation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ValidationDiagnostic {
    /// Whether this diagnostic blocks approval/rendering or is an advisory warning.
    pub severity: ValidationSeverity,
    /// Machine-readable diagnostic code.
    pub code: ValidationCode,
    /// Offending `layer_id` when the diagnostic targets a specific layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_id: Option<String>,
    /// Canonical dot-delimited structural path (for example `"canvas.width_um"`).
    pub path: String,
    /// Human-readable explanation of the violation or advisory.
    pub message: String,
}

/// Exhaustive single-pass geometric and regulatory validation report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationReport {
    /// Validation profile applied during this pass.
    pub profile: ValidationProfile,
    /// All blocking errors and non-blocking warnings collected in deterministic order.
    pub diagnostics: Vec<ValidationDiagnostic>,
}

impl ValidationReport {
    /// Returns `true` when zero blocking errors were found.
    ///
    /// Non-blocking warnings do not make a report invalid.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.has_errors()
    }

    /// Returns `true` when at least one blocking error was found.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|diag| diag.severity == ValidationSeverity::Error)
    }

    /// Returns `true` when at least one advisory warning was found.
    #[must_use]
    pub fn has_warnings(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|diag| diag.severity == ValidationSeverity::Warning)
    }

    /// Returns an iterator over all blocking error diagnostics.
    pub fn errors(&self) -> impl Iterator<Item = &ValidationDiagnostic> {
        self.diagnostics
            .iter()
            .filter(|diag| diag.severity == ValidationSeverity::Error)
    }

    /// Returns an iterator over all non-blocking warning diagnostics.
    pub fn warnings(&self) -> impl Iterator<Item = &ValidationDiagnostic> {
        self.diagnostics
            .iter()
            .filter(|diag| diag.severity == ValidationSeverity::Warning)
    }

    /// Returns the total number of blocking error diagnostics.
    #[must_use]
    pub fn error_count(&self) -> usize {
        self.errors().count()
    }

    /// Returns the total number of non-blocking warning diagnostics.
    #[must_use]
    pub fn warning_count(&self) -> usize {
        self.warnings().count()
    }
}

#[derive(Clone, Copy)]
struct RectSpec {
    x_um: i64,
    y_um: i64,
    width_um: i64,
    height_um: i64,
    rotation: Orientation,
}

struct Validator {
    diagnostics: Vec<ValidationDiagnostic>,
    canvas_bounds: Option<(i64, i64)>,
    effective_inco_floor_um: i64,
}

impl Validator {
    fn push_error(
        &mut self,
        code: ValidationCode,
        layer_id: Option<&str>,
        path: String,
        message: String,
    ) {
        self.diagnostics.push(ValidationDiagnostic {
            severity: ValidationSeverity::Error,
            code,
            layer_id: layer_id.map(str::to_owned),
            path,
            message,
        });
    }

    fn push_warning(
        &mut self,
        code: ValidationCode,
        layer_id: Option<&str>,
        path: String,
        message: String,
    ) {
        self.diagnostics.push(ValidationDiagnostic {
            severity: ValidationSeverity::Warning,
            code,
            layer_id: layer_id.map(str::to_owned),
            path,
            message,
        });
    }

    fn validate_canvas(&mut self, canvas: &Canvas, profile: ValidationProfile) {
        if canvas.width_um <= 0 {
            self.push_error(
                ValidationCode::NonPositiveDimension,
                None,
                "canvas.width_um".to_owned(),
                format!("canvas width_um must be positive, got {}", canvas.width_um),
            );
        }

        if canvas.height_um <= 0 {
            self.push_error(
                ValidationCode::NonPositiveDimension,
                None,
                "canvas.height_um".to_owned(),
                format!(
                    "canvas height_um must be positive, got {}",
                    canvas.height_um
                ),
            );
        }

        if canvas.corner_radius_um < 0 {
            self.push_error(
                ValidationCode::NegativeDimension,
                None,
                "canvas.corner_radius_um".to_owned(),
                format!(
                    "canvas corner_radius_um must be non-negative, got {}",
                    canvas.corner_radius_um
                ),
            );
        }

        if canvas.gap_um < 0 {
            self.push_error(
                ValidationCode::NegativeDimension,
                None,
                "canvas.gap_um".to_owned(),
                format!("canvas gap_um must be non-negative, got {}", canvas.gap_um),
            );
        }

        if canvas.width_um > 0 && canvas.height_um > 0 {
            self.canvas_bounds = Some(oriented_dimensions(
                canvas.width_um,
                canvas.height_um,
                canvas.orientation,
            ));

            if profile == ValidationProfile::SmallPackageInco900Um {
                let area_um2 = i128::from(canvas.width_um) * i128::from(canvas.height_um);
                if area_um2 < i128::from(INCO_SMALL_PACKAGE_MAX_AREA_UM2) {
                    self.effective_inco_floor_um = INCO_SMALL_PACKAGE_MIN_FONT_UM;
                } else {
                    self.push_error(
                        ValidationCode::SmallPackageProfileIneligible,
                        None,
                        "canvas".to_owned(),
                        format!(
                            "SmallPackageInco900Um requires canvas area strictly below {INCO_SMALL_PACKAGE_MAX_AREA_UM2} µm² (80 cm²), got {area_um2} µm²"
                        ),
                    );
                }
            }
        }
    }

    fn check_rect_bounds(&mut self, layer_id: Option<&str>, layer_path: &str, rect: RectSpec) {
        let mut dims_valid = true;
        if rect.width_um <= 0 {
            dims_valid = false;
            self.push_error(
                ValidationCode::NonPositiveDimension,
                layer_id,
                format!("{layer_path}.width_um"),
                format!("layer width_um must be positive, got {}", rect.width_um),
            );
        }
        if rect.height_um <= 0 {
            dims_valid = false;
            self.push_error(
                ValidationCode::NonPositiveDimension,
                layer_id,
                format!("{layer_path}.height_um"),
                format!("layer height_um must be positive, got {}", rect.height_um),
            );
        }
        if !dims_valid {
            return;
        }

        let (eff_w, eff_h) = oriented_dimensions(rect.width_um, rect.height_um, rect.rotation);
        let right_um = rect.x_um.checked_add(eff_w);
        let bottom_um = rect.y_um.checked_add(eff_h);

        let (Some(right_um), Some(bottom_um)) = (right_um, bottom_um) else {
            self.push_error(
                ValidationCode::CoordinateOverflow,
                layer_id,
                layer_path.to_owned(),
                format!(
                    "layer bounding box arithmetic overflowed i64 at origin ({}, {}) with extent ({eff_w}, {eff_h})",
                    rect.x_um, rect.y_um
                ),
            );
            return;
        };

        if let Some((canvas_w, canvas_h)) = self.canvas_bounds
            && (rect.x_um < 0 || rect.y_um < 0 || right_um > canvas_w || bottom_um > canvas_h)
        {
            self.push_error(
                ValidationCode::OutOfBounds,
                layer_id,
                layer_path.to_owned(),
                format!(
                    "layer bounds [{}..{right_um}, {}..{bottom_um}] exceed canvas bounds [0..{canvas_w}, 0..{canvas_h}]",
                    rect.x_um, rect.y_um
                ),
            );
        }
    }

    fn validate_rich_text(
        &mut self,
        layer: &RichTextLayer,
        layer_id: Option<&str>,
        layer_path: &str,
    ) {
        self.check_rect_bounds(
            layer_id,
            layer_path,
            RectSpec {
                x_um: layer.x_um,
                y_um: layer.y_um,
                width_um: layer.width_um,
                height_um: layer.height_um,
                rotation: layer.rotation,
            },
        );

        if layer.font_size_um <= 0 {
            self.push_error(
                ValidationCode::NonPositiveDimension,
                layer_id,
                format!("{layer_path}.font_size_um"),
                format!("font_size_um must be positive, got {}", layer.font_size_um),
            );
        }

        if let Some(min_um) = layer.auto_shrink_min_um {
            if min_um <= 0 {
                self.push_error(
                    ValidationCode::NonPositiveDimension,
                    layer_id,
                    format!("{layer_path}.auto_shrink_min_um"),
                    format!("auto_shrink_min_um must be positive, got {min_um}"),
                );
            } else if layer.font_size_um > 0 && min_um > layer.font_size_um {
                self.push_error(
                    ValidationCode::InvalidAutoShrinkRange,
                    layer_id,
                    format!("{layer_path}.auto_shrink_min_um"),
                    format!(
                        "auto_shrink_min_um ({min_um} µm) must not exceed font_size_um ({} µm)",
                        layer.font_size_um
                    ),
                );
            }
        }

        if layer.inco_formatter.is_some() {
            let floor = self.effective_inco_floor_um;
            if layer.font_size_um < floor {
                self.push_error(
                    ValidationCode::IncoFontSizeBelowMinimum,
                    layer_id,
                    format!("{layer_path}.font_size_um"),
                    format!(
                        "EU INCO rich_text font_size_um ({} µm) is below legal minimum ({floor} µm)",
                        layer.font_size_um
                    ),
                );
            }

            if let Some(min_um) = layer.auto_shrink_min_um
                && min_um < floor
            {
                self.push_error(
                    ValidationCode::IncoAutoShrinkBelowMinimum,
                    layer_id,
                    format!("{layer_path}.auto_shrink_min_um"),
                    format!(
                        "EU INCO rich_text auto_shrink_min_um ({min_um} µm) is below legal minimum ({floor} µm)"
                    ),
                );
            }
        }
    }

    fn validate_barcode_1d(
        &mut self,
        layer: &Barcode1dLayer,
        layer_id: Option<&str>,
        layer_path: &str,
    ) {
        self.check_rect_bounds(
            layer_id,
            layer_path,
            RectSpec {
                x_um: layer.x_um,
                y_um: layer.y_um,
                width_um: layer.width_um,
                height_um: layer.height_um,
                rotation: layer.rotation,
            },
        );

        let min_module = layer.symbology.min_target_module_um();
        if layer.target_module_um <= 0 {
            self.push_error(
                ValidationCode::NonPositiveDimension,
                layer_id,
                format!("{layer_path}.target_module_um"),
                format!(
                    "target_module_um must be positive, got {}",
                    layer.target_module_um
                ),
            );
        } else if layer.target_module_um < min_module {
            self.push_error(
                ValidationCode::BarcodeModuleTooSmall,
                layer_id,
                format!("{layer_path}.target_module_um"),
                format!(
                    "barcode {:?} target_module_um ({} µm) is below normative minimum ({min_module} µm)",
                    layer.symbology, layer.target_module_um
                ),
            );
        }

        let min_quiet = layer.symbology.min_quiet_zone_modules();
        if layer.quiet_zone_modules < min_quiet {
            self.push_error(
                ValidationCode::BarcodeQuietZoneTooSmall,
                layer_id,
                format!("{layer_path}.quiet_zone_modules"),
                format!(
                    "barcode {:?} quiet_zone_modules ({}) is below normative minimum ({min_quiet})",
                    layer.symbology, layer.quiet_zone_modules
                ),
            );
        }
    }

    fn validate_barcode_2d(
        &mut self,
        layer: &Barcode2dLayer,
        layer_id: Option<&str>,
        layer_path: &str,
    ) {
        self.check_rect_bounds(
            layer_id,
            layer_path,
            RectSpec {
                x_um: layer.x_um,
                y_um: layer.y_um,
                width_um: layer.width_um,
                height_um: layer.height_um,
                rotation: layer.rotation,
            },
        );

        let min_module = layer.symbology.min_target_module_um();
        if layer.target_module_um <= 0 {
            self.push_error(
                ValidationCode::NonPositiveDimension,
                layer_id,
                format!("{layer_path}.target_module_um"),
                format!(
                    "target_module_um must be positive, got {}",
                    layer.target_module_um
                ),
            );
        } else if layer.target_module_um < min_module {
            self.push_error(
                ValidationCode::BarcodeModuleTooSmall,
                layer_id,
                format!("{layer_path}.target_module_um"),
                format!(
                    "barcode {:?} target_module_um ({} µm) is below normative minimum ({min_module} µm)",
                    layer.symbology, layer.target_module_um
                ),
            );
        }

        let min_quiet = layer.symbology.min_quiet_zone_modules();
        if layer.quiet_zone_modules < min_quiet {
            self.push_error(
                ValidationCode::BarcodeQuietZoneTooSmall,
                layer_id,
                format!("{layer_path}.quiet_zone_modules"),
                format!(
                    "barcode {:?} quiet_zone_modules ({}) is below normative minimum ({min_quiet})",
                    layer.symbology, layer.quiet_zone_modules
                ),
            );
        }

        if let Some(domain) = layer.digital_link_domain.as_deref()
            && let Err(reason) = validate_digital_link_domain(domain)
        {
            self.push_error(
                ValidationCode::InvalidDigitalLinkDomain,
                layer_id,
                format!("{layer_path}.digital_link_domain"),
                format!("invalid digital_link_domain {domain:?}: {reason}"),
            );
        }
    }

    fn validate_shape_box(
        &mut self,
        layer: &ShapeBoxLayer,
        layer_id: Option<&str>,
        layer_path: &str,
    ) {
        self.check_rect_bounds(
            layer_id,
            layer_path,
            RectSpec {
                x_um: layer.x_um,
                y_um: layer.y_um,
                width_um: layer.width_um,
                height_um: layer.height_um,
                rotation: Orientation::Deg0,
            },
        );

        if layer.stroke_um < 0 {
            self.push_error(
                ValidationCode::NegativeDimension,
                layer_id,
                format!("{layer_path}.stroke_um"),
                format!("stroke_um must be non-negative, got {}", layer.stroke_um),
            );
        }

        if layer.corner_radius_um < 0 {
            self.push_error(
                ValidationCode::NegativeDimension,
                layer_id,
                format!("{layer_path}.corner_radius_um"),
                format!(
                    "corner_radius_um must be non-negative, got {}",
                    layer.corner_radius_um
                ),
            );
        }

        if !layer.filled && layer.stroke_um == 0 {
            self.push_warning(
                ValidationCode::InvisibleShapeBox,
                layer_id,
                layer_path.to_owned(),
                "shape_box has stroke_um == 0 and filled == false, producing no visible mark"
                    .to_owned(),
            );
        }
    }

    fn validate_line(&mut self, layer: &LineLayer, layer_id: Option<&str>, layer_path: &str) {
        if layer.stroke_um <= 0 {
            self.push_error(
                ValidationCode::NonPositiveDimension,
                layer_id,
                format!("{layer_path}.stroke_um"),
                format!("line stroke_um must be positive, got {}", layer.stroke_um),
            );
        }

        if layer.x1_um == layer.x2_um && layer.y1_um == layer.y2_um {
            self.push_error(
                ValidationCode::NonPositiveDimension,
                layer_id,
                layer_path.to_owned(),
                "line segment must have non-zero length".to_owned(),
            );
        }

        if let Some((canvas_w, canvas_h)) = self.canvas_bounds
            && (layer.x1_um < 0
                || layer.x1_um > canvas_w
                || layer.y1_um < 0
                || layer.y1_um > canvas_h
                || layer.x2_um < 0
                || layer.x2_um > canvas_w
                || layer.y2_um < 0
                || layer.y2_um > canvas_h)
        {
            self.push_error(
                ValidationCode::OutOfBounds,
                layer_id,
                layer_path.to_owned(),
                format!(
                    "line endpoints ({}, {}) -> ({}, {}) exceed canvas bounds [0..{canvas_w}, 0..{canvas_h}]",
                    layer.x1_um, layer.y1_um, layer.x2_um, layer.y2_um
                ),
            );
        }
    }

    fn validate_polygon(&mut self, layer: &PolygonLayer, layer_id: Option<&str>, layer_path: &str) {
        if layer.points.len() < 3 {
            self.push_error(
                ValidationCode::InvalidPolygon,
                layer_id,
                format!("{layer_path}.points"),
                format!(
                    "polygon needs at least 3 points, got {}",
                    layer.points.len()
                ),
            );
        }

        if layer.stroke_um < 0 {
            self.push_error(
                ValidationCode::NegativeDimension,
                layer_id,
                format!("{layer_path}.stroke_um"),
                format!(
                    "polygon stroke_um must be non-negative, got {}",
                    layer.stroke_um
                ),
            );
        } else if layer.stroke_um == 0 && !layer.filled {
            self.push_error(
                ValidationCode::InvalidPolygon,
                layer_id,
                format!("{layer_path}.stroke_um"),
                "polygon with zero stroke_um must be filled to be visible".to_owned(),
            );
        }

        if let Some((canvas_w, canvas_h)) = self.canvas_bounds {
            for (index, point) in layer.points.iter().enumerate() {
                if point.x_um < 0
                    || point.x_um > canvas_w
                    || point.y_um < 0
                    || point.y_um > canvas_h
                {
                    self.push_error(
                        ValidationCode::OutOfBounds,
                        layer_id,
                        format!("{layer_path}.points.{index}"),
                        format!(
                            "polygon point ({}, {}) exceeds canvas bounds [0..{canvas_w}, 0..{canvas_h}]",
                            point.x_um, point.y_um
                        ),
                    );
                }
            }
        }
    }

    fn validate_graphic(
        &mut self,
        layer: &MonochromeGraphicLayer,
        layer_id: Option<&str>,
        layer_path: &str,
    ) {
        self.check_rect_bounds(
            layer_id,
            layer_path,
            RectSpec {
                x_um: layer.x_um,
                y_um: layer.y_um,
                width_um: layer.width_um,
                height_um: layer.height_um,
                rotation: layer.rotation,
            },
        );
    }

    fn validate_dynamic_table(
        &mut self,
        layer: &DynamicTableLayer,
        layer_id: Option<&str>,
        layer_path: &str,
    ) {
        self.check_rect_bounds(
            layer_id,
            layer_path,
            RectSpec {
                x_um: layer.x_um,
                y_um: layer.y_um,
                width_um: layer.width_um,
                height_um: layer.height_um,
                rotation: Orientation::Deg0,
            },
        );

        if layer.row_height_um <= 0 {
            self.push_error(
                ValidationCode::NonPositiveDimension,
                layer_id,
                format!("{layer_path}.row_height_um"),
                format!(
                    "row_height_um must be positive, got {}",
                    layer.row_height_um
                ),
            );
        }

        if layer.header_height_um < 0 {
            self.push_error(
                ValidationCode::NegativeDimension,
                layer_id,
                format!("{layer_path}.header_height_um"),
                format!(
                    "header_height_um must be non-negative, got {}",
                    layer.header_height_um
                ),
            );
        }

        if layer.stroke_um < 0 {
            self.push_error(
                ValidationCode::NegativeDimension,
                layer_id,
                format!("{layer_path}.stroke_um"),
                format!("stroke_um must be non-negative, got {}", layer.stroke_um),
            );
        }

        if layer.columns.is_empty() {
            self.push_error(
                ValidationCode::EmptyTableColumns,
                layer_id,
                format!("{layer_path}.columns"),
                "dynamic_table must declare at least one column".to_owned(),
            );
            return;
        }

        let mut total_col_width: i64 = 0;
        let mut overflowed = false;
        for (col_idx, col) in layer.columns.iter().enumerate() {
            if col.width_um <= 0 {
                self.push_error(
                    ValidationCode::NonPositiveDimension,
                    layer_id,
                    format!("{layer_path}.columns[{col_idx}].width_um"),
                    format!("column width_um must be positive, got {}", col.width_um),
                );
            } else if let Some(sum) = total_col_width.checked_add(col.width_um) {
                total_col_width = sum;
            } else {
                overflowed = true;
            }
        }

        if overflowed {
            self.push_error(
                ValidationCode::CoordinateOverflow,
                layer_id,
                format!("{layer_path}.columns"),
                "sum of table column widths overflowed i64".to_owned(),
            );
        } else if layer.width_um > 0 && total_col_width > layer.width_um {
            self.push_error(
                ValidationCode::OutOfBounds,
                layer_id,
                format!("{layer_path}.columns"),
                format!(
                    "sum of column widths ({total_col_width} µm) exceeds table width ({} µm)",
                    layer.width_um
                ),
            );
        }
    }
}

/// Maximum DNS hostname length in ASCII bytes per RFC 1035 / RFC 1123.
const MAX_DNS_HOSTNAME_LEN: usize = 253;

/// Maximum DNS label length in ASCII bytes per RFC 1035.
const MAX_DNS_LABEL_LEN: usize = 63;

/// Minimum DNS top-level domain label length in ASCII bytes per ICANN / RFC 1123.
const MIN_DNS_TLD_LEN: usize = 2;

fn validate_digital_link_domain(raw: &str) -> Result<(), &'static str> {
    if raw.is_empty() {
        return Err("domain must not be empty");
    }
    if raw
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_ascii_control())
    {
        return Err("domain must not contain whitespace or control characters");
    }

    let authority = if let Some((scheme, rest)) = raw.split_once("://") {
        if scheme != "https" && scheme != "http" {
            return Err("scheme must be lowercase 'https://' or 'http://'");
        }
        rest
    } else {
        raw
    };

    if authority.is_empty() {
        return Err("host must not be empty");
    }
    if authority
        .bytes()
        .any(|b| matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\'))
    {
        return Err("domain must not include userinfo, path, query, or fragment");
    }

    let host = match authority.split_once(':') {
        Some((host_part, port_part)) => {
            validate_port(port_part)?;
            host_part
        }
        None => authority,
    };

    validate_dns_hostname(host)
}

fn validate_port(port: &str) -> Result<(), &'static str> {
    if port.is_empty() {
        return Err("port must not be empty");
    }
    if port.starts_with('0') || !port.bytes().all(|b| b.is_ascii_digit()) {
        return Err("port must be an integer between 1 and 65535 without leading zeros");
    }
    let parsed = port
        .parse::<u16>()
        .map_err(|_| "port must be an integer between 1 and 65535")?;
    if parsed == 0 {
        return Err("port must be between 1 and 65535");
    }
    Ok(())
}

fn validate_dns_hostname(host: &str) -> Result<(), &'static str> {
    if host.is_empty() || host.len() > MAX_DNS_HOSTNAME_LEN {
        return Err("host length must be between 1 and 253 bytes");
    }
    if !host.contains('.') {
        return Err("host must be a fully qualified domain name with at least two labels");
    }

    let mut last_label = "";
    for label in host.split('.') {
        if label.is_empty() || label.len() > MAX_DNS_LABEL_LEN {
            return Err("each DNS label must be between 1 and 63 bytes");
        }
        if label.starts_with('-') || label.ends_with('-') {
            return Err("DNS labels must not start or end with a hyphen");
        }
        if !label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err("DNS labels must contain only ASCII letters, digits, or hyphens");
        }
        last_label = label;
    }

    if last_label.len() < MIN_DNS_TLD_LEN || last_label.bytes().all(|b| b.is_ascii_digit()) {
        return Err("top-level domain must be at least 2 characters and not all numeric");
    }

    Ok(())
}

const fn oriented_dimensions(
    width_um: i64,
    height_um: i64,
    orientation: Orientation,
) -> (i64, i64) {
    match orientation {
        Orientation::Deg0 | Orientation::Deg180 => (width_um, height_um),
        Orientation::Deg90 | Orientation::Deg270 => (height_um, width_um),
    }
}

pub(crate) fn validate_document(
    doc: &LabelDocument,
    profile: ValidationProfile,
) -> ValidationReport {
    let mut validator = Validator {
        diagnostics: Vec::new(),
        canvas_bounds: None,
        effective_inco_floor_um: INCO_STANDARD_MIN_FONT_UM,
    };

    validator.validate_canvas(&doc.canvas, profile);

    if !doc.fragments.is_empty() {
        validator.push_warning(
            ValidationCode::UnresolvedFragments,
            None,
            "fragments".to_owned(),
            format!(
                "{} unresolved Master Fragment inclusion(s) were not inspected; call validate_with_fragments() to validate resolved fragment layers",
                doc.fragments.len()
            ),
        );
    }

    let mut seen_layer_ids = BTreeSet::new();
    for (idx, layer) in doc.layers.iter().enumerate() {
        let id = layer.layer_id();
        let layer_path = if id.is_empty() {
            validator.push_error(
                ValidationCode::EmptyLayerId,
                None,
                format!("layers[{idx}]"),
                "layer_id must not be empty".to_owned(),
            );
            format!("layers[{idx}]")
        } else {
            let path = format!("layers.{id}");
            if !seen_layer_ids.insert(id.to_owned()) {
                validator.push_error(
                    ValidationCode::DuplicateLayerId,
                    Some(id),
                    path.clone(),
                    format!("duplicate layer_id {id:?}"),
                );
            }
            path
        };

        let layer_id_opt = (!id.is_empty()).then_some(id);
        match layer {
            Layer::RichText(rt) => validator.validate_rich_text(rt, layer_id_opt, &layer_path),
            Layer::Barcode1d(bc) => validator.validate_barcode_1d(bc, layer_id_opt, &layer_path),
            Layer::Barcode2d(bc) => validator.validate_barcode_2d(bc, layer_id_opt, &layer_path),
            Layer::ShapeBox(sb) => validator.validate_shape_box(sb, layer_id_opt, &layer_path),
            Layer::Line(line) => validator.validate_line(line, layer_id_opt, &layer_path),
            Layer::MonochromeGraphic(gfx) => {
                validator.validate_graphic(gfx, layer_id_opt, &layer_path);
            }
            Layer::DynamicTable(tbl) => {
                validator.validate_dynamic_table(tbl, layer_id_opt, &layer_path);
            }
            Layer::Polygon(poly) => validator.validate_polygon(poly, layer_id_opt, &layer_path),
        }
    }

    ValidationReport {
        profile,
        diagnostics: validator.diagnostics,
    }
}
