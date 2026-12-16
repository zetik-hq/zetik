//! Integration tests for asset resolution, PNG decoding, dithering, and B3 Swiss Stencil.

#![expect(clippy::expect_used, reason = "integration test assertions")]

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::str::FromStr;

use zetik_expr::EvalContext;
use zetik_ir::{
    Canvas, DitherMode, DocumentId, IrVersion, LabelDocument, Layer, MediaType,
    MonochromeGraphicLayer, Orientation,
};
use zetik_render::{
    AssetResolver, BUILTIN_B3_STENCIL_URI, BuiltinAssetResolver, EmptyAssetResolver, GrayImage,
    OverlayKind, QuantizedLayer, RenderError, ResolvedAsset, ThermalHeadProfile, dither_grayscale,
    prepare_label, quantize_asset_to_bitmap, rasterize, render_b3_stencil,
    render_b3_stencil_for_profile, resize_grayscale,
};

fn encode_png(
    width: u32,
    height: u32,
    color_type: png::ColorType,
    bit_depth: png::BitDepth,
    pixels: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(color_type);
        encoder.set_depth(bit_depth);
        let mut writer = encoder.write_header().expect("valid PNG header");
        writer.write_image_data(pixels).expect("valid PNG data");
    }
    out
}

#[test]
fn btreemap_asset_resolver_and_png_decoding_normalize_to_grayscale() {
    let rgba_png = encode_png(
        2,
        2,
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        &[
            0, 0, 0, 255, // opaque black -> 0
            255, 255, 255, 255, // opaque white -> 255
            0, 0, 0, 0, // transparent black over white media -> 255
            255, 0, 0, 255, // pure red -> (299*255 + 500) / 1000 = 76
        ],
    );

    let mut store: BTreeMap<String, ResolvedAsset> = BTreeMap::new();
    store.insert("logo.png".to_owned(), ResolvedAsset::Png(rgba_png));

    let resolved = store
        .resolve("logo.png")
        .expect("lookup succeeds")
        .expect("asset exists");
    let gray = GrayImage::from_resolved_asset("logo.png", &resolved).expect("PNG decodes");
    assert_eq!(gray.width(), 2);
    assert_eq!(gray.height(), 2);
    assert_eq!(gray.pixels(), &[0, 255, 255, 76]);

    assert_eq!(store.resolve("missing.png").expect("lookup succeeds"), None);

    // Corrupt PNG must fail cleanly with RenderError::AssetResolution.
    let bad = ResolvedAsset::Png(b"not a png".to_vec());
    assert!(matches!(
        GrayImage::from_resolved_asset("bad.png", &bad),
        Err(RenderError::AssetResolution { .. })
    ));

    // Grayscale and GrayscaleAlpha PNG decoding.
    let gray_png = encode_png(
        2,
        1,
        png::ColorType::Grayscale,
        png::BitDepth::Eight,
        &[10, 240],
    );
    let gray_img =
        GrayImage::from_resolved_asset("gs.png", &ResolvedAsset::Png(gray_png)).expect("gs PNG");
    assert_eq!(gray_img.pixels(), &[10, 240]);

    let alpha_png = encode_png(
        2,
        1,
        png::ColorType::GrayscaleAlpha,
        png::BitDepth::Eight,
        &[0, 255, 0, 0],
    );
    let alpha_img =
        GrayImage::from_resolved_asset("gsa.png", &ResolvedAsset::Png(alpha_png)).expect("gsa PNG");
    assert_eq!(alpha_img.pixels(), &[0, 255]);

    // Raw RGBA and Grayscale buffer length mismatches are rejected.
    let bad_rgba = ResolvedAsset::Rgba {
        width: 2,
        height: 2,
        pixels: vec![0; 4],
    };
    assert!(matches!(
        GrayImage::from_resolved_asset("bad_rgba", &bad_rgba),
        Err(RenderError::AssetResolution { .. })
    ));
    let bad_gray = ResolvedAsset::Grayscale {
        width: 2,
        height: 2,
        pixels: vec![0; 3],
    };
    assert!(matches!(
        GrayImage::from_resolved_asset("bad_gray", &bad_gray),
        Err(RenderError::AssetResolution { .. })
    ));
}

