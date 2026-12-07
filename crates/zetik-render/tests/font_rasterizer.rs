//! Integration tests for embedded fonts and the integer scanline glyph rasterizer.

// Rust guideline compliant 2026-10-09

use zetik_render::{
    Bitmap1Bit, EmbeddedFontFamily, FontWeight, ThermalHeadProfile, rasterize_glyph,
};

#[test]
fn all_four_embedded_families_resolve_and_have_valid_font_bytes() {
    let cases = [
        ("Inter", EmbeddedFontFamily::Inter),
        ("inter", EmbeddedFontFamily::Inter),
        ("JetBrains Mono", EmbeddedFontFamily::JetBrainsMono),
        ("JetBrainsMono", EmbeddedFontFamily::JetBrainsMono),
        (
            "Liberation Sans Narrow",
            EmbeddedFontFamily::LiberationSansNarrow,
        ),
        (
            "LiberationSansNarrow",
            EmbeddedFontFamily::LiberationSansNarrow,
        ),
        ("OCR-B", EmbeddedFontFamily::OcrB),
        ("OCRB", EmbeddedFontFamily::OcrB),
    ];

    for (name, expected) in cases {
        assert_eq!(EmbeddedFontFamily::resolve(name), Some(expected));
    }
    assert_eq!(EmbeddedFontFamily::resolve("NonExistentFont"), None);

    for family in EmbeddedFontFamily::all() {
        assert!(family.font_bytes(FontWeight::Regular).len() > 1_000);
        assert!(family.font_bytes(FontWeight::Bold).len() > 1_000);
    }
}

#[test]
fn all_four_fonts_rasterize_deterministically_across_dpis() {
    let profiles = [
        ThermalHeadProfile::Dpi203,
        ThermalHeadProfile::Dpi300,
        ThermalHeadProfile::Dpi600,
    ];

    for family in EmbeddedFontFamily::all() {
        for weight in [FontWeight::Regular, FontWeight::Bold] {
            for profile in profiles {
                let first = rasterize_glyph(family, weight, 'A', 3_000, profile)
                    .expect("glyph 'A' must rasterize");
                let second = rasterize_glyph(family, weight, 'A', 3_000, profile)
                    .expect("glyph 'A' must rasterize deterministically");

                assert_eq!(first, second, "rasterization must be bit-identical");
                assert!(first.advance_dots > 0);
                let bmp = first
                    .bitmap
                    .as_ref()
                    .expect("visible glyph 'A' must produce a bitmap");
                assert!(
                    bmp.black_dot_count() > 0,
                    "glyph 'A' for {family:?} {weight:?} at {profile:?} must have black dots"
                );
            }
        }
    }
}

#[test]
fn higher_dpi_produces_proportionally_larger_glyphs() {
    let g203 = rasterize_glyph(
        EmbeddedFontFamily::Inter,
        FontWeight::Regular,
        'M',
        4_000,
        ThermalHeadProfile::Dpi203,
    )
    .expect("203 dpi glyph");
    let g300 = rasterize_glyph(
        EmbeddedFontFamily::Inter,
        FontWeight::Regular,
        'M',
        4_000,
        ThermalHeadProfile::Dpi300,
    )
    .expect("300 dpi glyph");
    let g600 = rasterize_glyph(
        EmbeddedFontFamily::Inter,
        FontWeight::Regular,
        'M',
        4_000,
        ThermalHeadProfile::Dpi600,
    )
    .expect("600 dpi glyph");

    assert!(g203.advance_dots < g300.advance_dots);
    assert!(g300.advance_dots < g600.advance_dots);
}

#[test]
fn latin_extended_and_regulatory_glyphs_rasterize_cleanly() {
    for ch in ['é', 'è', 'ü', 'ñ', 'ç', '€', '°'] {
        let glyph = rasterize_glyph(
            EmbeddedFontFamily::Inter,
            FontWeight::Regular,
            ch,
            2_500,
            ThermalHeadProfile::Dpi300,
        )
        .expect("Latin-extended glyph must rasterize");
        assert!(
            glyph
                .bitmap
                .as_ref()
                .is_some_and(|b| b.black_dot_count() > 0),
            "character '{ch}' must have heated dots"
        );
    }
}

#[test]
fn bold_weight_produces_more_or_equal_ink_than_regular() {
    for family in EmbeddedFontFamily::all() {
        let reg = rasterize_glyph(
            family,
            FontWeight::Regular,
            'H',
            3_500,
            ThermalHeadProfile::Dpi300,
        )
        .expect("regular H");
        let bold = rasterize_glyph(
            family,
            FontWeight::Bold,
            'H',
            3_500,
            ThermalHeadProfile::Dpi300,
        )
        .expect("bold H");

        let reg_dots = reg.bitmap.as_ref().map_or(0, Bitmap1Bit::black_dot_count);
        let bold_dots = bold.bitmap.as_ref().map_or(0, Bitmap1Bit::black_dot_count);
        assert!(
            bold_dots > reg_dots,
            "bold '{family:?}' should have more black dots ({bold_dots}) than regular ({reg_dots})"
        );
    }
}

#[test]
fn inco_legal_floor_1200_um_rasterizes_without_dropout_at_203_dpi() {
    for family in EmbeddedFontFamily::all() {
        for ch in ['A', 'e', 'l', '0', '9'] {
            let glyph = rasterize_glyph(
                family,
                FontWeight::Regular,
                ch,
                1_200,
                ThermalHeadProfile::Dpi203,
            )
            .expect("1200 um glyph at 203 dpi");
            let dots = glyph.bitmap.as_ref().map_or(0, Bitmap1Bit::black_dot_count);
            assert!(
                dots > 0,
                "glyph '{ch}' of {family:?} at 1200 um / 203 dpi must not drop out"
            );
        }
    }
}
