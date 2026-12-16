//! Integration tests for canonical `LabelDocument` v1.0 schema and `SHA-512` `commit_id`.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::str::FromStr as _;

use zetik_ir::{
    AllergenEmphasis, Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology,
    Canvas, CommitId, DitherMode, DocumentId, DynamicTableLayer, FragmentInclusion, FragmentRef,
    Gs1Element, IR_VERSION_V1_0, IncoFormatterConfig, InkChannel, IrError, IrVersion,
    LabelDocument, Layer, LineLayer, MediaType, MonochromeGraphicLayer, Orientation, RfidConfig,
    RfidScheme, RichTextLayer, ShapeBoxLayer, TableColumn, TextAlign, VariableSpec,
};

const SAMPLE_UUID: &str = "0194f1a2-7b3c-7def-8012-3456789abcde";
const SAMPLE_COMMIT_HEX: &str = "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
                                 2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f";

#[test]
fn document_id_parses_and_normalizes_lowercase_uuid() {
    let upper = "0194F1A2-7B3C-7DEF-8012-3456789ABCDE";
    let id = DocumentId::from_str(upper).expect("valid UUID should parse");
    assert_eq!(id.to_string(), SAMPLE_UUID);
    assert_eq!(DocumentId::from_bytes(*id.as_bytes()), id);
}

#[test]
fn document_id_rejects_malformed_inputs() {
    for bad in [
        "",
        "not-a-uuid",
        "0194f1a27b3c7def80123456789abcde",
        "0194f1a2-7b3c-7def-8012-3456789abcdg",
        "0194f1a2-7b3c-7def-8012-3456789abcde0",
    ] {
        let err = DocumentId::from_str(bad).expect_err("malformed UUID must fail");
        assert!(matches!(err, IrError::InvalidDocumentId { .. }));
    }
}

#[test]
fn commit_id_parses_and_formats_128_hex_chars() {
    let commit = CommitId::from_str(SAMPLE_COMMIT_HEX).expect("valid 128-hex SHA-512 should parse");
    assert_eq!(commit.to_string(), SAMPLE_COMMIT_HEX);
    assert_eq!(CommitId::from_bytes(*commit.as_bytes()), commit);

    let from_crypto = CommitId::from(zetik_crypto::compute_content_hash(b"abc"));
    assert_eq!(from_crypto, commit);
}

#[test]
fn commit_id_rejects_malformed_hex() {
    for bad in ["", "deadbeef", &"z".repeat(128), &SAMPLE_COMMIT_HEX[..126]] {
        let err = CommitId::from_str(bad).expect_err("malformed commit_id must fail");
        assert!(matches!(err, IrError::InvalidCommitId { .. }));
    }
}

#[test]
fn fragment_ref_parses_fragment_id_at_commit() {
    let raw = format!("legal_footer@{SAMPLE_COMMIT_HEX}");
    let frag = FragmentRef::from_str(&raw).expect("valid fragment_id@commit should parse");
    assert_eq!(frag.fragment_id(), "legal_footer");
    assert_eq!(frag.commit().to_string(), SAMPLE_COMMIT_HEX);
    assert_eq!(frag.to_string(), raw);
}

#[test]
fn fragment_ref_rejects_invalid_syntax() {
    for bad in [
        "",
        "legal_footer",
        "@deadbeef",
        "legal_footer@not-a-hash",
        "bad id@ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
    ] {
        let err = FragmentRef::from_str(bad).expect_err("invalid fragment ref must fail");
        assert!(matches!(err, IrError::InvalidFragmentRef { .. }));
    }
}

#[test]
fn ir_version_accepts_only_v1_0_and_v1_1() {
    assert_eq!(IR_VERSION_V1_0, "1.0");
    let v = IrVersion::from_str("1.0").expect("1.0 must parse");
    assert_eq!(v, IrVersion::V1_0);
    assert_eq!(v.to_string(), "1.0");
    assert_eq!(
        IrVersion::from_str("1.1").expect("1.1 must parse"),
        IrVersion::V1_1
    );

    for bad in ["", "0.9", "1.2", "2.0"] {
        let err = IrVersion::from_str(bad).expect_err("unsupported version must fail");
        assert!(matches!(err, IrError::UnsupportedIrVersion { .. }));
    }
}

