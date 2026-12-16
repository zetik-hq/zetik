//! Integration tests for deterministic `CivilDate` calendar arithmetic and EU holiday calendars.

// Rust guideline compliant 2026-10-09

use zetik_expr::{
    CivilDate, CountryCode, DateUnit, EvalContext, ExprError, Expression, Value, Weekday,
    days_in_month, is_leap_year,
};

const fn assert_send_sync<T: Send + Sync>() {}

const _: () = {
    assert_send_sync::<CivilDate>();
    assert_send_sync::<DateUnit>();
    assert_send_sync::<Weekday>();
};

#[test]
fn validates_calendar_bounds_and_century_leap_year_rules() {
    // Leap years: divisible by 400 (2000) and divisible by 4 not 100 (2024).
    assert!(is_leap_year(2000));
    assert!(is_leap_year(2024));
    assert_eq!(days_in_month(2000, 2), 29);
    assert_eq!(days_in_month(2024, 2), 29);
    assert_eq!(
        CivilDate::new(2000, 2, 29)
            .expect("2000 is leap")
            .to_string(),
        "2000-02-29"
    );
    assert_eq!(
        CivilDate::new(2024, 2, 29)
            .expect("2024 is leap")
            .to_string(),
        "2024-02-29"
    );

    // Non-leap years: regular year (2025) and century not divisible by 400 (2100, 1900).
    assert!(!is_leap_year(2025));
    assert!(!is_leap_year(2100));
    assert!(!is_leap_year(1900));
    assert_eq!(days_in_month(2025, 2), 28);
    assert_eq!(days_in_month(2100, 2), 28);

    assert!(matches!(
        CivilDate::new(2025, 2, 29),
        Err(ExprError::InvalidDate { .. })
    ));
    assert!(matches!(
        CivilDate::new(2100, 2, 29),
        Err(ExprError::InvalidDate { .. })
    ));
    assert!(matches!(
        CivilDate::new(2025, 0, 10),
        Err(ExprError::InvalidDate { .. })
    ));
    assert!(matches!(
        CivilDate::new(2025, 13, 10),
        Err(ExprError::InvalidDate { .. })
    ));
    assert!(matches!(
        CivilDate::new(2025, 4, 31),
        Err(ExprError::InvalidDate { .. })
    ));
    assert!(matches!(
        CivilDate::new(0, 1, 1),
        Err(ExprError::InvalidDate { .. })
    ));
    assert!(matches!(
        CivilDate::new(10_000, 1, 1),
        Err(ExprError::InvalidDate { .. })
    ));
}

#[test]
fn parses_iso_dates_and_computes_exact_epoch_days_and_weekdays() {
    let epoch = CivilDate::parse("1970-01-01").expect("valid ISO date");
    assert_eq!(epoch.year(), 1970);
    assert_eq!(epoch.month(), 1);
    assert_eq!(epoch.day(), 1);
    assert_eq!(epoch.to_epoch_days(), 0);
    assert_eq!(epoch.weekday(), Weekday::Thursday);
    assert_eq!(epoch.weekday().iso_number(), 4);
    assert_eq!(CivilDate::from_epoch_days(0).expect("epoch"), epoch);

    // Known independent reference dates and weekdays.
    let leap_2024 = CivilDate::parse("2024-02-29").expect("valid leap date");
    assert_eq!(leap_2024.weekday(), Weekday::Thursday);
    assert_eq!(
        CivilDate::from_epoch_days(leap_2024.to_epoch_days()).expect("round-trip"),
        leap_2024
    );

    let y2k_leap = CivilDate::parse("2000-02-29").expect("valid y2k leap date");
    assert_eq!(y2k_leap.weekday(), Weekday::Tuesday);
    assert_eq!(y2k_leap.to_epoch_days(), 11_016);
    assert_eq!(CivilDate::from_epoch_days(11_016).expect("y2k"), y2k_leap);

    let sunday = CivilDate::parse("2026-04-05").expect("Easter Sunday 2026");
    assert_eq!(sunday.weekday(), Weekday::Sunday);
    assert!(sunday.weekday().is_sunday());
    assert_eq!(sunday.weekday().iso_number(), 7);

    // Malformed ISO strings are rejected.
    assert!(matches!(
        CivilDate::parse("2026-4-5"),
        Err(ExprError::InvalidDate { .. })
    ));
    assert!(matches!(
        CivilDate::parse("2026/04/05"),
        Err(ExprError::InvalidDate { .. })
    ));
    assert!(matches!(
        CivilDate::parse("2025-02-29"),
        Err(ExprError::InvalidDate { .. })
    ));
}

