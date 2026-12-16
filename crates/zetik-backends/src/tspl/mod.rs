//! Hybrid TSPL2 (TSC / Printronix) transpiler with 1-bit `BITMAP` blocks and full-raster fallback.

// Rust guideline compliant 2026-10-09

use std::fmt::Write as _;

use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, Orientation};
use zetik_render::{
    Bitmap1Bit, QuantizedBarcode1d, QuantizedBarcode2d, QuantizedLabel, QuantizedLayer,
    QuantizedLine, QuantizedShapeBox, ThermalHeadProfile, rasterize,
};

use crate::common::{has_reverse_text, rotated_anchor_top_left, scale_darkness, write_gs1_payload};
use crate::config::PrintJobConfig;
use crate::error::BackendError;
use crate::rfid::RfidEncodeJob;

/// Maximum TSPL2 `DENSITY` burn level (`0..=15`).
///
/// TSC TSPL2 firmware defines print density in `0..=15` with `8` as the nominal midpoint.
const TSPL_MAX_DENSITY: i32 = 15;

/// TSPL2 `BITMAP` drawing mode `0` (overwrite destination buffer).
const TSPL_BITMAP_MODE_OVERWRITE: u8 = 0;

/// TSPL2 `BITMAP` drawing mode `1` (logical OR — white bits remain transparent).
const TSPL_BITMAP_MODE_OR: u8 = 1;

/// Nanometers per tenth of a millimeter (`0.1 mm = 100_000 nm`).
///
/// Used to format `SIZE` and `GAP` dimensions in pure integer arithmetic without floats.
const NM_PER_TENTH_MM: i128 = 100_000;

/// Compiles one or more quantized labels into a deterministic TSPL2 byte stream.
pub(crate) fn compile_tspl2(
    labels: &[QuantizedLabel],
    config: &PrintJobConfig,
) -> Result<Vec<u8>, BackendError> {
    let mut out = Vec::with_capacity(labels.len().saturating_mul(2048));
    for label in labels {
        emit_label_tspl(&mut out, label, config)?;
    }
    Ok(out)
}

fn emit_label_tspl(
    out: &mut Vec<u8>,
    label: &QuantizedLabel,
    config: &PrintJobConfig,
) -> Result<(), BackendError> {
    let horiz_shift = label.profile.um_to_dots_round(config.offset_x_um)?;
    let vert_shift = label.profile.um_to_dots_round(config.offset_y_um)?;

    let width_mm = format_dots_as_mm(i64::from(label.width_dots), label.profile);
    let height_mm = format_dots_as_mm(i64::from(label.height_dots), label.profile);
    let gap_mm = format_dots_as_mm(i64::from(label.gap_dots), label.profile);

    let mut header = String::with_capacity(192);
    let _ = write!(header, "SIZE {width_mm} mm,{height_mm} mm\r\n");
    let _ = write!(header, "GAP {gap_mm} mm,0 mm\r\n");
    header.push_str("DIRECTION 1,0\r\n");
    header.push_str("REFERENCE 0,0\r\n");

    if let Some(speed) = config.speed {
        let _ = write!(header, "SPEED {speed}\r\n");
    }
    if let Some(darkness) = config.darkness {
        let density = scale_darkness(darkness, 0, TSPL_MAX_DENSITY);
        let _ = write!(header, "DENSITY {density}\r\n");
    }
    if horiz_shift != 0 || vert_shift != 0 {
        // TSPL2 SHIFT n[,m] takes vertical offset first (n) and horizontal offset second (m).
        let _ = write!(header, "SHIFT {vert_shift},{horiz_shift}\r\n");
    }
    header.push_str("CLS\r\n");
    out.extend_from_slice(header.as_bytes());

    // BITMAP mode 2 (XOR) is not verified on hardware, so reverse text goes as a full raster.
    if config.force_full_raster || has_reverse_text(label) {
        let full_bitmap = rasterize(label)?;
        emit_bitmap_block(out, 0, 0, &full_bitmap, TSPL_BITMAP_MODE_OVERWRITE);
    } else {
        for layer in &label.layers {
            emit_layer(out, layer)?;
        }
    }

    let mut trailer = String::with_capacity(96);
    if let Some(rfid) = &config.rfid {
        emit_rfid_write(&mut trailer, rfid);
    }
    let _ = write!(trailer, "PRINT {},1\r\n", config.copies);
    out.extend_from_slice(trailer.as_bytes());
    Ok(())
}