#[test]
fn minimal_label_document_canonical_json_and_independent_sha512_commit_id() {
    let doc = LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_str(SAMPLE_UUID).expect("valid UUID"),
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
    };

    let expected_json = concat!(
        r#"{"canvas":{"corner_radius_um":2000,"gap_um":3000,"height_um":150000,"#,
        r#""media_type":"thermal_transfer","orientation":0,"width_um":100000},"#,
        r#""computed":{},"fragments":[],"id":"0194f1a2-7b3c-7def-8012-3456789abcde","#,
        r#""ir_version":"1.0","layers":[],"variables":{}}"#,
    );
    // Independently computed with Python hashlib.sha512 on expected_json.
    let expected_sha512 = "e10fd517aac2c71403e237703dd8a1687fb1cd5a16a804bec1e1d8ee2a24caeb\
                           806379517ea9e6aa5fadc864a780881d352d9b21eab78adf0b9cbe928939d063";

    let canonical = doc
        .to_canonical_json()
        .expect("canonical JSON serialization should succeed");
    assert_eq!(canonical, expected_json);

    let commit_id = doc.commit_id().expect("commit_id should compute");
    assert_eq!(commit_id.to_string(), expected_sha512);
}

#[test]
fn canonical_json_and_commit_id_are_invariant_to_input_key_order_and_whitespace() {
    let json_a = r#"{
        "ir_version": "1.0",
        "id": "0194F1A2-7B3C-7DEF-8012-3456789ABCDE",
        "canvas": {
            "width_um": 100000,
            "height_um": 150000,
            "corner_radius_um": 2000,
            "gap_um": 3000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "computed": {
            "z_field": "date_add(prod_date, 30, \"days\")",
            "a_field": "concat(lot, \"-FR\")"
        }
    }"#;

    let json_b = r#"{
        "computed": {
            "a_field": "concat(lot, \"-FR\")",
            "z_field": "date_add(prod_date, 30, \"days\")"
        },
        "layers": [],
        "fragments": [],
        "variables": {},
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

    let doc_a = LabelDocument::from_json(json_a).expect("json_a should parse");
    let doc_b = LabelDocument::from_json(json_b).expect("json_b should parse");

    assert_eq!(doc_a, doc_b);
    assert_eq!(
        doc_a.to_canonical_json().expect("canonical a"),
        doc_b.to_canonical_json().expect("canonical b"),
    );
    assert_eq!(
        doc_a.commit_id().expect("commit a"),
        doc_b.commit_id().expect("commit b"),
    );
}

#[test]
fn canvas_supports_all_media_types_and_orientations() {
    for media_type in [
        MediaType::DirectThermal,
        MediaType::ThermalTransfer,
        MediaType::ContinuousFilm,
        MediaType::DieCutBicolorGhs,
    ] {
        for orientation in [
            Orientation::Deg0,
            Orientation::Deg90,
            Orientation::Deg180,
            Orientation::Deg270,
        ] {
            let doc = LabelDocument {
                ir_version: IrVersion::V1_0,
                id: DocumentId::from_str(SAMPLE_UUID).expect("valid UUID"),
                canvas: Canvas {
                    width_um: 80_000,
                    height_um: 50_000,
                    corner_radius_um: 0,
                    gap_um: 2_500,
                    media_type,
                    orientation,
                },
                variables: BTreeMap::new(),
                computed: BTreeMap::new(),
                fragments: Vec::new(),
                rfid: None,
                translations: BTreeMap::new(),
                layers: Vec::new(),
            };

            let canonical = doc.to_canonical_json().expect("serialize");
            let parsed = LabelDocument::from_json(&canonical).expect("deserialize");
            assert_eq!(parsed, doc);
            assert_eq!(parsed.to_canonical_json().expect("re-serialize"), canonical);
        }
    }
}

