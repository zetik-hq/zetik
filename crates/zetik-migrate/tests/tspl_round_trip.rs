//! TSPL import: hand-written streams through the interpreter, the decompiler and Zetik.
//!
//! The streams live in `tests/fixtures/tspl/` so the corpus harness can run them too.
//! Each one is small enough to check by hand, and each test pins hand-counted facts so
//! the legacy interpreter and Zetik cannot agree on a shared mistake. Shapes, reverse
//! areas and barcodes must match dot for dot. Text uses a substitute font on both sides,
//! so only its bounding box is compared, within two dots.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_expr::EvalContext;
use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, DocumentId, Layer, ValidationProfile};
use zetik_migrate::{
    ElementKind, Import, ImportOptions, MigrateError, ReferenceRender, SkipReason, decompile,
    interpret, parse_tspl,
};
use zetik_render::{Bitmap1Bit, DotRect, ThermalHeadProfile, prepare_label, rasterize};

const SHAPES: &[u8] = include_bytes!("fixtures/tspl/shapes.tspl");
const REVERSE: &[u8] = include_bytes!("fixtures/tspl/reverse.tspl");
const CODE128: &[u8] = include_bytes!("fixtures/tspl/code128.tspl");
const TEXT: &[u8] = include_bytes!("fixtures/tspl/text.tspl");
const CARTON: &[u8] = include_bytes!("fixtures/tspl/carton.tspl");
const UNKNOWN_COMMANDS: &[u8] = include_bytes!("fixtures/tspl/unknown_commands.tspl");

const ALL_PROFILES: [ThermalHeadProfile; 3] = [
    ThermalHeadProfile::Dpi203,
    ThermalHeadProfile::Dpi300,
    ThermalHeadProfile::Dpi600,
];

fn import(tspl: &[u8], profile: ThermalHeadProfile) -> (ReferenceRender, Import) {
    let stream = parse_tspl(tspl);
    let reference = interpret(&stream, profile).expect("stream interprets");
    let options = ImportOptions::new(DocumentId::from_bytes([3; 16])).with_profile(profile);
    let import = decompile(&stream, &options).expect("stream decompiles");
    (reference, import)
}

/// Returns `(reference render, Zetik raster)` for a stream that must import completely.
fn both_rasters(tspl: &[u8], profile: ThermalHeadProfile) -> (ReferenceRender, Bitmap1Bit) {
    let (reference, import) = import(tspl, profile);
    assert!(!reference.incomplete, "skipped: {:?}", reference.skipped);
    assert!(
        !import.report.incomplete,
        "skipped: {:?}",
        import.report.skipped_commands
    );
    let validation = import.document.validate(ValidationProfile::Standard);
    assert!(validation.is_valid(), "{:?}", validation.diagnostics);

    let pages = prepare_label(
        &import.document,
        &EvalContext::new(),
        profile,
        &import.assets,
    )
    .expect("imported document quantizes");
    assert_eq!(pages.len(), 1);
    let zetik = rasterize(&pages[0]).expect("imported document rasterizes");
    assert_eq!(
        (zetik.width_dots(), zetik.height_dots()),
        (
            reference.raster.width_dots(),
            reference.raster.height_dots()
        )
    );
    (reference, zetik)
}

fn assert_dot_exact(tspl: &[u8], profile: ThermalHeadProfile) -> Bitmap1Bit {
    let (reference, zetik) = both_rasters(tspl, profile);
    assert!(zetik == reference.raster, "rasters differ at {profile:?}");
    zetik
}

/// Bounding box of the black dots of `raster` inside `area`.
fn ink_bounds(raster: &Bitmap1Bit, area: DotRect) -> DotRect {
    let (mut left, mut top, mut right, mut bottom) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            if raster.get_dot(x, y) {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x);
                bottom = bottom.max(y);
            }
        }
    }
    assert!(left <= right, "area has no black dot");
    DotRect::new(left, top, right - left + 1, bottom - top + 1)
}

fn whole(raster: &Bitmap1Bit) -> DotRect {
    DotRect::new(
        0,
        0,
        i64::from(raster.width_dots()),
        i64::from(raster.height_dots()),
    )
}

fn assert_within_two_dots(actual: DotRect, expected: DotRect) {
    for (name, got, want) in [
        ("left", actual.x, expected.x),
        ("top", actual.y, expected.y),
        (
            "right",
            actual.x + actual.width,
            expected.x + expected.width,
        ),
        (
            "bottom",
            actual.y + actual.height,
            expected.y + expected.height,
        ),
    ] {
        assert!(
            (got - want).abs() <= 2,
            "{name} edge: Zetik {got}, reference {want}"
        );
    }
}

#[test]
fn bars_and_boxes_round_trip_dot_exact() {
    for profile in ALL_PROFILES {
        let zetik = assert_dot_exact(SHAPES, profile);
        // BAR 10 x 6, BOX 20 x 10 minus its 16 x 6 interior, BAR 30 x 3.
        assert_eq!(zetik.black_dot_count(), 60 + 104 + 90);
        assert_eq!(
            ink_bounds(&zetik, whole(&zetik)),
            DotRect::new(4, 4, 34, 19)
        );
        // BOX corners are inclusive: dot (37, 13) is ink, the interior is white.
        assert!(zetik.get_dot(37, 13) && !zetik.get_dot(38, 13));
        assert!(zetik.get_dot(19, 5) && !zetik.get_dot(20, 6));
    }
}

