//! Black-box integration tests for GS1 `YYMMDD` date and date-time validation.

// Rust guideline compliant 2026-10-09

use zetik_gs1::{Gs1Date, Gs1Error, validate_element, validate_element_with_reference_year};

#[test]
fn parses_valid_yymmdd_and_end_of_month_dd00_with_default_2000_2099_window() {
    let exact = Gs1Date::parse("270218").expect("EU Battery Passport effective date");
    assert_eq!(exact.year(), 2027);
    assert_eq!(exact.month(), 2);
    assert_eq!(exact.day(), 18);
    assert!(!exact.is_end_of_month());
    assert_eq!(exact.resolve_end_of_month(), exact);
    assert_eq!(exact.to_yymmdd(), "270218");

    // Year 00 defaults to 2000 (which IS a leap year: divisible by 400)
    let y2k_leap =
        Gs1Date::parse("000229").expect("2000-02-29 is valid in default 2000..=2099 window");
    assert_eq!(y2k_leap.year(), 2000);
    assert_eq!(y2k_leap.month(), 2);
    assert_eq!(y2k_leap.day(), 29);

    // Legal GS1 DD=00 end-of-month convention + pure resolve_end_of_month helper
    let leap_feb = Gs1Date::parse("240200").expect("DD=00 is legal in GS1");
    assert!(leap_feb.is_end_of_month());
    assert_eq!(leap_feb.day(), 0);
    let resolved_leap = leap_feb.resolve_end_of_month();
    assert_eq!(resolved_leap.year(), 2024);
    assert_eq!(resolved_leap.month(), 2);
    assert_eq!(resolved_leap.day(), 29);

    let non_leap_feb = Gs1Date::parse("250200").expect("DD=00 in non-leap Feb");
    assert_eq!(non_leap_feb.resolve_end_of_month().day(), 28);

    let april = Gs1Date::parse("260400").expect("DD=00 in April");
    assert_eq!(april.resolve_end_of_month().day(), 30);

    let dec = Gs1Date::parse("261200").expect("DD=00 in December");
    assert_eq!(dec.resolve_end_of_month().day(), 31);
}

#[test]
fn rejects_impossible_calendar_dates() {
    let invalid = [
        "260230",  // Feb 30
        "250229",  // Non-leap Feb 29 (2025)
        "260431",  // Apr 31
        "260015",  // Month 00
        "261315",  // Month 13
        "260132",  // Day 32
        "26011",   // Too short
        "2601150", // Too long
        "26AB15",  // Non-digits
    ];
    for raw in invalid {
        assert!(
            matches!(Gs1Date::parse(raw), Err(Gs1Error::InvalidDate { .. })),
            "expected InvalidDate for {raw:?}"
        );
    }
}

#[test]
fn with_reference_year_implements_gs1_section_7_12_51_year_sliding_window() {
    // Reference year 2026:
    //   diff in [-49, +50] -> same century (2000..=2099): YY=76 -> 2076 (+50), YY=00 -> 2000 (-26)
    //   diff in [51, 99]   -> previous century (1900..=1999): YY=77 -> 1977 (-49), YY=99 -> 1999 (-27)
    assert_eq!(
        Gs1Date::with_reference_year("760615", 2026)
            .expect("valid")
            .year(),
        2076
    );
    assert_eq!(
        Gs1Date::with_reference_year("770615", 2026)
            .expect("valid")
            .year(),
        1977
    );
    assert_eq!(
        Gs1Date::with_reference_year("991231", 2026)
            .expect("valid")
            .year(),
        1999
    );

    // Reference year 2060:
    //   diff in [-99, -50] -> next century (2100..=2199): YY=00 -> 2100 (+40), YY=10 -> 2110 (+50)
    //   diff in [-49, +50] -> same century: YY=11 -> 2011 (-49)
    assert_eq!(
        Gs1Date::with_reference_year("000228", 2060)
            .expect("2100-02-28 valid")
            .year(),
        2100
    );
    assert_eq!(
        Gs1Date::with_reference_year("100101", 2060)
            .expect("2110-01-01 valid")
            .year(),
        2110
    );
    assert_eq!(
        Gs1Date::with_reference_year("110101", 2060)
            .expect("2011-01-01 valid")
            .year(),
        2011
    );

    // 2100 is NOT a leap year (divisible by 100, not 400): "000229" MUST be rejected!
    assert!(matches!(
        Gs1Date::with_reference_year("000229", 2060),
        Err(Gs1Error::InvalidDate { .. })
    ));

    // And end-of-month resolution for 2100-02-00 resolves to day 28, not 29
    let eom_2100 = Gs1Date::with_reference_year("000200", 2060).expect("2100-02-00 valid");
    assert_eq!(eom_2100.year(), 2100);
    assert_eq!(eom_2100.resolve_end_of_month().day(), 28);
}

#[test]
fn per_ai_validation_enforces_date_and_datetime_formats() {
    // AI 17 (YYMMDD) accepts valid dates and DD=00, rejects Feb 30
    assert!(validate_element("17", "270200").is_ok());
    assert!(matches!(
        validate_element("17", "270230"),
        Err(Gs1Error::InvalidDate { .. })
    ));

    // Reference-year-aware validation catches 2100-02-29 on AI 17
    assert!(validate_element("17", "000229").is_ok());
    assert!(matches!(
        validate_element_with_reference_year("17", "000229", 2060),
        Err(Gs1Error::InvalidDate { .. })
    ));

    // AI 7003 (YYMMDDHHMM) rejects DD=00 and invalid hours/minutes
    assert!(validate_element("7003", "2702182359").is_ok());
    assert!(matches!(
        validate_element("7003", "2702001200"),
        Err(Gs1Error::InvalidDate { .. })
    ));
    assert!(matches!(
        validate_element("7003", "2702182400"),
        Err(Gs1Error::InvalidDate { .. })
    ));
    assert!(matches!(
        validate_element("7003", "2702181260"),
        Err(Gs1Error::InvalidDate { .. })
    ));

    // AI 7007 (harvest date: 6 or 12 digits)
    assert!(validate_element("7007", "260801").is_ok());
    assert!(validate_element("7007", "260801260815").is_ok());
    assert!(matches!(
        validate_element("7007", "2608012608"),
        Err(Gs1Error::InvalidDate { .. })
    ));

    // AI 8008 (YYMMDDHH[MM[SS]]: 8, 10, or 12 digits)
    assert!(validate_element("8008", "26080114").is_ok());
    assert!(validate_element("8008", "2608011430").is_ok());
    assert!(validate_element("8008", "260801143059").is_ok());
    assert!(matches!(
        validate_element("8008", "260801143"),
        Err(Gs1Error::InvalidDate { .. })
    ));
    assert!(matches!(
        validate_element("8008", "260801143060"),
        Err(Gs1Error::InvalidDate { .. })
    ));
}
