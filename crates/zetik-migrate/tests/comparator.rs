//! Comparator: two rasters and their element lists in, an equivalence verdict out.
//!
//! Every rule is exercised with hand-built rasters and element lists, one pair just inside
//! its tolerance and one pair just outside, so the expected verdicts come from the rule
//! as written in the specification and not from the import pipeline.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_ir::Barcode1dSymbology;
use zetik_migrate::{
    BarcodeDetail, DrawnElement, ElementKind, Equivalence, LabelSide, LayerRule, Tolerances,
    compare,
};
use zetik_render::{Bitmap1Bit, DotRect};

const WIDTH: u32 = 120;
const HEIGHT: u32 = 60;

fn blank() -> Bitmap1Bit {
    Bitmap1Bit::new(WIDTH, HEIGHT).expect("raster allocates")
}

fn filled(rects: &[DotRect]) -> Bitmap1Bit {
    let mut raster = blank();
    for rect in rects {
        raster.fill_rect(*rect, true);
    }
    raster
}

fn element(kind: ElementKind, bounds: DotRect) -> DrawnElement {
    DrawnElement {
        kind,
        bounds,
        offset: 3,
        line: 1,
        barcode: None,
        rasterized: false,
    }
}

fn barcode(bounds: DotRect, data: &str, module_dots: i64) -> DrawnElement {
    DrawnElement {
        barcode: Some(BarcodeDetail {
            symbology: Barcode1dSymbology::Code128Raw,
            data: data.to_owned(),
            module_dots,
        }),
        ..element(ElementKind::Barcode, bounds)
    }
}

#[test]
fn rasterized_text_is_judged_by_the_dot_rule_with_the_shape_tolerance() {
    // A text the Zetik side draws from a raster copy has no glyph box to compare: the
    // dots themselves must match within one dot.
    let bounds = DotRect::new(20, 10, 30, 8);
    let legacy_elements = [element(ElementKind::Text, bounds)];
    let zetik_elements = [DrawnElement {
        rasterized: true,
        ..element(ElementKind::Text, bounds)
    }];
    let legacy_raster = filled(&[bounds]);

    for (shift, expected, passed) in [
        (1, Equivalence::Equivalent, true),
        (2, Equivalence::NotEquivalent, false),
    ] {
        let zetik_raster = filled(&[DotRect::new(20 + shift, 10, 30, 8)]);
        let verdict = compare(
            &side(&legacy_raster, &legacy_elements),
            &side(&zetik_raster, &zetik_elements),
            &Tolerances::default(),
        );
        assert_eq!(verdict.outcome, expected, "shift {shift}");
        assert_eq!(verdict.layers.len(), 1);
        assert_eq!(verdict.layers[0].kind, ElementKind::Text);
        assert_eq!(verdict.layers[0].rule, LayerRule::Dots);
        assert_eq!(verdict.layers[0].passed, passed);
    }
}

fn side<'a>(raster: &'a Bitmap1Bit, elements: &'a [DrawnElement]) -> LabelSide<'a> {
    LabelSide {
        raster,
        elements,
        incomplete: false,
    }
}

/// Verdict for one element of `kind` drawn as a filled rectangle on each side.
fn shape_verdict(
    kind: ElementKind,
    legacy: DotRect,
    zetik: DotRect,
    tolerances: Tolerances,
) -> Equivalence {
    let (legacy_raster, zetik_raster) = (filled(&[legacy]), filled(&[zetik]));
    let (legacy_elements, zetik_elements) = ([element(kind, legacy)], [element(kind, zetik)]);
    let verdict = compare(
        &side(&legacy_raster, &legacy_elements),
        &side(&zetik_raster, &zetik_elements),
        &tolerances,
    );
    assert_eq!(verdict.layers.len(), 1);
    assert_eq!(verdict.layers[0].rule, LayerRule::Dots);
    assert_eq!(
        verdict.layers[0].passed,
        verdict.outcome == Equivalence::Equivalent
    );
    verdict.outcome
}

#[test]
fn shape_shifted_by_one_dot_is_equivalent_and_by_two_dots_is_not() {
    let legacy = DotRect::new(20, 10, 30, 12);
    for kind in [ElementKind::Box, ElementKind::Line] {
        for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1)] {
            let zetik = DotRect::new(20 + dx, 10 + dy, 30, 12);
            assert_eq!(
                shape_verdict(kind, legacy, zetik, Tolerances::default()),
                Equivalence::Equivalent,
                "{kind:?} shifted by ({dx}, {dy})"
            );
        }
        for (dx, dy) in [(2, 0), (-2, 0), (0, 2), (0, -2)] {
            let zetik = DotRect::new(20 + dx, 10 + dy, 30, 12);
            assert_eq!(
                shape_verdict(kind, legacy, zetik, Tolerances::default()),
                Equivalence::NotEquivalent,
                "{kind:?} shifted by ({dx}, {dy})"
            );
        }
    }
}

