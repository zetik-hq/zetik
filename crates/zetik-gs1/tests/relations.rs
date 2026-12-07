//! Black-box integration tests for GS1 Section 4.14 inter-AI relational rules
//! and builder rejection behavior.

// Rust guideline compliant 2026-10-09

use zetik_gs1::{
    EncodedGs1, Gs1Builder, Gs1Element, Gs1Error, RelationDiagnostic, RelationViolationKind,
    validate_relations,
};

fn assert_send_sync<T: Send + Sync>() {}

fn elem(ai: &str, value: &str) -> Gs1Element {
    Gs1Element::new(ai, value).unwrap_or_else(|err| panic!("valid element ({ai}){value}: {err}"))
}

#[test]
fn public_relation_types_are_send_and_sync() {
    assert_send_sync::<RelationDiagnostic>();
    assert_send_sync::<RelationViolationKind>();
}

#[test]
fn valid_normative_combinations_produce_zero_diagnostics() {
    let empty: [RelationDiagnostic; 0] = [];

    // Retail / Sunrise 2027 / DPP unit: 01 + 17 + 10 + 21
    let retail = vec![
        elem("01", "09506000134352"),
        elem("17", "270218"),
        elem("10", "LOT42"),
        elem("21", "SER001"),
    ];
    assert_eq!(validate_relations(&retail), empty);

    // Contained trade items: 02 + 37 + 10 + 17 (valid on split pallet barcode without 00)
    let contained = vec![
        elem("02", "09506000134352"),
        elem("37", "24"),
        elem("10", "LOT42"),
        elem("17", "270218"),
    ];
    assert_eq!(validate_relations(&contained), empty);
    assert!(EncodedGs1::from_elements(contained).is_ok());

    // Logistic unit: 00 (SSCC) + 3302 (gross weight kg)
    let logistic = vec![elem("00", "006141411234567890"), elem("3302", "012500")];
    assert_eq!(validate_relations(&logistic), empty);

    // ITIP (8006) + lot (10) + serial (21)
    let itip = vec![
        elem("8006", "095060001343520102"),
        elem("10", "LOT-ITIP"),
        elem("21", "SER-ITIP"),
    ];
    assert_eq!(validate_relations(&itip), empty);

    // GSRN Recipient (8018) + SRIN (8019)
    let service = vec![elem("8018", "095060001343500019"), elem("8019", "123456")];
    assert_eq!(validate_relations(&service), empty);

    // Invoicing party GLN (415) + Payment slip reference (8020)
    let invoice = vec![elem("415", "9506000134352"), elem("8020", "INV-2026-01")];
    assert_eq!(validate_relations(&invoice), empty);
}

#[test]
fn rejects_mutually_exclusive_ai_pairs() {
    // 01 + 02
    let pair_01_02 = vec![
        elem("01", "09506000134352"),
        elem("02", "09506000134352"),
        elem("37", "12"),
    ];
    let diags = validate_relations(&pair_01_02);
    assert!(
        diags
            .iter()
            .any(|d| d.kind() == RelationViolationKind::MutuallyExclusive
                && d.ai() == "01"
                && d.related_ais().iter().any(|r| r == "02")),
        "expected MutuallyExclusive diagnostic for 01+02, got: {diags:?}"
    );
    assert!(matches!(
        EncodedGs1::from_elements(pair_01_02),
        Err(Gs1Error::RelationViolation { .. })
    ));

    // 02 + 21 (contained trade items cannot carry unit serial number)
    let pair_02_21 = vec![
        elem("02", "09506000134352"),
        elem("37", "10"),
        elem("21", "SER99"),
    ];
    let diags = validate_relations(&pair_02_21);
    assert!(
        diags
            .iter()
            .any(|d| d.kind() == RelationViolationKind::MutuallyExclusive),
        "expected MutuallyExclusive for 02+21, got: {diags:?}"
    );

    // Same parametric measure family with conflicting decimal scale: 3102 + 3103
    let pair_310 = vec![
        elem("01", "09506000134352"),
        elem("3102", "001250"),
        elem("3103", "001250"),
    ];
    let diags = validate_relations(&pair_310);
    assert!(
        diags
            .iter()
            .any(|d| d.kind() == RelationViolationKind::MutuallyExclusive
                && d.ai() == "3102"
                && d.related_ais().iter().any(|r| r == "3103")),
        "expected MutuallyExclusive for 3102+3103, got: {diags:?}"
    );

    // 420 + 421 and 8017 + 8018
    let pair_postal = vec![elem("420", "75001"), elem("421", "25075001")];
    assert!(
        validate_relations(&pair_postal)
            .iter()
            .any(|d| d.kind() == RelationViolationKind::MutuallyExclusive)
    );

    let pair_gsrn = vec![
        elem("8017", "095060001343500019"),
        elem("8018", "095060001343500019"),
    ];
    assert!(
        validate_relations(&pair_gsrn)
            .iter()
            .any(|d| d.kind() == RelationViolationKind::MutuallyExclusive)
    );
}

