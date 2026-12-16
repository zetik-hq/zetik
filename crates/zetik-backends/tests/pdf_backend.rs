//! Integration tests for the vector `PDF/A-2b` (ISO 19005-2) backend.

#![expect(
    clippy::too_many_lines,
    reason = "integration tests construct representative multi-layer LabelDocuments inline"
)]

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use miniz_oxide::inflate::decompress_to_vec_zlib;
use zetik_backends::{BackendTarget, PrintJobConfig, SheetLayout, compile};
use zetik_expr::EvalContext;
use zetik_ir::{
    AllergenEmphasis, Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology,
    Canvas, DitherMode, DocumentId, DynamicTableLayer, Gs1Element, IncoFormatterConfig, InkChannel,
    IrVersion, LabelDocument, Layer, LineLayer, MediaType, MonochromeGraphicLayer, Orientation,
    RichTextLayer, ShapeBoxLayer, TableColumn, TextAlign,
};
use zetik_render::{
    BUILTIN_B3_STENCIL_URI, BuiltinAssetResolver, EmptyAssetResolver, ThermalHeadProfile,
    prepare_label,
};

fn empty_document(width_um: i64, height_um: i64, orientation: Orientation) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::default(),
        id: DocumentId::from_bytes([7u8; 16]),
        canvas: Canvas {
            width_um,
            height_um,
            corner_radius_um: 0,
            gap_um: 3_000,
            media_type: MediaType::DirectThermal,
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

#[test]
fn compile_pdf_a2b_single_label_emits_iso_19005_2_structure_and_exact_mediabox() {
    let doc = empty_document(100_000, 50_000, Orientation::Deg0);
    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let pdf = compile(&labels, BackendTarget::PdfA2b, &PrintJobConfig::default())
        .expect("compile PDF/A-2b");
    let pdf_again = compile(&labels, BackendTarget::PdfA2b, &PrintJobConfig::default())
        .expect("compile PDF/A-2b deterministically");
    assert_eq!(pdf, pdf_again, "PDF/A-2b output must be byte-deterministic");

    assert!(
        pdf.starts_with(b"%PDF-1.7\n%"),
        "PDF/A-2b must start with %PDF-1.7 and binary comment"
    );
    // ISO 19005-2 requires at least 4 binary bytes >= 0x80 on the second line.
    assert!(
        pdf[10..14].iter().all(|&b| b >= 0x80),
        "binary marker line must contain 4 bytes >= 0x80"
    );
    assert!(
        pdf.ends_with(b"%%EOF\n") || pdf.ends_with(b"%%EOF"),
        "PDF must terminate with %%EOF"
    );

    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/Type /Catalog"), "missing Catalog");
    assert!(text.contains("/Type /Pages"), "missing Pages tree");
    assert!(text.contains("/Count 1"), "expected single page");
    assert!(text.contains("/OutputIntents"), "missing OutputIntents");
    assert!(
        text.contains("/GTS_PDFA1"),
        "missing PDF/A OutputIntent subtype"
    );
    assert!(
        text.contains("/DestOutputProfile"),
        "missing ICC profile ref"
    );
    assert!(text.contains("/Type /Metadata"), "missing Metadata object");
    assert!(
        text.contains("/Subtype /XML"),
        "missing XML Metadata subtype"
    );
    assert!(
        text.contains("<pdfaid:part>2</pdfaid:part>"),
        "missing pdfaid:part 2"
    );
    assert!(
        text.contains("<pdfaid:conformance>B</pdfaid:conformance>"),
        "missing pdfaid:conformance B"
    );
    assert!(
        text.contains("xmpMM:DocumentID"),
        "missing deterministic XMP DocumentID"
    );
    assert!(text.contains("/ID ["), "missing trailer /ID array");

    // 100 mm x 50 mm at 203 dpi (800 x 400 dots at 125_000 nm pitch) = 100_000 um x 50_000 um
    // = 283.46457 pt x 141.73228 pt.
    assert!(
        text.contains("/MediaBox [0 0 283.464"),
        "expected exact physical MediaBox width ~283.464 pt in: {text}"
    );
    assert!(
        text.contains("141.732"),
        "expected exact physical MediaBox height ~141.732 pt in: {text}"
    );

    let streams = extract_flate_streams(&pdf);
    let icc = streams
        .iter()
        .find(|s| s.len() >= 128 && &s[36..40] == b"acsp")
        .expect("embedded Flate-compressed ICC profile with 'acsp' signature");
    assert_eq!(&icc[12..16], b"mntr", "ICC device class must be mntr");
    assert_eq!(&icc[16..20], b"RGB ", "ICC color space must be RGB");
    assert_eq!(&icc[20..24], b"XYZ ", "ICC PCS must be XYZ");
    let declared_len = u32::from_be_bytes([icc[0], icc[1], icc[2], icc[3]]) as usize;
    assert_eq!(
        declared_len,
        icc.len(),
        "ICC header size must match actual byte length"
    );
}

/// Extracts and inflates all zlib-compressed PDF `stream ... endstream` payloads.
fn extract_flate_streams(pdf: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let needle_start = b"stream\n";
    let needle_end = b"\nendstream";
    let mut pos = 0usize;
    while let Some(rel_start) = find_subslice(&pdf[pos..], needle_start) {
        let data_start = pos + rel_start + needle_start.len();
        let Some(rel_end) = find_subslice(&pdf[data_start..], needle_end) else {
            break;
        };
        let raw = &pdf[data_start..data_start + rel_end];
        if let Ok(decompressed) = decompress_to_vec_zlib(raw) {
            out.push(decompressed);
        }
        pos = data_start + rel_end + needle_end.len();
    }
    out
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[test]
fn compile_pdf_a2b_emits_vector_operators_for_shapes_lines_and_barcodes_across_rotations() {
    for orientation in [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ] {
        let mut doc = empty_document(100_000, 80_000, orientation);
        doc.layers = vec![
            Layer::ShapeBox(ShapeBoxLayer {
                layer_id: "border_rounded".to_owned(),
                x_um: 2_000,
                y_um: 2_000,
                width_um: 96_000,
                height_um: 76_000,
                stroke_um: 500,
                corner_radius_um: 3_000,
                filled: false,
                ink_channel: InkChannel::Black,
            }),
            Layer::ShapeBox(ShapeBoxLayer {
                layer_id: "solid_badge".to_owned(),
                x_um: 5_000,
                y_um: 5_000,
                width_um: 10_000,
                height_um: 6_000,
                stroke_um: 0,
                corner_radius_um: 0,
                filled: true,
                ink_channel: InkChannel::Black,
            }),
            Layer::Line(LineLayer {
                layer_id: "divider".to_owned(),
                x1_um: 5_000,
                y1_um: 15_000,
                x2_um: 95_000,
                y2_um: 15_000,
                stroke_um: 400,
                ink_channel: InkChannel::Black,
            }),
            Layer::Barcode1d(Barcode1dLayer {
                layer_id: "gs1_128".to_owned(),
                x_um: 5_000,
                y_um: 20_000,
                width_um: 90_000,
                height_um: 22_000,
                symbology: Barcode1dSymbology::Gs1128,
                target_module_um: 250,
                quiet_zone_modules: 10,
                show_human_readable: true,
                data_expr: None,
                gs1_elements: vec![
                    Gs1Element {
                        ai: "01".to_owned(),
                        expr: "\"03760123456784\"".to_owned(),
                    },
                    Gs1Element {
                        ai: "10".to_owned(),
                        expr: "\"LOT42\"".to_owned(),
                    },
                ],
                rotation: Orientation::Deg0,
            }),
            Layer::Barcode2d(Barcode2dLayer {
                layer_id: "gs1_dm".to_owned(),
                x_um: 5_000,
                y_um: 48_000,
                width_um: 25_000,
                height_um: 25_000,
                symbology: Barcode2dSymbology::Gs1DataMatrix,
                target_module_um: 375,
                quiet_zone_modules: 2,
                digital_link_domain: None,
                data_expr: None,
                gs1_elements: vec![Gs1Element {
                    ai: "01".to_owned(),
                    expr: "\"03760123456784\"".to_owned(),
                }],
                rotation: Orientation::Deg0,
            }),
            Layer::Barcode2d(Barcode2dLayer {
                layer_id: "gs1_dl_qr".to_owned(),
                x_um: 40_000,
                y_um: 48_000,
                width_um: 28_000,
                height_um: 28_000,
                symbology: Barcode2dSymbology::Gs1DigitalLinkQr,
                target_module_um: 375,
                quiet_zone_modules: 4,
                digital_link_domain: Some("https://id.gs1.org".to_owned()),
                data_expr: None,
                gs1_elements: vec![Gs1Element {
                    ai: "01".to_owned(),
                    expr: "\"03760123456784\"".to_owned(),
                }],
                rotation: Orientation::Deg0,
            }),
        ];

        let labels = prepare_label(
            &doc,
            &EvalContext::new(),
            ThermalHeadProfile::Dpi203,
            &EmptyAssetResolver,
        )
        .expect("prepare vector label");

        let pdf = compile(&labels, BackendTarget::PdfA2b, &PrintJobConfig::default())
            .expect("compile vector PDF/A-2b");
        let raw_pdf_str = String::from_utf8_lossy(&pdf);
        assert!(
            !raw_pdf_str.contains("/ImageMask true"),
            "pure vector shapes and barcodes must not fall back to raster ImageMask"
        );

        let streams = extract_flate_streams(&pdf);
        let content_streams: Vec<String> = streams
            .iter()
            .filter_map(|s| String::from_utf8(s.clone()).ok())
            .collect();
        let combined = content_streams.join("\n");

        assert!(
            combined.contains(" re\n") && combined.contains("\nf\n"),
            "expected vector rectangle fill operators for shapes/barcodes ({orientation:?}): {combined}"
        );
        assert!(
            combined.contains(" c\n"),
            "expected cubic Bezier operators for rounded box ({orientation:?})"
        );
        assert!(
            combined.contains(" m\n") && combined.contains(" l\n") && combined.contains("\nS\n"),
            "expected vector stroke path operators for line/border ({orientation:?})"
        );
    }
}

#[test]
fn compile_pdf_a2b_emits_vector_glyphs_for_rich_text_and_paginated_tables() {
    let mut doc = empty_document(100_000, 60_000, Orientation::Deg0);
    doc.layers = vec![
        Layer::RichText(RichTextLayer {
            layer_id: "ingredients".to_owned(),
            x_um: 3_000,
            y_um: 3_000,
            width_um: 94_000,
            height_um: 14_000,
            font_family: "Inter".to_owned(),
            font_size_um: 2_400,
            auto_shrink_min_um: Some(1_200),
            text_expr: "\"Ingredients: eau, lait, gluten.\"".to_owned(),
            align: TextAlign::Left,
            inco_formatter: Some(IncoFormatterConfig {
                language: "fr".to_owned(),
                emphasis: AllergenEmphasis::BoldUnderline,
            }),
            rotation: Orientation::Deg0,
            reverse: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::DynamicTable(DynamicTableLayer {
            layer_id: "items".to_owned(),
            x_um: 3_000,
            y_um: 20_000,
            width_um: 94_000,
            height_um: 28_000,
            source_var: "rows".to_owned(),
            row_height_um: 9_000,
            header_height_um: 8_000,
            stroke_um: 300,
            columns: vec![
                TableColumn {
                    header: "SKU".to_owned(),
                    field: "sku".to_owned(),
                    width_um: 40_000,
                    align: TextAlign::Left,
                },
                TableColumn {
                    header: "QTY".to_owned(),
                    field: "qty".to_owned(),
                    width_um: 54_000,
                    align: TextAlign::Right,
                },
            ],
        }),
    ];

    let rows_json = r#"[
        {"sku":"A-01","qty":"10"},
        {"sku":"A-02","qty":"20"},
        {"sku":"A-03","qty":"30"},
        {"sku":"A-04","qty":"40"},
        {"sku":"A-05","qty":"50"}
    ]"#;
    let ctx = EvalContext::new().with_var("rows", rows_json);
    let labels = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("prepare paginated rich-text + table label");
    assert_eq!(
        labels.len(),
        3,
        "5 rows at 2 rows/page must paginate into 3 pages"
    );

    let pdf = compile(&labels, BackendTarget::PdfA2b, &PrintJobConfig::default())
        .expect("compile paginated PDF/A-2b");
    let raw = String::from_utf8_lossy(&pdf);
    assert!(
        raw.contains("/Count 3"),
        "expected 3 PDF pages for paginated table"
    );
    assert!(
        !raw.contains("/ImageMask true"),
        "RichText and DynamicTable must render as vectors, not raster ImageMask"
    );

    let streams = extract_flate_streams(&pdf);
    let content_streams: Vec<String> = streams
        .iter()
        .filter_map(|s| String::from_utf8(s.clone()).ok())
        .collect();
    assert_eq!(
        content_streams.len(),
        3,
        "expected 3 Flate-compressed page content streams"
    );
    for (idx, stream) in content_streams.iter().enumerate() {
        assert!(
            stream.contains(" m\n") && stream.contains(" c\n") && stream.contains("\nf\n"),
            "page {idx} must contain vector glyph outline fill paths"
        );
        assert!(
            stream.contains(" re\n") && stream.contains("\nS\n"),
            "page {idx} must contain vector table grid stroke rules"
        );
    }
}

#[test]
fn compile_pdf_a2b_embeds_1bit_image_mask_xobject_for_monochrome_graphic() {
    let mut doc = empty_document(60_000, 60_000, Orientation::Deg0);
    doc.layers = vec![Layer::MonochromeGraphic(MonochromeGraphicLayer {
        layer_id: "b3_stencil".to_owned(),
        x_um: 5_000,
        y_um: 5_000,
        width_um: 50_000,
        height_um: 50_000,
        asset_ref: BUILTIN_B3_STENCIL_URI.to_owned(),
        dither_mode: DitherMode::Threshold,
        rotation: Orientation::Deg0,
        ink_channel: InkChannel::Black,
    })];

    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &BuiltinAssetResolver::new(ThermalHeadProfile::Dpi203),
    )
    .expect("prepare stencil label");

    let pdf = compile(&labels, BackendTarget::PdfA2b, &PrintJobConfig::default())
        .expect("compile stencil PDF/A-2b");
    let raw = String::from_utf8_lossy(&pdf);
    assert!(raw.contains("/Subtype /Image"), "missing Image XObject");
    assert!(
        raw.contains("/BitsPerComponent 1"),
        "expected 1-bit monochrome Image XObject"
    );
    assert!(
        raw.contains("/ImageMask true"),
        "expected ImageMask true for 1-bit graphic"
    );
    assert!(
        raw.contains("/Decode [1 0]"),
        "expected /Decode [1 0] mapping 1-bits to black ink"
    );

    let streams = extract_flate_streams(&pdf);
    let content_str = streams
        .iter()
        .filter_map(|s| String::from_utf8(s.clone()).ok())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        content_str.contains(" Do\n"),
        "expected XObject invocation (Do) in page content"
    );
}

#[test]
fn compile_pdf_a2b_a4_sheet_layout_imposes_multi_up_slots_and_paginates_sheets() {
    let mut doc = empty_document(100_000, 70_000, Orientation::Deg0);
    doc.layers = vec![Layer::ShapeBox(ShapeBoxLayer {
        layer_id: "frame".to_owned(),
        x_um: 2_000,
        y_um: 2_000,
        width_um: 96_000,
        height_um: 66_000,
        stroke_um: 500,
        corner_radius_um: 0,
        filled: false,
        ink_channel: InkChannel::Black,
    })];

    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label for A4 multi-up");

    let config = PrintJobConfig {
        copies: 10,
        sheet_layout: Some(SheetLayout::default()),
        rfid: None,
        ..PrintJobConfig::default()
    };

    let pdf = compile(&labels, BackendTarget::PdfA2b, &config).expect("compile A4 multi-up PDF");
    let raw = String::from_utf8_lossy(&pdf);

    // 10 copies on 2x4 = 8 slots/sheet requires 2 A4 sheets.
    assert!(
        raw.contains("/Count 2"),
        "expected 2 A4 sheets for 10 copies on 2x4 grid"
    );
    assert!(
        raw.contains("/MediaBox [0 0 595.275"),
        "expected A4 MediaBox width 595.2756 pt"
    );
    assert!(
        raw.contains("841.889"),
        "expected A4 MediaBox height 841.8898 pt"
    );
    assert!(
        raw.contains("/Subtype /Form"),
        "expected reusable Form XObject for multi-up label imposition"
    );

    let streams = extract_flate_streams(&pdf);
    let page_streams: Vec<String> = streams
        .iter()
        .filter_map(|s| String::from_utf8(s.clone()).ok())
        .filter(|s| s.contains("/Lbl0 Do"))
        .collect();
    assert_eq!(
        page_streams.len(),
        2,
        "expected 2 sheet content streams invoking /Lbl0"
    );
    assert_eq!(
        page_streams[0].matches("/Lbl0 Do").count(),
        8,
        "first A4 sheet must place 8 labels"
    );
    assert_eq!(
        page_streams[1].matches("/Lbl0 Do").count(),
        2,
        "second A4 sheet must place remaining 2 labels"
    );

    // Verify first slot left margin (5 mm = 14.1732 pt) and second column (105 mm = 297.6378 pt).
    assert!(
        page_streams[0].contains("1 0 0 1 14.173"),
        "expected col 0 left margin 14.173 pt in sheet 1: {}",
        page_streams[0]
    );
    assert!(
        page_streams[0].contains("1 0 0 1 297.637"),
        "expected col 1 pitch offset 297.637 pt in sheet 1: {}",
        page_streams[0]
    );
}

#[test]
fn compile_pdf_a2b_single_label_honors_copies_and_registration_offsets() {
    let mut doc = empty_document(100_000, 50_000, Orientation::Deg0);
    doc.layers = vec![Layer::ShapeBox(ShapeBoxLayer {
        layer_id: "box".to_owned(),
        x_um: 5_000,
        y_um: 5_000,
        width_um: 20_000,
        height_um: 10_000,
        stroke_um: 0,
        corner_radius_um: 0,
        filled: true,
        ink_channel: InkChannel::Black,
    })];

    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let config = PrintJobConfig {
        copies: 3,
        offset_x_um: 2_000, // +5.6693 pt
        offset_y_um: 1_000, // -2.8346 pt in PDF Y-up
        ..PrintJobConfig::default()
    };

    let pdf = compile(&labels, BackendTarget::PdfA2b, &config).expect("compile copies+offsets");
    let raw = String::from_utf8_lossy(&pdf);
    assert!(raw.contains("/Count 3"), "expected 3 pages for copies=3");

    let streams = extract_flate_streams(&pdf);
    let combined = streams
        .iter()
        .filter_map(|s| String::from_utf8(s.clone()).ok())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        combined.contains("1 0 0 1 5.669"),
        "expected registration offset transform cm in content stream: {combined}"
    );
}

