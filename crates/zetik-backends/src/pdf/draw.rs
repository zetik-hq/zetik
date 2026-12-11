//! Vector PDF drawing operators for shapes, lines, 1D/2D barcodes, text, tables, and graphics.

// Rust guideline compliant 2026-10-09

use pdf_writer::types::{LineCapStyle, LineJoinStyle};
use pdf_writer::{Content, Name};
use zetik_ir::{InkChannel, Orientation, TextAlign};
use zetik_render::{
    Bitmap1Bit, DotRect, EmbeddedFontFamily, FontWeight, QuantizedBarcode1d, QuantizedBarcode2d,
    QuantizedDynamicTable, QuantizedLabel, QuantizedLayer, QuantizedLine,
    QuantizedMonochromeGraphic, QuantizedPolygon, QuantizedShapeBox, oriented_dimensions,
    rotate_rect,
};

use crate::pdf::dots_to_pt;
use crate::pdf::glyphs::{apply_box_rotation, draw_rich_text, draw_single_line_text};

/// Cubic Bézier control-point factor approximating a 90-degree circular arc (`4/3 * (sqrt(2) - 1)`).
const BEZIER_ARC_KAPPA: f32 = 0.552_284_8;

/// Fraction of table row or header height allocated to cell typography (`55%`).
const TABLE_CELL_FONT_RATIO: f32 = 0.55;

/// Horizontal cell text padding in PDF points (`1.5 pt`).
const TABLE_CELL_PADDING_PT: f32 = 1.5;

/// Minimum table cell font size in PDF points (`2.25 pt`, ~`800 um`).
const MIN_TABLE_FONT_PT: f32 = 2.25;

/// `DeviceRGB` components of the spot-red ink, `#D62828` (`214 / 255`, `40 / 255`, `40 / 255`).
const SPOT_RED_RGB: [f32; 3] = [0.839, 0.157, 0.157];

/// Returns the `DeviceRGB` components that render `channel`.
pub(crate) const fn ink_rgb(channel: InkChannel) -> [f32; 3] {
    match channel {
        InkChannel::SpotRed => SPOT_RED_RGB,
        InkChannel::Black => [0.0, 0.0, 0.0],
    }
}

/// Sets the fill color to the ink of `channel`.
pub(crate) fn set_ink_fill(content: &mut Content, channel: InkChannel) {
    let [r, g, b] = ink_rgb(channel);
    content.set_fill_rgb(r, g, b);
}

/// Sets the stroke color to the ink of `channel`.
fn set_ink_stroke(content: &mut Content, channel: InkChannel) {
    let [r, g, b] = ink_rgb(channel);
    content.set_stroke_rgb(r, g, b);
}

/// Collected 1-bit monochrome image waiting to be embedded as a PDF `ImageMask` `XObject`.
pub(crate) struct PendingImageMask {
    /// Resource name inside `/Resources /XObject` (for example `"Im0"`).
    pub(crate) name: String,
    /// Packed MSB-first 1-bit monochrome bitmap (`1` = black ink, `0` = transparent).
    pub(crate) bitmap: Bitmap1Bit,
}

/// Coordinate converter mapping thermal dot coordinates into bottom-up PDF label space.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LabelCoords {
    dot_pitch_nm: i64,
    label_height_pt: f32,
}

impl LabelCoords {
    /// Creates a converter for `label`.
    pub(crate) fn for_label(label: &QuantizedLabel) -> Self {
        let dot_pitch_nm = label.profile.dot_pitch_nm();
        let label_height_pt = dots_to_pt(i64::from(label.height_dots), dot_pitch_nm);
        Self {
            dot_pitch_nm,
            label_height_pt,
        }
    }

    /// Converts a thermal dot scalar distance to PDF points.
    pub(crate) fn pt(self, dots: i64) -> f32 {
        dots_to_pt(dots, self.dot_pitch_nm)
    }

