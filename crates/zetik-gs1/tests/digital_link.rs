//! Black-box integration tests for uncompressed GS1 Digital Link 1.3 support.

// Rust guideline compliant 2026-10-09

use zetik_gs1::{
    DigitalLinkBuilder, DigitalLinkError, DigitalLinkPrimaryKey, DigitalLinkScheme, DigitalLinkUri,
    Gs1Element, Gs1Error, parse_digital_link, validate_eu_battery_passport_2027,
    validate_sunrise_2027,
};

const VALID_GTIN: &str = "09506000134352";
const VALID_SSCC: &str = "006141411234567890";
const VALID_GLN: &str = "9506000134352";
const VALID_GRAI: &str = "09506000134352A12";
const VALID_GIAI: &str = "950600013435ASSET01";
const VALID_GDTI: &str = "9506000134352DOC99";
const VALID_GCN: &str = "950600013435212345";
const VALID_CPID: &str = "950600013435/PART-7";

#[test]
fn digital_link_types_are_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send_sync::<DigitalLinkScheme>();
    assert_send_sync::<DigitalLinkPrimaryKey>();
    assert_send_sync::<DigitalLinkUri>();
    assert_send_sync::<DigitalLinkBuilder>();
    assert_send_sync::<DigitalLinkError>();
}

#[test]
fn builder_constructs_canonical_gtin_uri_with_ordered_qualifiers_and_sorted_query() {
    // Deliberately supply qualifiers out of order (21, 10, 22) and attributes unsorted (91, 17, 3103).
    let uri = DigitalLinkUri::builder("ID.GS1.ORG")
        .element("21", "SER-99")
        .element("91", "ABCD1234EFGH5678IJKL")
        .element("01", VALID_GTIN)
        .element("10", "LOT-2027A")
        .element("3103", "001250")
        .element("22", "VAR1")
        .element("17", "270218")
        .build()
        .expect("valid GTIN Digital Link must build");

    assert_eq!(uri.scheme(), DigitalLinkScheme::Https);
    assert_eq!(uri.domain(), "id.gs1.org");
    assert_eq!(uri.primary_key(), DigitalLinkPrimaryKey::Gtin);
    assert_eq!(
        uri.as_str(),
        "https://id.gs1.org/01/09506000134352/22/VAR1/10/LOT-2027A/21/SER-99?17=270218&3103=001250&91=ABCD1234EFGH5678IJKL"
    );
    assert_eq!(uri.to_string(), uri.as_str());

    let parsed = parse_digital_link(uri.as_str()).expect("canonical URI must round-trip");
    assert_eq!(parsed, uri);
    assert_eq!(
        parsed.primary_element(),
        &Gs1Element::new("01", VALID_GTIN).expect("valid GTIN")
    );
    assert_eq!(
        parsed
            .qualifiers()
            .iter()
            .map(Gs1Element::ai)
            .collect::<Vec<_>>(),
        vec!["22", "10", "21"]
    );
    assert_eq!(
        parsed
            .attributes()
            .iter()
            .map(Gs1Element::ai)
            .collect::<Vec<_>>(),
        vec!["17", "3103", "91"]
    );
    assert_eq!(parsed.elements().len(), 7);
    assert_eq!(parsed.get("10").map(Gs1Element::value), Some("LOT-2027A"));
    assert_eq!(parsed.get("99"), None);
}

type AiPair<'a> = (&'a str, &'a str);

struct PrimaryKeyCase<'a> {
    key: DigitalLinkPrimaryKey,
    value: &'a str,
    qualifiers: &'a [AiPair<'a>],
    attributes: &'a [AiPair<'a>],
    expected_uri: &'a str,
}

