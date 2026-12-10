//! Hybrid Honeywell / Datamax DPL transpiler with ASCII-hex image blocks and full-raster fallback.

// Rust guideline compliant 2026-10-09

use std::fmt::Write as _;

use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, Orientation};
use zetik_render::{
    Bitmap1Bit, DotPoint, DotRect, QuantizedBarcode1d, QuantizedBarcode2d, QuantizedLabel,
    QuantizedLayer, QuantizedLine, QuantizedShapeBox, rasterize,
};

use crate::common::{has_reverse_text, scale_darkness, write_gs1_payload};
use crate::config::PrintJobConfig;
use crate::error::BackendError;
use crate::rfid::RfidEncodeJob;

/// ASCII Start-of-Text (`0x02`) system command prefix in Datamax DPL.
const STX: char = '\x02';

/// Maximum DPL heat (burn darkness) setting (`00..=30`).
const DPL_MAX_HEAT: i32 = 30;

/// Maximum 4-digit coordinate or dimension in DPL label formatting records (`9999`).
const DPL_MAX_4DIGIT: i64 = 9_999;

/// Maximum 3-digit barcode height in DPL 1D barcode records (`999`).
const DPL_MAX_3DIGIT: i64 = 999;

/// Maximum bytes per row in a single DPL `<STX>IAD` 8-bit ASCII-hex image record (`0xFF`).
///
/// Bitmaps wider than `255 * 8 = 2,040` dots (such as 100 mm labels at 600 dpi) are tiled
/// horizontally into adjacent strips of at most 255 bytes per row.
const DPL_MAX_IMAGE_ROW_BYTES: usize = 255;

/// DPL print speed codes (`P<code`) indexed by `(ips - 1)` for `1..=14` ips.
///
/// Datamax DPL maps `'A'` = 1.0 ips, `'C'` = 2.0 ips, ..., `'Y'` = 13.0 ips, `'Z'` = 14.0 ips.
const DPL_SPEED_CODES: [char; 14] = [
    'A', 'C', 'E', 'G', 'I', 'K', 'M', 'O', 'Q', 'S', 'U', 'W', 'Y', 'Z',
];

/// Uppercase hexadecimal digits used for DPL `<STX>IAD` 8-bit image rows.
const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

/// Compiles one or more quantized labels into a deterministic Datamax/Honeywell DPL stream.
pub(crate) fn compile_dpl(
    labels: &[QuantizedLabel],
    config: &PrintJobConfig,
) -> Result<Vec<u8>, BackendError> {
    let mut out = String::with_capacity(labels.len().saturating_mul(2048));
    for label in labels {
        emit_label_dpl(&mut out, label, config)?;
    }
    Ok(out.into_bytes())
}

#[derive(Clone, Copy)]
struct DplCoords {
    label_h: i64,
    neg_dx: i64,
    neg_dy: i64,
}

impl DplCoords {
    fn col(self, x: i64) -> i64 {
        x.saturating_add(self.neg_dx).clamp(0, DPL_MAX_4DIGIT)
    }

    fn row_for_box(self, y: i64, height: i64) -> i64 {
        let shifted_y = y.saturating_add(self.neg_dy).max(0);
        top_left_to_dpl_row(self.label_h, shifted_y, height)
    }

    fn rotated_barcode_anchor(self, bounds: DotRect, rotation: Orientation) -> (i64, i64) {
        let bx = bounds.x.saturating_add(self.neg_dx).max(0);
        let by = bounds.y.saturating_add(self.neg_dy).max(0);
        let col_left = bx.clamp(0, DPL_MAX_4DIGIT);
        let col_right = bx.saturating_add(bounds.width).clamp(0, DPL_MAX_4DIGIT);
        let row_bottom = top_left_to_dpl_row(self.label_h, by, bounds.height);
        let row_top = top_left_to_dpl_row(self.label_h, by, 0);
        match rotation {
            Orientation::Deg0 => (row_bottom, col_left),
            Orientation::Deg90 => (row_top, col_left),
            Orientation::Deg180 => (row_top, col_right),
            Orientation::Deg270 => (row_bottom, col_right),
        }
    }
}

struct QueuedDplImage {
    name: String,
    bitmap: Bitmap1Bit,
    byte_offset: usize,
    row_bytes: usize,
}

