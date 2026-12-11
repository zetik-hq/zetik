//! Offline H / P / EUH phrase resolution, custom language packs, and UFI validation.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_compliance::{
    ClassifiedHazard, ComplianceError, GhsDiagnostic, GhsEngine, SdsInput, UfiDefect,
    ufi_check_character, validate_ufi,
};

fn sds(language: &str) -> SdsInput {
    SdsInput {
        substance_name: "Acetone".to_owned(),
        hazards: vec![
            ClassifiedHazard::code("H225"),
            ClassifiedHazard::code("H319"),
        ],
        precautionary_statements: vec!["P210".to_owned(), "P305+P351+P338".to_owned()],
        supplemental_statements: vec!["EUH066".to_owned()],
        ufi: None,
        container_volume_ml: 1_000,
        language: language.to_owned(),
    }
}

#[test]
fn h_p_and_euh_phrases_resolve_offline_in_six_languages() {
    let engine = GhsEngine::new();
    assert_eq!(engine.languages(), ["de", "en", "es", "fr", "it", "nl"]);
    assert_eq!(
        engine.resolve_phrase("H225", "en").as_deref(),
        Some("Highly flammable liquid and vapour.")
    );
    assert_eq!(
        engine.resolve_phrase("H225", "fr").as_deref(),
        Some("Liquide et vapeurs très inflammables.")
    );
    assert_eq!(
        engine.resolve_phrase("H225", "de").as_deref(),
        Some("Flüssigkeit und Dampf leicht entzündbar.")
    );
    for language in ["de", "en", "es", "fr", "it", "nl"] {
        let c = engine.classify(&sds(language)).expect(language);
        let codes: Vec<_> = c.hazard_phrases.iter().map(|p| p.code.as_str()).collect();
        assert_eq!(codes, ["H225", "H319"], "{language}");
        assert_eq!(c.precautionary_phrases.len(), 2, "{language}");
        assert_eq!(c.supplemental_phrases[0].code, "EUH066", "{language}");
        for phrase in c
            .hazard_phrases
            .iter()
            .chain(&c.precautionary_phrases)
            .chain(&c.supplemental_phrases)
        {
            assert!(!phrase.text.trim().is_empty(), "{language} {}", phrase.code);
        }
    }
}

#[test]
fn combined_precautionary_codes_join_their_parts() {
    let engine = GhsEngine::new();
    let joined = engine
        .resolve_phrase("P301+P330", "en")
        .expect("parts resolve");
    let p301 = engine.resolve_phrase("P301", "en").expect("P301");
    let p330 = engine.resolve_phrase("P330", "en").expect("P330");
    assert_eq!(joined, format!("{p301} {p330}"));
    assert_eq!(engine.resolve_phrase("P301+P999", "en"), None);
}

#[test]
fn a_custom_json_pack_adds_a_language_without_code_changes() {
    let pack = r#"{
        "language": "pt",
        "signal_words": {"danger": "Perigo", "warning": "Atenção"},
        "phrases": {"H225": "Líquido e vapor facilmente inflamáveis.", "H319": "Provoca irritação ocular grave."}
    }"#;
    let engine = GhsEngine::new()
        .with_language_pack(pack)
        .expect("valid pack");
    let mut input = sds("pt");
    input.precautionary_statements.clear();
    input.supplemental_statements.clear();
    let c = engine.classify(&input).expect("pt classifies");
    assert_eq!(c.signal_word_text.as_deref(), Some("Perigo"));
    assert_eq!(c.hazard_phrases[1].text, "Provoca irritação ocular grave.");
    assert_eq!(
        engine.resolve_phrase("H225", "PT").as_deref(),
        Some("Líquido e vapor facilmente inflamáveis.")
    );
}

#[test]
fn a_custom_pack_overrides_an_existing_language() {
    let pack = r#"{"language": "en", "phrases": {"EUH066": "Custom dryness text."}}"#;
    let engine = GhsEngine::new().with_language_pack(pack).expect("overlay");
    assert_eq!(
        engine.resolve_phrase("EUH066", "en").as_deref(),
        Some("Custom dryness text.")
    );
    assert!(
        engine.resolve_phrase("H225", "en").is_some(),
        "other phrases stay"
    );
}

