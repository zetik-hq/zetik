//! Integration tests for `DynamicTable` layout, grid borders, and automatic pagination.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use zetik_expr::EvalContext;
use zetik_ir::{
    Canvas, DocumentId, DynamicTableLayer, InkChannel, IrVersion, LabelDocument, Layer, MediaType,
    Orientation, ShapeBoxLayer, TableColumn, TextAlign,
};
use zetik_render::{
    EmptyAssetResolver, OverlayKind, QuantizedLayer, RenderError, ThermalHeadProfile,
    prepare_label, rasterize,
};

fn sample_table_doc(height_um: i64, orientation: Orientation) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_bytes([2u8; 16]),
        canvas: Canvas {
            width_um: 80_000,
            height_um: 40_000,
            corner_radius_um: 0,
            gap_um: 2_000,
            media_type: MediaType::DirectThermal,
            orientation,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: vec![
            Layer::ShapeBox(ShapeBoxLayer {
                layer_id: "frame".to_owned(),
                x_um: 1_000,
                y_um: 1_000,
                width_um: 78_000,
                height_um: 38_000,
                stroke_um: 250,
                corner_radius_um: 0,
                filled: false,
                ink_channel: InkChannel::Black,
            }),
            Layer::DynamicTable(DynamicTableLayer {
                layer_id: "manifest".to_owned(),
                x_um: 3_000,
                y_um: 3_000,
                width_um: 74_000,
                height_um,
                source_var: "items".to_owned(),
                row_height_um: 5_000,
                header_height_um: 6_000,
                stroke_um: 250,
                columns: vec![
                    TableColumn {
                        header: "SKU".to_owned(),
                        field: "sku".to_owned(),
                        width_um: 24_000,
                        align: TextAlign::Left,
                    },
                    TableColumn {
                        header: "ITEM".to_owned(),
                        field: "name".to_owned(),
                        width_um: 34_000,
                        align: TextAlign::Left,
                    },
                    TableColumn {
                        header: "QTY".to_owned(),
                        field: "qty".to_owned(),
                        width_um: 16_000,
                        align: TextAlign::Right,
                    },
                ],
            }),
        ],
    }
}

#[test]
fn dynamic_table_paginates_overflowing_rows_with_repeated_headers() {
    let mut ctx = EvalContext::new();
    let rows_json = serde_json::json!([
        {"sku": "A001", "name": "Apples", "qty": 12},
        {"sku": "A002", "name": "Bananas", "qty": 24},
        {"sku": "A003", "name": "Carrots", "qty": 18},
        {"sku": "A004", "name": "Dates", "qty": 6},
        {"sku": "A005", "name": "Elderberries", "qty": 30},
        {"sku": "A006", "name": "Figs", "qty": 9},
        {"sku": "A007", "name": "Grapes", "qty": 15},
        {"sku": "A008", "name": "Hazelnuts", "qty": 4}
    ])
    .to_string();
    ctx.set_var("items", rows_json);

    // height = 21_000 um, header = 6_000 um, row = 5_000 um => 3 rows per page => 3 pages (3, 3, 2).
    let doc = sample_table_doc(21_000, Orientation::Deg0);
    let pages = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("paginated table must succeed");

    assert_eq!(pages.len(), 3);
    let expected_counts = [3usize, 3, 2];

    let mut page_bitmaps = Vec::new();
    for (idx, page) in pages.iter().enumerate() {
        assert_eq!(page.page_index, u32::try_from(idx).expect("u32 index"));
        assert_eq!(page.total_pages, 3);
        assert!(
            page.overlays.iter().any(|o| o.kind == OverlayKind::Table),
            "page {idx} must include Table overlay"
        );
        // Static frame layer must be preserved on every page.
        assert!(
            page.layers
                .iter()
                .any(|l| matches!(l, QuantizedLayer::ShapeBox(_))),
            "page {idx} must include static ShapeBox layer"
        );

        let table = page
            .layers
            .iter()
            .find_map(|l| match l {
                QuantizedLayer::DynamicTable(t) => Some(t),
                _ => None,
            })
            .expect("page must contain DynamicTable");
        assert_eq!(table.columns.len(), 3);
        assert_eq!(table.columns[0].header, "SKU");
        assert_eq!(table.rows.len(), expected_counts[idx]);

        let bmp = rasterize(page).expect("rasterize page");
        assert!(bmp.black_dot_count() > 200);
        page_bitmaps.push(bmp);
    }

    assert_ne!(page_bitmaps[0], page_bitmaps[1]);
    assert_ne!(page_bitmaps[1], page_bitmaps[2]);
}

#[test]
fn dynamic_table_empty_rows_produces_single_header_page() {
    let mut ctx = EvalContext::new();
    ctx.set_var("items", "[]");

    let doc = sample_table_doc(21_000, Orientation::Deg0);
    let pages = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("empty table must succeed");

    assert_eq!(pages.len(), 1);
    assert_eq!(pages[0].page_index, 0);
    assert_eq!(pages[0].total_pages, 1);

    let table = pages[0]
        .layers
        .iter()
        .find_map(|l| match l {
            QuantizedLayer::DynamicTable(t) => Some(t),
            _ => None,
        })
        .expect("DynamicTable layer");
    assert_eq!(table.rows.len(), 0);
    assert!(rasterize(&pages[0]).expect("raster").black_dot_count() > 50);
}

#[test]
fn dynamic_table_supports_canvas_rotation() {
    let mut ctx = EvalContext::new();
    ctx.set_var(
        "items",
        r#"[{"sku":"X1","name":"Bolt","qty":10},{"sku":"X2","name":"Nut","qty":20}]"#,
    );

    let doc = sample_table_doc(21_000, Orientation::Deg90);
    let pages = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect("rotated table must succeed");
    assert_eq!(pages.len(), 1);
    let bmp = rasterize(&pages[0]).expect("rasterize rotated table");
    assert_eq!(bmp.width_dots(), pages[0].width_dots);
    assert_eq!(bmp.height_dots(), pages[0].height_dots);
    assert!(bmp.black_dot_count() > 100);
}

#[test]
fn dynamic_table_missing_or_invalid_source_var_returns_error() {
    let ctx = EvalContext::new();
    let doc = sample_table_doc(21_000, Orientation::Deg0);

    let err = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect_err("missing source_var must fail");
    assert!(matches!(err, RenderError::InvalidTableData { .. }));

    let mut bad_ctx = EvalContext::new();
    bad_ctx.set_var("items", "not-valid-json");
    let err2 = prepare_label(
        &doc,
        &bad_ctx,
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect_err("malformed JSON must fail");
    assert!(matches!(err2, RenderError::InvalidTableData { .. }));
}

#[test]
fn dynamic_table_height_too_small_for_header_and_row_fails() {
    let mut ctx = EvalContext::new();
    ctx.set_var("items", r#"[{"sku":"X1","name":"Bolt","qty":10}]"#);

    // header = 6_000, row = 5_000 => needs >= 11_000; 8_000 cannot fit even 1 data row.
    let doc = sample_table_doc(8_000, Orientation::Deg0);
    let err = prepare_label(&doc, &ctx, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .expect_err("too-short table must fail");
    assert!(matches!(err, RenderError::InvalidGeometry { .. }));
}