const PRIMARY_KEY_CASES: &[PrimaryKeyCase<'static>] = &[
    PrimaryKeyCase {
        key: DigitalLinkPrimaryKey::Gtin,
        value: VALID_GTIN,
        qualifiers: &[("22", "V1"), ("10", "B1"), ("21", "S1")],
        attributes: &[("17", "270218")],
        expected_uri: "https://id.gs1.org/01/09506000134352/22/V1/10/B1/21/S1?17=270218",
    },
    PrimaryKeyCase {
        key: DigitalLinkPrimaryKey::Sscc,
        value: VALID_SSCC,
        qualifiers: &[],
        attributes: &[("3103", "005000")],
        expected_uri: "https://id.gs1.org/00/006141411234567890?3103=005000",
    },
    PrimaryKeyCase {
        key: DigitalLinkPrimaryKey::Grai,
        value: VALID_GRAI,
        qualifiers: &[],
        attributes: &[],
        expected_uri: "https://id.gs1.org/8003/09506000134352A12",
    },
    PrimaryKeyCase {
        key: DigitalLinkPrimaryKey::Giai,
        value: VALID_GIAI,
        qualifiers: &[],
        attributes: &[],
        expected_uri: "https://id.gs1.org/8004/950600013435ASSET01",
    },
    PrimaryKeyCase {
        key: DigitalLinkPrimaryKey::Gln,
        value: VALID_GLN,
        qualifiers: &[("254", "DOCK-7")],
        attributes: &[],
        expected_uri: "https://id.gs1.org/414/9506000134352/254/DOCK-7",
    },
    PrimaryKeyCase {
        key: DigitalLinkPrimaryKey::Pgln,
        value: VALID_GLN,
        qualifiers: &[],
        attributes: &[],
        expected_uri: "https://id.gs1.org/417/9506000134352",
    },
    PrimaryKeyCase {
        key: DigitalLinkPrimaryKey::Gdti,
        value: VALID_GDTI,
        qualifiers: &[],
        attributes: &[],
        expected_uri: "https://id.gs1.org/253/9506000134352DOC99",
    },
    PrimaryKeyCase {
        key: DigitalLinkPrimaryKey::Gcn,
        value: VALID_GCN,
        qualifiers: &[],
        attributes: &[],
        expected_uri: "https://id.gs1.org/255/950600013435212345",
    },
    PrimaryKeyCase {
        key: DigitalLinkPrimaryKey::Cpid,
        value: VALID_CPID,
        qualifiers: &[("8011", "000042")],
        attributes: &[],
        expected_uri: "https://id.gs1.org/8010/950600013435%2FPART-7/8011/000042",
    },
    PrimaryKeyCase {
        key: DigitalLinkPrimaryKey::GsrnProvider,
        value: VALID_SSCC,
        qualifiers: &[("8019", "987654")],
        attributes: &[],
        expected_uri: "https://id.gs1.org/8017/006141411234567890/8019/987654",
    },
    PrimaryKeyCase {
        key: DigitalLinkPrimaryKey::GsrnRecipient,
        value: VALID_SSCC,
        qualifiers: &[("8019", "123456")],
        attributes: &[],
        expected_uri: "https://id.gs1.org/8018/006141411234567890/8019/123456",
    },
];

#[test]
fn all_eleven_gs1_primary_keys_and_their_qualifiers_round_trip() {
    assert_eq!(PRIMARY_KEY_CASES.len(), DigitalLinkPrimaryKey::ALL.len());

    for case in PRIMARY_KEY_CASES {
        let mut builder = DigitalLinkUri::builder("id.gs1.org").element(case.key.ai(), case.value);
        for (q_ai, q_val) in case.qualifiers {
            builder = builder.element(*q_ai, *q_val);
        }
        for (a_ai, a_val) in case.attributes {
            builder = builder.element(*a_ai, *a_val);
        }

        let built = builder.build().expect("primary key URI must build");
        assert_eq!(built.primary_key(), case.key);
        assert_eq!(built.as_str(), case.expected_uri);

        let parsed = parse_digital_link(built.as_str()).expect("URI must parse back");
        assert_eq!(parsed, built);
    }
}

