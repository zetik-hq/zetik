//! Legacy interpreter: commands and dpi in, reference raster and drawn elements out.
//!
//! Expected dots are worked out by hand from the stream, never from the interpreter.

// Rust guideline compliant 2026-10-09

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_ir::Barcode1dSymbology;
use zetik_migrate::{ElementKind, MigrateError, ReferenceRender, SkipReason, interpret, parse_zpl};
use zetik_render::{DotRect, ThermalHeadProfile};

fn run(zpl: &str) -> ReferenceRender {
    interpret(&parse_zpl(zpl.as_bytes()), ThermalHeadProfile::Dpi203).expect("interpret")
}

fn kinds(render: &ReferenceRender) -> Vec<ElementKind> {
    render.elements.iter().map(|e| e.kind).collect()
}

#[test]
fn filled_box_is_drawn_dot_exact_at_its_field_origin() {
    let render = run("^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ");

    assert_eq!(render.raster.width_dots(), 40);
    assert_eq!(render.raster.height_dots(), 30);
    assert_eq!(render.raster.black_dot_count(), 60);
    assert!(render.raster.get_dot(5, 4));
    assert!(render.raster.get_dot(14, 9));
    assert!(!render.raster.get_dot(15, 9));
    assert!(!render.raster.get_dot(4, 4));
    assert!(!render.raster.get_dot(5, 10));
    assert_eq!(kinds(&render), vec![ElementKind::Box]);
    assert_eq!(render.elements[0].bounds, DotRect::new(5, 4, 10, 6));
    assert_eq!(render.elements[0].offset, 19);
    assert!(!render.incomplete);
}

#[test]
fn outlined_box_keeps_its_interior_white() {
    let render = run("^XA^PW20^LL20^FO2,2^GB10,8,2^FS^XZ");

    // 10 x 8 outer minus the 6 x 4 interior.
    assert_eq!(render.raster.black_dot_count(), 56);
    assert!(render.raster.get_dot(3, 3));
    assert!(!render.raster.get_dot(4, 4));
    assert!(render.raster.get_dot(11, 9));
    assert!(!render.raster.get_dot(12, 9));
}

#[test]
fn box_as_thin_as_its_border_is_a_line() {
    let render = run("^XA^PW40^LL30^FO0,10^GB30,3,3^FS^FO7,0^GB2,20,2^FS^XZ");

    assert_eq!(kinds(&render), vec![ElementKind::Line, ElementKind::Line]);
    assert_eq!(render.elements[0].bounds, DotRect::new(0, 10, 30, 3));
    assert_eq!(render.elements[1].bounds, DotRect::new(7, 0, 2, 20));
    // 90 + 40 dots minus the 2 x 3 crossing.
    assert_eq!(render.raster.black_dot_count(), 124);
}

#[test]
fn reverse_field_inverts_the_dots_below_it() {
    let render = run("^XA^PW20^LL20^FO0,0^GB20,20,20^FS^FO5,5^FR^GB10,10,10^FS^XZ");

    assert_eq!(
        kinds(&render),
        vec![ElementKind::Box, ElementKind::ReverseArea]
    );
    assert_eq!(render.raster.black_dot_count(), 300);
    assert!(render.raster.get_dot(4, 4));
    assert!(!render.raster.get_dot(5, 5));
    assert!(!render.raster.get_dot(14, 14));
    assert!(render.raster.get_dot(15, 15));
}

#[test]
fn reverse_field_over_blank_media_prints_black() {
    let render = run("^XA^PW20^LL20^FO5,5^FR^GB10,10,10^FS^XZ");

    assert_eq!(render.raster.black_dot_count(), 100);
    assert!(render.raster.get_dot(5, 5));
}

#[test]
fn label_home_shifts_every_field_origin() {
    let render = run("^XA^PW40^LL30^LH10,5^FO1,1^GB2,2,2^FS^XZ");

    assert_eq!(render.elements[0].bounds, DotRect::new(11, 6, 2, 2));
}

