//! Integration tests for algorithmic EU holiday calendars and business-day rolling.

// Rust guideline compliant 2026-10-09

use zetik_expr::{
    CivilDate, CountryCode, HolidayCalendar, HolidayOverrides, RollDirection, easter_sunday,
};

const fn assert_send_sync<T: Send + Sync>() {}

const _: () = {
    assert_send_sync::<CountryCode>();
    assert_send_sync::<HolidayOverrides>();
    assert_send_sync::<HolidayCalendar>();
    assert_send_sync::<RollDirection>();
};

#[test]
fn computes_gauss_butcher_easter_sunday_across_reference_years() {
    let cases = [
        (1818, "1818-03-22"), // Earliest possible Easter date
        (2000, "2000-04-23"),
        (2019, "2019-04-21"),
        (2024, "2024-03-31"),
        (2025, "2025-04-20"),
        (2026, "2026-04-05"),
        (2027, "2027-03-28"),
        (2030, "2030-04-21"),
        (2038, "2038-04-25"), // Latest possible Easter date
    ];

    for (year, expected_iso) in cases {
        let actual = easter_sunday(year).expect("valid year");
        let expected = CivilDate::parse(expected_iso).expect("valid expected date");
        assert_eq!(actual, expected, "Easter Sunday mismatch for year {year}");
    }
}

#[test]
fn computes_national_holidays_for_all_eight_eu_countries() {
    // 2025 Easter Sunday = 2025-04-20
    // Good Friday = 2025-04-18, Easter Monday = 2025-04-21,
    // Ascension = 2025-05-29, Whit Monday = 2025-06-09.
    let d = |iso: &str| CivilDate::parse(iso).expect("valid date");

    // FR: 11 national statutory holidays (Good Friday is NOT national in FR).
    let fr = HolidayCalendar::for_country(CountryCode::Fr);
    assert!(fr.is_holiday(d("2025-01-01")));
    assert!(!fr.is_holiday(d("2025-04-18"))); // Good Friday not national in FR
    assert!(fr.is_holiday(d("2025-04-21"))); // Easter Monday
    assert!(fr.is_holiday(d("2025-05-01")));
    assert!(fr.is_holiday(d("2025-05-08")));
    assert!(fr.is_holiday(d("2025-05-29"))); // Ascension
    assert!(fr.is_holiday(d("2025-06-09"))); // Whit Monday
    assert!(fr.is_holiday(d("2025-07-14")));
    assert!(fr.is_holiday(d("2025-08-15")));
    assert!(fr.is_holiday(d("2025-11-01")));
    assert!(fr.is_holiday(d("2025-11-11")));
    assert!(fr.is_holiday(d("2025-12-25")));
    assert_eq!(fr.holidays_in_year(2025).expect("valid").len(), 11);

    // DE: 9 federal nationwide holidays (includes Good Friday, Oct 3, Dec 26).
    let de = HolidayCalendar::for_country(CountryCode::De);
    assert!(de.is_holiday(d("2025-04-18"))); // Karfreitag
    assert!(de.is_holiday(d("2025-04-21"))); // Ostermontag
    assert!(de.is_holiday(d("2025-05-29"))); // Christi Himmelfahrt
    assert!(de.is_holiday(d("2025-06-09"))); // Pfingstmontag
    assert!(de.is_holiday(d("2025-10-03"))); // Tag der Deutschen Einheit
    assert!(de.is_holiday(d("2025-12-26")));
    assert_eq!(de.holidays_in_year(2025).expect("valid").len(), 9);

    // ES: 10 nationwide holidays (includes Jan 6, Good Friday, Oct 12, Dec 6, Dec 8).
    let es = HolidayCalendar::for_country(CountryCode::Es);
    assert!(es.is_holiday(d("2025-01-06")));
    assert!(es.is_holiday(d("2025-04-18"))); // Viernes Santo
    assert!(!es.is_holiday(d("2025-04-21"))); // Easter Monday is regional in ES
    assert!(es.is_holiday(d("2025-10-12")));
    assert!(es.is_holiday(d("2025-12-06")));
    assert!(es.is_holiday(d("2025-12-08")));
    assert_eq!(es.holidays_in_year(2025).expect("valid").len(), 10);

    // IT: 12 national holidays (includes Jan 6, Apr 25, Jun 2, Dec 8, Dec 26, Easter Sun/Mon).
    let it = HolidayCalendar::for_country(CountryCode::It);
    assert!(it.is_holiday(d("2025-01-06")));
    assert!(it.is_holiday(d("2025-04-20"))); // Pasqua
    assert!(it.is_holiday(d("2025-04-21"))); // Pasquetta
    assert!(it.is_holiday(d("2025-04-25")));
    assert!(it.is_holiday(d("2025-06-02")));
    assert!(it.is_holiday(d("2025-12-08")));
    assert!(it.is_holiday(d("2025-12-26")));
    assert_eq!(it.holidays_in_year(2025).expect("valid").len(), 12);

    // NL: Koningsdag moves from Sunday Apr 27 to Saturday Apr 26 in 2025, stays Apr 27 in 2026.
    let nl = HolidayCalendar::for_country(CountryCode::Nl);
    assert!(nl.is_holiday(d("2025-04-26"))); // Koningsdag observed Saturday
    assert!(!nl.is_holiday(d("2025-04-27")));
    assert!(nl.is_holiday(d("2026-04-27"))); // Koningsdag Monday
    assert!(nl.is_holiday(d("2025-05-05")));
    assert!(nl.is_holiday(d("2025-04-18"))); // Goede Vrijdag
    assert!(nl.is_holiday(d("2025-05-29"))); // Hemelvaartsdag
    assert!(nl.is_holiday(d("2025-06-09"))); // Tweede Pinksterdag

    // BE: 10 national holidays (includes Jul 21, Nov 11, Easter Mon, Ascension, Whit Mon).
    let be = HolidayCalendar::for_country(CountryCode::Be);
    assert!(be.is_holiday(d("2025-07-21")));
    assert!(be.is_holiday(d("2025-11-11")));
    assert!(be.is_holiday(d("2025-04-21")));
    assert!(be.is_holiday(d("2025-05-29")));
    assert!(be.is_holiday(d("2025-06-09")));
    assert_eq!(be.holidays_in_year(2025).expect("valid").len(), 10);

    // CH: Federal + national baseline (Jan 1, Good Friday, Easter Mon, Ascension, Whit Mon, Aug 1, Dec 25, Dec 26).
    let ch = HolidayCalendar::for_country(CountryCode::Ch);
    assert!(ch.is_holiday(d("2025-08-01")));
    assert!(ch.is_holiday(d("2025-04-18")));
    assert!(ch.is_holiday(d("2025-04-21")));
    assert!(ch.is_holiday(d("2025-05-29")));
    assert!(ch.is_holiday(d("2025-06-09")));
    assert!(ch.is_holiday(d("2025-12-26")));
    assert_eq!(ch.holidays_in_year(2025).expect("valid").len(), 8);

    // LU: 11 national holidays since 2019 (May 9 Europe Day introduced in 2019; Jun 23 National Day).
    let lu = HolidayCalendar::for_country(CountryCode::Lu);
    assert!(lu.is_holiday(d("2025-05-09")));
    assert!(!lu.is_holiday(d("2018-05-09")));
    assert!(lu.is_holiday(d("2025-06-23")));
    assert!(lu.is_holiday(d("2025-12-26")));
    assert!(lu.is_holiday(d("2025-04-21")));
    assert!(lu.is_holiday(d("2025-05-29")));
    assert!(lu.is_holiday(d("2025-06-09")));
    assert_eq!(lu.holidays_in_year(2025).expect("valid").len(), 11);
    assert_eq!(lu.holidays_in_year(2018).expect("valid").len(), 10);
}

