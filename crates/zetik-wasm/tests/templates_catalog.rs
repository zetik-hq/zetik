//! CI certification suite for the 25 pre-certified industrial Zetik IR templates.

// Rust guideline compliant 2026-10-09

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value as JsonValue, json};
use zetik_expr::EvalContext;
use zetik_ir::{IrVersion, LabelDocument, Layer, MediaType};
use zetik_render::{EmptyAssetResolver, QuantizedLayer, ThermalHeadProfile, prepare_label};
use zetik_wasm::{
    IsoOpticalGrade, LabelAuditReport, audit_gs1_and_dpi_inner, compile_to_printer_lang_inner,
};

const EXPECTED_TEMPLATE_COUNT: usize = 25;
const EXPECTED_FAMILIES: [&str; 4] = [
    "logistics",
    "agrifood",
    "manufacturing",
    "chemicals-healthcare",
];

#[derive(Debug, Deserialize)]
struct LocalizedText {
    en: String,
    fr: String,
}

#[derive(Debug, Deserialize)]
struct FamilyMeta {
    id: String,
    title: LocalizedText,
    description: LocalizedText,
}

#[derive(Debug, Deserialize)]
struct TemplateEntry {
    id: String,
    family: String,
    path: String,
    title: LocalizedText,
    description: LocalizedText,
    width_mm: i64,
    height_mm: i64,
    target_dpi: u16,
    regulatory_profile: String,
    #[serde(default)]
    audit_regulatory_profile: Option<String>,
    #[serde(default)]
    validation_profile: Option<String>,
    #[serde(default)]
    reference_date: Option<String>,
    #[serde(default)]
    holiday_country: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    sample_data: JsonValue,
}

#[derive(Debug, Deserialize)]
struct CatalogManifest {
    schema_version: String,
    catalog_id: String,
    families: Vec<FamilyMeta>,
    templates: Vec<TemplateEntry>,
}

fn catalog_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates-catalog")
}

fn load_manifest() -> CatalogManifest {
    let manifest_path = catalog_root().join("manifest.json");
    let raw = fs::read_to_string(&manifest_path).unwrap_or_else(|err| {
        panic!(
            "failed to read catalog manifest at {}: {err}",
            manifest_path.display()
        )
    });
    serde_json::from_str(&raw)
        .unwrap_or_else(|err| panic!("manifest.json failed to deserialize: {err}"))
}

fn collect_template_files(dir: &Path, root: &Path, out: &mut BTreeSet<String>) {
    let entries = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("failed to read directory {}: {err}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|err| panic!("invalid directory entry: {err}"));
        let path = entry.path();
        if path.is_dir() {
            collect_template_files(&path, root, out);
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".zetik.json"))
        {
            let rel = path
                .strip_prefix(root)
                .unwrap_or_else(|err| panic!("path outside catalog root: {err}"))
                .to_string_lossy()
                .replace('\\', "/");
            out.insert(rel);
        }
    }
}

fn assert_localized_non_empty(text: &LocalizedText, context: &str) {
    assert_ne!(text.en.trim(), "", "{context}: empty EN text");
    assert_ne!(text.fr.trim(), "", "{context}: empty FR text");
}

