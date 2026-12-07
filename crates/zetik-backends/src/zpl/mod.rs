//! Hybrid ZPL II transpiler with compressed `^GFA` graphics and full-raster fallback.

// Rust guideline compliant 2026-10-09

mod gfa;

use std::fmt::Write as _;

use zetik_gs1::{FNC1_SEPARATOR, Gs1Token};
use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, Orientation};
use zetik_render::{
    Bitmap1Bit, QuantizedBarcode1d, QuantizedBarcode2d, QuantizedLabel, QuantizedLayer,
    QuantizedLine, QuantizedShapeBox, rasterize,
};

pub use gfa::{decode_zpl_gfa, encode_zpl_gfa};

use crate::config::PrintJobConfig;
use crate::error::BackendError;

/// Maximum ZPL II `^GB` corner rounding level (`0..=8`).
///
/// ZPL II defines rounding index 8 as a full half-dimension semicircle (`radius = min(w, h) / 2`).
const ZPL_MAX_BOX_ROUNDING: i64 = 8;

/// Maximum ZPL II `^BY` module width and `^BQ` magnification factor (`1..=10`).
const ZPL_MAX_BARCODE_MAGNIFICATION: i64 = 10;

/// Compiles one or more quantized labels into a deterministic ZPL II byte stream.
pub(crate) fn compile_zpl2(
    labels: &[QuantizedLabel],
    config: &PrintJobConfig,
) -> Result<Vec<u8>, BackendError> {
    let mut out = String::with_capacity(labels.len().saturating_mul(2048));
    for label in labels {
        emit_label_zpl(&mut out, label, config)?;
    }
    Ok(out.into_bytes())
}

fn emit_label_zpl(
    out: &mut String,
    label: &QuantizedLabel,
    config: &PrintJobConfig,
) -> Result<(), BackendError> {
    let horiz_shift = label.profile.um_to_dots_round(config.offset_x_um)?;
    let vert_shift = label.profile.um_to_dots_round(config.offset_y_um)?;

    out.push_str("^XA\n");
    out.push_str("^CI28\n");
    let _ = writeln!(out, "^PW{}", label.width_dots);
    let _ = writeln!(out, "^LL{}", label.height_dots);

    let home_x = horiz_shift.max(0);
    let home_y = vert_shift.max(0);
    let _ = writeln!(out, "^LH{home_x},{home_y}");
    if horiz_shift < 0 {
        let _ = writeln!(out, "^LS{horiz_shift}");
    }
    if vert_shift < 0 {
        let _ = writeln!(out, "^LT{vert_shift}");
    }

    if let Some(speed) = config.speed {
        let _ = writeln!(out, "^PR{speed}");
    }
    if let Some(darkness) = config.darkness {
        let _ = writeln!(out, "^MD{darkness}");
    }

    if config.force_full_raster {
        let full_bitmap = rasterize(label)?;
        emit_gfa_bitmap(out, 0, 0, &full_bitmap);
    } else {
        for layer in &label.layers {
            emit_layer(out, layer)?;
        }
    }

    let _ = writeln!(out, "^PQ{}", config.copies);
    out.push_str("^XZ\n");
    Ok(())
}

fn emit_layer(out: &mut String, layer: &QuantizedLayer) -> Result<(), BackendError> {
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
            emit_gfa_bitmap(
                out,
                rich_text.bounds.x,
                rich_text.bounds.y,
                &rich_text.raster,
            );
            Ok(())
        }
        QuantizedLayer::DynamicTable(table) => {
            emit_gfa_bitmap(out, table.bounds.x, table.bounds.y, &table.raster);
            Ok(())
        }
        QuantizedLayer::MonochromeGraphic(graphic) => {
            emit_gfa_bitmap(out, graphic.bounds.x, graphic.bounds.y, &graphic.bitmap);
            Ok(())
        }
        QuantizedLayer::Barcode1d(barcode) => {
            emit_barcode_1d(out, barcode);
            Ok(())
        }
        QuantizedLayer::Barcode2d(barcode) => {
            emit_barcode_2d(out, barcode);
            Ok(())
        }
        other => Err(BackendError::UnsupportedLayer {
            backend: "zpl2",
            layer_id: other.layer_id().to_owned(),
            reason: "unrecognized QuantizedLayer variant".to_owned(),
        }),
    }
}

fn emit_shape_box(out: &mut String, box_layer: &QuantizedShapeBox) {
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
    let min_dim = w.min(h);
    let thickness = if box_layer.filled {
        min_dim
    } else {
        box_layer.stroke_dots.max(1).min(min_dim)
    };
    let rounding = compute_zpl_rounding(box_layer.corner_radius_dots, min_dim);

    let _ = writeln!(out, "^FO{x},{y}^GB{w},{h},{thickness},B,{rounding}^FS");
}