#[test]
fn integer_resizing_preserves_solids_and_scales_deterministically() {
    let solid_black = GrayImage::new("black", 4, 4, vec![0; 16]).expect("valid gray");
    let up = resize_grayscale(&solid_black, 11, 7).expect("upscale succeeds");
    assert_eq!(up.width(), 11);
    assert_eq!(up.height(), 7);
    assert!(up.pixels().iter().all(|&p| p == 0));

    let solid_white = GrayImage::new("white", 8, 6, vec![255; 48]).expect("valid gray");
    let down = resize_grayscale(&solid_white, 3, 2).expect("downscale succeeds");
    assert_eq!(down.width(), 3);
    assert_eq!(down.height(), 2);
    assert!(down.pixels().iter().all(|&p| p == 255));

    // Identity resize returns exact pixels.
    let pattern = GrayImage::new("pat", 2, 2, vec![10, 80, 170, 240]).expect("valid gray");
    let same = resize_grayscale(&pattern, 2, 2).expect("identity succeeds");
    assert_eq!(same, pattern);

    // Zero target dimension is rejected.
    assert!(matches!(
        resize_grayscale(&pattern, 0, 4),
        Err(RenderError::InvalidBitmapDimensions { .. })
    ));
}

#[test]
fn all_three_dither_modes_are_deterministic_and_distinct_on_gradients() {
    let width = 64u32;
    let height = 32u32;

    // 1. Pure black and pure white must remain solid under all three modes.
    let black = GrayImage::new("black", 16, 16, vec![0; 256]).expect("valid black");
    let white = GrayImage::new("white", 16, 16, vec![255; 256]).expect("valid white");
    for mode in [
        DitherMode::Threshold,
        DitherMode::Atkinson,
        DitherMode::FloydSteinberg,
    ] {
        let bmp_b = dither_grayscale(&black, mode).expect("dither black");
        assert_eq!(bmp_b.black_dot_count(), 256);
        let bmp_w = dither_grayscale(&white, mode).expect("dither white");
        assert_eq!(bmp_w.black_dot_count(), 0);
    }

    // 2. Uniform mid-gray (128): Threshold yields 0 black dots, error diffusion yields ~50%.
    let mid = GrayImage::new("mid", width, height, vec![128; (width * height) as usize])
        .expect("valid mid-gray");
    let thresh_mid = dither_grayscale(&mid, DitherMode::Threshold).expect("threshold");
    let atkinson_mid = dither_grayscale(&mid, DitherMode::Atkinson).expect("atkinson");
    let fs_mid = dither_grayscale(&mid, DitherMode::FloydSteinberg).expect("floyd-steinberg");
    assert_eq!(thresh_mid.black_dot_count(), 0);
    let total = u64::from(width) * u64::from(height);
    assert!(
        atkinson_mid.black_dot_count() > total / 3
            && atkinson_mid.black_dot_count() < total * 2 / 3,
        "Atkinson mid-gray dot count {} out of expected halftone band",
        atkinson_mid.black_dot_count()
    );
    assert!(
        fs_mid.black_dot_count() > total / 3 && fs_mid.black_dot_count() < total * 2 / 3,
        "Floyd-Steinberg mid-gray dot count {} out of expected halftone band",
        fs_mid.black_dot_count()
    );
    assert_ne!(atkinson_mid, fs_mid);

    // 3. Horizontal gradient 0..=255: deterministic & pairwise distinct across all 3 modes.
    let mut grad_pixels = Vec::with_capacity((width * height) as usize);
    for _y in 0..height {
        for x in 0..width {
            let luma = u8::try_from((x * 255) / (width - 1)).expect("0..=255");
            grad_pixels.push(luma);
        }
    }
    let gradient = GrayImage::new("grad", width, height, grad_pixels).expect("valid gradient");
    let t1 = dither_grayscale(&gradient, DitherMode::Threshold).expect("threshold");
    let t2 = dither_grayscale(&gradient, DitherMode::Threshold).expect("threshold repeat");
    let a1 = dither_grayscale(&gradient, DitherMode::Atkinson).expect("atkinson");
    let a2 = dither_grayscale(&gradient, DitherMode::Atkinson).expect("atkinson repeat");
    let f1 = dither_grayscale(&gradient, DitherMode::FloydSteinberg).expect("fs");
    let f2 = dither_grayscale(&gradient, DitherMode::FloydSteinberg).expect("fs repeat");

    assert_eq!(t1, t2);
    assert_eq!(a1, a2);
    assert_eq!(f1, f2);
    assert_ne!(t1, a1);
    assert_ne!(t1, f1);
    assert_ne!(a1, f1);
}

