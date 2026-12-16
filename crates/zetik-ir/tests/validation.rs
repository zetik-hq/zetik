//! Integration tests for exhaustive geometric and EU INCO regulatory validation.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use zetik_ir::{
    AllergenEmphasis, Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology,
    Canvas, DitherMode, DocumentId, DynamicTableLayer, FragmentDocument, FragmentInclusion,
    FragmentRef, INCO_SMALL_PACKAGE_MAX_AREA_UM2, INCO_SMALL_PACKAGE_MIN_FONT_UM,
    INCO_STANDARD_MIN_FONT_UM, IncoFormatterConfig, InkChannel, IrVersion, LabelDocument, Layer,
    LineLayer, MediaType, MonochromeGraphicLayer, Orientation, RichTextLayer, ShapeBoxLayer,
    TableColumn, TextAlign, ValidationCode, ValidationDiagnostic, ValidationProfile,
    ValidationReport, ValidationSeverity,
};

const fn assert_send_sync<T: Send + Sync>() {}

const _: () = {
    assert_send_sync::<ValidationProfile>();
    assert_send_sync::<ValidationSeverity>();
    assert_send_sync::<ValidationCode>();
    assert_send_sync::<ValidationDiagnostic>();
    assert_send_sync::<ValidationReport>();
};

const SAMPLE_UUID: &str = "0194f1a2-7b3c-7def-8012-3456789abcde";

#[expect(clippy::expect_used, reason = "test fixture uses static valid UUID")]
fn base_document(width_um: i64, height_um: i64, orientation: Orientation) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: SAMPLE_UUID.parse::<DocumentId>().expect("valid UUID"),
        canvas: Canvas {
            width_um,
            height_um,
            corner_radius_um: 2_000,
            gap_um: 3_000,
            media_type: MediaType::ThermalTransfer,
            orientation,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: Vec::new(),
    }
}

fn sample_text_layer(layer_id: &str, x_um: i64, y_um: i64, width_um: i64, height_um: i64) -> Layer {
    Layer::RichText(RichTextLayer {
        layer_id: layer_id.to_owned(),
        x_um,
        y_um,
        width_um,
        height_um,
        font_family: "Liberation Sans".to_owned(),
        font_size_um: 2_000,
        auto_shrink_min_um: None,
        text_expr: "product_name".to_owned(),
        align: TextAlign::Left,
        inco_formatter: None,
        rotation: Orientation::Deg0,
        reverse: false,
        ink_channel: InkChannel::Black,
    })
}

#[test]
fn valid_document_produces_clean_report() {
    let mut doc = base_document(100_000, 150_000, Orientation::Deg0);
    doc.layers
        .push(sample_text_layer("title", 5_000, 5_000, 90_000, 20_000));

    let report = doc.validate(ValidationProfile::Standard);

    assert!(report.is_valid());
    assert!(!report.has_errors());
    assert!(!report.has_warnings());
    assert_eq!(report.error_count(), 0);
    assert_eq!(report.warning_count(), 0);
    assert_eq!(report.diagnostics, Vec::new());
    assert_eq!(report.profile, ValidationProfile::Standard);
}

#[test]
fn non_positive_canvas_and_duplicate_layer_ids_are_reported() {
    let mut doc = base_document(0, -10_000, Orientation::Deg0);
    doc.layers
        .push(sample_text_layer("dup", 0, 0, 10_000, 10_000));
    doc.layers.push(sample_text_layer("dup", 0, 0, 10_000, 0));

    let report = doc.validate(ValidationProfile::Standard);

    assert!(!report.is_valid());
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::NonPositiveDimension && d.path == "canvas.width_um"
    }));
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::NonPositiveDimension && d.path == "canvas.height_um"
    }));
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::DuplicateLayerId
            && d.layer_id.as_deref() == Some("dup")
            && d.path == "layers.dup"
    }));
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::NonPositiveDimension
            && d.layer_id.as_deref() == Some("dup")
            && d.path == "layers.dup.height_um"
    }));
}