    /// Converts a thermal top-down `(x, y)` dot coordinate to bottom-up PDF points.
    pub(crate) fn point(self, x_dots: i64, y_dots: i64) -> (f32, f32) {
        (self.pt(x_dots), self.label_height_pt - self.pt(y_dots))
    }

    /// Converts a thermal top-down [`DotRect`] to a bottom-up PDF rectangle `(x, y, w, h)`.
    pub(crate) fn rect(self, rect: DotRect) -> (f32, f32, f32, f32) {
        let x = self.pt(rect.x);
        let w = self.pt(rect.width);
        let h = self.pt(rect.height);
        let y = self.label_height_pt - self.pt(rect.y.saturating_add(rect.height));
        (x, y, w, h)
    }
}

/// Emits vector drawing operators for a [`QuantizedShapeBox`].
pub(crate) fn draw_shape_box(
    content: &mut Content,
    coords: LabelCoords,
    shape: &QuantizedShapeBox,
) {
    if shape.bounds.width <= 0 || shape.bounds.height <= 0 {
        return;
    }

    let (x, y, w, h) = coords.rect(shape.bounds);
    let radius = coords
        .pt(shape.corner_radius_dots)
        .min(w * 0.5)
        .min(h * 0.5);

    if shape.filled {
        set_ink_fill(content, shape.ink_channel);
        if radius > 0.0 {
            trace_rounded_rect(content, x, y, w, h, radius);
        } else {
            content.rect(x, y, w, h);
        }
        content.fill_nonzero();
    } else if shape.stroke_dots > 0 {
        let stroke_pt = coords.pt(shape.stroke_dots);
        let half = stroke_pt * 0.5;
        let ix = x + half;
        let iy = y + half;
        let iw = (w - stroke_pt).max(0.0);
        let ih = (h - stroke_pt).max(0.0);
        let inner_r = (radius - half).max(0.0).min(iw * 0.5).min(ih * 0.5);

        set_ink_stroke(content, shape.ink_channel);
        content.set_line_width(stroke_pt);
        if inner_r > 0.0 {
            trace_rounded_rect(content, ix, iy, iw, ih, inner_r);
        } else {
            content.rect(ix, iy, iw, ih);
        }
        content.stroke();
    }
}

/// Emits a vector line stroke for a [`QuantizedLine`].
pub(crate) fn draw_line(content: &mut Content, coords: LabelCoords, line: &QuantizedLine) {
    if line.stroke_dots <= 0 {
        return;
    }
    let (x1, y1) = coords.point(line.start.x, line.start.y);
    let (x2, y2) = coords.point(line.end.x, line.end.y);
    let stroke_pt = coords.pt(line.stroke_dots);

    set_ink_stroke(content, line.ink_channel);
    content.set_line_width(stroke_pt);
    content.set_line_cap(LineCapStyle::ButtCap);
    content.move_to(x1, y1);
    content.line_to(x2, y2);
    content.stroke();
}

/// Emits crisp coalesced vector rectangles for a [`QuantizedBarcode1d`] across all 4 rotations.
pub(crate) fn draw_barcode_1d(
    content: &mut Content,
    coords: LabelCoords,
    barcode: &QuantizedBarcode1d,
) {
    let (local_w, local_h) = oriented_dimensions(
        barcode.symbol_bounds.width,
        barcode.symbol_bounds.height,
        barcode.rotation,
    );
    if local_w <= 0 || local_h <= 0 || barcode.module_dots <= 0 {
        return;
    }

    content.set_fill_rgb(0.0, 0.0, 0.0);
    let mut emitted_any = false;
    let total = barcode.modules.len();
    let mut idx = 0usize;
    while idx < total {
        if !barcode.modules[idx] {
            idx += 1;
            continue;
        }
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
        let abs_rect = DotRect::new(
            barcode.symbol_bounds.x.saturating_add(rotated.x),
            barcode.symbol_bounds.y.saturating_add(rotated.y),
            rotated.width,
            rotated.height,
        );
        let (x, y, w, h) = coords.rect(abs_rect);
        content.rect(x, y, w, h);
        emitted_any = true;
    }

    if emitted_any {
        content.fill_nonzero();
    }

    if barcode.show_human_readable
        && !barcode.hri.is_empty()
        && let Some(hri_rect) = barcode.hri_bounds
    {
        let (hx, hy, hw, hh) = coords.rect(hri_rect);
        let (_, local_hri_h) =
            oriented_dimensions(hri_rect.width, hri_rect.height, barcode.rotation);
        let font_size_pt = (coords.pt(local_hri_h) * 0.85).max(3.0);
        draw_single_line_text(
            content,
            &barcode.hri,
            hx,
            hy,
            hw,
            hh,
            TextAlign::Center,
            EmbeddedFontFamily::OcrB,
            FontWeight::Regular,
            font_size_pt,
            barcode.rotation,
        );
    }
}