#[test]
fn applies_custom_holiday_additions_and_removals_and_rolls_business_days() {
    let d = |iso: &str| CivilDate::parse(iso).expect("valid date");

    // Alsace-Moselle plant in France: adds Good Friday (2025-04-18) and Dec 26, removes Whit Monday.
    let overrides = HolidayOverrides::new()
        .with_added(d("2025-04-18"))
        .with_added(d("2025-12-26"))
        .with_removed(d("2025-06-09"));
    let alsace = HolidayCalendar::for_country(CountryCode::Fr).with_overrides(overrides);

    assert!(alsace.is_holiday(d("2025-04-18")));
    assert!(alsace.is_holiday(d("2025-12-26")));
    assert!(!alsace.is_holiday(d("2025-06-09")));

    // Default RollDirection is conservative PreviousBusinessDay.
    assert_eq!(RollDirection::default(), RollDirection::PreviousBusinessDay);

    // 2025-04-21 is Easter Monday (holiday), 2025-04-20 is Sunday, 2025-04-19 is Saturday (open).
    assert_eq!(
        d("2025-04-21")
            .roll_business_day(&alsace, RollDirection::default())
            .expect("roll back"),
        d("2025-04-19")
    );
    // Explicit NextBusinessDay rolls forward to Tuesday 2025-04-22.
    assert_eq!(
        d("2025-04-21")
            .roll_business_day(&alsace, RollDirection::NextBusinessDay)
            .expect("roll forward"),
        d("2025-04-22")
    );

    // If Saturday 2025-04-19 is also closed at the plant, rolling back from Easter Monday skips
    // Monday (holiday), Sunday, Saturday (plant closure), and Good Friday (Alsace override) -> Thu 2025-04-17.
    let closed_sat = alsace.with_added_holiday(d("2025-04-19"));
    assert_eq!(
        d("2025-04-21")
            .roll_business_day(&closed_sat, RollDirection::PreviousBusinessDay)
            .expect("roll back across 4-day closure"),
        d("2025-04-17")
    );

    // A normal working day is returned unchanged in both directions.
    assert_eq!(
        d("2025-04-22")
            .roll_business_day(&closed_sat, RollDirection::PreviousBusinessDay)
            .expect("unchanged"),
        d("2025-04-22")
    );
    assert_eq!(
        d("2025-04-22")
            .roll_business_day(&closed_sat, RollDirection::NextBusinessDay)
            .expect("unchanged"),
        d("2025-04-22")
    );
}