#[test]
fn code128_bars_start_at_the_field_origin_with_the_requested_module() {
    let render = run("^XA^PW200^LL60^BY2^FO20,10^BCN,40,N,N,N^FDAb^FS^XZ");

    assert_eq!(kinds(&render), vec![ElementKind::Barcode]);
    // Start B, "A", "b", check and stop: 4 x 11 + 13 = 57 modules of 2 dots.
    assert_eq!(render.elements[0].bounds, DotRect::new(20, 10, 114, 40));
    let detail = render.elements[0].barcode.as_ref().expect("barcode detail");
    assert_eq!(detail.data, "Ab");
    assert_eq!(detail.module_dots, 2);
    // Start B is 11010010000.
    let row: Vec<bool> = (20..42).map(|x| render.raster.get_dot(x, 10)).collect();
    let start_b = [1, 1, 0, 1, 0, 0, 1, 0, 0, 0, 0];
    let expected: Vec<bool> = start_b.iter().flat_map(|m| [*m == 1, *m == 1]).collect();
    assert_eq!(row, expected);
    // The stop pattern ends with a two-module bar.
    assert!(render.raster.get_dot(133, 49));
    assert!(!render.raster.get_dot(134, 49));
    assert!(!render.raster.get_dot(20, 50));
    assert!(!render.raster.get_dot(20, 9));
}

#[test]
fn scalable_text_is_placed_inside_its_character_cell() {
    let render = run("^XA^PW200^LL60^FO10,10^A0N,30,30^FDHI^FS^XZ");

    assert_eq!(kinds(&render), vec![ElementKind::Text]);
    let bounds = render.elements[0].bounds;
    // Capitals of a 30-dot font are about 21 dots tall and sit on the baseline.
    assert!(
        (19..=23).contains(&bounds.height),
        "height {}",
        bounds.height
    );
    assert!((10..=20).contains(&bounds.y), "top {}", bounds.y);
    assert!(bounds.y + bounds.height <= 40);
    assert!((10..=14).contains(&bounds.x), "left {}", bounds.x);
    assert!((12..=40).contains(&bounds.width), "width {}", bounds.width);
    assert!(render.raster.black_dot_count() > 0);
}

#[test]
fn default_font_command_applies_to_later_text_fields() {
    let with_default = run("^XA^PW200^LL60^CF0,30^FO10,10^FDHI^FS^XZ");
    let explicit = run("^XA^PW200^LL60^FO10,10^A0N,30,30^FDHI^FS^XZ");

    assert_eq!(with_default.raster, explicit.raster);
}

#[test]
fn unknown_command_is_skipped_reported_and_marks_the_label_incomplete() {
    let render = run("^XA^PW40^LL30^FO1,1^GB4,4,4^FS^FO20,20^GE4,4,1^FS^XZ");

    assert!(render.incomplete);
    assert_eq!(render.raster.black_dot_count(), 16);
    assert_eq!(render.skipped.len(), 1);
    assert_eq!(render.skipped[0].name, "^GE");
    assert_eq!(render.skipped[0].offset, 38);
    assert_eq!(render.skipped[0].reason, SkipReason::UnknownCommand);
}

#[test]
fn field_data_of_an_unknown_field_type_is_not_drawn_as_text() {
    let render = run("^XA^PW200^LL200^CF0,30^FO10,10^BQN,2,4^FDQA,hello^FS^XZ");

    assert_eq!(render.raster.black_dot_count(), 0);
    let seen: Vec<(&str, SkipReason)> = render
        .skipped
        .iter()
        .map(|s| (s.name.as_str(), s.reason))
        .collect();
    assert_eq!(
        seen,
        vec![
            ("^BQ", SkipReason::UnknownCommand),
            ("^FD", SkipReason::DependsOnSkipped),
        ]
    );
}

