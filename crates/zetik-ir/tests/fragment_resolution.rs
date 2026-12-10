//! Integration tests for `FragmentDocument` and recursive Master Fragment resolution.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use zetik_crypto::compute_content_hash;
use zetik_ir::{
    Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology, Canvas, CommitId,
    DitherMode, DocumentId, DynamicTableLayer, FragmentDocument, FragmentInclusion, FragmentRef,
    FragmentResolver, InkChannel, IrError, IrVersion, LabelDocument, Layer, LineLayer,
    MAX_FRAGMENT_DEPTH, MediaType, MonochromeGraphicLayer, Orientation, RichTextLayer,
    ShapeBoxLayer, TableColumn, TextAlign, VariableSpec,
};

const fn assert_send_sync<T: Send + Sync>() {}

const _: () = {
    assert_send_sync::<FragmentDocument>();
    assert_send_sync::<FragmentInclusion>();
    assert_send_sync::<IrError>();
};

#[test]
fn fragment_document_parses_canonicalizes_and_hashes_sha512() {
    let raw_a = r#"{
        "layers": [
            {
                "type": "rich_text",
                "layer_id": "legal_notice",
                "x_um": 1000,
                "y_um": 2000,
                "width_um": 40000,
                "height_um": 8000,
                "font_family": "Liberation Sans",
                "font_size_um": 2000,
                "text_expr": "company_name"
            }
        ],
        "variables": {
            "company_name": { "type": "string", "max_length": 80 }
        },
        "computed": {
            "upper_company": "upper(company_name)"
        },
        "height_um": 20000,
        "width_um": 50000,
        "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
        "ir_version": "1.0"
    }"#;

    let raw_b = r#"{
        "ir_version": "1.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
        "width_um": 50000,
        "height_um": 20000,
        "computed": {
            "upper_company": "upper(company_name)"
        },
        "variables": {
            "company_name": { "max_length": 80, "type": "string" }
        },
        "layers": [
            {
                "text_expr": "company_name",
                "font_size_um": 2000,
                "font_family": "Liberation Sans",
                "height_um": 8000,
                "width_um": 40000,
                "y_um": 2000,
                "x_um": 1000,
                "layer_id": "legal_notice",
                "type": "rich_text"
            }
        ]
    }"#;

    let frag_a = FragmentDocument::from_json(raw_a).expect("valid FragmentDocument A");
    let frag_b = FragmentDocument::from_json(raw_b).expect("valid FragmentDocument B");

    assert_eq!(frag_a, frag_b);
    assert_eq!(frag_a.ir_version, IrVersion::V1_0);
    assert_eq!(
        frag_a.id,
        "0194f1a2-7b3c-7def-8012-3456789abc01"
            .parse::<DocumentId>()
            .expect("valid UUID")
    );
    assert_eq!(frag_a.width_um, 50_000);
    assert_eq!(frag_a.height_um, 20_000);
    assert_eq!(MAX_FRAGMENT_DEPTH, 16);

    let canonical_a = frag_a
        .to_canonical_json()
        .expect("canonical JSON for fragment A");
    let canonical_b = frag_b
        .to_canonical_json()
        .expect("canonical JSON for fragment B");
    assert_eq!(canonical_a, canonical_b);

    let commit_a = frag_a.commit_id().expect("commit_id for fragment A");
    let commit_b = frag_b.commit_id().expect("commit_id for fragment B");
    assert_eq!(commit_a, commit_b);
    assert_eq!(
        commit_a,
        CommitId::from(compute_content_hash(canonical_a.as_bytes()))
    );
}

#[test]
fn fragment_document_rejects_canvas_rfid_and_unsupported_ir_version() {
    let with_canvas = r#"{
        "ir_version": "1.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
        "width_um": 50000,
        "height_um": 20000,
        "canvas": {
            "width_um": 50000,
            "height_um": 20000,
            "corner_radius_um": 0,
            "gap_um": 2000,
            "media_type": "direct_thermal",
            "orientation": 0
        }
    }"#;
    assert!(matches!(
        FragmentDocument::from_json(with_canvas),
        Err(IrError::JsonDeserialization { .. })
    ));

    let with_rfid = r#"{
        "ir_version": "1.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
        "width_um": 50000,
        "height_um": 20000,
        "rfid": {
            "scheme": "sgtin_96",
            "data_expr": "gtin"
        }
    }"#;
    assert!(matches!(
        FragmentDocument::from_json(with_rfid),
        Err(IrError::JsonDeserialization { .. })
    ));

    let bad_version = r#"{
        "ir_version": "2.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
        "width_um": 50000,
        "height_um": 20000
    }"#;
    assert_eq!(
        FragmentDocument::from_json(bad_version),
        Err(IrError::UnsupportedIrVersion {
            version: "2.0".to_owned(),
        })
    );

    // Keep imports active for subsequent slices.
    let _ = (
        BTreeMap::<FragmentRef, FragmentDocument>::new(),
        core::marker::PhantomData::<(LabelDocument, VariableSpec, &dyn FragmentResolver)>,
    );
}

