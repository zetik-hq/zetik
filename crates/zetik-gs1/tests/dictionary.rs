//! Black-box integration tests for the compile-time GS1 AI dictionary and
//! per-AI syntax validation.

// Rust guideline compliant 2026-10-09

use zetik_gs1::{AiCharset, CheckDigitSpec, DateFormat, Gs1Error, lookup_ai, validate_element};

#[test]
fn lookup_known_core_and_parametric_ais() {
    // Core predefined-length AIs (GS1 Section 7.8.4)
    let sscc = lookup_ai("00").expect("AI 00 must exist");
    assert_eq!(sscc.min_len(), 18);
    assert_eq!(sscc.max_len(), 18);
    assert!(sscc.is_fixed_length());
    assert!(sscc.is_predefined_length());
    assert_eq!(sscc.charset(), AiCharset::Numeric);
    assert_eq!(sscc.check_digit(), CheckDigitSpec::FullMod10);

    let gtin = lookup_ai("01").expect("AI 01 must exist");
    assert_eq!(gtin.min_len(), 14);
    assert_eq!(gtin.max_len(), 14);
    assert!(gtin.is_predefined_length());
    assert_eq!(gtin.check_digit(), CheckDigitSpec::FullMod10);

    // Variable-length CSET 82 AI
    let lot = lookup_ai("10").expect("AI 10 must exist");
    assert_eq!(lot.min_len(), 1);
    assert_eq!(lot.max_len(), 20);
    assert!(!lot.is_fixed_length());
    assert!(!lot.is_predefined_length());
    assert_eq!(lot.charset(), AiCharset::Cset82);

    // Fixed-length AIs NOT in Section 7.8.4 predefined-length table
    for ai in ["7001", "8001", "8018", "3942", "3951"] {
        let spec = lookup_ai(ai).unwrap_or_else(|| panic!("AI {ai} must exist"));
        assert!(spec.is_fixed_length(), "AI {ai} should be fixed length");
        assert!(
            !spec.is_predefined_length(),
            "AI {ai} must NOT be marked predefined-length per Section 7.8.4"
        );
    }

    // Parametric 310n-369n family
    let net_kg_3 = lookup_ai("3103").expect("AI 3103 must exist");
    assert_eq!(net_kg_3.min_len(), 6);
    assert_eq!(net_kg_3.max_len(), 6);
    assert!(net_kg_3.is_predefined_length());
    assert_eq!(net_kg_3.implicit_decimals(), Some(3));

    let vol_yd_9 = lookup_ai("3699").expect("AI 3699 must exist");
    assert!(vol_yd_9.is_predefined_length());
    assert_eq!(vol_yd_9.implicit_decimals(), Some(9));

    // Unassigned gap in 310-369 must be rejected
    assert!(lookup_ai("3170").is_none());
    assert!(lookup_ai("3385").is_none());
    assert!(lookup_ai("3590").is_none());

    // Parametric 390n-395n family
    let amt_iso = lookup_ai("3912").expect("AI 3912 must exist");
    assert_eq!(amt_iso.min_len(), 4);
    assert_eq!(amt_iso.max_len(), 18);
    assert!(!amt_iso.is_predefined_length());
    assert_eq!(amt_iso.implicit_decimals(), Some(2));
    assert!(amt_iso.has_iso_currency_prefix());

    // Parametric 703s family
    for s in 0..=9 {
        let ai = format!("703{s}");
        let spec = lookup_ai(&ai).unwrap_or_else(|| panic!("AI {ai} must exist"));
        assert_eq!(spec.min_len(), 4);
        assert_eq!(spec.max_len(), 30);
        assert_eq!(spec.charset(), AiCharset::Cset82);
    }

    // Internal 90-99 family
    let ai90 = lookup_ai("90").expect("AI 90 must exist");
    assert_eq!(ai90.max_len(), 30);
    for code in 91..=99 {
        let ai = code.to_string();
        let spec = lookup_ai(&ai).unwrap_or_else(|| panic!("AI {ai} must exist"));
        assert_eq!(spec.min_len(), 1);
        assert_eq!(spec.max_len(), 90);
        assert_eq!(spec.charset(), AiCharset::Cset82);
    }

    // Specialized character sets: CSET 39 (8010) and CSET 64 (8030)
    let cpid = lookup_ai("8010").expect("AI 8010 must exist");
    assert_eq!(cpid.charset(), AiCharset::Cset39);

    let digsig = lookup_ai("8030").expect("AI 8030 must exist");
    assert_eq!(digsig.charset(), AiCharset::Cset64);
    assert_eq!(digsig.max_len(), 90);

    // Date format metadata
    assert_eq!(
        lookup_ai("17").expect("AI 17").date_format(),
        DateFormat::YyMmDd
    );
    assert_eq!(
        lookup_ai("7003").expect("AI 7003").date_format(),
        DateFormat::YyMmDdHhMm
    );
}