#[test]
fn quantize_asset_to_bitmap_honors_all_four_orthogonal_rotations() {
    // Asymmetric 4x2 grayscale asset so every 90-degree rotation is distinct.
    let asset = ResolvedAsset::Grayscale {
        width: 4,
        height: 2,
        pixels: vec![
            0, 0, 255, 255, // top row: left half black
            0, 255, 255, 255, // bottom row: only leftmost pixel black
        ],
    };

    let base = quantize_asset_to_bitmap(
        "asym",
        &asset,
        8,
        4,
        DitherMode::Threshold,
        Orientation::Deg0,
    )
    .expect("deg0 quantize");
    assert_eq!(base.width_dots(), 8);
    assert_eq!(base.height_dots(), 4);

    for orient in [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ] {
        let rotated = quantize_asset_to_bitmap("asym", &asset, 8, 4, DitherMode::Threshold, orient)
            .expect("rotated quantize");
        assert_eq!(
            rotated,
            base.rotated(orient),
            "quantized asset rotation {orient:?} must match rotated Deg0 bitmap"
        );
    }
}

#[test]
fn builtin_b3_swiss_stencil_renders_crisply_at_203_300_and_600_dpi() {
    assert_eq!(BUILTIN_B3_STENCIL_URI, "builtin://zetik-b3-stencil");

    for profile in [
        ThermalHeadProfile::Dpi203,
        ThermalHeadProfile::Dpi300,
        ThermalHeadProfile::Dpi600,
    ] {
        let resolver = BuiltinAssetResolver::new(profile);
        let asset = resolver
            .resolve(BUILTIN_B3_STENCIL_URI)
            .expect("resolve succeeds")
            .expect("built-in stencil exists");
        let direct = render_b3_stencil_for_profile(profile).expect("direct render succeeds");
        assert_eq!(asset, ResolvedAsset::Bitmap1Bit(direct.clone()));

        // Deterministic repeat.
        assert_eq!(
            direct,
            render_b3_stencil(direct.width_dots(), direct.height_dots()).expect("repeat render")
        );

        // Balanced monochrome ink coverage (neither blank nor solid black).
        let total = u64::from(direct.width_dots()) * u64::from(direct.height_dots());
        let ink = direct.black_dot_count();
        assert!(
            ink > total / 10 && ink < (total * 7) / 10,
            "B3 stencil ink coverage {ink}/{total} at {profile:?} out of expected range"
        );

        // Unknown URIs must return None.
        assert_eq!(
            resolver
                .resolve("builtin://nonexistent")
                .expect("unknown lookup ok"),
            None
        );
    }
}

fn graphic_doc(
    asset_ref: &str,
    dither_mode: DitherMode,
    layer_rotation: Orientation,
    canvas_orientation: Orientation,
) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_str("0194f1a2-7b3c-7def-8012-3456789abc27").expect("valid UUIDv7"),
        canvas: Canvas {
            width_um: 40_000,  // 40 mm -> 320 dots @ 203 dpi
            height_um: 30_000, // 30 mm -> 240 dots @ 203 dpi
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
        layers: vec![Layer::MonochromeGraphic(MonochromeGraphicLayer {
            layer_id: "hero_graphic".to_owned(),
            x_um: 4_000,
            y_um: 3_000,
            width_um: 20_000,
            height_um: 16_000,
            asset_ref: asset_ref.to_owned(),
            dither_mode,
            rotation: layer_rotation,
            ink_channel: zetik_ir::InkChannel::Black,
        })],
    }
}