#[test]
fn shape_rule_holds_in_both_directions() {
    // The Zetik box is two dots wider: every legacy dot has a Zetik dot on it, but the
    // rightmost Zetik column is two dots away from any legacy dot.
    let legacy = DotRect::new(20, 10, 30, 12);
    let wider = DotRect::new(20, 10, 32, 12);
    for (a, b) in [(legacy, wider), (wider, legacy)] {
        assert_eq!(
            shape_verdict(ElementKind::Box, a, b, Tolerances::default()),
            Equivalence::NotEquivalent
        );
    }
    let one_wider = DotRect::new(20, 10, 31, 12);
    assert_eq!(
        shape_verdict(ElementKind::Box, legacy, one_wider, Tolerances::default()),
        Equivalence::Equivalent
    );
}

#[test]
fn reverse_area_is_compared_on_the_dots_left_on_the_label() {
    // A 20 x 10 box and a reverse box over its right half: columns 10..20 turn white and
    // columns 20..30 turn black on both sides.
    let ink = [DotRect::new(0, 0, 10, 10), DotRect::new(20, 0, 10, 10)];
    let elements = [
        element(ElementKind::Box, DotRect::new(0, 0, 20, 10)),
        DrawnElement {
            offset: 30,
            ..element(ElementKind::ReverseArea, DotRect::new(10, 0, 20, 10))
        },
    ];
    let legacy_raster = filled(&ink);

    let inside = filled(&[DotRect::new(0, 0, 10, 10), DotRect::new(21, 0, 10, 10)]);
    let verdict = compare(
        &side(&legacy_raster, &elements),
        &side(&inside, &elements),
        &Tolerances::default(),
    );
    assert_eq!(verdict.outcome, Equivalence::Equivalent);

    // The reverse box did not invert on the Zetik side: columns 10..20 stay black.
    let outside = filled(&[DotRect::new(0, 0, 30, 10)]);
    let verdict = compare(
        &side(&legacy_raster, &elements),
        &side(&outside, &elements),
        &Tolerances::default(),
    );
    assert_eq!(verdict.outcome, Equivalence::NotEquivalent);
    assert!(!verdict.layers[1].passed);
    assert_eq!(verdict.layers[1].kind, ElementKind::ReverseArea);
}

#[test]
fn shape_tolerance_is_an_input() {
    let legacy = DotRect::new(20, 10, 30, 12);
    let one_off = DotRect::new(21, 10, 30, 12);
    let two_off = DotRect::new(22, 10, 30, 12);
    let exact = Tolerances {
        shape_dots: 0,
        ..Tolerances::default()
    };
    let loose = Tolerances {
        shape_dots: 2,
        ..Tolerances::default()
    };
    assert_eq!(
        shape_verdict(ElementKind::Box, legacy, one_off, exact),
        Equivalence::NotEquivalent
    );
    assert_eq!(
        shape_verdict(ElementKind::Box, legacy, legacy, exact),
        Equivalence::Equivalent
    );
    assert_eq!(
        shape_verdict(ElementKind::Box, legacy, two_off, loose),
        Equivalence::Equivalent
    );
}

/// Verdict for one text element whose glyph dots differ completely between the sides.
fn text_verdict(legacy: DotRect, zetik: DotRect, tolerances: Tolerances) -> Equivalence {
    // Different ink inside the boxes: text is never compared dot for dot.
    let legacy_raster = filled(&[DotRect::new(legacy.x, legacy.y, legacy.width, 1)]);
    let zetik_raster = filled(&[DotRect::new(zetik.x, zetik.bottom() - 1, zetik.width, 1)]);
    let legacy_elements = [element(ElementKind::Text, legacy)];
    let zetik_elements = [element(ElementKind::Text, zetik)];
    let verdict = compare(
        &side(&legacy_raster, &legacy_elements),
        &side(&zetik_raster, &zetik_elements),
        &tolerances,
    );
    assert_eq!(verdict.layers.len(), 1);
    assert_eq!(verdict.layers[0].rule, LayerRule::TextBox);
    verdict.outcome
}

#[test]
fn text_box_within_two_dots_is_equivalent_and_three_dots_is_not() {
    let legacy = DotRect::new(20, 10, 40, 20);
    for zetik in [
        DotRect::new(22, 10, 40, 20),
        DotRect::new(20, 8, 40, 20),
        DotRect::new(20, 10, 42, 20),
        DotRect::new(20, 10, 40, 18),
        DotRect::new(18, 12, 44, 16),
    ] {
        assert_eq!(
            text_verdict(legacy, zetik, Tolerances::default()),
            Equivalence::Equivalent,
            "{zetik:?}"
        );
    }
    for zetik in [
        DotRect::new(23, 10, 37, 20),
        DotRect::new(20, 7, 40, 23),
        DotRect::new(20, 10, 43, 20),
        DotRect::new(20, 10, 40, 23),
    ] {
        assert_eq!(
            text_verdict(legacy, zetik, Tolerances::default()),
            Equivalence::NotEquivalent,
            "{zetik:?}"
        );
    }
}

