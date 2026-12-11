//! Integration tests for the `i64` micrometer compliance structural diff.

// Rust guideline compliant 2026-12-10

use std::collections::BTreeMap;

use zetik_compliance::{
    BoundingBoxUm, ChangeCategory, ComplianceChange, ComplianceDiff, ComplianceError,
    compliance_diff,
};
use zetik_ir::{
    AllergenEmphasis, DiffKind, DiffSection, DocumentId, FragmentDocument, FragmentInclusion,
    FragmentRef, InkChannel, IrVersion, LabelDocument, Layer, Orientation, PolygonLayer,
    RichTextLayer, TextAlign,
};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<BoundingBoxUm>();
    assert_send_sync::<ChangeCategory>();
    assert_send_sync::<ComplianceChange>();
    assert_send_sync::<ComplianceDiff>();
};

type Store = BTreeMap<FragmentRef, FragmentDocument>;

const BASE_LABEL: &str = r#"{
    "ir_version": "1.0",
    "id": "0194f1a2-7b3c-7def-8012-3456789abc00",
    "canvas": {
        "width_um": 100000,
        "height_um": 150000,
        "corner_radius_um": 2000,
        "gap_um": 3000,
        "media_type": "thermal_transfer",
        "orientation": 0
    },
    "computed": { "best_before": "date_add(produced_on, 30)" },
    "rfid": { "scheme": "sgtin_96", "gs1_company_prefix": "0614141", "serial_expr": "serial" },
    "translations": { "fr": { "allergen_header": "Allergenes" } },
    "layers": [
        {
            "type": "rich_text", "layer_id": "title",
            "x_um": 10000, "y_um": 5000, "width_um": 60000, "height_um": 8000,
            "font_family": "Liberation Sans", "font_size_um": 3000,
            "text_expr": "'Organic Oat Drink.'"
        },
        {
            "type": "rich_text", "layer_id": "ingredients",
            "x_um": 5000, "y_um": 20000, "width_um": 90000, "height_um": 30000,
            "font_family": "Liberation Sans", "font_size_um": 2000,
            "text_expr": "ingredients",
            "inco_formatter": { "language": "en", "emphasis": "bold" }
        },
        {
            "type": "line", "layer_id": "rule",
            "x1_um": 5000, "y1_um": 55000, "x2_um": 95000, "y2_um": 55000, "stroke_um": 400
        },
        {
            "type": "barcode_1d", "layer_id": "gtin_bc",
            "x_um": 10000, "y_um": 60000, "width_um": 80000, "height_um": 25000,
            "symbology": "gs1_128", "target_module_um": 330, "quiet_zone_modules": 10,
            "gs1_elements": [ { "ai": "01", "expr": "gtin" }, { "ai": "10", "expr": "lot" } ]
        }
    ]
}"#;

#[expect(clippy::expect_used, reason = "fixture parsing in tests")]
fn base() -> LabelDocument {
    LabelDocument::from_json(BASE_LABEL).expect("fixture parses")
}

#[expect(clippy::expect_used, reason = "test helper")]
fn diff(old: &LabelDocument, new: &LabelDocument) -> ComplianceDiff {
    compliance_diff(old, new, &Store::new()).expect("diff succeeds")
}

fn layer_mut<'a>(doc: &'a mut LabelDocument, id: &str) -> &'a mut Layer {
    doc.layers
        .iter_mut()
        .find(|layer| layer.layer_id() == id)
        .unwrap_or_else(|| panic!("fixture layer {id} missing"))
}

fn rich_text_mut<'a>(doc: &'a mut LabelDocument, id: &str) -> &'a mut RichTextLayer {
    match layer_mut(doc, id) {
        Layer::RichText(layer) => layer,
        _ => panic!("{id} is not rich text"),
    }
}

fn only_change(diff: &ComplianceDiff) -> &ComplianceChange {
    assert_eq!(
        diff.len(),
        1,
        "expected exactly one change, got {:#?}",
        diff.changes()
    );
    &diff.changes()[0]
}

fn bbox(x_um: i64, y_um: i64, width_um: i64, height_um: i64) -> BoundingBoxUm {
    BoundingBoxUm {
        x_um,
        y_um,
        width_um,
        height_um,
    }
}

#[test]
fn identical_revisions_produce_an_empty_diff() {
    let result = diff(&base(), &base());
    assert!(result.is_empty());
    assert_eq!(result.changed_region(), None);
}

