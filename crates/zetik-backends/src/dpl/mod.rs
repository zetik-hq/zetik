//! Hybrid Honeywell / Datamax DPL transpiler with ASCII-hex image blocks and full-raster fallback.

// Rust guideline compliant 2026-10-09

use std::fmt::Write as _;

use zetik_gs1::{FNC1_SEPARATOR, Gs1Token};
use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, Orientation};
use zetik_render::{
    Bitmap1Bit, DotPoint, QuantizedBarcode1d, QuantizedBarcode2d, QuantizedLabel, QuantizedLayer,
    QuantizedLine, QuantizedShapeBox, rasterize,
};

use crate::config::{MAX_DARKNESS, MIN_DARKNESS, PrintJobConfig};
use crate::error::BackendError;

/// ASCII Start-of-Text (`0x02`) system command prefix in Datamax DPL.
const STX: char = '\x02';

/// Maximum DPL heat (burn darkness) setting (`00..=30`).
const DPL_MAX_HEAT: i32 = 30;

/// Maximum 4-digit coordinate or dimension in DPL label formatting records (`9999`).
const DPL_MAX_4DIGIT: i64 = 9_999;

/// Maximum 3-digit barcode height in DPL 1D barcode records (`999`).
const DPL_MAX_3DIGIT: i64 = 999;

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

fn emit_label_dpl(
    out: &mut String,
    label: &QuantizedLabel,
    config: &PrintJobConfig,
) -> Result<(), BackendError> {
    let offset_x = label.profile.um_to_dots_round(config.offset_x_um)?;
    let offset_y = label.profile.um_to_dots_round(config.offset_y_um)?;
    let label_h = i64::from(label.height_dots);

    // Collect image downloads first so they precede <STX>L\r cleanly.
    let mut images: Vec<(String, Bitmap1Bit)> = Vec::new();
    let mut body = String::with_capacity(1024);

    if config.force_full_raster {
        let full_bitmap = rasterize(label)?;
        let img_name = format!("IMG{:03}", images.len());
        let row = top_left_to_dpl_row(label_h, 0, i64::from(full_bitmap.height_dots()));
        let _ = write!(body, "1Y11000{row:04}0000{img_name}\r");
        images.push((img_name, full_bitmap));
    } else {
        for layer in &label.layers {
            emit_layer(&mut body, &mut images, label_h, layer)?;
        }
    }

    for (name, bmp) in &images {
        emit_dpl_image_download(out, name, bmp);
    }

    let _ = write!(out, "{STX}L\r");
    out.push_str("D11\r");

    if let Some(speed) = config.speed {
        let idx = usize::from(speed.saturating_sub(1)).min(DPL_SPEED_CODES.len() - 1);
        let code = DPL_SPEED_CODES[idx];
        let _ = write!(out, "P{code}\r");
    }
    if let Some(darkness) = config.darkness {
        let heat = map_darkness_to_dpl_heat(darkness);
        let _ = write!(out, "H{heat:02}\r");
    }
    if offset_y > 0 {
        let _ = write!(out, "R{:04}\r", offset_y.min(DPL_MAX_4DIGIT));
    }
    if offset_x > 0 {
        let _ = write!(out, "C{:04}\r", offset_x.min(DPL_MAX_4DIGIT));
    }

    out.push_str(&body);

    let copies = config.copies.min(9_999);
    let _ = write!(out, "Q{copies:04}\r");
    out.push_str("E\r");
    Ok(())
}