#[test]
fn single_pass_collects_multiple_layer_errors_and_warnings() {
    let mut doc = build_multi_violation_document();
    doc.canvas.corner_radius_um = -500;
    doc.canvas.gap_um = -100;

    let report = doc.validate(ValidationProfile::Standard);

    assert!(!report.is_valid());
    assert!(report.has_warnings());

    assert!(report.errors().any(|d| {
        d.code == ValidationCode::NegativeDimension && d.path == "canvas.corner_radius_um"
    }));
    assert!(
        report
            .errors()
            .any(|d| d.code == ValidationCode::NegativeDimension && d.path == "canvas.gap_um")
    );
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::OutOfBounds && d.layer_id.as_deref() == Some("overflow_text")
    }));
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::NonPositiveDimension
            && d.layer_id.as_deref() == Some("bad_line")
            && d.path == "layers.bad_line.stroke_um"
    }));
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::OutOfBounds && d.layer_id.as_deref() == Some("bad_line")
    }));
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::OutOfBounds && d.layer_id.as_deref() == Some("logo_overflow")
    }));
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::OutOfBounds
            && d.layer_id.as_deref() == Some("manifest")
            && d.path == "layers.manifest.columns"
    }));

    assert!(
        report
            .warnings()
            .any(|d| d.code == ValidationCode::UnresolvedFragments && d.path == "fragments")
    );
    assert!(report.warnings().any(|d| {
        d.code == ValidationCode::InvisibleShapeBox && d.layer_id.as_deref() == Some("ghost_box")
    }));
}

#[expect(
    clippy::expect_used,
    reason = "test fixture uses static valid fragment ref"
)]
fn build_multi_violation_document() -> LabelDocument {
    let mut doc = base_document(100_000, 150_000, Orientation::Deg0);
    doc.fragments.push(FragmentInclusion {
        fragment: format!("{SAMPLE_UUID}@{}", "a".repeat(128))
            .parse::<FragmentRef>()
            .expect("valid fragment ref"),
        alias: "header".to_owned(),
        x_um: 0,
        y_um: 0,
        bindings: BTreeMap::new(),
    });
    doc.layers.push(sample_text_layer(
        "overflow_text",
        90_000,
        10_000,
        20_000,
        10_000,
    ));
    doc.layers.push(Layer::ShapeBox(ShapeBoxLayer {
        layer_id: "ghost_box".to_owned(),
        x_um: 1_000,
        y_um: 1_000,
        width_um: 10_000,
        height_um: 10_000,
        stroke_um: 0,
        corner_radius_um: 0,
        filled: false,
        ink_channel: InkChannel::Black,
    }));
    doc.layers.push(Layer::Line(LineLayer {
        layer_id: "bad_line".to_owned(),
        x1_um: -1,
        y1_um: 5_000,
        x2_um: 50_000,
        y2_um: 5_000,
        stroke_um: 0,
        ink_channel: InkChannel::Black,
    }));
    doc.layers
        .push(Layer::MonochromeGraphic(MonochromeGraphicLayer {
            layer_id: "logo_overflow".to_owned(),
            x_um: 10_000,
            y_um: 140_000,
            width_um: 20_000,
            height_um: 15_000,
            asset_ref: "sha512:abc".to_owned(),
            dither_mode: DitherMode::Threshold,
            rotation: Orientation::Deg0,
            ink_channel: InkChannel::Black,
        }));
    doc.layers.push(Layer::DynamicTable(DynamicTableLayer {
        layer_id: "manifest".to_owned(),
        x_um: 5_000,
        y_um: 20_000,
        width_um: 50_000,
        height_um: 40_000,
        source_var: "rows".to_owned(),
        row_height_um: 5_000,
        header_height_um: 6_000,
        stroke_um: 200,
        columns: vec![
            TableColumn {
                header: "SKU".to_owned(),
                field: "sku".to_owned(),
                width_um: 30_000,
                align: TextAlign::Left,
            },
            TableColumn {
                header: "Qty".to_owned(),
                field: "qty".to_owned(),
                width_um: 25_000,
                align: TextAlign::Right,
            },
        ],
    }));
    doc
}

#[test]
fn warnings_alone_do_not_invalidate_report() {
    let mut doc = base_document(100_000, 150_000, Orientation::Deg0);
    doc.layers.push(Layer::ShapeBox(ShapeBoxLayer {
        layer_id: "ghost_box".to_owned(),
        x_um: 1_000,
        y_um: 1_000,
        width_um: 10_000,
        height_um: 10_000,
        stroke_um: 0,
        corner_radius_um: 0,
        filled: false,
        ink_channel: InkChannel::Black,
    }));

    let report = doc.validate(ValidationProfile::Standard);

    assert!(report.is_valid());
    assert_eq!(report.error_count(), 0);
    assert_eq!(report.warning_count(), 1);
    assert!(report.has_warnings());
}