fn verify_template_entry(root: &Path, entry: &TemplateEntry) -> zetik_ir::DocumentId {
    assert!(
        EXPECTED_FAMILIES.contains(&entry.family.as_str()),
        "template `{}` has unknown family `{}`",
        entry.id,
        entry.family
    );
    assert!(
        entry.path.starts_with(&format!("{}/", entry.family))
            && entry.path.ends_with(".zetik.json"),
        "template `{}` path `{}` must live under `{}/` and end with `.zetik.json`",
        entry.id,
        entry.path,
        entry.family
    );
    assert_localized_non_empty(&entry.title, &format!("{} title", entry.id));
    assert_localized_non_empty(&entry.description, &format!("{} description", entry.id));
    assert_ne!(
        entry.regulatory_profile.trim(),
        "",
        "{}: empty regulatory_profile",
        entry.id
    );
    assert!(
        matches!(entry.target_dpi, 203 | 300 | 600),
        "{}: unsupported target_dpi {}",
        entry.id,
        entry.target_dpi
    );
    assert!(
        entry.sample_data.is_object(),
        "{}: sample_data must be a JSON object",
        entry.id
    );
    assert!(
        !entry.tags.is_empty(),
        "{}: tags must not be empty",
        entry.id
    );

    let template_path = root.join(&entry.path);
    let doc_json = fs::read_to_string(&template_path).unwrap_or_else(|err| {
        panic!(
            "failed to read template `{}` at {}: {err}",
            entry.id,
            template_path.display()
        )
    });
    let doc = LabelDocument::from_json(&doc_json).unwrap_or_else(|err| {
        panic!(
            "template `{}` failed LabelDocument::from_json: {err}",
            entry.id
        )
    });

    // GHS/CLP bicolor templates carry IR 1.1 polygon pictograms; every other template stays 1.0.
    let expected_version = if doc.canvas.media_type == MediaType::DieCutBicolorGhs {
        IrVersion::V1_1
    } else {
        IrVersion::V1_0
    };
    assert_eq!(
        doc.ir_version, expected_version,
        "{}: unexpected ir_version",
        entry.id
    );
    assert_eq!(
        doc.canvas.width_um,
        entry.width_mm * 1_000,
        "{}: canvas.width_um must match manifest width_mm",
        entry.id
    );
    assert_eq!(
        doc.canvas.height_um,
        entry.height_mm * 1_000,
        "{}: canvas.height_um must match manifest height_mm",
        entry.id
    );
    assert!(
        !doc.variables.is_empty(),
        "{}: template must declare typed ERP variables",
        entry.id
    );
    doc.id
}

fn certify_template_grade_a(entry: &TemplateEntry, doc_json: &str, data_json: &str) {
    let mut audit_opts = json!({
        "dpi": entry.target_dpi,
        "validation_profile": entry.validation_profile.as_deref().unwrap_or("standard"),
        "reference_year": 2026
    });
    if let Some(reg) = &entry.audit_regulatory_profile {
        audit_opts["regulatory_profile"] = JsonValue::String(reg.clone());
    }
    if let Some(ref_date) = &entry.reference_date {
        audit_opts["reference_date"] = JsonValue::String(ref_date.clone());
    }
    if let Some(country) = &entry.holiday_country {
        audit_opts["holiday_country"] = JsonValue::String(country.clone());
    }

    let report_json = audit_gs1_and_dpi_inner(doc_json, data_json, &audit_opts.to_string())
        .unwrap_or_else(|err| {
            panic!(
                "template `{}` audit_gs1_and_dpi_inner failed: {err}",
                entry.id
            )
        });
    let report: LabelAuditReport = serde_json::from_str(&report_json)
        .unwrap_or_else(|err| panic!("template `{}` invalid audit JSON: {err}", entry.id));

    assert!(
        report.is_valid && report.iso_grade == IsoOpticalGrade::A,
        "template `{}` expected Grade A at {} dpi, got {:?}: render_error={:?}, ir_diags={:?}, render_diags={:?}, barcodes={:?}",
        entry.id,
        entry.target_dpi,
        report.iso_grade,
        report.render_error,
        report.ir_validation.diagnostics,
        report.render_diagnostics,
        report.barcodes
    );
    assert!(report.render_error.is_none());
    assert_eq!(report.ir_validation.error_count(), 0);
    assert_eq!(report.ir_validation.warning_count(), 0);
    assert_eq!(
        report.render_diagnostics.len(),
        0,
        "template `{}` has render diagnostics: {:?}",
        entry.id,
        report.render_diagnostics
    );
    assert!(
        !report.barcodes.is_empty(),
        "template `{}` must include at least one audited barcode",
        entry.id
    );
    for bc in &report.barcodes {
        assert_eq!(
            bc.iso_grade,
            IsoOpticalGrade::A,
            "template `{}` barcode `{}` expected Grade A",
            entry.id,
            bc.layer_id
        );
        assert!(bc.quiet_zone_valid);
        assert!(!bc.promoted_to_ceil);
    }
}

fn is_ghs_bicolor(doc_json: &str) -> bool {
    LabelDocument::from_json(doc_json)
        .is_ok_and(|doc| doc.canvas.media_type == MediaType::DieCutBicolorGhs)
}