#[test]
fn unsupported_parameters_skip_only_that_field() {
    let render = run("^XA^PW40^LL30^FO1,1^GB8,8,2,W^FS^FO20,1^GB4,4,4^FS^XZ");

    assert!(render.incomplete);
    assert_eq!(render.raster.black_dot_count(), 16);
    assert_eq!(render.skipped.len(), 1);
    assert_eq!(render.skipped[0].name, "^GB");
    assert_eq!(render.skipped[0].reason, SkipReason::UnsupportedParameters);
}

#[test]
fn bitmap_font_text_is_reported_instead_of_substituted() {
    let render = run("^XA^PW200^LL60^FO10,10^ADN,18,10^FDHI^FS^XZ");

    assert_eq!(render.raster.black_dot_count(), 0);
    assert!(render.incomplete);
    assert_eq!(render.skipped[0].name, "^A");
    assert_eq!(render.skipped[0].reason, SkipReason::UnsupportedParameters);
}

#[test]
fn commands_after_the_first_format_are_reported() {
    let render = run("^XA^PW20^LL20^FO0,0^GB4,4,4^FS^XZ^XA^FO8,8^GB4,4,4^FS^XZ");

    assert_eq!(render.raster.black_dot_count(), 16);
    assert!(render.incomplete);
    assert!(
        render
            .skipped
            .iter()
            .all(|s| s.reason == SkipReason::OutsideFormat)
    );
    assert_eq!(render.skipped[0].offset, 33);
}

#[test]
fn label_size_is_inferred_from_the_drawn_elements_when_not_declared() {
    let render = run("^XA^FO5,4^GB10,6,6^FS^XZ");

    assert_eq!(render.raster.width_dots(), 15);
    assert_eq!(render.raster.height_dots(), 10);
}

#[test]
fn stream_without_size_or_elements_is_rejected() {
    let result = interpret(&parse_zpl(b"^XA^XZ"), ThermalHeadProfile::Dpi203);

    assert!(matches!(result, Err(MigrateError::EmptyLabel)));
}

#[test]
fn label_over_the_raster_area_bound_is_refused_with_a_typed_error() {
    // Each side is a legal `^PW`/`^LL` value; together they would need 128 MB of raster.
    let result = interpret(
        &parse_zpl(b"^XA^PW32000^LL32000^FO5,4^GB10,6,6^FS^XZ"),
        ThermalHeadProfile::Dpi203,
    );

    assert_eq!(
        result,
        Err(MigrateError::RasterAreaOutOfRange {
            width_dots: 32_000,
            height_dots: 32_000,
            max_area_dots: 64_000_000,
        })
    );
}

#[test]
fn text_too_tall_for_the_raster_budget_is_skipped_and_reported() {
    let render = run("^XA^PW400^LL300^FO5,4^GB10,6,3^FS^FO0,0^A0N,32000,32000^FDW^FS^XZ");

    assert_eq!(kinds(&render), vec![ElementKind::Box]);
    assert!(render.incomplete);
    assert_eq!(render.skipped.len(), 1);
    assert_eq!(render.skipped[0].name, "^FD");
    assert_eq!(render.skipped[0].reason, SkipReason::UnsupportedParameters);
    assert_eq!(
        render.skipped[0].detail,
        "the label holds more raster data than the import accepts"
    );
}

#[test]
fn same_bytes_always_give_the_same_reference_raster() {
    let zpl = "^XA^PW300^LL120^FO10,10^A0N,30,30^FDLot 42^FS^FO10,50^GB200,3,3^FS\
               ^BY2^FO20,60^BCN,40,N,N,N^FDAb-1^FS^XZ";

    let first = run(zpl);
    let second = run(zpl);

    assert_eq!(first.raster.as_bytes(), second.raster.as_bytes());
    assert_eq!(first, second);
    assert_eq!(first.elements.len(), 3);
}