fn emit_layer(
    body: &mut String,
    images: &mut Vec<(String, Bitmap1Bit)>,
    label_h: i64,
    layer: &QuantizedLayer,
) -> Result<(), BackendError> {
    match layer {
        QuantizedLayer::ShapeBox(box_layer) => {
            emit_shape_box(body, label_h, box_layer);
            Ok(())
        }
        QuantizedLayer::Line(line_layer) => emit_line(body, images, label_h, line_layer),
        QuantizedLayer::RichText(rich_text) => {
            queue_image_recall(
                body,
                images,
                label_h,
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
                label_h,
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
                label_h,
                graphic.bounds.x,
                graphic.bounds.y,
                &graphic.bitmap,
            );
            Ok(())
        }
        QuantizedLayer::Barcode1d(barcode) => {
            emit_barcode_1d(body, label_h, barcode);
            Ok(())
        }
        QuantizedLayer::Barcode2d(barcode) => {
            emit_barcode_2d(body, label_h, barcode);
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
    images: &mut Vec<(String, Bitmap1Bit)>,
    label_h: i64,
    x: i64,
    y: i64,
    bitmap: &Bitmap1Bit,
) {
    if bitmap.as_bytes().is_empty() || bitmap.row_stride_bytes() == 0 || bitmap.height_dots() == 0 {
        return;
    }
    let name = format!("IMG{:03}", images.len());
    let row = top_left_to_dpl_row(label_h, y, i64::from(bitmap.height_dots()));
    let col = x.clamp(0, DPL_MAX_4DIGIT);
    let _ = write!(body, "1Y11000{row:04}{col:04}{name}\r");
    images.push((name, bitmap.clone()));
}

fn emit_dpl_image_download(out: &mut String, name: &str, bitmap: &Bitmap1Bit) {
    let stride = bitmap.row_stride_bytes();
    let height = usize::try_from(bitmap.height_dots()).unwrap_or(0);
    if stride == 0 || height == 0 {
        return;
    }

    // <STX>IAD<name>\r downloads an 8-bit ASCII-hex image into DRAM module A.
    // Rows are emitted bottom-to-top in DPL image format (80 <byte_count:02X> <hex_bytes>\r),
    // terminated by FFFF\r.
    let _ = write!(out, "{STX}IAD{name}\r");
    let raw = bitmap.as_bytes();
    let chunk_max = 255usize;
    let row_bytes = stride.min(chunk_max);
    for row_idx in (0..height).rev() {
        let start = row_idx * stride;
        let slice = &raw[start..start + row_bytes];
        let _ = write!(out, "80{row_bytes:02X}");
        for &byte in slice {
            out.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
            out.push(char::from(HEX_DIGITS[usize::from(byte & 0x0F)]));
        }
        out.push('\r');
    }
    out.push_str("FFFF\r");
}

fn emit_shape_box(body: &mut String, label_h: i64, box_layer: &QuantizedShapeBox) {
    if box_layer.bounds.width <= 0 || box_layer.bounds.height <= 0 {
        return;
    }
    if !box_layer.filled && box_layer.stroke_dots <= 0 {
        return;
    }

    let w = box_layer.bounds.width.clamp(1, DPL_MAX_4DIGIT);
    let h = box_layer.bounds.height.clamp(1, DPL_MAX_4DIGIT);
    let col = box_layer.bounds.x.clamp(0, DPL_MAX_4DIGIT);
    let row = top_left_to_dpl_row(label_h, box_layer.bounds.y, h);

    if box_layer.filled {
        let _ = write!(body, "1X11000{row:04}{col:04}l{w:04}{h:04}\r");
    } else {
        let t = box_layer.stroke_dots.clamp(1, w.min(h));
        let _ = write!(body, "1X11000{row:04}{col:04}b{w:04}{h:04}{t:04}{t:04}\r");
    }
}

fn emit_line(
    body: &mut String,
    images: &mut Vec<(String, Bitmap1Bit)>,
    label_h: i64,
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
        let row = top_left_to_dpl_row(label_h, y, t);
        let col = x0.clamp(0, DPL_MAX_4DIGIT);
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
        let row = top_left_to_dpl_row(label_h, y0, h);
        let col = x.clamp(0, DPL_MAX_4DIGIT);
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
        queue_image_recall(body, images, label_h, min_x, min_y, &bmp);
        Ok(())
    }
}

fn emit_barcode_1d(body: &mut String, label_h: i64, barcode: &QuantizedBarcode1d) {
    let rot = orientation_to_dpl(barcode.rotation);
    let height = match barcode.rotation {
        Orientation::Deg0 | Orientation::Deg180 => barcode.symbol_bounds.height,
        Orientation::Deg90 | Orientation::Deg270 => barcode.symbol_bounds.width,
    }
    .clamp(1, DPL_MAX_3DIGIT);
    let narrow = barcode.module_dots.clamp(1, 35);
    let wide = match barcode.symbology {
        Barcode1dSymbology::Itf14 => narrow.saturating_mul(5).saturating_add(1) / 2,
        Barcode1dSymbology::Gs1128 | Barcode1dSymbology::Code128Raw | Barcode1dSymbology::Ean13 => {
            narrow.saturating_mul(2)
        }
    }
    .clamp(1, 35);

    let narrow_ch = base36_digit(narrow);
    let wide_ch = base36_digit(wide);
    let col = barcode.symbol_bounds.x.clamp(0, DPL_MAX_4DIGIT);
    let row = top_left_to_dpl_row(
        label_h,
        barcode.symbol_bounds.y,
        barcode.symbol_bounds.height,
    );

    let code_id = match (barcode.symbology, barcode.show_human_readable) {
        (Barcode1dSymbology::Gs1128 | Barcode1dSymbology::Code128Raw, true) => 'E',
        (Barcode1dSymbology::Gs1128 | Barcode1dSymbology::Code128Raw, false) => 'e',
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
            write_dpl_gs1_128_payload(body, barcode);
        }
        Barcode1dSymbology::Code128Raw => {
            write_dpl_sanitized(body, &barcode.payload, true);
        }
        Barcode1dSymbology::Ean13 | Barcode1dSymbology::Itf14 => {
            write_dpl_sanitized(body, &barcode.payload, false);
        }
    }
    body.push('\r');
}