#[test]
fn shapes_are_interpreted_with_their_kind_and_bounds() {
    let (reference, import) = import(SHAPES, ThermalHeadProfile::Dpi203);

    let seen: Vec<(ElementKind, DotRect, u32)> = reference
        .elements
        .iter()
        .map(|e| (e.kind, e.bounds, e.line))
        .collect();
    assert_eq!(
        seen,
        vec![
            (ElementKind::Line, DotRect::new(5, 4, 10, 6), 6),
            (ElementKind::Box, DotRect::new(18, 4, 20, 10), 7),
            (ElementKind::Line, DotRect::new(4, 20, 30, 3), 8),
        ]
    );
    assert_eq!(
        (import.report.width_dots, import.report.height_dots),
        (40, 30)
    );
    assert!(!import.report.width_inferred && !import.report.height_inferred);
    assert_eq!(import.report.native_elements.len(), 3);
}

#[test]
fn reverse_area_over_a_bar_round_trips_dot_exact() {
    for profile in ALL_PROFILES {
        let zetik = assert_dot_exact(REVERSE, profile);
        // Columns 0..=9 and 20..=29 stay black, columns 10..=19 are inverted to white.
        assert_eq!(zetik.black_dot_count(), 200);
        assert!(!zetik.get_dot(15, 5));
        assert!(zetik.get_dot(25, 5));
    }
}

#[test]
fn code128_round_trips_dot_exact() {
    let (reference, zetik) = both_rasters(CODE128, ThermalHeadProfile::Dpi203);
    assert!(zetik == reference.raster, "rasters differ");
    // 75 mm x 7.5 mm at 8 dots per millimeter.
    assert_eq!((zetik.width_dots(), zetik.height_dots()), (600, 60));
    // Start B is 11010010000 with a 2-dot module: bar, bar, space, bar.
    assert!(!zetik.get_dot(59, 10));
    assert!(zetik.get_dot(60, 10) && zetik.get_dot(63, 49));
    assert!(!zetik.get_dot(64, 10));
    assert!(zetik.get_dot(66, 10));
    assert!(!zetik.get_dot(60, 9) && !zetik.get_dot(60, 50));

    let barcode = reference.elements[0]
        .barcode
        .as_ref()
        .expect("barcode facts");
    assert_eq!(barcode.symbology, Barcode1dSymbology::Code128Raw);
    assert_eq!(barcode.data, "Ab12");
    assert_eq!(barcode.module_dots, 2);
    // Start, four data characters and the check character at 11 modules, stop at 13.
    assert_eq!(reference.elements[0].bounds, DotRect::new(60, 10, 158, 40));
}

#[test]
fn code128_round_trips_at_every_density() {
    // The module must reach 190 µm: 2 dots at 203 dpi, 3 at 300 dpi, 5 at 600 dpi.
    for (profile, module) in [
        (ThermalHeadProfile::Dpi203, 2_i64),
        (ThermalHeadProfile::Dpi300, 3),
        (ThermalHeadProfile::Dpi600, 5),
    ] {
        let tspl = format!(
            "SIZE 1200 dot,60 dot\r\nCLS\r\nBARCODE 60,10,\"128\",40,0,0,{module},{},\"12345678\"\r\nPRINT 1\r\n",
            2 * module
        );
        let zetik = assert_dot_exact(tspl.as_bytes(), profile);
        assert!(zetik.get_dot(60, 10));
    }
}

#[test]
fn text_bounding_box_round_trips_within_two_dots() {
    for profile in ALL_PROFILES {
        let (reference, zetik) = both_rasters(TEXT, profile);
        let expected = ink_bounds(&reference.raster, whole(&zetik));
        assert_within_two_dots(ink_bounds(&zetik, whole(&zetik)), expected);
        // The cell starts at the TEXT position, so the ink never starts above or left of it.
        assert!(expected.x >= 10 && expected.y >= 5);
    }
}

#[test]
fn scalable_font_size_is_read_in_points() {
    // 12 points are one sixth of an inch: 34 dots at 203 dpi, 50 at 300, 100 at 600.
    for (profile, cell_dots) in [
        (ThermalHeadProfile::Dpi203, 34_i64),
        (ThermalHeadProfile::Dpi300, 50),
        (ThermalHeadProfile::Dpi600, 100),
    ] {
        let (reference, _) = import(TEXT, profile);
        let ink = reference.elements[0].bounds;
        // Capital letters fill between half and all of the cell height.
        assert!(
            ink.height * 2 > cell_dots && ink.height <= cell_dots,
            "{profile:?}: ink height {} for a {cell_dots}-dot cell",
            ink.height
        );
    }
}

#[test]
fn carton_label_round_trips_outside_its_text() {
    let (reference, zetik) = both_rasters(CARTON, ThermalHeadProfile::Dpi203);

    assert_eq!((zetik.width_dots(), zetik.height_dots()), (800, 480));
    let kinds: Vec<ElementKind> = reference.elements.iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        vec![
            ElementKind::Box,
            ElementKind::Line,
            ElementKind::Text,
            ElementKind::Text,
            ElementKind::Barcode,
            ElementKind::Line,
            ElementKind::ReverseArea,
        ]
    );

    let text_areas: Vec<DotRect> = reference
        .elements
        .iter()
        .filter(|e| e.kind == ElementKind::Text)
        .map(|e| e.bounds)
        .collect();
    for area in &text_areas {
        assert_within_two_dots(ink_bounds(&zetik, *area), *area);
    }
    let in_text = |x: i64, y: i64| {
        text_areas.iter().any(|a| {
            (a.x - 2..a.x + a.width + 2).contains(&x) && (a.y - 2..a.y + a.height + 2).contains(&y)
        })
    };
    for y in 0..480 {
        for x in 0..800 {
            assert!(
                in_text(x, y) || zetik.get_dot(x, y) == reference.raster.get_dot(x, y),
                "dot ({x}, {y}) differs outside the text"
            );
        }
    }
    // The reverse area turns the middle of the 200 x 60 bar white and keeps its rim.
    assert!(zetik.get_dot(565, 385) && !zetik.get_dot(660, 410));
}

