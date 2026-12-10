//! Hybrid Sato SBPL transpiler with binary `ESC GB` graphics and full-raster fallback.

// Rust guideline compliant 2026-10-09

use std::fmt::Write as _;

use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, Orientation};
use zetik_render::{
    Bitmap1Bit, DotPoint, QuantizedBarcode1d, QuantizedBarcode2d, QuantizedLabel, QuantizedLayer,
    QuantizedLine, QuantizedShapeBox, rasterize,
};

use crate::common::{has_reverse_text, rotated_anchor_top_left, scale_darkness, write_gs1_payload};
use crate::config::PrintJobConfig;
use crate::error::BackendError;
use crate::rfid::RfidEncodeJob;

/// ASCII Escape (`0x1B`) command introducer in Sato SBPL.
const ESC: u8 = 0x1B;

/// Minimum Sato print darkness level (`ESC #E1`..`ESC #E10`).
const SBPL_MIN_DARKNESS: i32 = 1;

/// Maximum Sato print darkness level (`ESC #E1`..`ESC #E10`).
const SBPL_MAX_DARKNESS: i32 = 10;

/// Maximum line/frame thickness supported by Sato `ESC FW` (`01..=99` dots).
const SBPL_MAX_FRAME_THICKNESS: i64 = 99;

/// Maximum 4-digit media dimension or coordinate accepted by SBPL `ESC A1`/`ESC A3`.
const SBPL_MAX_4DIGIT: i64 = 9_999;

/// Maximum 3-digit bar height field (`999`).
const SBPL_MAX_3DIGIT: i64 = 999;

/// Maximum 3-digit `ESC GB` graphic dimension in 8-dot units (`999`).
const SBPL_MAX_3DIGIT_USIZE: usize = 999;

/// Compiles one or more quantized labels into a deterministic Sato SBPL byte stream.
pub(crate) fn compile_sbpl(
    labels: &[QuantizedLabel],
    config: &PrintJobConfig,
) -> Result<Vec<u8>, BackendError> {
    let mut out = Vec::with_capacity(labels.len().saturating_mul(2048));
    for label in labels {
        emit_label_sbpl(&mut out, label, config)?;
    }
    Ok(out)
}

fn emit_label_sbpl(
    out: &mut Vec<u8>,
    label: &QuantizedLabel,
    config: &PrintJobConfig,
) -> Result<(), BackendError> {
    let offset_x = label.profile.um_to_dots_round(config.offset_x_um)?;
    let offset_y = label.profile.um_to_dots_round(config.offset_y_um)?;

    let height = i64::from(label.height_dots).clamp(1, SBPL_MAX_4DIGIT);
    let width = i64::from(label.width_dots).clamp(1, SBPL_MAX_4DIGIT);

    let mut header = String::with_capacity(128);
    header.push(char::from(ESC));
    header.push('A');
    let _ = write!(header, "\x1BA1{height:04}{width:04}");

    if offset_x != 0 || offset_y != 0 {
        let v_sign = if offset_y < 0 { '-' } else { '+' };
        let h_sign = if offset_x < 0 { '-' } else { '+' };
        let v_abs = offset_y.unsigned_abs().min(SBPL_MAX_4DIGIT as u64);
        let h_abs = offset_x.unsigned_abs().min(SBPL_MAX_4DIGIT as u64);
        let _ = write!(header, "\x1BA3V{v_sign}{v_abs:04}H{h_sign}{h_abs:04}");
    }

    if let Some(speed) = config.speed {
        let _ = write!(header, "\x1BCS{speed}");
    }
    if let Some(darkness) = config.darkness {
        let level = scale_darkness(darkness, SBPL_MIN_DARKNESS, SBPL_MAX_DARKNESS);
        let _ = write!(header, "\x1B#E{level}");
    }
    out.extend_from_slice(header.as_bytes());

    if config.force_full_raster || has_reverse_text(label) {
        let full_bitmap = rasterize(label)?;
        emit_binary_graphic(out, 0, 0, &full_bitmap)?;
    } else {
        for layer in &label.layers {
            emit_layer(out, layer)?;
        }
    }

    let mut trailer = String::with_capacity(96);
    if let Some(rfid) = &config.rfid {
        emit_rfid_write(&mut trailer, rfid);
    }
    let _ = write!(trailer, "\x1BQ{}\x1BZ", config.copies);
    out.extend_from_slice(trailer.as_bytes());
    Ok(())
}

