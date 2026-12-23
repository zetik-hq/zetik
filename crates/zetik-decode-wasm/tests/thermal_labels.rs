//! Decoding of thermal label bitmaps rendered by `zetik-render`.

#![expect(clippy::expect_used, reason = "integration test helper assertions")]

// Rust guideline compliant 2026-10-09

mod common;

use common::{
    DIGITAL_LINK, EAN13_PAYLOAD, GS1_PAYLOAD, ITF14_PAYLOAD, RAW_PAYLOAD, linear, luma, matrix,
    render,
};
use zetik_decode_wasm::{
    DecodedSymbol, Symbology, decode_luma, decode_luma_json, decode_rgba, decode_rgba_json,
};
use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, Orientation};
use zetik_render::Bitmap1Bit;

/// Decodes a bitmap printed as black ink on white media.
fn decode(bitmap: &Bitmap1Bit) -> Vec<DecodedSymbol> {
    decode_luma(
        &luma(bitmap, 0, 255),
        bitmap.width_dots(),
        bitmap.height_dots(),
    )
    .expect("the bitmap is within the input limits")
}

/// Reduces symbols to the pairs that a caller lists.
fn values(symbols: &[DecodedSymbol]) -> Vec<(Symbology, &str)> {
    symbols
        .iter()
        .map(|symbol| (symbol.symbology, symbol.payload.as_str()))
        .collect()
}

#[test]
fn gs1_128_payload_keeps_its_fnc1_separator() {
    let bitmap = render(
        100_000,
        30_000,
        vec![linear(
            Barcode1dSymbology::Gs1128,
            (2_000, 2_000, 96_000, 24_000),
        )],
    );

    assert_eq!(
        values(&decode(&bitmap)),
        [(Symbology::Gs1_128, GS1_PAYLOAD)]
    );
}

#[test]
fn gs1_datamatrix_payload_keeps_its_fnc1_separator() {
    let bitmap = render(
        50_000,
        50_000,
        vec![matrix(
            Barcode2dSymbology::Gs1DataMatrix,
            (10_000, 10_000, 25_000, 25_000),
        )],
    );

    assert_eq!(
        values(&decode(&bitmap)),
        [(Symbology::Gs1DataMatrix, GS1_PAYLOAD)]
    );
}

#[test]
fn digital_link_qr_reads_as_its_uri() {
    let bitmap = render(
        50_000,
        50_000,
        vec![matrix(
            Barcode2dSymbology::Gs1DigitalLinkQr,
            (10_000, 10_000, 30_000, 30_000),
        )],
    );

    assert_eq!(
        values(&decode(&bitmap)),
        [(Symbology::QrCode, DIGITAL_LINK)]
    );
}

/// Label with nine barcodes: some side by side, and two that carry the same value.
fn composite_label() -> Bitmap1Bit {
    render(
        100_000,
        130_000,
        vec![
            linear(Barcode1dSymbology::Gs1128, (2_000, 2_000, 96_000, 16_000)),
            linear(Barcode1dSymbology::Itf14, (2_000, 22_000, 96_000, 16_000)),
            linear(Barcode1dSymbology::Ean13, (2_000, 42_000, 45_000, 16_000)),
            linear(
                Barcode1dSymbology::Code128Raw,
                (48_000, 44_000, 50_000, 16_000),
            ),
            matrix(
                Barcode2dSymbology::Gs1DataMatrix,
                (2_000, 66_000, 25_000, 25_000),
            ),
            matrix(
                Barcode2dSymbology::DataMatrixRaw,
                (32_000, 69_000, 25_000, 25_000),
            ),
            matrix(
                Barcode2dSymbology::Gs1DigitalLinkQr,
                (62_000, 72_000, 30_000, 30_000),
            ),
            linear(Barcode1dSymbology::Ean13, (2_000, 104_000, 45_000, 16_000)),
            matrix(Barcode2dSymbology::QrRaw, (62_000, 109_000, 20_000, 20_000)),
        ],
    )
}