/// A stream with one bar at (4,4), 8 x 2 dots, then a `BITMAP` of one byte per row.
fn bar_then_bitmap(x: i64, mode: u8, rows: &[u8]) -> Vec<u8> {
    let header = format!(
        "SIZE 40 dot,30 dot\nCLS\nBAR 4,4,8,2\nBITMAP {x},4,1,{},{mode},",
        rows.len()
    );
    let mut source = header.into_bytes();
    source.extend_from_slice(rows);
    source.extend_from_slice(b"\nPRINT 1\n");
    source
}

#[test]
fn bitmap_round_trips_dot_exact_as_an_embedded_image() {
    // Away from the bar, overwrite mode. A zero bit is black: 0x0F is black on the four
    // left dots, 0xF0 on the four right dots.
    let source = bar_then_bitmap(20, 0, &[0x0F, 0xF0]);
    let zetik = assert_dot_exact(&source, ThermalHeadProfile::Dpi203);
    assert_eq!(zetik.black_dot_count(), 16 + 8);
    assert!(zetik.get_dot(20, 4) && !zetik.get_dot(24, 4));
    assert!(!zetik.get_dot(20, 5) && zetik.get_dot(24, 5));

    let (_, import) = import(&source, ThermalHeadProfile::Dpi203);
    assert_eq!(import.report.embedded_images.len(), 1);
    assert_eq!(
        import.report.embedded_images[0].bounds,
        DotRect::new(20, 4, 8, 2)
    );
    assert_eq!(import.report.raster_fallbacks.len(), 0);
}

#[test]
fn bitmap_modes_or_and_xor_combine_with_the_dots_below() {
    // The image covers the bar exactly; its left half is black on both rows.
    let or = assert_dot_exact(
        &bar_then_bitmap(4, 1, &[0x0F, 0x0F]),
        ThermalHeadProfile::Dpi203,
    );
    assert_eq!(or.black_dot_count(), 16);
    // XOR turns the left half of the bar white.
    let xor = assert_dot_exact(
        &bar_then_bitmap(4, 2, &[0x0F, 0x0F]),
        ThermalHeadProfile::Dpi203,
    );
    assert_eq!(xor.black_dot_count(), 8);
    assert!(!xor.get_dot(4, 4) && xor.get_dot(8, 4));
}

#[test]
fn bitmap_in_overwrite_mode_replaces_the_dots_of_the_bar_below() {
    // The bitmap covers the right half of the bar and two dots past it. A zero bit is
    // black: 0xF0 leaves the four left dots of each row white.
    let source = bar_then_bitmap(8, 0, &[0xF0, 0xF0]);
    let zetik = assert_dot_exact(&source, ThermalHeadProfile::Dpi203);
    // Left half of the bar, then the four right dots of each bitmap row.
    assert_eq!(zetik.black_dot_count(), 8 + 8);
    assert!(zetik.get_dot(7, 4) && !zetik.get_dot(8, 4) && !zetik.get_dot(11, 5));
    assert!(zetik.get_dot(12, 4) && zetik.get_dot(15, 5) && !zetik.get_dot(16, 4));

    let (_, import) = import(&source, ThermalHeadProfile::Dpi203);
    assert_eq!(import.report.embedded_images.len(), 1);
    assert_eq!(import.report.raster_fallbacks.len(), 0);
}

/// A bottom-up 1-bit BMP file, 8 dots wide, whose palette entry `black` is black.
///
/// `rows` are given top first, one byte each, most significant bit on the left.
fn bmp_8_wide(rows: &[u8], black: u8) -> Vec<u8> {
    let height = u32::try_from(rows.len()).expect("few rows");
    let data_len = height * 4;
    let mut file = b"BM".to_vec();
    file.extend_from_slice(&(62 + data_len).to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&62_u32.to_le_bytes());
    file.extend_from_slice(&40_u32.to_le_bytes());
    file.extend_from_slice(&8_i32.to_le_bytes());
    file.extend_from_slice(&i32::try_from(height).expect("few rows").to_le_bytes());
    file.extend_from_slice(&1_u16.to_le_bytes());
    file.extend_from_slice(&1_u16.to_le_bytes());
    file.extend_from_slice(&[0; 24]);
    let (dark, light) = ([0, 0, 0, 0], [0xFF, 0xFF, 0xFF, 0]);
    let palette = if black == 0 {
        [dark, light]
    } else {
        [light, dark]
    };
    file.extend_from_slice(&palette.concat());
    for row in rows.iter().rev() {
        file.extend_from_slice(&[*row, 0, 0, 0]);
    }
    file
}

fn download_then_putbmp(file: &[u8]) -> Vec<u8> {
    let mut source = format!("DOWNLOAD \"LOGO.BMP\",{},", file.len()).into_bytes();
    source.extend_from_slice(file);
    source.extend_from_slice(b"\nSIZE 40 dot,30 dot\nCLS\nPUTBMP 4,3,\"LOGO.BMP\"\nPRINT 1\n");
    source
}