/// Emits the TSC RFID retry count, the native VOID overstrike and the EPC write.
///
/// `SET RFIDRETRY` sets how many fresh tags the encoder tries. `SET RFIDVOID` makes the
/// printer strike a failed label with VOID on its own (`ON` keeps the printer's VOID
/// length, a number sets it in dot rows). `RFIDWRITE H,0,<bits>,EPC,"<hex>"` writes the
/// EPC bank from bit 0. TSPL2 returns no per-tag result, so no read-back is emitted.
/// The EPC hex was validated by [`RfidEncodeJob::validate`], so it cannot inject commands.
fn emit_rfid_write(out: &mut String, rfid: &RfidEncodeJob) {
    let _ = write!(out, "SET RFIDRETRY {}\r\n", rfid.max_attempts);
    match rfid.void_length_dots {
        Some(dots) => {
            let _ = write!(out, "SET RFIDVOID {dots}\r\n");
        }
        None => out.push_str("SET RFIDVOID ON\r\n"),
    }
    let _ = write!(
        out,
        "RFIDWRITE H,0,{},EPC,\"{}\"\r\n",
        rfid.epc_len_bits(),
        rfid.epc_hex.to_ascii_uppercase()
    );
}

fn emit_layer(out: &mut Vec<u8>, layer: &QuantizedLayer) -> Result<(), BackendError> {
    match layer {
        QuantizedLayer::ShapeBox(box_layer) => {
            emit_shape_box(out, box_layer);
            Ok(())
        }
        QuantizedLayer::Line(line_layer) => {
            emit_line(out, line_layer);
            Ok(())
        }
        QuantizedLayer::RichText(rich_text) => {
            emit_bitmap_block(
                out,
                rich_text.bounds.x,
                rich_text.bounds.y,
                &rich_text.raster,
                TSPL_BITMAP_MODE_OR,
            );
            Ok(())
        }
        QuantizedLayer::DynamicTable(table) => {
            emit_bitmap_block(
                out,
                table.bounds.x,
                table.bounds.y,
                &table.raster,
                TSPL_BITMAP_MODE_OR,
            );
            Ok(())
        }
        QuantizedLayer::MonochromeGraphic(graphic) => {
            emit_bitmap_block(
                out,
                graphic.bounds.x,
                graphic.bounds.y,
                &graphic.bitmap,
                TSPL_BITMAP_MODE_OR,
            );
            Ok(())
        }
        QuantizedLayer::Polygon(polygon) => {
            emit_bitmap_block(
                out,
                polygon.bounds.x,
                polygon.bounds.y,
                &polygon.raster,
                TSPL_BITMAP_MODE_OR,
            );
            Ok(())
        }
        QuantizedLayer::Barcode1d(barcode) => {
            // In a "128M" symbol `!` opens a subset or function code (`!105` is Start C)
            // and this backend has no verified way to send a literal one.
            if barcode.symbology == Barcode1dSymbology::Code128B && barcode.payload.contains('!') {
                return Err(BackendError::UnsupportedLayer {
                    backend: "tspl2",
                    layer_id: barcode.layer_id.clone(),
                    reason: "subset B Code 128 data holding `!` cannot be sent literally"
                        .to_owned(),
                });
            }
            emit_barcode_1d(out, barcode);
            Ok(())
        }
        QuantizedLayer::Barcode2d(barcode) => {
            emit_barcode_2d(out, barcode);
            Ok(())
        }
        other => Err(BackendError::UnsupportedLayer {
            backend: "tspl2",
            layer_id: other.layer_id().to_owned(),
            reason: "unrecognized QuantizedLayer variant".to_owned(),
        }),
    }
}

