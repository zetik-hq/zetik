//! Integration tests for integer `ShapeBox` and `Line` 1-bit rasterization primitives.

// Rust guideline compliant 2026-10-09

use zetik_render::{Bitmap1Bit, DotPoint, DotRect};

#[test]
fn sharp_filled_and_stroked_shape_boxes_rasterize_exact_dots() {
    let mut filled = Bitmap1Bit::new(12, 10).expect("valid bitmap");
    filled.draw_shape_box(DotRect::new(2, 1, 6, 4), 0, 0, true);
    assert_eq!(filled.black_dot_count(), 24);
    assert!(filled.get_dot(2, 1));
    assert!(filled.get_dot(7, 4));
    assert!(!filled.get_dot(1, 1));
    assert!(!filled.get_dot(8, 4));

    let mut stroked = Bitmap1Bit::new(12, 10).expect("valid bitmap");
    stroked.draw_shape_box(DotRect::new(2, 1, 6, 6), 2, 0, false);
    // 6x6 outer = 36 dots minus 2x2 inner = 4 dots -> 32 dots
    assert_eq!(stroked.black_dot_count(), 32);
    assert!(stroked.get_dot(2, 1));
    assert!(stroked.get_dot(3, 2));
    assert!(!stroked.get_dot(4, 3));
    assert!(!stroked.get_dot(5, 4));
}

#[test]
fn rounded_shape_boxes_maintain_exact_four_way_symmetry() {
    let mut filled = Bitmap1Bit::new(24, 24).expect("valid bitmap");
    let rect = DotRect::new(2, 2, 20, 20);
    filled.draw_shape_box(rect, 0, 6, true);

    // Extreme corner dots are cut off by rounding, while center is solid
    assert!(!filled.get_dot(2, 2));
    assert!(!filled.get_dot(21, 2));
    assert!(!filled.get_dot(2, 21));
    assert!(!filled.get_dot(21, 21));
    assert!(filled.get_dot(11, 11));
    assert!(filled.get_dot(11, 2));

    // Exact 4-way mirror symmetry across the entire rounded box
    for dy in 0..rect.height {
        for dx in 0..rect.width {
            let tl = filled.get_dot(rect.x + dx, rect.y + dy);
            let tr = filled.get_dot(rect.x + rect.width - 1 - dx, rect.y + dy);
            let bl = filled.get_dot(rect.x + dx, rect.y + rect.height - 1 - dy);
            let br = filled.get_dot(rect.x + rect.width - 1 - dx, rect.y + rect.height - 1 - dy);
            assert_eq!(tl, tr, "horizontal asymmetry at ({dx}, {dy})");
            assert_eq!(tl, bl, "vertical asymmetry at ({dx}, {dy})");
            assert_eq!(tl, br, "diagonal asymmetry at ({dx}, {dy})");
        }
    }

    // Stroked rounded box keeps interior empty while preserving 4-way symmetry
    let mut stroked = Bitmap1Bit::new(24, 24).expect("valid bitmap");
    stroked.draw_shape_box(rect, 2, 6, false);
    assert!(!stroked.get_dot(2, 2));
    assert!(!stroked.get_dot(11, 11));
    assert!(stroked.get_dot(11, 2));
    assert!(stroked.get_dot(11, 3));
    assert!(!stroked.get_dot(11, 4));
    assert!(stroked.black_dot_count() < filled.black_dot_count());
}

#[test]
fn bresenham_lines_rasterize_axis_aligned_and_diagonal_strokes() {
    // Horizontal 1-dot line from (1, 3) to (8, 3) inclusive -> 8 dots
    let mut horiz = Bitmap1Bit::new(10, 8).expect("valid bitmap");
    horiz.draw_line(DotPoint::new(1, 3), DotPoint::new(8, 3), 1);
    assert_eq!(horiz.black_dot_count(), 8);
    for x in 1..=8 {
        assert!(horiz.get_dot(x, 3));
    }

    // Vertical 3-dot thick line from (4, 1) to (4, 6) inclusive -> 6 * 3 = 18 dots
    let mut vert = Bitmap1Bit::new(10, 8).expect("valid bitmap");
    vert.draw_line(DotPoint::new(4, 1), DotPoint::new(4, 6), 3);
    assert_eq!(vert.black_dot_count(), 18);
    for y in 1..=6 {
        assert!(vert.get_dot(3, y));
        assert!(vert.get_dot(4, y));
        assert!(vert.get_dot(5, y));
    }

    // 45-degree diagonal 1-dot line from (1, 1) to (6, 6) -> 6 dots on main diagonal
    let mut diag = Bitmap1Bit::new(10, 10).expect("valid bitmap");
    diag.draw_line(DotPoint::new(1, 1), DotPoint::new(6, 6), 1);
    assert_eq!(diag.black_dot_count(), 6);
    for i in 1..=6 {
        assert!(diag.get_dot(i, i));
    }

    // Thick diagonal line has strictly more dots than 1-dot diagonal and covers endpoints
    let mut thick_diag = Bitmap1Bit::new(12, 12).expect("valid bitmap");
    thick_diag.draw_line(DotPoint::new(2, 2), DotPoint::new(9, 9), 3);
    assert!(thick_diag.black_dot_count() > 8);
    assert!(thick_diag.get_dot(2, 2));
    assert!(thick_diag.get_dot(9, 9));
}