fn emit_label_dpl(
    out: &mut String,
    label: &QuantizedLabel,
    config: &PrintJobConfig,
) -> Result<(), BackendError> {
    let offset_x = label.profile.um_to_dots_round(config.offset_x_um)?;
    let offset_y = label.profile.um_to_dots_round(config.offset_y_um)?;
    let coords = DplCoords {
        label_h: i64::from(label.height_dots),
        neg_dx: offset_x.min(0),
        neg_dy: offset_y.min(0),
    };

    // Collect image downloads first so they precede <STX>L\r cleanly.
    let mut images: Vec<QueuedDplImage> = Vec::new();
    let mut body = String::with_capacity(1024);

    if config.force_full_raster || has_reverse_text(label) {
        let full_bitmap = rasterize(label)?;
        queue_image_recall(&mut body, &mut images, coords, 0, 0, &full_bitmap);
    } else {
        for layer in &label.layers {
            emit_layer(&mut body, &mut images, coords, layer)?;
        }
    }

    for img in &images {
        emit_dpl_image_download(out, img);
    }

    if let Some(rfid) = &config.rfid {
        emit_rfid_setup(out, rfid);
    }

    let _ = write!(out, "{STX}L\r");
    out.push_str("D11\r");

    if let Some(speed) = config.speed {
        let idx = usize::from(speed.saturating_sub(1)).min(DPL_SPEED_CODES.len() - 1);
        let code = DPL_SPEED_CODES[idx];
        let _ = write!(out, "P{code}\r");
    }
    if let Some(darkness) = config.darkness {
        let heat = scale_darkness(darkness, 0, DPL_MAX_HEAT);
        let _ = write!(out, "H{heat:02}\r");
    }
    if offset_y > 0 {
        let _ = write!(out, "R{:04}\r", offset_y.min(DPL_MAX_4DIGIT));
    }
    if offset_x > 0 {
        let _ = write!(out, "C{:04}\r", offset_x.min(DPL_MAX_4DIGIT));
    }

    out.push_str(&body);

    if let Some(rfid) = &config.rfid {
        let _ = write!(out, "rWH{}\r", rfid.epc_hex.to_ascii_uppercase());
    }

    let copies = config.copies.min(9_999);
    let _ = write!(out, "Q{copies:04}\r");
    out.push_str("E\r");
    Ok(())
}

/// Emits the Datamax RFID retry count and native VOID length system commands.
///
/// `<STX>KcRT<n>` sets how many fresh tags the encoder tries. `<STX>KcVL<dots>` sets the
/// VOID overstrike length; without it the printer keeps its configured VOID. The EPC write
/// itself (`rWH<hex>`) goes in the label body. DPL returns no per-tag result, so no
/// read-back is emitted.
fn emit_rfid_setup(out: &mut String, rfid: &RfidEncodeJob) {
    let _ = write!(out, "{STX}KcRT{}\r", rfid.max_attempts);
    if let Some(dots) = rfid.void_length_dots {
        let _ = write!(out, "{STX}KcVL{dots}\r");
    }
}

fn emit_layer(
    body: &mut String,
    images: &mut Vec<QueuedDplImage>,
    coords: DplCoords,
    layer: &QuantizedLayer,
) -> Result<(), BackendError> {
    match layer {
        QuantizedLayer::ShapeBox(box_layer) => {
            emit_shape_box(body, coords, box_layer);
            Ok(())
        }
        QuantizedLayer::Line(line_layer) => emit_line(body, images, coords, line_layer),
        QuantizedLayer::RichText(rich_text) => {
            queue_image_recall(
                body,
                images,
                coords,
                rich_text.bounds.x,
                rich_text.bounds.y,
                &rich_text.raster,
            );
            Ok(())
        }
        QuantizedLayer::DynamicTable(table) => {
            queue_image_recall(
                body,
                images,
                coords,
                table.bounds.x,
                table.bounds.y,
                &table.raster,
            );
            Ok(())
        }
        QuantizedLayer::MonochromeGraphic(graphic) => {
            queue_image_recall(
                body,
                images,
                coords,
                graphic.bounds.x,
                graphic.bounds.y,
                &graphic.bitmap,
            );
            Ok(())
        }
        QuantizedLayer::Polygon(polygon) => {
            queue_image_recall(
                body,
                images,
                coords,
                polygon.bounds.x,
                polygon.bounds.y,
                &polygon.raster,
            );
            Ok(())
        }
        QuantizedLayer::Barcode1d(barcode) => {
            emit_barcode_1d(body, coords, barcode);
            Ok(())
        }
        QuantizedLayer::Barcode2d(barcode) => {
            // `~` opens a control sequence in the symbol data (`~1` is FNC1) and this
            // backend has no verified way to send a literal one.
            if barcode.symbology == Barcode2dSymbology::DataMatrixRaw
                && barcode.payload.contains('~')
            {
                return Err(BackendError::UnsupportedLayer {
                    backend: "dpl",
                    layer_id: barcode.layer_id.clone(),
                    reason: "raw Data Matrix data holding `~` cannot be sent literally".to_owned(),
                });
            }
            emit_barcode_2d(body, coords, barcode);
            Ok(())
        }
        other => Err(BackendError::UnsupportedLayer {
            backend: "dpl",
            layer_id: other.layer_id().to_owned(),
            reason: "unrecognized QuantizedLayer variant".to_owned(),
        }),
    }
}

