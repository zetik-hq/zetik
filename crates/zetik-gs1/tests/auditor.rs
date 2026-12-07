//! Black-box integration tests for the multi-format GS1 parser and `Gs1AuditReport` auditor.

// Rust guideline compliant 2026-10-09

use zetik_crypto::{ShortAuthTagKey, TagBitLength};
use zetik_gs1::{
    AimSymbologyId, AuditError, AuditErrorKind, AuditWarning, AuditWarningKind, AuthTagAuditStatus,
    DigitalLinkUri, EncodedGs1, Gs1AuditOptions, Gs1AuditReport, Gs1Element, Gs1InputFormat,
    ProfileAuditResult, RegulatoryProfile, RelationDiagnostic, RelationViolationKind, audit_gs1,
    audit_gs1_with_options, compute_auth_tag_element, detect_gs1_format,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_auditor_types_are_send_and_sync() {
    assert_send_sync::<AimSymbologyId>();
    assert_send_sync::<AuditError>();
    assert_send_sync::<AuditErrorKind>();
    assert_send_sync::<AuditWarning>();
    assert_send_sync::<AuditWarningKind>();
    assert_send_sync::<AuthTagAuditStatus>();
    assert_send_sync::<Gs1AuditOptions<'_>>();
    assert_send_sync::<Gs1AuditReport>();
    assert_send_sync::<Gs1InputFormat>();
    assert_send_sync::<ProfileAuditResult>();
    assert_send_sync::<RegulatoryProfile>();
}

#[test]
fn detects_and_parses_raw_element_strings_with_optional_aim_identifiers() {
    let raw = "01095060001343521727021810LOT42\x1D21SER99";
    assert_eq!(detect_gs1_format(raw), Gs1InputFormat::RawElementString);

    let report = audit_gs1(raw);
    assert!(report.is_valid(), "expected valid report: {report:?}");
    assert!(!report.has_warnings());
    assert_eq!(report.format(), Gs1InputFormat::RawElementString);
    assert_eq!(report.symbology(), None);
    assert_eq!(report.syntax_errors(), []);
    assert_eq!(report.relation_diagnostics(), []);
    assert_eq!(report.warnings(), []);
    assert_eq!(report.elements().len(), 4);
    assert_eq!(report.elements()[0].ai(), "01");
    assert_eq!(report.elements()[0].value(), "09506000134352");
    assert_eq!(report.elements()[1].ai(), "17");
    assert_eq!(report.elements()[2].ai(), "10");
    assert_eq!(report.elements()[2].value(), "LOT42");
    assert_eq!(report.elements()[3].ai(), "21");
    assert_eq!(report.elements()[3].value(), "SER99");
    assert!(report.optimized().is_some());

    for (prefix, expected_sym) in [
        ("]C1", AimSymbologyId::Gs1128),
        ("]d2", AimSymbologyId::Gs1DataMatrix),
        ("]Q3", AimSymbologyId::Gs1QrCode),
    ] {
        let with_aim = format!("{prefix}{raw}");
        let sym_report = audit_gs1(&with_aim);
        assert!(sym_report.is_valid(), "prefix {prefix} must be valid");
        assert_eq!(sym_report.symbology(), Some(expected_sym));
        assert_eq!(sym_report.elements(), report.elements());
        assert_eq!(expected_sym.as_str(), prefix);
    }
}

#[test]
fn detects_and_parses_parenthesized_hri_and_digital_link_uris() {
    let hri = "(01)09506000134352(17)270218(10)LOT42(21)SER99";
    assert_eq!(detect_gs1_format(hri), Gs1InputFormat::Hri);

    let hri_report = audit_gs1(hri);
    assert!(hri_report.is_valid(), "expected valid HRI: {hri_report:?}");
    assert_eq!(hri_report.format(), Gs1InputFormat::Hri);
    assert_eq!(hri_report.elements().len(), 4);
    assert_eq!(hri_report.warnings(), []);

    let dl = "https://id.gs1.org/01/09506000134352/10/LOT42/21/SER99?17=270218";
    assert_eq!(detect_gs1_format(dl), Gs1InputFormat::DigitalLink);

    let dl_report = audit_gs1(dl);
    assert!(
        dl_report.is_valid(),
        "expected valid Digital Link: {dl_report:?}"
    );
    assert_eq!(dl_report.format(), Gs1InputFormat::DigitalLink);
    assert_eq!(dl_report.elements().len(), 4);
    assert_eq!(
        dl_report.digital_link().map(DigitalLinkUri::as_str),
        Some("https://id.gs1.org/01/09506000134352/10/LOT42/21/SER99?17=270218")
    );
}

#[test]
fn aggregates_multiple_errors_in_single_pass_for_raw_element_string() {
    // Combines:
    // - AI 01 with wrong Modulo-10 check digit (9 instead of 2)
    // - AI 17 with illegal calendar date (Feb 30)
    // - Unknown AI prefix 5555 (no GS1 AI starts with 55) terminated by FNC1 so auditing continues
    // - AI 02 (mutually exclusive with 01, and missing companion 37)
    let raw = "]C10109506000134359172602305555BAD\x1D0209506000134352";
    let report = audit_gs1(raw);

    assert!(!report.is_valid());
    assert_eq!(report.symbology(), Some(AimSymbologyId::Gs1128));
    assert!(report.optimized().is_none());

    let error_kinds: Vec<AuditErrorKind> = report
        .syntax_errors()
        .iter()
        .map(AuditError::kind)
        .collect();
    assert!(
        error_kinds.contains(&AuditErrorKind::InvalidCheckDigit),
        "missing InvalidCheckDigit in {error_kinds:?}"
    );
    assert!(
        error_kinds.contains(&AuditErrorKind::InvalidDate),
        "missing InvalidDate in {error_kinds:?}"
    );
    assert!(
        error_kinds.contains(&AuditErrorKind::UnknownAi),
        "missing UnknownAi in {error_kinds:?}"
    );

    let rel_kinds: Vec<RelationViolationKind> = report
        .relation_diagnostics()
        .iter()
        .map(RelationDiagnostic::kind)
        .collect();
    assert!(
        rel_kinds.contains(&RelationViolationKind::MutuallyExclusive),
        "missing MutuallyExclusive in {rel_kinds:?}"
    );
    assert!(
        rel_kinds.contains(&RelationViolationKind::MissingMandatoryAssociation),
        "missing MissingMandatoryAssociation in {rel_kinds:?}"
    );
}

#[test]
fn aggregates_multiple_errors_in_single_pass_for_hri() {
    // Bad GTIN check digit + illegal Feb 29 (non-leap 2026) + unknown AI + mutually exclusive 02 + orphan 02.
    let hri = "(01)09506000134359(17)260229(9999)XYZ(10)LOT1(02)09506000134352";
    let report = audit_gs1(hri);

    assert!(!report.is_valid());
    assert_eq!(report.format(), Gs1InputFormat::Hri);

    let error_kinds: Vec<AuditErrorKind> = report
        .syntax_errors()
        .iter()
        .map(AuditError::kind)
        .collect();
    assert!(error_kinds.contains(&AuditErrorKind::InvalidCheckDigit));
    assert!(error_kinds.contains(&AuditErrorKind::InvalidDate));
    assert!(error_kinds.contains(&AuditErrorKind::UnknownAi));

    // Valid elements (10 and 02) were still extracted.
    let valid_ais: Vec<&str> = report.elements().iter().map(Gs1Element::ai).collect();
    assert_eq!(valid_ais, vec!["10", "02"]);

    // Relational diagnostics are cleanly separated from syntax errors.
    assert!(
        report
            .relation_diagnostics()
            .iter()
            .any(|d| d.kind() == RelationViolationKind::MutuallyExclusive)
    );
    assert!(
        report
            .relation_diagnostics()
            .iter()
            .any(|d| d.kind() == RelationViolationKind::MissingMandatoryAssociation)
    );
    // 02 (predefined-length) appeared after 10 (variable-length) -> SuboptimalOrder warning.
    assert!(
        report
            .warnings()
            .iter()
            .any(|w| w.kind() == AuditWarningKind::SuboptimalOrder)
    );
}

#[test]
fn aggregates_multiple_errors_in_single_pass_for_digital_link() {
    // Combines:
    // - HTTP (fails Sunrise 2027 profile)
    // - Invalid GTIN check digit (01)
    // - Out-of-order path qualifier (10 after 21)
    // - Illegal YYMMDD date (17=260230)
    // - Unknown AI in query (9999=BAD)
    // - Forbidden URI fragment (#frag)
    let uri = "http://id.gs1.org/01/09506000134359/21/SER1/10/LOT1?17=260230&9999=BAD#frag";
    let options = Gs1AuditOptions::new().with_profile(RegulatoryProfile::Sunrise2027);
    let report = audit_gs1_with_options(uri, &options);

    assert!(!report.is_valid());
    assert_eq!(report.format(), Gs1InputFormat::DigitalLink);
    assert!(report.digital_link().is_none());

    let error_kinds: Vec<AuditErrorKind> = report
        .syntax_errors()
        .iter()
        .map(AuditError::kind)
        .collect();
    assert!(
        error_kinds
            .iter()
            .filter(|&&k| k == AuditErrorKind::DigitalLinkSyntax)
            .count()
            >= 2,
        "expected both fragment and out-of-order qualifier DigitalLinkSyntax errors: {error_kinds:?}"
    );
    assert!(error_kinds.contains(&AuditErrorKind::InvalidCheckDigit));
    assert!(error_kinds.contains(&AuditErrorKind::InvalidDate));
    assert!(error_kinds.contains(&AuditErrorKind::UnknownAi));

    let profile = report
        .profile_result()
        .expect("Sunrise 2027 profile result must be present");
    assert!(!profile.is_compliant());
    assert_eq!(profile.profile(), RegulatoryProfile::Sunrise2027);
    assert!(
        profile.violations().len() >= 2,
        "expected HTTP scheme and invalid GTIN violations: {:?}",
        profile.violations()
    );
}

#[test]
fn detects_missing_superfluous_trailing_and_suboptimal_fnc1_separators() {
    // 1. Missing FNC1 after non-predefined fixed-length AI 7001 (len 13) followed by AI 01.
    let missing_fnc1 = "700112345678901230109506000134352";
    let report = audit_gs1(missing_fnc1);
    assert!(!report.is_valid());
    assert!(
        report
            .syntax_errors()
            .iter()
            .any(|e| e.kind() == AuditErrorKind::MissingFnc1 && e.ai() == Some("7001")),
        "expected MissingFnc1 for AI 7001: {:?}",
        report.syntax_errors()
    );
    // Both 7001 and 01 were still parsed cleanly in the same pass.
    assert_eq!(report.elements().len(), 2);

    // 2. Superfluous FNC1 after predefined-length AI 01 -> warning only, still valid.
    let superfluous = "0109506000134352\x1D10LOT42";
    let report = audit_gs1(superfluous);
    assert!(report.is_valid(), "warnings must not block validity");
    assert!(report.has_warnings());
    assert!(
        report
            .warnings()
            .iter()
            .any(|w| w.kind() == AuditWarningKind::SuperfluousFnc1 && w.ai() == Some("01"))
    );

    // 3. Trailing FNC1 at end of element string -> warning only, still valid.
    let trailing = "010950600013435210LOT42\x1D";
    let report = audit_gs1(trailing);
    assert!(report.is_valid());
    assert!(
        report
            .warnings()
            .iter()
            .any(|w| w.kind() == AuditWarningKind::TrailingFnc1 && w.ai() == Some("10"))
    );

    // 4. Suboptimal ordering: variable-length 10 before predefined-length 01.
    let suboptimal = "10LOT42\x1D0109506000134352";
    let report = audit_gs1(suboptimal);
    assert!(report.is_valid());
    assert!(report.has_warnings());
    assert!(
        report
            .warnings()
            .iter()
            .any(|w| w.kind() == AuditWarningKind::SuboptimalOrder && w.ai() == Some("01"))
    );
    assert_eq!(
        report.optimized().map(EncodedGs1::element_string),
        Some("010950600013435210LOT42")
    );
}

#[test]
fn audits_regulatory_profiles_sunrise_2027_and_eu_battery_passport_2027() {
    let valid_sunrise = "https://id.gs1.org/01/09506000134352/10/LOT42";
    let report = audit_gs1_with_options(
        valid_sunrise,
        &Gs1AuditOptions::new().with_profile(RegulatoryProfile::Sunrise2027),
    );
    assert!(report.is_valid());
    assert!(
        report
            .profile_result()
            .expect("profile result")
            .is_compliant()
    );

    // EU Battery Passport 2027 missing AI 21 and AI 91 -> both violations reported together.
    let battery_missing = audit_gs1_with_options(
        valid_sunrise,
        &Gs1AuditOptions::new().with_profile(RegulatoryProfile::EuBatteryPassport2027 {
            require_auth_tag_91: true,
        }),
    );
    assert!(!battery_missing.is_valid());
    let profile = battery_missing.profile_result().expect("profile result");
    assert!(!profile.is_compliant());
    assert_eq!(profile.violations().len(), 2);

    // Raw element string audited against Sunrise 2027 flags non-Digital-Link format.
    let raw_vs_sunrise = audit_gs1_with_options(
        "010950600013435210LOT42",
        &Gs1AuditOptions::new().with_profile(RegulatoryProfile::Sunrise2027),
    );
    assert!(!raw_vs_sunrise.is_valid());
    assert!(
        !raw_vs_sunrise
            .profile_result()
            .expect("profile result")
            .is_compliant()
    );
}

#[test]
fn verifies_ai_91_kmac256_auth_tag_across_all_three_formats_and_detects_tampering() {
    let key = ShortAuthTagKey::from_bytes([0x5A_u8; 32]);
    let wrong_key = ShortAuthTagKey::from_bytes([0xA5_u8; 32]);

    let base_elements = vec![
        Gs1Element::new("01", "09506000134352").expect("valid GTIN"),
        Gs1Element::new("10", "BAT2027").expect("valid lot"),
        Gs1Element::new("21", "CELL0001").expect("valid serial"),
    ];
    let tag_el = compute_auth_tag_element(&key, &base_elements, TagBitLength::Bits96)
        .expect("compute AI 91 tag");
    let tag_val = tag_el.value();

    let raw = format!("]d2010950600013435210BAT2027\x1D21CELL0001\x1D91{tag_val}");
    let hri = format!("(01)09506000134352(10)BAT2027(21)CELL0001(91){tag_val}");
    let dl =
        format!("https://dpp.zetik.example/01/09506000134352/10/BAT2027/21/CELL0001?91={tag_val}");

    let opts = Gs1AuditOptions::new().with_auth_tag_key(&key, TagBitLength::Bits96);

    // Verify redacted Debug on Gs1AuditOptions never exposes secret key material.
    let debug_str = format!("{opts:?}");
    assert!(
        !debug_str.contains("5a5a") && !debug_str.contains("90, 90, 90"),
        "Gs1AuditOptions Debug must redact key bytes: {debug_str}"
    );

    for payload in [&raw, &hri, &dl] {
        let report = audit_gs1_with_options(payload, &opts);
        assert!(
            report.is_valid(),
            "payload `{payload}` must verify: {report:?}"
        );
        assert_eq!(
            report.auth_tag_status(),
            Some(&AuthTagAuditStatus::Verified)
        );
    }

    // Full EU Battery Passport 2027 + AI 91 KMAC256 combined check.
    let dpp_opts = Gs1AuditOptions::new()
        .with_profile(RegulatoryProfile::EuBatteryPassport2027 {
            require_auth_tag_91: true,
        })
        .with_auth_tag_key(&key, TagBitLength::Bits96);
    let dpp_report = audit_gs1_with_options(&dl, &dpp_opts);
    assert!(dpp_report.is_valid());
    assert!(
        dpp_report
            .profile_result()
            .expect("profile result")
            .is_compliant()
    );
    assert_eq!(
        dpp_report.auth_tag_status(),
        Some(&AuthTagAuditStatus::Verified)
    );

    // Tampered payload (single char changed in AI 21) -> Failed.
    let tampered_dl =
        format!("https://dpp.zetik.example/01/09506000134352/10/BAT2027/21/CELL0002?91={tag_val}");
    let tampered_report = audit_gs1_with_options(&tampered_dl, &opts);
    assert!(!tampered_report.is_valid());
    assert!(matches!(
        tampered_report.auth_tag_status(),
        Some(AuthTagAuditStatus::Failed { .. })
    ));

    // Wrong key -> Failed.
    let wrong_opts = Gs1AuditOptions::new().with_auth_tag_key(&wrong_key, TagBitLength::Bits96);
    let wrong_report = audit_gs1_with_options(&dl, &wrong_opts);
    assert!(!wrong_report.is_valid());
    assert!(matches!(
        wrong_report.auth_tag_status(),
        Some(AuthTagAuditStatus::Failed { .. })
    ));

    // Missing AI 91 -> MissingTag.
    let no_tag_dl = "https://dpp.zetik.example/01/09506000134352/10/BAT2027/21/CELL0001";
    let missing_report = audit_gs1_with_options(no_tag_dl, &opts);
    assert!(!missing_report.is_valid());
    assert_eq!(
        missing_report.auth_tag_status(),
        Some(&AuthTagAuditStatus::MissingTag)
    );
}

#[test]
fn handles_empty_inputs_explicit_format_overrides_dd00_and_reference_years() {
    let empty_report = audit_gs1("");
    assert!(!empty_report.is_valid());
    assert_eq!(
        empty_report.syntax_errors()[0].kind(),
        AuditErrorKind::EmptyInput
    );

    let aim_only = audit_gs1("]C1");
    assert!(!aim_only.is_valid());
    assert_eq!(aim_only.symbology(), Some(AimSymbologyId::Gs1128));
    assert_eq!(
        aim_only.syntax_errors()[0].kind(),
        AuditErrorKind::EmptyInput
    );

    // Explicit format override forces HRI parser on a raw string -> MalformedSyntax.
    let forced = audit_gs1_with_options(
        "0109506000134352",
        &Gs1AuditOptions::new().with_format(Gs1InputFormat::Hri),
    );
    assert!(!forced.is_valid());
    assert_eq!(forced.format(), Gs1InputFormat::Hri);
    assert_eq!(
        forced.syntax_errors()[0].kind(),
        AuditErrorKind::MalformedSyntax
    );

    // DD=00 end-of-month date with explicit reference year succeeds.
    let dd00 = audit_gs1_with_options(
        "(01)09506000134352(17)270200",
        &Gs1AuditOptions::new().with_reference_year(2026),
    );
    assert!(dd00.is_valid());
    assert_eq!(dd00.elements().len(), 2);

    // Unsupported AIM prefix reports MalformedSyntax yet still audits the following GTIN.
    let bad_aim = audit_gs1("]E00109506000134352");
    assert!(!bad_aim.is_valid());
    assert_eq!(
        bad_aim.syntax_errors()[0].kind(),
        AuditErrorKind::MalformedSyntax
    );
    assert_eq!(bad_aim.elements().len(), 1);
    assert_eq!(bad_aim.elements()[0].ai(), "01");
}

#[test]
fn detects_missing_fnc1_after_non_predefined_fixed_ai_when_later_fnc1_exists() {
    // AI 7001 is fixed-length (13 digits) but non-predefined, so FNC1 is required before AI 10.
    // A later 0x1D between AI 10 and AI 21 must not mask the missing FNC1 after AI 7001.
    let raw = "7001123456789012310LOT1\x1D21SER1";
    let report = audit_gs1(raw);

    assert!(!report.is_valid());
    assert!(
        report
            .syntax_errors()
            .iter()
            .any(|e| e.kind() == AuditErrorKind::MissingFnc1 && e.ai() == Some("7001")),
        "expected MissingFnc1 for AI 7001, got: {:?}",
        report.syntax_errors()
    );
    let parsed: Vec<(&str, &str)> = report
        .elements()
        .iter()
        .map(|e| (e.ai(), e.value()))
        .collect();
    assert_eq!(
        parsed,
        vec![("7001", "1234567890123"), ("10", "LOT1"), ("21", "SER1"),]
    );
}

#[test]
fn hri_parser_preserves_literal_parentheses_inside_cset82_values() {
    let hri = "(01)09506000134352(10)LOT(1)(21)SER(A)";
    let report = audit_gs1(hri);

    assert!(
        report.is_valid(),
        "expected valid HRI with CSET 82 parentheses, got syntax={:?} rel={:?}",
        report.syntax_errors(),
        report.relation_diagnostics()
    );
    let parsed: Vec<(&str, &str)> = report
        .elements()
        .iter()
        .map(|e| (e.ai(), e.value()))
        .collect();
    assert_eq!(
        parsed,
        vec![("01", "09506000134352"), ("10", "LOT(1)"), ("21", "SER(A)"),]
    );
}