#[test]
fn variables_fragments_rfid_and_translations_round_trip_bit_exact() {
    let mut variables = BTreeMap::new();
    variables.insert(
        "lot_code".to_owned(),
        VariableSpec::String {
            regex: Some("^[A-Z0-9]{4,12}$".to_owned()),
            max_length: Some(12),
        },
    );
    variables.insert(
        "net_weight_g".to_owned(),
        VariableSpec::Int {
            min: Some(1),
            max: Some(25_000),
        },
    );
    variables.insert("prod_date".to_owned(), VariableSpec::Date {});
    variables.insert("gtin".to_owned(), VariableSpec::Gs1Gtin14 {});
    variables.insert(
        "sscc_serial".to_owned(),
        VariableSpec::CounterRef {
            pool_id: "plant_fr_01_sscc".to_owned(),
        },
    );

    let mut computed = BTreeMap::new();
    computed.insert(
        "expiry_date".to_owned(),
        r#"date_add(prod_date, 30, "days")"#.to_owned(),
    );

    let mut bindings = BTreeMap::new();
    bindings.insert("country".to_owned(), r#""FR""#.to_owned());

    let fragment_ref = FragmentRef::from_str(&format!("legal_footer@{SAMPLE_COMMIT_HEX}"))
        .expect("valid fragment ref");

    let mut fr_dict = BTreeMap::new();
    fr_dict.insert("ingredients_title".to_owned(), "Ingrédients".to_owned());
    let mut en_dict = BTreeMap::new();
    en_dict.insert("ingredients_title".to_owned(), "Ingredients".to_owned());
    let mut translations = BTreeMap::new();
    translations.insert("fr".to_owned(), fr_dict);
    translations.insert("en".to_owned(), en_dict);

    for scheme in [RfidScheme::Sscc96, RfidScheme::Sgtin96, RfidScheme::RawHex] {
        let doc = LabelDocument {
            ir_version: IrVersion::V1_0,
            id: DocumentId::from_str(SAMPLE_UUID).expect("valid UUID"),
            canvas: Canvas {
                width_um: 100_000,
                height_um: 150_000,
                corner_radius_um: 2_000,
                gap_um: 3_000,
                media_type: MediaType::ThermalTransfer,
                orientation: Orientation::Deg0,
            },
            variables: variables.clone(),
            computed: computed.clone(),
            fragments: vec![FragmentInclusion {
                fragment: fragment_ref.clone(),
                alias: "footer".to_owned(),
                x_um: 5_000,
                y_um: 120_000,
                bindings: bindings.clone(),
            }],
            rfid: Some(RfidConfig {
                scheme,
                gs1_company_prefix: Some("3012345".to_owned()),
                serial_expr: "sscc_serial".to_owned(),
                verify_after_write: true,
                void_pattern_on_fail: true,
                filter_value: 0,
                lock_epc: false,
            }),
            translations: translations.clone(),
            layers: Vec::new(),
        };

        let canonical = doc.to_canonical_json().expect("serialize");
        let parsed = LabelDocument::from_json(&canonical).expect("deserialize");
        assert_eq!(parsed, doc);
        assert_eq!(parsed.to_canonical_json().expect("re-serialize"), canonical);
        assert_eq!(
            parsed.commit_id().expect("commit parsed"),
            doc.commit_id().expect("commit original")
        );
    }
}

fn sample_text_and_barcode_layers() -> Vec<Layer> {
    vec![
        Layer::RichText(RichTextLayer {
            layer_id: "ingredients_block".to_owned(),
            x_um: 5_000,
            y_um: 10_000,
            width_um: 90_000,
            height_um: 25_000,
            font_family: "NotoSans-Regular".to_owned(),
            font_size_um: 1_500,
            auto_shrink_min_um: Some(1_200),
            text_expr: "ingredients_fr".to_owned(),
            align: TextAlign::Left,
            inco_formatter: Some(IncoFormatterConfig {
                language: "fr".to_owned(),
                emphasis: AllergenEmphasis::BoldUnderline,
            }),
            rotation: Orientation::Deg0,
            reverse: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "gs1_128_lot".to_owned(),
            x_um: 5_000,
            y_um: 40_000,
            width_um: 85_000,
            height_um: 22_000,
            symbology: Barcode1dSymbology::Gs1128,
            target_module_um: 380,
            quiet_zone_modules: 10,
            show_human_readable: true,
            data_expr: None,
            gs1_elements: vec![
                Gs1Element {
                    ai: "01".to_owned(),
                    expr: "gtin".to_owned(),
                },
                Gs1Element {
                    ai: "10".to_owned(),
                    expr: "lot_code".to_owned(),
                },
            ],
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "gs1_dl_qr".to_owned(),
            x_um: 65_000,
            y_um: 70_000,
            width_um: 25_000,
            height_um: 25_000,
            symbology: Barcode2dSymbology::Gs1DigitalLinkQr,
            target_module_um: 500,
            quiet_zone_modules: 4,
            digital_link_domain: None,
            data_expr: None,
            gs1_elements: vec![Gs1Element {
                ai: "01".to_owned(),
                expr: "gtin".to_owned(),
            }],
            rotation: Orientation::Deg0,
        }),
    ]
}

fn sample_shape_graphic_and_table_layers() -> Vec<Layer> {
    vec![
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "galia_frame".to_owned(),
            x_um: 2_000,
            y_um: 2_000,
            width_um: 96_000,
            height_um: 146_000,
            stroke_um: 400,
            corner_radius_um: 1_000,
            filled: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::Line(LineLayer {
            layer_id: "header_divider".to_owned(),
            x1_um: 2_000,
            y1_um: 36_000,
            x2_um: 98_000,
            y2_um: 36_000,
            stroke_um: 300,
            ink_channel: InkChannel::Black,
        }),
        Layer::MonochromeGraphic(MonochromeGraphicLayer {
            layer_id: "ce_mark".to_owned(),
            x_um: 5_000,
            y_um: 70_000,
            width_um: 18_000,
            height_um: 12_000,
            asset_ref: "sha512:ce_mark_v1".to_owned(),
            dither_mode: DitherMode::Atkinson,
            rotation: Orientation::Deg0,
            ink_channel: InkChannel::Black,
        }),
        Layer::DynamicTable(DynamicTableLayer {
            layer_id: "pallet_manifest".to_owned(),
            x_um: 5_000,
            y_um: 100_000,
            width_um: 90_000,
            height_um: 40_000,
            source_var: "pallet_rows".to_owned(),
            row_height_um: 4_500,
            header_height_um: 5_500,
            stroke_um: 250,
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
                    width_um: 20_000,
                    align: TextAlign::Right,
                },
            ],
        }),
    ]
}