#[test]
fn text_tolerance_is_an_input() {
    let legacy = DotRect::new(20, 10, 40, 20);
    let three_off = DotRect::new(23, 10, 37, 20);
    let loose = Tolerances {
        text_dots: 3,
        ..Tolerances::default()
    };
    let exact = Tolerances {
        text_dots: 0,
        ..Tolerances::default()
    };
    assert_eq!(
        text_verdict(legacy, three_off, loose),
        Equivalence::Equivalent
    );
    assert_eq!(
        text_verdict(legacy, DotRect::new(21, 10, 39, 20), exact),
        Equivalence::NotEquivalent
    );
}

#[test]
fn text_inside_a_frame_does_not_fail_the_frame() {
    // An outlined frame around a text whose glyph dots differ between the sides.
    let frame = DotRect::new(5, 5, 100, 40);
    let text = DotRect::new(20, 10, 40, 20);
    let mut legacy_raster = blank();
    legacy_raster.draw_shape_box(frame, 2, 0, false);
    let mut zetik_raster = legacy_raster.clone();
    legacy_raster.fill_rect(DotRect::new(20, 10, 40, 4), true);
    zetik_raster.fill_rect(DotRect::new(20, 26, 40, 4), true);
    let elements = [
        element(ElementKind::Box, frame),
        DrawnElement {
            offset: 40,
            ..element(ElementKind::Text, text)
        },
    ];
    let verdict = compare(
        &side(&legacy_raster, &elements),
        &side(&zetik_raster, &elements),
        &Tolerances::default(),
    );
    assert_eq!(verdict.outcome, Equivalence::Equivalent);
    assert_eq!(verdict.layers.len(), 2);
}

/// Verdict for one barcode element; the rasters are identical on purpose.
fn barcode_verdict(legacy: &DrawnElement, zetik: &DrawnElement) -> Equivalence {
    let raster = filled(&[legacy.bounds]);
    let (legacy_elements, zetik_elements) = ([legacy.clone()], [zetik.clone()]);
    let verdict = compare(
        &side(&raster, &legacy_elements),
        &side(&raster, &zetik_elements),
        &Tolerances::default(),
    );
    assert_eq!(verdict.layers.len(), 1);
    assert_eq!(verdict.layers[0].rule, LayerRule::BarcodeData);
    verdict.outcome
}

#[test]
fn barcode_with_identical_facts_is_equivalent() {
    let bounds = DotRect::new(10, 10, 90, 40);
    assert_eq!(
        barcode_verdict(
            &barcode(bounds, "12345678", 2),
            &barcode(bounds, "12345678", 2)
        ),
        Equivalence::Equivalent
    );
}

#[test]
fn barcode_with_a_changed_digit_is_not_equivalent() {
    let bounds = DotRect::new(10, 10, 90, 40);
    assert_eq!(
        barcode_verdict(
            &barcode(bounds, "12345678", 2),
            &barcode(bounds, "12345679", 2)
        ),
        Equivalence::NotEquivalent
    );
}

#[test]
fn barcode_moved_by_one_dot_or_with_another_module_is_not_equivalent() {
    let bounds = DotRect::new(10, 10, 90, 40);
    let legacy = barcode(bounds, "12345678", 2);
    for moved in [DotRect::new(11, 10, 90, 40), DotRect::new(10, 9, 90, 40)] {
        assert_eq!(
            barcode_verdict(&legacy, &barcode(moved, "12345678", 2)),
            Equivalence::NotEquivalent,
            "{moved:?}"
        );
    }
    assert_eq!(
        barcode_verdict(&legacy, &barcode(bounds, "12345678", 3)),
        Equivalence::NotEquivalent
    );
    let mut other_symbology = legacy.clone();
    if let Some(detail) = &mut other_symbology.barcode {
        detail.symbology = Barcode1dSymbology::Gs1128;
    }
    assert_eq!(
        barcode_verdict(&legacy, &other_symbology),
        Equivalence::NotEquivalent
    );
}

