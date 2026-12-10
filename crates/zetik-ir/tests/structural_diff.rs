//! Integration tests for deterministic structural diffing of `LabelDocument` revisions.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use zetik_ir::{
    AllergenEmphasis, Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology,
    Canvas, DiffEntry, DiffKind, DiffSection, DitherMode, DocumentDiff, DocumentId,
    DynamicTableLayer, FragmentInclusion, FragmentRef, Gs1Element, IncoFormatterConfig, InkChannel,
    IrVersion, LabelDocument, Layer, LineLayer, MediaType, MonochromeGraphicLayer, Orientation,
    RfidConfig, RfidScheme, RichTextLayer, ShapeBoxLayer, TableColumn, TextAlign, VariableSpec,
    structural_diff,
};

const fn assert_send_sync<T: Send + Sync>() {}

const _: () = {
    assert_send_sync::<DocumentDiff>();
    assert_send_sync::<DiffEntry>();
    assert_send_sync::<DiffSection>();
    assert_send_sync::<DiffKind>();
};

fn base_document() -> LabelDocument {
    let Ok(id) = "0194f1a2-7b3c-7def-8012-3456789abcde".parse::<DocumentId>() else {
        panic!("hardcoded UUIDv7 fixture must parse");
    };
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id,
        canvas: Canvas {
            width_um: 100_000,
            height_um: 150_000,
            corner_radius_um: 2_000,
            gap_um: 3_000,
            media_type: MediaType::ThermalTransfer,
            orientation: Orientation::Deg0,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: Vec::new(),
    }
}

fn sample_fragment_ref(suffix: &str) -> FragmentRef {
    let commit = format!("{suffix}{}", "0".repeat(128 - suffix.len()));
    let raw = format!("0194f1a2-7b3c-7def-8012-3456789abcde@{commit}");
    let Ok(parsed) = raw.parse::<FragmentRef>() else {
        panic!("hardcoded FragmentRef fixture must parse");
    };
    parsed
}