/// Emits crisp row-coalesced vector rectangles for a [`QuantizedBarcode2d`] across all 4 rotations.
pub(crate) fn draw_barcode_2d(
    content: &mut Content,
    coords: LabelCoords,
    barcode: &QuantizedBarcode2d,
) {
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

    content.set_fill_rgb(0.0, 0.0, 0.0);
    let mut emitted_any = false;

    for row in 0..rows {
        let row_offset = row.saturating_mul(cols);
        let Ok(row_i64) = i64::try_from(row) else {
            break;
        };
        let mut col = 0usize;
        while col < cols {
            let Some(&is_black) = barcode.modules.get(row_offset + col) else {
                break;
            };
            if !is_black {
                col += 1;
                continue;
            }
            let run_start = col;
            while col < cols
                && barcode
                    .modules
                    .get(row_offset + col)
                    .copied()
                    .unwrap_or(false)
            {
                col += 1;
            }
            let Ok(col_i64) = i64::try_from(run_start) else {
                break;
            };
            let Ok(run_len) = i64::try_from(col - run_start) else {
                break;
            };
            let local_run = DotRect::new(
                col_i64.saturating_mul(barcode.module_dots),
                row_i64.saturating_mul(barcode.module_dots),
                run_len.saturating_mul(barcode.module_dots),
                barcode.module_dots,
            );
            let rotated = rotate_rect(local_run, local_w, local_h, barcode.rotation);
            let abs_rect = DotRect::new(
                barcode.symbol_bounds.x.saturating_add(rotated.x),
                barcode.symbol_bounds.y.saturating_add(rotated.y),
                rotated.width,
                rotated.height,
            );
            let (x, y, w, h) = coords.rect(abs_rect);
            content.rect(x, y, w, h);
            emitted_any = true;
        }
    }

    if emitted_any {
        content.fill_nonzero();
    }
}