#[test]
fn incomplete_side_is_never_equivalent_even_with_identical_rasters() {
    let rect = DotRect::new(20, 10, 30, 12);
    let raster = filled(&[rect]);
    let elements = [element(ElementKind::Box, rect)];
    for (legacy_incomplete, zetik_incomplete) in [(true, false), (false, true), (true, true)] {
        let verdict = compare(
            &LabelSide {
                incomplete: legacy_incomplete,
                ..side(&raster, &elements)
            },
            &LabelSide {
                incomplete: zetik_incomplete,
                ..side(&raster, &elements)
            },
            &Tolerances::default(),
        );
        assert_eq!(verdict.outcome, Equivalence::Incomplete);
        assert!(verdict.layers[0].passed);
    }
}

#[test]
fn element_missing_on_one_side_is_not_equivalent() {
    let rect = DotRect::new(20, 10, 30, 12);
    let raster = filled(&[rect]);
    let elements = [element(ElementKind::Box, rect)];
    for (legacy, zetik) in [(&elements[..], &[][..]), (&[][..], &elements[..])] {
        let verdict = compare(
            &side(&raster, legacy),
            &side(&raster, zetik),
            &Tolerances::default(),
        );
        assert_eq!(verdict.outcome, Equivalence::NotEquivalent);
        assert_eq!(verdict.layers.len(), 1);
        assert!(!verdict.layers[0].passed);
    }
}

#[test]
fn ink_outside_every_element_is_not_equivalent() {
    // Both sides list the same box and draw it alike. One side also has a 3 x 3 blot
    // that no element accounts for, far from the box.
    let rect = DotRect::new(20, 10, 30, 12);
    let blot = DotRect::new(90, 40, 3, 3);
    let elements = [element(ElementKind::Box, rect)];
    let (clean, blotted) = (filled(&[rect]), filled(&[rect, blot]));
    for (legacy, zetik) in [(&clean, &blotted), (&blotted, &clean)] {
        let verdict = compare(
            &side(legacy, &elements),
            &side(zetik, &elements),
            &Tolerances::default(),
        );
        assert_eq!(verdict.outcome, Equivalence::NotEquivalent);
        assert_eq!(verdict.stray_dots_outside_elements, 9);
        assert!(verdict.layers[0].passed, "the box itself matches");
    }
}

#[test]
fn ink_outside_every_element_passes_when_both_sides_have_it_within_the_tolerance() {
    let rect = DotRect::new(20, 10, 30, 12);
    let elements = [element(ElementKind::Box, rect)];
    let legacy = filled(&[rect, DotRect::new(90, 40, 3, 3)]);
    for (shift, expected) in [
        (1, Equivalence::Equivalent),
        (2, Equivalence::NotEquivalent),
    ] {
        let zetik = filled(&[rect, DotRect::new(90 + shift, 40, 3, 3)]);
        let verdict = compare(
            &side(&legacy, &elements),
            &side(&zetik, &elements),
            &Tolerances::default(),
        );
        assert_eq!(verdict.outcome, expected, "shift {shift}");
    }
}

#[test]
fn ink_without_any_element_is_compared() {
    let blot = filled(&[DotRect::new(5, 5, 4, 4)]);
    let verdict = compare(
        &side(&blot, &[]),
        &side(&blank(), &[]),
        &Tolerances::default(),
    );
    assert_eq!(verdict.outcome, Equivalence::NotEquivalent);
    assert_eq!(verdict.stray_dots_outside_elements, 16);
}

#[test]
fn rasters_of_different_sizes_are_not_equivalent() {
    let legacy_raster = blank();
    let zetik_raster = Bitmap1Bit::new(WIDTH + 1, HEIGHT).expect("raster allocates");
    let verdict = compare(
        &side(&legacy_raster, &[]),
        &side(&zetik_raster, &[]),
        &Tolerances::default(),
    );
    assert!(!verdict.label_size_matches);
    assert_eq!(verdict.outcome, Equivalence::NotEquivalent);
}

#[test]
fn default_tolerances_are_the_starting_values_of_the_specification() {
    assert_eq!(
        Tolerances::default(),
        Tolerances {
            shape_dots: 1,
            text_dots: 2
        }
    );
}

#[test]
fn verdict_serializes_with_the_tolerances_and_the_result_per_layer() {
    let legacy = DotRect::new(20, 10, 30, 12);
    let raster = filled(&[legacy]);
    let elements = [element(ElementKind::Box, legacy)];
    let verdict = compare(
        &side(&raster, &elements),
        &side(&blank(), &elements),
        &Tolerances::default(),
    );
    let json = serde_json::to_value(&verdict).expect("verdict serializes");
    assert_eq!(json["outcome"], "not_equivalent");
    assert_eq!(json["tolerances"]["shape_dots"], 1);
    assert_eq!(json["tolerances"]["text_dots"], 2);
    assert_eq!(json["layers"][0]["kind"], "box");
    assert_eq!(json["layers"][0]["rule"], "dots");
    assert_eq!(json["layers"][0]["passed"], false);
    assert_eq!(json["layers"][0]["offset"], 3);
}