fn emit_barcode_2d(body: &mut String, label_h: i64, barcode: &QuantizedBarcode2d) {
    let rot = orientation_to_dpl(barcode.rotation);
    let mul = base36_digit(barcode.module_dots.clamp(1, 35));
    let col = barcode.symbol_bounds.x.clamp(0, DPL_MAX_4DIGIT);
    let row = top_left_to_dpl_row(
        label_h,
        barcode.symbol_bounds.y,
        barcode.symbol_bounds.height,
    );

    match barcode.symbology {
        Barcode2dSymbology::Gs1DataMatrix => {
            let _ = write!(
                body,
                "{rot}W1c{mul}{mul}000{row:04}{col:04}200{:03}{:03}~1",
                barcode.cols.min(999),
                barcode.rows.min(999),
            );
            write_dpl_datamatrix_payload(body, barcode);
            body.push('\r');
        }
        Barcode2dSymbology::Gs1DigitalLinkQr | Barcode2dSymbology::QrRaw => {
            let _ = write!(body, "{rot}W1d{mul}{mul}000{row:04}{col:04}2M,");
            write_dpl_sanitized(body, &barcode.payload, false);
            body.push('\r');
        }
    }
}

fn write_dpl_gs1_128_payload(out: &mut String, barcode: &QuantizedBarcode1d) {
    if let Some(gs1) = &barcode.gs1 {
        for token in gs1.tokens() {
            match token {
                Gs1Token::Fnc1 => out.push_str("&G"),
                Gs1Token::Data(chunk) => write_dpl_sanitized(out, chunk, true),
            }
        }
    } else {
        for ch in barcode.payload.chars() {
            if ch == FNC1_SEPARATOR {
                out.push_str("&G");
            } else {
                let mut buf = [0u8; 4];
                write_dpl_sanitized(out, ch.encode_utf8(&mut buf), true);
            }
        }
    }
}

fn write_dpl_datamatrix_payload(out: &mut String, barcode: &QuantizedBarcode2d) {
    if let Some(gs1) = &barcode.gs1 {
        for token in gs1.tokens() {
            match token {
                Gs1Token::Fnc1 => out.push_str("~1"),
                Gs1Token::Data(chunk) => write_dpl_sanitized(out, chunk, false),
            }
        }
    } else {
        for ch in barcode.payload.chars() {
            if ch == FNC1_SEPARATOR {
                out.push_str("~1");
            } else {
                let mut buf = [0u8; 4];
                write_dpl_sanitized(out, ch.encode_utf8(&mut buf), false);
            }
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

/// Maps `PrintJobConfig.darkness` (`-30..=30`) linearly to DPL heat (`00..=30`).
fn map_darkness_to_dpl_heat(darkness: i8) -> i32 {
    let span = i32::from(MAX_DARKNESS) - i32::from(MIN_DARKNESS);
    let offset = i32::from(darkness) - i32::from(MIN_DARKNESS);
    ((offset * DPL_MAX_HEAT + span / 2) / span).clamp(0, DPL_MAX_HEAT)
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
