//! Compacting pictogram grid, CLP pictogram minimum sizes, and bicolor rendering.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use std::collections::BTreeMap;

use miniz_oxide::inflate::decompress_to_vec_zlib;
use zetik_backends::{
    BackendError, BackendTarget, BicolorMode, PreprintedSlot, PrintJobConfig, compile,
};
use zetik_compliance::{
    ClassifiedHazard, ComplianceError, GhsDiagnostic, GhsEngine, GhsPictogram, GhsPictogramGrid,
    GhsPlacement, SdsInput, minimum_pictogram_side_um,
};
use zetik_expr::EvalContext;
use zetik_ir::{
    Canvas, DocumentId, InkChannel, IrVersion, LabelDocument, Layer, MediaType, Orientation,
    ShapeBoxLayer,
};
use zetik_render::{EmptyAssetResolver, QuantizedLabel, ThermalHeadProfile, prepare_label};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<GhsPictogramGrid>();
    assert_send_sync::<GhsPlacement>();
    assert_send_sync::<zetik_compliance::MaterializedGhsLabel>();
    assert_send_sync::<zetik_compliance::ResolvedPhrase>();
    assert_send_sync::<zetik_compliance::UfiDefect>();
};

const THERMAL_TARGETS: [BackendTarget; 4] = [
    BackendTarget::Zpl2,
    BackendTarget::Tspl2,
    BackendTarget::Sbpl,
    BackendTarget::Dpl,
];

fn frame(layer_id: &str) -> Layer {
    Layer::ShapeBox(ShapeBoxLayer {
        layer_id: layer_id.to_owned(),
        x_um: 2_000,
        y_um: 2_000,
        width_um: 144_000,
        height_um: 206_000,
        stroke_um: 600,
        corner_radius_um: 0,
        filled: false,
        ink_channel: InkChannel::Black,
    })
}

/// A6 portrait bicolor GHS label with a frame and a placeholder slot.
fn document() -> LabelDocument {
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_bytes([9u8; 16]),
        canvas: Canvas {
            width_um: 148_000,
            height_um: 210_000,
            corner_radius_um: 0,
            gap_um: 3_000,
            media_type: MediaType::DieCutBicolorGhs,
            orientation: Orientation::Deg0,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: vec![frame("frame"), frame("ghs_slot"), frame("footer")],
    }
}

const GRID: GhsPictogramGrid = GhsPictogramGrid {
    x_um: 0,
    y_um: 0,
    width_um: 100_000,
    height_um: 50_000,
    diamond_um: 20_000,
    gap_um: 5_000,
};

fn origins(placements: &[GhsPlacement]) -> Vec<(i64, i64)> {
    placements.iter().map(|p| (p.x_um, p.y_um)).collect()
}

#[test]
fn layout_compacts_and_recenters_active_pictograms() {
    // Four 20 mm columns fit in 100 mm with 5 mm gaps.
    assert_eq!(GRID.capacity(), 8);
    assert_eq!(GRID.layout(&[]).expect("empty"), Vec::new());
    assert_eq!(
        origins(&GRID.layout(&[GhsPictogram::Ghs07]).expect("one")),
        [(40_000, 15_000)]
    );
    assert_eq!(
        origins(
            &GRID
                .layout(&[GhsPictogram::Ghs09, GhsPictogram::Ghs02])
                .expect("two")
        ),
        [(27_500, 15_000), (52_500, 15_000)]
    );
    let five = GRID
        .layout(&GhsPictogram::ALL[..5])
        .expect("five pictograms in two rows");
    assert_eq!(
        origins(&five),
        [
            (2_500, 2_500),
            (27_500, 2_500),
            (52_500, 2_500),
            (77_500, 2_500),
            (40_000, 27_500)
        ]
    );
    assert_eq!(five[4].pictogram, GhsPictogram::Ghs05);
}