#[test]
fn downloaded_bmp_file_is_drawn_where_putbmp_places_it() {
    // Palette entry 1 is black: a set bit is a black dot. Top row 0xF0, bottom row 0x01.
    let source = download_then_putbmp(&bmp_8_wide(&[0xF0, 0x01], 1));
    let zetik = assert_dot_exact(&source, ThermalHeadProfile::Dpi203);
    assert_eq!(zetik.black_dot_count(), 4 + 1);
    assert!(zetik.get_dot(4, 3) && zetik.get_dot(7, 3) && !zetik.get_dot(8, 3));
    assert!(zetik.get_dot(11, 4) && !zetik.get_dot(10, 4));

    let (_, import) = import(&source, ThermalHeadProfile::Dpi203);
    assert_eq!(import.report.embedded_images.len(), 1);
    assert_eq!(import.report.embedded_images[0].command, "PUTBMP");
    assert_eq!(
        import.report.embedded_images[0].bounds,
        DotRect::new(4, 3, 8, 2)
    );
}

#[test]
fn bmp_palette_decides_which_bit_value_is_black() {
    // Palette entry 0 is black: a clear bit is a black dot.
    let source = download_then_putbmp(&bmp_8_wide(&[0xF0, 0xFF], 0));
    let zetik = assert_dot_exact(&source, ThermalHeadProfile::Dpi203);
    assert_eq!(zetik.black_dot_count(), 4);
    assert!(!zetik.get_dot(4, 3) && zetik.get_dot(8, 3) && zetik.get_dot(11, 3));
}

/// A 1-bit BMP file of `width` by `height` white dots.
fn blank_bmp(width: i32, height: i32) -> Vec<u8> {
    let stride = usize::try_from((width + 31) / 32 * 4).expect("positive width");
    let rows = usize::try_from(height).expect("positive height");
    let mut file = b"BM".to_vec();
    file.extend_from_slice(&[0; 8]);
    file.extend_from_slice(&62_u32.to_le_bytes());
    file.extend_from_slice(&40_u32.to_le_bytes());
    file.extend_from_slice(&width.to_le_bytes());
    file.extend_from_slice(&height.to_le_bytes());
    file.extend_from_slice(&1_u16.to_le_bytes());
    file.extend_from_slice(&1_u16.to_le_bytes());
    file.extend_from_slice(&[0; 24]);
    // Entry 0 is white and entry 1 black: the clear bits below are white dots.
    file.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0]);
    file.resize(62 + stride * rows, 0);
    file
}

fn skipped_count(source: &[u8], name: &str) -> usize {
    let stream = parse_tspl(source);
    let skipped = interpret(&stream, ThermalHeadProfile::Dpi203).map(|r| r.skipped);
    skipped
        .unwrap_or_default()
        .iter()
        .filter(|s| s.name == name && s.reason == SkipReason::UnsupportedParameters)
        .count()
}

#[test]
fn bmp_one_dot_wider_than_a_label_can_be_is_reported() {
    // 32 000 dots is the widest label; the file one dot wider is not decoded.
    assert_eq!(
        skipped_count(&download_then_putbmp(&blank_bmp(32_000, 1)), "PUTBMP"),
        0
    );
    assert_eq!(
        skipped_count(&download_then_putbmp(&blank_bmp(32_001, 1)), "PUTBMP"),
        1
    );
}

#[test]
fn putbmp_placements_share_the_raster_budget_of_the_import() {
    // One placement holds 16 000 000 dots: four fill the 64 000 000 dot budget, and the
    // fifth is one placement over.
    let file = blank_bmp(4_000, 4_000);
    let mut source = format!("DOWNLOAD \"LOGO.BMP\",{},", file.len()).into_bytes();
    source.extend_from_slice(&file);
    source.extend_from_slice(b"\nSIZE 4000 dot,4000 dot\nCLS\n");
    for _ in 0..5 {
        source.extend_from_slice(b"PUTBMP 0,0,\"LOGO.BMP\"\n");
    }
    source.extend_from_slice(b"PRINT 1\n");
    assert_eq!(skipped_count(&source, "PUTBMP"), 1);
}

#[test]
fn download_one_byte_over_the_stored_file_cap_is_reported() {
    const CAP: usize = 8 * 1024 * 1024;
    assert_eq!(
        skipped_count(&download_then_putbmp(&vec![0; CAP]), "DOWNLOAD"),
        0
    );
    assert_eq!(
        skipped_count(&download_then_putbmp(&vec![0; CAP + 1]), "DOWNLOAD"),
        1
    );
}

#[test]
fn putbmp_of_a_missing_or_unreadable_file_is_reported() {
    let mut truncated = bmp_8_wide(&[0xF0, 0x01], 1);
    truncated.truncate(64);
    let mut compressed = bmp_8_wide(&[0xF0, 0x01], 1);
    compressed[30] = 1;
    for source in [
        b"SIZE 40 dot,30 dot\nCLS\nBAR 0,0,2,2\nPUTBMP 4,3,\"NONE.BMP\"\nPRINT 1\n".to_vec(),
        download_then_putbmp(&truncated),
        download_then_putbmp(&compressed),
        download_then_putbmp(b"not a bitmap"),
    ] {
        let stream = parse_tspl(&source);
        let skipped = interpret(&stream, ThermalHeadProfile::Dpi203).map(|r| r.skipped);
        let skipped = skipped.unwrap_or_default();
        assert!(
            skipped
                .iter()
                .any(|s| s.name == "PUTBMP" && s.reason == SkipReason::UnsupportedParameters),
            "{skipped:?}"
        );
    }
}

