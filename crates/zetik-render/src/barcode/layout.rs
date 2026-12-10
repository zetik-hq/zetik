//! Smart `floor`-to-`ceil` Dot-Snapping, Quiet Zone redistribution, and barcode rasterization.

// Rust guideline compliant 2026-10-09

use zetik_expr::{EvalContext, Expression};
use zetik_gs1::{DigitalLinkUri, EncodedGs1, Gs1Builder};
use zetik_ir::{
    Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology,
    Gs1Element as IrGs1Element, Orientation, TextAlign,
};

use crate::barcode::linear::{
    encode_code128_b, encode_code128_raw, encode_ean13, encode_gs1_128, encode_itf14,
};
use crate::barcode::matrix::{
    encode_datamatrix_raw, encode_gs1_datamatrix, encode_gs1_digital_link_qr, encode_qr_raw,
};
use crate::barcode::{LinearBarcodeSymbol, MatrixBarcodeSymbol, ModuleSnapResult};
use crate::bitmap::Bitmap1Bit;
use crate::error::RenderError;
use crate::font::{EmbeddedFontFamily, FontWeight, LoadedFace};
use crate::geometry::{DotRect, compose_orientations, oriented_dimensions, rotate_rect};
use crate::overlay::{OverlayBox, OverlayKind};
use crate::profile::{NM_PER_UM, ThermalHeadProfile};
use crate::quantized::{
    QuantizedBarcode1d, QuantizedBarcode2d, RenderDiagnostic, RenderDiagnosticCode,
    RenderDiagnosticSeverity,
};
use crate::text::render_single_line_into;

/// Default GS1 Digital Link resolver domain when `digital_link_domain` is omitted.
const DEFAULT_DIGITAL_LINK_DOMAIN: &str = "https://id.gs1.org";

/// Nominal HRI text band height in micrometers (`2.5 mm`, matching standard OCR-B HRI).
const NOMINAL_HRI_HEIGHT_UM: i64 = 2_500;

/// Minimum HRI text band height in thermal dots when `show_human_readable` is enabled.
const MIN_HRI_HEIGHT_DOTS: i64 = 8;

/// Minimum OCR-B font height in micrometers when scaling long HRI strings to fit `hri_bounds`.
const MIN_HRI_FONT_UM: i64 = 500;

/// Computes smart `floor`-to-`ceil` Dot-Snapping for a barcode module width.
///
/// Computes `dots = floor(target_module_um * 1000 / dot_pitch_nm)` and promotes to
/// `dots + 1` whenever `dots * dot_pitch_nm < min_target_module_um * 1000`.
///
/// # Errors
/// Returns [`RenderError::InvalidGeometry`] when `target_module_um <= 0`,
/// [`RenderError::ModuleBelowNormativeFloor`] when `target_module_um < min_target_module_um`,
/// or [`RenderError::ArithmeticOverflow`] on integer overflow.
pub fn snap_barcode_module_dots(
    layer_id: &str,
    symbology: &'static str,
    target_module_um: i64,
    min_target_module_um: i64,
    profile: ThermalHeadProfile,
) -> Result<ModuleSnapResult, RenderError> {
    if target_module_um <= 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: layer_id.to_owned(),
            reason: format!("target_module_um ({target_module_um}) must be positive"),
        });
    }

    let floor_dots = profile.um_to_dots_floor(target_module_um)?;
    let floor_nm = profile.dots_to_nm(floor_dots)?;
    if target_module_um < min_target_module_um {
        return Err(RenderError::ModuleBelowNormativeFloor {
            layer_id: layer_id.to_owned(),
            symbology,
            requested_um: target_module_um,
            min_um: min_target_module_um,
            snapped_nm: floor_nm,
        });
    }

    let min_nm = min_target_module_um
        .checked_mul(NM_PER_UM)
        .ok_or(RenderError::ArithmeticOverflow)?;

    if floor_dots == 0 || floor_nm < min_nm {
        let promoted_dots = floor_dots
            .checked_add(1)
            .ok_or(RenderError::ArithmeticOverflow)?;
        let physical_nm = profile.dots_to_nm(promoted_dots)?;
        Ok(ModuleSnapResult {
            module_dots: promoted_dots,
            floor_dots,
            promoted_to_ceil: true,
            physical_nm,
        })
    } else {
        Ok(ModuleSnapResult {
            module_dots: floor_dots,
            floor_dots,
            promoted_to_ceil: false,
            physical_nm: floor_nm,
        })
    }
}