#[test]
fn layout_is_order_independent_and_deduplicates() {
    let a = GRID
        .layout(&[
            GhsPictogram::Ghs07,
            GhsPictogram::Ghs02,
            GhsPictogram::Ghs07,
        ])
        .expect("layout");
    let b = GRID
        .layout(&[GhsPictogram::Ghs02, GhsPictogram::Ghs07])
        .expect("layout");
    assert_eq!(a, b);
}

#[test]
fn overflow_and_degenerate_grids_are_diagnostics() {
    assert_eq!(
        GRID.layout(&GhsPictogram::ALL),
        Err(GhsDiagnostic::GridOverflow {
            pictograms: 9,
            capacity: 8
        })
    );
    let degenerate = GhsPictogramGrid {
        diamond_um: 0,
        ..GRID
    };
    assert!(matches!(
        degenerate.layout(&[GhsPictogram::Ghs01]),
        Err(GhsDiagnostic::InvalidGrid { .. })
    ));
}

#[test]
fn zero_to_nine_hazards_emit_no_empty_diamond() {
    let grid = GhsPictogramGrid {
        x_um: 4_000,
        y_um: 4_000,
        width_um: 140_000,
        height_um: 140_000,
        diamond_um: 40_000,
        gap_um: 4_000,
    };
    for n in 0..=GhsPictogram::ALL.len() {
        let active = &GhsPictogram::ALL[..n];
        let layers = grid.layers(active).expect("fits");
        let polygons: Vec<_> = layers
            .iter()
            .map(|layer| match layer {
                Layer::Polygon(polygon) => polygon,
                other => panic!("pictograms are polygons, got {other:?}"),
            })
            .collect();
        let borders: Vec<_> = polygons
            .iter()
            .filter(|p| p.ink_channel == InkChannel::SpotRed)
            .collect();
        assert_eq!(borders.len(), n, "{n} hazards draw exactly {n} diamonds");
        for border in &borders {
            assert!(border.layer_id.ends_with("_border"), "{}", border.layer_id);
            assert_eq!(border.points.len(), 4, "a diamond has four vertices");
            assert!(!border.filled, "the diamond is an outline");
        }
        for pictogram in active {
            let prefix = format!("ghs_{}", pictogram.code().to_ascii_lowercase());
            let symbols = polygons
                .iter()
                .filter(|p| p.layer_id.starts_with(&format!("{prefix}_symbol_")))
                .inspect(|p| assert_eq!(p.ink_channel, InkChannel::Black, "{}", p.layer_id))
                .count();
            assert!(symbols > 0, "{pictogram} has a black symbol");
        }
        assert!(
            polygons
                .iter()
                .all(|p| matches!(p.ink_channel, InkChannel::SpotRed | InkChannel::Black)),
            "only the two label inks are used"
        );
    }
}

#[test]
fn materialize_replaces_placeholder_layers_and_upgrades_the_document() {
    let mut doc = document();
    let grid = GhsPictogramGrid {
        x_um: 10_000,
        y_um: 30_000,
        width_um: 128_000,
        height_um: 40_000,
        diamond_um: 40_000,
        gap_um: 4_000,
    };
    let placements = grid
        .materialize(&mut doc, &[GhsPictogram::Ghs02, GhsPictogram::Ghs07])
        .expect("fits");
    assert_eq!(placements.len(), 2);
    assert_eq!(doc.ir_version, IrVersion::V1_1);
    let ids: Vec<_> = doc.layers.iter().map(Layer::layer_id).collect();
    assert_eq!(ids.first(), Some(&"frame"));
    assert_eq!(ids.last(), Some(&"footer"));
    assert!(!ids.contains(&"ghs_slot"), "placeholder is replaced");
    assert!(ids.contains(&"ghs_ghs02_border") && ids.contains(&"ghs_ghs07_border"));

    let once = doc.clone();
    grid.materialize(&mut doc, &[GhsPictogram::Ghs07, GhsPictogram::Ghs02])
        .expect("re-materialize");
    assert_eq!(doc, once, "materialization is idempotent");

    grid.materialize(&mut doc, &[]).expect("no hazards");
    assert!(
        doc.layers.iter().all(|l| !l.layer_id().starts_with("ghs_")),
        "no pictogram leaves no diamond behind"
    );
}