#[test]
fn all_six_normative_layer_types_round_trip_bit_exact() {
    let mut layers = sample_text_and_barcode_layers();
    layers.extend(sample_shape_graphic_and_table_layers());

    let expected_ids = [
        "ingredients_block",
        "gs1_128_lot",
        "gs1_dl_qr",
        "galia_frame",
        "header_divider",
        "ce_mark",
        "pallet_manifest",
    ];
    let actual_ids: Vec<&str> = layers.iter().map(Layer::layer_id).collect();
    assert_eq!(actual_ids, expected_ids);

    let doc = LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_str(SAMPLE_UUID).expect("valid UUID"),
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
        layers,
    };

    let canonical = doc.to_canonical_json().expect("serialize");
    let parsed = LabelDocument::from_json(&canonical).expect("deserialize");
    assert_eq!(parsed, doc);
    assert_eq!(parsed.to_canonical_json().expect("re-serialize"), canonical);
    assert_eq!(
        parsed.commit_id().expect("commit parsed"),
        doc.commit_id().expect("commit original"),
    );
}

#[test]
fn rejects_unsupported_ir_version_with_typed_error() {
    for bad_version in ["0.9", "1.2", "2.0", ""] {
        let json = format!(
            r#"{{
                "ir_version": "{bad_version}",
                "id": "{SAMPLE_UUID}",
                "canvas": {{
                    "width_um": 100000,
                    "height_um": 150000,
                    "media_type": "thermal_transfer"
                }}
            }}"#
        );

        let err = LabelDocument::from_json(&json).expect_err("wrong ir_version must fail");
        assert_eq!(
            err,
            IrError::UnsupportedIrVersion {
                version: bad_version.to_owned()
            }
        );
    }
}

