//! Round trip: the imported IR rendered by Zetik against the legacy reference raster.
//!
//! Each stream is small enough to check by hand, and each test also pins a hand-counted
//! fact about the Zetik raster so the two sides cannot agree on a shared mistake.
//! Shapes, reverse areas and barcodes must match dot for dot. Text uses a substitute
//! font on both sides, so only its bounding box is compared, within two dots.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_expr::EvalContext;
use zetik_ir::{DocumentId, ValidationProfile};
use zetik_migrate::{ImportOptions, decompile, interpret, parse_zpl};
use zetik_render::{
    Bitmap1Bit, DotRect, EmptyAssetResolver, ThermalHeadProfile, prepare_label, rasterize,
};

/// Returns `(reference raster, Zetik raster)` for a stream that must import completely.
fn both_rasters(zpl: &str, profile: ThermalHeadProfile) -> (Bitmap1Bit, Bitmap1Bit) {
    let stream = parse_zpl(zpl.as_bytes());
    let reference = interpret(&stream, profile).expect("stream interprets");
    assert!(!reference.incomplete, "skipped: {:?}", reference.skipped);

    let options = ImportOptions::new(DocumentId::from_bytes([3; 16])).with_profile(profile);
    let import = decompile(&stream, &options).expect("stream decompiles");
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
        &EmptyAssetResolver,
    )
    .expect("imported document quantizes");
    assert_eq!(pages.len(), 1);
    let zetik = rasterize(&pages[0]).expect("imported document rasterizes");
    (reference.raster, zetik)
}

fn assert_dot_exact(zpl: &str, profile: ThermalHeadProfile) -> Bitmap1Bit {
    let (reference, zetik) = both_rasters(zpl, profile);
    assert_eq!(
        (zetik.width_dots(), zetik.height_dots()),
        (reference.width_dots(), reference.height_dots())
    );
    assert!(
        zetik == reference,
        "rasters differ for {zpl} at {profile:?}"
    );
    zetik
}

/// Bounding box of the black dots of `raster`.
fn ink_bounds(raster: &Bitmap1Bit) -> DotRect {
    let (mut left, mut top, mut right, mut bottom) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    for y in 0..i64::from(raster.height_dots()) {
        for x in 0..i64::from(raster.width_dots()) {
            if raster.get_dot(x, y) {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x);
                bottom = bottom.max(y);
            }
        }
    }
    assert!(left <= right, "raster has no black dot");
    DotRect::new(left, top, right - left + 1, bottom - top + 1)
}

const ALL_PROFILES: [ThermalHeadProfile; 3] = [
    ThermalHeadProfile::Dpi203,
    ThermalHeadProfile::Dpi300,
    ThermalHeadProfile::Dpi600,
];

#[test]
fn filled_box_round_trips_dot_exact() {
    for profile in ALL_PROFILES {
        let zetik = assert_dot_exact("^XA^PW40^LL30^FO5,4^GB10,6,3^FS^XZ", profile);
        assert_eq!(zetik.black_dot_count(), 60);
        assert_eq!(ink_bounds(&zetik), DotRect::new(5, 4, 10, 6));
    }
}

#[test]
fn outlined_box_round_trips_dot_exact() {
    for profile in ALL_PROFILES {
        let zetik = assert_dot_exact("^XA^PW40^LL30^FO5,4^GB20,10,2^FS^XZ", profile);
        // 20 x 10 outer minus the 16 x 6 white interior.
        assert_eq!(zetik.black_dot_count(), 104);
        assert!(!zetik.get_dot(7, 6));
    }
}

#[test]
fn box_flush_with_the_label_edges_round_trips_dot_exact() {
    for profile in ALL_PROFILES {
        let zetik = assert_dot_exact("^XA^PW37^LL23^FO0,0^GB37,23,2^FS^XZ", profile);
        // 37 x 23 outer minus the 33 x 19 white interior.
        assert_eq!(zetik.black_dot_count(), 224);
    }
}

#[test]
fn lines_round_trip_dot_exact() {
    for profile in ALL_PROFILES {
        let zetik = assert_dot_exact(
            "^XA^PW40^LL30^FO4,6^GB30,3,3^FS^FO10,12^GB2,15,2^FS^FO20,12^GB1,10,1^FS^XZ",
            profile,
        );
        // 30 x 3 + 2 x 15 + 1 x 10.
        assert_eq!(zetik.black_dot_count(), 130);
        assert!(zetik.get_dot(4, 6) && zetik.get_dot(33, 8));
        assert!(zetik.get_dot(10, 12) && zetik.get_dot(11, 26));
    }
}

