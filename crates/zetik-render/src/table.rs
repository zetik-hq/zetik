//! Dynamic table layout, grid rasterization, and automatic multi-page pagination.

// Rust guideline compliant 2026-10-09

use serde_json::{Map, Value as JsonValue};
use zetik_expr::EvalContext;
use zetik_ir::{DynamicTableLayer, Orientation};

use crate::bitmap::Bitmap1Bit;
use crate::error::RenderError;
use crate::font::{EmbeddedFontFamily, FontWeight, LoadedFace};
use crate::geometry::{DotRect, rotate_rect};
use crate::profile::ThermalHeadProfile;
use crate::quantized::{QuantizedDynamicTable, QuantizedTableColumn};
use crate::text::render_single_line_into;

/// Fraction of row or header height (55%) allocated to cell typography.
///
/// Leaves balanced top and bottom breathing room inside grid borders so descenders
/// never collide with horizontal divider strokes.
const CELL_FONT_HEIGHT_NUM: i64 = 55;

/// Denominator for [`CELL_FONT_HEIGHT_NUM`] percentage math (`100`).
const CELL_FONT_HEIGHT_DEN: i64 = 100;

/// Minimum cell font size in micrometers (`800 µm`) when deriving table typography height.
const MIN_CELL_FONT_UM: i64 = 800;

/// Horizontal cell text inset in thermal dots (`2` dots minimum plus border stroke).
const CELL_PADDING_DOTS: i64 = 2;

/// Quantizes and paginates a [`DynamicTableLayer`] into one or more per-page table slices.
///
/// Repeats column headers and crisp grid borders on every generated page.
pub(crate) fn quantize_dynamic_table(
    layer: &DynamicTableLayer,
    ctx: &EvalContext,
    profile: ThermalHeadProfile,
    canvas_w: i64,
    canvas_h: i64,
    canvas_orientation: Orientation,
) -> Result<Vec<QuantizedDynamicTable>, RenderError> {
    validate_table_geometry(layer)?;

    let x = profile.um_to_dots_round(layer.x_um)?;
    let y = profile.um_to_dots_round(layer.y_um)?;
    let table_w = profile.um_to_dots_round(layer.width_um)?.max(1);
    let table_h = profile.um_to_dots_round(layer.height_um)?.max(1);
    let header_h = profile.um_to_dots_round(layer.header_height_um)?.max(1);
    let row_h = profile.um_to_dots_round(layer.row_height_um)?.max(1);
    let stroke_dots = profile.snap_stroke_dots(layer.stroke_um)?;

    let available_rows_h = table_h.saturating_sub(header_h);
    let rows_per_page_i64 = available_rows_h / row_h;
    if rows_per_page_i64 <= 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: layer.layer_id.clone(),
            reason: format!(
                "table height ({} um) cannot fit header ({} um) plus at least one data row ({} um)",
                layer.height_um, layer.header_height_um, layer.row_height_um
            ),
        });
    }
    let rows_per_page =
        usize::try_from(rows_per_page_i64).map_err(|_| RenderError::ArithmeticOverflow)?;

    let raw_rows = extract_table_rows(layer, ctx)?;

    let mut columns = Vec::with_capacity(layer.columns.len());
    for col in &layer.columns {
        columns.push(QuantizedTableColumn {
            header: col.header.clone(),
            width_dots: profile.um_to_dots_round(col.width_um)?.max(1),
            align: col.align,
        });
    }

    let header_font_um = (layer.header_height_um.saturating_mul(CELL_FONT_HEIGHT_NUM)
        / CELL_FONT_HEIGHT_DEN)
        .max(MIN_CELL_FONT_UM);
    let row_font_um = (layer.row_height_um.saturating_mul(CELL_FONT_HEIGHT_NUM)
        / CELL_FONT_HEIGHT_DEN)
        .max(MIN_CELL_FONT_UM);

    let header_face = LoadedFace::load(EmbeddedFontFamily::Inter, FontWeight::Bold)?;
    let row_face = LoadedFace::load(EmbeddedFontFamily::Inter, FontWeight::Regular)?;

    let page_chunks: Vec<Vec<Vec<String>>> = if raw_rows.is_empty() {
        vec![Vec::new()]
    } else {
        raw_rows
            .chunks(rows_per_page)
            .map(<[Vec<String>]>::to_vec)
            .collect()
    };

    let raw_rect = DotRect::new(x, y, table_w, table_h);
    let bounds = rotate_rect(raw_rect, canvas_w, canvas_h, canvas_orientation);
    let bmp_width = u32::try_from(table_w).map_err(|_| RenderError::ArithmeticOverflow)?;
    let bmp_height = u32::try_from(table_h).map_err(|_| RenderError::ArithmeticOverflow)?;

    let mut pages = Vec::with_capacity(page_chunks.len());
    for rows in page_chunks {
        let mut local_bmp = Bitmap1Bit::new(bmp_width, bmp_height)?;
        rasterize_table_page(
            &mut local_bmp,
            table_w,
            table_h,
            header_h,
            row_h,
            stroke_dots,
            &columns,
            &rows,
            header_font_um,
            row_font_um,
            profile,
            &header_face,
            &row_face,
        )?;
        let raster = local_bmp.rotated(canvas_orientation);
        pages.push(QuantizedDynamicTable {
            layer_id: layer.layer_id.clone(),
            bounds,
            stroke_dots,
            header_height_dots: header_h,
            row_height_dots: row_h,
            columns: columns.clone(),
            rows,
            raster,
        });
    }

    Ok(pages)
}