fn verify_template_compiles(entry: &TemplateEntry, doc_json: &str, data_json: &str) {
    let bicolor = is_ghs_bicolor(doc_json);
    for target in ["zpl2", "tspl2", "pdf_a2b"] {
        let mut compile_opts = json!({
            "target": target,
            "dpi": entry.target_dpi,
            "copies": 1
        });
        if let Some(ref_date) = &entry.reference_date {
            compile_opts["reference_date"] = JsonValue::String(ref_date.clone());
        }
        if let Some(country) = &entry.holiday_country {
            compile_opts["holiday_country"] = JsonValue::String(country.clone());
        }
        if bicolor && target != "pdf_a2b" {
            // Spot-red pictograms fail closed on a single black head.
            let Err(err) =
                compile_to_printer_lang_inner(doc_json, data_json, &compile_opts.to_string())
            else {
                panic!(
                    "template `{}` printed spot red on monochrome `{target}`",
                    entry.id
                );
            };
            assert!(
                err.to_string().contains("spot"),
                "template `{}` on monochrome `{target}`: {err}",
                entry.id
            );
            compile_opts["bicolor"] = json!({ "mode": "dual_head" });
        }

        let bytes = compile_to_printer_lang_inner(doc_json, data_json, &compile_opts.to_string())
            .unwrap_or_else(|err| {
                panic!(
                    "template `{}` failed to compile to `{target}`: {err}",
                    entry.id
                )
            });
        assert!(
            !bytes.is_empty(),
            "template `{}` produced empty `{target}` output",
            entry.id
        );

        match target {
            "zpl2" => {
                let zpl = std::str::from_utf8(&bytes)
                    .unwrap_or_else(|err| panic!("template `{}` non-UTF8 ZPL: {err}", entry.id));
                assert!(zpl.contains("^XA") && zpl.contains("^XZ"));
            }
            "tspl2" => {
                let tspl = String::from_utf8_lossy(&bytes);
                assert!(tspl.contains("SIZE ") && tspl.contains("PRINT "));
            }
            "pdf_a2b" => {
                assert!(bytes.starts_with(b"%PDF-1.7"));
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn catalog_manifest_indexes_exact_25_templates_across_four_families() {
    let root = catalog_root();
    let manifest = load_manifest();

    assert_eq!(manifest.schema_version, "1.0");
    assert_ne!(manifest.catalog_id.trim(), "");

    let family_ids: Vec<&str> = manifest.families.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(family_ids, EXPECTED_FAMILIES.to_vec());
    for fam in &manifest.families {
        assert_localized_non_empty(&fam.title, &format!("family {} title", fam.id));
        assert_localized_non_empty(&fam.description, &format!("family {} description", fam.id));
    }

    assert_eq!(manifest.templates.len(), EXPECTED_TEMPLATE_COUNT);

    let mut seen_ids = BTreeSet::new();
    let mut seen_paths = BTreeSet::new();
    let mut seen_doc_uuids = BTreeSet::new();
    let mut family_counts: BTreeMap<&str, usize> = BTreeMap::new();

    for entry in &manifest.templates {
        assert!(
            seen_ids.insert(entry.id.clone()),
            "duplicate template id `{}`",
            entry.id
        );
        assert!(
            seen_paths.insert(entry.path.clone()),
            "duplicate template path `{}`",
            entry.path
        );
        *family_counts.entry(entry.family.as_str()).or_insert(0) += 1;

        let doc_id = verify_template_entry(&root, entry);
        assert!(
            seen_doc_uuids.insert(doc_id),
            "{}: duplicate LabelDocument UUID `{doc_id}`",
            entry.id
        );
    }

    for fam in EXPECTED_FAMILIES {
        assert!(
            family_counts.get(fam).copied().unwrap_or(0) > 0,
            "family `{fam}` must contain at least one template"
        );
    }

    let mut disk_files = BTreeSet::new();
    collect_template_files(&root, &root, &mut disk_files);
    assert_eq!(
        disk_files, seen_paths,
        "templates on disk must match manifest.json 1-to-1 with no orphan files"
    );
}

#[test]
fn all_25_templates_are_grade_a_certified_and_compile_to_zpl2_tspl2_and_pdf_a2b() {
    let root = catalog_root();
    let manifest = load_manifest();

    for entry in &manifest.templates {
        let doc_json = fs::read_to_string(root.join(&entry.path))
            .unwrap_or_else(|err| panic!("failed to read `{}`: {err}", entry.path));
        let data_json = serde_json::to_string(&entry.sample_data)
            .unwrap_or_else(|err| panic!("failed to serialize sample_data: {err}"));

        certify_template_grade_a(entry, &doc_json, &data_json);
        verify_template_compiles(entry, &doc_json, &data_json);
    }
}

/// Renders the parcel label for `postal_code`. Returns the text and the barcode of the postal code.
fn parcel_postal_code(postal_code: &str) -> (String, String) {
    let path = catalog_root().join("logistics/parcel-shipping.zetik.json");
    let doc_json =
        fs::read_to_string(path).unwrap_or_else(|err| panic!("read parcel template: {err}"));
    let doc = LabelDocument::from_json(&doc_json)
        .unwrap_or_else(|err| panic!("parse parcel template: {err}"));
    let data = EvalContext::new()
        .with_var("carrier", "CARRIER")
        .with_var("recipient", "RECIPIENT")
        .with_var("address", "1 EXAMPLE STREET")
        .with_var("postal_code", postal_code)
        .with_var("sscc", "337601234500004569")
        .with_var("gtin", "03760123450508")
        .with_var("parcel_seq", "1 / 1");
    let pages = prepare_label(&doc, &data, ThermalHeadProfile::Dpi203, &EmptyAssetResolver)
        .unwrap_or_else(|err| panic!("parcel label for `{postal_code}`: {err}"));

    let mut text = String::new();
    let mut barcode = String::new();
    for layer in &pages[0].layers {
        match layer {
            QuantizedLayer::RichText(layer) if layer.layer_id == "val_zip" => {
                text = layer.spans.iter().map(|span| span.text.as_str()).collect();
            }
            QuantizedLayer::Barcode1d(layer) if layer.layer_id == "bc_postal" => {
                barcode.clone_from(&layer.hri);
            }
            _ => {}
        }
    }
    (text, barcode)
}

#[test]
fn parcel_label_prints_a_postal_code_that_contains_a_space() {
    for (postal_code, text, barcode) in [
        ("SW1A 1AA", "ZIP: SW1A 1AA", "(420)SW1A1AA"),
        ("75001", "ZIP: 75001", "(420)75001"),
        ("00-950", "ZIP: 00-950", "(420)00-950"),
    ] {
        assert_eq!(
            parcel_postal_code(postal_code),
            (text.to_owned(), barcode.to_owned())
        );
    }
}

#[test]
fn catalog_covers_required_domain_profiles_and_pagination() {
    let root = catalog_root();
    let manifest = load_manifest();

    let mut paginated_count = 0usize;
    let mut inco_count = 0usize;
    let mut battery_dpp_auth_count = 0usize;
    let mut dpi_600_count = 0usize;
    let mut ghs_bicolor_count = 0usize;

    for entry in &manifest.templates {
        let doc_json = fs::read_to_string(root.join(&entry.path))
            .unwrap_or_else(|err| panic!("failed to read `{}`: {err}", entry.path));
        let doc = LabelDocument::from_json(&doc_json)
            .unwrap_or_else(|err| panic!("invalid LabelDocument `{}`: {err}", entry.id));
        let data_json = serde_json::to_string(&entry.sample_data)
            .unwrap_or_else(|err| panic!("invalid sample_data `{}`: {err}", entry.id));

        if doc
            .layers
            .iter()
            .any(|l| matches!(l, Layer::RichText(rt) if rt.inco_formatter.is_some()))
        {
            inco_count += 1;
        }
        if entry.audit_regulatory_profile.as_deref() == Some("eu_battery_passport_2027_auth_tag") {
            battery_dpp_auth_count += 1;
        }
        if entry.target_dpi == 600 {
            dpi_600_count += 1;
        }
        if doc.canvas.media_type == MediaType::DieCutBicolorGhs {
            ghs_bicolor_count += 1;
        }

        if doc
            .layers
            .iter()
            .any(|l| matches!(l, Layer::DynamicTable(_)))
        {
            let audit_opts = json!({
                "dpi": entry.target_dpi,
                "reference_date": entry.reference_date.as_deref().unwrap_or("2026-12-07"),
                "holiday_country": entry.holiday_country.as_deref().unwrap_or("FR")
            });
            let report_json =
                audit_gs1_and_dpi_inner(&doc_json, &data_json, &audit_opts.to_string())
                    .unwrap_or_else(|err| panic!("paginated audit failed: {err}"));
            let report: LabelAuditReport = serde_json::from_str(&report_json)
                .unwrap_or_else(|err| panic!("invalid audit JSON: {err}"));
            if report.page_count >= 2 {
                paginated_count += 1;
            }
        }
    }

    assert!(paginated_count >= 1);
    assert!(inco_count >= 3);
    assert!(battery_dpp_auth_count >= 1);
    assert!(dpi_600_count >= 1);
    assert!(ghs_bicolor_count >= 3);
}
