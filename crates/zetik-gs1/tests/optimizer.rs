//! Black-box integration tests for the GS1 Section 7.8.4 `FNC1 (0x1D)` optimizer
//! and `EncodedGs1` output contract.

// Rust guideline compliant 2026-10-09

use zetik_gs1::{EncodedGs1, FNC1_SEPARATOR, Gs1Builder, Gs1Element, Gs1Error, Gs1Token};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_optimizer_types_are_send_and_sync() {
    assert_send_sync::<Gs1Builder>();
    assert_send_sync::<EncodedGs1>();
    assert_send_sync::<Gs1Token>();
}

#[test]
fn predefined_length_ais_move_to_front_without_fnc1_and_preserve_group_order() {
    // Caller supplies variable-length AIs interleaved with Section 7.8.4 predefined-length AIs.
    // Input order:
    //   10 (variable), 17 (predefined), 21 (variable), 01 (predefined), 3103 (predefined), 91 (variable)
    // Expected Predefined-Length group order: 17, 01, 3103 (no 0x1D after any of them)
    // Expected Remaining group order:         10, 21, 91   (0x1D after 10 and 21, omitted after 91)
    let encoded = Gs1Builder::new()
        .ai("10", "LOT42")
        .ai("17", "270218")
        .ai("21", "SER99")
        .ai("01", "09506000134352")
        .ai("3103", "001250")
        .ai("91", "TAG12345")
        .build()
        .expect("valid GS1 payload must build");

    let ordered_ais: Vec<&str> = encoded.elements().iter().map(Gs1Element::ai).collect();
    assert_eq!(ordered_ais, vec!["17", "01", "3103", "10", "21", "91"]);

    assert_eq!(FNC1_SEPARATOR, '\x1D');
    assert_eq!(
        encoded.element_string(),
        "172702180109506000134352310300125010LOT42\x1D21SER99\x1D91TAG12345"
    );
    assert_eq!(
        encoded.hri(),
        "(17)270218(01)09506000134352(3103)001250(10)LOT42(21)SER99(91)TAG12345"
    );
    assert_eq!(encoded.to_string(), encoded.hri());
    assert_eq!(
        encoded.tokens(),
        &[
            Gs1Token::Data("172702180109506000134352310300125010LOT42".to_owned()),
            Gs1Token::Fnc1,
            Gs1Token::Data("21SER99".to_owned()),
            Gs1Token::Fnc1,
            Gs1Token::Data("91TAG12345".to_owned()),
        ]
    );
}

#[test]
fn non_predefined_fixed_length_ais_emit_fnc1_when_followed_and_omit_when_final() {
    // 7001 (13-digit fixed NSN), 8001 (14-digit fixed Roll), and 8018 (18-digit fixed GSRN)
    // are fixed-length AIs ABSENT from GS1 Section 7.8.4 and MUST emit 0x1D when non-final.
    let encoded = Gs1Builder::new()
        .ai("7001", "1234567890123")
        .ai("01", "09506000134352")
        .ai("8001", "12345678901234")
        .ai("8018", "095060001343500019")
        .build()
        .expect("valid payload with non-predefined fixed AIs");

    let ordered_ais: Vec<&str> = encoded.elements().iter().map(Gs1Element::ai).collect();
    assert_eq!(ordered_ais, vec!["01", "7001", "8001", "8018"]);

    assert_eq!(
        encoded.element_string(),
        "010950600013435270011234567890123\x1D800112345678901234\x1D8018095060001343500019"
    );
    assert!(
        !encoded.element_string().ends_with('\x1D'),
        "trailing FNC1 must be omitted"
    );
    assert_eq!(
        encoded.tokens(),
        &[
            Gs1Token::Data("010950600013435270011234567890123".to_owned()),
            Gs1Token::Fnc1,
            Gs1Token::Data("800112345678901234".to_owned()),
            Gs1Token::Fnc1,
            Gs1Token::Data("8018095060001343500019".to_owned()),
        ]
    );
}

#[test]
fn all_predefined_length_ais_produce_zero_fnc1_tokens() {
    // 00 (SSCC), 01 (GTIN), 11 (Prod Date), 17 (Exp Date), 20 (Variant), 414 (GLN)
    let encoded = Gs1Builder::new()
        .ai("00", "006141411234567890")
        .ai("01", "09506000134352")
        .ai("11", "260115")
        .ai("17", "270100")
        .ai("20", "01")
        .ai("414", "9506000134352")
        .build()
        .expect("all predefined-length payload must build");

    assert!(!encoded.element_string().contains('\x1D'));
    assert_eq!(
        encoded.tokens(),
        &[Gs1Token::Data(encoded.element_string().to_owned())]
    );
    assert_eq!(
        encoded.hri(),
        "(00)006141411234567890(01)09506000134352(11)260115(17)270100(20)01(414)9506000134352"
    );
}

#[test]
fn single_variable_length_ai_omits_trailing_fnc1() {
    let encoded = Gs1Builder::new()
        .ai("91", "INTERNAL-ONLY")
        .build()
        .expect("single AI 91 is valid");

    assert_eq!(encoded.element_string(), "91INTERNAL-ONLY");
    assert_eq!(encoded.hri(), "(91)INTERNAL-ONLY");
    assert_eq!(
        encoded.tokens(),
        &[Gs1Token::Data("91INTERNAL-ONLY".to_owned())]
    );
}

#[test]
fn builder_rejects_empty_payload_and_invalid_element_values() {
    assert!(matches!(
        Gs1Builder::new().build(),
        Err(Gs1Error::EmptyElementString)
    ));

    // Invalid GTIN check digit (last digit should be 2, not 9)
    assert!(matches!(
        Gs1Builder::new().ai("01", "09506000134359").build(),
        Err(Gs1Error::InvalidCheckDigit { .. })
    ));

    // Invalid calendar date (Feb 30)
    assert!(matches!(
        Gs1Builder::new()
            .ai("01", "09506000134352")
            .ai("17", "260230")
            .build(),
        Err(Gs1Error::InvalidDate { .. })
    ));
}

#[test]
fn encoded_gs1_from_elements_and_reference_year_window() {
    // Year 00 in reference year 2026 resolves to 2000 (leap year -> 000229 valid).
    // Year 00 in reference year 2080 resolves to 2100 (non-leap year -> 000229 invalid).
    let ok = Gs1Builder::new()
        .with_reference_year(2026)
        .ai("01", "09506000134352")
        .ai("11", "000229")
        .build();
    assert!(ok.is_ok());

    let err = Gs1Builder::new()
        .with_reference_year(2080)
        .ai("01", "09506000134352")
        .ai("11", "000229")
        .build();
    assert!(matches!(err, Err(Gs1Error::InvalidDate { .. })));

    let elems = vec![
        Gs1Element::new("10", "BATCH1").expect("valid lot"),
        Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
    ];
    let encoded = EncodedGs1::from_elements(elems).expect("valid elements");
    assert_eq!(encoded.element_string(), "010950600013435210BATCH1");
    assert_eq!(encoded.hri(), "(01)09506000134352(10)BATCH1");
}
