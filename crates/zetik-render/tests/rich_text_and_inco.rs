//! Integration tests for `RichText` layout, alignments, rotations, EU INCO, and `auto_shrink`.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use zetik_expr::EvalContext;
use zetik_ir::{
    AllergenEmphasis, Canvas, DocumentId, IncoFormatterConfig, InkChannel, IrVersion,
    LabelDocument, Layer, MediaType, Orientation, RichTextLayer, ShapeBoxLayer, TextAlign,
};
use zetik_render::{
    EmptyAssetResolver, OverlayKind, QuantizedLayer, RenderDiagnosticCode, RenderError,
    ThermalHeadProfile, prepare_label, rasterize,
};

fn doc_with_rich_text(layer: RichTextLayer, canvas_orientation: Orientation) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_bytes([1u8; 16]),
        canvas: Canvas {
            width_um: 80_000,
            height_um: 40_000,
            corner_radius_um: 0,
            gap_um: 2_000,
            media_type: MediaType::DirectThermal,
            orientation: canvas_orientation,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: vec![Layer::RichText(layer)],
    }
}

fn base_rich_text(text_expr: &str) -> RichTextLayer {
    RichTextLayer {
        layer_id: "txt_main".to_owned(),
        x_um: 2_000,
        y_um: 2_000,
        width_um: 76_000,
        height_um: 30_000,
        font_family: "Inter".to_owned(),
        font_size_um: 3_000,
        auto_shrink_min_um: None,
        text_expr: text_expr.to_owned(),
        align: TextAlign::Left,
        inco_formatter: None,
        rotation: Orientation::Deg0,
        reverse: false,
        ink_channel: InkChannel::Black,
    }
}

fn ink_x_bounds(bmp: &zetik_render::Bitmap1Bit) -> (i64, i64) {
    let mut min_x = i64::MAX;
    let mut max_x = i64::MIN;
    for y in 0..i64::from(bmp.height_dots()) {
        for x in 0..i64::from(bmp.width_dots()) {
            if bmp.get_dot(x, y) {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
            }
        }
    }
    (min_x, max_x)
}

#[test]
fn rich_text_evaluates_expr_and_rasterizes_with_text_box_overlay() {
    let mut ctx = EvalContext::new();
    ctx.set_var("product", "Organic Oat Milk");

    let layer = base_rich_text("product");
    let doc = doc_with_rich_text(layer, Orientation::Deg0);

    let pages = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi300, &EmptyAssetResolver)
        .expect("prepare_label must succeed");
    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].overlays.len(), 1);
    assert_eq!(pages[0].overlays[0].kind, OverlayKind::TextBox);

    let bmp = rasterize(&pages[0]).expect("rasterize must succeed");
    assert!(bmp.black_dot_count() > 50);
}