#[test]
fn one_micrometer_shift_is_reported_with_the_exact_union_box() {
    let old = base();
    let mut new = base();
    rich_text_mut(&mut new, "title").x_um = 10_001;

    let result = diff(&old, &new);
    let change = only_change(&result);
    assert_eq!(change.category, ChangeCategory::Geometry);
    assert_eq!(change.section, DiffSection::Layers);
    assert_eq!(change.kind, DiffKind::Modified);
    assert_eq!(change.path, "layers.title.x_um");
    assert_eq!(change.layer_id.as_deref(), Some("title"));
    assert_eq!(change.before.as_deref(), Some("10000"));
    assert_eq!(change.after.as_deref(), Some("10001"));
    // Old box spans x 10000..70000, new box 10001..70001.
    assert_eq!(
        change.bounding_box,
        Some(bbox(10_000, 5_000, 60_001, 8_000))
    );
}

#[test]
fn tenth_of_a_millimeter_shift_is_reported_with_the_exact_union_box() {
    let old = base();
    let mut new = base();
    match layer_mut(&mut new, "gtin_bc") {
        Layer::Barcode1d(layer) => layer.y_um = 60_100,
        _ => panic!("gtin_bc is a 1D barcode"),
    }

    let result = diff(&old, &new);
    let change = only_change(&result);
    assert_eq!(change.category, ChangeCategory::Geometry);
    assert_eq!(change.path, "layers.gtin_bc.y_um");
    // Old box spans y 60000..85000, new box 60100..85100.
    assert_eq!(
        change.bounding_box,
        Some(bbox(10_000, 60_000, 80_000, 25_100))
    );
}

#[test]
fn line_boxes_include_half_the_stroke_on_every_side() {
    let old = base();
    let mut new = base();
    match layer_mut(&mut new, "rule") {
        Layer::Line(layer) => {
            layer.y1_um = 55_001;
            layer.y2_um = 55_001;
        }
        _ => panic!("rule is a line"),
    }

    let result = diff(&old, &new);
    assert_eq!(result.len(), 2);
    // Old: x 4800..95200, y 54800..55200. New: y 54801..55201.
    for change in result.changes() {
        assert_eq!(change.category, ChangeCategory::Geometry);
        assert_eq!(change.bounding_box, Some(bbox(4_800, 54_800, 90_400, 401)));
    }
    assert_eq!(
        result
            .changes()
            .iter()
            .map(|c| c.path.as_str())
            .collect::<Vec<_>>(),
        ["layers.rule.y1_um", "layers.rule.y2_um"]
    );
}

#[test]
fn single_punctuation_edit_is_a_text_change() {
    let old = base();
    let mut new = base();
    rich_text_mut(&mut new, "title").text_expr = "'Organic Oat Drink,'".to_owned();

    let result = diff(&old, &new);
    let change = only_change(&result);
    assert_eq!(change.category, ChangeCategory::Text);
    assert_eq!(change.path, "layers.title.text_expr");
    assert_eq!(change.before.as_deref(), Some("'Organic Oat Drink.'"));
    assert_eq!(change.after.as_deref(), Some("'Organic Oat Drink,'"));
    assert_eq!(
        change.bounding_box,
        Some(bbox(10_000, 5_000, 60_000, 8_000))
    );
}

#[test]
fn computed_formula_edit_is_a_formula_change_without_a_box() {
    let old = base();
    let mut new = base();
    new.computed.insert(
        "best_before".to_owned(),
        "date_add(produced_on, 31)".to_owned(),
    );

    let result = diff(&old, &new);
    let change = only_change(&result);
    assert_eq!(change.category, ChangeCategory::Formula);
    assert_eq!(change.section, DiffSection::Computed);
    assert_eq!(change.path, "computed.best_before");
    assert_eq!(change.before.as_deref(), Some("date_add(produced_on, 30)"));
    assert_eq!(change.after.as_deref(), Some("date_add(produced_on, 31)"));
    assert_eq!(change.layer_id, None);
    assert_eq!(change.bounding_box, None);
}

#[test]
fn allergen_emphasis_edit_is_flagged_on_the_ingredient_box() {
    let old = base();
    let mut new = base();
    if let Some(inco) = rich_text_mut(&mut new, "ingredients")
        .inco_formatter
        .as_mut()
    {
        inco.emphasis = AllergenEmphasis::Underline;
    }

    let result = diff(&old, &new);
    let change = only_change(&result);
    assert_eq!(change.category, ChangeCategory::AllergenEmphasis);
    assert_eq!(change.path, "layers.ingredients.inco_formatter.emphasis");
    assert_eq!(change.before.as_deref(), Some("bold"));
    assert_eq!(change.after.as_deref(), Some("underline"));
    assert_eq!(
        change.bounding_box,
        Some(bbox(5_000, 20_000, 90_000, 30_000))
    );
}