fn sample_canvas() -> Canvas {
    Canvas {
        width_um: 100_000,
        height_um: 150_000,
        corner_radius_um: 2_000,
        gap_um: 3_000,
        media_type: MediaType::ThermalTransfer,
        orientation: Orientation::Deg0,
    }
}

fn doc_id(suffix: u8) -> DocumentId {
    DocumentId::from_bytes([
        0x01, 0x94, 0xf1, 0xa2, 0x7b, 0x3c, 0x7d, 0xef, 0x80, 0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc,
        suffix,
    ])
}

fn base_label(fragments: Vec<FragmentInclusion>, layers: Vec<Layer>) -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: doc_id(0x00),
        canvas: sample_canvas(),
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments,
        rfid: None,
        translations: BTreeMap::new(),
        layers,
    }
}

fn empty_fragment(suffix: u8) -> FragmentDocument {
    FragmentDocument {
        ir_version: IrVersion::V1_0,
        id: doc_id(suffix),
        width_um: 40_000,
        height_um: 20_000,
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        layers: Vec::new(),
    }
}

fn rich_text(layer_id: &str, x_um: i64, y_um: i64, text_expr: &str) -> Layer {
    Layer::RichText(RichTextLayer {
        layer_id: layer_id.to_owned(),
        x_um,
        y_um,
        width_um: 20_000,
        height_um: 5_000,
        font_family: "Liberation Sans".to_owned(),
        font_size_um: 2_000,
        auto_shrink_min_um: None,
        text_expr: text_expr.to_owned(),
        align: TextAlign::Left,
        inco_formatter: None,
        rotation: Orientation::Deg0,
        reverse: false,
        ink_channel: InkChannel::Black,
    })
}

fn register_fragment(
    store: &mut BTreeMap<FragmentRef, FragmentDocument>,
    logical_id: &str,
    fragment: FragmentDocument,
) -> Result<FragmentRef, IrError> {
    let commit = fragment.commit_id()?;
    let frag_ref = FragmentRef::new(logical_id, commit)?;
    store.insert(frag_ref.clone(), fragment);
    Ok(frag_ref)
}

fn all_seven_layers() -> Vec<Layer> {
    vec![
        rich_text("title", 300, 400, "'Certified'"),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "ean".to_owned(),
            x_um: 1_000,
            y_um: 2_000,
            width_um: 25_000,
            height_um: 10_000,
            symbology: Barcode1dSymbology::Ean13,
            target_module_um: 330,
            quiet_zone_modules: 10,
            show_human_readable: true,
            data_expr: Some("'3017620422003'".to_owned()),
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "dm".to_owned(),
            x_um: 500,
            y_um: 600,
            width_um: 12_000,
            height_um: 12_000,
            symbology: Barcode2dSymbology::Gs1DataMatrix,
            target_module_um: 500,
            quiet_zone_modules: 2,
            digital_link_domain: None,
            data_expr: None,
            gs1_elements: Vec::new(),
            rotation: Orientation::Deg0,
        }),
        Layer::ShapeBox(ShapeBoxLayer {
            layer_id: "frame".to_owned(),
            x_um: 100,
            y_um: 200,
            width_um: 30_000,
            height_um: 15_000,
            stroke_um: 250,
            corner_radius_um: 0,
            filled: false,
            ink_channel: InkChannel::Black,
        }),
        Layer::Line(LineLayer {
            layer_id: "rule".to_owned(),
            x1_um: 100,
            y1_um: 200,
            x2_um: 9_100,
            y2_um: 200,
            stroke_um: 200,
            ink_channel: InkChannel::Black,
        }),
        Layer::MonochromeGraphic(MonochromeGraphicLayer {
            layer_id: "logo".to_owned(),
            x_um: 700,
            y_um: 800,
            width_um: 8_000,
            height_um: 8_000,
            asset_ref: "eu-leaf".to_owned(),
            dither_mode: DitherMode::Threshold,
            rotation: Orientation::Deg0,
            ink_channel: InkChannel::Black,
        }),
        Layer::DynamicTable(DynamicTableLayer {
            layer_id: "grid".to_owned(),
            x_um: 900,
            y_um: 1_100,
            width_um: 20_000,
            height_um: 10_000,
            source_var: "rows".to_owned(),
            row_height_um: 3_000,
            header_height_um: 3_500,
            stroke_um: 150,
            columns: vec![TableColumn {
                header: "SKU".to_owned(),
                field: "sku".to_owned(),
                width_um: 10_000,
                align: TextAlign::Left,
            }],
        }),
    ]
}