#[test]
fn rejects_unknown_ai_out_of_range_length_and_forbidden_charset() {
    assert!(matches!(
        validate_element("9999", "123"),
        Err(Gs1Error::UnknownAi { .. })
    ));
    assert!(matches!(
        validate_element("14", "260101"),
        Err(Gs1Error::UnknownAi { .. })
    ));

    // Out-of-range lengths
    assert!(matches!(
        validate_element("10", ""),
        Err(Gs1Error::InvalidLength {
            min: 1,
            max: 20,
            actual: 0,
            ..
        })
    ));
    assert!(matches!(
        validate_element("10", "123456789012345678901"),
        Err(Gs1Error::InvalidLength {
            min: 1,
            max: 20,
            actual: 21,
            ..
        })
    ));

    // CSET 82 forbids '#', '$', '@', spaces, and non-ASCII
    for bad in ["LOT#1", "LOT$1", "LOT@1", "LOT 1", "LOTÉ1"] {
        assert!(
            matches!(
                validate_element("10", bad),
                Err(Gs1Error::InvalidCharacter {
                    charset: AiCharset::Cset82,
                    ..
                })
            ),
            "expected CSET 82 rejection for {bad:?}"
        );
    }
    assert!(validate_element("10", "LOT-2026_A/1.0").is_ok());

    // CSET 39 (AI 8010) allows '#', '-', '/', 0-9, A-Z, and forbids lowercase or '_'
    assert!(validate_element("8010", "ABC-123/45#Z").is_ok());
    assert!(matches!(
        validate_element("8010", "abc-123"),
        Err(Gs1Error::InvalidCharacter {
            charset: AiCharset::Cset39,
            ..
        })
    ));

    // CSET 64 (AI 8030) allows A-Z, a-z, 0-9, '-', '_' and forbids '+', '/', '='
    assert!(validate_element("8030", "AbCdEf0123456789-_").is_ok());
    assert!(matches!(
        validate_element("8030", "AbCd+Ef"),
        Err(Gs1Error::InvalidCharacter {
            charset: AiCharset::Cset64,
            ..
        })
    ));

    // Numeric AI forbids letters
    assert!(matches!(
        validate_element("30", "12A4"),
        Err(Gs1Error::InvalidCharacter {
            charset: AiCharset::Numeric,
            ..
        })
    ));
}

#[test]
fn lookup_finds_every_official_gs1_ai_and_parametric_family() {
    let fixed_ais = [
        "00", "01", "02", "03", "10", "11", "12", "13", "15", "16", "17", "20", "21", "22", "235",
        "240", "241", "242", "243", "250", "251", "253", "254", "255", "30", "37", "400", "401",
        "402", "403", "410", "411", "412", "413", "414", "415", "416", "417", "420", "421", "422",
        "423", "424", "425", "426", "427", "4300", "4301", "4302", "4303", "4304", "4305", "4306",
        "4307", "4308", "4309", "4310", "4311", "4312", "4313", "4314", "4315", "4316", "4317",
        "4318", "4319", "4320", "4321", "4322", "4323", "4324", "4325", "4326", "4330", "4331",
        "4332", "4333", "7001", "7002", "7003", "7004", "7005", "7006", "7007", "7008", "7009",
        "7010", "7011", "7020", "7021", "7022", "7023", "7040", "7041", "710", "711", "712", "713",
        "714", "715", "716", "7240", "7241", "7242", "7250", "7251", "7252", "7253", "7254",
        "7255", "7256", "7257", "7258", "7259", "8001", "8002", "8003", "8004", "8005", "8006",
        "8007", "8008", "8009", "8010", "8011", "8012", "8013", "8014", "8017", "8018", "8019",
        "8020", "8026", "8030", "8110", "8111", "8112", "8200", "90", "91", "92", "93", "94", "95",
        "96", "97", "98", "99",
    ];
    for ai in fixed_ais {
        assert!(lookup_ai(ai).is_some(), "missing official GS1 AI `{ai}`");
    }

    // AI 04 is unassigned per GS1 General Specifications Section 3.2.
    assert!(
        lookup_ai("04").is_none(),
        "unassigned AI `04` must not be registered"
    );

    // All assigned 310n-369n prefixes x 0..=9
    let measure_prefixes = [
        310..=316,
        320..=329,
        330..=337,
        340..=349,
        350..=357,
        360..=369,
    ];
    for range in measure_prefixes {
        for prefix in range {
            for n in 0..=9 {
                let ai = format!("{prefix}{n}");
                let spec = lookup_ai(&ai).unwrap_or_else(|| panic!("missing measure AI `{ai}`"));
                assert_eq!(spec.implicit_decimals(), Some(n));
                assert!(spec.is_predefined_length());
            }
        }
    }

    // All 390n-395n prefixes x 0..=9
    for prefix in 390..=395 {
        for n in 0..=9 {
            let ai = format!("{prefix}{n}");
            let spec = lookup_ai(&ai).unwrap_or_else(|| panic!("missing price AI `{ai}`"));
            assert_eq!(spec.implicit_decimals(), Some(n));
            assert!(!spec.is_predefined_length());
        }
    }

    // All 703s and 723s
    for prefix in [703, 723] {
        for s in 0..=9 {
            let ai = format!("{prefix}{s}");
            assert!(lookup_ai(&ai).is_some(), "missing parametric AI `{ai}`");
        }
    }
}