fn queue_image_recall(
    body: &mut String,
    images: &mut Vec<QueuedDplImage>,
    coords: DplCoords,
    x: i64,
    y: i64,
    bitmap: &Bitmap1Bit,
) {
    let stride = bitmap.row_stride_bytes();
    let height_dots = bitmap.height_dots();
    if bitmap.as_bytes().is_empty() || stride == 0 || height_dots == 0 {
        return;
    }

    let row = coords.row_for_box(y, i64::from(height_dots));
    let mut byte_offset = 0usize;
    while byte_offset < stride {
        let row_bytes = (stride - byte_offset).min(DPL_MAX_IMAGE_ROW_BYTES);
        let dot_offset = i64::try_from(byte_offset).unwrap_or(0).saturating_mul(8);
        let col = coords.col(x.saturating_add(dot_offset));
        let name = format!("IMG{:03}", images.len());
        let _ = write!(body, "1Y11000{row:04}{col:04}{name}\r");
        images.push(QueuedDplImage {
            name,
            bitmap: bitmap.clone(),
            byte_offset,
            row_bytes,
        });
        byte_offset += row_bytes;
    }
}

fn emit_dpl_image_download(out: &mut String, img: &QueuedDplImage) {
    let stride = img.bitmap.row_stride_bytes();
    let height = usize::try_from(img.bitmap.height_dots()).unwrap_or(0);
    if stride == 0 || height == 0 || img.row_bytes == 0 {
        return;
    }

    // <STX>IAD<name>\r downloads an 8-bit ASCII-hex image into DRAM module A.
    // Rows are emitted bottom-to-top in DPL image format (80 <byte_count:02X> <hex_bytes>\r),
    // terminated by FFFF\r.
    let _ = write!(out, "{STX}IAD{}\r", img.name);
    let raw = img.bitmap.as_bytes();
    for row_idx in (0..height).rev() {
        let start = row_idx * stride + img.byte_offset;
        let slice = &raw[start..start + img.row_bytes];
        let _ = write!(out, "80{:02X}", img.row_bytes);
        for &byte in slice {
            out.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
            out.push(char::from(HEX_DIGITS[usize::from(byte & 0x0F)]));
        }
        out.push('\r');
    }
    out.push_str("FFFF\r");
}

fn emit_shape_box(body: &mut String, coords: DplCoords, box_layer: &QuantizedShapeBox) {
    if box_layer.bounds.width <= 0 || box_layer.bounds.height <= 0 {
        return;
    }
    if !box_layer.filled && box_layer.stroke_dots <= 0 {
        return;
    }

    let w = box_layer.bounds.width.clamp(1, DPL_MAX_4DIGIT);
    let h = box_layer.bounds.height.clamp(1, DPL_MAX_4DIGIT);
    let col = coords.col(box_layer.bounds.x);
    let row = coords.row_for_box(box_layer.bounds.y, h);

    if box_layer.filled {
        let _ = write!(body, "1X11000{row:04}{col:04}l{w:04}{h:04}\r");
    } else {
        let t = box_layer.stroke_dots.clamp(1, w.min(h));
        let _ = write!(body, "1X11000{row:04}{col:04}b{w:04}{h:04}{t:04}{t:04}\r");
    }
}