#[test]
fn resolves_nested_fragments_with_cumulative_offsets_and_deterministic_layer_ids() {
    let mut store = BTreeMap::new();

    let mut inner = empty_fragment(0x02);
    inner.layers = all_seven_layers();
    let inner_ref = register_fragment(&mut store, "badge-v1", inner).expect("register inner");

    let mut outer = empty_fragment(0x01);
    outer.layers = vec![rich_text("heading", 1_000, 500, "'Header'")];
    outer.fragments = vec![FragmentInclusion {
        fragment: inner_ref,
        alias: "badge".to_owned(),
        x_um: 2_500,
        y_um: 1_500,
        bindings: BTreeMap::new(),
    }];
    let outer_ref = register_fragment(&mut store, "header-v1", outer).expect("register outer");

    let doc = base_label(
        vec![FragmentInclusion {
            fragment: outer_ref,
            alias: "header".to_owned(),
            x_um: 10_000,
            y_um: 5_000,
            bindings: BTreeMap::new(),
        }],
        vec![rich_text("root_title", 2_000, 3_000, "'Root'")],
    );

    let resolved = doc.resolve_fragments(&store).expect("resolution succeeds");
    assert_eq!(resolved.fragments, []);
    assert_eq!(resolved.canvas, doc.canvas);

    let ids: Vec<&str> = resolved.layers.iter().map(Layer::layer_id).collect();
    assert_eq!(
        ids,
        vec![
            "root_title",
            "header/heading",
            "header/badge/title",
            "header/badge/ean",
            "header/badge/dm",
            "header/badge/frame",
            "header/badge/rule",
            "header/badge/logo",
            "header/badge/grid",
        ]
    );

    match &resolved.layers[0] {
        Layer::RichText(l) => assert_eq!((l.x_um, l.y_um), (2_000, 3_000)),
        other => panic!("unexpected layer: {other:?}"),
    }
    match &resolved.layers[1] {
        Layer::RichText(l) => assert_eq!((l.x_um, l.y_um), (11_000, 5_500)),
        other => panic!("unexpected layer: {other:?}"),
    }
    match &resolved.layers[2] {
        Layer::RichText(l) => assert_eq!((l.x_um, l.y_um), (12_800, 6_900)),
        other => panic!("unexpected layer: {other:?}"),
    }
    match &resolved.layers[3] {
        Layer::Barcode1d(l) => assert_eq!((l.x_um, l.y_um), (13_500, 8_500)),
        other => panic!("unexpected layer: {other:?}"),
    }
    match &resolved.layers[4] {
        Layer::Barcode2d(l) => assert_eq!((l.x_um, l.y_um), (13_000, 7_100)),
        other => panic!("unexpected layer: {other:?}"),
    }
    match &resolved.layers[5] {
        Layer::ShapeBox(l) => assert_eq!((l.x_um, l.y_um), (12_600, 6_700)),
        other => panic!("unexpected layer: {other:?}"),
    }
    match &resolved.layers[6] {
        Layer::Line(l) => assert_eq!(
            (l.x1_um, l.y1_um, l.x2_um, l.y2_um),
            (12_600, 6_700, 21_600, 6_700)
        ),
        other => panic!("unexpected layer: {other:?}"),
    }
    match &resolved.layers[7] {
        Layer::MonochromeGraphic(l) => assert_eq!((l.x_um, l.y_um), (13_200, 7_300)),
        other => panic!("unexpected layer: {other:?}"),
    }
    match &resolved.layers[8] {
        Layer::DynamicTable(l) => assert_eq!((l.x_um, l.y_um), (13_400, 7_600)),
        other => panic!("unexpected layer: {other:?}"),
    }
}

#[test]
fn rejects_i64_coordinate_overflow_during_fragment_translation() {
    let mut store = BTreeMap::new();
    let mut frag = empty_fragment(0x10);
    frag.layers = vec![rich_text("overflow_text", i64::MAX - 5, 0, "'x'")];
    let frag_ref = register_fragment(&mut store, "overflow-frag", frag).expect("register frag");

    let doc = base_label(
        vec![FragmentInclusion {
            fragment: frag_ref,
            alias: "ovf".to_owned(),
            x_um: 10,
            y_um: 0,
            bindings: BTreeMap::new(),
        }],
        Vec::new(),
    );

    assert_eq!(
        doc.resolve_fragments(&store),
        Err(IrError::CoordinateOverflow {
            layer_id: "ovf/overflow_text".to_owned(),
        })
    );
}

fn synthetic_ref(logical_id: &str, seed: u8) -> Result<FragmentRef, IrError> {
    FragmentRef::new(logical_id, CommitId::from_bytes([seed; 64]))
}

