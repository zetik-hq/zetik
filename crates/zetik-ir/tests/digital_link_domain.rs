//! Integration tests for optional `digital_link_domain` support on `Barcode2dLayer`.

// Rust guideline compliant 2026-10-09

use zetik_ir::{
    Barcode2dSymbology, DiffEntry, DiffKind, DiffSection, LabelDocument, Layer, ValidationCode,
    ValidationProfile, ValidationSeverity, structural_diff,
};

const LEGACY_BARCODE_2D_JSON: &str = r#"{
    "ir_version": "1.0",
    "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
    "canvas": {
        "width_um": 100000,
        "height_um": 150000,
        "corner_radius_um": 2000,
        "gap_um": 3000,
        "media_type": "thermal_transfer",
        "orientation": 0
    },
    "layers": [
        {
            "type": "barcode_2d",
            "layer_id": "qr_dpp",
            "x_um": 65000,
            "y_um": 70000,
            "width_um": 25000,
            "height_um": 25000,
            "symbology": "gs1_digital_link_qr",
            "target_module_um": 500,
            "quiet_zone_modules": 4,
            "gs1_elements": [
                {
                    "ai": "01",
                    "expr": "gtin"
                }
            ],
            "rotation": 0
        }
    ]
}"#;

#[test]
fn legacy_barcode_2d_without_digital_link_domain_deserializes_and_preserves_commit_id() {
    let doc = LabelDocument::from_json(LEGACY_BARCODE_2D_JSON)
        .expect("legacy LabelDocument v1.0 without digital_link_domain must deserialize");

    let [Layer::Barcode2d(layer)] = doc.layers.as_slice() else {
        panic!("expected a single Barcode2dLayer");
    };
    assert_eq!(layer.symbology, Barcode2dSymbology::Gs1DigitalLinkQr);
    assert_eq!(layer.digital_link_domain, None);

    let canonical = doc.to_canonical_json().expect("canonical JSON");
    assert!(
        !canonical.contains("digital_link_domain"),
        "unset digital_link_domain must be omitted from canonical JSON: {canonical}"
    );

    // Independent SHA-512 over the exact pre-change canonical JSON byte representation.
    let expected_canonical = r#"{"canvas":{"corner_radius_um":2000,"gap_um":3000,"height_um":150000,"media_type":"thermal_transfer","orientation":0,"width_um":100000},"computed":{},"fragments":[],"id":"0194f1a2-7b3c-7def-8012-3456789abc01","ir_version":"1.0","layers":[{"gs1_elements":[{"ai":"01","expr":"gtin"}],"height_um":25000,"layer_id":"qr_dpp","quiet_zone_modules":4,"rotation":0,"symbology":"gs1_digital_link_qr","target_module_um":500,"type":"barcode_2d","width_um":25000,"x_um":65000,"y_um":70000}],"variables":{}}"#;
    assert_eq!(canonical, expected_canonical);

    let expected_digest = zetik_crypto::compute_content_hash(expected_canonical.as_bytes());
    let commit_id = doc.commit_id().expect("commit_id");
    assert_eq!(commit_id.as_bytes(), expected_digest.as_bytes());
}