fn rich_text_layer(id: &str, x_um: i64, text: &str) -> Layer {
    Layer::RichText(RichTextLayer {
        layer_id: id.to_owned(),
        x_um,
        y_um: 10_000,
        width_um: 80_000,
        height_um: 12_000,
        font_family: "Liberation Sans".to_owned(),
        font_size_um: 2_400,
        auto_shrink_min_um: Some(1_200),
        text_expr: text.to_owned(),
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
fn identical_documents_produce_empty_diff() {
    let doc = base_document();
    let diff = structural_diff(&doc, &doc);

    assert!(diff.is_empty());
    assert_eq!(diff.len(), 0);
    assert_eq!(diff.entries(), &[]);
}

#[test]
fn canvas_single_micrometer_and_metadata_changes_are_detected_in_order() {
    let old = base_document();
    let mut new = old.clone();
    new.id = "0194f1a2-7b3c-7def-8012-3456789abcdf"
        .parse::<DocumentId>()
        .expect("valid UUIDv7");
    new.canvas.width_um += 1;
    new.canvas.height_um -= 1;
    new.canvas.corner_radius_um = 2_500;
    new.canvas.gap_um = 0;
    new.canvas.media_type = MediaType::ContinuousFilm;
    new.canvas.orientation = Orientation::Deg90;

    let diff = structural_diff(&old, &new);

    assert_eq!(
        diff.entries(),
        &[
            DiffEntry {
                section: DiffSection::Document,
                path: "document.id".to_owned(),
                kind: DiffKind::Modified,
                before: Some("0194f1a2-7b3c-7def-8012-3456789abcde".to_owned()),
                after: Some("0194f1a2-7b3c-7def-8012-3456789abcdf".to_owned()),
            },
            DiffEntry {
                section: DiffSection::Canvas,
                path: "canvas.width_um".to_owned(),
                kind: DiffKind::Modified,
                before: Some("100000".to_owned()),
                after: Some("100001".to_owned()),
            },
            DiffEntry {
                section: DiffSection::Canvas,
                path: "canvas.height_um".to_owned(),
                kind: DiffKind::Modified,
                before: Some("150000".to_owned()),
                after: Some("149999".to_owned()),
            },
            DiffEntry {
                section: DiffSection::Canvas,
                path: "canvas.corner_radius_um".to_owned(),
                kind: DiffKind::Modified,
                before: Some("2000".to_owned()),
                after: Some("2500".to_owned()),
            },
            DiffEntry {
                section: DiffSection::Canvas,
                path: "canvas.gap_um".to_owned(),
                kind: DiffKind::Modified,
                before: Some("3000".to_owned()),
                after: Some("0".to_owned()),
            },
            DiffEntry {
                section: DiffSection::Canvas,
                path: "canvas.media_type".to_owned(),
                kind: DiffKind::Modified,
                before: Some("thermal_transfer".to_owned()),
                after: Some("continuous_film".to_owned()),
            },
            DiffEntry {
                section: DiffSection::Canvas,
                path: "canvas.orientation".to_owned(),
                kind: DiffKind::Modified,
                before: Some("0".to_owned()),
                after: Some("90".to_owned()),
            },
        ]
    );
}

#[test]
fn variable_spec_changes_are_detected_deterministically() {
    let mut old = base_document();
    old.variables.insert(
        "batch_no".to_owned(),
        VariableSpec::String {
            regex: Some("^[A-Z0-9]{6}$".to_owned()),
            max_length: Some(6),
        },
    );
    old.variables.insert(
        "weight_g".to_owned(),
        VariableSpec::Int {
            min: Some(1),
            max: Some(10_000),
        },
    );
    old.variables
        .insert("removed_var".to_owned(), VariableSpec::Date {});
    old.variables.insert(
        "type_changed".to_owned(),
        VariableSpec::CounterRef {
            pool_id: "pool_a".to_owned(),
        },
    );

    let mut new = old.clone();
    new.variables.insert(
        "batch_no".to_owned(),
        VariableSpec::String {
            regex: None,
            max_length: Some(8),
        },
    );
    new.variables.insert(
        "weight_g".to_owned(),
        VariableSpec::Int {
            min: Some(1),
            max: Some(10_001),
        },
    );
    new.variables.remove("removed_var");
    new.variables
        .insert("type_changed".to_owned(), VariableSpec::Gs1Gtin14 {});
    new.variables.insert(
        "added_var".to_owned(),
        VariableSpec::CounterRef {
            pool_id: "serial_pool".to_owned(),
        },
    );

    let diff = structural_diff(&old, &new);
    let var_entries: Vec<&DiffEntry> = diff.entries_in(DiffSection::Variables).collect();
    assert_eq!(
        var_entries,
        vec![
            &DiffEntry {
                section: DiffSection::Variables,
                path: "variables.added_var".to_owned(),
                kind: DiffKind::Added,
                before: None,
                after: Some(r#"{"pool_id":"serial_pool","type":"counter_ref"}"#.to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Variables,
                path: "variables.batch_no.regex".to_owned(),
                kind: DiffKind::Removed,
                before: Some("^[A-Z0-9]{6}$".to_owned()),
                after: None,
            },
            &DiffEntry {
                section: DiffSection::Variables,
                path: "variables.batch_no.max_length".to_owned(),
                kind: DiffKind::Modified,
                before: Some("6".to_owned()),
                after: Some("8".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Variables,
                path: "variables.removed_var".to_owned(),
                kind: DiffKind::Removed,
                before: Some(r#"{"type":"date"}"#.to_owned()),
                after: None,
            },
            &DiffEntry {
                section: DiffSection::Variables,
                path: "variables.type_changed".to_owned(),
                kind: DiffKind::Modified,
                before: Some(r#"{"pool_id":"pool_a","type":"counter_ref"}"#.to_owned()),
                after: Some(r#"{"type":"gs1_gtin14"}"#.to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Variables,
                path: "variables.weight_g.max".to_owned(),
                kind: DiffKind::Modified,
                before: Some("10000".to_owned()),
                after: Some("10001".to_owned()),
            },
        ]
    );
}

#[test]
fn computed_expression_changes_are_detected() {
    let mut old = base_document();
    old.computed
        .insert("dlc".to_owned(), "add_days(prod_date, 14)".to_owned());
    old.computed
        .insert("old_expr".to_owned(), "upper(batch_no)".to_owned());

    let mut new = old.clone();
    new.computed
        .insert("dlc".to_owned(), "add_days(prod_date, 15)".to_owned());
    new.computed.remove("old_expr");
    new.computed
        .insert("new_expr".to_owned(), "lower(batch_no)".to_owned());

    let diff = structural_diff(&old, &new);
    let computed_entries: Vec<&DiffEntry> = diff.entries_in(DiffSection::Computed).collect();
    assert_eq!(
        computed_entries,
        vec![
            &DiffEntry {
                section: DiffSection::Computed,
                path: "computed.dlc".to_owned(),
                kind: DiffKind::Modified,
                before: Some("add_days(prod_date, 14)".to_owned()),
                after: Some("add_days(prod_date, 15)".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Computed,
                path: "computed.new_expr".to_owned(),
                kind: DiffKind::Added,
                before: None,
                after: Some("lower(batch_no)".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Computed,
                path: "computed.old_expr".to_owned(),
                kind: DiffKind::Removed,
                before: Some("upper(batch_no)".to_owned()),
                after: None,
            },
        ]
    );
}

#[test]
fn fragment_reorder_shift_and_binding_changes_are_detected() {
    let mut old = base_document();
    old.fragments = vec![
        FragmentInclusion {
            fragment: sample_fragment_ref("aa"),
            alias: "header".to_owned(),
            x_um: 5_000,
            y_um: 5_000,
            bindings: BTreeMap::from([("title".to_owned(), "var_a".to_owned())]),
        },
        FragmentInclusion {
            fragment: sample_fragment_ref("bb"),
            alias: "footer".to_owned(),
            x_um: 5_000,
            y_um: 120_000,
            bindings: BTreeMap::new(),
        },
    ];

    let mut new = old.clone();
    new.fragments = vec![
        old.fragments[1].clone(),
        FragmentInclusion {
            fragment: sample_fragment_ref("aa"),
            alias: "header".to_owned(),
            x_um: 5_001,
            y_um: 5_000,
            bindings: BTreeMap::from([("title".to_owned(), "var_b".to_owned())]),
        },
        FragmentInclusion {
            fragment: sample_fragment_ref("cc"),
            alias: "legal".to_owned(),
            x_um: 0,
            y_um: 100_000,
            bindings: BTreeMap::new(),
        },
    ];

    let diff = structural_diff(&old, &new);
    let frag_entries: Vec<&DiffEntry> = diff.entries_in(DiffSection::Fragments).collect();
    assert_eq!(
        frag_entries,
        vec![
            &DiffEntry {
                section: DiffSection::Fragments,
                path: "fragments.footer.index".to_owned(),
                kind: DiffKind::Reordered,
                before: Some("1".to_owned()),
                after: Some("0".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Fragments,
                path: "fragments.header.index".to_owned(),
                kind: DiffKind::Reordered,
                before: Some("0".to_owned()),
                after: Some("1".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Fragments,
                path: "fragments.header.x_um".to_owned(),
                kind: DiffKind::Modified,
                before: Some("5000".to_owned()),
                after: Some("5001".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Fragments,
                path: "fragments.header.bindings.title".to_owned(),
                kind: DiffKind::Modified,
                before: Some("var_a".to_owned()),
                after: Some("var_b".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Fragments,
                path: "fragments.legal".to_owned(),
                kind: DiffKind::Added,
                before: None,
                after: Some(format!(
                    r#"{{"alias":"legal","fragment":"{}","x_um":0,"y_um":100000}}"#,
                    sample_fragment_ref("cc")
                )),
            },
        ]
    );
}

#[test]
fn rfid_changes_are_detected() {
    let mut old = base_document();
    old.rfid = Some(RfidConfig {
        scheme: RfidScheme::Sscc96,
        gs1_company_prefix: Some("3760123".to_owned()),
        serial_expr: "serial_var".to_owned(),
        verify_after_write: true,
        void_pattern_on_fail: false,
        filter_value: 0,
        lock_epc: false,
    });

    let mut new = old.clone();
    new.rfid = Some(RfidConfig {
        scheme: RfidScheme::Sgtin96,
        gs1_company_prefix: None,
        serial_expr: "serial_var_2".to_owned(),
        verify_after_write: true,
        void_pattern_on_fail: true,
        filter_value: 0,
        lock_epc: true,
    });

    let diff = structural_diff(&old, &new);
    let rfid_entries: Vec<&DiffEntry> = diff.entries_in(DiffSection::Rfid).collect();
    assert_eq!(
        rfid_entries,
        vec![
            &DiffEntry {
                section: DiffSection::Rfid,
                path: "rfid.scheme".to_owned(),
                kind: DiffKind::Modified,
                before: Some("sscc_96".to_owned()),
                after: Some("sgtin_96".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Rfid,
                path: "rfid.gs1_company_prefix".to_owned(),
                kind: DiffKind::Removed,
                before: Some("3760123".to_owned()),
                after: None,
            },
            &DiffEntry {
                section: DiffSection::Rfid,
                path: "rfid.serial_expr".to_owned(),
                kind: DiffKind::Modified,
                before: Some("serial_var".to_owned()),
                after: Some("serial_var_2".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Rfid,
                path: "rfid.void_pattern_on_fail".to_owned(),
                kind: DiffKind::Modified,
                before: Some("false".to_owned()),
                after: Some("true".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Rfid,
                path: "rfid.lock_epc".to_owned(),
                kind: DiffKind::Modified,
                before: Some("false".to_owned()),
                after: Some("true".to_owned()),
            },
        ]
    );

    let no_rfid = base_document();
    assert_eq!(
        structural_diff(&no_rfid, &old)
            .entries_in(DiffSection::Rfid)
            .next()
            .expect("rfid added entry")
            .kind,
        DiffKind::Added
    );
    assert_eq!(
        structural_diff(&old, &no_rfid)
            .entries_in(DiffSection::Rfid)
            .next()
            .expect("rfid removed entry")
            .kind,
        DiffKind::Removed
    );
}

#[test]
fn translation_changes_are_detected() {
    let mut old = base_document();
    old.translations.insert(
        "fr".to_owned(),
        BTreeMap::from([("best_before".to_owned(), "A consommer avant le".to_owned())]),
    );
    old.translations.insert(
        "es".to_owned(),
        BTreeMap::from([("lot".to_owned(), "Lote".to_owned())]),
    );

    let mut new = old.clone();
    new.translations
        .get_mut("fr")
        .expect("fr map exists")
        .insert(
            "best_before".to_owned(),
            "A consommer de preference avant le".to_owned(),
        );
    new.translations.remove("es");
    new.translations.insert(
        "en".to_owned(),
        BTreeMap::from([("lot".to_owned(), "Batch".to_owned())]),
    );

    let diff = structural_diff(&old, &new);
    let translation_entries: Vec<&DiffEntry> = diff.entries_in(DiffSection::Translations).collect();
    assert_eq!(
        translation_entries,
        vec![
            &DiffEntry {
                section: DiffSection::Translations,
                path: "translations.en.lot".to_owned(),
                kind: DiffKind::Added,
                before: None,
                after: Some("Batch".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Translations,
                path: "translations.es.lot".to_owned(),
                kind: DiffKind::Removed,
                before: Some("Lote".to_owned()),
                after: None,
            },
            &DiffEntry {
                section: DiffSection::Translations,
                path: "translations.fr.best_before".to_owned(),
                kind: DiffKind::Modified,
                before: Some("A consommer avant le".to_owned()),
                after: Some("A consommer de preference avant le".to_owned()),
            },
        ]
    );
}

fn title_frame_and_divider_layers() -> Vec<Layer> {
    vec![
        rich_text_layer("title", 5_000, "product_name"),
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "frame".to_owned(),
            x_um: 2_000,
            y_um: 2_000,
            width_um: 96_000,
            height_um: 146_000,
            stroke_um: 300,
            corner_radius_um: 1_000,
            filled: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::Line(LineLayer {
            layer_id: "divider".to_owned(),
            x1_um: 5_000,
            y1_um: 40_000,
            x2_um: 95_000,
            y2_um: 40_000,
            stroke_um: 250,
            ink_channel: InkChannel::Black,
        }),
    ]
}

#[test]
fn layers_add_remove_reorder_and_single_micrometer_shift_are_detected() {
    let mut old = base_document();
    old.layers = title_frame_and_divider_layers();

    let mut new = old.clone();
    let mut moved_title = rich_text_layer("title", 5_001, "product_name");
    if let Layer::RichText(ref mut rt) = moved_title {
        rt.inco_formatter = Some(IncoFormatterConfig {
            language: "fr".to_owned(),
            emphasis: AllergenEmphasis::BoldUnderline,
        });
    }
    new.layers = vec![
        old.layers[1].clone(),
        moved_title,
        Layer::MonochromeGraphic(MonochromeGraphicLayer {
            layer_id: "logo".to_owned(),
            x_um: 80_000,
            y_um: 5_000,
            width_um: 15_000,
            height_um: 15_000,
            asset_ref: "sha512:abc".to_owned(),
            dither_mode: DitherMode::Atkinson,
            rotation: Orientation::Deg0,
            ink_channel: InkChannel::Black,
        }),
    ];

    let diff = structural_diff(&old, &new);
    let layer_entries: Vec<&DiffEntry> = diff.entries_in(DiffSection::Layers).collect();

    assert_eq!(
        layer_entries,
        vec![
            &DiffEntry {
                section: DiffSection::Layers,
                path: "layers.divider".to_owned(),
                kind: DiffKind::Removed,
                before: Some(
                    r#"{"layer_id":"divider","stroke_um":250,"type":"line","x1_um":5000,"x2_um":95000,"y1_um":40000,"y2_um":40000}"#
                        .to_owned()
                ),
                after: None,
            },
            &DiffEntry {
                section: DiffSection::Layers,
                path: "layers.frame.index".to_owned(),
                kind: DiffKind::Reordered,
                before: Some("1".to_owned()),
                after: Some("0".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Layers,
                path: "layers.logo".to_owned(),
                kind: DiffKind::Added,
                before: None,
                after: Some(
                    r#"{"asset_ref":"sha512:abc","dither_mode":"atkinson","height_um":15000,"layer_id":"logo","rotation":0,"type":"monochrome_graphic","width_um":15000,"x_um":80000,"y_um":5000}"#
                        .to_owned()
                ),
            },
            &DiffEntry {
                section: DiffSection::Layers,
                path: "layers.title.index".to_owned(),
                kind: DiffKind::Reordered,
                before: Some("0".to_owned()),
                after: Some("1".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Layers,
                path: "layers.title.x_um".to_owned(),
                kind: DiffKind::Modified,
                before: Some("5000".to_owned()),
                after: Some("5001".to_owned()),
            },
            &DiffEntry {
                section: DiffSection::Layers,
                path: "layers.title.inco_formatter.emphasis".to_owned(),
                kind: DiffKind::Modified,
                before: Some("bold".to_owned()),
                after: Some("bold_underline".to_owned()),
            },
        ]
    );
}

#[test]
fn adding_or_removing_a_layer_at_front_does_not_mark_untouched_layers_reordered() {
    let mut old = base_document();
    old.layers = vec![
        rich_text_layer("a", 1_000, "a"),
        rich_text_layer("b", 2_000, "b"),
        rich_text_layer("c", 3_000, "c"),
    ];

    let mut removed_front = old.clone();
    removed_front.layers.remove(0);

    let diff = structural_diff(&old, &removed_front);
    assert_eq!(diff.len(), 1);
    assert_eq!(diff.entries()[0].path, "layers.a");
    assert_eq!(diff.entries()[0].kind, DiffKind::Removed);
}

fn multi_variant_layers() -> Vec<Layer> {
    vec![
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "bc1".to_owned(),
            x_um: 5_000,
            y_um: 60_000,
            width_um: 90_000,
            height_um: 25_000,
            symbology: Barcode1dSymbology::Gs1128,
            target_module_um: 330,
            quiet_zone_modules: 10,
            show_human_readable: true,
            data_expr: None,
            gs1_elements: vec![Gs1Element {
                ai: "01".to_owned(),
                expr: "gtin".to_owned(),
            }],
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "bc2".to_owned(),
            x_um: 60_000,
            y_um: 90_000,
            width_um: 20_000,
            height_um: 20_000,
            symbology: Barcode2dSymbology::Gs1DataMatrix,
            target_module_um: 400,
            quiet_zone_modules: 2,
            digital_link_domain: None,
            data_expr: Some("uri".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
        Layer::DynamicTable(DynamicTableLayer {
            layer_id: "tbl".to_owned(),
            x_um: 5_000,
            y_um: 100_000,
            width_um: 90_000,
            height_um: 40_000,
            source_var: "rows".to_owned(),
            row_height_um: 5_000,
            header_height_um: 6_000,
            stroke_um: 200,
            columns: vec![TableColumn {
                header: "SKU".to_owned(),
                field: "sku".to_owned(),
                width_um: 45_000,
                align: TextAlign::Left,
            }],
        }),
        Layer::Line(LineLayer {
            layer_id: "morphed".to_owned(),
            x1_um: 0,
            y1_um: 0,
            x2_um: 10_000,
            y2_um: 0,
            stroke_um: 100,
            ink_channel: InkChannel::Black,
        }),
    ]
}

#[test]
fn barcode_table_and_variant_replacement_diffs_are_detected() {
    let mut old = base_document();
    old.layers = multi_variant_layers();

    let mut new = old.clone();
    if let Layer::Barcode1d(ref mut bc1) = new.layers[0] {
        bc1.target_module_um = 331;
        bc1.gs1_elements[0].expr = "gtin_v2".to_owned();
    }
    if let Layer::Barcode2d(ref mut bc2) = new.layers[1] {
        bc2.symbology = Barcode2dSymbology::Gs1DigitalLinkQr;
    }
    if let Layer::DynamicTable(ref mut tbl) = new.layers[2] {
        tbl.columns[0].width_um = 45_001;
        tbl.columns.push(TableColumn {
            header: "Qty".to_owned(),
            field: "qty".to_owned(),
            width_um: 20_000,
            align: TextAlign::Right,
        });
    }
    new.layers[3] = Layer::ShapeBox(ShapeBoxLayer {
        layer_id: "morphed".to_owned(),
        x_um: 0,
        y_um: 0,
        width_um: 10_000,
        height_um: 5_000,
        stroke_um: 100,
        corner_radius_um: 0,
        filled: true,
        ink_channel: InkChannel::Black,
    });

    let diff = structural_diff(&old, &new);
    let paths_and_kinds: Vec<(&str, DiffKind)> = diff
        .entries()
        .iter()
        .map(|entry| (entry.path.as_str(), entry.kind))
        .collect();

    assert_eq!(
        paths_and_kinds,
        vec![
            ("layers.bc1.target_module_um", DiffKind::Modified),
            ("layers.bc1.gs1_elements.0.expr", DiffKind::Modified),
            ("layers.bc2.symbology", DiffKind::Modified),
            ("layers.morphed", DiffKind::Modified),
            ("layers.tbl.columns.0.width_um", DiffKind::Modified),
            ("layers.tbl.columns.1", DiffKind::Added),
        ]
    );
}

#[test]
fn diff_is_deterministic_across_json_key_orders_and_formats_readably() {
    let json_a = r#"{
        "ir_version": "1.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abcde",
        "canvas": {
            "width_um": 100000,
            "height_um": 150000,
            "corner_radius_um": 2000,
            "gap_um": 3000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "computed": {
            "b": "2",
            "a": "1"
        },
        "translations": {
            "fr": { "z": "Z", "a": "A" },
            "en": { "a": "A" }
        }
    }"#;
    let json_b = r#"{
        "translations": {
            "en": { "a": "A" },
            "fr": { "a": "A", "z": "Z" }
        },
        "computed": {
            "a": "1",
            "b": "2"
        },
        "canvas": {
            "orientation": 0,
            "media_type": "thermal_transfer",
            "gap_um": 3000,
            "corner_radius_um": 2000,
            "height_um": 150000,
            "width_um": 100000
        },
        "id": "0194f1a2-7b3c-7def-8012-3456789abcde",
        "ir_version": "1.0"
    }"#;

    let doc_a = LabelDocument::from_json(json_a).expect("valid JSON A");
    let doc_b = LabelDocument::from_json(json_b).expect("valid JSON B");
    assert!(structural_diff(&doc_a, &doc_b).is_empty());

    let mut doc_c = doc_b.clone();
    doc_c.canvas.width_um = 100_001;
    doc_c.computed.insert("a".to_owned(), "9".to_owned());

    let diff_1 = structural_diff(&doc_a, &doc_c);
    let diff_2 = structural_diff(&doc_a, &doc_c);
    assert_eq!(diff_1, diff_2);
    assert_eq!(
        diff_1.to_string(),
        "[modified] canvas.width_um: 100000 -> 100001\n[modified] computed.a: 1 -> 9"
    );
    assert_eq!(DiffSection::Layers.to_string(), "layers");
    assert_eq!(DiffKind::Reordered.to_string(), "reordered");
    assert_eq!(diff_1.into_entries().len(), 2);
}