#[test]
fn gs1_application_identifier_edit_is_a_gs1_binding_change() {
    let old = base();
    let mut new = base();
    match layer_mut(&mut new, "gtin_bc") {
        Layer::Barcode1d(layer) => layer.gs1_elements[1].ai = "21".to_owned(),
        _ => panic!("gtin_bc is a 1D barcode"),
    }

    let result = diff(&old, &new);
    let change = only_change(&result);
    assert_eq!(change.category, ChangeCategory::Gs1Binding);
    assert_eq!(change.path, "layers.gtin_bc.gs1_elements.1.ai");
    assert_eq!(change.before.as_deref(), Some("10"));
    assert_eq!(change.after.as_deref(), Some("21"));
    assert_eq!(
        change.bounding_box,
        Some(bbox(10_000, 60_000, 80_000, 25_000))
    );
}

#[test]
fn rfid_and_translation_edits_are_classified_without_boxes() {
    let old = base();
    let mut new = base();
    if let Some(rfid) = new.rfid.as_mut() {
        rfid.serial_expr = "serial_2".to_owned();
    }
    if let Some(fr) = new.translations.get_mut("fr") {
        fr.insert("allergen_header".to_owned(), "Allergènes".to_owned());
    }

    let result = diff(&old, &new);
    assert_eq!(result.len(), 2);
    let rfid = &result.changes()[0];
    assert_eq!(rfid.category, ChangeCategory::Rfid);
    assert_eq!(rfid.path, "rfid.serial_expr");
    assert_eq!(rfid.bounding_box, None);
    let translation = &result.changes()[1];
    assert_eq!(translation.category, ChangeCategory::Translation);
    assert_eq!(translation.path, "translations.fr.allergen_header");
    assert_eq!(translation.after.as_deref(), Some("Allergènes"));
    assert_eq!(translation.bounding_box, None);
}

#[test]
fn added_layer_is_boxed_by_its_new_geometry_only() {
    let old = base();
    let mut new = base();
    new.layers.push(Layer::RichText(RichTextLayer {
        layer_id: "promo".to_owned(),
        x_um: 70_000,
        y_um: 90_000,
        width_um: 25_000,
        height_um: 6_000,
        font_family: "Liberation Sans".to_owned(),
        font_size_um: 2_000,
        auto_shrink_min_um: None,
        text_expr: "'New!'".to_owned(),
        align: TextAlign::Left,
        inco_formatter: None,
        rotation: Orientation::Deg0,
        reverse: false,
        ink_channel: InkChannel::Black,
    }));

    let result = diff(&old, &new);
    let change = only_change(&result);
    assert_eq!(change.category, ChangeCategory::LayerStructure);
    assert_eq!(change.kind, DiffKind::Added);
    assert_eq!(change.layer_id.as_deref(), Some("promo"));
    assert_eq!(
        change.bounding_box,
        Some(bbox(70_000, 90_000, 25_000, 6_000))
    );
}

#[test]
fn changed_region_is_the_union_of_every_boxed_change() {
    let old = base();
    let mut new = base();
    rich_text_mut(&mut new, "title").x_um = 10_001;
    match layer_mut(&mut new, "gtin_bc") {
        Layer::Barcode1d(layer) => layer.y_um = 60_100,
        _ => panic!("gtin_bc is a 1D barcode"),
    }
    new.computed.insert(
        "best_before".to_owned(),
        "date_add(produced_on, 31)".to_owned(),
    );

    let result = diff(&old, &new);
    assert_eq!(result.len(), 3);
    // Title spans 10000..70001 x 5000..13000; barcode 10000..90000 x 60000..85100.
    assert_eq!(
        result.changed_region(),
        Some(bbox(10_000, 5_000, 80_000, 80_100))
    );
    assert_eq!(result, diff(&old, &new), "diff output is deterministic");
}

fn doc_id(suffix: u8) -> DocumentId {
    DocumentId::from_bytes([
        0x01, 0x94, 0xf1, 0xa2, 0x7b, 0x3c, 0x7d, 0xef, 0x80, 0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc,
        suffix,
    ])
}

fn batch_fragment(text_expr: &str) -> FragmentDocument {
    FragmentDocument {
        ir_version: IrVersion::V1_0,
        id: doc_id(0x10),
        width_um: 30_000,
        height_um: 10_000,
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        layers: vec![Layer::RichText(RichTextLayer {
            layer_id: "lot".to_owned(),
            x_um: 1_000,
            y_um: 1_000,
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
        })],
    }
}