/// Quantizes a [`Barcode1dLayer`] into a [`QuantizedBarcode1d`], overlays, and optional diagnostic.
fn encode_barcode_1d_layer(
    layer: &Barcode1dLayer,
    ctx: &EvalContext,
) -> Result<(LinearBarcodeSymbol, Option<EncodedGs1>), RenderError> {
    let symbology_name = layer.symbology.as_str();
    match layer.symbology {
        Barcode1dSymbology::Gs1128 => {
            let encoded =
                build_encoded_gs1(&layer.layer_id, symbology_name, &layer.gs1_elements, ctx)?;
            let sym = encode_gs1_128(&layer.layer_id, &encoded)?;
            Ok((sym, Some(encoded)))
        }
        Barcode1dSymbology::Code128Raw => {
            let raw = eval_required_data_expr(
                &layer.layer_id,
                symbology_name,
                layer.data_expr.as_deref(),
                ctx,
            )?;
            Ok((encode_code128_raw(&layer.layer_id, &raw)?, None))
        }
        Barcode1dSymbology::Code128B => {
            let raw = eval_required_data_expr(
                &layer.layer_id,
                symbology_name,
                layer.data_expr.as_deref(),
                ctx,
            )?;
            Ok((encode_code128_b(&layer.layer_id, &raw)?, None))
        }
        Barcode1dSymbology::Itf14 => {
            let raw = eval_required_data_expr(
                &layer.layer_id,
                symbology_name,
                layer.data_expr.as_deref(),
                ctx,
            )?;
            Ok((encode_itf14(&layer.layer_id, &raw)?, None))
        }
        Barcode1dSymbology::Ean13 => {
            let raw = eval_required_data_expr(
                &layer.layer_id,
                symbology_name,
                layer.data_expr.as_deref(),
                ctx,
            )?;
            Ok((encode_ean13(&layer.layer_id, &raw)?, None))
        }
    }
}

fn reserve_1d_hri_band(
    layer: &Barcode1dLayer,
    profile: ThermalHeadProfile,
    module_dots: i64,
    required_w: i64,
    local_w: i64,
    local_h: i64,
) -> Result<(i64, Option<(i64, i64)>), RenderError> {
    if !layer.show_human_readable {
        return Ok((local_h, None));
    }
    let gap = module_dots.max(1);
    let nominal_hri = profile
        .um_to_dots_round(NOMINAL_HRI_HEIGHT_UM)?
        .max(MIN_HRI_HEIGHT_DOTS);
    let hri_h = nominal_hri.min((local_h / 3).max(1));
    let required_h = gap.saturating_add(hri_h).saturating_add(1);
    if required_h > local_h {
        return Err(RenderError::BarcodeOverflow {
            layer_id: layer.layer_id.clone(),
            symbology: layer.symbology.as_str(),
            required_width_dots: required_w,
            available_width_dots: local_w,
            required_height_dots: required_h,
            available_height_dots: local_h,
            reason: "insufficient height for bars and Human Readable Interpretation".to_owned(),
        });
    }
    let bars_h = local_h - hri_h - gap;
    Ok((bars_h, Some((bars_h + gap, hri_h))))
}