#[test]
fn printer_setup_commands_draw_nothing_and_leave_the_label_complete() {
    let render = run("^XA^MMT^MNW^MTT^PON^PMN^JMA^PR2,2^MD10^JUS^LRN^LS0\
                      ^PW20^LL20^FO0,0^GB4,4,4^FS^XZ");

    assert_eq!(render.raster.black_dot_count(), 16);
    assert_eq!(render.skipped, []);
    assert!(!render.incomplete);
}

#[test]
fn setup_commands_that_change_the_printed_image_are_reported() {
    // Mirror image, half resolution and a label shift all move dots on the label.
    for setup in ["^PMY", "^JMB", "^LS12"] {
        let render = run(&format!("^XA{setup}^PW20^LL20^FO0,0^GB4,4,4^FS^XZ"));

        assert!(render.incomplete, "{setup}");
        assert_eq!(render.skipped[0].name, &setup[..3]);
        assert_eq!(render.skipped[0].reason, SkipReason::UnsupportedParameters);
    }
}

#[test]
fn format_without_any_field_only_sets_printer_state_for_the_next_one() {
    let render = run("^XA^MMT^PW20^LL20^XZ^XA^FO0,0^GB4,4,4^FS^XZ");

    assert_eq!(render.raster.width_dots(), 20);
    assert_eq!(render.raster.height_dots(), 20);
    assert_eq!(render.raster.black_dot_count(), 16);
    assert_eq!(render.skipped, []);
    assert!(!render.incomplete);
}

#[test]
fn format_that_only_deletes_a_stored_graphic_after_the_label_is_not_reported() {
    // One row of 8 dots, all black.
    let render = run(
        "~DGR:DOT.GRF,1,1,FF^XA^PW20^LL20^FO2,3^XGR:DOT.GRF,1,1^FS^XZ\
                      ^XA^IDR:DOT.GRF^FS^XZ",
    );

    assert_eq!(render.raster.black_dot_count(), 8);
    assert_eq!(render.skipped, []);
    assert!(!render.incomplete);
}

#[test]
fn deleted_graphic_can_no_longer_be_recalled() {
    let render = run("~DGR:DOT.GRF,1,1,FF^XA^PW20^LL20^IDR:DOT.GRF^FS\
                      ^FO2,3^XGR:DOT.GRF,1,1^FS^XZ");

    assert_eq!(render.raster.black_dot_count(), 0);
    assert!(render.incomplete);
    assert_eq!(render.skipped[0].name, "^XG");
}

#[test]
fn inverted_orientation_turns_the_label_half_a_turn() {
    // Two rows of 8 dots: `80` is the leftmost dot, `C0` the two leftmost dots.
    let render = run("~DGR:L.GRF,2,1,80C0^XA^POI^PW20^LL10^FO2,1^GB4,2,2^FS\
                      ^FO0,5^XGR:L.GRF,1,1^FS^XZ");

    // The box 4 x 2 at (2, 1) lands at (20 - 2 - 4, 10 - 1 - 2).
    assert_eq!(render.elements[0].bounds, DotRect::new(14, 7, 4, 2));
    // The graphic 8 x 2 at (0, 5) lands at (12, 3), its rows and columns reversed.
    assert_eq!(render.elements[1].bounds, DotRect::new(12, 3, 8, 2));
    assert!(render.raster.get_dot(18, 3));
    assert!(render.raster.get_dot(19, 3));
    assert!(render.raster.get_dot(19, 4));
    assert!(!render.raster.get_dot(18, 4));
    assert_eq!(render.raster.black_dot_count(), 8 + 3);
    assert!(!render.incomplete);
}

#[test]
fn label_reverse_print_reverses_every_field_until_it_is_switched_off() {
    let render = run("^XA^PW20^LL20^FO0,0^GB8,8,8^FS^LRY^FO2,2^GB4,4,4^FS^LRN\
                      ^FO10,10^GB2,2,2^FS^XZ");

    // 64 dots minus the reversed 4 x 4, plus the plain 2 x 2.
    assert_eq!(render.raster.black_dot_count(), 64 - 16 + 4);
    assert!(!render.raster.get_dot(3, 3));
    assert!(!render.incomplete);
}