#[test]
fn rejects_unknown_fields_across_document_and_nested_sections() {
    let cases = [
        // Top-level unknown field
        format!(
            r#"{{"ir_version":"1.0","id":"{SAMPLE_UUID}","canvas":{{"width_um":100000,"height_um":150000,"media_type":"thermal_transfer"}},"unexpected":true}}"#
        ),
        // Canvas unknown field
        format!(
            r#"{{"ir_version":"1.0","id":"{SAMPLE_UUID}","canvas":{{"width_um":100000,"height_um":150000,"media_type":"thermal_transfer","dpi":300}}}}"#
        ),
        // Variable unknown field
        format!(
            r#"{{"ir_version":"1.0","id":"{SAMPLE_UUID}","canvas":{{"width_um":100000,"height_um":150000,"media_type":"thermal_transfer"}},"variables":{{"lot":{{"type":"string","extra":1}}}}}}"#
        ),
        // Fragment unknown field
        format!(
            r#"{{"ir_version":"1.0","id":"{SAMPLE_UUID}","canvas":{{"width_um":100000,"height_um":150000,"media_type":"thermal_transfer"}},"fragments":[{{"fragment":"hdr@{SAMPLE_COMMIT_HEX}","alias":"hdr","x_um":0,"y_um":0,"scale":2}}]}}"#
        ),
        // RFID unknown field
        format!(
            r#"{{"ir_version":"1.0","id":"{SAMPLE_UUID}","canvas":{{"width_um":100000,"height_um":150000,"media_type":"thermal_transfer"}},"rfid":{{"scheme":"raw_hex","serial_expr":"x","power_dbm":20}}}}"#
        ),
        // RichText layer unknown field
        format!(
            r#"{{"ir_version":"1.0","id":"{SAMPLE_UUID}","canvas":{{"width_um":100000,"height_um":150000,"media_type":"thermal_transfer"}},"layers":[{{"type":"rich_text","layer_id":"t1","x_um":0,"y_um":0,"width_um":10000,"height_um":5000,"font_family":"Noto","font_size_um":1500,"text_expr":"x","bogus":1}}]}}"#
        ),
        // Barcode1d layer unknown field
        format!(
            r#"{{"ir_version":"1.0","id":"{SAMPLE_UUID}","canvas":{{"width_um":100000,"height_um":150000,"media_type":"thermal_transfer"}},"layers":[{{"type":"barcode_1d","layer_id":"b1","x_um":0,"y_um":0,"width_um":10000,"height_um":5000,"symbology":"ean13","target_module_um":330,"quiet_zone_modules":10,"bogus":1}}]}}"#
        ),
        // Line layer unknown field
        format!(
            r#"{{"ir_version":"1.0","id":"{SAMPLE_UUID}","canvas":{{"width_um":100000,"height_um":150000,"media_type":"thermal_transfer"}},"layers":[{{"type":"line","layer_id":"l1","x1_um":0,"y1_um":0,"x2_um":1000,"y2_um":0,"stroke_um":200,"bogus":1}}]}}"#
        ),
    ];

    for raw in cases {
        let err = LabelDocument::from_json(&raw).expect_err("unknown field must be rejected");
        assert!(
            matches!(err, IrError::JsonDeserialization { .. }),
            "expected JsonDeserialization, got {err:?}"
        );
    }
}

#[test]
fn rejects_invalid_orientation_and_floating_point_micrometers() {
    let bad_orientation = format!(
        r#"{{"ir_version":"1.0","id":"{SAMPLE_UUID}","canvas":{{"width_um":100000,"height_um":150000,"media_type":"thermal_transfer","orientation":45}}}}"#
    );
    assert!(matches!(
        LabelDocument::from_json(&bad_orientation),
        Err(IrError::JsonDeserialization { .. })
    ));

    let float_width = format!(
        r#"{{"ir_version":"1.0","id":"{SAMPLE_UUID}","canvas":{{"width_um":100000.5,"height_um":150000,"media_type":"thermal_transfer"}}}}"#
    );
    assert!(matches!(
        LabelDocument::from_json(&float_width),
        Err(IrError::JsonDeserialization { .. })
    ));
}

#[test]
fn one_micrometer_change_alters_commit_id() {
    let base = LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_str(SAMPLE_UUID).expect("valid UUID"),
        canvas: Canvas {
            width_um: 100_000,
            height_um: 150_000,
            corner_radius_um: 2_000,
            gap_um: 3_000,
            media_type: MediaType::DirectThermal,
            orientation: Orientation::Deg0,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: Vec::new(),
    };

    let mut shifted = base.clone();
    shifted.canvas.width_um += 1;

    assert_ne!(
        base.commit_id().expect("base commit"),
        shifted.commit_id().expect("shifted commit"),
    );
}