/// Quantizes a [`Barcode1dLayer`] into a [`QuantizedBarcode1d`], overlays, and optional diagnostic.
#[expect(
    clippy::too_many_arguments,
    reason = "internal pipeline stage passes canvas geometry, profile, and context explicitly"
)]
pub(crate) fn quantize_barcode_1d(
    layer: &Barcode1dLayer,
    ctx: &EvalContext,
    profile: ThermalHeadProfile,
    canvas_w: i64,
    canvas_h: i64,
    canvas_orientation: Orientation,
    overlays: &mut Vec<OverlayBox>,
    diagnostics: &mut Vec<RenderDiagnostic>,
) -> Result<QuantizedBarcode1d, RenderError> {
    validate_layer_box(
        &layer.layer_id,
        layer.width_um,
        layer.height_um,
        layer.quiet_zone_modules,
        layer.symbology.min_quiet_zone_modules(),
    )?;

    let symbology_name = layer.symbology.as_str();
    let snap = snap_barcode_module_dots(
        &layer.layer_id,
        symbology_name,
        layer.target_module_um,
        layer.symbology.min_target_module_um(),
        profile,
    )?;
    let (symbol, gs1) = encode_barcode_1d_layer(layer, ctx)?;

    let frame = LayerFrame::from_um(
        profile,
        layer.x_um,
        layer.y_um,
        layer.width_um,
        layer.height_um,
        layer.rotation,
        canvas_w,
        canvas_h,
        canvas_orientation,
    )?;
    let (local_w, local_h) = (frame.local_w, frame.local_h);

    let module_count =
        i64::try_from(symbol.modules.len()).map_err(|_| RenderError::ArithmeticOverflow)?;
    let symbol_w = module_count
        .checked_mul(snap.module_dots)
        .ok_or(RenderError::ArithmeticOverflow)?;
    let min_qz_dots = i64::from(layer.quiet_zone_modules)
        .checked_mul(snap.module_dots)
        .ok_or(RenderError::ArithmeticOverflow)?;
    let required_w = min_qz_dots
        .checked_mul(2)
        .and_then(|qz| qz.checked_add(symbol_w))
        .ok_or(RenderError::ArithmeticOverflow)?;

    let (bar_h, local_hri_rect) = reserve_1d_hri_band(
        layer,
        profile,
        snap.module_dots,
        required_w,
        local_w,
        local_h,
    )?;

    if required_w > local_w {
        return Err(overflow_error_1d(
            layer,
            snap,
            module_count,
            required_w,
            local_w,
            local_h,
        ));
    }
    if snap.promoted_to_ceil {
        diagnostics.push(promotion_diagnostic(
            &layer.layer_id,
            symbology_name,
            layer.symbology.min_target_module_um(),
            snap,
            profile,
        ));
    }

    let (quiet_zone_left_dots, quiet_zone_right_dots) =
        distribute_quiet_zone_slack(min_qz_dots, local_w - required_w);
    let bounds = frame.map_rect(DotRect::new(0, 0, local_w, local_h));
    let symbol_bounds = frame.map_rect(DotRect::new(quiet_zone_left_dots, 0, symbol_w, bar_h));
    let hri_bounds = local_hri_rect.map(|(hri_y, hri_h)| {
        frame.map_rect(DotRect::new(quiet_zone_left_dots, hri_y, symbol_w, hri_h))
    });

    push_barcode_overlays(
        overlays,
        &layer.layer_id,
        symbology_name,
        bounds,
        symbol_bounds,
    );

    Ok(QuantizedBarcode1d {
        layer_id: layer.layer_id.clone(),
        symbology: layer.symbology,
        bounds,
        symbol_bounds,
        hri_bounds,
        rotation: compose_orientations(layer.rotation, canvas_orientation),
        module_dots: snap.module_dots,
        promoted_to_ceil: snap.promoted_to_ceil,
        quiet_zone_left_dots,
        quiet_zone_right_dots,
        show_human_readable: layer.show_human_readable,
        hri: symbol.hri,
        payload: symbol.payload,
        gs1,
        modules: symbol.modules,
    })
}