#[test]
fn field_typeset_places_boxes_barcodes_and_graphics_by_their_bottom_left_corner() {
    let render = run("~DGR:L.GRF,2,1,80C0^XA^PW200^LL100^FT5,20^GB10,6,3^FS\
                      ^BY2,3,40^FT10,90^BCN,,N,N,N,N^FDAB^FS^FT100,50^XGR:L.GRF,1,1^FS^XZ");

    assert_eq!(render.elements[0].bounds, DotRect::new(5, 14, 10, 6));
    assert_eq!(render.elements[1].bounds.y, 50);
    assert_eq!(render.elements[1].bounds.height, 40);
    assert_eq!(render.elements[2].bounds, DotRect::new(100, 48, 8, 2));
    assert!(!render.incomplete);
}

#[test]
fn field_typeset_places_text_on_its_baseline() {
    let render = run("^XA^PW200^LL100^FT10,60^A0N,40,40^FDH^FS^XZ");

    // `H` has no descender: its ink stops on the row above the baseline.
    let row_has_ink = |y: i64| (0..200).any(|x| render.raster.get_dot(x, y));
    assert!(row_has_ink(59));
    assert!(!(60..100).any(row_has_ink));
    assert!(!render.incomplete);
}

#[test]
fn field_typeset_adds_the_label_home() {
    let render = run("^XA^PW40^LL40^LH3,4^FT5,20^GB10,6,3^FS^XZ");

    assert_eq!(render.elements[0].bounds, DotRect::new(8, 18, 10, 6));
}

#[test]
fn start_c_with_fnc1_draws_a_gs1_128_symbol() {
    // SSCC (00) with 18 digits. Start C, FNC1, 10 digit pairs and the check character are
    // 13 characters of 11 modules, the stop adds 13: 156 modules of 2 dots.
    let render = run("^XA^PW400^LL120^BY2^FO50,10^BCN,80,N,N,N,N\
                      ^FD>;>800002012345000000018^FS^XZ");

    assert_eq!(kinds(&render), [ElementKind::Barcode]);
    assert_eq!(render.elements[0].bounds, DotRect::new(50, 10, 312, 80));
    let detail = render.elements[0].barcode.as_ref().expect("barcode facts");
    assert_eq!(detail.symbology, Barcode1dSymbology::Gs1128);
    assert_eq!(detail.data, "00002012345000000018");
    // Start C is bars and spaces of 2,1,1,2,3,2 modules; FNC1 opens with a 4-module bar.
    let ink: Vec<bool> = (0..15)
        .map(|m| render.raster.get_dot(50 + 2 * m, 10))
        .collect();
    let expected = [1, 1, 0, 1, 0, 0, 1, 1, 1, 0, 0, 1, 1, 1, 1].map(|bit| bit == 1);
    assert_eq!(ink, expected);
    assert!(!render.incomplete);
}

#[test]
fn start_c_with_fnc1_refuses_data_that_is_not_a_gs1_element_string() {
    // The SSCC check digit is wrong: the symbol is not drawn.
    let render = run("^XA^PW400^LL120^BY2^FO50,10^BCN,80,N,N,N,N\
                      ^FD>;>800002012345000000011^FS^XZ");

    assert_eq!(kinds(&render), []);
    assert!(render.incomplete);
}

#[test]
fn field_block_wraps_words_and_stacks_lines_by_font_height_plus_spacing() {
    // `HH HH` is wider than 60 dots at 40 dots of font height, `HH` is not: two lines.
    let render = run("^XA^PW200^LL200^FO10,10^A0N,40,40^FB60,3,6,L,0^FDHH HH^FS^XZ");
    let single = run("^XA^PW200^LL200^FO10,10^A0N,40,40^FDHH^FS^XZ");

    assert_eq!(kinds(&render), [ElementKind::Text, ElementKind::Text]);
    let first = single.elements[0].bounds;
    assert_eq!(render.elements[0].bounds, first);
    // Line pitch: 40 dots of font height plus 6 dots of line spacing.
    let second = DotRect::new(first.x, first.y + 46, first.width, first.height);
    assert_eq!(render.elements[1].bounds, second);
    assert!(!render.incomplete);
}