fn compute_zpl_rounding(corner_radius_dots: i64, min_dim: i64) -> i64 {
    if corner_radius_dots <= 0 || min_dim <= 0 {
        return 0;
    }
    // ZPL ^GB rounding index r in 0..=8 maps to radius = (r / 8) * (min_dim / 2).
    let scaled = corner_radius_dots
        .saturating_mul(16)
        .saturating_add(min_dim / 2)
        / min_dim;
    scaled.clamp(1, ZPL_MAX_BOX_ROUNDING)
}

fn emit_line(out: &mut String, line: &QuantizedLine) {
    if line.stroke_dots <= 0 {
        return;
    }

    if line.start.y == line.end.y {
        let x0 = line.start.x.min(line.end.x).max(0);
        let x1 = line.start.x.max(line.end.x).max(0);
        let w = x1.saturating_sub(x0).saturating_add(1).max(1);
        let y = line.start.y.saturating_sub(line.stroke_dots / 2).max(0);
        let t = line.stroke_dots;
        let _ = writeln!(out, "^FO{x0},{y}^GB{w},{t},{t},B,0^FS");
    } else if line.start.x == line.end.x {
        let y0 = line.start.y.min(line.end.y).max(0);
        let y1 = line.start.y.max(line.end.y).max(0);
        let h = y1.saturating_sub(y0).saturating_add(1).max(1);
        let x = line.start.x.saturating_sub(line.stroke_dots / 2).max(0);
        let t = line.stroke_dots;
        let _ = writeln!(out, "^FO{x},{y0}^GB{t},{h},{t},B,0^FS");
    } else {
        let x0 = line.start.x.min(line.end.x).max(0);
        let y0 = line.start.y.min(line.end.y).max(0);
        let w = line.start.x.abs_diff(line.end.x).saturating_add(1);
        let h = line.start.y.abs_diff(line.end.y).saturating_add(1);
        let orient = if (line.start.x < line.end.x) == (line.start.y < line.end.y) {
            'L'
        } else {
            'R'
        };
        let _ = writeln!(
            out,
            "^FO{x0},{y0}^GD{w},{h},{},B,{orient}^FS",
            line.stroke_dots
        );
    }
}

fn emit_gfa_bitmap(out: &mut String, x: i64, y: i64, bitmap: &Bitmap1Bit) {
    let total_bytes = bitmap.as_bytes().len();
    let bytes_per_row = bitmap.row_stride_bytes();
    if total_bytes == 0 || bytes_per_row == 0 {
        return;
    }

    let compressed = encode_zpl_gfa(bitmap);
    let _ = writeln!(
        out,
        "^FO{},{}^GFA,{total_bytes},{total_bytes},{bytes_per_row},{compressed}^FS",
        x.max(0),
        y.max(0),
    );
}

fn emit_barcode_1d(out: &mut String, barcode: &QuantizedBarcode1d) {
    let orient = orientation_to_zpl(barcode.rotation);
    let hri = if barcode.show_human_readable {
        'Y'
    } else {
        'N'
    };
    let bar_height = match barcode.rotation {
        Orientation::Deg0 | Orientation::Deg180 => barcode.symbol_bounds.height.max(1),
        Orientation::Deg90 | Orientation::Deg270 => barcode.symbol_bounds.width.max(1),
    };
    let module_w = barcode.module_dots.clamp(1, ZPL_MAX_BARCODE_MAGNIFICATION);
    let ratio = match barcode.symbology {
        Barcode1dSymbology::Itf14 => "2.5",
        Barcode1dSymbology::Gs1128 | Barcode1dSymbology::Code128Raw | Barcode1dSymbology::Ean13 => {
            "2"
        }
    };

    let x = barcode.symbol_bounds.x.max(0);
    let y = barcode.symbol_bounds.y.max(0);

    let _ = writeln!(out, "^BY{module_w},{ratio},{bar_height}");
    match barcode.symbology {
        Barcode1dSymbology::Gs1128 => {
            let _ = write!(
                out,
                "^FO{x},{y}^BC{orient},{bar_height},{hri},N,N,A^FH\\^FD"
            );
            write_gs1_128_payload(out, barcode);
            out.push_str("^FS\n");
        }
        Barcode1dSymbology::Code128Raw => {
            let _ = write!(
                out,
                "^FO{x},{y}^BC{orient},{bar_height},{hri},N,N,A^FH\\^FD"
            );
            write_zpl_escaped(out, &barcode.payload, true, false);
            out.push_str("^FS\n");
        }
        Barcode1dSymbology::Ean13 => {
            let _ = write!(out, "^FO{x},{y}^BE{orient},{bar_height},{hri},N^FH\\^FD");
            write_zpl_escaped(out, &barcode.payload, false, false);
            out.push_str("^FS\n");
        }
        Barcode1dSymbology::Itf14 => {
            let _ = write!(out, "^FO{x},{y}^B2{orient},{bar_height},{hri},N,N^FH\\^FD");
            write_zpl_escaped(out, &barcode.payload, false, false);
            out.push_str("^FS\n");
        }
    }
}