/// A 50 mm x 30 mm label with one `QRCODE` whose settings are `settings`.
fn qrcode_label(settings: &str) -> Vec<u8> {
    format!(
        "SIZE 50 mm,30 mm\nCLS\nQRCODE 40,48,{settings},\"https://example.com/a/AT-000318\"\nPRINT 1\n"
    )
    .into_bytes()
}

#[test]
fn qrcode_round_trips_dot_exact_as_a_raw_qr_code_layer() {
    let tspl = qrcode_label("M,6,A,0,M2,S7");
    let raster = assert_dot_exact(&tspl, ThermalHeadProfile::Dpi300);

    // 32 bytes at error correction M need version 3: 29 modules of 6 dots a side.
    assert_eq!(
        ink_bounds(&raster, whole(&raster)),
        DotRect::new(40, 48, 174, 174)
    );
    // Finder pattern: a 7-module dark ring around a light ring around a dark center.
    assert!(raster.get_dot(40, 48) && raster.get_dot(81, 48));
    assert!(!raster.get_dot(46, 54) && raster.get_dot(52, 60));

    let (reference, import) = import(&tspl, ThermalHeadProfile::Dpi300);
    assert_eq!(reference.elements[0].kind, ElementKind::Matrix);
    assert_eq!(import.report.raster_fallbacks.len(), 0);
    let [Layer::Barcode2d(layer)] = import.document.layers.as_slice() else {
        panic!("expected one matrix layer: {:?}", import.document.layers);
    };
    assert_eq!(layer.symbology, Barcode2dSymbology::QrRaw);
    assert_eq!(
        layer.data_expr.as_deref(),
        Some("\"https://example.com/a/AT-000318\"")
    );
}

#[test]
fn qrcode_settings_the_zetik_encoder_cannot_reproduce_are_reported() {
    // Error correction H, manual mode, a quarter turn, and QR Code model 1 (also the
    // model when the command names none).
    for settings in [
        "H,6,A,0,M2,S7",
        "M,6,M,0,M2,S7",
        "M,6,A,90,M2,S7",
        "M,6,A,0,M1,S7",
        "M,6,A,0",
    ] {
        let stream = parse_tspl(&qrcode_label(settings));
        let reference = interpret(&stream, ThermalHeadProfile::Dpi300).expect("interprets");
        assert_eq!(reference.elements.len(), 0, "{settings}");
        assert_eq!(reference.skipped[0].name, "QRCODE", "{settings}");
        assert_eq!(
            reference.skipped[0].reason,
            SkipReason::UnsupportedParameters,
            "{settings}"
        );
    }
}

#[test]
fn unknown_commands_are_skipped_and_reported() {
    let (reference, import) = import(UNKNOWN_COMMANDS, ThermalHeadProfile::Dpi203);

    assert!(reference.incomplete && import.report.incomplete);
    // The bar draws 60 dots; the `BITMAP` on line 5 is imported as an embedded image and
    // adds one black dot per row (bytes 0x7F and 0xFE, a zero bit is black).
    assert_eq!(reference.raster.black_dot_count(), 62);
    assert_eq!(import.report.native_elements.len(), 2);
    assert_eq!(import.report.embedded_images.len(), 1);
    assert_eq!(import.report.embedded_images[0].command, "BITMAP");
    assert_eq!(import.report.embedded_images[0].line, 5);
    let skipped: Vec<(&str, u32, SkipReason)> = import
        .report
        .skipped_commands
        .iter()
        .map(|s| (s.name.as_str(), s.line, s.reason))
        .collect();
    assert_eq!(
        skipped,
        vec![
            ("PDF417", 4, SkipReason::UnknownCommand),
            ("TEXT", 6, SkipReason::UnsupportedParameters),
            ("BAR", 8, SkipReason::OutsideFormat),
        ]
    );
    assert_eq!(reference.skipped, import.report.skipped_commands);
}

#[test]
fn element_without_a_native_equivalent_falls_back_to_a_raster_under_its_tspl_name() {
    // The bar runs 5 dots past the right edge of the 40-dot label.
    let (_, import) = import(
        b"SIZE 40 dot,30 dot\nCLS\nBAR 35,4,10,6\nPRINT 1\n",
        ThermalHeadProfile::Dpi203,
    );

    assert!(!import.report.incomplete);
    assert_eq!(import.report.skipped_commands.len(), 0);
    assert_eq!(import.report.native_elements.len(), 0);
    let fallbacks = &import.report.raster_fallbacks;
    assert_eq!(fallbacks.len(), 1);
    assert_eq!(fallbacks[0].command, "BAR");
    assert_eq!(fallbacks[0].kind, ElementKind::Line);
    assert_eq!(fallbacks[0].line, 3);
    // Clipped to the label: columns 35..=39, rows 4..=9.
    assert_eq!(fallbacks[0].bounds, DotRect::new(35, 4, 5, 6));
    assert!(import.assets.contains_key(&fallbacks[0].asset_ref));
}

