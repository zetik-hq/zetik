//! Black-box integration tests for float-free implicit decimals, `Gs1Element`,
//! AI prefix matching, and `Send + Sync` public type guarantees.

// Rust guideline compliant 2026-10-09

use zetik_gs1::{
    AiCharset, AiSpec, CheckDigitSpec, DateFormat, Gs1Date, Gs1Element, Gs1Error, ImplicitDecimal,
    match_ai_prefix,
};

const fn assert_send_sync<T: Send + Sync>() {}

const _: () = {
    assert_send_sync::<AiCharset>();
    assert_send_sync::<AiSpec>();
    assert_send_sync::<CheckDigitSpec>();
    assert_send_sync::<DateFormat>();
    assert_send_sync::<Gs1Date>();
    assert_send_sync::<Gs1Element>();
    assert_send_sync::<Gs1Error>();
    assert_send_sync::<ImplicitDecimal>();
};

#[test]
fn parses_implicit_decimal_measure_and_price_ais_without_floats() {
    // 3103 = Net weight (kg), 3 implied decimals: 001250 -> 1.250 kg
    let weight = ImplicitDecimal::from_ai_value("3103", "001250").expect("valid weight");
    assert_eq!(weight.mantissa(), 1250);
    assert_eq!(weight.decimals(), 3);
    assert_eq!(weight.to_string(), "1.250");

    // 3100 = Net weight (kg), 0 implied decimals: 000500 -> 500 kg
    let whole = ImplicitDecimal::from_ai_value("3100", "000500").expect("valid whole kg");
    assert_eq!(whole.mantissa(), 500);
    assert_eq!(whole.decimals(), 0);
    assert_eq!(whole.to_string(), "500");

    // 3696 = Logistic volume (yd^3), 6 implied decimals: 000005 -> 0.000005
    let small = ImplicitDecimal::from_ai_value("3696", "000005").expect("valid tiny volume");
    assert_eq!(small.mantissa(), 5);
    assert_eq!(small.decimals(), 6);
    assert_eq!(small.to_string(), "0.000005");

    // 3902 = Amount payable (local currency), 2 implied decimals: 1299 -> 12.99
    let amount = ImplicitDecimal::from_ai_value("3902", "1299").expect("valid amount");
    assert_eq!(amount.mantissa(), 1299);
    assert_eq!(amount.decimals(), 2);
    assert_eq!(amount.to_string(), "12.99");

    // 3912 = Amount payable with ISO 4217 currency prefix (978 = EUR): 978004995 -> 49.95
    let eur_amount = ImplicitDecimal::from_ai_value("3912", "978004995").expect("valid EUR amount");
    assert_eq!(eur_amount.mantissa(), 4995);
    assert_eq!(eur_amount.decimals(), 2);
    assert_eq!(eur_amount.to_string(), "49.95");

    // 3932 = Variable measure price with ISO 4217 currency prefix (840 = USD): 8401999 -> 19.99
    let usd_price = ImplicitDecimal::from_ai_value("3932", "8401999").expect("valid USD price");
    assert_eq!(usd_price.mantissa(), 1999);
    assert_eq!(usd_price.decimals(), 2);
    assert_eq!(usd_price.to_string(), "19.99");

    // 3942 = Percentage discount (N4): 1500 -> 15.00%
    let discount = ImplicitDecimal::from_ai_value("3942", "1500").expect("valid discount");
    assert_eq!(discount.mantissa(), 1500);
    assert_eq!(discount.decimals(), 2);
    assert_eq!(discount.to_string(), "15.00");

    // 3952 = Price per UoM (N6): 000450 -> 4.50
    let unit_price = ImplicitDecimal::from_ai_value("3952", "000450").expect("valid unit price");
    assert_eq!(unit_price.mantissa(), 450);
    assert_eq!(unit_price.decimals(), 2);
    assert_eq!(unit_price.to_string(), "4.50");

    // Non-decimal AI must be rejected
    assert!(matches!(
        ImplicitDecimal::from_ai_value("01", "09506000134352"),
        Err(Gs1Error::InvalidDecimal { .. })
    ));
    // Invalid scale (> 9) rejected by ImplicitDecimal::new
    assert!(matches!(
        ImplicitDecimal::new(100, 10),
        Err(Gs1Error::InvalidDecimal { .. })
    ));
}

#[test]
fn gs1_element_enforces_invariants_and_exposes_typed_accessors() {
    let gtin = Gs1Element::new("01", "09506000134352").expect("valid GTIN element");
    assert_eq!(gtin.ai(), "01");
    assert_eq!(gtin.value(), "09506000134352");
    assert_eq!(gtin.to_string(), "(01)09506000134352");
    assert!(gtin.spec().is_predefined_length());
    assert_eq!(gtin.as_date(), None);
    assert_eq!(gtin.as_implicit_decimal(), None);

    let expiry = Gs1Element::new("17", "270200").expect("valid expiry element");
    let date = expiry.as_date().expect("AI 17 yields Gs1Date");
    assert_eq!(date.year(), 2027);
    assert_eq!(date.month(), 2);
    assert_eq!(date.day(), 0);
    assert_eq!(date.resolve_end_of_month().day(), 28);

    // Reference-year constructor rejects 2100-02-29
    assert!(matches!(
        Gs1Element::with_reference_year("17", "000229", 2060),
        Err(Gs1Error::InvalidDate { .. })
    ));

    let weight = Gs1Element::new("3103", "002500").expect("valid weight element");
    let dec = weight
        .as_implicit_decimal()
        .expect("AI 3103 yields ImplicitDecimal");
    assert_eq!(dec.mantissa(), 2500);
    assert_eq!(dec.decimals(), 3);
    assert_eq!(dec.to_string(), "2.500");

    // Prefix matching for raw element string parsing
    let (matched_ai, spec) = match_ai_prefix("310300250010ABC").expect("prefix match");
    assert_eq!(matched_ai, "3103");
    assert_eq!(spec.implicit_decimals(), Some(3));
    assert_eq!(match_ai_prefix("0109506000134352").expect("GTIN").0, "01");
    assert_eq!(match_ai_prefix("4144006381333931").expect("GLN").0, "414");
    assert!(match_ai_prefix("XX1234").is_none());
}