#[test]
fn gtin_tpx_qualifier_235_succeeds_alone_and_conflicts_with_standard_qualifiers() {
    let uri = DigitalLinkUri::builder("id.gs1.org")
        .element("01", VALID_GTIN)
        .element("235", "TPX-001")
        .build()
        .expect("01 + 235 must build");
    assert_eq!(
        uri.as_str(),
        "https://id.gs1.org/01/09506000134352/235/TPX-001"
    );
    assert_eq!(parse_digital_link(uri.as_str()).expect("round-trip"), uri);

    let builder_conflict = DigitalLinkUri::builder("id.gs1.org")
        .element("01", VALID_GTIN)
        .element("235", "TPX-001")
        .element("10", "LOT1")
        .build();
    assert!(matches!(
        builder_conflict,
        Err(DigitalLinkError::ConflictingQualifiers { .. })
    ));

    let parse_conflict =
        parse_digital_link("https://id.gs1.org/01/09506000134352/235/TPX-001/10/LOT1");
    assert!(matches!(
        parse_conflict,
        Err(DigitalLinkError::ConflictingQualifiers { .. })
    ));
}

#[test]
fn multiple_primary_keys_require_explicit_selection() {
    let ambiguous = DigitalLinkUri::builder("id.gs1.org")
        .element("01", VALID_GTIN)
        .element("414", VALID_GLN)
        .build();
    assert!(matches!(
        ambiguous,
        Err(DigitalLinkError::MultiplePrimaryKeys { .. })
    ));

    let disambiguated = DigitalLinkUri::builder("id.gs1.org")
        .primary_key(DigitalLinkPrimaryKey::Gtin)
        .element("01", VALID_GTIN)
        .element("414", VALID_GLN)
        .build()
        .expect("explicit primary key must disambiguate");
    assert_eq!(
        disambiguated.as_str(),
        "https://id.gs1.org/01/09506000134352?414=9506000134352"
    );
    assert_eq!(
        parse_digital_link(disambiguated.as_str()).expect("round-trip"),
        disambiguated
    );
}

#[test]
fn rfc3986_percent_encoding_round_trips_special_cset82_characters() {
    // CSET 82 allows '/', '%', '&', '=', '?', '+', '!', '*', '(', ')', ':', ';', etc.
    let lot_value = "A/B+C%20&D=E?F";
    let serial_value = "SN:1*2(3)!";
    let tag_value = "K=1&V/2+3%";

    let uri = DigitalLinkUri::builder("dpp.example.com:8443")
        .element("01", VALID_GTIN)
        .element("10", lot_value)
        .element("21", serial_value)
        .element("91", tag_value)
        .build()
        .expect("CSET 82 special chars must encode cleanly");

    assert_eq!(
        uri.as_str(),
        "https://dpp.example.com:8443/01/09506000134352/10/A%2FB%2BC%2520%26D%3DE%3FF/21/SN%3A1%2A2%283%29%21?91=K%3D1%26V%2F2%2B3%25"
    );

    let parsed = parse_digital_link(uri.as_str()).expect("percent-encoded URI must decode");
    assert_eq!(parsed.get("10").map(Gs1Element::value), Some(lot_value));
    assert_eq!(parsed.get("21").map(Gs1Element::value), Some(serial_value));
    assert_eq!(parsed.get("91").map(Gs1Element::value), Some(tag_value));

    // Lowercase hex percent-encoding in input must also decode and normalize to uppercase.
    let lowercase_hex = "https://dpp.example.com:8443/01/09506000134352/10/A%2fb%2bc?91=K%3d1";
    let parsed_lower = parse_digital_link(lowercase_hex).expect("lowercase hex must decode");
    assert_eq!(parsed_lower.get("10").map(Gs1Element::value), Some("A/b+c"));
    assert_eq!(parsed_lower.get("91").map(Gs1Element::value), Some("K=1"));
    assert_eq!(
        parsed_lower.as_str(),
        "https://dpp.example.com:8443/01/09506000134352/10/A%2Fb%2Bc?91=K%3D1"
    );
}

