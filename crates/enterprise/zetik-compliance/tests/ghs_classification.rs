//! CLP Article 26 pictogram precedence, Article 20 signal words, and SDS input bounds.

#![expect(clippy::expect_used, reason = "integration test assertions")]

use zetik_compliance::{
    ClassifiedHazard, ComplianceError, GhsClassification, GhsDiagnostic, GhsEngine, GhsPictogram,
    SdsInput, SignalWord,
};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<GhsEngine>();
    assert_send_sync::<SdsInput>();
    assert_send_sync::<ClassifiedHazard>();
    assert_send_sync::<GhsClassification>();
    assert_send_sync::<GhsDiagnostic>();
    assert_send_sync::<GhsPictogram>();
    assert_send_sync::<SignalWord>();
};

fn sds(language: &str, hazards: &[&str]) -> SdsInput {
    SdsInput {
        substance_name: "Test substance".to_owned(),
        hazards: hazards
            .iter()
            .map(|code| ClassifiedHazard::code(*code))
            .collect(),
        precautionary_statements: Vec::new(),
        supplemental_statements: Vec::new(),
        ufi: None,
        container_volume_ml: 1_000,
        language: language.to_owned(),
    }
}

fn classify(language: &str, hazards: &[&str]) -> GhsClassification {
    GhsEngine::new()
        .classify(&sds(language, hazards))
        .expect("valid SDS input classifies")
}

fn diagnostics(input: &SdsInput) -> Vec<GhsDiagnostic> {
    match GhsEngine::new().classify(input) {
        Err(ComplianceError::GhsNonCompliant(diags)) => diags,
        other => panic!("expected GHS diagnostics, got {other:?}"),
    }
}

#[test]
fn ghs06_suppresses_ghs07() {
    let c = classify("en", &["H301", "H315", "H336"]);
    assert_eq!(c.pictograms, vec![GhsPictogram::Ghs06]);
    assert_eq!(c.signal_word, Some(SignalWord::Danger));
}

#[test]
fn ghs05_suppresses_ghs07_for_skin_and_eye_irritation_only() {
    let c = classify("en", &["H314", "H315", "H319"]);
    assert_eq!(c.pictograms, vec![GhsPictogram::Ghs05]);

    let kept = classify("en", &["H314", "H319", "H302"]);
    assert_eq!(
        kept.pictograms,
        vec![GhsPictogram::Ghs05, GhsPictogram::Ghs07],
        "GHS07 stays when it also covers acute toxicity"
    );
}

#[test]
fn ghs08_for_respiratory_sensitisation_suppresses_ghs07_for_skin_hazards() {
    let c = classify("en", &["H334", "H317", "H319"]);
    assert_eq!(c.pictograms, vec![GhsPictogram::Ghs08]);

    let other_ghs08 = classify("en", &["H351", "H317"]);
    assert_eq!(
        other_ghs08.pictograms,
        vec![GhsPictogram::Ghs07, GhsPictogram::Ghs08],
        "only respiratory sensitisation (H334) triggers the rule"
    );

    let kept = classify("en", &["H334", "H317", "H335"]);
    assert_eq!(
        kept.pictograms,
        vec![GhsPictogram::Ghs07, GhsPictogram::Ghs08],
        "GHS07 stays when it also covers respiratory irritation"
    );
}

#[test]
fn ghs01_makes_ghs02_and_ghs03_optional_unless_compulsory_together() {
    let c = classify("en", &["H201", "H225", "H271"]);
    assert_eq!(c.pictograms, vec![GhsPictogram::Ghs01]);

    let both = classify("en", &["H241"]);
    assert_eq!(
        both.pictograms,
        vec![GhsPictogram::Ghs01, GhsPictogram::Ghs02]
    );
}

#[test]
fn danger_wins_over_warning() {
    let c = classify("en", &["H315", "H318"]);
    assert_eq!(c.signal_word, Some(SignalWord::Danger));
    assert_eq!(c.signal_word_text.as_deref(), Some("Danger"));

    let warning = classify("en", &["H315", "H412"]);
    assert_eq!(warning.signal_word, Some(SignalWord::Warning));
    assert_eq!(warning.signal_word_text.as_deref(), Some("Warning"));

    let none = classify("en", &["H412", "H413"]);
    assert_eq!(none.signal_word, None);
    assert!(
        none.pictograms.is_empty(),
        "chronic aquatic 3/4 carry no pictogram"
    );
}

#[test]
fn signal_words_are_localized() {
    let expected = [
        ("fr", "Danger", "Attention"),
        ("en", "Danger", "Warning"),
        ("de", "Gefahr", "Achtung"),
        ("es", "Peligro", "Atención"),
        ("it", "Pericolo", "Attenzione"),
        ("nl", "Gevaar", "Waarschuwing"),
    ];
    for (lang, danger, warning) in expected {
        let d = classify(lang, &["H318"]);
        assert_eq!(d.signal_word_text.as_deref(), Some(danger), "{lang} danger");
        let w = classify(lang, &["H319"]);
        assert_eq!(
            w.signal_word_text.as_deref(),
            Some(warning),
            "{lang} warning"
        );
    }
}