/// Emits the SATO RFID retry/VOID setup and the EPC write.
///
/// `ESC IP0r:<n>,v:<dots>;` sets the retry count and the VOID overstrike length the
/// printer applies on its own after the last failed attempt (`0` keeps the printer
/// default). `ESC IP0e:h,epc:<hex>;` writes the EPC bank in hex. SBPL returns no per-tag
/// result, so no read-back is emitted. The EPC hex was validated by
/// [`RfidEncodeJob::validate`], so it cannot inject commands.
fn emit_rfid_write(out: &mut String, rfid: &RfidEncodeJob) {
    let void_dots = rfid.void_length_dots.unwrap_or(0);
    let _ = write!(out, "\x1BIP0r:{},v:{void_dots};", rfid.max_attempts);
    let _ = write!(out, "\x1BIP0e:h,epc:{};", rfid.epc_hex.to_ascii_uppercase());
}

fn emit_layer(out: &mut Vec<u8>, layer: &QuantizedLayer) -> Result<(), BackendError> {
    match layer {
        QuantizedLayer::ShapeBox(box_layer) => emit_shape_box(out, box_layer),
        QuantizedLayer::Line(line_layer) => emit_line(out, line_layer),
        QuantizedLayer::RichText(rich_text) => emit_binary_graphic(
            out,
            rich_text.bounds.x,
            rich_text.bounds.y,
            &rich_text.raster,
        ),
        QuantizedLayer::DynamicTable(table) => {
            emit_binary_graphic(out, table.bounds.x, table.bounds.y, &table.raster)
        }
        QuantizedLayer::MonochromeGraphic(graphic) => {
            emit_binary_graphic(out, graphic.bounds.x, graphic.bounds.y, &graphic.bitmap)
        }
        QuantizedLayer::Polygon(polygon) => {
            emit_binary_graphic(out, polygon.bounds.x, polygon.bounds.y, &polygon.raster)
        }
        QuantizedLayer::Barcode1d(barcode) => {
            emit_barcode_1d(out, barcode);
            Ok(())
        }
        QuantizedLayer::Barcode2d(barcode) => {
            // `~` opens a control sequence in the symbol data (`~1` is FNC1) and this
            // backend has no verified way to send a literal one.
            if barcode.symbology == Barcode2dSymbology::DataMatrixRaw
                && barcode.payload.contains('~')
            {
                return Err(BackendError::UnsupportedLayer {
                    backend: "sbpl",
                    layer_id: barcode.layer_id.clone(),
                    reason: "raw Data Matrix data holding `~` cannot be sent literally".to_owned(),
                });
            }
            emit_barcode_2d(out, barcode);
            Ok(())
        }
        other => Err(BackendError::UnsupportedLayer {
            backend: "sbpl",
            layer_id: other.layer_id().to_owned(),
            reason: "unrecognized QuantizedLayer variant".to_owned(),
        }),
    }
}

fn emit_shape_box(out: &mut Vec<u8>, box_layer: &QuantizedShapeBox) -> Result<(), BackendError> {
    if box_layer.bounds.width <= 0 || box_layer.bounds.height <= 0 {
        return Ok(());
    }
    if !box_layer.filled && box_layer.stroke_dots <= 0 {
        return Ok(());
    }

    let x = box_layer.bounds.x.max(0);
    let y = box_layer.bounds.y.max(0);
    let w = box_layer.bounds.width.max(1);
    let h = box_layer.bounds.height.max(1);
    let min_dim = w.min(h);

    if box_layer.filled && min_dim > SBPL_MAX_FRAME_THICKNESS {
        let w_u32 = u32::try_from(w).map_err(|_| BackendError::Encoding {
            backend: "sbpl",
            reason: format!("filled box width {w} exceeds u32"),
        })?;
        let h_u32 = u32::try_from(h).map_err(|_| BackendError::Encoding {
            backend: "sbpl",
            reason: format!("filled box height {h} exceeds u32"),
        })?;
        let mut bmp = Bitmap1Bit::new(w_u32, h_u32)?;
        bmp.draw_shape_box(
            zetik_render::DotRect::new(0, 0, w, h),
            0,
            box_layer.corner_radius_dots,
            true,
        );
        return emit_binary_graphic(out, x, y, &bmp);
    }

    let thickness = if box_layer.filled {
        min_dim.clamp(1, SBPL_MAX_FRAME_THICKNESS)
    } else {
        box_layer.stroke_dots.clamp(1, SBPL_MAX_FRAME_THICKNESS)
    };
    let mut cmd = String::with_capacity(48);
    let _ = write!(
        cmd,
        "\x1BV{y}\x1BH{x}\x1BFW{thickness:02}{thickness:02}V{h}H{w}"
    );
    out.extend_from_slice(cmd.as_bytes());
    Ok(())
}