#[test]
fn parser_rejects_malformed_schemes_hosts_and_structure() {
    assert!(matches!(
        parse_digital_link("ftp://id.gs1.org/01/09506000134352"),
        Err(DigitalLinkError::InvalidScheme { .. })
    ));
    assert!(matches!(
        parse_digital_link("id.gs1.org/01/09506000134352"),
        Err(DigitalLinkError::MalformedUri { .. })
    ));
    assert!(matches!(
        parse_digital_link("https:///01/09506000134352"),
        Err(DigitalLinkError::InvalidDomain { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://user@id.gs1.org/01/09506000134352"),
        Err(DigitalLinkError::InvalidDomain { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://bad..gs1.org/01/09506000134352"),
        Err(DigitalLinkError::InvalidDomain { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org:0/01/09506000134352"),
        Err(DigitalLinkError::InvalidDomain { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org:99999/01/09506000134352"),
        Err(DigitalLinkError::InvalidDomain { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352/"),
        Err(DigitalLinkError::MalformedUri { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352/10"),
        Err(DigitalLinkError::MalformedUri { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352?"),
        Err(DigitalLinkError::MalformedUri { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352#frag"),
        Err(DigitalLinkError::MalformedUri { .. })
    ));
}

#[test]
fn parser_rejects_invalid_primary_keys_out_of_order_qualifiers_and_misplaced_qualifiers() {
    // Non-primary keys in first path segment.
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/10/LOT123"),
        Err(DigitalLinkError::InvalidPrimaryKey { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/02/09506000134352"),
        Err(DigitalLinkError::InvalidPrimaryKey { .. })
    ));

    // Out-of-order qualifiers under 01 (22 -> 10 -> 21).
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352/21/SER1/10/LOT1"),
        Err(DigitalLinkError::OutOfOrderQualifier { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352/10/LOT1/22/VAR1"),
        Err(DigitalLinkError::OutOfOrderQualifier { .. })
    ));

    // Invalid qualifier for primary key (00 SSCC has no path qualifiers; 254 is for 414 not 01).
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/00/006141411234567890/10/LOT1"),
        Err(DigitalLinkError::InvalidQualifier { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352/254/EXT1"),
        Err(DigitalLinkError::InvalidQualifier { .. })
    ));

    // Qualifier placed in query string instead of path.
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352?10=LOT1"),
        Err(DigitalLinkError::QualifierInQuery { .. })
    ));

    // Duplicate AIs.
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352/10/A/10/B"),
        Err(DigitalLinkError::DuplicateAi { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352?17=270218&17=280218"),
        Err(DigitalLinkError::DuplicateAi { .. })
    ));
}

#[test]
fn parser_rejects_invalid_percent_encoding_and_invalid_gs1_values() {
    // Truncated or non-hex percent-encoding.
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352/10/LOT%"),
        Err(DigitalLinkError::InvalidPercentEncoding { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352/10/LOT%2"),
        Err(DigitalLinkError::InvalidPercentEncoding { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352/10/LOT%ZZ"),
        Err(DigitalLinkError::InvalidPercentEncoding { .. })
    ));
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352/10/LOT%FF"),
        Err(DigitalLinkError::InvalidPercentEncoding { .. })
    ));

    // Invalid GTIN Modulo-10 check digit (last digit 3 instead of 2).
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134353"),
        Err(DigitalLinkError::Gs1(Gs1Error::InvalidCheckDigit { .. }))
    ));

    // Invalid YYMMDD expiration date (February 30).
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352?17=270230"),
        Err(DigitalLinkError::Gs1(Gs1Error::InvalidDate { .. }))
    ));

    // Unknown AI in query string.
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352?9999=FOO"),
        Err(DigitalLinkError::Gs1(Gs1Error::UnknownAi { .. }))
    ));

    // Space (encoded as %20) is forbidden in GS1 CSET 82.
    assert!(matches!(
        parse_digital_link("https://id.gs1.org/01/09506000134352/10/BAD%20LOT"),
        Err(DigitalLinkError::Gs1(Gs1Error::InvalidCharacter { .. }))
    ));
}

#[test]
fn sunrise_2027_profile_enforces_https_and_gtin_primary_key() {
    let valid = DigitalLinkUri::builder("id.gs1.org")
        .element("01", VALID_GTIN)
        .build()
        .expect("valid HTTPS GTIN");
    validate_sunrise_2027(&valid).expect("HTTPS + 01 GTIN must pass Sunrise 2027");

    // HTTP transport must be rejected.
    let http_gtin = DigitalLinkUri::builder("id.gs1.org")
        .scheme(DigitalLinkScheme::Http)
        .element("01", VALID_GTIN)
        .build()
        .expect("HTTP GTIN builds as general Digital Link");
    assert!(matches!(
        validate_sunrise_2027(&http_gtin),
        Err(DigitalLinkError::ProfileViolation {
            profile: "Sunrise 2027",
            ..
        })
    ));

    // Non-GTIN primary key (00 SSCC) must be rejected.
    let https_sscc = DigitalLinkUri::builder("id.gs1.org")
        .element("00", VALID_SSCC)
        .build()
        .expect("HTTPS SSCC builds");
    assert!(matches!(
        validate_sunrise_2027(&https_sscc),
        Err(DigitalLinkError::ProfileViolation {
            profile: "Sunrise 2027",
            ..
        })
    ));
}

#[test]
fn eu_battery_passport_2027_profile_enforces_https_gtin_serial_and_optional_ai91() {
    let base_battery = DigitalLinkUri::builder("dpp.battery.eu")
        .element("01", VALID_GTIN)
        .element("21", "BAT-2027-00001")
        .build()
        .expect("HTTPS GTIN + 21 builds");

    validate_eu_battery_passport_2027(&base_battery, false)
        .expect("HTTPS + 01 + 21 must pass when AI 91 is not required");
    assert!(matches!(
        validate_eu_battery_passport_2027(&base_battery, true),
        Err(DigitalLinkError::ProfileViolation {
            profile: "EU Battery Passport 2027",
            ..
        })
    ));

    let sealed_battery = DigitalLinkUri::builder("dpp.battery.eu")
        .element("01", VALID_GTIN)
        .element("21", "BAT-2027-00001")
        .element("91", "9A7B2C4D6E8F0G1H2J3K")
        .build()
        .expect("HTTPS GTIN + 21 + 91 builds");
    validate_eu_battery_passport_2027(&sealed_battery, true)
        .expect("HTTPS + 01 + 21 + 91 must pass when AI 91 is required");

    // Missing AI 21 serial number must be rejected.
    let no_serial = DigitalLinkUri::builder("dpp.battery.eu")
        .element("01", VALID_GTIN)
        .element("10", "BATCH1")
        .build()
        .expect("HTTPS GTIN + 10 builds");
    assert!(matches!(
        validate_eu_battery_passport_2027(&no_serial, false),
        Err(DigitalLinkError::ProfileViolation {
            profile: "EU Battery Passport 2027",
            ..
        })
    ));

    // HTTP transport must be rejected even with 01 + 21 + 91.
    let http_battery = DigitalLinkUri::builder("dpp.battery.eu")
        .scheme(DigitalLinkScheme::Http)
        .element("01", VALID_GTIN)
        .element("21", "BAT-2027-00001")
        .element("91", "9A7B2C4D6E8F0G1H2J3K")
        .build()
        .expect("HTTP battery URI builds");
    assert!(matches!(
        validate_eu_battery_passport_2027(&http_battery, true),
        Err(DigitalLinkError::ProfileViolation {
            profile: "EU Battery Passport 2027",
            ..
        })
    ));

    // Non-GTIN primary key must be rejected.
    let sscc_uri = DigitalLinkUri::builder("dpp.battery.eu")
        .element("00", VALID_SSCC)
        .build()
        .expect("HTTPS SSCC builds");
    assert!(matches!(
        validate_eu_battery_passport_2027(&sscc_uri, false),
        Err(DigitalLinkError::ProfileViolation {
            profile: "EU Battery Passport 2027",
            ..
        })
    ));
}

#[test]
fn parser_canonicalizes_unsorted_query_and_supports_from_str_and_reference_year() {
    let unsorted = "HTTPS://ID.GS1.ORG/01/09506000134352?91=TAG1&17=270218";
    let parsed: DigitalLinkUri = unsorted.parse().expect("FromStr must parse valid URI");
    assert_eq!(
        parsed.as_str(),
        "https://id.gs1.org/01/09506000134352?17=270218&91=TAG1"
    );

    // Leap-day 000229 is valid in 2000 (reference year 2020) and invalid in 2100 (reference year 2080).
    let leap_uri = "https://id.gs1.org/01/09506000134352?17=000229";
    assert!(DigitalLinkUri::parse_with_reference_year(leap_uri, 2020).is_ok());
    assert!(matches!(
        DigitalLinkUri::parse_with_reference_year(leap_uri, 2080),
        Err(DigitalLinkError::Gs1(Gs1Error::InvalidDate { .. }))
    ));

    // Builder rejects missing primary key and supports validated_element / elements.
    assert!(matches!(
        DigitalLinkUri::builder("id.gs1.org")
            .element("10", "LOT1")
            .build(),
        Err(DigitalLinkError::MissingPrimaryKey)
    ));

    let prevalidated = vec![
        Gs1Element::new("01", VALID_GTIN).expect("valid GTIN"),
        Gs1Element::new("10", "LOT1").expect("valid lot"),
    ];
    let built = DigitalLinkUri::builder("id.gs1.org")
        .elements(prevalidated)
        .validated_element(Gs1Element::new("21", "SER1").expect("valid serial"))
        .build()
        .expect("prevalidated elements must build");
    assert_eq!(
        built.as_str(),
        "https://id.gs1.org/01/09506000134352/10/LOT1/21/SER1"
    );
}

#[test]
fn builder_accepts_scheme_prefixed_domains_and_rejects_leading_zero_ports() {
    // Scheme-prefixed domains accepted by zetik-ir must build cleanly.
    let tls_uri = DigitalLinkUri::builder("https://id.gs1.org")
        .element("01", VALID_GTIN)
        .build()
        .expect("https://-prefixed domain must build");
    assert_eq!(tls_uri.scheme(), DigitalLinkScheme::Https);
    assert_eq!(tls_uri.domain(), "id.gs1.org");
    assert_eq!(tls_uri.as_str(), "https://id.gs1.org/01/09506000134352");

    let plain_uri = DigitalLinkUri::builder("HTTP://Example.ORG:8080")
        .element("01", VALID_GTIN)
        .build()
        .expect("http://-prefixed domain with port must build");
    assert_eq!(plain_uri.scheme(), DigitalLinkScheme::Http);
    assert_eq!(plain_uri.domain(), "example.org:8080");
    assert_eq!(
        plain_uri.as_str(),
        "http://example.org:8080/01/09506000134352"
    );

    // Explicit .scheme(...) overrides the scheme inferred from the domain prefix.
    let overridden = DigitalLinkUri::builder("http://id.gs1.org")
        .scheme(DigitalLinkScheme::Https)
        .element("01", VALID_GTIN)
        .build()
        .expect("explicit scheme override must take precedence");
    assert_eq!(overridden.scheme(), DigitalLinkScheme::Https);
    assert_eq!(overridden.as_str(), "https://id.gs1.org/01/09506000134352");

    // Non-http(s) schemes and embedded paths/userinfo/queries/fragments remain rejected.
    assert!(
        DigitalLinkUri::builder("ftp://id.gs1.org")
            .element("01", VALID_GTIN)
            .build()
            .is_err()
    );
    assert!(matches!(
        DigitalLinkUri::builder("https://id.gs1.org/extra")
            .element("01", VALID_GTIN)
            .build(),
        Err(DigitalLinkError::InvalidDomain { .. })
    ));
    assert!(matches!(
        DigitalLinkUri::builder("https://user@id.gs1.org")
            .element("01", VALID_GTIN)
            .build(),
        Err(DigitalLinkError::InvalidDomain { .. })
    ));

    // Leading-zero ports must be rejected consistently with zetik-ir.
    for bad_domain in ["id.gs1.org:080", "https://id.gs1.org:080", "id.gs1.org:0"] {
        assert!(
            matches!(
                DigitalLinkUri::builder(bad_domain)
                    .element("01", VALID_GTIN)
                    .build(),
                Err(DigitalLinkError::InvalidDomain { .. })
            ),
            "expected InvalidDomain for `{bad_domain}`"
        );
    }
    assert!(matches!(
        parse_digital_link("https://id.gs1.org:080/01/09506000134352"),
        Err(DigitalLinkError::InvalidDomain { .. })
    ));
}