#[test]
fn compile_pdf_a2b_force_full_raster_emits_single_1bit_image_mask_per_label() {
    let mut doc = empty_document(80_000, 40_000, Orientation::Deg0);
    doc.layers = vec![
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "frame".to_owned(),
            x_um: 2_000,
            y_um: 2_000,
            width_um: 76_000,
            height_um: 36_000,
            stroke_um: 500,
            corner_radius_um: 0,
            filled: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "code128".to_owned(),
            x_um: 6_000,
            y_um: 10_000,
            width_um: 68_000,
            height_um: 20_000,
            symbology: Barcode1dSymbology::Code128Raw,
            target_module_um: 250,
            quiet_zone_modules: 10,
            show_human_readable: false,
            data_expr: Some("\"ZETIK-2026\"".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
    ];

    let labels = prepare_label(
        &doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare label");

    let config = PrintJobConfig {
        force_full_raster: true,
        ..PrintJobConfig::default()
    };

    let pdf = compile(&labels, BackendTarget::PdfA2b, &config).expect("compile full-raster PDF");
    let raw = String::from_utf8_lossy(&pdf);
    assert!(
        raw.contains("/Subtype /Image"),
        "expected Image XObject in force_full_raster mode"
    );
    assert!(
        raw.contains("/BitsPerComponent 1"),
        "expected 1-bit full-raster Image XObject"
    );
    assert!(
        raw.contains("/ImageMask true"),
        "expected ImageMask true in force_full_raster mode"
    );
    assert!(
        raw.contains("/Decode [1 0]"),
        "expected /Decode [1 0] in force_full_raster mode"
    );

    let streams = extract_flate_streams(&pdf);
    let content_streams: Vec<String> = streams
        .iter()
        .filter_map(|s| String::from_utf8(s.clone()).ok())
        .collect();
    let combined = content_streams.join("\n");
    assert!(
        combined.contains(" Do\n"),
        "expected full-raster XObject Do operator"
    );
    assert!(
        !combined.contains(" re\n"),
        "force_full_raster mode must not emit vector rectangle operators"
    );
}