#[test]
fn rich_text_horizontal_alignments_position_ink_correctly() {
    let ctx = EvalContext::new();
    let mut left_rt = base_rich_text("\"ABC\"");
    left_rt.align = TextAlign::Left;
    let mut center_rt = base_rich_text("\"ABC\"");
    center_rt.align = TextAlign::Center;
    let mut right_rt = base_rich_text("\"ABC\"");
    right_rt.align = TextAlign::Right;

    let left_bmp = rasterize(
        &prepare_label(
            &doc_with_rich_text(left_rt, Orientation::Deg0),
            &ctx,
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("left")[0],
    )
    .expect("left raster");
    let center_bmp = rasterize(
        &prepare_label(
            &doc_with_rich_text(center_rt, Orientation::Deg0),
            &ctx,
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("center")[0],
    )
    .expect("center raster");
    let right_bmp = rasterize(
        &prepare_label(
            &doc_with_rich_text(right_rt, Orientation::Deg0),
            &ctx,
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("right")[0],
    )
    .expect("right raster");

    let (lx0, lx1) = ink_x_bounds(&left_bmp);
    let (cx0, cx1) = ink_x_bounds(&center_bmp);
    let (rx0, rx1) = ink_x_bounds(&right_bmp);

    assert!(
        lx0 < cx0 && cx0 < rx0,
        "left ({lx0}) < center ({cx0}) < right ({rx0})"
    );
    assert!(
        lx1 < cx1 && cx1 < rx1,
        "left ({lx1}) < center ({cx1}) < right ({rx1})"
    );
}

#[test]
fn rich_text_justify_expands_wrapped_line_to_right_edge() {
    let ctx = EvalContext::new();
    let mut left_rt = base_rich_text("\"alpha beta gamma delta epsilon zeta\"");
    left_rt.width_um = 30_000;
    left_rt.align = TextAlign::Left;

    let mut justify_rt = left_rt.clone();
    justify_rt.align = TextAlign::Justify;

    let left_bmp = rasterize(
        &prepare_label(
            &doc_with_rich_text(left_rt, Orientation::Deg0),
            &ctx,
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("left")[0],
    )
    .expect("left raster");
    let justify_bmp = rasterize(
        &prepare_label(
            &doc_with_rich_text(justify_rt, Orientation::Deg0),
            &ctx,
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("justify")[0],
    )
    .expect("justify raster");

    let (_, left_max_x) = ink_x_bounds(&left_bmp);
    let (_, justify_max_x) = ink_x_bounds(&justify_bmp);
    assert!(
        justify_max_x >= left_max_x,
        "justified text ({justify_max_x}) should reach at least as far right as left-aligned ({left_max_x})"
    );
}

#[test]
fn rich_text_supports_all_four_orthogonal_rotations() {
    let ctx = EvalContext::new();
    for rot in [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ] {
        let mut rt = base_rich_text("\"ROTATE\"");
        rt.width_um = 20_000;
        rt.height_um = 20_000;
        rt.rotation = rot;

        let pages = prepare_label(
            &doc_with_rich_text(rt, Orientation::Deg0),
            &ctx,
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("rotation must succeed");
        let bmp = rasterize(&pages[0]).expect("rasterize rotated text");
        assert!(
            bmp.black_dot_count() > 30,
            "rotation {rot:?} must render ink"
        );
    }
}

#[test]
fn eu_inco_allergen_emphasis_all_four_styles_and_six_languages() {
    let ctx = EvalContext::new();
    let samples = [
        ("fr", "\"Ingrédients: farine de blé, lait entier, sel.\""),
        ("en", "\"Ingredients: wheat flour, milk, peanuts.\""),
        ("de", "\"Zutaten: Weizenmehl, Milch, Soja.\""),
        ("es", "\"Ingredientes: harina de trigo, leche, soja.\""),
        ("it", "\"Ingredienti: farina di grano, latte, soia.\""),
        ("nl", "\"Ingrediënten: tarwemeel, melk, soja.\""),
    ];

    for (lang, expr) in samples {
        for emphasis in [
            AllergenEmphasis::Bold,
            AllergenEmphasis::Underline,
            AllergenEmphasis::BoldUnderline,
            AllergenEmphasis::Uppercase,
        ] {
            let mut rt = base_rich_text(expr);
            rt.inco_formatter = Some(IncoFormatterConfig {
                language: lang.to_owned(),
                emphasis,
            });
            let pages = prepare_label(
                &doc_with_rich_text(rt, Orientation::Deg0),
                &ctx,
                ThermalHeadProfile::Dpi203,
                &EmptyAssetResolver,
            )
            .expect("INCO prepare must succeed");

            let QuantizedLayer::RichText(qrt) = &pages[0].layers[0] else {
                panic!("expected QuantizedLayer::RichText");
            };

            match emphasis {
                AllergenEmphasis::Bold => {
                    assert!(
                        qrt.spans.iter().any(|s| s.bold && !s.underline),
                        "lang {lang} Bold must produce bold spans"
                    );
                }
                AllergenEmphasis::Underline => {
                    assert!(
                        qrt.spans.iter().any(|s| !s.bold && s.underline),
                        "lang {lang} Underline must produce underlined spans"
                    );
                }
                AllergenEmphasis::BoldUnderline => {
                    assert!(
                        qrt.spans.iter().any(|s| s.bold && s.underline),
                        "lang {lang} BoldUnderline must produce bold+underlined spans"
                    );
                }
                AllergenEmphasis::Uppercase => {
                    assert!(
                        qrt.spans
                            .iter()
                            .any(|s| s.text.chars().any(char::is_uppercase)
                                && s.text == s.text.to_uppercase()
                                && s.text.chars().any(char::is_alphabetic)),
                        "lang {lang} Uppercase must uppercase allergen spans: {:?}",
                        qrt.spans
                    );
                }
            }
        }
    }

    // Verify visually that BoldUnderline produces strictly more ink than Bold alone.
    let mut bold_rt = base_rich_text("\"Ingredients: wheat flour, milk, peanuts.\"");
    bold_rt.inco_formatter = Some(IncoFormatterConfig {
        language: "en".to_owned(),
        emphasis: AllergenEmphasis::Bold,
    });
    let mut bu_rt = bold_rt.clone();
    bu_rt.inco_formatter = Some(IncoFormatterConfig {
        language: "en".to_owned(),
        emphasis: AllergenEmphasis::BoldUnderline,
    });

    let bold_dots = rasterize(
        &prepare_label(
            &doc_with_rich_text(bold_rt, Orientation::Deg0),
            &ctx,
            ThermalHeadProfile::Dpi300,
            &EmptyAssetResolver,
        )
        .expect("bold")[0],
    )
    .expect("bold raster")
    .black_dot_count();

    let bu_dots = rasterize(
        &prepare_label(
            &doc_with_rich_text(bu_rt, Orientation::Deg0),
            &ctx,
            ThermalHeadProfile::Dpi300,
            &EmptyAssetResolver,
        )
        .expect("bold underline")[0],
    )
    .expect("bu raster")
    .black_dot_count();

    assert!(
        bu_dots > bold_dots,
        "BoldUnderline ({bu_dots}) must render more dots than Bold ({bold_dots})"
    );
}

#[test]
fn auto_shrink_fits_overflowing_text_and_emits_diagnostic() {
    let ctx = EvalContext::new();
    let mut rt = base_rich_text(
        "\"Long product description that overflows at 5000 um but fits comfortably after shrinking.\"",
    );
    rt.width_um = 40_000;
    rt.height_um = 12_000;
    rt.font_size_um = 5_000;
    rt.auto_shrink_min_um = Some(1_500);

    let pages = prepare_label(
        &doc_with_rich_text(rt, Orientation::Deg0),
        &ctx,
        ThermalHeadProfile::Dpi300,
        &EmptyAssetResolver,
    )
    .expect("auto_shrink should fit above floor");

    let QuantizedLayer::RichText(qrt) = &pages[0].layers[0] else {
        panic!("expected RichText");
    };
    assert!(
        qrt.resolved_font_size_um < 5_000 && qrt.resolved_font_size_um >= 1_500,
        "resolved_font_size_um ({}) must be shrunk between 1500 and 5000",
        qrt.resolved_font_size_um
    );
    assert!(
        pages[0]
            .diagnostics
            .iter()
            .any(|d| d.code == RenderDiagnosticCode::TextAutoShrunk),
        "must emit TextAutoShrunk diagnostic"
    );
}

#[test]
fn auto_shrink_blocks_with_text_overflow_at_inco_1200_um_floor() {
    let ctx = EvalContext::new();
    let mut rt = base_rich_text(
        "\"Ingredients: wheat flour, milk, eggs, peanuts, soybeans, almonds, hazelnuts, celery, mustard, sesame seeds, lupin, molluscs, fish, crustaceans, sulphites.\"",
    );
    rt.width_um = 20_000;
    rt.height_um = 5_000;
    rt.font_size_um = 2_400;
    // Even if auto_shrink_min_um is set below 1200 um, INCO clamps the floor to 1200 um.
    rt.auto_shrink_min_um = Some(800);
    rt.inco_formatter = Some(IncoFormatterConfig {
        language: "en".to_owned(),
        emphasis: AllergenEmphasis::Bold,
    });

    let err = prepare_label(
        &doc_with_rich_text(rt, Orientation::Deg0),
        &ctx,
        ThermalHeadProfile::Dpi300,
        &EmptyAssetResolver,
    )
    .expect_err("must block when overflowing at 1200 um INCO floor");

    assert!(
        matches!(
            err,
            RenderError::TextOverflowAtFloor {
                floor_um: 1_200,
                ..
            }
        ),
        "expected TextOverflowAtFloor at 1200 um, got {err:?}"
    );
}

#[test]
fn unknown_font_family_returns_blocking_error() {
    let ctx = EvalContext::new();
    let mut rt = base_rich_text("\"Hello\"");
    rt.font_family = "ComicSansMS".to_owned();

    let err = prepare_label(
        &doc_with_rich_text(rt, Orientation::Deg0),
        &ctx,
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect_err("unknown font family must fail");

    assert!(matches!(err, RenderError::UnknownFontFamily { .. }));
}

#[test]
fn reverse_text_inverts_the_dots_earlier_layers_drew() {
    let text = RichTextLayer {
        reverse: true,
        ..base_rich_text("\"VOID\"")
    };
    let plain = doc_with_rich_text(
        RichTextLayer {
            reverse: false,
            ..text.clone()
        },
        Orientation::Deg0,
    );
    let mut boxed = doc_with_rich_text(text, Orientation::Deg0);
    // A filled box under the left half of the text frame only.
    boxed.layers.insert(
        0,
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "plate".to_owned(),
            x_um: 0,
            y_um: 0,
            width_um: 4_000,
            height_um: 40_000,
            stroke_um: 0,
            corner_radius_um: 0,
            filled: true,
            ink_channel: InkChannel::Black,
        }),
    );

    let render = |doc: &LabelDocument| {
        let labels = prepare_label(
            doc,
            &EvalContext::new(),
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("prepare label");
        rasterize(&labels[0]).expect("rasterize")
    };
    let glyphs = render(&plain);
    let reversed = render(&boxed);
    let plate_right = 32_i64; // 4 mm at 8 dots/mm

    let mut glyph_dots_on_plate = 0_u32;
    for y in 0..i64::from(glyphs.height_dots()) {
        for x in 0..i64::from(glyphs.width_dots()) {
            let on_plate = x < plate_right;
            // On the plate a glyph dot turns white; off the plate it turns black.
            assert_eq!(
                reversed.get_dot(x, y),
                glyphs.get_dot(x, y) != on_plate,
                "dot ({x}, {y})"
            );
            if on_plate && glyphs.get_dot(x, y) {
                glyph_dots_on_plate += 1;
            }
        }
    }
    assert!(glyph_dots_on_plate > 0, "the text must overlap the plate");
}