fn encode_barcode_2d_layer(
    layer: &Barcode2dLayer,
    ctx: &EvalContext,
) -> Result<(MatrixBarcodeSymbol, Option<String>, Option<EncodedGs1>), RenderError> {
    let symbology_name = layer.symbology.as_str();
    match layer.symbology {
        Barcode2dSymbology::Gs1DataMatrix => {
            let encoded =
                build_encoded_gs1(&layer.layer_id, symbology_name, &layer.gs1_elements, ctx)?;
            let sym = encode_gs1_datamatrix(&layer.layer_id, &encoded)?;
            let hri_str = encoded.hri().to_owned();
            Ok((sym, Some(hri_str), Some(encoded)))
        }
        Barcode2dSymbology::Gs1DigitalLinkQr => {
            let uri = build_digital_link_uri(layer, ctx)?;
            let sym = encode_gs1_digital_link_qr(&layer.layer_id, &uri)?;
            Ok((sym, Some(uri.as_str().to_owned()), None))
        }
        Barcode2dSymbology::QrRaw => {
            let raw = eval_required_data_expr(
                &layer.layer_id,
                symbology_name,
                layer.data_expr.as_deref(),
                ctx,
            )?;
            Ok((encode_qr_raw(&layer.layer_id, &raw)?, None, None))
        }
        Barcode2dSymbology::DataMatrixRaw => {
            let raw = eval_required_data_expr(
                &layer.layer_id,
                symbology_name,
                layer.data_expr.as_deref(),
                ctx,
            )?;
            Ok((encode_datamatrix_raw(&layer.layer_id, &raw)?, None, None))
        }
    }
}

/// Quantizes a [`Barcode2dLayer`] into a [`QuantizedBarcode2d`], overlays, and optional diagnostic.
#[expect(
    clippy::too_many_arguments,
    reason = "internal pipeline stage passes canvas geometry, profile, and context explicitly"
)]
pub(crate) fn quantize_barcode_2d(
    layer: &Barcode2dLayer,
    ctx: &EvalContext,
    profile: ThermalHeadProfile,
    canvas_w: i64,
    canvas_h: i64,
    canvas_orientation: Orientation,
    overlays: &mut Vec<OverlayBox>,
    diagnostics: &mut Vec<RenderDiagnostic>,
) -> Result<QuantizedBarcode2d, RenderError> {
    validate_layer_box(
        &layer.layer_id,
        layer.width_um,
        layer.height_um,
        layer.quiet_zone_modules,
        layer.symbology.min_quiet_zone_modules(),
    )?;

    let symbology_name = layer.symbology.as_str();
    let snap = snap_barcode_module_dots(
        &layer.layer_id,
        symbology_name,
        layer.target_module_um,
        layer.symbology.min_target_module_um(),
        profile,
    )?;
    let (symbol, hri, gs1) = encode_barcode_2d_layer(layer, ctx)?;

    let frame = LayerFrame::from_um(
        profile,
        layer.x_um,
        layer.y_um,
        layer.width_um,
        layer.height_um,
        layer.rotation,
        canvas_w,
        canvas_h,
        canvas_orientation,
    )?;
    let (local_w, local_h) = (frame.local_w, frame.local_h);

    let symbol_w = i64::from(symbol.cols)
        .checked_mul(snap.module_dots)
        .ok_or(RenderError::ArithmeticOverflow)?;
    let symbol_h = i64::from(symbol.rows)
        .checked_mul(snap.module_dots)
        .ok_or(RenderError::ArithmeticOverflow)?;
    let min_qz_dots = i64::from(layer.quiet_zone_modules)
        .checked_mul(snap.module_dots)
        .ok_or(RenderError::ArithmeticOverflow)?;
    let required_w = min_qz_dots
        .checked_mul(2)
        .and_then(|qz| qz.checked_add(symbol_w))
        .ok_or(RenderError::ArithmeticOverflow)?;
    let required_h = min_qz_dots
        .checked_mul(2)
        .and_then(|qz| qz.checked_add(symbol_h))
        .ok_or(RenderError::ArithmeticOverflow)?;

    if required_w > local_w || required_h > local_h {
        return Err(overflow_error_2d(
            layer, snap, &symbol, required_w, required_h, local_w, local_h,
        ));
    }
    if snap.promoted_to_ceil {
        diagnostics.push(promotion_diagnostic(
            &layer.layer_id,
            symbology_name,
            layer.symbology.min_target_module_um(),
            snap,
            profile,
        ));
    }

    let (quiet_zone_left_dots, quiet_zone_right_dots) =
        distribute_quiet_zone_slack(min_qz_dots, local_w - required_w);
    let (quiet_zone_top_dots, quiet_zone_bottom_dots) =
        distribute_quiet_zone_slack(min_qz_dots, local_h - required_h);
    let bounds = frame.map_rect(DotRect::new(0, 0, local_w, local_h));
    let symbol_bounds = frame.map_rect(DotRect::new(
        quiet_zone_left_dots,
        quiet_zone_top_dots,
        symbol_w,
        symbol_h,
    ));

    push_barcode_overlays(
        overlays,
        &layer.layer_id,
        symbology_name,
        bounds,
        symbol_bounds,
    );

    Ok(QuantizedBarcode2d {
        layer_id: layer.layer_id.clone(),
        symbology: layer.symbology,
        bounds,
        symbol_bounds,
        rotation: compose_orientations(layer.rotation, canvas_orientation),
        module_dots: snap.module_dots,
        promoted_to_ceil: snap.promoted_to_ceil,
        quiet_zone_left_dots,
        quiet_zone_right_dots,
        quiet_zone_top_dots,
        quiet_zone_bottom_dots,
        payload: symbol.payload,
        hri,
        gs1,
        cols: symbol.cols,
        rows: symbol.rows,
        modules: symbol.modules,
    })
}