fn emit_shape_box(out: &mut Vec<u8>, box_layer: &QuantizedShapeBox) {
    if box_layer.bounds.width <= 0 || box_layer.bounds.height <= 0 {
        return;
    }
    if !box_layer.filled && box_layer.stroke_dots <= 0 {
        return;
    }

    let x = box_layer.bounds.x.max(0);
    let y = box_layer.bounds.y.max(0);
    let w = box_layer.bounds.width.max(1);
    let h = box_layer.bounds.height.max(1);

    let mut cmd = String::with_capacity(64);
    if box_layer.filled {
        let _ = write!(cmd, "BAR {x},{y},{w},{h}\r\n");
    } else {
        let x_end = x.saturating_add(w).saturating_sub(1);
        let y_end = y.saturating_add(h).saturating_sub(1);
        let thickness = box_layer.stroke_dots.max(1).min(w.min(h));
        if box_layer.corner_radius_dots > 0 {
            let radius = box_layer.corner_radius_dots.min(w.min(h) / 2);
            let _ = write!(cmd, "BOX {x},{y},{x_end},{y_end},{thickness},{radius}\r\n");
        } else {
            let _ = write!(cmd, "BOX {x},{y},{x_end},{y_end},{thickness}\r\n");
        }
    }
    out.extend_from_slice(cmd.as_bytes());
}

fn emit_line(out: &mut Vec<u8>, line: &QuantizedLine) {
    if line.stroke_dots <= 0 {
        return;
    }

    let mut cmd = String::with_capacity(64);
    let t = line.stroke_dots.max(1);
    if line.start.y == line.end.y {
        let x0 = line.start.x.min(line.end.x).max(0);
        let x1 = line.start.x.max(line.end.x).max(0);
        let w = x1.saturating_sub(x0).saturating_add(1).max(1);
        let y = line.start.y.saturating_sub(t / 2).max(0);
        let _ = write!(cmd, "BAR {x0},{y},{w},{t}\r\n");
    } else if line.start.x == line.end.x {
        let y0 = line.start.y.min(line.end.y).max(0);
        let y1 = line.start.y.max(line.end.y).max(0);
        let h = y1.saturating_sub(y0).saturating_add(1).max(1);
        let x = line.start.x.saturating_sub(t / 2).max(0);
        let _ = write!(cmd, "BAR {x},{y0},{t},{h}\r\n");
    } else {
        let x1 = line.start.x.max(0);
        let y1 = line.start.y.max(0);
        let x2 = line.end.x.max(0);
        let y2 = line.end.y.max(0);
        let _ = write!(cmd, "DIAGONAL {x1},{y1},{x2},{y2},{t}\r\n");
    }
    out.extend_from_slice(cmd.as_bytes());
}

fn emit_bitmap_block(out: &mut Vec<u8>, x: i64, y: i64, bitmap: &Bitmap1Bit, mode: u8) {
    let bytes_per_row = bitmap.row_stride_bytes();
    let height = bitmap.height_dots();
    let raw = bitmap.as_bytes();
    if raw.is_empty() || bytes_per_row == 0 || height == 0 {
        return;
    }

    let mut header = String::with_capacity(48);
    let _ = write!(
        header,
        "BITMAP {},{},{bytes_per_row},{height},{mode},",
        x.max(0),
        y.max(0),
    );
    out.extend_from_slice(header.as_bytes());
    out.reserve(raw.len().saturating_add(2));
    // TSPL2 BITMAP uses inverted polarity: bit 0 = black (heated), bit 1 = white (unheated).
    // Bitwise inversion also sets trailing row padding bits (0 in Bitmap1Bit) to 1 (white).
    for &byte in raw {
        out.push(!byte);
    }
    out.extend_from_slice(b"\r\n");
}