#[test]
fn canvas_orientations_0_90_180_270_control_containment_bounds() {
    // Physical stock: 100_000 x 150_000 µm.
    // Landscape banner: 120_000 x 40_000 µm -> overflows 0/180, fits 90/270.
    for orientation in [Orientation::Deg0, Orientation::Deg180] {
        let mut doc = base_document(100_000, 150_000, orientation);
        doc.layers
            .push(sample_text_layer("banner", 0, 0, 120_000, 40_000));
        let report = doc.validate(ValidationProfile::Standard);
        assert!(!report.is_valid(), "expected overflow at {orientation:?}");
        assert!(report.errors().any(|d| {
            d.code == ValidationCode::OutOfBounds && d.layer_id.as_deref() == Some("banner")
        }));
    }

    for orientation in [Orientation::Deg90, Orientation::Deg270] {
        let mut doc = base_document(100_000, 150_000, orientation);
        doc.layers
            .push(sample_text_layer("banner", 0, 0, 120_000, 40_000));
        let report = doc.validate(ValidationProfile::Standard);
        assert!(
            report.is_valid(),
            "expected banner to fit at {orientation:?}"
        );

        // Portrait column 40_000 x 120_000 overflows rotated height (100_000)
        doc.layers
            .push(sample_text_layer("tall_col", 0, 0, 40_000, 120_000));
        let overflow_report = doc.validate(ValidationProfile::Standard);
        assert!(!overflow_report.is_valid());
        assert!(overflow_report.errors().any(|d| {
            d.code == ValidationCode::OutOfBounds && d.layer_id.as_deref() == Some("tall_col")
        }));
    }
}

#[test]
fn layer_rotation_and_i64_overflow_are_checked() {
    let mut doc = base_document(100_000, 50_000, Orientation::Deg0);

    // 80_000 x 20_000 rotated 90 degrees becomes 20_000 x 80_000 -> exceeds 50_000 height
    let Layer::RichText(mut rotated) = sample_text_layer("rot_text", 0, 0, 80_000, 20_000) else {
        unreachable!()
    };
    rotated.rotation = Orientation::Deg90;
    doc.layers.push(Layer::RichText(rotated));

    // i64::MAX + width overflows without panicking
    doc.layers.push(sample_text_layer(
        "huge_coord",
        i64::MAX - 10,
        0,
        100,
        1_000,
    ));

    let report = doc.validate(ValidationProfile::Standard);
    assert!(!report.is_valid());
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::OutOfBounds && d.layer_id.as_deref() == Some("rot_text")
    }));
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::CoordinateOverflow && d.layer_id.as_deref() == Some("huge_coord")
    }));
}

#[test]
fn validate_with_fragments_detects_overflow_on_resolved_fragment_layers() {
    let fragment = FragmentDocument {
        ir_version: IrVersion::V1_0,
        id: "0194f1a2-7b3c-7def-8012-3456789abc01"
            .parse::<DocumentId>()
            .expect("valid fragment UUID"),
        width_um: 40_000,
        height_um: 20_000,
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        layers: vec![sample_text_layer(
            "legal_line",
            5_000,
            5_000,
            30_000,
            10_000,
        )],
    };
    let commit = fragment.commit_id().expect("fragment commit_id");
    let frag_ref = FragmentRef::new(fragment.id.to_string(), commit).expect("valid fragment ref");

    let mut store = BTreeMap::new();
    store.insert(frag_ref.clone(), fragment);

    // Canvas is 100_000 x 150_000; fragment placed at x=75_000 puts layer at x=80_000..110_000 (overflows!)
    let mut doc = base_document(100_000, 150_000, Orientation::Deg0);
    doc.fragments.push(FragmentInclusion {
        fragment: frag_ref,
        alias: "eu_footer".to_owned(),
        x_um: 75_000,
        y_um: 10_000,
        bindings: BTreeMap::new(),
    });

    let report = doc
        .validate_with_fragments(&store, ValidationProfile::Standard)
        .expect("fragment resolution succeeds");

    assert!(!report.is_valid());
    assert_eq!(report.warning_count(), 0);
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::OutOfBounds
            && d.layer_id.as_deref() == Some("eu_footer/legal_line")
            && d.path == "layers.eu_footer/legal_line"
    }));
}

