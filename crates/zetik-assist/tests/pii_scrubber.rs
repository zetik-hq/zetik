//! Behavior tests for the mandatory geometry-preserving PII Scrubber (ADR-0006).

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use serde_json::json;
use zetik_assist::{MAX_SCRUB_INPUT_BYTES, PiiScrubber, ScrubError};
use zetik_gs1::audit_gs1;
use zetik_ir::{
    Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology, Canvas, DocumentId,
    Gs1Element as IrGs1Element, IrVersion, LabelDocument, Layer, MediaType, Orientation,
    VariableSpec,
};

#[test]
fn raw_gs1_element_string_keeps_ais_separators_and_recomputes_check_digits() {
    let pii = PiiScrubber::new();
    let original = "]C1010950600013435215260630\x1D10LOT42ab\x1D21SN-77Q";

    let scrubbed = pii
        .scrub_gs1_element_string(original)
        .expect("element string under the cap scrubs");

    assert_eq!(
        scrubbed,
        "]C1019999999999999715291231\x1D10XXX99xx\x1D21XX-99X"
    );
    let report = audit_gs1(&scrubbed);
    assert!(report.is_valid(), "{:?}", report.syntax_errors());
}

#[test]
fn hri_gs1_string_scrubs_sscc_and_dates_to_valid_synthetic_values() {
    let pii = PiiScrubber::new();

    let sscc = pii
        .scrub_gs1_element_string("(00)376123450000012340")
        .expect("HRI under the cap scrubs");
    let dated = pii
        .scrub_gs1_element_string("(01)04012345678901(15)270215(17)261100(10)A1b(2)")
        .expect("HRI under the cap scrubs");

    assert_eq!(sscc, "(00)999999999999999995");
    assert_eq!(dated, "(01)99999999999997(15)291231(17)291231(10)X9x(9)");
    for scrubbed in [&sscc, &dated] {
        let report = audit_gs1(scrubbed);
        assert!(report.is_valid(), "{report:?}");
    }
}

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = assert_send_sync::<PiiScrubber>();
const _: () = assert_send_sync::<ScrubError>();

#[test]
fn digital_link_keeps_scheme_and_path_ais_and_masks_host_and_values() {
    let pii = PiiScrubber::new();
    let original = "https://brand.example.com/01/09506000134352/10/Ab%2F1?17=270218&3103=001250";

    let scrubbed = pii
        .scrub_gs1_element_string(original)
        .expect("Digital Link under the cap scrubs");

    assert_eq!(
        scrubbed,
        "https://xxxxx.xxxxxxx.xxx/01/99999999999997/10/Xx%2F9?17=291231&3103=999999"
    );
    zetik_gs1::parse_digital_link(original).expect("fixture is a valid Digital Link");
    zetik_gs1::parse_digital_link(&scrubbed).expect("scrubbed Digital Link stays valid");
}

#[test]
fn every_entry_point_rejects_input_above_the_cap_before_scrubbing() {
    let pii = PiiScrubber::new();
    let oversized = "a".repeat(MAX_SCRUB_INPUT_BYTES + 1);
    let too_large = ScrubError::InputTooLarge {
        actual: MAX_SCRUB_INPUT_BYTES + 1,
        max: MAX_SCRUB_INPUT_BYTES,
    };

    assert_eq!(pii.scrub_text(&oversized), Err(too_large.clone()));
    assert_eq!(
        pii.scrub_gs1_element_string(&oversized),
        Err(too_large.clone())
    );
    assert_eq!(pii.scrub_gs1_value("", &oversized), Err(too_large.clone()));
    assert_eq!(
        pii.scrub_variables_json(&oversized, None),
        Err(too_large.clone())
    );
    assert_eq!(
        pii.scrub_printer_stream(oversized.as_bytes()),
        Err(too_large)
    );
}

#[test]
fn the_default_scrubber_is_the_only_configuration() {
    assert_eq!(PiiScrubber::default(), PiiScrubber::new());
}