/// Rasterizes a [`QuantizedBarcode1d`] into `bitmap` across all four orthogonal rotations,
/// including centered OCR-B Human Readable Interpretation when enabled.
pub(crate) fn rasterize_barcode_1d(
    bitmap: &mut Bitmap1Bit,
    barcode: &QuantizedBarcode1d,
    profile: ThermalHeadProfile,
) -> Result<(), RenderError> {
    let (local_w, local_h) = oriented_dimensions(
        barcode.symbol_bounds.width,
        barcode.symbol_bounds.height,
        barcode.rotation,
    );
    if local_w <= 0 || local_h <= 0 || barcode.module_dots <= 0 {
        return Ok(());
    }

    let mut idx = 0usize;
    let total = barcode.modules.len();
    while idx < total {
        if !barcode.modules[idx] {
            idx += 1;
            continue;
        }
        // Coalesce contiguous heated bar modules into a single rectangle fill.
        let run_start = idx;
        while idx < total && barcode.modules[idx] {
            idx += 1;
        }
        let Ok(x_mod) = i64::try_from(run_start) else {
            break;
        };
        let Ok(w_mod) = i64::try_from(idx - run_start) else {
            break;
        };
        let local_bar = DotRect::new(
            x_mod.saturating_mul(barcode.module_dots),
            0,
            w_mod.saturating_mul(barcode.module_dots),
            local_h,
        );
        let rotated = rotate_rect(local_bar, local_w, local_h, barcode.rotation);
        bitmap.fill_rect(
            DotRect::new(
                barcode.symbol_bounds.x.saturating_add(rotated.x),
                barcode.symbol_bounds.y.saturating_add(rotated.y),
                rotated.width,
                rotated.height,
            ),
            true,
        );
    }

    if barcode.show_human_readable
        && !barcode.hri.is_empty()
        && let Some(hri_rect) = barcode.hri_bounds
    {
        rasterize_barcode_1d_hri(bitmap, barcode, hri_rect, profile)?;
    }

    Ok(())
}

fn rasterize_barcode_1d_hri(
    bitmap: &mut Bitmap1Bit,
    barcode: &QuantizedBarcode1d,
    hri_rect: DotRect,
    profile: ThermalHeadProfile,
) -> Result<(), RenderError> {
    let (hri_local_w, hri_local_h) =
        oriented_dimensions(hri_rect.width, hri_rect.height, barcode.rotation);
    if hri_local_w <= 0 || hri_local_h <= 0 {
        return Ok(());
    }

    let bmp_w = u32::try_from(hri_local_w).map_err(|_| RenderError::ArithmeticOverflow)?;
    let bmp_h = u32::try_from(hri_local_h).map_err(|_| RenderError::ArithmeticOverflow)?;
    let mut hri_bmp = Bitmap1Bit::new(bmp_w, bmp_h)?;
    let face = LoadedFace::load(EmbeddedFontFamily::OcrB, FontWeight::Regular)?;

    let max_font_um = (profile.dots_to_nm(hri_local_h)? / NM_PER_UM)
        .clamp(MIN_HRI_FONT_UM, NOMINAL_HRI_HEIGHT_UM);
    let mut text_w = 0i64;
    for ch in barcode.hri.chars() {
        text_w = text_w.saturating_add(face.char_advance_dots(ch, max_font_um, profile));
    }
    let font_size_um = if text_w > hri_local_w && text_w > 0 {
        max_font_um
            .saturating_mul(hri_local_w)
            .checked_div(text_w)
            .unwrap_or(MIN_HRI_FONT_UM)
            .max(MIN_HRI_FONT_UM)
    } else {
        max_font_um
    };

    render_single_line_into(
        &mut hri_bmp,
        &barcode.hri,
        DotRect::new(0, 0, hri_local_w, hri_local_h),
        TextAlign::Center,
        font_size_um,
        profile,
        &face,
    )?;
    let rotated_hri = hri_bmp.rotated(barcode.rotation);
    bitmap.blit(&rotated_hri, hri_rect.x, hri_rect.y);
    Ok(())
}