fn sds(volume_ml: u64, hazards: &[&str]) -> SdsInput {
    SdsInput {
        substance_name: "Sodium hydroxide solution".to_owned(),
        hazards: hazards.iter().map(|c| ClassifiedHazard::code(*c)).collect(),
        precautionary_statements: vec!["P280".to_owned()],
        supplemental_statements: Vec::new(),
        ufi: None,
        container_volume_ml: volume_ml,
        language: "en".to_owned(),
    }
}

fn single(diamond_um: i64) -> GhsPictogramGrid {
    GhsPictogramGrid {
        x_um: 2_000,
        y_um: 2_000,
        width_um: 140_000,
        height_um: 140_000,
        diamond_um,
        gap_um: 2_000,
    }
}

#[test]
fn pictogram_minimum_follows_the_container_volume_bands() {
    assert_eq!(minimum_pictogram_side_um(1), 10_000);
    assert_eq!(minimum_pictogram_side_um(3_000), 10_000);
    assert_eq!(minimum_pictogram_side_um(3_001), 23_000);
    assert_eq!(minimum_pictogram_side_um(50_000), 23_000);
    assert_eq!(minimum_pictogram_side_um(50_001), 32_000);
    assert_eq!(minimum_pictogram_side_um(500_000), 32_000);
    assert_eq!(minimum_pictogram_side_um(500_001), 46_000);

    // The minimum applies to the side of the square set on a point: a diamond box of
    // side * sqrt(2). Smallest compliant boxes, worked by hand: 14143, 32527, 45255, 65054.
    let engine = GhsEngine::new();
    for (volume_ml, smallest_box_um) in [
        (3_000, 14_143),
        (50_000, 32_527),
        (500_000, 45_255),
        (10_000_000, 65_054),
    ] {
        let mut doc = document();
        engine
            .materialize(
                &sds(volume_ml, &["H319"]),
                &single(smallest_box_um),
                &mut doc,
            )
            .expect("smallest compliant pictogram");
        let mut doc = document();
        let err = engine
            .materialize(
                &sds(volume_ml, &["H319"]),
                &single(smallest_box_um - 1),
                &mut doc,
            )
            .expect_err("one micrometer too small");
        assert!(
            matches!(
                &err,
                ComplianceError::GhsNonCompliant(d) if matches!(
                    d.as_slice(),
                    [GhsDiagnostic::PictogramBelowMinimum { pictogram: GhsPictogram::Ghs07, .. }]
                )
            ),
            "{volume_ml} mL: {err:?}"
        );
        assert_eq!(
            doc,
            document(),
            "a rejected label leaves the document unchanged"
        );
    }
}

#[test]
fn symbols_stay_inside_the_red_border() {
    // On a 1000 um box, a vertex is clear of the border when its Manhattan distance from
    // the center stays within the diamond (500) minus the border stroke and a margin.
    for pictogram in GhsPictogram::ALL {
        let layers = pictogram.layers(0, 0, 1_000);
        let mut symbols = 0;
        for layer in &layers {
            let Layer::Polygon(polygon) = layer else {
                panic!("{pictogram}: non-polygon layer");
            };
            if polygon.layer_id.ends_with("_border") {
                assert_eq!(polygon.ink_channel, InkChannel::SpotRed, "{pictogram}");
                continue;
            }
            symbols += 1;
            assert_eq!(polygon.ink_channel, InkChannel::Black, "{pictogram}");
            assert!(polygon.points.len() >= 3, "{pictogram}: degenerate polygon");
            for point in &polygon.points {
                let manhattan = (point.x_um - 500).abs() + (point.y_um - 500).abs();
                assert!(
                    manhattan <= 410,
                    "{pictogram}: ({}, {}) touches the border",
                    point.x_um,
                    point.y_um
                );
            }
        }
        assert!(symbols > 0, "{pictogram}: no symbol");
    }
}