#[test]
fn zpl_stream_scrubs_field_data_and_keeps_commands_and_barcode_control_codes() {
    let pii = PiiScrubber::new();
    let original = concat!(
        "^XA^CI28\r\n",
        "^FX Customer Jean Dupont^FS\r\n",
        "^KNLine-3 Printer,Dock 7^FS\r\n",
        "^FO50,50^A0N,30,30^FDJean Dupont^FS\r\n",
        "^FO50,100^BCN,100,Y,N,N^FD>;>80109506000134352>610LOT42ab>8>;21123^FS\r\n",
        "^FO50,250^BXN,6,200,,,,~^FD~1010950600013435210AB12^FS\r\n",
        "^FO50,350^BQN,2,5^FDMA,https://brand.example.com/01/09506000134352/10/AB12^FS\r\n",
        "^FO50,500^FH^FDCaf_C3_A9_1D^FS\r\n",
        "^FO50,550^A0N,30,30^FD2027-03-15^FS\r\n",
        "^XZ\r\n",
    );

    let scrubbed = pii
        .scrub_printer_stream(original.as_bytes())
        .expect("streams under the cap scrub");

    let expected = concat!(
        "^XA^CI28\r\n",
        "^FX Xxxxxxxx Xxxx Xxxxxx^FS\r\n",
        "^KNXxxx-9 Xxxxxxx,Xxxx 9^FS\r\n",
        "^FO50,50^A0N,30,30^FDXxxx Xxxxxx^FS\r\n",
        "^FO50,100^BCN,100,Y,N,N^FD>;>80199999999999997>610XXX99xx>8>;21999^FS\r\n",
        "^FO50,250^BXN,6,200,,,,~^FD~1019999999999999710XX99^FS\r\n",
        "^FO50,350^BQN,2,5^FDMA,https://xxxxx.xxxxxxx.xxx/01/99999999999997/10/XX99^FS\r\n",
        "^FO50,500^FH^FDXxx_C3_A4_1D^FS\r\n",
        "^FO50,550^A0N,30,30^FD2029-12-31^FS\r\n",
        "^XZ\r\n",
    );
    assert_eq!(
        String::from_utf8(scrubbed).expect("ZPL stays UTF-8"),
        expected
    );
}

#[test]
fn zpl_graphic_fields_are_blanked_with_their_geometry_kept() {
    let pii = PiiScrubber::new();
    let mut original = b"^XA^FO0,0^GFA,6,6,2,FFFF00F0FF0F^FS^FO9,9^GFB,4,4,2,".to_vec();
    original.extend_from_slice(&[0xFF, b'^', b'~', 0x41]);
    original.extend_from_slice(b"^FS^XZ");

    let scrubbed = pii
        .scrub_printer_stream(&original)
        .expect("streams under the cap scrub");

    assert_eq!(
        String::from_utf8(scrubbed).expect("blanked ZPL is ASCII"),
        "^XA^FO0,0^GFA,6,6,2,,,,^FS^FO9,9^GFA,4,4,2,,,^FS^XZ"
    );
    let blank = zetik_backends::decode_zpl_gfa(",,,", 2, 3).expect("blank rows decode");
    assert_eq!(blank, vec![0_u8; 6]);
}

#[test]
fn tspl_stream_scrubs_quoted_content_and_blanks_bitmaps() {
    let pii = PiiScrubber::new();
    let mut original = concat!(
        "SIZE 100 mm, 60 mm\r\n",
        "CLS\r\n",
        "TEXT 20,20,\"3\",0,1,1,\"Jean \\[\"]JD\\[\"] Dupont\"\r\n",
        "BARCODE 20,80,\"EAN128\",100,1,0,2,2,\"!102010950600013435210LOT42ab!10221123\"\r\n",
        "DMATRIX 20,200,200,200,\"~1010950600013435210AB12\"\r\n",
        "QRCODE 20,300,M,4,A,0,\"https://brand.example.com/01/09506000134352\"\r\n",
        "BITMAP 300,20,2,3,0,",
    )
    .as_bytes()
    .to_vec();
    original.extend_from_slice(&[0x00, 0x12, b'\r', b'\n', 0x80, 0x00]);
    original.extend_from_slice(b"\r\nPRINT 1,1\r\n");

    let scrubbed = pii
        .scrub_printer_stream(&original)
        .expect("streams under the cap scrub");

    let mut expected = concat!(
        "SIZE 100 mm, 60 mm\r\n",
        "CLS\r\n",
        "TEXT 20,20,\"3\",0,1,1,\"Xxxx \\[\"]XX\\[\"] Xxxxxx\"\r\n",
        "BARCODE 20,80,\"EAN128\",100,1,0,2,2,\"!102019999999999999710XXX99xx!10221999\"\r\n",
        "DMATRIX 20,200,200,200,\"~1019999999999999710XX99\"\r\n",
        "QRCODE 20,300,M,4,A,0,\"https://xxxxx.xxxxxxx.xxx/01/99999999999997\"\r\n",
        "BITMAP 300,20,2,3,0,",
    )
    .as_bytes()
    .to_vec();
    expected.extend_from_slice(&[0xFF; 6]);
    expected.extend_from_slice(b"\r\nPRINT 1,1\r\n");
    assert_eq!(scrubbed, expected);
}