/// Barcodes of the composite label, from top to bottom.
const COMPOSITE_VALUES: [(Symbology, &str); 9] = [
    (Symbology::Gs1_128, GS1_PAYLOAD),
    (Symbology::Itf, ITF14_PAYLOAD),
    (Symbology::Ean13, EAN13_PAYLOAD),
    (Symbology::Code128, RAW_PAYLOAD),
    (Symbology::Gs1DataMatrix, GS1_PAYLOAD),
    (Symbology::DataMatrix, RAW_PAYLOAD),
    (Symbology::QrCode, DIGITAL_LINK),
    (Symbology::Ean13, EAN13_PAYLOAD),
    (Symbology::QrCode, RAW_PAYLOAD),
];

#[test]
fn composite_label_reports_every_symbol_from_top_to_bottom() {
    assert_eq!(values(&decode(&composite_label())), COMPOSITE_VALUES);
}

#[test]
fn composite_label_reads_the_same_in_every_orthogonal_rotation() {
    /// Sorts the pairs, because a rotation changes which symbol is on top.
    fn sorted(mut pairs: Vec<(Symbology, &str)>) -> Vec<(Symbology, &str)> {
        pairs.sort_by_key(|(symbology, payload)| (format!("{symbology:?}"), *payload));
        pairs
    }
    let label = composite_label();

    for orientation in [Orientation::Deg90, Orientation::Deg180, Orientation::Deg270] {
        assert_eq!(
            sorted(values(&decode(&label.rotated(orientation)))),
            sorted(COMPOSITE_VALUES.to_vec()),
            "{orientation:?}"
        );
    }
}

#[test]
fn low_contrast_capture_reads_like_a_clean_one() {
    let label = composite_label();

    let symbols = decode_luma(
        &luma(&label, 110, 160),
        label.width_dots(),
        label.height_dots(),
    )
    .expect("the bitmap is within the input limits");

    assert_eq!(values(&symbols), COMPOSITE_VALUES);
}

#[test]
fn bounds_locate_a_symbol_in_the_submitted_image() {
    /// Converts millimeters to dots at 203 dpi.
    fn dots(millimeters: u32) -> u32 {
        millimeters * 203 * 10 / 254
    }
    let label = render(
        60_000,
        40_000,
        vec![linear(
            Barcode1dSymbology::Ean13,
            (5_000, 4_000, 45_000, 12_000),
        )],
    );

    // Barcode frame after each clockwise turn, in millimeters: left, top, right, bottom.
    for (orientation, [left, top, right, bottom]) in [
        (Orientation::Deg0, [5, 4, 50, 16]),
        (Orientation::Deg90, [24, 5, 36, 50]),
        (Orientation::Deg180, [10, 24, 55, 36]),
        (Orientation::Deg270, [4, 10, 16, 55]),
    ] {
        let symbols = decode(&label.rotated(orientation));
        let [symbol] = symbols.as_slice() else {
            panic!("{orientation:?}: expected one symbol, got {symbols:?}");
        };
        let bounds = symbol.bounds.expect("a linear barcode has a position");

        // The text under the bars takes part of the frame, so the box can be smaller.
        let inside = bounds.x + 2 >= dots(left)
            && bounds.y + 2 >= dots(top)
            && bounds.x + bounds.width <= dots(right) + 2
            && bounds.y + bounds.height <= dots(bottom) + 2;
        let covers_half =
            bounds.width >= dots(right - left) / 2 && bounds.height >= dots(bottom - top) / 2;
        assert!(inside && covers_half, "{orientation:?}: {bounds:?}");
    }
}

/// Copies the printed area of a label, and inverts some of its pixels at random.
///
/// The copy keeps `margin` white pixels on each side, and a negative margin cuts into the
/// print. About `per_mille` pixels in a thousand change. The generator has a fixed seed.
fn damaged(label: &Bitmap1Bit, margin: i64, per_mille: u32) -> (Vec<u8>, u32, u32) {
    let (width, height) = (
        i64::from(label.width_dots()),
        i64::from(label.height_dots()),
    );
    let columns: Vec<i64> = (0..width)
        .filter(|&x| (0..height).any(|y| label.get_dot(x, y)))
        .collect();
    let rows: Vec<i64> = (0..height)
        .filter(|&y| (0..width).any(|x| label.get_dot(x, y)))
        .collect();
    let (left, right) = (columns[0] - margin, columns[columns.len() - 1] + margin);
    let (top, bottom) = (rows[0] - margin, rows[rows.len() - 1] + margin);

    let mut state = 0x2545_F491_u32;
    let pixels = (top..=bottom)
        .flat_map(|y| (left..=right).map(move |x| (x, y)))
        .map(|(x, y)| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let inverted = (state >> 16) % 1_000 < per_mille;
            if label.get_dot(x, y) == inverted {
                255
            } else {
                0
            }
        })
        .collect();
    let size = |first: i64, last: i64| u32::try_from(last - first + 1).expect("a label side");
    (pixels, size(left, right), size(top, bottom))
}