/// Rasterizes a [`QuantizedBarcode2d`] into `bitmap` across all four orthogonal rotations.
pub(crate) fn rasterize_barcode_2d(bitmap: &mut Bitmap1Bit, barcode: &QuantizedBarcode2d) {
    let (local_w, local_h) = oriented_dimensions(
        barcode.symbol_bounds.width,
        barcode.symbol_bounds.height,
        barcode.rotation,
    );
    if local_w <= 0 || local_h <= 0 || barcode.module_dots <= 0 {
        return;
    }

    let cols = usize::try_from(barcode.cols).unwrap_or(0);
    let rows = usize::try_from(barcode.rows).unwrap_or(0);
    for row in 0..rows {
        let row_offset = row.saturating_mul(cols);
        for col in 0..cols {
            let Some(&is_black) = barcode.modules.get(row_offset + col) else {
                continue;
            };
            if !is_black {
                continue;
            }
            let Ok(col_i64) = i64::try_from(col) else {
                continue;
            };
            let Ok(row_i64) = i64::try_from(row) else {
                continue;
            };
            let local_cell = DotRect::new(
                col_i64.saturating_mul(barcode.module_dots),
                row_i64.saturating_mul(barcode.module_dots),
                barcode.module_dots,
                barcode.module_dots,
            );
            let rotated = rotate_rect(local_cell, local_w, local_h, barcode.rotation);
            bitmap.fill_rect(
                DotRect::new(
                    barcode.symbol_bounds.x.saturating_add(rotated.x),
                    barcode.symbol_bounds.y.saturating_add(rotated.y),
                    rotated.width,
                    rotated.height,
                ),
                true,
            );
        }
    }
}

fn validate_layer_box(
    layer_id: &str,
    width_um: i64,
    height_um: i64,
    quiet_zone_modules: u32,
    min_quiet_zone_modules: u32,
) -> Result<(), RenderError> {
    if width_um <= 0 || height_um <= 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: layer_id.to_owned(),
            reason: format!("width_um ({width_um}) and height_um ({height_um}) must be positive"),
        });
    }
    if quiet_zone_modules < min_quiet_zone_modules {
        return Err(RenderError::InvalidGeometry {
            layer_id: layer_id.to_owned(),
            reason: format!(
                "quiet_zone_modules ({quiet_zone_modules}) is below normative minimum ({min_quiet_zone_modules})"
            ),
        });
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct LayerFrame {
    local_w: i64,
    local_h: i64,
    layer_x: i64,
    layer_y: i64,
    layer_rotation: Orientation,
    canvas_w: i64,
    canvas_h: i64,
    canvas_orientation: Orientation,
}

impl LayerFrame {
    #[expect(
        clippy::too_many_arguments,
        reason = "constructs coordinate transform from layer micrometer bounds and canvas orientation"
    )]
    fn from_um(
        profile: ThermalHeadProfile,
        x_um: i64,
        y_um: i64,
        width_um: i64,
        height_um: i64,
        layer_rotation: Orientation,
        canvas_w: i64,
        canvas_h: i64,
        canvas_orientation: Orientation,
    ) -> Result<Self, RenderError> {
        let layer_x = profile.um_to_dots_round(x_um)?;
        let layer_y = profile.um_to_dots_round(y_um)?;
        let layer_w = profile.um_to_dots_round(width_um)?.max(1);
        let layer_h = profile.um_to_dots_round(height_um)?.max(1);
        let (local_w, local_h) = oriented_dimensions(layer_w, layer_h, layer_rotation);
        Ok(Self {
            local_w,
            local_h,
            layer_x,
            layer_y,
            layer_rotation,
            canvas_w,
            canvas_h,
            canvas_orientation,
        })
    }

    fn map_rect(self, local_rect: DotRect) -> DotRect {
        let in_layer = rotate_rect(local_rect, self.local_w, self.local_h, self.layer_rotation);
        let pre_canvas = DotRect::new(
            self.layer_x.saturating_add(in_layer.x),
            self.layer_y.saturating_add(in_layer.y),
            in_layer.width,
            in_layer.height,
        );
        rotate_rect(
            pre_canvas,
            self.canvas_w,
            self.canvas_h,
            self.canvas_orientation,
        )
    }
}