#[test]
fn non_ascii_text_keeps_its_utf8_byte_length_and_display_width() {
    let pii = PiiScrubber::new();
    // 2-byte Latin and Cyrillic, wide CJK/kana/Hangul, a 2-byte and a 3-byte digit,
    // a fullwidth digit, a 3-byte capital, a 4-byte math capital and a 4-byte wide ideograph.
    let original = "Zoë Ñandú Жора 東京タワー 서울 ٣ ३ ７ ẞ 𝔄 𠀋";

    let scrubbed = pii.scrub_text(original).expect("text under the cap scrubs");

    assert_eq!(
        scrubbed,
        "Xxä Äxxxä Ääää ｘｘｘｘｘ ｘｘ ² ⁹ ９ Ẋ 𝐗 \u{20000}"
    );
    assert_eq!(scrubbed.len(), original.len(), "UTF-8 byte length is kept");
    assert_eq!(
        pii.scrub_text(&scrubbed).expect("placeholders scrub"),
        scrubbed,
        "placeholders are fixed points of the scrubber"
    );
}

#[test]
fn unknown_printer_protocols_keep_utf8_byte_length() {
    let pii = PiiScrubber::new();
    let original = "\x02L\r\n1911A0800100010東京 Zoë\r\nE\r\n";

    let scrubbed = pii
        .scrub_printer_stream(original.as_bytes())
        .expect("streams under the cap scrub");

    assert_eq!(
        String::from_utf8(scrubbed).expect("UTF-8 stays UTF-8"),
        "\x02X\r\n9999X9999999999ｘｘ Xxä\r\nX\r\n"
    );
}

#[test]
fn unknown_printer_protocols_fall_back_to_a_byte_class_map() {
    let pii = PiiScrubber::new();

    let scrubbed = pii
        .scrub_printer_stream(b"\x02L\r\n1911A0800100010Jean 42\xC3\xA9\xFF\r\nE\r\n")
        .expect("streams under the cap scrub");

    assert_eq!(
        scrubbed,
        b"\x02X\r\n9999X9999999999Xxxx 99\xC3\xA4x\r\nX\r\n".to_vec()
    );
}

fn erp_template() -> LabelDocument {
    let gs1_128 = Layer::Barcode1d(Barcode1dLayer {
        layer_id: "gs1_128".to_owned(),
        x_um: 2_000,
        y_um: 2_000,
        width_um: 96_000,
        height_um: 16_000,
        symbology: Barcode1dSymbology::Gs1128,
        target_module_um: 250,
        quiet_zone_modules: 10,
        show_human_readable: true,
        data_expr: None,
        gs1_elements: [
            ("01", "gtin14"),
            ("10", "lot"),
            ("21", "serial"),
            ("30", "count"),
        ]
        .into_iter()
        .map(|(ai, expr)| IrGs1Element {
            ai: ai.to_owned(),
            expr: expr.to_owned(),
        })
        .collect(),
        rotation: Orientation::Deg0,
    });
    let pallet = Layer::Barcode2d(Barcode2dLayer {
        layer_id: "pallet".to_owned(),
        x_um: 2_000,
        y_um: 20_000,
        width_um: 25_000,
        height_um: 25_000,
        symbology: Barcode2dSymbology::Gs1DataMatrix,
        target_module_um: 375,
        quiet_zone_modules: 2,
        digital_link_domain: None,
        data_expr: None,
        gs1_elements: vec![IrGs1Element {
            ai: "00".to_owned(),
            expr: "pallet".to_owned(),
        }],
        rotation: Orientation::Deg0,
    });
    let variables = [
        ("gtin14", VariableSpec::Gs1Gtin14 {}),
        ("best_before", VariableSpec::Date {}),
        (
            "qty",
            VariableSpec::Int {
                min: Some(1),
                max: Some(500),
            },
        ),
        (
            "lot",
            VariableSpec::String {
                regex: None,
                max_length: Some(20),
            },
        ),
        (
            "customer",
            VariableSpec::String {
                regex: None,
                max_length: None,
            },
        ),
    ]
    .into_iter()
    .map(|(name, spec)| (name.to_owned(), spec))
    .collect();
    LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_bytes([7_u8; 16]),
        canvas: Canvas {
            width_um: 100_000,
            height_um: 60_000,
            corner_radius_um: 0,
            gap_um: 3_000,
            media_type: MediaType::DirectThermal,
            orientation: Orientation::Deg0,
        },
        variables,
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers: vec![gs1_128, pallet],
    }
}