#[test]
fn detects_direct_and_indirect_fragment_cycles() {
    let ref_a = synthetic_ref("frag-a", 0x0a).expect("valid ref A");
    let mut frag_a = empty_fragment(0x20);
    frag_a.fragments = vec![FragmentInclusion {
        fragment: ref_a.clone(),
        alias: "self_loop".to_owned(),
        x_um: 0,
        y_um: 0,
        bindings: BTreeMap::new(),
    }];

    let mut direct_store = BTreeMap::new();
    direct_store.insert(ref_a.clone(), frag_a);

    let direct_doc = base_label(
        vec![FragmentInclusion {
            fragment: ref_a.clone(),
            alias: "a".to_owned(),
            x_um: 0,
            y_um: 0,
            bindings: BTreeMap::new(),
        }],
        Vec::new(),
    );

    assert_eq!(
        direct_doc.resolve_fragments(&direct_store),
        Err(IrError::FragmentCycleDetected {
            cycle: vec![ref_a.clone(), ref_a.clone()],
        })
    );

    let ref_b = synthetic_ref("frag-b", 0x0b).expect("valid ref B");
    let ref_c = synthetic_ref("frag-c", 0x0c).expect("valid ref C");

    let mut cycle_a = empty_fragment(0x21);
    cycle_a.fragments = vec![FragmentInclusion {
        fragment: ref_b.clone(),
        alias: "b".to_owned(),
        x_um: 0,
        y_um: 0,
        bindings: BTreeMap::new(),
    }];
    let mut cycle_b = empty_fragment(0x22);
    cycle_b.fragments = vec![FragmentInclusion {
        fragment: ref_c.clone(),
        alias: "c".to_owned(),
        x_um: 0,
        y_um: 0,
        bindings: BTreeMap::new(),
    }];
    let mut cycle_c = empty_fragment(0x23);
    cycle_c.fragments = vec![FragmentInclusion {
        fragment: ref_a.clone(),
        alias: "back_to_a".to_owned(),
        x_um: 0,
        y_um: 0,
        bindings: BTreeMap::new(),
    }];

    let mut indirect_store = BTreeMap::new();
    indirect_store.insert(ref_a.clone(), cycle_a);
    indirect_store.insert(ref_b.clone(), cycle_b);
    indirect_store.insert(ref_c.clone(), cycle_c);

    assert_eq!(
        direct_doc.resolve_fragments(&indirect_store),
        Err(IrError::FragmentCycleDetected {
            cycle: vec![ref_a.clone(), ref_b, ref_c, ref_a],
        })
    );
}

#[test]
fn allows_diamond_dag_without_false_cycle_detection() {
    let mut store = BTreeMap::new();

    let mut leaf = empty_fragment(0x30);
    leaf.layers = vec![rich_text("mark", 100, 200, "'EU'")];
    let leaf_ref = register_fragment(&mut store, "leaf", leaf).expect("register leaf");

    let mut left = empty_fragment(0x31);
    left.fragments = vec![FragmentInclusion {
        fragment: leaf_ref.clone(),
        alias: "shared".to_owned(),
        x_um: 1_000,
        y_um: 0,
        bindings: BTreeMap::new(),
    }];
    let left_ref = register_fragment(&mut store, "left", left).expect("register left");

    let mut right = empty_fragment(0x32);
    right.fragments = vec![FragmentInclusion {
        fragment: leaf_ref,
        alias: "shared".to_owned(),
        x_um: 2_000,
        y_um: 0,
        bindings: BTreeMap::new(),
    }];
    let right_ref = register_fragment(&mut store, "right", right).expect("register right");

    let doc = base_label(
        vec![
            FragmentInclusion {
                fragment: left_ref,
                alias: "l".to_owned(),
                x_um: 500,
                y_um: 0,
                bindings: BTreeMap::new(),
            },
            FragmentInclusion {
                fragment: right_ref,
                alias: "r".to_owned(),
                x_um: 5_000,
                y_um: 0,
                bindings: BTreeMap::new(),
            },
        ],
        Vec::new(),
    );

    let resolved = doc.resolve_fragments(&store).expect("diamond DAG succeeds");
    let ids: Vec<&str> = resolved.layers.iter().map(Layer::layer_id).collect();
    assert_eq!(ids, vec!["l/shared/mark", "r/shared/mark"]);
}

#[test]
fn rejects_missing_fragment_with_typed_error() {
    let store = BTreeMap::<FragmentRef, FragmentDocument>::new();
    let missing_ref = synthetic_ref("missing-legal", 0x99).expect("valid missing ref");
    let doc = base_label(
        vec![FragmentInclusion {
            fragment: missing_ref.clone(),
            alias: "legal".to_owned(),
            x_um: 0,
            y_um: 0,
            bindings: BTreeMap::new(),
        }],
        Vec::new(),
    );

    assert_eq!(
        doc.resolve_fragments(&store),
        Err(IrError::FragmentNotFound {
            fragment: missing_ref,
        })
    );
}

