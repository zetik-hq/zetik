//! Public-seam integration tests for the EU INCO 1169/2011 14-allergen formatter.

// Rust guideline compliant 2026-10-09

use zetik_expr::{AllergenLanguage, EvalContext, SpanStyle, StyledSpan, format_eu_inco_allergens};

const fn assert_send_sync<T: Send + Sync>() {}

const _: () = {
    assert_send_sync::<AllergenLanguage>();
    assert_send_sync::<SpanStyle>();
    assert_send_sync::<StyledSpan>();
    assert_send_sync::<EvalContext>();
};

#[derive(Debug, Clone, Copy)]
enum AllergenFamily {
    GlutenCereals,
    Crustaceans,
    Eggs,
    Fish,
    Peanuts,
    Soybeans,
    Milk,
    TreeNuts,
    Celery,
    Mustard,
    Sesame,
    Sulphites,
    Lupin,
    Molluscs,
}

impl AllergenFamily {
    const COUNT: usize = 14;
}

fn reconstruct(spans: &[StyledSpan]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

fn emphasized_texts(spans: &[StyledSpan]) -> Vec<&str> {
    spans
        .iter()
        .filter(|s| s.style == SpanStyle::AllergenEmphasis)
        .map(|s| s.text.as_str())
        .collect()
}

#[test]
fn empty_input_returns_no_spans() {
    let ctx = EvalContext::new();
    let spans = format_eu_inco_allergens("", AllergenLanguage::Fr, &ctx);
    assert_eq!(spans, Vec::<StyledSpan>::new());
}

#[test]
fn preserves_exact_casing_punctuation_parentheses_and_percentages() {
    let ctx = EvalContext::new();
    let input =
        "Ingrédients : Eau, Farine de BLÉ (42,5%), Crème fraîche (12%), ŒUFS frais, sel (1%).";
    let spans = format_eu_inco_allergens(input, AllergenLanguage::Fr, &ctx);

    assert_eq!(reconstruct(&spans), input);
    assert_eq!(
        emphasized_texts(&spans),
        vec!["Farine de BLÉ", "Crème fraîche", "ŒUFS"]
    );
    // Adjacent spans must never share the same style.
    for pair in spans.windows(2) {
        assert_ne!(pair[0].style, pair[1].style);
    }
}

#[test]
fn nfkd_decomposed_accents_match_and_preserve_combining_marks() {
    let ctx = EvalContext::new();
    // NFD decomposed "e\u{0301}peautre" and "cre\u{0300}me"
    let input = "Farine d'e\u{0301}peautre, cre\u{0300}me, eau";
    let spans = format_eu_inco_allergens(input, AllergenLanguage::Fr, &ctx);

    assert_eq!(reconstruct(&spans), input);
    assert_eq!(
        emphasized_texts(&spans),
        vec!["e\u{0301}peautre", "cre\u{0300}me"]
    );
}

#[test]
fn language_code_and_from_str_round_trip() {
    assert_eq!(AllergenLanguage::ALL.len(), 6);
    for lang in AllergenLanguage::ALL {
        let code = lang.code();
        let parsed: AllergenLanguage = code.parse().expect("valid language code");
        assert_eq!(parsed, lang);
        let lower_parsed: AllergenLanguage = code
            .to_lowercase()
            .parse()
            .expect("case-insensitive language code");
        assert_eq!(lower_parsed, lang);
    }
    assert!("JP".parse::<AllergenLanguage>().is_err());
}

// Each tuple is (language, family, ingredient_text, expected_highlighted_token).
const ALL_FAMILY_VECTORS: &[(AllergenLanguage, AllergenFamily, &str, &str)] = &[
    // French (FR) — all 14 families
    (
        AllergenLanguage::Fr,
        AllergenFamily::GlutenCereals,
        "eau, blé, sel",
        "blé",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Crustaceans,
        "eau, crevettes (10%), sel",
        "crevettes",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Eggs,
        "eau, œufs, sel",
        "œufs",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Fish,
        "eau, saumon fumé, sel",
        "saumon",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Peanuts,
        "huile d'arachide, sel",
        "huile d'arachide",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Soybeans,
        "eau, lécithine de soja, sel",
        "lécithine de soja",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Milk,
        "eau, lactosérum, sel",
        "lactosérum",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::TreeNuts,
        "sucre, noisettes (15%), cacao",
        "noisettes",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Celery,
        "bouillon, céleri-rave, sel",
        "céleri-rave",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Mustard,
        "vinaigre, moutarde de Dijon",
        "moutarde",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Sesame,
        "huile de sésame, sel",
        "huile de sésame",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Sulphites,
        "vin blanc (sulfites, E220)",
        "sulfites",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Lupin,
        "eau, farine de lupin, sel",
        "farine de lupin",
    ),
    (
        AllergenLanguage::Fr,
        AllergenFamily::Molluscs,
        "sauce, moules, calamar",
        "moules",
    ),
    // English (EN) — all 14 families
    (
        AllergenLanguage::En,
        AllergenFamily::GlutenCereals,
        "water, barley malt, salt",
        "barley",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Crustaceans,
        "water, prawns (12%), salt",
        "prawns",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Eggs,
        "water, egg yolk, salt",
        "egg yolk",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Fish,
        "water, anchovies, salt",
        "anchovies",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Peanuts,
        "roasted peanuts (20%), salt",
        "peanuts",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Soybeans,
        "emulsifier: soy lecithin",
        "soy lecithin",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Milk,
        "water, whey powder, salt",
        "whey",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::TreeNuts,
        "sugar, pistachios (8%), cocoa",
        "pistachios",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Celery,
        "stock, celeriac, salt",
        "celeriac",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Mustard,
        "vinegar, mustard seeds, salt",
        "mustard seeds",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Sesame,
        "toasted sesame oil, salt",
        "sesame oil",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Sulphites,
        "preservative: sulphur dioxide (E220)",
        "sulphur dioxide",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Lupin,
        "water, lupin flour, salt",
        "lupin flour",
    ),
    (
        AllergenLanguage::En,
        AllergenFamily::Molluscs,
        "garlic, mussels, oysters",
        "mussels",
    ),
    // German (DE) — all 14 families
    (
        AllergenLanguage::De,
        AllergenFamily::GlutenCereals,
        "Wasser, Dinkel, Salz",
        "Dinkel",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Crustaceans,
        "Wasser, Garnelen (10%), Salz",
        "Garnelen",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Eggs,
        "Wasser, Eigelb, Salz",
        "Eigelb",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Fish,
        "Wasser, Lachs, Salz",
        "Lachs",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Peanuts,
        "geröstete Erdnüsse, Salz",
        "Erdnüsse",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Soybeans,
        "Wasser, Soja, Salz",
        "Soja",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Milk,
        "Wasser, Molke, Salz",
        "Molke",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::TreeNuts,
        "Zucker, Mandeln (12%), Kakao",
        "Mandeln",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Celery,
        "Brühe, Sellerie, Salz",
        "Sellerie",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Mustard,
        "Essig, Senf, Salz",
        "Senf",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Sesame,
        "gerösteter Sesam, Salz",
        "Sesam",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Sulphites,
        "Konservierungsstoff: Schwefeldioxid",
        "Schwefeldioxid",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Lupin,
        "Wasser, Lupinen, Salz",
        "Lupinen",
    ),
    (
        AllergenLanguage::De,
        AllergenFamily::Molluscs,
        "Sauce, Muscheln, Salz",
        "Muscheln",
    ),
    // Spanish (ES) — all 14 families
    (
        AllergenLanguage::Es,
        AllergenFamily::GlutenCereals,
        "agua, trigo, sal",
        "trigo",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Crustaceans,
        "agua, gambas (15%), sal",
        "gambas",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Eggs,
        "agua, huevo, sal",
        "huevo",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Fish,
        "agua, atún, sal",
        "atún",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Peanuts,
        "aceite de cacahuete, sal",
        "cacahuete",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Soybeans,
        "emulgente: lecitina de soja",
        "lecitina de soja",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Milk,
        "agua, suero lácteo, sal",
        "suero lácteo",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::TreeNuts,
        "azúcar, avellanas (14%), cacao",
        "avellanas",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Celery,
        "caldo, apio, sal",
        "apio",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Mustard,
        "vinagre, mostaza, sal",
        "mostaza",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Sesame,
        "aceite de sésamo, sal",
        "aceite de sésamo",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Sulphites,
        "conservador: dióxido de azufre",
        "dióxido de azufre",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Lupin,
        "agua, altramuz, sal",
        "altramuz",
    ),
    (
        AllergenLanguage::Es,
        AllergenFamily::Molluscs,
        "salsa, mejillones, sal",
        "mejillones",
    ),
    // Italian (IT) — all 14 families
    (
        AllergenLanguage::It,
        AllergenFamily::GlutenCereals,
        "acqua, frumento, sale",
        "frumento",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Crustaceans,
        "acqua, gamberi (10%), sale",
        "gamberi",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Eggs,
        "acqua, uova, sale",
        "uova",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Fish,
        "acqua, tonno, sale",
        "tonno",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Peanuts,
        "olio di arachidi, sale",
        "olio di arachidi",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Soybeans,
        "emulsionante: lecitina di soia",
        "lecitina di soia",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Milk,
        "acqua, lattosio, sale",
        "lattosio",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::TreeNuts,
        "zucchero, mandorle (10%), cacao",
        "mandorle",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Celery,
        "brodo, sedano, sale",
        "sedano",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Mustard,
        "aceto, senape, sale",
        "senape",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Sesame,
        "semi di sesamo, sale",
        "semi di sesamo",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Sulphites,
        "conservante: anidride solforosa",
        "anidride solforosa",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Lupin,
        "acqua, lupini, sale",
        "lupini",
    ),
    (
        AllergenLanguage::It,
        AllergenFamily::Molluscs,
        "sugo, cozze, sale",
        "cozze",
    ),
    // Dutch (NL) — all 14 families
    (
        AllergenLanguage::Nl,
        AllergenFamily::GlutenCereals,
        "water, tarwe, zout",
        "tarwe",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Crustaceans,
        "water, garnalen (10%), zout",
        "garnalen",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Eggs,
        "water, eieren, zout",
        "eieren",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Fish,
        "water, zalm, zout",
        "zalm",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Peanuts,
        "geroosterde pinda's, zout",
        "pinda's",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Soybeans,
        "water, soja, zout",
        "soja",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Milk,
        "water, lactose, zout",
        "lactose",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::TreeNuts,
        "suiker, hazelnoten (12%), cacao",
        "hazelnoten",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Celery,
        "bouillon, selderij, zout",
        "selderij",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Mustard,
        "azijn, mosterd, zout",
        "mosterd",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Sesame,
        "geroosterde sesam, zout",
        "sesam",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Sulphites,
        "conserveermiddel: zwaveldioxide",
        "zwaveldioxide",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Lupin,
        "water, lupine, zout",
        "lupine",
    ),
    (
        AllergenLanguage::Nl,
        AllergenFamily::Molluscs,
        "saus, mosselen, zout",
        "mosselen",
    ),
];

#[test]
fn recognizes_all_14_eu_allergen_families_across_all_6_languages() {
    let ctx = EvalContext::new();

    // Ensure every (language, family) pair is covered (6 * 14 = 84).
    assert_eq!(
        ALL_FAMILY_VECTORS.len(),
        AllergenLanguage::ALL.len() * AllergenFamily::COUNT
    );

    for &(lang, family, input, expected) in ALL_FAMILY_VECTORS {
        let spans = format_eu_inco_allergens(input, lang, &ctx);
        assert_eq!(
            reconstruct(&spans),
            input,
            "byte-for-byte round-trip failed for {lang:?} / {family:?}"
        );
        let highlighted = emphasized_texts(&spans);
        assert!(
            highlighted.contains(&expected),
            "expected `{expected}` to be highlighted for {lang:?} / {family:?} in `{input}`, got {highlighted:?}"
        );
    }
}

#[test]
fn detects_german_compound_allergens_without_false_positives_on_ei_words() {
    let ctx = EvalContext::new();
    let input = "Zutaten: Weizenmehl, Reis, Zucker, Milcheiweiß, Sojalecithin, Fleisch, Vollmilchpulver, Speisesalz, Hühnereiweiß.";
    let spans = format_eu_inco_allergens(input, AllergenLanguage::De, &ctx);

    assert_eq!(reconstruct(&spans), input);
    assert_eq!(
        emphasized_texts(&spans),
        vec![
            "Weizenmehl",
            "Milcheiweiß",
            "Sojalecithin",
            "Vollmilchpulver",
            "Hühnereiweiß",
        ]
    );
}

#[test]
fn detects_dutch_compound_allergens_without_false_positives() {
    let ctx = EvalContext::new();
    let input = "Ingrediënten: tarwebloem, suiker, aardbei, melkpoeder, sojalecithine, hazelnootpasta, zout.";
    let spans = format_eu_inco_allergens(input, AllergenLanguage::Nl, &ctx);

    assert_eq!(reconstruct(&spans), input);
    assert_eq!(
        emphasized_texts(&spans),
        vec![
            "tarwebloem",
            "melkpoeder",
            "sojalecithine",
            "hazelnootpasta",
        ]
    );
}

#[test]
fn suppresses_legal_false_positives_across_all_6_languages() {
    let ctx = EvalContext::new();

    let cases: &[(AllergenLanguage, &str)] = &[
        (
            AllergenLanguage::Fr,
            "Sucre, beurre de cacao, lait de coco, noix de coco, noix de muscade, acide lactique, crème de tartre.",
        ),
        (
            AllergenLanguage::En,
            "Sugar, cocoa butter, coconut milk, coconut cream, lactic acid, nutmeg, cream of tartar, butternut squash.",
        ),
        (
            AllergenLanguage::De,
            "Zucker, Kakaobutter, Kokosmilch, Kokosnuss, Milchsäure, Muskatnuss, Butternusskürbis.",
        ),
        (
            AllergenLanguage::Es,
            "Azúcar, manteca de cacao, leche de coco, nuez de coco, nuez moscada, ácido láctico.",
        ),
        (
            AllergenLanguage::It,
            "Zucchero, burro di cacao, latte di cocco, noce di cocco, noce moscata, acido lattico.",
        ),
        (
            AllergenLanguage::Nl,
            "Suiker, cacaoboter, kokosmelk, kokosnoot, nootmuskaat, melkzuur.",
        ),
    ];

    for &(lang, input) in cases {
        let spans = format_eu_inco_allergens(input, lang, &ctx);
        assert_eq!(reconstruct(&spans), input);
        assert_eq!(
            emphasized_texts(&spans),
            Vec::<&str>::new(),
            "false positive highlighted for {lang:?} in `{input}`"
        );
    }
}

#[test]
fn excluded_phrase_does_not_suppress_real_allergen_elsewhere_in_same_string() {
    let ctx = EvalContext::new();
    let input = "Beurre de cacao, lait de coco, LAIT écrémé, beurre concentré";
    let spans = format_eu_inco_allergens(input, AllergenLanguage::Fr, &ctx);

    assert_eq!(reconstruct(&spans), input);
    assert_eq!(emphasized_texts(&spans), vec!["LAIT", "beurre"]);
}

#[test]
fn eval_context_custom_allergen_additions_do_not_mutate_embedded_lexicons() {
    let input = "Farine de sarrasin, pignons de pin, sel.";
    let base_ctx = EvalContext::new();
    let custom_ctx = EvalContext::new()
        .with_allergen_addition(AllergenLanguage::Fr, "Sarrasin")
        .with_allergen_addition(AllergenLanguage::Fr, "Pignons de Pin");

    let base_spans = format_eu_inco_allergens(input, AllergenLanguage::Fr, &base_ctx);
    assert_eq!(reconstruct(&base_spans), input);
    assert_eq!(emphasized_texts(&base_spans), Vec::<&str>::new());

    let custom_spans = format_eu_inco_allergens(input, AllergenLanguage::Fr, &custom_ctx);
    assert_eq!(reconstruct(&custom_spans), input);
    assert_eq!(
        emphasized_texts(&custom_spans),
        vec!["sarrasin", "pignons de pin"]
    );

    // Language isolation: FR addition does not bleed into EN.
    let en_spans = format_eu_inco_allergens("sarrasin, salt", AllergenLanguage::En, &custom_ctx);
    assert_eq!(emphasized_texts(&en_spans), Vec::<&str>::new());
}

#[test]
fn eval_context_custom_exclusion_overrides_embedded_allergens() {
    let input = "Crème de châtaigne, lait entier, œufs.";
    let base_ctx = EvalContext::new();
    let mut custom_ctx =
        EvalContext::new().with_allergen_exclusion(AllergenLanguage::Fr, "Crème de châtaigne");
    custom_ctx.add_allergen_exclusion(AllergenLanguage::Fr, "lait entier");

    let base_spans = format_eu_inco_allergens(input, AllergenLanguage::Fr, &base_ctx);
    assert_eq!(emphasized_texts(&base_spans), vec!["Crème", "lait", "œufs"]);

    let custom_spans = format_eu_inco_allergens(input, AllergenLanguage::Fr, &custom_ctx);
    assert_eq!(reconstruct(&custom_spans), input);
    assert_eq!(emphasized_texts(&custom_spans), vec!["œufs"]);
}

#[test]
fn eval_context_custom_german_addition_matches_compounds() {
    let input = "Zutaten: Buchweizenmehl, Wasser, Salz.";
    let ctx = EvalContext::new().with_allergen_addition(AllergenLanguage::De, "Buchweizen");

    let spans = format_eu_inco_allergens(input, AllergenLanguage::De, &ctx);
    assert_eq!(reconstruct(&spans), input);
    assert_eq!(emphasized_texts(&spans), vec!["Buchweizenmehl"]);
}

#[test]
fn detects_mixed_compounds_containing_excluded_prefix_and_real_allergen() {
    let ctx = EvalContext::new();

    let de_input = "Zutaten: Kakaobutter, Kokosmilch, Kakaobuttermilch, Kokosmilchweizen, Salz.";
    let de_spans = format_eu_inco_allergens(de_input, AllergenLanguage::De, &ctx);
    assert_eq!(reconstruct(&de_spans), de_input);
    assert_eq!(
        emphasized_texts(&de_spans),
        vec!["Kakaobuttermilch", "Kokosmilchweizen"]
    );

    let nl_input = "Ingrediënten: Cacaoboter, Cacaobotermelk, suiker.";
    let nl_spans = format_eu_inco_allergens(nl_input, AllergenLanguage::Nl, &ctx);
    assert_eq!(reconstruct(&nl_spans), nl_input);
    assert_eq!(emphasized_texts(&nl_spans), vec!["Cacaobotermelk"]);
}