#[test]
fn barcode_1d_enforces_normative_module_and_quiet_zone_floors() {
    // Independent normative floors per GS1 General Specifications / ISO/IEC:
    // (symbology, min_target_module_um, min_quiet_zone_modules)
    let cases = [
        (Barcode1dSymbology::Gs1128, 250_i64, 10_u32),
        (Barcode1dSymbology::Itf14, 495_i64, 10_u32),
        (Barcode1dSymbology::Ean13, 249_i64, 12_u32),
        (Barcode1dSymbology::Code128Raw, 190_i64, 10_u32),
        (Barcode1dSymbology::Code128B, 190_i64, 10_u32),
    ];

    for (symbology, min_module, min_quiet) in cases {
        // Exact minimum passes
        let mut ok_doc = base_document(100_000, 150_000, Orientation::Deg0);
        ok_doc.layers.push(Layer::Barcode1d(Barcode1dLayer {
            layer_id: "bc1d".to_owned(),
            x_um: 5_000,
            y_um: 5_000,
            width_um: 80_000,
            height_um: 25_000,
            symbology,
            target_module_um: min_module,
            quiet_zone_modules: min_quiet,
            show_human_readable: true,
            data_expr: Some("gtin".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }));
        let ok_report = ok_doc.validate(ValidationProfile::Standard);
        assert!(
            ok_report.is_valid(),
            "expected {symbology:?} at ({min_module} µm, {min_quiet}X) to pass: {:?}",
            ok_report.diagnostics
        );

        // One below minimum on both module and quiet zone fails with both diagnostics
        let mut bad_doc = base_document(100_000, 150_000, Orientation::Deg0);
        bad_doc.layers.push(Layer::Barcode1d(Barcode1dLayer {
            layer_id: "bc1d_bad".to_owned(),
            x_um: 5_000,
            y_um: 5_000,
            width_um: 80_000,
            height_um: 25_000,
            symbology,
            target_module_um: min_module - 1,
            quiet_zone_modules: min_quiet - 1,
            show_human_readable: true,
            data_expr: Some("gtin".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }));
        let bad_report = bad_doc.validate(ValidationProfile::Standard);
        assert!(!bad_report.is_valid());
        assert!(bad_report.errors().any(|d| {
            d.code == ValidationCode::BarcodeModuleTooSmall
                && d.layer_id.as_deref() == Some("bc1d_bad")
                && d.path == "layers.bc1d_bad.target_module_um"
        }));
        assert!(bad_report.errors().any(|d| {
            d.code == ValidationCode::BarcodeQuietZoneTooSmall
                && d.layer_id.as_deref() == Some("bc1d_bad")
                && d.path == "layers.bc1d_bad.quiet_zone_modules"
        }));
    }
}

#[test]
fn barcode_2d_enforces_normative_module_and_quiet_zone_floors() {
    // Independent normative floors per GS1 General Specifications / ISO/IEC 16022 & 18004:
    let cases = [
        (Barcode2dSymbology::Gs1DataMatrix, 255_i64, 1_u32),
        (Barcode2dSymbology::Gs1DigitalLinkQr, 375_i64, 4_u32),
        (Barcode2dSymbology::QrRaw, 250_i64, 4_u32),
        (Barcode2dSymbology::DataMatrixRaw, 250_i64, 1_u32),
    ];

    for (symbology, min_module, min_quiet) in cases {
        let mut ok_doc = base_document(100_000, 150_000, Orientation::Deg0);
        ok_doc.layers.push(Layer::Barcode2d(Barcode2dLayer {
            layer_id: "bc2d".to_owned(),
            x_um: 5_000,
            y_um: 5_000,
            width_um: 30_000,
            height_um: 30_000,
            symbology,
            target_module_um: min_module,
            quiet_zone_modules: min_quiet,
            digital_link_domain: None,
            data_expr: Some("payload".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }));
        let ok_report = ok_doc.validate(ValidationProfile::Standard);
        assert!(
            ok_report.is_valid(),
            "expected {symbology:?} at ({min_module} µm, {min_quiet}X) to pass: {:?}",
            ok_report.diagnostics
        );

        let mut bad_doc = base_document(100_000, 150_000, Orientation::Deg0);
        bad_doc.layers.push(Layer::Barcode2d(Barcode2dLayer {
            layer_id: "bc2d_bad".to_owned(),
            x_um: 5_000,
            y_um: 5_000,
            width_um: 30_000,
            height_um: 30_000,
            symbology,
            target_module_um: min_module - 1,
            quiet_zone_modules: min_quiet - 1,
            digital_link_domain: None,
            data_expr: Some("payload".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }));
        let bad_report = bad_doc.validate(ValidationProfile::Standard);
        assert!(!bad_report.is_valid());
        assert!(bad_report.errors().any(|d| {
            d.code == ValidationCode::BarcodeModuleTooSmall
                && d.layer_id.as_deref() == Some("bc2d_bad")
                && d.path == "layers.bc2d_bad.target_module_um"
        }));
        assert!(bad_report.errors().any(|d| {
            d.code == ValidationCode::BarcodeQuietZoneTooSmall
                && d.layer_id.as_deref() == Some("bc2d_bad")
                && d.path == "layers.bc2d_bad.quiet_zone_modules"
        }));
    }
}

fn inco_text_layer(layer_id: &str, font_size_um: i64, auto_shrink_min_um: Option<i64>) -> Layer {
    Layer::RichText(RichTextLayer {
        layer_id: layer_id.to_owned(),
        x_um: 2_000,
        y_um: 2_000,
        width_um: 40_000,
        height_um: 20_000,
        font_family: "Liberation Sans".to_owned(),
        font_size_um,
        auto_shrink_min_um,
        text_expr: "ingredients".to_owned(),
        align: TextAlign::Left,
        inco_formatter: Some(IncoFormatterConfig {
            language: "fr".to_owned(),
            emphasis: AllergenEmphasis::Bold,
        }),
        rotation: Orientation::Deg0,
        reverse: false,
        ink_channel: InkChannel::Black,
    })
}

#[test]
fn eu_inco_standard_profile_blocks_below_1200_um_on_font_size_and_auto_shrink() {
    assert_eq!(INCO_STANDARD_MIN_FONT_UM, 1_200);
    assert_eq!(INCO_SMALL_PACKAGE_MIN_FONT_UM, 900);
    assert_eq!(INCO_SMALL_PACKAGE_MAX_AREA_UM2, 8_000_000_000);

    // Exact 1200 µm nominal and 1200 µm auto_shrink passes
    let mut ok_doc = base_document(100_000, 150_000, Orientation::Deg0);
    ok_doc
        .layers
        .push(inco_text_layer("ingredients", 1_200, Some(1_200)));
    // Non-INCO text below 1200 µm is permitted
    ok_doc.layers.push(Layer::RichText(RichTextLayer {
        layer_id: "internal_code".to_owned(),
        x_um: 2_000,
        y_um: 30_000,
        width_um: 30_000,
        height_um: 10_000,
        font_family: "Liberation Sans".to_owned(),
        font_size_um: 800,
        auto_shrink_min_um: Some(600),
        text_expr: "lot".to_owned(),
        align: TextAlign::Left,
        inco_formatter: None,
        rotation: Orientation::Deg0,
        reverse: false,
        ink_channel: InkChannel::Black,
    }));
    assert!(ok_doc.validate(ValidationProfile::Standard).is_valid());

    // 1199 µm nominal fails; 1400 µm nominal with 1199 µm auto_shrink fails
    let mut bad_doc = base_document(100_000, 150_000, Orientation::Deg0);
    bad_doc
        .layers
        .push(inco_text_layer("ing_nominal", 1_199, None));
    bad_doc
        .layers
        .push(inco_text_layer("ing_shrink", 1_400, Some(1_199)));
    // Also check auto_shrink_min_um > font_size_um
    bad_doc
        .layers
        .push(inco_text_layer("ing_inverted", 1_200, Some(1_500)));

    let report = bad_doc.validate(ValidationProfile::Standard);
    assert!(!report.is_valid());
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::IncoFontSizeBelowMinimum
            && d.layer_id.as_deref() == Some("ing_nominal")
            && d.path == "layers.ing_nominal.font_size_um"
    }));
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::IncoAutoShrinkBelowMinimum
            && d.layer_id.as_deref() == Some("ing_shrink")
            && d.path == "layers.ing_shrink.auto_shrink_min_um"
    }));
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::InvalidAutoShrinkRange
            && d.layer_id.as_deref() == Some("ing_inverted")
            && d.path == "layers.ing_inverted.auto_shrink_min_um"
    }));
}

