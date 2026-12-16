//! Integration tests for integer dot geometry, orthogonal rotations, and `Bitmap1Bit`.

// Rust guideline compliant 2026-10-09

use zetik_ir::Orientation;
use zetik_render::{
    Bitmap1Bit, DotPoint, DotRect, RenderError, compose_orientations, oriented_dimensions,
    rotate_point, rotate_rect,
};

#[test]
fn compose_orientations_forms_cyclic_quarter_turn_group() {
    assert_eq!(
        compose_orientations(Orientation::Deg0, Orientation::Deg90),
        Orientation::Deg90
    );
    assert_eq!(
        compose_orientations(Orientation::Deg90, Orientation::Deg90),
        Orientation::Deg180
    );
    assert_eq!(
        compose_orientations(Orientation::Deg180, Orientation::Deg90),
        Orientation::Deg270
    );
    assert_eq!(
        compose_orientations(Orientation::Deg270, Orientation::Deg90),
        Orientation::Deg0
    );
    assert_eq!(
        compose_orientations(Orientation::Deg180, Orientation::Deg270),
        Orientation::Deg90
    );
}

#[test]
fn rotate_point_and_rect_match_exact_integer_transposition() {
    let (w, h) = (10, 6);
    assert_eq!(oriented_dimensions(w, h, Orientation::Deg0), (10, 6));
    assert_eq!(oriented_dimensions(w, h, Orientation::Deg90), (6, 10));
    assert_eq!(oriented_dimensions(w, h, Orientation::Deg180), (10, 6));
    assert_eq!(oriented_dimensions(w, h, Orientation::Deg270), (6, 10));

    let p = DotPoint::new(2, 1);
    assert_eq!(
        rotate_point(p, w, h, Orientation::Deg0),
        DotPoint::new(2, 1)
    );
    assert_eq!(
        rotate_point(p, w, h, Orientation::Deg90),
        DotPoint::new(4, 2)
    );
    assert_eq!(
        rotate_point(p, w, h, Orientation::Deg180),
        DotPoint::new(7, 4)
    );
    assert_eq!(
        rotate_point(p, w, h, Orientation::Deg270),
        DotPoint::new(1, 7)
    );

    // Four 90-degree clockwise turns return the original point
    let p1 = rotate_point(p, w, h, Orientation::Deg90);
    let p2 = rotate_point(p1, h, w, Orientation::Deg90);
    let p3 = rotate_point(p2, w, h, Orientation::Deg90);
    let p4 = rotate_point(p3, h, w, Orientation::Deg90);
    assert_eq!(p4, p);

    let r = DotRect::new(2, 1, 3, 2);
    assert_eq!(
        rotate_rect(r, w, h, Orientation::Deg0),
        DotRect::new(2, 1, 3, 2)
    );
    assert_eq!(
        rotate_rect(r, w, h, Orientation::Deg90),
        DotRect::new(3, 2, 2, 3)
    );
    assert_eq!(
        rotate_rect(r, w, h, Orientation::Deg180),
        DotRect::new(5, 3, 3, 2)
    );
    assert_eq!(
        rotate_rect(r, w, h, Orientation::Deg270),
        DotRect::new(1, 5, 2, 3)
    );
}

#[test]
fn bitmap_uses_msb_first_packing_and_clips_out_of_bounds_safely() {
    let mut bmp = Bitmap1Bit::new(10, 3).expect("valid 10x3 bitmap");
    assert_eq!(bmp.width_dots(), 10);
    assert_eq!(bmp.height_dots(), 3);
    assert_eq!(bmp.row_stride_bytes(), 2);
    assert_eq!(bmp.as_bytes().len(), 6);

    bmp.set_dot(0, 0, true);
    bmp.set_dot(7, 0, true);
    bmp.set_dot(8, 0, true);
    bmp.set_dot(-1, 0, true);
    bmp.set_dot(10, 0, true);
    bmp.set_dot(0, 3, true);

    assert_eq!(bmp.as_bytes()[0], 0b1000_0001);
    assert_eq!(bmp.as_bytes()[1], 0b1000_0000);
    assert!(bmp.get_dot(0, 0));
    assert!(bmp.get_dot(7, 0));
    assert!(bmp.get_dot(8, 0));
    assert!(!bmp.get_dot(1, 0));
    assert!(!bmp.get_dot(-1, 0));
    assert!(!bmp.get_dot(10, 0));
    assert_eq!(bmp.black_dot_count(), 3);
}

#[test]
fn bitmap_rotations_preserve_every_dot_and_round_trip_after_four_quarter_turns() {
    let mut bmp = Bitmap1Bit::new(5, 3).expect("valid 5x3 bitmap");
    let lit = [
        DotPoint::new(0, 0),
        DotPoint::new(1, 0),
        DotPoint::new(4, 2),
    ];
    for pt in lit {
        bmp.set_dot(pt.x, pt.y, true);
    }

    for orient in [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ] {
        let rotated = bmp.rotated(orient);
        let (exp_w, exp_h) = oriented_dimensions(5, 3, orient);
        assert_eq!(i64::from(rotated.width_dots()), exp_w);
        assert_eq!(i64::from(rotated.height_dots()), exp_h);
        assert_eq!(rotated.black_dot_count(), 3);
        for pt in lit {
            let mapped = rotate_point(pt, 5, 3, orient);
            assert!(rotated.get_dot(mapped.x, mapped.y));
        }
    }

    let round_trip = bmp
        .rotated(Orientation::Deg90)
        .rotated(Orientation::Deg90)
        .rotated(Orientation::Deg90)
        .rotated(Orientation::Deg90);
    assert_eq!(round_trip, bmp);
}

#[test]
fn bitmap_to_rgba_is_deterministic_and_rejects_zero_dimensions() {
    assert!(matches!(
        Bitmap1Bit::new(0, 10),
        Err(RenderError::InvalidBitmapDimensions { .. })
    ));
    assert!(matches!(
        Bitmap1Bit::new(10, 0),
        Err(RenderError::InvalidBitmapDimensions { .. })
    ));

    let mut bmp = Bitmap1Bit::new(2, 2).expect("valid 2x2 bitmap");
    bmp.set_dot(0, 0, true);
    bmp.set_dot(1, 1, true);

    let rgba1 = bmp.to_rgba();
    let rgba2 = bmp.to_rgba();
    assert_eq!(rgba1, rgba2);
    assert_eq!(
        rgba1,
        vec![
            0x00, 0x00, 0x00, 0xFF, // (0, 0) black
            0xFF, 0xFF, 0xFF, 0xFF, // (1, 0) white
            0xFF, 0xFF, 0xFF, 0xFF, // (0, 1) white
            0x00, 0x00, 0x00, 0xFF, // (1, 1) black
        ]
    );
}