#[test]
fn setting_or_changing_digital_link_domain_updates_canonical_json_and_commit_id() {
    let base_doc = LabelDocument::from_json(LEGACY_BARCODE_2D_JSON).expect("base document");
    let base_commit = base_doc.commit_id().expect("base commit_id");

    let with_domain_json = r#"{
        "ir_version": "1.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
        "canvas": {
            "width_um": 100000,
            "height_um": 150000,
            "corner_radius_um": 2000,
            "gap_um": 3000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "layers": [
            {
                "type": "barcode_2d",
                "layer_id": "qr_dpp",
                "x_um": 65000,
                "y_um": 70000,
                "width_um": 25000,
                "height_um": 25000,
                "symbology": "gs1_digital_link_qr",
                "target_module_um": 500,
                "quiet_zone_modules": 4,
                "digital_link_domain": "https://id.gs1.org",
                "gs1_elements": [
                    {
                        "ai": "01",
                        "expr": "gtin"
                    }
                ],
                "rotation": 0
            }
        ]
    }"#;

    let doc_a = LabelDocument::from_json(with_domain_json).expect("doc with domain");
    let [Layer::Barcode2d(layer_a)] = doc_a.layers.as_slice() else {
        panic!("expected Barcode2dLayer");
    };
    assert_eq!(
        layer_a.digital_link_domain.as_deref(),
        Some("https://id.gs1.org")
    );

    let canonical_a = doc_a.to_canonical_json().expect("canonical JSON a");
    assert!(canonical_a.contains(r#""digital_link_domain":"https://id.gs1.org""#));
    let commit_a = doc_a.commit_id().expect("commit_id a");
    assert_ne!(commit_a, base_commit);

    // Round-trip deserialization of canonical JSON preserves commit_id identically.
    let reparsed_a = LabelDocument::from_json(&canonical_a).expect("reparse canonical");
    assert_eq!(reparsed_a, doc_a);
    assert_eq!(reparsed_a.commit_id().expect("reparsed commit"), commit_a);

    // Changing digital_link_domain deterministically changes commit_id.
    let mut doc_b = doc_a.clone();
    if let Layer::Barcode2d(ref mut layer) = doc_b.layers[0] {
        layer.digital_link_domain = Some("https://dpp.example.com".to_owned());
    }
    let commit_b = doc_b.commit_id().expect("commit_id b");
    assert_ne!(commit_b, commit_a);
    assert_ne!(commit_b, base_commit);
}

#[test]
fn structural_diff_tracks_added_modified_and_removed_digital_link_domain() {
    let base = LabelDocument::from_json(LEGACY_BARCODE_2D_JSON).expect("base document");

    let mut added_doc = base.clone();
    if let Layer::Barcode2d(ref mut layer) = added_doc.layers[0] {
        layer.digital_link_domain = Some("https://id.gs1.org".to_owned());
    }

    let mut modified_doc = added_doc.clone();
    if let Layer::Barcode2d(ref mut layer) = modified_doc.layers[0] {
        layer.digital_link_domain = Some("https://dpp.example.com".to_owned());
    }

    assert_eq!(
        structural_diff(&base, &added_doc).entries(),
        &[DiffEntry {
            section: DiffSection::Layers,
            path: "layers.qr_dpp.digital_link_domain".to_owned(),
            kind: DiffKind::Added,
            before: None,
            after: Some("https://id.gs1.org".to_owned()),
        }]
    );

    assert_eq!(
        structural_diff(&added_doc, &modified_doc).entries(),
        &[DiffEntry {
            section: DiffSection::Layers,
            path: "layers.qr_dpp.digital_link_domain".to_owned(),
            kind: DiffKind::Modified,
            before: Some("https://id.gs1.org".to_owned()),
            after: Some("https://dpp.example.com".to_owned()),
        }]
    );

    assert_eq!(
        structural_diff(&modified_doc, &base).entries(),
        &[DiffEntry {
            section: DiffSection::Layers,
            path: "layers.qr_dpp.digital_link_domain".to_owned(),
            kind: DiffKind::Removed,
            before: Some("https://dpp.example.com".to_owned()),
            after: None,
        }]
    );

    assert!(structural_diff(&added_doc, &added_doc).is_empty());
}

#[test]
fn validation_accepts_unset_and_well_formed_digital_link_domains() {
    let base = LabelDocument::from_json(LEGACY_BARCODE_2D_JSON).expect("base document");
    assert!(base.validate(ValidationProfile::Standard).is_valid());

    for valid_domain in [
        "https://id.gs1.org",
        "http://id.example.local",
        "https://dpp.factory-01.example.com:8443",
        "id.gs1.org",
        "dpp.example.com:8443",
        "https://id.xn--p1ai",
    ] {
        let mut doc = base.clone();
        if let Layer::Barcode2d(ref mut layer) = doc.layers[0] {
            layer.digital_link_domain = Some(valid_domain.to_owned());
        }
        let report = doc.validate(ValidationProfile::Standard);
        assert!(
            report.is_valid(),
            "expected valid digital_link_domain {valid_domain:?} to pass, got: {:?}",
            report.diagnostics
        );
    }
}

#[test]
fn validation_rejects_empty_whitespace_and_malformed_digital_link_domains() {
    let base = LabelDocument::from_json(LEGACY_BARCODE_2D_JSON).expect("base document");
    let overlong_label = format!("{}.example.com", "a".repeat(64));
    let overlong_host = format!(
        "{}.{}.{}.{}.com",
        "a".repeat(63),
        "b".repeat(63),
        "c".repeat(63),
        "d".repeat(63)
    );

    let invalid_domains: Vec<&str> = vec![
        "",
        "   ",
        "\t\n",
        " https://id.gs1.org",
        "https://id.gs1.org ",
        "https://id.gs1.org\n",
        "https://",
        "http://",
        "://id.gs1.org",
        "ftp://id.gs1.org",
        "HTTP://id.gs1.org",
        "javascript:alert(1)",
        "https://id.gs1.org/",
        "https://id.gs1.org/01/09506000134352",
        "https://id.gs1.org?a=1",
        "https://id.gs1.org#frag",
        "https://user@id.gs1.org",
        "id.gs1.org/path",
        "localhost",
        "id..gs1.org",
        ".id.gs1.org",
        "id.gs1.org.",
        "-id.gs1.org",
        "id-.gs1.org",
        "id_gs1.org",
        "127.0.0.1",
        "id.gs1.1",
        "id.gs1.org:",
        "id.gs1.org:0",
        "id.gs1.org:080",
        "id.gs1.org:65536",
        "id.gs1.org:abc",
        "id.gs1.org:80:80",
        &overlong_label,
        &overlong_host,
    ];

    for invalid_domain in invalid_domains {
        let mut doc = base.clone();
        if let Layer::Barcode2d(ref mut layer) = doc.layers[0] {
            layer.digital_link_domain = Some(invalid_domain.to_owned());
        }
        let report = doc.validate(ValidationProfile::Standard);
        assert!(
            !report.is_valid(),
            "expected malformed digital_link_domain {invalid_domain:?} to fail validation"
        );
        assert!(
            report.diagnostics.iter().any(|diag| {
                diag.severity == ValidationSeverity::Error
                    && diag.code == ValidationCode::InvalidDigitalLinkDomain
                    && diag.layer_id.as_deref() == Some("qr_dpp")
                    && diag.path == "layers.qr_dpp.digital_link_domain"
            }),
            "expected InvalidDigitalLinkDomain diagnostic anchored to layers.qr_dpp.digital_link_domain for {invalid_domain:?}, got: {:?}",
            report.diagnostics
        );
    }
}

#[test]
fn validation_anchors_invalid_domain_on_unnamed_layer_and_collects_with_other_errors() {
    let mut doc = LabelDocument::from_json(LEGACY_BARCODE_2D_JSON).expect("base document");
    if let Layer::Barcode2d(ref mut layer) = doc.layers[0] {
        layer.layer_id.clear();
        layer.target_module_um = 100;
        layer.digital_link_domain = Some("   ".to_owned());
    }

    let report = doc.validate(ValidationProfile::Standard);
    assert!(!report.is_valid());
    assert!(
        report
            .errors()
            .any(|diag| { diag.code == ValidationCode::EmptyLayerId && diag.path == "layers[0]" })
    );
    assert!(report.errors().any(|diag| {
        diag.code == ValidationCode::BarcodeModuleTooSmall
            && diag.layer_id.is_none()
            && diag.path == "layers[0].target_module_um"
    }));
    assert!(report.errors().any(|diag| {
        diag.code == ValidationCode::InvalidDigitalLinkDomain
            && diag.layer_id.is_none()
            && diag.path == "layers[0].digital_link_domain"
    }));
}