#[test]
fn small_package_inco_900_um_accepts_strictly_under_80_cm2_and_rejects_at_or_above() {
    // 80_000 x 99_999 µm = 7_999_920_000 µm² < 8_000_000_000 µm² (80 cm²) -> eligible!
    let mut small_ok = base_document(80_000, 99_999, Orientation::Deg0);
    small_ok
        .layers
        .push(inco_text_layer("ingredients", 900, Some(900)));
    let ok_report = small_ok.validate(ValidationProfile::SmallPackageInco900Um);
    assert!(
        ok_report.is_valid(),
        "expected < 80 cm² with 900 µm to pass: {:?}",
        ok_report.diagnostics
    );

    // Same < 80 cm² canvas with 899 µm must still be blocked
    let mut small_too_tiny = base_document(80_000, 99_999, Orientation::Deg0);
    small_too_tiny
        .layers
        .push(inco_text_layer("ingredients", 899, Some(899)));
    let tiny_report = small_too_tiny.validate(ValidationProfile::SmallPackageInco900Um);
    assert!(!tiny_report.is_valid());
    assert!(tiny_report.errors().any(|d| {
        d.code == ValidationCode::IncoFontSizeBelowMinimum
            && d.layer_id.as_deref() == Some("ingredients")
    }));
    assert!(tiny_report.errors().any(|d| {
        d.code == ValidationCode::IncoAutoShrinkBelowMinimum
            && d.layer_id.as_deref() == Some("ingredients")
    }));

    // Exact boundary: 80_000 x 100_000 µm = 8_000_000_000 µm² == 80 cm² -> REJECTED!
    let mut exact_80 = base_document(80_000, 100_000, Orientation::Deg0);
    exact_80
        .layers
        .push(inco_text_layer("ingredients", 900, None));
    let exact_report = exact_80.validate(ValidationProfile::SmallPackageInco900Um);
    assert!(!exact_report.is_valid());
    assert!(exact_report.errors().any(|d| {
        d.code == ValidationCode::SmallPackageProfileIneligible && d.path == "canvas"
    }));
    assert!(exact_report.errors().any(|d| {
        d.code == ValidationCode::IncoFontSizeBelowMinimum
            && d.layer_id.as_deref() == Some("ingredients")
    }));

    // Strictly above 80 cm² (100_000 x 150_000 = 150 cm²) -> REJECTED even if font is 1200 µm
    let mut large_doc = base_document(100_000, 150_000, Orientation::Deg0);
    large_doc
        .layers
        .push(inco_text_layer("ingredients", 1_200, None));
    let large_report = large_doc.validate(ValidationProfile::SmallPackageInco900Um);
    assert!(!large_report.is_valid());
    assert!(large_report.errors().any(|d| {
        d.code == ValidationCode::SmallPackageProfileIneligible && d.path == "canvas"
    }));
}