#[expect(clippy::expect_used, reason = "test helper")]
fn register(store: &mut Store, fragment: FragmentDocument) -> FragmentRef {
    let commit = fragment.commit_id().expect("fragment hashes");
    let reference = FragmentRef::new("batch-block", commit).expect("valid fragment ref");
    store.insert(reference.clone(), fragment);
    reference
}

fn with_batch(reference: FragmentRef, x_um: i64) -> LabelDocument {
    let mut doc = base();
    doc.fragments.push(FragmentInclusion {
        fragment: reference,
        alias: "batch".to_owned(),
        x_um,
        y_um: 100_000,
        bindings: BTreeMap::new(),
    });
    doc
}

#[test]
fn resolved_master_fragment_text_edit_is_located_on_the_label() {
    let mut store = Store::new();
    let v1 = register(&mut store, batch_fragment("'LOT: ' + lot"));
    let v2 = register(&mut store, batch_fragment("'LOT; ' + lot"));
    let old = with_batch(v1.clone(), 50_000);
    let new = with_batch(v2.clone(), 50_000);

    let result = compliance_diff(&old, &new, &store).expect("diff succeeds");
    assert_eq!(result.len(), 2, "{:#?}", result.changes());

    let pin = &result.changes()[0];
    assert_eq!(pin.category, ChangeCategory::MasterFragment);
    assert_eq!(pin.section, DiffSection::Fragments);
    assert_eq!(pin.path, "fragments.batch.fragment");
    assert_eq!(pin.before.as_deref(), Some(v1.to_string().as_str()));
    assert_eq!(pin.after.as_deref(), Some(v2.to_string().as_str()));
    // Resolved lot layer: fragment offset (50000, 100000) + layer origin (1000, 1000).
    assert_eq!(pin.bounding_box, Some(bbox(51_000, 101_000, 20_000, 5_000)));

    let text = &result.changes()[1];
    assert_eq!(text.category, ChangeCategory::Text);
    assert_eq!(text.path, "layers.batch/lot.text_expr");
    assert_eq!(text.layer_id.as_deref(), Some("batch/lot"));
    assert_eq!(
        text.bounding_box,
        Some(bbox(51_000, 101_000, 20_000, 5_000))
    );
}

#[test]
fn one_micrometer_fragment_offset_moves_every_resolved_layer() {
    let mut store = Store::new();
    let v1 = register(&mut store, batch_fragment("'LOT: ' + lot"));
    let old = with_batch(v1.clone(), 50_000);
    let new = with_batch(v1, 50_001);

    let result = compliance_diff(&old, &new, &store).expect("diff succeeds");
    let paths: Vec<_> = result
        .changes()
        .iter()
        .map(|c| (c.category, c.path.as_str(), c.bounding_box))
        .collect();
    let moved = Some(bbox(51_000, 101_000, 20_001, 5_000));
    assert_eq!(
        paths,
        [
            (
                ChangeCategory::MasterFragment,
                "fragments.batch.x_um",
                moved
            ),
            (ChangeCategory::Geometry, "layers.batch/lot.x_um", moved),
        ]
    );
}

#[test]
fn unresolvable_master_fragment_is_rejected() {
    let mut store = Store::new();
    let reference = register(&mut store, batch_fragment("lot"));
    let doc = with_batch(reference, 0);

    assert!(matches!(
        compliance_diff(&base(), &doc, &Store::new()),
        Err(ComplianceError::InvalidDocument(_))
    ));
}

#[test]
fn ink_channel_switch_is_its_own_category_on_the_layer_box() {
    let old = base();
    let mut new = base();
    rich_text_mut(&mut new, "title").ink_channel = InkChannel::SpotRed;

    let result = diff(&old, &new);
    let change = only_change(&result);
    assert_eq!(change.category, ChangeCategory::InkChannel);
    assert_eq!(change.category.as_str(), "ink_channel");
    assert_eq!(change.path, "layers.title.ink_channel");
    assert_eq!(change.layer_id.as_deref(), Some("title"));
    assert_eq!(
        change.bounding_box,
        Some(bbox(10_000, 5_000, 60_000, 8_000))
    );
}

#[test]
fn polygon_layer_is_boxed_by_its_vertices_padded_by_half_the_stroke() {
    let diamond = PolygonLayer::diamond(
        "ghs",
        10_000,
        20_000,
        40_000,
        40_000,
        801,
        InkChannel::SpotRed,
    );
    // Vertices span x 10000..50000, y 20000..60000; half of 801 rounds up to 401.
    assert_eq!(
        BoundingBoxUm::of_layer(&Layer::Polygon(diamond)),
        bbox(9_599, 19_599, 40_802, 40_802)
    );
}