#[test]
fn enforces_nesting_depth_boundary_16_succeeds_and_17_fails() {
    let build_chain = |depth: usize| {
        let mut store = BTreeMap::new();
        let mut leaf = empty_fragment(0x40);
        leaf.layers = vec![rich_text("leaf", 0, 0, "'deep'")];
        let mut child_ref =
            register_fragment(&mut store, &format!("level-{depth}"), leaf).expect("register leaf");
        let deepest_ref = child_ref.clone();

        for level in (1..depth).rev() {
            let mut parent = empty_fragment(0x40 + u8::try_from(level).expect("level fits in u8"));
            parent.fragments = vec![FragmentInclusion {
                fragment: child_ref,
                alias: format!("d{}", level + 1),
                x_um: 100,
                y_um: 200,
                bindings: BTreeMap::new(),
            }];
            child_ref = register_fragment(&mut store, &format!("level-{level}"), parent)
                .expect("register level");
        }

        let doc = base_label(
            vec![FragmentInclusion {
                fragment: child_ref,
                alias: "d1".to_owned(),
                x_um: 100,
                y_um: 200,
                bindings: BTreeMap::new(),
            }],
            Vec::new(),
        );
        (doc, store, deepest_ref)
    };

    let (doc_16, store_16, _) = build_chain(MAX_FRAGMENT_DEPTH);
    let resolved_16 = doc_16
        .resolve_fragments(&store_16)
        .expect("depth 16 must succeed");
    assert_eq!(resolved_16.layers.len(), 1);
    match &resolved_16.layers[0] {
        Layer::RichText(layer) => {
            assert_eq!(
                layer.layer_id,
                "d1/d2/d3/d4/d5/d6/d7/d8/d9/d10/d11/d12/d13/d14/d15/d16/leaf"
            );
            assert_eq!((layer.x_um, layer.y_um), (1_600, 3_200));
        }
        other => panic!("unexpected layer: {other:?}"),
    }

    let (doc_17, store_17, deepest_17) = build_chain(MAX_FRAGMENT_DEPTH + 1);
    assert_eq!(
        doc_17.resolve_fragments(&store_17),
        Err(IrError::FragmentMaxDepthExceeded {
            max_depth: MAX_FRAGMENT_DEPTH,
            fragment: deepest_17,
        })
    );
}

#[test]
fn merges_matching_shared_variables_and_computed_expressions() {
    let mut store = BTreeMap::new();

    let company_spec = VariableSpec::String {
        regex: None,
        max_length: Some(80),
    };
    let country_spec = VariableSpec::String {
        regex: Some("^[A-Z]{2}$".to_owned()),
        max_length: Some(2),
    };

    let mut frag_ok = empty_fragment(0x60);
    frag_ok
        .variables
        .insert("company_name".to_owned(), company_spec.clone());
    frag_ok
        .variables
        .insert("country".to_owned(), country_spec.clone());
    frag_ok
        .computed
        .insert("upper_company".to_owned(), "upper(company_name)".to_owned());
    let frag_ok_ref = register_fragment(&mut store, "legal-ok", frag_ok).expect("register ok");

    let mut doc = base_label(
        vec![FragmentInclusion {
            fragment: frag_ok_ref,
            alias: "legal".to_owned(),
            x_um: 0,
            y_um: 0,
            bindings: BTreeMap::new(),
        }],
        Vec::new(),
    );
    doc.variables
        .insert("company_name".to_owned(), company_spec.clone());
    doc.computed
        .insert("upper_company".to_owned(), "upper(company_name)".to_owned());

    let resolved = doc
        .resolve_fragments(&store)
        .expect("identical specs merge");
    assert_eq!(resolved.variables.get("company_name"), Some(&company_spec));
    assert_eq!(resolved.variables.get("country"), Some(&country_spec));
    assert_eq!(
        resolved.computed.get("upper_company").map(String::as_str),
        Some("upper(company_name)")
    );
}

#[test]
fn rejects_shared_variable_and_computed_conflicts() {
    let mut store = BTreeMap::new();
    let company_spec = VariableSpec::String {
        regex: None,
        max_length: Some(80),
    };

    let mut frag_constraint_conflict = empty_fragment(0x61);
    frag_constraint_conflict.variables.insert(
        "company_name".to_owned(),
        VariableSpec::String {
            regex: None,
            max_length: Some(40),
        },
    );
    let constraint_ref =
        register_fragment(&mut store, "legal-constraint", frag_constraint_conflict)
            .expect("register constraint conflict");
    let mut doc_constraint = base_label(
        vec![FragmentInclusion {
            fragment: constraint_ref,
            alias: "legal".to_owned(),
            x_um: 0,
            y_um: 0,
            bindings: BTreeMap::new(),
        }],
        Vec::new(),
    );
    doc_constraint
        .variables
        .insert("company_name".to_owned(), company_spec.clone());
    assert_eq!(
        doc_constraint.resolve_fragments(&store),
        Err(IrError::VariableConflict {
            name: "company_name".to_owned(),
        })
    );

    let mut frag_type_conflict = empty_fragment(0x62);
    frag_type_conflict.variables.insert(
        "company_name".to_owned(),
        VariableSpec::Int {
            min: Some(0),
            max: None,
        },
    );
    let type_ref =
        register_fragment(&mut store, "legal-type", frag_type_conflict).expect("register type");
    let mut doc_type = base_label(
        vec![FragmentInclusion {
            fragment: type_ref,
            alias: "legal".to_owned(),
            x_um: 0,
            y_um: 0,
            bindings: BTreeMap::new(),
        }],
        Vec::new(),
    );
    doc_type
        .variables
        .insert("company_name".to_owned(), company_spec);
    assert_eq!(
        doc_type.resolve_fragments(&store),
        Err(IrError::VariableConflict {
            name: "company_name".to_owned(),
        })
    );

    let mut frag_computed_conflict = empty_fragment(0x63);
    frag_computed_conflict
        .computed
        .insert("upper_company".to_owned(), "lower(company_name)".to_owned());
    let computed_ref = register_fragment(&mut store, "legal-computed", frag_computed_conflict)
        .expect("register computed");
    let mut doc_computed = base_label(
        vec![FragmentInclusion {
            fragment: computed_ref,
            alias: "legal".to_owned(),
            x_um: 0,
            y_um: 0,
            bindings: BTreeMap::new(),
        }],
        Vec::new(),
    );
    doc_computed
        .computed
        .insert("upper_company".to_owned(), "upper(company_name)".to_owned());
    assert_eq!(
        doc_computed.resolve_fragments(&store),
        Err(IrError::ComputedConflict {
            name: "upper_company".to_owned(),
        })
    );
}