#[test]
fn validate_with_fragments_reports_inco_and_barcode_errors_on_resolved_layers() {
    let fragment = FragmentDocument {
        ir_version: IrVersion::V1_0,
        id: "0194f1a2-7b3c-7def-8012-3456789abc02"
            .parse::<DocumentId>()
            .expect("valid fragment UUID"),
        width_um: 50_000,
        height_um: 30_000,
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        layers: vec![inco_text_layer("allergens", 1_000, Some(950))],
    };
    let commit = fragment.commit_id().expect("fragment commit_id");
    let frag_ref = FragmentRef::new(fragment.id.to_string(), commit).expect("valid fragment ref");

    let mut store = BTreeMap::new();
    store.insert(frag_ref.clone(), fragment);

    let mut doc = base_document(100_000, 150_000, Orientation::Deg0);
    doc.fragments.push(FragmentInclusion {
        fragment: frag_ref,
        alias: "eu_cartridge".to_owned(),
        x_um: 5_000,
        y_um: 5_000,
        bindings: BTreeMap::new(),
    });

    let report = doc
        .validate_with_fragments(&store, ValidationProfile::Standard)
        .expect("fragment resolution succeeds");
    assert!(!report.is_valid());
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::IncoFontSizeBelowMinimum
            && d.layer_id.as_deref() == Some("eu_cartridge/allergens")
    }));
    assert!(report.errors().any(|d| {
        d.code == ValidationCode::IncoAutoShrinkBelowMinimum
            && d.layer_id.as_deref() == Some("eu_cartridge/allergens")
    }));
}