#[test]
fn label_size_accepts_millimeters_inches_and_dots() {
    for (size, profile, expected) in [
        ("SIZE 100 mm,60 mm", ThermalHeadProfile::Dpi203, (800, 480)),
        (
            "SIZE 101.6 mm, 50.8 mm",
            ThermalHeadProfile::Dpi300,
            (1200, 600),
        ),
        ("SIZE 4,2.5", ThermalHeadProfile::Dpi600, (2400, 1500)),
        (
            "SIZE 812 dot,406 dot",
            ThermalHeadProfile::Dpi203,
            (812, 406),
        ),
    ] {
        let tspl = format!("{size}\nCLS\nBAR 0,0,4,4\nPRINT 1\n");
        let (_, import) = import(tspl.as_bytes(), profile);
        assert_eq!(
            (import.report.width_dots, import.report.height_dots),
            expected,
            "{size}"
        );
    }
}

#[test]
fn reference_point_moves_every_position() {
    let (reference, _) = import(
        b"SIZE 40 dot,30 dot\nREFERENCE 3,2\nCLS\nBAR 5,4,10,6\nBOX 0,0,9,9,1\nPRINT 1\n",
        ThermalHeadProfile::Dpi203,
    );

    assert_eq!(reference.elements[0].bounds, DotRect::new(8, 6, 10, 6));
    assert_eq!(reference.elements[1].bounds, DotRect::new(3, 2, 10, 10));
}

#[test]
fn clearing_the_image_buffer_drops_what_was_drawn_before() {
    let (reference, _) = import(
        b"SIZE 40 dot,30 dot\nBAR 0,0,40,30\nCLS\nBAR 5,4,10,6\nPRINT 1\n",
        ThermalHeadProfile::Dpi203,
    );

    assert_eq!(reference.raster.black_dot_count(), 60);
    assert!(!reference.incomplete);
}

#[test]
fn unsupported_parameters_are_reported_per_command() {
    let (reference, _) = import(
        b"SIZE 40 dot,30 dot\n\
          DIRECTION 1,1\n\
          CLS\n\
          BAR 5,4,10,6\n\
          BOX 0,0,20,20,2,5\n\
          TEXT 1,1,\"0\",45,10,10,\"turned\"\n\
          TEXT 1,1,\"0\",0,10,10,\"open\n\
          BARCODE 1,1,\"39\",20,0,0,2,4,\"X\"\n\
          BARCODE 1,1,\"128\",20,1,0,2,4,\"X\"\n\
          PRINT 1\n",
        ThermalHeadProfile::Dpi203,
    );

    assert_eq!(reference.elements.len(), 1);
    let skipped: Vec<(&str, u32)> = reference
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.line))
        .collect();
    assert_eq!(
        skipped,
        vec![
            ("DIRECTION", 2),
            ("BOX", 5),
            ("TEXT", 6),
            ("TEXT", 7),
            ("BARCODE", 8),
            ("BARCODE", 9),
        ]
    );
    assert!(
        reference
            .skipped
            .iter()
            .all(|s| s.reason == SkipReason::UnsupportedParameters)
    );
}

