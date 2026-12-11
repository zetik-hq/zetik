//! The BS 5609 GHS / CLP catalog templates carry the engine's own pictogram layers.
//!
//! Each template is re-materialized from its sample SDS and must equal the file on disk.
//! Set `ZETIK_BLESS_GHS_TEMPLATES=1` to rewrite the files after an engine change.

// Rust guideline compliant 2026-12-10

use std::fs;
use std::path::PathBuf;

use zetik_compliance::{ClassifiedHazard, GhsEngine, GhsPictogram, GhsPictogramGrid, SdsInput};
use zetik_ir::{InkChannel, IrVersion, LabelDocument, Layer, MediaType};

struct Template {
    path: &'static str,
    substance_name: &'static str,
    hazards: &'static [&'static str],
    container_volume_ml: u64,
    grid: GhsPictogramGrid,
    pictograms: &'static [GhsPictogram],
}

const TEMPLATES: [Template; 3] = [
    Template {
        path: "chemicals-healthcare/ghs-clp-bottle-1l.zetik.json",
        substance_name: "Acetone",
        hazards: &["H225", "H319", "H336"],
        container_volume_ml: 1_000,
        grid: GhsPictogramGrid {
            x_um: 4_000,
            y_um: 24_000,
            width_um: 42_000,
            height_um: 20_000,
            diamond_um: 20_000,
            gap_um: 2_000,
        },
        pictograms: &[GhsPictogram::Ghs02, GhsPictogram::Ghs07],
    },
    Template {
        path: "chemicals-healthcare/ghs-clp-jerrycan-20l.zetik.json",
        substance_name: "Alkaline CIP cleaner",
        hazards: &["H290", "H314"],
        container_volume_ml: 20_000,
        grid: GhsPictogramGrid {
            x_um: 6_000,
            y_um: 27_000,
            width_um: 34_000,
            height_um: 34_000,
            diamond_um: 34_000,
            gap_um: 2_000,
        },
        pictograms: &[GhsPictogram::Ghs05],
    },
    Template {
        path: "chemicals-healthcare/ghs-clp-drum-200l.zetik.json",
        substance_name: "Isopropyl alcohol",
        hazards: &["H225", "H319", "H336"],
        container_volume_ml: 200_000,
        grid: GhsPictogramGrid {
            x_um: 8_000,
            y_um: 33_000,
            width_um: 96_000,
            height_um: 46_000,
            diamond_um: 46_000,
            gap_um: 4_000,
        },
        pictograms: &[GhsPictogram::Ghs02, GhsPictogram::Ghs07],
    },
];

fn catalog_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../templates-catalog")
        .join(relative)
}

fn sds(template: &Template) -> SdsInput {
    SdsInput {
        substance_name: template.substance_name.to_owned(),
        hazards: template
            .hazards
            .iter()
            .map(|&code| ClassifiedHazard::code(code))
            .collect(),
        precautionary_statements: Vec::new(),
        supplemental_statements: Vec::new(),
        ufi: None,
        container_volume_ml: template.container_volume_ml,
        language: "en".to_owned(),
    }
}

#[test]
fn ghs_catalog_templates_match_the_engine_output() {
    let bless = std::env::var_os("ZETIK_BLESS_GHS_TEMPLATES").is_some();
    let engine = GhsEngine::new();
    for template in &TEMPLATES {
        let path = catalog_path(template.path);
        let raw = fs::read_to_string(&path).expect("template file");
        let stored = LabelDocument::from_json(&raw).expect(template.path);
        let mut doc = stored.clone();
        let label = engine
            .materialize(&sds(template), &template.grid, &mut doc)
            .expect(template.path);
        assert_eq!(
            label.classification.pictograms, template.pictograms,
            "{}",
            template.path
        );
        if bless {
            let mut json = serde_json::to_string_pretty(&doc).expect("serialize template");
            json.push('\n');
            fs::write(&path, json).expect("write template");
            continue;
        }
        assert_eq!(
            doc, stored,
            "{}: stale pictograms, rerun with ZETIK_BLESS_GHS_TEMPLATES=1",
            template.path
        );
    }
}

#[test]
fn ghs_catalog_templates_are_bicolor_with_no_placeholder_slot() {
    for template in &TEMPLATES {
        let raw = fs::read_to_string(catalog_path(template.path)).expect("template file");
        let doc = LabelDocument::from_json(&raw).expect(template.path);
        assert_eq!(doc.ir_version, IrVersion::V1_1, "{}", template.path);
        assert_eq!(
            doc.canvas.media_type,
            MediaType::DieCutBicolorGhs,
            "{}",
            template.path
        );
        let mut borders = 0;
        for layer in doc
            .layers
            .iter()
            .filter(|l| l.layer_id().starts_with("ghs_"))
        {
            let Layer::Polygon(polygon) = layer else {
                panic!("{}: placeholder `{}`", template.path, layer.layer_id());
            };
            if polygon.ink_channel == InkChannel::SpotRed {
                borders += 1;
            }
        }
        assert_eq!(borders, template.pictograms.len(), "{}", template.path);
    }
}