/// Emits vector grid rules and vector cell typography for a [`QuantizedDynamicTable`].
pub(crate) fn draw_dynamic_table(
    content: &mut Content,
    coords: LabelCoords,
    table: &QuantizedDynamicTable,
    canvas_orientation: Orientation,
) {
    if table.bounds.width <= 0 || table.bounds.height <= 0 {
        return;
    }

    let (bx, by, bw, bh) = coords.rect(table.bounds);
    let (local_width_dots, local_height_dots) =
        oriented_dimensions(table.bounds.width, table.bounds.height, canvas_orientation);
    let local_w = coords.pt(local_width_dots);
    let local_h = coords.pt(local_height_dots);
    let header_h = coords.pt(table.header_height_dots);
    let row_h = coords.pt(table.row_height_dots);
    let stroke_pt = coords.pt(table.stroke_dots);

    content.save_state();
    apply_box_rotation(content, bx, by, bw, bh, canvas_orientation);

    if stroke_pt > 0.0 {
        content.set_stroke_rgb(0.0, 0.0, 0.0);
        content.set_line_width(stroke_pt);
        let half = stroke_pt * 0.5;
        content.rect(
            half,
            half,
            (local_w - stroke_pt).max(0.0),
            (local_h - stroke_pt).max(0.0),
        );

        // Header bottom divider.
        let header_y = (local_h - header_h).max(0.0);
        content.move_to(0.0, header_y);
        content.line_to(local_w, header_y);

        // Horizontal data row dividers.
        for row_idx in 0..table.rows.len() {
            #[expect(
                clippy::cast_precision_loss,
                reason = "row count per label page fits cleanly in f32"
            )]
            let divider_y = local_h - header_h - ((row_idx + 1) as f32) * row_h;
            if divider_y <= half {
                break;
            }
            content.move_to(0.0, divider_y);
            content.line_to(local_w, divider_y);
        }

        // Vertical column dividers.
        let mut col_x = 0.0f32;
        for (idx, col) in table.columns.iter().enumerate() {
            col_x += coords.pt(col.width_dots);
            if idx + 1 < table.columns.len() && col_x < local_w - half {
                content.move_to(col_x, 0.0);
                content.line_to(col_x, local_h);
            }
        }
        content.stroke();
    }

    let header_font_pt = (header_h * TABLE_CELL_FONT_RATIO).max(MIN_TABLE_FONT_PT);
    let row_font_pt = (row_h * TABLE_CELL_FONT_RATIO).max(MIN_TABLE_FONT_PT);
    let pad = stroke_pt + TABLE_CELL_PADDING_PT;

    // Header cell text.
    let mut col_x = 0.0f32;
    for col in &table.columns {
        let col_w = coords.pt(col.width_dots).min((local_w - col_x).max(0.0));
        draw_single_line_text(
            content,
            &col.header,
            col_x + pad,
            (local_h - header_h).max(0.0),
            (col_w - 2.0 * pad).max(0.0),
            header_h,
            col.align,
            EmbeddedFontFamily::Inter,
            FontWeight::Bold,
            header_font_pt,
            Orientation::Deg0,
        );
        col_x += coords.pt(col.width_dots);
    }

    // Data row cell text.
    for (row_idx, row) in table.rows.iter().enumerate() {
        #[expect(
            clippy::cast_precision_loss,
            reason = "row index per label page fits cleanly in f32"
        )]
        let row_y = local_h - header_h - ((row_idx + 1) as f32) * row_h;
        if row_y < -0.5 {
            break;
        }
        let mut col_x = 0.0f32;
        for (col_idx, col) in table.columns.iter().enumerate() {
            let col_w = coords.pt(col.width_dots).min((local_w - col_x).max(0.0));
            if let Some(cell) = row.get(col_idx) {
                draw_single_line_text(
                    content,
                    cell,
                    col_x + pad,
                    row_y.max(0.0),
                    (col_w - 2.0 * pad).max(0.0),
                    row_h,
                    col.align,
                    EmbeddedFontFamily::Inter,
                    FontWeight::Regular,
                    row_font_pt,
                    Orientation::Deg0,
                );
            }
            col_x += coords.pt(col.width_dots);
        }
    }

    content.restore_state();
}

/// Emits a 1-bit `ImageMask` `XObject` placement for a [`QuantizedMonochromeGraphic`].
pub(crate) fn draw_monochrome_graphic(
    content: &mut Content,
    coords: LabelCoords,
    graphic: &QuantizedMonochromeGraphic,
    images: &mut Vec<PendingImageMask>,
) {
    if graphic.bounds.width <= 0 || graphic.bounds.height <= 0 {
        return;
    }
    let (x, y, w, h) = coords.rect(graphic.bounds);
    let name = format!("Im{}", images.len());
    images.push(PendingImageMask {
        name: name.clone(),
        bitmap: graphic.bitmap.clone(),
    });
    place_image_mask(content, &name, (x, y, w, h), graphic.ink_channel);
}

