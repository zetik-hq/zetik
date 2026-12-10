//! Integration tests for `ThermalHeadProfile` nanometer Dot-Snapping.

// Rust guideline compliant 2026-10-09

use zetik_render::{
    NM_PER_INCH, NM_PER_UM, PITCH_203_DPI_NM, PITCH_300_DPI_NM, PITCH_600_DPI_NM, RenderError,
    ThermalHeadProfile,
};

#[test]
fn thermal_head_profiles_match_exact_nanometer_pitches() {
    assert_eq!(NM_PER_INCH, 25_400_000);
    assert_eq!(NM_PER_UM, 1_000);
    assert_eq!(PITCH_203_DPI_NM, 125_000);
    assert_eq!(PITCH_300_DPI_NM, 84_667);
    assert_eq!(PITCH_600_DPI_NM, 42_333);

    assert_eq!(ThermalHeadProfile::Dpi203.dpi(), 203);
    assert_eq!(ThermalHeadProfile::Dpi203.dot_pitch_nm(), 125_000);
    assert_eq!(ThermalHeadProfile::Dpi203.dots_per_mm_nominal(), 8);

    assert_eq!(ThermalHeadProfile::Dpi300.dpi(), 300);
    assert_eq!(ThermalHeadProfile::Dpi300.dot_pitch_nm(), 84_667);
    assert_eq!(ThermalHeadProfile::Dpi300.dots_per_mm_nominal(), 12);

    assert_eq!(ThermalHeadProfile::Dpi600.dpi(), 600);
    assert_eq!(ThermalHeadProfile::Dpi600.dot_pitch_nm(), 42_333);
    assert_eq!(ThermalHeadProfile::Dpi600.dots_per_mm_nominal(), 24);
}

#[test]
fn one_inch_rounds_to_exact_nominal_dpi_across_all_profiles() {
    // 1 inch = 25,400 um = 25,400,000 nm
    let one_inch_um = 25_400;
    assert_eq!(
        ThermalHeadProfile::Dpi203.um_to_dots_round(one_inch_um),
        Ok(203)
    );
    assert_eq!(
        ThermalHeadProfile::Dpi300.um_to_dots_round(one_inch_um),
        Ok(300)
    );
    assert_eq!(
        ThermalHeadProfile::Dpi600.um_to_dots_round(one_inch_um),
        Ok(600)
    );
}

#[test]
fn floor_and_ceil_dot_snapping_match_gs1_ean13_worked_example() {
    // EAN-13 module at 80% magnification = 264 um (264,000 nm)
    // At 203 dpi (125,000 nm): floor = 2 dots (250,000 nm < 264,000 nm), ceil = 3 dots (375,000 nm)
    let profile = ThermalHeadProfile::Dpi203;
    assert_eq!(profile.um_to_dots_floor(264), Ok(2));
    assert_eq!(profile.um_to_dots_ceil(264), Ok(3));
    assert_eq!(profile.dots_to_nm(2), Ok(250_000));
    assert_eq!(profile.dots_to_nm(3), Ok(375_000));

    // Exact multiple: 100 mm (100,000 um) at 203 dpi = 800 dots exactly
    assert_eq!(profile.um_to_dots_floor(100_000), Ok(800));
    assert_eq!(profile.um_to_dots_round(100_000), Ok(800));
    assert_eq!(profile.um_to_dots_ceil(100_000), Ok(800));
}

#[test]
fn stroke_snapping_preserves_zero_and_clamps_positive_thin_strokes_to_one_dot() {
    let profile = ThermalHeadProfile::Dpi203;
    assert_eq!(profile.snap_stroke_dots(0), Ok(0));
    // 50 um < 125 um dot pitch, must stay visible as 1 dot rather than vanishing to 0
    assert_eq!(profile.snap_stroke_dots(50), Ok(1));
    assert_eq!(profile.snap_stroke_dots(250), Ok(2));
    assert!(matches!(
        profile.snap_stroke_dots(-1),
        Err(RenderError::InvalidGeometry { .. })
    ));
}

#[test]
fn dot_snapping_handles_negative_coordinates_and_rejects_overflow() {
    let profile = ThermalHeadProfile::Dpi203;
    assert_eq!(profile.um_to_dots_round(-250), Ok(-2));
    assert_eq!(profile.um_to_dots_floor(-1), Ok(-1));
    assert_eq!(profile.um_to_dots_ceil(-1), Ok(0));

    assert!(matches!(
        profile.dots_to_nm(i64::MAX),
        Err(RenderError::ArithmeticOverflow)
    ));
}