#[test]
fn bounds_read_from_a_damaged_label_stay_inside_the_image() {
    for layer in [
        matrix(Barcode2dSymbology::Gs1DigitalLinkQr, (0, 0, 30_000, 30_000)),
        matrix(Barcode2dSymbology::Gs1DataMatrix, (0, 0, 30_000, 30_000)),
        linear(Barcode1dSymbology::Ean13, (0, 0, 40_000, 30_000)),
    ] {
        let name = format!("{layer:?}");
        let label = render(40_000, 30_000, vec![layer]);
        let mut located = 0;
        for orientation in [
            Orientation::Deg0,
            Orientation::Deg90,
            Orientation::Deg180,
            Orientation::Deg270,
        ] {
            let label = label.rotated(orientation);
            for margin in [-4, -2, -1, 0, 1, 2, 4, 12, 30] {
                for per_mille in [0, 5, 20] {
                    let (pixels, width, height) = damaged(&label, margin, per_mille);
                    let symbols = decode_luma(&pixels, width, height)
                        .expect("the copy is within the input limits");
                    for bounds in symbols.iter().filter_map(|symbol| symbol.bounds) {
                        located += 1;
                        assert!(
                            bounds.x + bounds.width <= width && bounds.y + bounds.height <= height,
                            "{orientation:?}, margin {margin}, {per_mille} per mille: {bounds:?}"
                        );
                    }
                }
            }
        }
        assert!(located > 0, "no damaged copy was readable: {name}");
    }
}

#[test]
fn rgba_pixels_read_like_luma_pixels() {
    let label = composite_label();
    let blue_on_cream = label.to_rgba_with_colors([20, 30, 120, 255], [250, 240, 200, 255]);

    let symbols = decode_rgba(&blue_on_cream, label.width_dots(), label.height_dots())
        .expect("the bitmap is within the input limits");

    assert_eq!(values(&symbols), COMPOSITE_VALUES);
}

#[test]
fn transparent_media_reads_as_white() {
    let label = composite_label();
    let ink_on_nothing = label.to_rgba_with_colors([0, 0, 0, 255], [0, 0, 0, 0]);

    let symbols = decode_rgba(&ink_on_nothing, label.width_dots(), label.height_dots())
        .expect("the bitmap is within the input limits");

    assert_eq!(values(&symbols), COMPOSITE_VALUES);
}

#[test]
fn browser_entry_points_return_the_symbols_as_json() {
    let bitmap = render(
        100_000,
        30_000,
        vec![linear(
            Barcode1dSymbology::Gs1128,
            (2_000, 2_000, 96_000, 24_000),
        )],
    );
    let (width, height) = (bitmap.width_dots(), bitmap.height_dots());

    for json in [
        decode_rgba_json(&bitmap.to_rgba(), width, height).ok(),
        decode_luma_json(&luma(&bitmap, 0, 255), width, height).ok(),
    ] {
        let json = json.expect("the bitmap is within the input limits");
        let symbols: serde_json::Value =
            serde_json::from_str(&json).expect("the result is valid JSON");

        assert_eq!(symbols.as_array().map(Vec::len), Some(1), "{json}");
        assert_eq!(symbols[0]["symbology"], "gs1_128");
        assert_eq!(symbols[0]["payload"], "010950600013435210LOT42\u{1d}21SER7");
        for side in ["x", "y", "width", "height"] {
            assert!(symbols[0]["bounds"][side].is_u64(), "{side}: {json}");
        }
    }
}