#[test]
fn field_block_breaks_lines_on_the_explicit_break_and_centers_them() {
    let left = run("^XA^PW400^LL200^FO10,10^A0N,40,40^FB300,2,0,L,0^FDH\\&H^FS^XZ");
    let right = run("^XA^PW400^LL200^FO10,10^A0N,40,40^FB300,2,0,R,0^FDH\\&H^FS^XZ");
    let center = run("^XA^PW400^LL200^FO10,10^A0N,40,40^FB300,2,0,C,0^FDH\\&H^FS^XZ");

    assert_eq!(kinds(&center), [ElementKind::Text, ElementKind::Text]);
    assert_eq!(
        center.elements[1].bounds.y,
        center.elements[0].bounds.y + 40
    );
    // A centered line sits half as far from the left edge as a right-aligned one.
    let shift = |render: &ReferenceRender| render.elements[0].bounds.x - left.elements[0].bounds.x;
    assert!(shift(&right) > 200);
    assert_eq!(shift(&center), shift(&right) / 2);
    assert!(!center.incomplete);
}

#[test]
fn field_block_refuses_text_that_needs_more_lines_than_it_has() {
    let render = run("^XA^PW200^LL200^FO10,10^A0N,40,40^FB60,1,0,L,0^FDHH HH^FS^XZ");

    assert_eq!(kinds(&render), []);
    assert!(render.incomplete);
}

#[test]
fn field_hexadecimal_escapes_decode_to_utf8_text() {
    // `\2D` is a hyphen; `\C2\B0` is the UTF-8 encoding of the degree sign.
    let escaped = run("^XA^PW400^LL100^CI28^FO10,10^A0N,40,40^FH\\^FD2\\2D8 \\C2\\B0C^FS^XZ");
    let plain = run("^XA^PW400^LL100^CI28^FO10,10^A0N,40,40^FD2-8 \u{b0}C^FS^XZ");

    assert_eq!(kinds(&escaped), [ElementKind::Text]);
    assert_eq!(escaped.raster, plain.raster);
    assert!(!escaped.incomplete);
}

#[test]
fn field_hexadecimal_escape_that_is_not_two_hex_digits_is_refused() {
    let render = run("^XA^PW400^LL100^FO10,10^A0N,40,40^FH^FDa_ZZb^FS^XZ");

    assert_eq!(kinds(&render), []);
    assert!(render.incomplete);
}

#[test]
fn bx_with_fnc1_draws_a_gs1_datamatrix_symbol() {
    let render =
        run("^XA^PW400^LL300^FO40,40^BXN,8,200,,,,_,1^FD_101020123450000181727031410KP7741^FS^XZ");

    assert!(render.skipped.is_empty(), "{:?}", render.skipped);
    assert_eq!(kinds(&render), [ElementKind::Matrix]);
    // FNC1, 14 digit pairs, `K`, `P` and 2 digit pairs: 18 codewords, which fill the
    // 18 x 18 symbol. Each module is 8 dots.
    assert_eq!(render.elements[0].bounds, DotRect::new(40, 40, 144, 144));
    // The finder pattern blackens the whole left column and bottom row.
    assert!((40..184).all(|y| render.raster.get_dot(40, y)));
    assert!((40..184).all(|x| render.raster.get_dot(x, 183)));
}

#[test]
fn bx_without_fnc1_is_refused() {
    let render = run("^XA^PW400^LL300^FO40,40^BXN,8,200,,,,_,1^FDKP7741^FS^XZ");

    assert_eq!(kinds(&render), [] as [ElementKind; 0]);
    assert_eq!(render.skipped[0].name, "^BX");
    assert_eq!(render.skipped[0].reason, SkipReason::UnsupportedParameters);
}