fn emit_barcode_1d(out: &mut Vec<u8>, barcode: &QuantizedBarcode1d) {
    let (x, y) = rotated_anchor_top_left(barcode.symbol_bounds, barcode.rotation);
    let height = match barcode.rotation {
        Orientation::Deg0 | Orientation::Deg180 => barcode.symbol_bounds.height.max(1),
        Orientation::Deg90 | Orientation::Deg270 => barcode.symbol_bounds.width.max(1),
    };
    let hri = u8::from(barcode.show_human_readable);
    let rot = barcode.rotation.degrees();
    let narrow = barcode.module_dots.max(1);
    let (code_type, wide) = match barcode.symbology {
        Barcode1dSymbology::Gs1128 => ("EAN128", narrow.saturating_mul(2)),
        Barcode1dSymbology::Code128Raw => ("128", narrow.saturating_mul(2)),
        // "128M" takes the subsets from the data: `!104` is Start B.
        Barcode1dSymbology::Code128B => ("128M", narrow.saturating_mul(2)),
        Barcode1dSymbology::Ean13 => ("EAN13", narrow.saturating_mul(2)),
        Barcode1dSymbology::Itf14 => ("25", narrow.saturating_mul(5).saturating_add(1) / 2),
    };

    let mut cmd = String::with_capacity(128);
    let _ = write!(
        cmd,
        "BARCODE {x},{y},\"{code_type}\",{height},{hri},{rot},{narrow},{wide},\""
    );
    if barcode.symbology == Barcode1dSymbology::Gs1128 {
        write_gs1_payload(
            &mut cmd,
            barcode.gs1.as_ref(),
            &barcode.payload,
            "!102",
            write_tspl_escaped,
        );
    } else {
        if barcode.symbology == Barcode1dSymbology::Code128B {
            cmd.push_str("!104");
        }
        write_tspl_escaped(&mut cmd, &barcode.payload);
    }
    cmd.push_str("\"\r\n");
    out.extend_from_slice(cmd.as_bytes());
}

fn emit_barcode_2d(out: &mut Vec<u8>, barcode: &QuantizedBarcode2d) {
    let (x, y) = rotated_anchor_top_left(barcode.symbol_bounds, barcode.rotation);
    let w = barcode.symbol_bounds.width.max(1);
    let h = barcode.symbol_bounds.height.max(1);
    let module = barcode.module_dots.max(1);
    let rot = barcode.rotation.degrees();

    let mut cmd = String::with_capacity(160);
    match barcode.symbology {
        Barcode2dSymbology::Gs1DataMatrix => {
            let _ = write!(
                cmd,
                "DMATRIX {x},{y},{w},{h},x{module},r{rot},row{},col{},\"~1",
                barcode.rows, barcode.cols
            );
            write_gs1_payload(
                &mut cmd,
                barcode.gs1.as_ref(),
                &barcode.payload,
                "~1",
                write_tspl_escaped,
            );
            cmd.push_str("\"\r\n");
        }
        Barcode2dSymbology::DataMatrixRaw => {
            let _ = write!(
                cmd,
                "DMATRIX {x},{y},{w},{h},x{module},r{rot},row{},col{},\"",
                barcode.rows, barcode.cols
            );
            // `~` opens a DMATRIX control sequence: a literal one is sent by its code.
            for chunk in barcode.payload.split_inclusive('~') {
                match chunk.strip_suffix('~') {
                    Some(head) => {
                        write_tspl_escaped(&mut cmd, head);
                        cmd.push_str("~d126");
                    }
                    None => write_tspl_escaped(&mut cmd, chunk),
                }
            }
            cmd.push_str("\"\r\n");
        }
        Barcode2dSymbology::Gs1DigitalLinkQr | Barcode2dSymbology::QrRaw => {
            let cell = module.clamp(1, 10);
            let _ = write!(cmd, "QRCODE {x},{y},M,{cell},A,{rot},M2,\"");
            write_tspl_escaped(&mut cmd, &barcode.payload);
            cmd.push_str("\"\r\n");
        }
    }
    out.extend_from_slice(cmd.as_bytes());
}

/// Sanitizes untrusted payload text inside TSPL2 double-quoted string arguments.
///
/// Escapes `"` as `\["]` and strips CR (`\r`), LF (`\n`), and non-printable control
/// bytes so user data can never break out of a quoted argument or inject TSPL2 commands.
fn write_tspl_escaped(out: &mut String, input: &str) {
    for byte in input.bytes() {
        match byte {
            b'"' => out.push_str("\\[\"]"),
            0x20..=0x7E => out.push(char::from(byte)),
            _ => {}
        }
    }
}

/// Formats thermal dots as integer or one-decimal millimeter text without floating point.
fn format_dots_as_mm(dots: i64, profile: ThermalHeadProfile) -> String {
    let nm = i128::from(dots.max(0)) * i128::from(profile.dot_pitch_nm());
    let tenths = (nm + NM_PER_TENTH_MM / 2) / NM_PER_TENTH_MM;
    let whole = tenths / 10;
    let frac = tenths % 10;
    if frac == 0 {
        format!("{whole}")
    } else {
        format!("{whole}.{frac}")
    }
}