#[test]
fn rejects_missing_mandatory_associations_and_collects_all_diagnostics() {
    // Orphan 10 + 17 + 37 with no primary key must produce three distinct diagnostics in one pass.
    let orphan = vec![elem("10", "LOT1"), elem("17", "270218"), elem("37", "12")];
    let diags = validate_relations(&orphan);
    assert_eq!(
        diags.len(),
        3,
        "expected 3 missing association diagnostics, got: {diags:?}"
    );
    assert!(
        diags
            .iter()
            .all(|d| d.kind() == RelationViolationKind::MissingMandatoryAssociation)
    );

    // Builder rejects orphan 10
    assert!(matches!(
        Gs1Builder::new().ai("10", "LOT1").build(),
        Err(Gs1Error::RelationViolation { .. })
    ));

    // Builder rejects 37 without 02/8026
    assert!(matches!(
        Gs1Builder::new().ai("37", "12").build(),
        Err(Gs1Error::RelationViolation { .. })
    ));

    // Builder rejects 02 without 37
    assert!(matches!(
        Gs1Builder::new().ai("02", "09506000134352").build(),
        Err(Gs1Error::RelationViolation { .. })
    ));

    // 250 requires 21
    let missing_21 = vec![elem("01", "09506000134352"), elem("250", "SEC123")];
    assert!(validate_relations(&missing_21).iter().any(|d| d.kind()
        == RelationViolationKind::MissingMandatoryAssociation
        && d.ai() == "250"));

    // 3302 (logistic weight) requires 00 (SSCC)
    let missing_sscc = vec![elem("3302", "005000")];
    assert!(validate_relations(&missing_sscc).iter().any(|d| d.kind()
        == RelationViolationKind::MissingMandatoryAssociation
        && d.ai() == "3302"));

    // 8011 requires 8010, 8019 requires 8017/8018, 8020 requires 415
    assert!(
        validate_relations(&[elem("8011", "12345")])
            .iter()
            .any(|d| d.kind() == RelationViolationKind::MissingMandatoryAssociation)
    );
    assert!(
        validate_relations(&[elem("8019", "12345")])
            .iter()
            .any(|d| d.kind() == RelationViolationKind::MissingMandatoryAssociation)
    );
    assert!(
        validate_relations(&[elem("8020", "INV-1")])
            .iter()
            .any(|d| d.kind() == RelationViolationKind::MissingMandatoryAssociation)
    );
}

#[test]
fn rejects_duplicate_ais_in_builder_and_reports_diagnostic() {
    // Conflicting duplicate AI 10
    let conflicting = Gs1Builder::new()
        .ai("01", "09506000134352")
        .ai("10", "LOT-A")
        .ai("10", "LOT-B")
        .build();
    assert!(matches!(
        conflicting,
        Err(Gs1Error::DuplicateAi { ref ai }) if ai == "10"
    ));

    // Identical duplicate AI 10
    let repeated = vec![
        elem("01", "09506000134352"),
        elem("10", "LOT-A"),
        elem("10", "LOT-A"),
    ];
    let diags = validate_relations(&repeated);
    assert!(
        diags
            .iter()
            .any(|d| d.kind() == RelationViolationKind::DuplicateAi && d.ai() == "10"),
        "expected DuplicateAi diagnostic, got: {diags:?}"
    );
    assert!(matches!(
        EncodedGs1::from_elements(repeated),
        Err(Gs1Error::DuplicateAi { ref ai }) if ai == "10"
    ));
}

#[test]
fn trade_item_and_logistics_measures_enforce_section_4_14_2_associations() {
    // AI 337n (KG PER m2) is a trade-item measure requiring 01/02, not 00.
    let valid_337 = vec![elem("01", "09506000134352"), elem("3370", "000120")];
    assert!(
        validate_relations(&valid_337).is_empty(),
        "3370 with 01 must be valid"
    );
    let invalid_337_with_sscc = vec![elem("00", "006141411234567890"), elem("3370", "000120")];
    assert!(
        validate_relations(&invalid_337_with_sscc).iter().any(|d| {
            d.kind() == RelationViolationKind::MissingMandatoryAssociation && d.ai() == "3370"
        }),
        "3370 with 00 must report missing trade-item association"
    );

    // AI 353n-355n, 362n-363n, 367n-369n are logistics measures requiring 00 (SSCC), not 01.
    for logistics_ai in [
        "3530", "3540", "3550", "3620", "3630", "3670", "3680", "3690",
    ] {
        let valid_with_sscc = vec![
            elem("00", "006141411234567890"),
            elem(logistics_ai, "000100"),
        ];
        assert!(
            validate_relations(&valid_with_sscc).is_empty(),
            "{logistics_ai} with 00 must be valid"
        );
        let invalid_with_gtin = vec![elem("01", "09506000134352"), elem(logistics_ai, "000100")];
        assert!(
            validate_relations(&invalid_with_gtin).iter().any(|d| {
                d.kind() == RelationViolationKind::MissingMandatoryAssociation
                    && d.ai() == logistics_ai
            }),
            "{logistics_ai} with 01 must report missing logistics association"
        );
    }
}