fn emit_line(
    body: &mut String,
    images: &mut Vec<QueuedDplImage>,
    coords: DplCoords,
    line: &QuantizedLine,
) -> Result<(), BackendError> {
    if line.stroke_dots <= 0 {
        return Ok(());
    }

    let t = line.stroke_dots.clamp(1, DPL_MAX_4DIGIT);
    if line.start.y == line.end.y {
        let x0 = line.start.x.min(line.end.x).max(0);
        let x1 = line.start.x.max(line.end.x).max(0);
        let w = x1
            .saturating_sub(x0)
            .saturating_add(1)
            .clamp(1, DPL_MAX_4DIGIT);
        let y = line.start.y.saturating_sub(t / 2).max(0);
        let row = coords.row_for_box(y, t);
        let col = coords.col(x0);
        let _ = write!(body, "1X11000{row:04}{col:04}l{w:04}{t:04}\r");
        Ok(())
    } else if line.start.x == line.end.x {
        let y0 = line.start.y.min(line.end.y).max(0);
        let y1 = line.start.y.max(line.end.y).max(0);
        let h = y1
            .saturating_sub(y0)
            .saturating_add(1)
            .clamp(1, DPL_MAX_4DIGIT);
        let x = line.start.x.saturating_sub(t / 2).max(0);
        let row = coords.row_for_box(y0, h);
        let col = coords.col(x);
        let _ = write!(body, "1X11000{row:04}{col:04}l{t:04}{h:04}\r");
        Ok(())
    } else {
        // DPL 1X11 primitives are axis-aligned; rasterize diagonals into an image block.
        let half = line.stroke_dots / 2;
        let min_x = line.start.x.min(line.end.x).saturating_sub(half).max(0);
        let min_y = line.start.y.min(line.end.y).saturating_sub(half).max(0);
        let max_x = line.start.x.max(line.end.x).saturating_add(half).max(min_x);
        let max_y = line.start.y.max(line.end.y).saturating_add(half).max(min_y);
        let w = max_x.saturating_sub(min_x).saturating_add(1);
        let h = max_y.saturating_sub(min_y).saturating_add(1);
        let w_u32 = u32::try_from(w).map_err(|_| BackendError::Encoding {
            backend: "dpl",
            reason: format!("diagonal line width {w} exceeds u32"),
        })?;
        let h_u32 = u32::try_from(h).map_err(|_| BackendError::Encoding {
            backend: "dpl",
            reason: format!("diagonal line height {h} exceeds u32"),
        })?;
        let mut bmp = Bitmap1Bit::new(w_u32, h_u32)?;
        bmp.draw_line(
            DotPoint::new(
                line.start.x.saturating_sub(min_x),
                line.start.y.saturating_sub(min_y),
            ),
            DotPoint::new(
                line.end.x.saturating_sub(min_x),
                line.end.y.saturating_sub(min_y),
            ),
            line.stroke_dots,
        );
        queue_image_recall(body, images, coords, min_x, min_y, &bmp);
        Ok(())
    }
}

fn emit_barcode_1d(body: &mut String, coords: DplCoords, barcode: &QuantizedBarcode1d) {
    let rot = orientation_to_dpl(barcode.rotation);
    let height = match barcode.rotation {
        Orientation::Deg0 | Orientation::Deg180 => barcode.symbol_bounds.height,
        Orientation::Deg90 | Orientation::Deg270 => barcode.symbol_bounds.width,
    }
    .clamp(1, DPL_MAX_3DIGIT);
    let narrow = barcode.module_dots.clamp(1, 35);
    let wide = match barcode.symbology {
        Barcode1dSymbology::Itf14 => narrow.saturating_mul(5).saturating_add(1) / 2,
        Barcode1dSymbology::Gs1128
        | Barcode1dSymbology::Code128Raw
        | Barcode1dSymbology::Code128B
        | Barcode1dSymbology::Ean13 => narrow.saturating_mul(2),
    }
    .clamp(1, 35);

    let narrow_ch = base36_digit(narrow);
    let wide_ch = base36_digit(wide);
    let (row, col) = coords.rotated_barcode_anchor(barcode.symbol_bounds, barcode.rotation);

    let code_id = match (barcode.symbology, barcode.show_human_readable) {
        (
            Barcode1dSymbology::Gs1128
            | Barcode1dSymbology::Code128Raw
            | Barcode1dSymbology::Code128B,
            true,
        ) => 'E',
        (
            Barcode1dSymbology::Gs1128
            | Barcode1dSymbology::Code128Raw
            | Barcode1dSymbology::Code128B,
            false,
        ) => 'e',
        (Barcode1dSymbology::Ean13, true) => 'F',
        (Barcode1dSymbology::Ean13, false) => 'f',
        (Barcode1dSymbology::Itf14, true) => 'C',
        (Barcode1dSymbology::Itf14, false) => 'c',
    };

    let _ = write!(
        body,
        "{rot}{code_id}{wide_ch}{narrow_ch}{height:03}{row:04}{col:04}"
    );
    match barcode.symbology {
        Barcode1dSymbology::Gs1128 => {
            // DPL Code 128: &G emits FNC1.
            body.push_str("&G");
            write_gs1_payload(
                body,
                barcode.gs1.as_ref(),
                &barcode.payload,
                "&G",
                |dst, chunk| write_dpl_sanitized(dst, chunk, true),
            );
        }
        Barcode1dSymbology::Code128Raw | Barcode1dSymbology::Code128B => {
            write_dpl_sanitized(body, &barcode.payload, true);
        }
        Barcode1dSymbology::Ean13 | Barcode1dSymbology::Itf14 => {
            write_dpl_sanitized(body, &barcode.payload, false);
        }
    }
    body.push('\r');
}