fn emit_line(out: &mut Vec<u8>, line: &QuantizedLine) -> Result<(), BackendError> {
    if line.stroke_dots <= 0 {
        return Ok(());
    }

    let t = line.stroke_dots.clamp(1, SBPL_MAX_FRAME_THICKNESS);
    let mut cmd = String::with_capacity(48);
    if line.start.y == line.end.y {
        let x0 = line.start.x.min(line.end.x).max(0);
        let x1 = line.start.x.max(line.end.x).max(0);
        let len = x1.saturating_sub(x0).saturating_add(1).max(1);
        let y = line.start.y.saturating_sub(t / 2).max(0);
        let _ = write!(cmd, "\x1BV{y}\x1BH{x0}\x1BFW{t:02}H{len}");
        out.extend_from_slice(cmd.as_bytes());
        Ok(())
    } else if line.start.x == line.end.x {
        let y0 = line.start.y.min(line.end.y).max(0);
        let y1 = line.start.y.max(line.end.y).max(0);
        let len = y1.saturating_sub(y0).saturating_add(1).max(1);
        let x = line.start.x.saturating_sub(t / 2).max(0);
        let _ = write!(cmd, "\x1BV{y0}\x1BH{x}\x1BFW{t:02}V{len}");
        out.extend_from_slice(cmd.as_bytes());
        Ok(())
    } else {
        // Standard SBPL ESC FW supports axis-aligned rules only; rasterize diagonals cleanly.
        let half = line.stroke_dots / 2;
        let min_x = line.start.x.min(line.end.x).saturating_sub(half).max(0);
        let min_y = line.start.y.min(line.end.y).saturating_sub(half).max(0);
        let max_x = line.start.x.max(line.end.x).saturating_add(half).max(min_x);
        let max_y = line.start.y.max(line.end.y).saturating_add(half).max(min_y);
        let w = max_x.saturating_sub(min_x).saturating_add(1);
        let h = max_y.saturating_sub(min_y).saturating_add(1);
        let w_u32 = u32::try_from(w).map_err(|_| BackendError::Encoding {
            backend: "sbpl",
            reason: format!("diagonal line width {w} exceeds u32"),
        })?;
        let h_u32 = u32::try_from(h).map_err(|_| BackendError::Encoding {
            backend: "sbpl",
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
        emit_binary_graphic(out, min_x, min_y, &bmp)
    }
}

fn emit_binary_graphic(
    out: &mut Vec<u8>,
    x: i64,
    y: i64,
    bitmap: &Bitmap1Bit,
) -> Result<(), BackendError> {
    let bytes_per_row = bitmap.row_stride_bytes();
    let height_dots = bitmap.height_dots();
    let raw = bitmap.as_bytes();
    if raw.is_empty() || bytes_per_row == 0 || height_dots == 0 {
        return Ok(());
    }

    let height_blocks =
        usize::try_from(height_dots.div_ceil(8)).map_err(|_| BackendError::Encoding {
            backend: "sbpl",
            reason: "bitmap height blocks overflow usize".to_owned(),
        })?;
    if bytes_per_row > SBPL_MAX_3DIGIT_USIZE || height_blocks > SBPL_MAX_3DIGIT_USIZE {
        return Err(BackendError::Encoding {
            backend: "sbpl",
            reason: format!(
                "ESC GB graphic dimensions ({bytes_per_row}x{height_blocks} 8-dot units) exceed 999"
            ),
        });
    }

    let mut header = String::with_capacity(32);
    let _ = write!(
        header,
        "\x1BV{}\x1BH{}\x1BGB{bytes_per_row:03}{height_blocks:03}",
        y.max(0),
        x.max(0),
    );
    out.extend_from_slice(header.as_bytes());

    let padded_rows = height_blocks.saturating_mul(8);
    let padded_bytes = padded_rows.saturating_mul(bytes_per_row);
    out.reserve(padded_bytes);
    out.extend_from_slice(raw);
    if padded_bytes > raw.len() {
        out.resize(out.len().saturating_add(padded_bytes - raw.len()), 0u8);
    }
    Ok(())
}

fn emit_barcode_1d(out: &mut Vec<u8>, barcode: &QuantizedBarcode1d) {
    let (x, y) = rotated_anchor_top_left(barcode.symbol_bounds, barcode.rotation);
    let height = match barcode.rotation {
        Orientation::Deg0 | Orientation::Deg180 => barcode.symbol_bounds.height,
        Orientation::Deg90 | Orientation::Deg270 => barcode.symbol_bounds.width,
    }
    .clamp(1, SBPL_MAX_3DIGIT);
    let narrow = barcode.module_dots.clamp(1, 36);
    let rot = orientation_to_sbpl(barcode.rotation);

    let mut cmd = String::with_capacity(128);
    let _ = write!(cmd, "\x1BV{y}\x1BH{x}\x1B%{rot}");
    match barcode.symbology {
        Barcode1dSymbology::Gs1128 => {
            // Sato ESC BG: Code 128; >G selects Start B (alphanumeric + numeric AIs), >F emits FNC1.
            let _ = write!(cmd, "\x1BBG{narrow:02}{height:03}>G>F");
            write_gs1_payload(
                &mut cmd,
                barcode.gs1.as_ref(),
                &barcode.payload,
                ">F",
                |dst, chunk| write_sbpl_sanitized(dst, chunk, true),
            );
        }
        Barcode1dSymbology::Code128Raw | Barcode1dSymbology::Code128B => {
            // >G selects Start B for general alphanumeric Code 128 payloads.
            let _ = write!(cmd, "\x1BBG{narrow:02}{height:03}>G");
            write_sbpl_sanitized(&mut cmd, &barcode.payload, true);
        }
        Barcode1dSymbology::Ean13 => {
            let prefix = if barcode.show_human_readable {
                "\x1BBD3"
            } else {
                "\x1BB3"
            };
            let _ = write!(cmd, "{prefix}{narrow:02}{height:03}");
            write_sbpl_sanitized(&mut cmd, &barcode.payload, false);
        }
        Barcode1dSymbology::Itf14 => {
            let prefix = if barcode.show_human_readable {
                "\x1BBD2"
            } else {
                "\x1BB2"
            };
            let _ = write!(cmd, "{prefix}{narrow:02}{height:03}");
            write_sbpl_sanitized(&mut cmd, &barcode.payload, false);
        }
    }
    if barcode.rotation != Orientation::Deg0 {
        cmd.push_str("\x1B%0");
    }
    out.extend_from_slice(cmd.as_bytes());
}

fn emit_barcode_2d(out: &mut Vec<u8>, barcode: &QuantizedBarcode2d) {
    let (x, y) = rotated_anchor_top_left(barcode.symbol_bounds, barcode.rotation);
    let rot = orientation_to_sbpl(barcode.rotation);
    let cell = barcode.module_dots.clamp(1, 32);

    let mut cmd = String::with_capacity(160);
    let _ = write!(cmd, "\x1BV{y}\x1BH{x}\x1B%{rot}");
    match barcode.symbology {
        Barcode2dSymbology::Gs1DataMatrix => {
            let _ = write!(
                cmd,
                "\x1BBX0120{cell:02}{cell:02}{:03}{:03}000\x1BDC~1",
                barcode.cols.min(999),
                barcode.rows.min(999),
            );
            write_gs1_payload(
                &mut cmd,
                barcode.gs1.as_ref(),
                &barcode.payload,
                "~1",
                |dst, chunk| write_sbpl_sanitized(dst, chunk, false),
            );
        }
        Barcode2dSymbology::DataMatrixRaw => {
            let _ = write!(
                cmd,
                "\x1BBX0120{cell:02}{cell:02}{:03}{:03}000\x1BDC",
                barcode.cols.min(999),
                barcode.rows.min(999),
            );
            write_sbpl_sanitized(&mut cmd, &barcode.payload, false);
        }
        Barcode2dSymbology::Gs1DigitalLinkQr | Barcode2dSymbology::QrRaw => {
            let mut clean = String::with_capacity(barcode.payload.len());
            write_sbpl_sanitized(&mut clean, &barcode.payload, false);
            let len = clean.len().min(9_999);
            let _ = write!(cmd, "\x1B2D30,M,{cell:02},0,0\x1BDN{len:04},");
            cmd.push_str(&clean[..len]);
        }
    }
    if barcode.rotation != Orientation::Deg0 {
        cmd.push_str("\x1B%0");
    }
    out.extend_from_slice(cmd.as_bytes());
}

/// Sanitizes untrusted payload text for SBPL commands.
///
/// Strips `ESC` (`0x1B`), `STX` (`0x02`), `ETX` (`0x03`), and all non-printable control
/// bytes so untrusted input can never inject SBPL commands or prematurely close a packet.
/// When `escape_code128_chevron` is true, escapes `>` as `>0` to block Code 128 subset injection.
fn write_sbpl_sanitized(out: &mut String, input: &str, escape_code128_chevron: bool) {
    for byte in input.bytes() {
        if escape_code128_chevron && byte == b'>' {
            out.push_str(">0");
            continue;
        }
        if (0x20..=0x7E).contains(&byte) {
            out.push(char::from(byte));
        }
    }
}

const fn orientation_to_sbpl(orientation: Orientation) -> char {
    match orientation {
        Orientation::Deg0 => '0',
        Orientation::Deg90 => '3',
        Orientation::Deg180 => '2',
        Orientation::Deg270 => '1',
    }
}