#[test]
fn prepare_label_rejects_missing_asset_and_invalid_graphic_geometry() {
    let doc = graphic_doc(
        "assets/does-not-exist.png",
        DitherMode::FloydSteinberg,
        Orientation::Deg0,
        Orientation::Deg0,
    );
    let err = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect_err("missing asset must error");
    assert!(matches!(
        err,
        RenderError::AssetResolution { ref asset_ref, .. } if asset_ref == "assets/does-not-exist.png"
    ));

    let mut zero_dim = doc;
    if let Layer::MonochromeGraphic(ref mut g) = zero_dim.layers[0] {
        g.width_um = 0;
    }
    let err = prepare_label(
        &zero_dim,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect_err("zero width must error");
    assert!(matches!(err, RenderError::InvalidGeometry { .. }));
}

#[test]
fn prepare_label_and_rasterize_handle_png_dithering_and_rotations_across_dpis() {
    // 16x8 horizontal RGB gradient PNG.
    let mut rgb = Vec::with_capacity(16 * 8 * 3);
    for _y in 0..8 {
        for x in 0..16 {
            let v = u8::try_from((x * 255) / 15).expect("0..=255");
            rgb.extend_from_slice(&[v, v, v]);
        }
    }
    let png_bytes = encode_png(16, 8, png::ColorType::Rgb, png::BitDepth::Eight, &rgb);
    let mut store = BTreeMap::new();
    store.insert("grad.png".to_owned(), ResolvedAsset::Png(png_bytes));

    let ctx = EvalContext::new();

    for profile in [
        ThermalHeadProfile::Dpi203,
        ThermalHeadProfile::Dpi300,
        ThermalHeadProfile::Dpi600,
    ] {
        let mut mode_bitmaps = Vec::new();
        for mode in [
            DitherMode::Threshold,
            DitherMode::Atkinson,
            DitherMode::FloydSteinberg,
        ] {
            let doc = graphic_doc("grad.png", mode, Orientation::Deg0, Orientation::Deg0);
            let pages = prepare_label(&doc, &ctx, profile, &store).expect("prepare succeeds");
            assert_eq!(pages.len(), 1);
            let label = &pages[0];
            assert_eq!(label.overlays.len(), 1);
            assert_eq!(label.overlays[0].kind, OverlayKind::Graphic);
            assert_eq!(label.overlays[0].label.as_deref(), Some("grad.png"));
            assert!(matches!(
                label.layers[0],
                QuantizedLayer::MonochromeGraphic(_)
            ));

            let bmp = rasterize(label).expect("rasterize succeeds");
            assert!(bmp.black_dot_count() > 0);
            mode_bitmaps.push(bmp);
        }
        // All 3 dither modes must produce distinct bitmaps on the gradient.
        assert_ne!(mode_bitmaps[0], mode_bitmaps[1]);
        assert_ne!(mode_bitmaps[0], mode_bitmaps[2]);
        assert_ne!(mode_bitmaps[1], mode_bitmaps[2]);
    }

    // Verify all 4 layer rotations x all 4 canvas orientations match rotated Deg0 bitmap.
    for layer_rot in [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ] {
        let base_doc = graphic_doc(
            "grad.png",
            DitherMode::Atkinson,
            layer_rot,
            Orientation::Deg0,
        );
        let base_pages =
            prepare_label(&base_doc, &ctx, ThermalHeadProfile::Dpi203, &store).expect("base");
        let base_bmp = rasterize(&base_pages[0]).expect("base rasterize");

        for canvas_orient in [
            Orientation::Deg0,
            Orientation::Deg90,
            Orientation::Deg180,
            Orientation::Deg270,
        ] {
            let doc = graphic_doc("grad.png", DitherMode::Atkinson, layer_rot, canvas_orient);
            let pages = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &store)
                .expect("oriented prepare");
            let bmp = rasterize(&pages[0]).expect("oriented rasterize");
            assert_eq!(
                bmp,
                base_bmp.rotated(canvas_orient),
                "divergence for layer_rot={layer_rot:?}, canvas_orient={canvas_orient:?}"
            );
        }
    }
}

#[test]
fn prepare_label_renders_builtin_b3_stencil_with_empty_resolver_across_dpis() {
    let ctx = EvalContext::new();
    let doc = graphic_doc(
        BUILTIN_B3_STENCIL_URI,
        DitherMode::Threshold,
        Orientation::Deg0,
        Orientation::Deg0,
    );

    for profile in [
        ThermalHeadProfile::Dpi203,
        ThermalHeadProfile::Dpi300,
        ThermalHeadProfile::Dpi600,
    ] {
        let pages = prepare_label(&doc, &ctx, profile, &EmptyAssetResolver)
            .expect("built-in stencil resolves with EmptyAssetResolver");
        let label = &pages[0];
        let bmp = rasterize(label).expect("rasterize stencil label");
        assert!(bmp.black_dot_count() > 0);
        // Repeat call must be bit-identical.
        let pages2 = prepare_label(&doc, &ctx, profile, &EmptyAssetResolver).expect("repeat");
        let bmp2 = rasterize(&pages2[0]).expect("repeat rasterize");
        assert_eq!(bmp, bmp2);
    }
}