/// Emits a closed vector path for a [`QuantizedPolygon`], filled and/or stroked in its ink.
pub(crate) fn draw_polygon(content: &mut Content, coords: LabelCoords, polygon: &QuantizedPolygon) {
    let [first, rest @ ..] = polygon.points.as_slice() else {
        return;
    };
    if rest.len() < 2 {
        return;
    }
    let trace = |content: &mut Content| {
        let (x, y) = coords.point(first.x, first.y);
        content.move_to(x, y);
        for point in rest {
            let (x, y) = coords.point(point.x, point.y);
            content.line_to(x, y);
        }
        content.close_path();
    };
    if polygon.filled {
        set_ink_fill(content, polygon.ink_channel);
        trace(content);
        content.fill_even_odd();
    }
    if polygon.stroke_dots > 0 {
        set_ink_stroke(content, polygon.ink_channel);
        content.set_line_width(coords.pt(polygon.stroke_dots));
        content.set_line_join(LineJoinStyle::MiterJoin);
        trace(content);
        content.stroke();
    }
}

/// Places an embedded 1-bit `ImageMask` `XObject` named `name` over `rect` (`x, y, w, h`),
/// painted in the ink of `channel`.
pub(crate) fn place_image_mask(
    content: &mut Content,
    name: &str,
    (x, y, w, h): (f32, f32, f32, f32),
    channel: InkChannel,
) {
    content.save_state();
    set_ink_fill(content, channel);
    content.transform([w, 0.0, 0.0, h, x, y]);
    content.x_object(Name(name.as_bytes()));
    content.restore_state();
}

/// Emits vector drawing operators and image `XObject` placements for all layers in `label`.
pub(crate) fn draw_vector_layers(
    content: &mut Content,
    label: &QuantizedLabel,
    images: &mut Vec<PendingImageMask>,
) {
    let coords = LabelCoords::for_label(label);
    for layer in &label.layers {
        match layer {
            QuantizedLayer::ShapeBox(shape) => draw_shape_box(content, coords, shape),
            QuantizedLayer::Line(line) => draw_line(content, coords, line),
            QuantizedLayer::Barcode1d(barcode) => draw_barcode_1d(content, coords, barcode),
            QuantizedLayer::Barcode2d(barcode) => draw_barcode_2d(content, coords, barcode),
            QuantizedLayer::RichText(rich_text) => draw_rich_text(content, coords, rich_text),
            QuantizedLayer::DynamicTable(table) => {
                draw_dynamic_table(content, coords, table, label.canvas_orientation);
            }
            QuantizedLayer::MonochromeGraphic(graphic) => {
                draw_monochrome_graphic(content, coords, graphic, images);
            }
            QuantizedLayer::Polygon(polygon) => draw_polygon(content, coords, polygon),
            _ => {}
        }
    }
}

/// Traces a closed rounded rectangle path using 4 cubic Bézier quarter-arcs.
fn trace_rounded_rect(
    content: &mut Content,
    left: f32,
    bottom: f32,
    width: f32,
    height: f32,
    radius: f32,
) {
    let ctrl = radius * BEZIER_ARC_KAPPA;
    let right = left + width;
    let top = bottom + height;

    content.move_to(left + radius, bottom);
    content.line_to(right - radius, bottom);
    content.cubic_to(
        right - radius + ctrl,
        bottom,
        right,
        bottom + radius - ctrl,
        right,
        bottom + radius,
    );
    content.line_to(right, top - radius);
    content.cubic_to(
        right,
        top - radius + ctrl,
        right - radius + ctrl,
        top,
        right - radius,
        top,
    );
    content.line_to(left + radius, top);
    content.cubic_to(
        left + radius - ctrl,
        top,
        left,
        top - radius + ctrl,
        left,
        top - radius,
    );
    content.line_to(left, bottom + radius);
    content.cubic_to(
        left,
        bottom + radius - ctrl,
        left + radius - ctrl,
        bottom,
        left + radius,
        bottom,
    );
    content.close_path();
}