fn validate_table_geometry(layer: &DynamicTableLayer) -> Result<(), RenderError> {
    if layer.width_um <= 0 || layer.height_um <= 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: layer.layer_id.clone(),
            reason: format!(
                "width_um ({}) and height_um ({}) must be positive",
                layer.width_um, layer.height_um
            ),
        });
    }
    if layer.header_height_um <= 0 || layer.row_height_um <= 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: layer.layer_id.clone(),
            reason: format!(
                "header_height_um ({}) and row_height_um ({}) must be positive",
                layer.header_height_um, layer.row_height_um
            ),
        });
    }
    if layer.stroke_um < 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: layer.layer_id.clone(),
            reason: format!("stroke_um ({}) must be non-negative", layer.stroke_um),
        });
    }
    if layer.columns.is_empty() {
        return Err(RenderError::InvalidGeometry {
            layer_id: layer.layer_id.clone(),
            reason: "dynamic table must define at least one column".to_owned(),
        });
    }
    for col in &layer.columns {
        if col.width_um <= 0 {
            return Err(RenderError::InvalidGeometry {
                layer_id: layer.layer_id.clone(),
                reason: format!(
                    "column `{}` width_um ({}) must be positive",
                    col.field, col.width_um
                ),
            });
        }
    }
    Ok(())
}

fn extract_table_rows(
    layer: &DynamicTableLayer,
    ctx: &EvalContext,
) -> Result<Vec<Vec<String>>, RenderError> {
    let Some(val) = ctx.get_var(&layer.source_var) else {
        return Err(RenderError::InvalidTableData {
            layer_id: layer.layer_id.clone(),
            source_var: layer.source_var.clone(),
            reason: "variable not found in evaluation context".to_owned(),
        });
    };

    let raw_json = val.to_string();
    let objects: Vec<Map<String, JsonValue>> =
        serde_json::from_str(&raw_json).map_err(|err| RenderError::InvalidTableData {
            layer_id: layer.layer_id.clone(),
            source_var: layer.source_var.clone(),
            reason: format!("expected JSON array of row objects: {err}"),
        })?;

    let mut rows = Vec::with_capacity(objects.len());
    for obj in objects {
        let mut row = Vec::with_capacity(layer.columns.len());
        for col in &layer.columns {
            let cell = match obj.get(&col.field) {
                None | Some(JsonValue::Null) => String::new(),
                Some(JsonValue::String(s)) => s.clone(),
                Some(other) => other.to_string(),
            };
            row.push(cell);
        }
        rows.push(row);
    }
    Ok(rows)
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal table page rasterizer taking snapped grid metrics and preloaded faces"
)]
fn rasterize_table_page(
    bitmap: &mut Bitmap1Bit,
    table_w: i64,
    table_h: i64,
    header_h: i64,
    row_h: i64,
    stroke_dots: i64,
    columns: &[QuantizedTableColumn],
    rows: &[Vec<String>],
    header_font_um: i64,
    row_font_um: i64,
    profile: ThermalHeadProfile,
    header_face: &LoadedFace,
    row_face: &LoadedFace,
) -> Result<(), RenderError> {
    let row_count_i64 = i64::try_from(rows.len()).unwrap_or(0);
    let used_h = header_h
        .saturating_add(row_count_i64.saturating_mul(row_h))
        .min(table_h);

    // Draw crisp outer border and internal horizontal/vertical grid lines.
    if stroke_dots > 0 {
        bitmap.draw_shape_box(DotRect::new(0, 0, table_w, used_h), stroke_dots, 0, false);

        // Header separator line.
        if header_h < used_h {
            bitmap.fill_rect(DotRect::new(0, header_h, table_w, stroke_dots), true);
        }

        // Data row separator lines.
        for r in 1..row_count_i64 {
            let line_y = header_h.saturating_add(r.saturating_mul(row_h));
            if line_y < used_h {
                bitmap.fill_rect(DotRect::new(0, line_y, table_w, stroke_dots), true);
            }
        }

        // Vertical column separators.
        let mut col_x = 0i64;
        for (idx, col) in columns.iter().enumerate() {
            col_x = col_x.saturating_add(col.width_dots);
            if idx + 1 < columns.len() && col_x < table_w {
                bitmap.fill_rect(DotRect::new(col_x, 0, stroke_dots, used_h), true);
            }
        }
    }

    let pad = stroke_dots.saturating_add(CELL_PADDING_DOTS);

    // Render header labels.
    let mut col_x = 0i64;
    for col in columns {
        let cell_w = col.width_dots.min(table_w.saturating_sub(col_x));
        let inner = DotRect::new(
            col_x.saturating_add(pad),
            stroke_dots,
            cell_w.saturating_sub(pad.saturating_mul(2)).max(0),
            header_h
                .saturating_sub(stroke_dots.saturating_mul(2))
                .max(0),
        );
        render_single_line_into(
            bitmap,
            &col.header,
            inner,
            col.align,
            header_font_um,
            profile,
            header_face,
        )?;
        col_x = col_x.saturating_add(col.width_dots);
    }

    // Render data rows.
    for (r_idx, row) in rows.iter().enumerate() {
        let r_i64 = i64::try_from(r_idx).unwrap_or(0);
        let row_y = header_h.saturating_add(r_i64.saturating_mul(row_h));
        let mut cx = 0i64;
        for (col, cell_text) in columns.iter().zip(row.iter()) {
            let cell_w = col.width_dots.min(table_w.saturating_sub(cx));
            let inner = DotRect::new(
                cx.saturating_add(pad),
                row_y.saturating_add(stroke_dots),
                cell_w.saturating_sub(pad.saturating_mul(2)).max(0),
                row_h.saturating_sub(stroke_dots.saturating_mul(2)).max(0),
            );
            render_single_line_into(
                bitmap,
                cell_text,
                inner,
                col.align,
                row_font_um,
                profile,
                row_face,
            )?;
            cx = cx.saturating_add(col.width_dots);
        }
    }

    Ok(())
}