#[test]
fn reverse_field_over_a_box_round_trips_dot_exact() {
    for profile in ALL_PROFILES {
        let zetik = assert_dot_exact(
            "^XA^PW40^LL30^FO0,0^GB20,10,10^FS^FO10,0^FR^GB20,10,10^FS^XZ",
            profile,
        );
        // Columns 0..=9 and 20..=29 stay black, columns 10..=19 are inverted to white.
        assert_eq!(zetik.black_dot_count(), 200);
        assert!(!zetik.get_dot(15, 5));
    }
}

#[test]
fn reverse_outline_inside_a_filled_box_round_trips_dot_exact() {
    for profile in ALL_PROFILES {
        let zetik = assert_dot_exact(
            "^XA^PW40^LL30^FO2,2^GB30,20,20^FS^FO6,6^FR^GB12,8,2^FS^XZ",
            profile,
        );
        // 30 x 20 black minus the outline dots: 12 x 8 outer minus its 8 x 4 interior.
        assert_eq!(zetik.black_dot_count(), 600 - 64);
        assert!(!zetik.get_dot(6, 6));
        assert!(zetik.get_dot(10, 10));
    }
}

#[test]
fn reverse_field_partly_outside_a_box_round_trips_dot_exact() {
    for profile in ALL_PROFILES {
        let zetik = assert_dot_exact(
            "^XA^PW40^LL30^FO5,5^GB10,10,10^FS^FO10,10^FR^GB10,10,10^FS^XZ",
            profile,
        );
        // Two 10 x 10 squares sharing a 5 x 5 corner that turns white.
        assert_eq!(zetik.black_dot_count(), 150);
        assert!(!zetik.get_dot(12, 12));
    }
}

#[test]
fn code128_round_trips_dot_exact() {
    // The module must reach 190 µm: 2 dots at 203 dpi, 3 at 300 dpi, 5 at 600 dpi.
    for (profile, module) in [
        (ThermalHeadProfile::Dpi203, 2_i64),
        (ThermalHeadProfile::Dpi300, 3),
        (ThermalHeadProfile::Dpi600, 5),
    ] {
        let zpl = format!("^XA^PW600^LL60^BY{module}^FO60,10^BCN,40,N,N,N^FDAb12^FS^XZ");
        let zetik = assert_dot_exact(&zpl, profile);
        // Start B is 11010010000: two modules of bar, one of space, one of bar.
        assert!(!zetik.get_dot(59, 10));
        assert!(zetik.get_dot(60, 10));
        assert!(zetik.get_dot(60 + 2 * module - 1, 49));
        assert!(!zetik.get_dot(60 + 2 * module, 10));
        assert!(zetik.get_dot(60 + 3 * module, 10));
        assert!(!zetik.get_dot(60, 9) && !zetik.get_dot(60, 50));
    }
}

#[test]
fn code128_in_automatic_mode_round_trips_dot_exact() {
    let zetik = assert_dot_exact(
        "^XA^PW400^LL60^BY2^FO60,10^BCN,40,N,N,N,A^FD12345678^FS^XZ",
        ThermalHeadProfile::Dpi203,
    );
    assert!(zetik.get_dot(60, 10));
}

#[test]
fn text_bounding_box_round_trips_within_two_dots() {
    for profile in ALL_PROFILES {
        for zpl in [
            "^XA^PW300^LL100^FO10,5^A0N,30,30^FDHI^FS^XZ",
            "^XA^PW400^LL120^CF0,40^FO20,30^FDLot 42 / ok^FS^XZ",
        ] {
            let (reference, zetik) = both_rasters(zpl, profile);
            let expected = ink_bounds(&reference);
            let actual = ink_bounds(&zetik);
            let edges = [
                (expected.x - actual.x).abs(),
                (expected.y - actual.y).abs(),
                (expected.x + expected.width - actual.x - actual.width).abs(),
                (expected.y + expected.height - actual.y - actual.height).abs(),
            ];
            assert!(
                edges.iter().all(|delta| *delta <= 2),
                "{zpl} at {profile:?}: expected {expected:?}, got {actual:?}"
            );
        }
    }
}

#[test]
fn mixed_label_keeps_shapes_and_barcode_dot_exact_outside_the_text() {
    let zpl = "^XA^PW300^LL200^CF0,24^FO10,10^GB280,180,2^FS^FO20,20^FDLOT 42^FS\
               ^BY2^FO40,60^BCN,50,N,N,N^FDAb12^FS^FO10,150^GB280,2,2^FS^XZ";
    let (reference, zetik) = both_rasters(zpl, ThermalHeadProfile::Dpi203);

    // The text cell sits on rows 20..50; everything below it must match dot for dot.
    for y in 55..200 {
        for x in 0..300 {
            assert_eq!(
                zetik.get_dot(x, y),
                reference.get_dot(x, y),
                "dot ({x}, {y})"
            );
        }
    }
    assert!(zetik.get_dot(10, 10) && zetik.get_dot(289, 189));
}