#[test]
fn escaped_quote_in_text_is_part_of_the_content() {
    let (_, import) = import(
        b"SIZE 400 dot,100 dot\nCLS\nTEXT 10,5,\"0\",0,12,12,\"5\\[\"] bolt\"\nPRINT 1\n",
        ThermalHeadProfile::Dpi203,
    );

    assert!(!import.report.incomplete);
    let json = import.document.to_canonical_json().expect("document JSON");
    assert!(json.contains(r#"5\\\" bolt"#), "{json}");
}

#[test]
fn stream_that_draws_nothing_and_declares_no_size_is_an_error() {
    let stream = parse_tspl(b"CLS\nPRINT 1\n");
    assert_eq!(
        interpret(&stream, ThermalHeadProfile::Dpi203),
        Err(MigrateError::EmptyLabel)
    );
}

#[test]
fn barcode_human_readable_line_becomes_the_native_interpretation_band() {
    let tspl = b"SIZE 600 dot,140 dot\r\nCLS\r\n\
        BARCODE 60,10,\"128\",80,2,0,2,4,\"Ab12\"\r\nPRINT 1\r\n";
    let (reference, zetik) = both_rasters(tspl, ThermalHeadProfile::Dpi203);

    // 80 dots of bars, a gap of one module (2 dots), then the nominal 2.5 mm band (20 dots).
    assert_eq!(reference.elements[0].bounds, DotRect::new(60, 10, 158, 102));
    let layer = match import(tspl, ThermalHeadProfile::Dpi203)
        .1
        .document
        .layers
        .as_slice()
    {
        [zetik_ir::Layer::Barcode1d(layer)] => layer.clone(),
        other => panic!("expected one barcode layer, got {other:?}"),
    };
    assert!(layer.show_human_readable);

    // Both sides keep the bars at their height, leave the gap blank and write under it.
    for raster in [&reference.raster, &zetik] {
        assert!(raster.get_dot(60, 10) && raster.get_dot(60, 89));
        assert!(!(60..218).any(|x| raster.get_dot(x, 90) || raster.get_dot(x, 91)));
        let line = ink_bounds(raster, DotRect::new(0, 92, 600, 48));
        assert!(line.y >= 92 && line.y + line.height <= 112, "{line:?}");
        assert!(line.x >= 60 && line.x + line.width <= 218, "{line:?}");
    }
}

#[test]
fn barcode_too_short_for_its_human_readable_line_is_reported() {
    // The native band takes at most a third of the symbol height: 20 dots need 40 above.
    let (reference, _) = import(
        b"SIZE 600 dot,140 dot\r\nCLS\r\nBAR 0,0,4,4\r\n\
          BARCODE 60,10,\"128\",30,2,0,2,4,\"Ab12\"\r\nPRINT 1\r\n",
        ThermalHeadProfile::Dpi203,
    );
    assert_eq!(reference.elements.len(), 1);
    assert_eq!(reference.skipped[0].name, "BARCODE");
    assert_eq!(
        reference.skipped[0].reason,
        SkipReason::UnsupportedParameters
    );
}

#[test]
fn bitmap_fonts_are_drawn_at_their_cell_height_times_the_multiplier() {
    // Font "3" has a 24-dot cell at every density; multiplier 2 doubles it.
    let tspl = b"SIZE 600 dot,200 dot\r\nCLS\r\nTEXT 10,10,\"3\",0,2,2,\"AB\"\r\nPRINT 1\r\n";
    for profile in ALL_PROFILES {
        let (reference, zetik) = both_rasters(tspl, profile);
        let ink = reference.elements[0].bounds;
        assert!(
            ink.height * 2 > 48 && ink.height <= 48,
            "{profile:?}: {ink:?}"
        );
        assert_within_two_dots(ink_bounds(&zetik, whole(&zetik)), ink);
    }
}

#[test]
fn bitmap_font_with_unequal_multipliers_is_reported() {
    let (reference, _) = import(
        b"SIZE 600 dot,200 dot\r\nCLS\r\nBAR 0,0,4,4\r\nTEXT 10,10,\"3\",0,1,2,\"AB\"\r\nPRINT 1\r\n",
        ThermalHeadProfile::Dpi203,
    );
    assert_eq!(reference.skipped[0].name, "TEXT");
    assert_eq!(
        reference.skipped[0].reason,
        SkipReason::UnsupportedParameters
    );
}

#[test]
fn rotated_text_turns_clockwise_around_its_position() {
    let upright =
        b"SIZE 600 dot,600 dot\r\nCLS\r\nTEXT 300,300,\"0\",0,12,12,\"R-07\"\r\nPRINT 1\r\n";
    let flat = import(upright, ThermalHeadProfile::Dpi203).0.elements[0].bounds;
    let (dx, dy) = (flat.x - 300, flat.y - 300);

    // A point (px, py) of the upright text lands at these places after each turn.
    for (rotation, expected) in [
        (
            90,
            DotRect::new(300 - dy - flat.height, 300 + dx, flat.height, flat.width),
        ),
        (
            180,
            DotRect::new(
                300 - dx - flat.width,
                300 - dy - flat.height,
                flat.width,
                flat.height,
            ),
        ),
        (
            270,
            DotRect::new(300 + dy, 300 - dx - flat.width, flat.height, flat.width),
        ),
    ] {
        let tspl = format!(
            "SIZE 600 dot,600 dot\r\nCLS\r\nTEXT 300,300,\"0\",{rotation},12,12,\"R-07\"\r\nPRINT 1\r\n"
        );
        let (reference, zetik) = both_rasters(tspl.as_bytes(), ThermalHeadProfile::Dpi203);
        assert_eq!(
            reference.elements[0].bounds, expected,
            "rotation {rotation}"
        );
        assert_within_two_dots(ink_bounds(&reference.raster, whole(&zetik)), expected);
        assert_within_two_dots(ink_bounds(&zetik, whole(&zetik)), expected);
    }
}

#[test]
fn code128m_held_in_subset_b_round_trips_as_a_subset_b_layer() {
    let tspl =
        b"SIZE 75 mm,7.5 mm\nCLS\nBARCODE 60,10,\"128M\",40,0,0,2,4,\"!104BX2291024\"\nPRINT 1\n";
    let raster = assert_dot_exact(tspl, ThermalHeadProfile::Dpi203);

    // Start B, nine data characters and the check at 11 modules, stop at 13: 134 modules
    // of 2 dots. Automatic subsets would pack the digits and draw a narrower symbol.
    assert_eq!(
        ink_bounds(&raster, whole(&raster)),
        DotRect::new(60, 10, 268, 40)
    );

    let (reference, import) = import(tspl, ThermalHeadProfile::Dpi203);
    let barcode = reference.elements[0]
        .barcode
        .as_ref()
        .expect("barcode facts");
    assert_eq!(barcode.symbology, Barcode1dSymbology::Code128B);
    assert_eq!(barcode.data, "BX2291024");
    let [Layer::Barcode1d(layer)] = import.document.layers.as_slice() else {
        panic!("expected one barcode layer: {:?}", import.document.layers);
    };
    assert_eq!(layer.symbology, Barcode1dSymbology::Code128B);
    assert_eq!(layer.data_expr.as_deref(), Some("\"BX2291024\""));
}

#[test]
fn code128m_with_other_subset_codes_is_reported() {
    for data in ["!105123456", "!104AB!09912", "AB12"] {
        let tspl = format!(
            "SIZE 75 mm,7.5 mm\nCLS\nBARCODE 60,10,\"128M\",40,0,0,2,4,\"{data}\"\nPRINT 1\n"
        );
        let reference = interpret(&parse_tspl(tspl.as_bytes()), ThermalHeadProfile::Dpi203)
            .expect("interprets");
        assert_eq!(reference.elements.len(), 0, "{data}");
        assert_eq!(reference.skipped[0].name, "BARCODE", "{data}");
    }
}

/// A 60 mm x 20 mm label with one 2-dot `EAN13` barcode holding `data`.
fn ean13_label(readable: u8, data: &str) -> Vec<u8> {
    format!(
        "SIZE 60 mm,20 mm\nCLS\nBARCODE 100,10,\"EAN13\",110,{readable},0,2,2,\"{data}\"\nPRINT 1\n"
    )
    .into_bytes()
}

#[test]
fn ean13_of_twelve_digits_round_trips_with_its_computed_check_digit() {
    let tspl = ean13_label(0, "211234500001");
    let raster = assert_dot_exact(&tspl, ThermalHeadProfile::Dpi203);

    // An EAN-13 symbol is 95 modules wide: 190 dots at 2 dots a module.
    assert_eq!(
        ink_bounds(&raster, whole(&raster)),
        DotRect::new(100, 10, 190, 110)
    );

    let (reference, import) = import(&tspl, ThermalHeadProfile::Dpi203);
    let barcode = reference.elements[0]
        .barcode
        .as_ref()
        .expect("barcode facts");
    assert_eq!(barcode.symbology, Barcode1dSymbology::Ean13);
    // Odd positions weigh 1 and even positions 3: the sum is 35, so the check is 5.
    assert_eq!(barcode.data, "2112345000015");
    let [Layer::Barcode1d(layer)] = import.document.layers.as_slice() else {
        panic!("expected one barcode layer: {:?}", import.document.layers);
    };
    assert_eq!(layer.symbology, Barcode1dSymbology::Ean13);
    assert_eq!(layer.data_expr.as_deref(), Some("\"2112345000015\""));
    assert_eq!(layer.quiet_zone_modules, 12);
}

#[test]
fn ean13_of_thirteen_digits_writes_them_under_the_bars() {
    // Thirteen digits carry their own check digit.
    let tspl = ean13_label(2, "2112345000015");
    let (reference, zetik) = both_rasters(&tspl, ThermalHeadProfile::Dpi203);

    // 110 dots of bars, a gap of one module (2 dots), then the 2.5 mm band (20 dots).
    assert_eq!(
        reference.elements[0].bounds,
        DotRect::new(100, 10, 190, 132)
    );
    for raster in [&reference.raster, &zetik] {
        assert!(raster.get_dot(100, 10) && raster.get_dot(100, 119));
        let line = ink_bounds(raster, DotRect::new(0, 120, 480, 40));
        assert!(line.y >= 122 && line.y + line.height <= 142, "{line:?}");
        assert!(line.x >= 100 && line.x + line.width <= 290, "{line:?}");
    }
}

#[test]
fn ean13_with_bad_content_is_reported() {
    // A wrong check digit, a letter, and lengths other than 12 or 13.
    for data in [
        "2112345000010",
        "21123450000A",
        "21123450000",
        "21123450000155",
    ] {
        let tspl = ean13_label(0, data);
        let reference =
            interpret(&parse_tspl(&tspl), ThermalHeadProfile::Dpi203).expect("interprets");
        assert_eq!(reference.elements.len(), 0, "{data}");
        assert_eq!(reference.skipped[0].name, "BARCODE", "{data}");
    }
}

/// A 50 mm x 30 mm label with one `DMATRIX` whose options and content are `tail`.
fn dmatrix_label(tail: &str) -> Vec<u8> {
    format!("SIZE 50 mm,30 mm\nCLS\nDMATRIX 24,40,220,220,{tail}\nPRINT 1\n").into_bytes()
}

#[test]
fn dmatrix_round_trips_dot_exact_as_a_raw_data_matrix_layer() {
    let tspl = dmatrix_label("x6,\"KP7741-2703\"");
    let raster = assert_dot_exact(&tspl, ThermalHeadProfile::Dpi203);

    // 7 codewords take the 14 x 14 symbol: 84 dots a side at 6 dots a module.
    assert_eq!(
        ink_bounds(&raster, whole(&raster)),
        DotRect::new(24, 40, 84, 84)
    );
    // The finder is a solid left column and bottom row; the top row alternates.
    assert!(raster.get_dot(24, 40) && raster.get_dot(24, 123) && raster.get_dot(107, 123));
    assert!(!raster.get_dot(30, 40) && raster.get_dot(36, 40));

    let (reference, import) = import(&tspl, ThermalHeadProfile::Dpi203);
    assert_eq!(reference.elements[0].kind, ElementKind::Matrix);
    assert_eq!(import.report.raster_fallbacks.len(), 0);
    let [Layer::Barcode2d(layer)] = import.document.layers.as_slice() else {
        panic!("expected one matrix layer: {:?}", import.document.layers);
    };
    assert_eq!(layer.symbology, Barcode2dSymbology::DataMatrixRaw);
    assert_eq!(layer.data_expr.as_deref(), Some("\"KP7741-2703\""));
}

#[test]
fn dmatrix_settings_the_zetik_encoder_cannot_reproduce_are_reported() {
    // No module size, a quarter turn, a fixed symbol size, and a control sequence.
    for tail in [
        "\"KP7741-2703\"",
        "x6,r90,\"KP7741-2703\"",
        "x6,row16,col16,\"KP7741-2703\"",
        "x6,\"~1010950600013435\"",
    ] {
        let stream = parse_tspl(&dmatrix_label(tail));
        let reference = interpret(&stream, ThermalHeadProfile::Dpi203).expect("interprets");
        assert_eq!(reference.elements.len(), 0, "{tail}");
        assert_eq!(reference.skipped[0].name, "DMATRIX", "{tail}");
    }
}