#[test]
fn malformed_packs_are_rejected() {
    let cases = [
        "not json",
        r#"{"language": "pt", "phrases": {"H225": "x"}}"#,
        r#"{"language": "pt", "signal_words": {"danger": "a", "warning": "b"}, "phrases": {"X1": "x"}}"#,
        r#"{"language": "pt", "signal_words": {"danger": "a", "warning": "b"}, "phrases": {"H225": ""}}"#,
        r#"{"language": "en", "phrases": {}, "extra": true}"#,
        r#"{"language": "?", "phrases": {}}"#,
    ];
    for json in cases {
        assert!(
            matches!(
                GhsEngine::new().with_language_pack(json),
                Err(ComplianceError::InvalidLanguagePack(_))
            ),
            "{json}"
        );
    }
}

#[test]
fn ufi_check_character_matches_hand_worked_vectors() {
    // MOD 37-2 over fifteen zeros leaves remainder 0, so the check value is 38 mod 37 = 1.
    assert_eq!(ufi_check_character("000000000000000"), Some('1'));
    // A leading 1 doubles fifteen times modulo 37: remainder 23, check value 15 = 'F'.
    assert_eq!(ufi_check_character("100000000000000"), Some('F'));
    assert_eq!(validate_ufi("0000-0000-0000-0001"), Ok(()));
    assert_eq!(validate_ufi("1000-0000-0000-000F"), Ok(()));
}

#[test]
fn invalid_ufis_are_rejected_with_a_structured_defect() {
    assert_eq!(
        validate_ufi("1000-0000-0000-000E"),
        Err(UfiDefect::Checksum)
    );
    assert_eq!(
        validate_ufi("0000-0000-0000-0002"),
        Err(UfiDefect::Checksum)
    );
    for malformed in [
        "",
        "1000000000000000F",
        "1000-0000-0000-00F",
        "1000_0000-0000-000F",
        "1000-0000-0000-000f",
        "*000-0000-0000-0001",
        "1000-0000-0000-000F-",
    ] {
        assert_eq!(
            validate_ufi(malformed),
            Err(UfiDefect::Format),
            "{malformed}"
        );
    }

    let mut input = sds("en");
    input.ufi = Some("1000-0000-0000-000E".to_owned());
    match GhsEngine::new().classify(&input) {
        Err(ComplianceError::GhsNonCompliant(diags)) => assert_eq!(
            diags,
            vec![GhsDiagnostic::InvalidUfi {
                ufi: "1000-0000-0000-000E".to_owned(),
                defect: UfiDefect::Checksum
            }]
        ),
        other => panic!("expected an invalid UFI diagnostic, got {other:?}"),
    }

    input.ufi = Some("1000-0000-0000-000F".to_owned());
    let c = GhsEngine::new().classify(&input).expect("valid UFI");
    assert_eq!(c.ufi.as_deref(), Some("1000-0000-0000-000F"));
}

fn embedded_codes(json: &str) -> Vec<String> {
    let pack: serde_json::Value = serde_json::from_str(json).expect("pack JSON");
    pack["phrases"]
        .as_object()
        .expect("phrases object")
        .keys()
        .cloned()
        .collect()
}

#[test]
fn every_embedded_language_resolves_the_full_english_statement_set() {
    let en = embedded_codes(include_str!("../data/ghs/en.json"));
    assert!(en.len() > 200, "en carries the full CLP statement set");
    let packs = [
        ("de", include_str!("../data/ghs/de.json")),
        ("es", include_str!("../data/ghs/es.json")),
        ("fr", include_str!("../data/ghs/fr.json")),
        ("it", include_str!("../data/ghs/it.json")),
        ("nl", include_str!("../data/ghs/nl.json")),
    ];
    for (language, json) in packs {
        assert_eq!(embedded_codes(json), en, "{language}: same codes as en");
    }
    let engine = GhsEngine::new();
    for language in engine.languages() {
        for code in &en {
            assert!(
                engine.resolve_phrase(code, &language).is_some(),
                "{language} {code}"
            );
        }
    }
}

#[test]
fn custom_packs_reject_malformed_statement_codes() {
    for bad in ["", "X200", "H2", "P305+", "H20a", "EUH 014"] {
        let pack = format!(r#"{{ "language": "en", "phrases": {{ "{bad}": "text" }} }}"#);
        assert!(
            matches!(
                GhsEngine::new().with_language_pack(&pack),
                Err(ComplianceError::InvalidLanguagePack(_))
            ),
            "{bad:?}"
        );
    }
    for ok in ["H200", "H350i", "H360FD", "EUH201A", "P305+P351+P338"] {
        let pack = format!(r#"{{ "language": "en", "phrases": {{ "{ok}": "text" }} }}"#);
        let engine = GhsEngine::new().with_language_pack(&pack).expect(ok);
        assert_eq!(engine.resolve_phrase(ok, "en").as_deref(), Some("text"));
    }
}