#[test]
fn pictograms_are_sorted_and_deduplicated_deterministically() {
    let a = classify("en", &["H410", "H225", "H319", "H226", "H400"]);
    let b = classify("en", &["H400", "H319", "H226", "H410", "H225"]);
    assert_eq!(a, b, "input order does not change the classification");
    assert_eq!(
        a.pictograms,
        vec![
            GhsPictogram::Ghs02,
            GhsPictogram::Ghs07,
            GhsPictogram::Ghs09
        ]
    );
}

#[test]
fn each_pictogram_is_reachable_from_a_hazard_statement() {
    let cases = [
        ("H200", GhsPictogram::Ghs01),
        ("H220", GhsPictogram::Ghs02),
        ("H270", GhsPictogram::Ghs03),
        ("H280", GhsPictogram::Ghs04),
        ("H290", GhsPictogram::Ghs05),
        ("H300", GhsPictogram::Ghs06),
        ("H302", GhsPictogram::Ghs07),
        ("H304", GhsPictogram::Ghs08),
        ("H400", GhsPictogram::Ghs09),
    ];
    for (code, pictogram) in cases {
        assert_eq!(
            classify("en", &[code]).pictograms,
            vec![pictogram],
            "{code}"
        );
    }
}

#[test]
fn gas_cylinder_and_environment_pictograms_are_never_suppressed() {
    let c = classify("en", &["H280", "H410"]);
    assert_eq!(c.pictograms, vec![GhsPictogram::Ghs04, GhsPictogram::Ghs09]);
}

#[test]
fn category_dependent_codes_need_a_category() {
    let mut input = sds("en", &[]);
    input.hazards = vec![ClassifiedHazard::code("H228")];
    assert_eq!(
        diagnostics(&input),
        vec![GhsDiagnostic::MissingHazardCategory {
            code: "H228".to_owned()
        }]
    );

    input.hazards = vec![ClassifiedHazard::with_category("H228", "1")];
    let danger = GhsEngine::new().classify(&input).expect("category 1");
    assert_eq!(danger.signal_word, Some(SignalWord::Danger));
    assert_eq!(danger.pictograms, vec![GhsPictogram::Ghs02]);

    input.hazards = vec![ClassifiedHazard::with_category("H228", "2")];
    let warning = GhsEngine::new().classify(&input).expect("category 2");
    assert_eq!(warning.signal_word, Some(SignalWord::Warning));

    input.hazards = vec![ClassifiedHazard::with_category("H228", "7")];
    assert_eq!(
        diagnostics(&input),
        vec![GhsDiagnostic::InvalidHazardCategory {
            code: "H228".to_owned(),
            category: "7".to_owned()
        }]
    );
}

#[test]
fn unknown_codes_and_bad_bounds_are_reported_together() {
    let mut input = sds("en", &["H999"]);
    input.substance_name = String::new();
    input.precautionary_statements = vec!["P999".to_owned()];
    input.container_volume_ml = 0;
    let diags = diagnostics(&input);
    assert!(
        diags.contains(&GhsDiagnostic::UnknownStatement {
            code: "H999".to_owned()
        }),
        "{diags:?}"
    );
    assert!(
        diags.contains(&GhsDiagnostic::UnresolvedPhrase {
            code: "P999".to_owned(),
            language: "en".to_owned()
        }),
        "{diags:?}"
    );
    assert!(
        diags
            .iter()
            .any(|d| matches!(d, GhsDiagnostic::FieldOutOfBounds { field, .. } if *field == "substance_name")),
        "{diags:?}"
    );
    assert!(
        diags
            .iter()
            .any(|d| matches!(d, GhsDiagnostic::FieldOutOfBounds { field, .. } if *field == "container_volume_ml")),
        "{diags:?}"
    );
}

#[test]
fn oversized_inputs_are_rejected() {
    let mut input = sds("en", &[]);
    input.hazards = (0..200).map(|_| ClassifiedHazard::code("H315")).collect();
    input.substance_name = "x".repeat(10_000);
    let diags = diagnostics(&input);
    for field in ["hazards", "substance_name"] {
        assert!(
            diags.iter().any(
                |d| matches!(d, GhsDiagnostic::FieldOutOfBounds { field: f, .. } if *f == field)
            ),
            "{field}: {diags:?}"
        );
    }
}

#[test]
fn unsupported_language_is_a_diagnostic() {
    let input = sds("xx", &["H315"]);
    assert_eq!(
        diagnostics(&input),
        vec![GhsDiagnostic::UnsupportedLanguage {
            language: "xx".to_owned()
        }]
    );
}

#[test]
fn sds_input_deserializes_from_json_and_rejects_unknown_fields() {
    let json = r#"{
        "substance_name": "Acetone",
        "hazards": [{"code": "H225"}, {"code": "H319"}, {"code": "H336"}],
        "precautionary_statements": ["P210", "P305+P351+P338"],
        "supplemental_statements": ["EUH066"],
        "ufi": null,
        "container_volume_ml": 1000,
        "language": "fr"
    }"#;
    let input: SdsInput = serde_json::from_str(json).expect("SDS JSON");
    let c = GhsEngine::new()
        .classify(&input)
        .expect("acetone classifies");
    assert_eq!(c.pictograms, vec![GhsPictogram::Ghs02, GhsPictogram::Ghs07]);
    assert_eq!(c.signal_word_text.as_deref(), Some("Danger"));

    let bad = json.replace("\"language\"", "\"extra\": 1, \"language\"");
    assert!(serde_json::from_str::<SdsInput>(&bad).is_err());
}