#[test]
fn adds_and_subtracts_days_months_and_years_with_month_end_clamping() {
    let jan_31_2024 = CivilDate::new(2024, 1, 31).expect("valid");
    let jan_31_2025 = CivilDate::new(2025, 1, 31).expect("valid");

    // Month-end clamping on leap and non-leap February.
    assert_eq!(
        jan_31_2024.add_months(1).expect("valid"),
        CivilDate::new(2024, 2, 29).expect("valid")
    );
    assert_eq!(
        jan_31_2025.add_months(1).expect("valid"),
        CivilDate::new(2025, 2, 28).expect("valid")
    );

    // Subtracting months across year boundary and clamping to 30-day month.
    let mar_31_2024 = CivilDate::new(2024, 3, 31).expect("valid");
    assert_eq!(
        mar_31_2024.add_months(-1).expect("valid"),
        CivilDate::new(2024, 2, 29).expect("valid")
    );
    assert_eq!(
        jan_31_2025.add_months(-2).expect("valid"),
        CivilDate::new(2024, 11, 30).expect("valid")
    );

    // Leap day + 1 year clamps to Feb 28; + 4 years stays Feb 29; + 76 years (2100) clamps to Feb 28.
    let leap_day = CivilDate::new(2024, 2, 29).expect("valid");
    assert_eq!(
        leap_day.add_years(1).expect("valid"),
        CivilDate::new(2025, 2, 28).expect("valid")
    );
    assert_eq!(
        leap_day.add_years(4).expect("valid"),
        CivilDate::new(2028, 2, 29).expect("valid")
    );
    assert_eq!(
        leap_day.add_years(76).expect("valid"),
        CivilDate::new(2100, 2, 28).expect("valid")
    );

    // Exact day offsets and days_until.
    let start = CivilDate::new(2024, 2, 28).expect("valid");
    let after_two = start.add_days(2).expect("valid");
    assert_eq!(after_two, CivilDate::new(2024, 3, 1).expect("valid"));
    assert_eq!(start.days_until(after_two), 2);
    assert_eq!(after_two.days_until(start), -2);
    assert_eq!(after_two.add(-2, DateUnit::Days).expect("valid"), start);
    assert_eq!(
        jan_31_2025.add(1, DateUnit::Months).expect("valid"),
        CivilDate::new(2025, 2, 28).expect("valid")
    );
    assert_eq!(
        leap_day.add(1, DateUnit::Years).expect("valid"),
        CivilDate::new(2025, 2, 28).expect("valid")
    );

    // Overflow / out-of-range checks.
    assert!(matches!(
        CivilDate::new(9999, 12, 31).expect("valid").add_days(1),
        Err(ExprError::InvalidDate { .. })
    ));
    assert_eq!(start.add_days(i64::MAX), Err(ExprError::ArithmeticOverflow));
}

#[test]
fn snaps_dates_to_end_of_month() {
    assert_eq!(
        CivilDate::new(2024, 2, 10).expect("valid").end_of_month(),
        CivilDate::new(2024, 2, 29).expect("valid")
    );
    assert_eq!(
        CivilDate::new(2025, 2, 10).expect("valid").end_of_month(),
        CivilDate::new(2025, 2, 28).expect("valid")
    );
    assert_eq!(
        CivilDate::new(2026, 4, 1).expect("valid").end_of_month(),
        CivilDate::new(2026, 4, 30).expect("valid")
    );
    assert_eq!(
        CivilDate::new(2026, 12, 31).expect("valid").end_of_month(),
        CivilDate::new(2026, 12, 31).expect("valid")
    );
}