const fn distribute_quiet_zone_slack(min_qz_dots: i64, slack: i64) -> (i64, i64) {
    let extra_start = slack / 2;
    let extra_end = slack - extra_start;
    (min_qz_dots + extra_start, min_qz_dots + extra_end)
}

fn push_barcode_overlays(
    overlays: &mut Vec<OverlayBox>,
    layer_id: &str,
    symbology_name: &str,
    bounds: DotRect,
    symbol_bounds: DotRect,
) {
    overlays.push(OverlayBox {
        layer_id: layer_id.to_owned(),
        kind: OverlayKind::QuietZone,
        bounds,
        label: Some(format!("{symbology_name} quiet_zone")),
    });
    overlays.push(OverlayBox {
        layer_id: layer_id.to_owned(),
        kind: OverlayKind::BarcodeSymbol,
        bounds: symbol_bounds,
        label: Some(symbology_name.to_owned()),
    });
}

fn overflow_error_1d(
    layer: &Barcode1dLayer,
    snap: ModuleSnapResult,
    module_count: i64,
    required_w: i64,
    local_w: i64,
    local_h: i64,
) -> RenderError {
    let reason = if snap.promoted_to_ceil {
        format!(
            "promoted module width ({} dots = {} nm) plus {}X Quiet Zones overflows layer width",
            snap.module_dots, snap.physical_nm, layer.quiet_zone_modules
        )
    } else {
        format!(
            "symbol ({} modules at {} dots) plus {}X Quiet Zones overflows layer width",
            module_count, snap.module_dots, layer.quiet_zone_modules
        )
    };
    RenderError::BarcodeOverflow {
        layer_id: layer.layer_id.clone(),
        symbology: layer.symbology.as_str(),
        required_width_dots: required_w,
        available_width_dots: local_w,
        required_height_dots: 1,
        available_height_dots: local_h,
        reason,
    }
}

fn overflow_error_2d(
    layer: &Barcode2dLayer,
    snap: ModuleSnapResult,
    symbol: &MatrixBarcodeSymbol,
    required_w: i64,
    required_h: i64,
    local_w: i64,
    local_h: i64,
) -> RenderError {
    let reason = if snap.promoted_to_ceil {
        format!(
            "promoted cell size ({} dots = {} nm) plus {}X Quiet Zones overflows layer bounds",
            snap.module_dots, snap.physical_nm, layer.quiet_zone_modules
        )
    } else {
        format!(
            "matrix ({}x{} at {} dots) plus {}X Quiet Zones overflows layer bounds",
            symbol.cols, symbol.rows, snap.module_dots, layer.quiet_zone_modules
        )
    };
    RenderError::BarcodeOverflow {
        layer_id: layer.layer_id.clone(),
        symbology: layer.symbology.as_str(),
        required_width_dots: required_w,
        available_width_dots: local_w,
        required_height_dots: required_h,
        available_height_dots: local_h,
        reason,
    }
}

fn eval_expr_to_string(
    expr_src: &str,
    ctx: &EvalContext,
    context_name: &str,
) -> Result<String, RenderError> {
    let expr = Expression::parse(expr_src).map_err(|err| RenderError::ExpressionEvaluation {
        context: context_name.to_owned(),
        message: err.to_string(),
    })?;
    let val = expr
        .eval(ctx)
        .map_err(|err| RenderError::ExpressionEvaluation {
            context: context_name.to_owned(),
            message: err.to_string(),
        })?;
    Ok(val.to_string())
}