#[test]
fn erp_variables_follow_template_hints_and_stay_structurally_valid() {
    let pii = PiiScrubber::new();
    let original = json!({
        "gtin14": "04012345678901",
        "lot": "L2407-Ab",
        "serial": "SN0042",
        "count": "0042",
        "pallet": "376123450000012340",
        "best_before": "2027-03-15",
        "shipped_on": "2026-11-02",
        "qty": 250,
        "weight": 12.75,
        "customer": "Müller GmbH",
        "ship_to": "8 Rue Émile, Lyon",
        "batch_no": "20240115",
        "raw_gs1": "]C10104012345678901\u{1d}10ABC",
        "fragile": true,
        "note": null,
        "lines": [{ "sku": "AB-12", "qty": 3 }],
    });

    let scrubbed = pii
        .scrub_variables_json(&original.to_string(), Some(&erp_template()))
        .expect("variables under the cap scrub");

    let scrubbed: serde_json::Value =
        serde_json::from_str(&scrubbed).expect("scrubbed variables stay valid JSON");
    assert_eq!(
        scrubbed,
        json!({
            "gtin14": "99999999999997",
            "lot": "X9999-Xx",
            "serial": "XX9999",
            "count": "9999",
            "pallet": "999999999999999995",
            "best_before": "2029-12-31",
            "shipped_on": "2029-12-31",
            "qty": 500,
            "weight": 99.99,
            "customer": "Xäxxxx XxxX",
            "ship_to": "9 Xxx Äxxxx, Xxxx",
            "batch_no": "99999999",
            "raw_gs1": "]C10199999999999997\u{1d}10XXX",
            "fragile": true,
            "note": null,
            "lines": [{ "sku": "XX-99", "qty": 9 }],
        })
    );
}

#[test]
fn variables_without_template_use_value_heuristics() {
    let pii = PiiScrubber::new();
    let original = r#"{"ean":"5901234123457","expiry":"2027-01-31","name":"Zoë","n":-4711}"#;

    let scrubbed = pii
        .scrub_variables_json(original, None)
        .expect("variables under the cap scrub");

    let scrubbed: serde_json::Value =
        serde_json::from_str(&scrubbed).expect("scrubbed variables stay valid JSON");
    assert_eq!(
        scrubbed,
        json!({ "ean": "9999999999994", "expiry": "2029-12-31", "name": "Xxä", "n": -9999 })
    );
}

#[test]
fn malformed_variables_json_is_rejected_without_echoing_content() {
    let pii = PiiScrubber::new();

    let error = pii
        .scrub_variables_json(r#"{"customer": "Jean Dupont"#, None)
        .expect_err("truncated JSON is rejected");

    assert!(matches!(error, ScrubError::InvalidJson { .. }));
    assert!(!error.to_string().contains("Dupont"));
}

#[test]
fn fault_metadata_keeps_keys_and_masks_operator_network_and_secret_values() {
    let pii = PiiScrubber::new();
    let metadata: BTreeMap<String, String> = [
        ("operator", "jdupont"),
        ("badge", "B-40217"),
        ("email", "jean.dupont@acme-foods.fr"),
        ("printer_ip", "192.168.12.47"),
        ("printer_ipv6", "fe80::1a2b:3c4d"),
        ("hostname", "zebra-line3.plant.local"),
        ("authorization", "Bearer eyJhbG.e30.ZRr_a9"),
        ("x-api-key", "fake_test_key"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect();

    let scrubbed = pii
        .scrub_metadata(&metadata)
        .expect("metadata under the cap scrubs");

    let expected: BTreeMap<&str, &str> = [
        ("operator", "xxxxxxx"),
        ("badge", "X-99999"),
        ("email", "xxxx.xxxxxx@xxxx-xxxxx.xx"),
        ("printer_ip", "999.999.99.99"),
        ("printer_ipv6", "xx99::9x9x:9x9x"),
        ("hostname", "xxxxx-xxxx9.xxxxx.xxxxx"),
        ("authorization", "Xxxxxx xxXxxX.x99.XXx_x9"),
        ("x-api-key", "xxxx_xxxx_xxx"),
    ]
    .into_iter()
    .collect();
    let actual: BTreeMap<&str, &str> = scrubbed
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    assert_eq!(actual, expected);
    for (key, value) in &metadata {
        assert_no_leak(value, &scrubbed[key]);
    }
}

/// Asserts that no three-character alphanumeric window of `original` survives.
fn assert_no_leak(original: &str, scrubbed: &str) {
    let chars: Vec<char> = original.chars().collect();
    for window in chars.windows(3) {
        if window.iter().all(|ch| ch.is_alphanumeric()) {
            let needle: String = window.iter().collect();
            if !matches!(needle.as_str(), "999" | "xxx" | "XXX") {
                assert!(
                    !scrubbed.contains(&needle),
                    "`{needle}` leaked into `{scrubbed}`"
                );
            }
        }
    }
}

#[test]
fn free_text_maps_every_letter_and_digit_to_its_class_placeholder() {
    let pii = PiiScrubber::new();

    let scrubbed = pii
        .scrub_text("Jean-Luc Dupont, 12 rue Émile Zola\x1D75011 Paris")
        .expect("text under the cap scrubs");

    assert_eq!(
        scrubbed,
        "Xxxx-Xxx Xxxxxx, 99 xxx Äxxxx Xxxx\x1D99999 Xxxxx"
    );
}