#[test]
fn evaluates_date_constructors_arithmetic_and_comparisons_in_dsl() {
    let d = |iso: &str| CivilDate::parse(iso).expect("valid date");

    // `today()` requires an explicit deterministic `reference_date` on EvalContext.
    let empty_ctx = EvalContext::new();
    let today_expr = Expression::parse("today()").expect("parse");
    assert!(matches!(
        today_expr.eval(&empty_ctx),
        Err(ExprError::InvalidArgument { .. })
    ));

    let ctx = EvalContext::new()
        .with_reference_date(d("2025-01-31"))
        .with_var("prod_date", d("2025-04-01"));

    assert_eq!(
        today_expr.eval(&ctx).expect("eval"),
        Value::Date(d("2025-01-31"))
    );
    assert_eq!(
        Expression::parse("date(\"2024-02-29\")")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Date(d("2024-02-29"))
    );
    assert_eq!(
        Expression::parse("date(2024, 2, 29)")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Date(d("2024-02-29"))
    );
    assert_eq!(
        Expression::parse("date_add(today(), 1, \"months\")")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Date(d("2025-02-28"))
    );
    assert_eq!(
        Expression::parse("date_sub(date(\"2024-03-01\"), 1, \"days\")")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Date(d("2024-02-29"))
    );
    assert_eq!(
        Expression::parse("end_of_month(date_add(prod_date, 1, \"months\"))")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Date(d("2025-05-31"))
    );
    assert_eq!(
        Expression::parse("date_diff(date(\"2025-04-21\"), prod_date)")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Int(20)
    );
    assert_eq!(
        Expression::parse("date(\"2025-04-21\") - prod_date")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Int(20)
    );
    assert_eq!(
        Expression::parse("concat(\"DLC: \", min(date(\"2025-05-01\"), prod_date))")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Str("DLC: 2025-04-01".to_owned())
    );
    assert_eq!(
        Expression::parse("date(\"2025-05-01\") > prod_date")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Bool(true)
    );
}

#[test]
fn evaluates_holiday_rolling_and_context_overrides_in_dsl() {
    let d = |iso: &str| CivilDate::parse(iso).expect("valid date");

    let ctx = EvalContext::new()
        .with_holiday_country(CountryCode::Fr)
        .with_var("prod_date", d("2025-04-01"))
        .with_added_holiday(d("2025-04-19"))
        .with_removed_holiday(d("2025-06-09"));

    // `roll_business_day` defaults to PreviousBusinessDay using EvalContext country + overrides.
    // prod_date (2025-04-01) + 20 days = 2025-04-21 (Easter Monday in FR).
    // 2025-04-20 is Sunday, 2025-04-19 is custom plant closure -> rolls back to Friday 2025-04-18.
    let dlc_back =
        Expression::parse("roll_business_day(date_add(prod_date, 20, \"days\"))").expect("parse");
    assert_eq!(
        dlc_back.eval(&ctx).expect("eval"),
        Value::Date(d("2025-04-18"))
    );

    // Explicit country "DE" also treats Good Friday 2025-04-18 as holiday -> rolls back to Thu 2025-04-17.
    let dlc_de = Expression::parse("roll_business_day(date_add(prod_date, 20, \"days\"), \"DE\")")
        .expect("parse");
    assert_eq!(
        dlc_de.eval(&ctx).expect("eval"),
        Value::Date(d("2025-04-17"))
    );

    // Explicit NextBusinessDay opt-in rolls forward to Tuesday 2025-04-22.
    let dlc_next =
        Expression::parse("roll_business_day(date_add(prod_date, 20, \"days\"), \"FR\", \"next\")")
            .expect("parse");
    assert_eq!(
        dlc_next.eval(&ctx).expect("eval"),
        Value::Date(d("2025-04-22"))
    );

    // `is_holiday` respects EvalContext removals and explicit country overrides.
    assert_eq!(
        Expression::parse("is_holiday(date(\"2025-06-09\"))")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Bool(false) // Removed in ctx
    );
    assert_eq!(
        Expression::parse("is_holiday(date(\"2025-04-18\"), \"DE\")")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Bool(true)
    );
    assert_eq!(
        Expression::parse("weekday(date(\"2025-04-20\"))")
            .expect("parse")
            .eval(&ctx)
            .expect("eval"),
        Value::Int(7)
    );
}