#[test]
fn undersized_pictogram_diagnostic_is_structured() {
    let mut doc = document();
    let err = GhsEngine::new()
        .materialize(&sds(3_001, &["H319"]), &single(14_142), &mut doc)
        .expect_err("too small for a 3.001 L container");
    assert_eq!(
        err,
        ComplianceError::GhsNonCompliant(vec![GhsDiagnostic::PictogramBelowMinimum {
            pictogram: GhsPictogram::Ghs07,
            side_um: 9_999,
            minimum_side_um: 23_000,
            container_volume_ml: 3_001,
        }])
    );
}

/// Materializes every pictogram (one hazard per pictogram, no precedence collapse).
fn all_pictograms_label() -> (LabelDocument, Vec<GhsPlacement>) {
    let mut doc = document();
    let grid = GhsPictogramGrid {
        x_um: 4_000,
        y_um: 4_000,
        width_um: 140_000,
        height_um: 140_000,
        diamond_um: 40_000,
        gap_um: 4_000,
    };
    let placements = grid
        .materialize(&mut doc, &GhsPictogram::ALL)
        .expect("nine pictograms fit");
    (doc, placements)
}

fn prepare(doc: &LabelDocument) -> Vec<QuantizedLabel> {
    prepare_label(
        doc,
        &EvalContext::new(),
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("prepare_label succeeds")
}

fn config(bicolor: BicolorMode) -> PrintJobConfig {
    PrintJobConfig {
        bicolor,
        ..PrintJobConfig::default()
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn inflated_streams(pdf: &[u8]) -> String {
    let mut out = String::new();
    let mut pos = 0usize;
    while let Some(rel_start) = find_subslice(&pdf[pos..], b"stream\n") {
        let data_start = pos + rel_start + b"stream\n".len();
        let Some(rel_end) = find_subslice(&pdf[data_start..], b"\nendstream") else {
            break;
        };
        if let Ok(data) = decompress_to_vec_zlib(&pdf[data_start..data_start + rel_end]) {
            out.push_str(&String::from_utf8_lossy(&data));
            out.push('\n');
        }
        pos = data_start + rel_end + b"\nendstream".len();
    }
    out
}

#[test]
fn materialized_label_renders_bicolor_pdf_a2b() {
    let (doc, _) = all_pictograms_label();
    let labels = prepare(&doc);
    let pdf = compile(&labels, BackendTarget::PdfA2b, &PrintJobConfig::default())
        .expect("PDF/A-2b prints spot red");
    let content = inflated_streams(&pdf);
    assert!(
        content.contains("0.839 0.157 0.157 RG") || content.contains("0.839 0.157 0.157 rg"),
        "diamond borders are painted in #D62828"
    );
    assert!(
        content.contains("0 0 0 RG") || content.contains("0 0 0 rg"),
        "symbols are painted in #000000"
    );
}

#[test]
fn monochrome_thermal_fails_closed_and_bicolor_modes_succeed() {
    let (doc, placements) = all_pictograms_label();
    let labels = prepare(&doc);
    let slots: Vec<PreprintedSlot> = placements
        .iter()
        .map(|p| PreprintedSlot {
            x_um: p.x_um,
            y_um: p.y_um,
            width_um: p.size_um,
            height_um: p.size_um,
        })
        .collect();
    for target in THERMAL_TARGETS {
        assert!(
            matches!(
                compile(&labels, target, &PrintJobConfig::default()),
                Err(BackendError::UnsupportedFeature { .. })
            ),
            "{target:?} monochrome must fail closed"
        );
        compile(&labels, target, &config(BicolorMode::DualHead))
            .unwrap_or_else(|e| panic!("{target:?} dual head: {e}"));
        compile(
            &labels,
            target,
            &config(BicolorMode::PreprintedStock {
                slots: slots.clone(),
            }),
        )
        .unwrap_or_else(|e| panic!("{target:?} preprinted stock: {e}"));
    }
}