fn eval_required_data_expr(
    layer_id: &str,
    symbology: &'static str,
    data_expr: Option<&str>,
    ctx: &EvalContext,
) -> Result<String, RenderError> {
    let expr_src = data_expr.ok_or_else(|| RenderError::BarcodeEncoding {
        layer_id: layer_id.to_owned(),
        symbology,
        reason: "missing required `data_expr` for barcode layer".to_owned(),
    })?;
    eval_expr_to_string(expr_src, ctx, &format!("{layer_id}.data_expr"))
}

fn build_encoded_gs1(
    layer_id: &str,
    symbology: &'static str,
    elements: &[IrGs1Element],
    ctx: &EvalContext,
) -> Result<EncodedGs1, RenderError> {
    if elements.is_empty() {
        return Err(RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology,
            reason: "GS1 barcode requires at least one `gs1_elements` entry".to_owned(),
        });
    }
    let mut builder = Gs1Builder::new();
    for (idx, elem) in elements.iter().enumerate() {
        let val = eval_expr_to_string(
            &elem.expr,
            ctx,
            &format!("{layer_id}.gs1_elements[{idx}](AI {})", elem.ai),
        )?;
        builder = builder.ai(elem.ai.clone(), val);
    }
    builder.build().map_err(|err| RenderError::BarcodeEncoding {
        layer_id: layer_id.to_owned(),
        symbology,
        reason: err.to_string(),
    })
}

fn build_digital_link_uri(
    layer: &Barcode2dLayer,
    ctx: &EvalContext,
) -> Result<DigitalLinkUri, RenderError> {
    if !layer.gs1_elements.is_empty() {
        let domain = layer
            .digital_link_domain
            .as_deref()
            .unwrap_or(DEFAULT_DIGITAL_LINK_DOMAIN);
        let mut builder = DigitalLinkUri::builder(domain);
        for (idx, elem) in layer.gs1_elements.iter().enumerate() {
            let val = eval_expr_to_string(
                &elem.expr,
                ctx,
                &format!("{}.gs1_elements[{idx}](AI {})", layer.layer_id, elem.ai),
            )?;
            builder = builder.element(elem.ai.clone(), val);
        }
        builder.build().map_err(|err| RenderError::BarcodeEncoding {
            layer_id: layer.layer_id.clone(),
            symbology: "gs1_digital_link_qr",
            reason: err.to_string(),
        })
    } else if let Some(expr_src) = layer.data_expr.as_deref() {
        let raw_uri = eval_expr_to_string(expr_src, ctx, &format!("{}.data_expr", layer.layer_id))?;
        DigitalLinkUri::parse(&raw_uri).map_err(|err| RenderError::BarcodeEncoding {
            layer_id: layer.layer_id.clone(),
            symbology: "gs1_digital_link_qr",
            reason: err.to_string(),
        })
    } else {
        Err(RenderError::BarcodeEncoding {
            layer_id: layer.layer_id.clone(),
            symbology: "gs1_digital_link_qr",
            reason: "GS1 Digital Link QR requires `gs1_elements` or `data_expr`".to_owned(),
        })
    }
}

fn promotion_diagnostic(
    layer_id: &str,
    symbology: &'static str,
    min_um: i64,
    snap: ModuleSnapResult,
    profile: ThermalHeadProfile,
) -> RenderDiagnostic {
    let floor_nm = snap.floor_dots.saturating_mul(profile.dot_pitch_nm());
    RenderDiagnostic {
        layer_id: layer_id.to_owned(),
        severity: RenderDiagnosticSeverity::Info,
        code: RenderDiagnosticCode::ModulePromotedToCeil,
        message: format!(
            "{symbology} module promoted from {} dots ({floor_nm} nm) to {} dots ({} nm) at {} dpi to preserve normative {min_um} um floor",
            snap.floor_dots,
            snap.module_dots,
            snap.physical_nm,
            profile.dpi()
        ),
    }
}