fn is_valid_dsl_identifier(ident: &str) -> bool {
    let mut bytes = ident.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn bound_badge_fragment() -> FragmentDocument {
    let str_spec = VariableSpec::String {
        regex: None,
        max_length: Some(64),
    };
    let mut badge = empty_fragment(0x70);
    badge.variables.insert("title".to_owned(), str_spec.clone());
    badge.variables.insert("rows".to_owned(), str_spec);
    badge.computed.insert(
        "upper_title".to_owned(),
        "upper(title) + \" title 'title'\"".to_owned(),
    );
    badge.layers = vec![
        rich_text("caption", 100, 100, "title + ' title' + title_suffix"),
        Layer::Barcode1d(Barcode1dLayer {
            layer_id: "code1d".to_owned(),
            x_um: 100,
            y_um: 200,
            width_um: 20_000,
            height_um: 5_000,
            symbology: Barcode1dSymbology::Gs1128,
            target_module_um: 300,
            quiet_zone_modules: 10,
            show_human_readable: true,
            data_expr: Some("title".to_owned()),
            gs1_elements: vec![zetik_ir::Gs1Element {
                ai: "10".to_owned(),
                expr: "upper(title)".to_owned(),
            }],
            rotation: Orientation::Deg0,
        }),
        Layer::Barcode2d(Barcode2dLayer {
            layer_id: "code2d".to_owned(),
            x_um: 100,
            y_um: 300,
            width_um: 12_000,
            height_um: 12_000,
            symbology: Barcode2dSymbology::Gs1DataMatrix,
            target_module_um: 500,
            quiet_zone_modules: 2,
            digital_link_domain: None,
            data_expr: Some("title".to_owned()),
            gs1_elements: vec![zetik_ir::Gs1Element {
                ai: "21".to_owned(),
                expr: "title".to_owned(),
            }],
            rotation: Orientation::Deg0,
        }),
        Layer::DynamicTable(DynamicTableLayer {
            layer_id: "grid".to_owned(),
            x_um: 100,
            y_um: 400,
            width_um: 20_000,
            height_um: 10_000,
            source_var: "rows".to_owned(),
            row_height_um: 3_000,
            header_height_um: 3_500,
            stroke_um: 150,
            columns: vec![TableColumn {
                header: "SKU".to_owned(),
                field: "sku".to_owned(),
                width_um: 10_000,
                align: TextAlign::Left,
            }],
        }),
    ];
    badge
}

#[test]
fn honors_per_inclusion_bindings_and_rewrites_expressions_to_valid_identifiers() {
    let mut store = BTreeMap::new();
    let badge_ref =
        register_fragment(&mut store, "badge", bound_badge_fragment()).expect("register badge");

    let mut single_doc = base_label(
        vec![FragmentInclusion {
            fragment: badge_ref,
            alias: "left-side".to_owned(),
            x_um: 0,
            y_um: 0,
            bindings: BTreeMap::from([
                ("title".to_owned(), "\"Left\"".to_owned()),
                ("rows".to_owned(), "erp_rows".to_owned()),
            ]),
        }],
        Vec::new(),
    );
    single_doc.variables.insert(
        "title".to_owned(),
        VariableSpec::Int {
            min: Some(1),
            max: Some(99),
        },
    );

    let resolved = single_doc
        .resolve_fragments(&store)
        .expect("per-inclusion bindings resolve cleanly");
    assert_eq!(
        resolved.variables.get("title"),
        Some(&VariableSpec::Int {
            min: Some(1),
            max: Some(99),
        })
    );

    let title_key = resolved
        .computed
        .iter()
        .find_map(|(k, v)| (v == "\"Left\"").then_some(k.as_str()))
        .expect("synthetic computed key for bound title");
    let rows_key = resolved
        .computed
        .iter()
        .find_map(|(k, v)| (v == "erp_rows").then_some(k.as_str()))
        .expect("synthetic computed key for bound rows");
    assert!(
        is_valid_dsl_identifier(title_key),
        "synthetic key `{title_key}` must be a valid DSL identifier"
    );
    assert!(
        is_valid_dsl_identifier(rows_key),
        "synthetic key `{rows_key}` must be a valid DSL identifier"
    );
    assert_eq!(
        resolved.computed.get("upper_title").map(String::as_str),
        Some(format!("upper({title_key}) + \" title 'title'\"").as_str())
    );

    match &resolved.layers[0] {
        Layer::RichText(l) => {
            assert_eq!(
                l.text_expr,
                format!("{title_key} + ' title' + title_suffix")
            );
        }
        other => panic!("unexpected layer: {other:?}"),
    }
    match &resolved.layers[1] {
        Layer::Barcode1d(l) => {
            assert_eq!(l.data_expr.as_deref(), Some(title_key));
            assert_eq!(l.gs1_elements[0].expr, format!("upper({title_key})"));
        }
        other => panic!("unexpected layer: {other:?}"),
    }
    match &resolved.layers[2] {
        Layer::Barcode2d(l) => {
            assert_eq!(l.data_expr.as_deref(), Some(title_key));
            assert_eq!(l.gs1_elements[0].expr, title_key);
        }
        other => panic!("unexpected layer: {other:?}"),
    }
    match &resolved.layers[3] {
        Layer::DynamicTable(l) => {
            assert_eq!(l.source_var, rows_key);
        }
        other => panic!("unexpected layer: {other:?}"),
    }
}

#[test]
fn distinct_inclusions_get_distinct_binding_keys_and_unknown_bindings_fail() {
    let mut store = BTreeMap::new();
    let mut simple_badge = empty_fragment(0x75);
    simple_badge.variables.insert(
        "title".to_owned(),
        VariableSpec::String {
            regex: None,
            max_length: Some(32),
        },
    );
    simple_badge.layers = vec![rich_text("caption", 100, 100, "title")];
    let simple_ref =
        register_fragment(&mut store, "simple-badge", simple_badge).expect("register simple");
    let two_doc = base_label(
        vec![
            FragmentInclusion {
                fragment: simple_ref.clone(),
                alias: "left".to_owned(),
                x_um: 0,
                y_um: 0,
                bindings: BTreeMap::from([("title".to_owned(), "\"Left\"".to_owned())]),
            },
            FragmentInclusion {
                fragment: simple_ref.clone(),
                alias: "right".to_owned(),
                x_um: 50_000,
                y_um: 0,
                bindings: BTreeMap::from([("title".to_owned(), "\"Right\"".to_owned())]),
            },
        ],
        Vec::new(),
    );
    let resolved_two = two_doc
        .resolve_fragments(&store)
        .expect("two inclusions resolve cleanly");
    let left_key = match &resolved_two.layers[0] {
        Layer::RichText(l) => l.text_expr.as_str(),
        other => panic!("unexpected layer: {other:?}"),
    };
    let right_key = match &resolved_two.layers[1] {
        Layer::RichText(l) => l.text_expr.as_str(),
        other => panic!("unexpected layer: {other:?}"),
    };
    assert_ne!(left_key, right_key);
    assert!(is_valid_dsl_identifier(left_key));
    assert!(is_valid_dsl_identifier(right_key));
    assert_eq!(
        resolved_two.computed.get(left_key).map(String::as_str),
        Some("\"Left\"")
    );
    assert_eq!(
        resolved_two.computed.get(right_key).map(String::as_str),
        Some("\"Right\"")
    );

    let doc_unknown_binding = base_label(
        vec![FragmentInclusion {
            fragment: simple_ref,
            alias: "bad".to_owned(),
            x_um: 0,
            y_um: 0,
            bindings: BTreeMap::from([("nonexistent".to_owned(), "'x'".to_owned())]),
        }],
        Vec::new(),
    );
    assert_eq!(
        doc_unknown_binding.resolve_fragments(&store),
        Err(IrError::UnknownFragmentBinding {
            alias: "bad".to_owned(),
            variable: "nonexistent".to_owned(),
        })
    );
}

#[test]
fn nested_bound_variables_inherit_scope_and_still_check_conflicts() {
    let mut store = BTreeMap::new();
    let title_spec = VariableSpec::String {
        regex: None,
        max_length: Some(32),
    };

    let mut inner = empty_fragment(0x71);
    inner
        .variables
        .insert("title".to_owned(), title_spec.clone());
    inner.layers = vec![rich_text("inner_txt", 0, 0, "upper(title)")];
    let inner_ref = register_fragment(&mut store, "inner-bound", inner).expect("register inner");

    let mut outer = empty_fragment(0x72);
    outer
        .variables
        .insert("title".to_owned(), title_spec.clone());
    outer.fragments = vec![FragmentInclusion {
        fragment: inner_ref,
        alias: "inner".to_owned(),
        x_um: 0,
        y_um: 0,
        bindings: BTreeMap::new(),
    }];
    let outer_ref = register_fragment(&mut store, "outer-bound", outer).expect("register outer");

    let doc_nested_bound = base_label(
        vec![FragmentInclusion {
            fragment: outer_ref,
            alias: "outer".to_owned(),
            x_um: 0,
            y_um: 0,
            bindings: BTreeMap::from([("title".to_owned(), "\"BoundOnce\"".to_owned())]),
        }],
        Vec::new(),
    );
    let resolved_nested = doc_nested_bound
        .resolve_fragments(&store)
        .expect("nested bound variable resolves cleanly");
    assert!(!resolved_nested.variables.contains_key("title"));
    let outer_key = resolved_nested
        .computed
        .iter()
        .find_map(|(k, v)| (v == "\"BoundOnce\"").then_some(k.as_str()))
        .expect("outer bound key in computed");
    assert!(is_valid_dsl_identifier(outer_key));
    match &resolved_nested.layers[0] {
        Layer::RichText(l) => assert_eq!(l.text_expr, format!("upper({outer_key})")),
        other => panic!("unexpected layer: {other:?}"),
    }

    let mut inner_bad = empty_fragment(0x73);
    inner_bad.variables.insert(
        "title".to_owned(),
        VariableSpec::Int {
            min: None,
            max: None,
        },
    );
    let inner_bad_ref =
        register_fragment(&mut store, "inner-bad-bound", inner_bad).expect("register inner bad");

    let mut outer_bad = empty_fragment(0x74);
    outer_bad.variables.insert("title".to_owned(), title_spec);
    outer_bad.fragments = vec![FragmentInclusion {
        fragment: inner_bad_ref,
        alias: "inner".to_owned(),
        x_um: 0,
        y_um: 0,
        bindings: BTreeMap::new(),
    }];
    let outer_bad_ref =
        register_fragment(&mut store, "outer-bad-bound", outer_bad).expect("register outer bad");
    let doc_nested_conflict = base_label(
        vec![FragmentInclusion {
            fragment: outer_bad_ref,
            alias: "outer".to_owned(),
            x_um: 0,
            y_um: 0,
            bindings: BTreeMap::from([("title".to_owned(), "'BoundOnce'".to_owned())]),
        }],
        Vec::new(),
    );
    assert_eq!(
        doc_nested_conflict.resolve_fragments(&store),
        Err(IrError::VariableConflict {
            name: "title".to_owned(),
        })
    );
}

struct CustomResolver {
    inner: BTreeMap<FragmentRef, FragmentDocument>,
}

impl FragmentResolver for CustomResolver {
    fn resolve(&self, reference: &FragmentRef) -> Result<Option<FragmentDocument>, IrError> {
        Ok(self.inner.get(reference).cloned())
    }
}

#[test]
fn supports_custom_fragment_resolver_implementations() {
    let mut inner = BTreeMap::new();
    let mut frag = empty_fragment(0x90);
    frag.layers = vec![rich_text("custom_layer", 500, 600, "'ok'")];
    let frag_ref = register_fragment(&mut inner, "custom-frag", frag).expect("register custom");

    let store = CustomResolver { inner };
    let doc = base_label(
        vec![FragmentInclusion {
            fragment: frag_ref,
            alias: "custom".to_owned(),
            x_um: 1_000,
            y_um: 2_000,
            bindings: BTreeMap::new(),
        }],
        Vec::new(),
    );

    let resolved = doc
        .resolve_fragments(&store)
        .expect("custom resolver resolves fragment");
    assert_eq!(resolved.layers.len(), 1);
    assert_eq!(resolved.layers[0].layer_id(), "custom/custom_layer");
}

#[test]
fn rejects_invalid_fragment_aliases_and_duplicate_resolved_layer_ids() {
    let mut store = BTreeMap::new();
    let mut frag = empty_fragment(0x80);
    frag.layers = vec![rich_text("dup", 0, 0, "'x'")];
    let frag_ref = register_fragment(&mut store, "simple", frag).expect("register simple");

    for bad_alias in ["", "a/b", "has space"] {
        let doc = base_label(
            vec![FragmentInclusion {
                fragment: frag_ref.clone(),
                alias: bad_alias.to_owned(),
                x_um: 0,
                y_um: 0,
                bindings: BTreeMap::new(),
            }],
            Vec::new(),
        );
        assert_eq!(
            doc.resolve_fragments(&store),
            Err(IrError::InvalidFragmentAlias {
                alias: bad_alias.to_owned(),
            })
        );
    }

    let doc_dup = base_label(
        vec![
            FragmentInclusion {
                fragment: frag_ref.clone(),
                alias: "same".to_owned(),
                x_um: 0,
                y_um: 0,
                bindings: BTreeMap::new(),
            },
            FragmentInclusion {
                fragment: frag_ref,
                alias: "same".to_owned(),
                x_um: 1_000,
                y_um: 0,
                bindings: BTreeMap::new(),
            },
        ],
        Vec::new(),
    );
    assert_eq!(
        doc_dup.resolve_fragments(&store),
        Err(IrError::DuplicateLayerId {
            layer_id: "same/dup".to_owned(),
        })
    );
}