fn emit_barcode_2d(body: &mut String, coords: DplCoords, barcode: &QuantizedBarcode2d) {
    let rot = orientation_to_dpl(barcode.rotation);
    let mul = base36_digit(barcode.module_dots.clamp(1, 35));
    let (row, col) = coords.rotated_barcode_anchor(barcode.symbol_bounds, barcode.rotation);

    match barcode.symbology {
        Barcode2dSymbology::Gs1DataMatrix => {
            let _ = write!(
                body,
                "{rot}W1c{mul}{mul}000{row:04}{col:04}200{:03}{:03}~1",
                barcode.cols.min(999),
                barcode.rows.min(999),
            );
            write_gs1_payload(
                body,
                barcode.gs1.as_ref(),
                &barcode.payload,
                "~1",
                |dst, chunk| write_dpl_sanitized(dst, chunk, false),
            );
            body.push('\r');
        }
        Barcode2dSymbology::DataMatrixRaw => {
            let _ = write!(
                body,
                "{rot}W1c{mul}{mul}000{row:04}{col:04}200{:03}{:03}",
                barcode.cols.min(999),
                barcode.rows.min(999),
            );
            write_dpl_sanitized(body, &barcode.payload, false);
            body.push('\r');
        }
        Barcode2dSymbology::Gs1DigitalLinkQr | Barcode2dSymbology::QrRaw => {
            let _ = write!(body, "{rot}W1d{mul}{mul}000{row:04}{col:04}2M,");
            write_dpl_sanitized(body, &barcode.payload, false);
            body.push('\r');
        }
    }
}

/// Sanitizes untrusted payload text for DPL records.
///
/// Strips `STX` (`0x02`), CR (`\r`), LF (`\n`), and all non-printable control bytes so
/// untrusted data can never terminate a DPL record or inject system commands. When
/// `escape_code128_amp` is true, strips `&` so user data cannot inject DPL Code 128
/// subset/FNC1 sequences (`&B`, `&C`, `&G`).
fn write_dpl_sanitized(out: &mut String, input: &str, escape_code128_amp: bool) {
    for byte in input.bytes() {
        if escape_code128_amp && byte == b'&' {
            continue;
        }
        if (0x20..=0x7E).contains(&byte) {
            out.push(char::from(byte));
        }
    }
}

/// Converts a top-left `(y, height)` span into a DPL bottom-left row coordinate.
fn top_left_to_dpl_row(label_h: i64, y: i64, height: i64) -> i64 {
    label_h
        .saturating_sub(y.saturating_add(height))
        .clamp(0, DPL_MAX_4DIGIT)
}

fn base36_digit(value: i64) -> char {
    let clamped = value.clamp(1, 35);
    match u8::try_from(clamped) {
        Ok(v @ 1..=9) => char::from(b'0' + v),
        Ok(v @ 10..=35) => char::from(b'A' + (v - 10)),
        _ => '1',
    }
}

const fn orientation_to_dpl(orientation: Orientation) -> char {
    match orientation {
        Orientation::Deg0 => '1',
        Orientation::Deg90 => '4',
        Orientation::Deg180 => '3',
        Orientation::Deg270 => '2',
    }
}