#[test]
fn wire_json_uses_normative_snake_case_tags() {
    let mut variables = BTreeMap::new();
    variables.insert("gtin".to_owned(), VariableSpec::Gs1Gtin14 {});

    let doc = LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_str(SAMPLE_UUID).expect("valid UUID"),
        canvas: Canvas {
            width_um: 100_000,
            height_um: 150_000,
            corner_radius_um: 0,
            gap_um: 0,
            media_type: MediaType::DieCutBicolorGhs,
            orientation: Orientation::Deg90,
        },
        variables,
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: Some(RfidConfig {
            scheme: RfidScheme::Sscc96,
            gs1_company_prefix: Some("3012345".to_owned()),
            serial_expr: "s".to_owned(),
            verify_after_write: true,
            void_pattern_on_fail: false,
            filter_value: 0,
            lock_epc: false,
        }),
        translations: BTreeMap::new(),
        layers: vec![
            Layer::Barcode1d(Barcode1dLayer {
                layer_id: "b1".to_owned(),
                x_um: 0,
                y_um: 0,
                width_um: 50_000,
                height_um: 15_000,
                symbology: Barcode1dSymbology::Gs1128,
                target_module_um: 330,
                quiet_zone_modules: 10,
                show_human_readable: true,
                data_expr: None,
                gs1_elements: Vec::new(),
                rotation: Orientation::Deg0,
            }),
            Layer::Barcode2d(Barcode2dLayer {
                layer_id: "b2".to_owned(),
                x_um: 0,
                y_um: 20_000,
                width_um: 20_000,
                height_um: 20_000,
                symbology: Barcode2dSymbology::Gs1DataMatrix,
                target_module_um: 400,
                quiet_zone_modules: 1,
                digital_link_domain: None,
                data_expr: None,
                gs1_elements: Vec::new(),
                rotation: Orientation::Deg0,
            }),
        ],
    };

    let json = doc.to_canonical_json().expect("serialize");
    for expected_token in [
        r#""media_type":"die_cut_bicolor_ghs""#,
        r#""orientation":90"#,
        r#""type":"gs1_gtin14""#,
        r#""scheme":"sscc_96""#,
        r#""type":"barcode_1d""#,
        r#""symbology":"gs1_128""#,
        r#""type":"barcode_2d""#,
        r#""symbology":"gs1_datamatrix""#,
    ] {
        assert!(
            json.contains(expected_token),
            "expected canonical JSON to contain {expected_token}, got: {json}"
        );
    }
}

const fn assert_send_sync<T: Send + Sync>() {}

const _: () = {
    assert_send_sync::<IrError>();
    assert_send_sync::<IrVersion>();
    assert_send_sync::<DocumentId>();
    assert_send_sync::<CommitId>();
    assert_send_sync::<FragmentRef>();
    assert_send_sync::<Canvas>();
    assert_send_sync::<MediaType>();
    assert_send_sync::<Orientation>();
    assert_send_sync::<VariableSpec>();
    assert_send_sync::<FragmentInclusion>();
    assert_send_sync::<RfidConfig>();
    assert_send_sync::<RfidScheme>();
    assert_send_sync::<Layer>();
    assert_send_sync::<RichTextLayer>();
    assert_send_sync::<TextAlign>();
    assert_send_sync::<IncoFormatterConfig>();
    assert_send_sync::<AllergenEmphasis>();
    assert_send_sync::<Barcode1dLayer>();
    assert_send_sync::<Barcode1dSymbology>();
    assert_send_sync::<Barcode2dLayer>();
    assert_send_sync::<Barcode2dSymbology>();
    assert_send_sync::<Gs1Element>();
    assert_send_sync::<ShapeBoxLayer>();
    assert_send_sync::<LineLayer>();
    assert_send_sync::<MonochromeGraphicLayer>();
    assert_send_sync::<DitherMode>();
    assert_send_sync::<DynamicTableLayer>();
    assert_send_sync::<TableColumn>();
    assert_send_sync::<LabelDocument>();
};