fn emit_barcode_2d(out: &mut String, barcode: &QuantizedBarcode2d) {
    let orient = orientation_to_zpl(barcode.rotation);
    let x = barcode.symbol_bounds.x.max(0);
    let y = barcode.symbol_bounds.y.max(0);
    let module_dots = barcode.module_dots.max(1);

    match barcode.symbology {
        Barcode2dSymbology::Gs1DataMatrix => {
            let _ = write!(
                out,
                "^FO{x},{y}^BX{orient},{module_dots},200,{},{},6,_^FH\\^FD",
                barcode.cols, barcode.rows
            );
            write_gs1_datamatrix_payload(out, barcode);
            out.push_str("^FS\n");
        }
        Barcode2dSymbology::Gs1DigitalLinkQr | Barcode2dSymbology::QrRaw => {
            let mag = module_dots.clamp(1, ZPL_MAX_BARCODE_MAGNIFICATION);
            let _ = write!(out, "^FO{x},{y}^BQ{orient},2,{mag}^FH\\^FDMA,");
            write_zpl_escaped(out, &barcode.payload, false, false);
            out.push_str("^FS\n");
        }
    }
}

fn write_gs1_128_payload(out: &mut String, barcode: &QuantizedBarcode1d) {
    // Leading FNC1 (>8) identifies GS1-128 in ZPL II ^BC.
    out.push_str(">8");
    if let Some(gs1) = &barcode.gs1 {
        for token in gs1.tokens() {
            match token {
                Gs1Token::Fnc1 => out.push_str(">8"),
                Gs1Token::Data(chunk) => write_zpl_escaped(out, chunk, true, false),
            }
        }
    } else {
        for ch in barcode.payload.chars() {
            if ch == FNC1_SEPARATOR {
                out.push_str(">8");
            } else {
                let mut buf = [0u8; 4];
                write_zpl_escaped(out, ch.encode_utf8(&mut buf), true, false);
            }
        }
    }
}

fn write_gs1_datamatrix_payload(out: &mut String, barcode: &QuantizedBarcode2d) {
    // Leading FNC1 (_1 with ^BX escape character '_') identifies GS1 DataMatrix.
    out.push_str("_1");
    if let Some(gs1) = &barcode.gs1 {
        for token in gs1.tokens() {
            match token {
                Gs1Token::Fnc1 => out.push_str("_1"),
                Gs1Token::Data(chunk) => write_zpl_escaped(out, chunk, false, true),
            }
        }
    } else {
        for ch in barcode.payload.chars() {
            if ch == FNC1_SEPARATOR {
                out.push_str("_1");
            } else {
                let mut buf = [0u8; 4];
                write_zpl_escaped(out, ch.encode_utf8(&mut buf), false, true);
            }
        }
    }
}

/// Sanitizes untrusted payload bytes for ZPL II `^FH\^FD...^FS` to prevent command injection.
///
/// Escapes `^` (command prefix), `~` (control prefix), `\` (`^FH` hex escape prefix), and
/// all control / non-ASCII bytes as `\XX`. When `escape_code128_chevron` is true, also
/// escapes `>` (`\3E`) so user data cannot inject `^BC` subset/FNC1 sequences. When
/// `escape_bx_underscore` is true, doubles `_` as `__` for `^BX` escape mode.
fn write_zpl_escaped(
    out: &mut String,
    input: &str,
    escape_code128_chevron: bool,
    escape_bx_underscore: bool,
) {
    for byte in input.bytes() {
        if escape_bx_underscore && byte == b'_' {
            out.push_str("__");
            continue;
        }
        let must_hex = matches!(byte, b'^' | b'~' | b'\\')
            || (escape_code128_chevron && byte == b'>')
            || !(0x20..=0x7E).contains(&byte);
        if must_hex {
            let _ = write!(out, "\\{byte:02X}");
        } else {
            out.push(char::from(byte));
        }
    }
}

const fn orientation_to_zpl(orientation: Orientation) -> char {
    match orientation {
        Orientation::Deg0 => 'N',
        Orientation::Deg90 => 'R',
        Orientation::Deg180 => 'I',
        Orientation::Deg270 => 'B',
    }
}
