//! Integration tests for pure-Rust 2D barcode encoders (GS1 `DataMatrix`, GS1 Digital Link QR, QR Raw).

// Rust guideline compliant 2026-10-09

use datamatrix::DataMatrix;
use zetik_gs1::{DigitalLinkUri, Gs1Builder};
use zetik_render::{
    MatrixBarcodeSymbol, RenderError, encode_datamatrix_raw, encode_gs1_datamatrix,
    encode_gs1_digital_link_qr, encode_qr_raw,
};

fn module_at(sym: &MatrixBarcodeSymbol, x: u32, y: u32) -> bool {
    sym.modules[(y * sym.cols + x) as usize]
}

fn assert_qr_finder_pattern(sym: &MatrixBarcodeSymbol, ox: u32, oy: u32) {
    // 7x7 ISO/IEC 18004 finder pattern: solid outer 7x7 border, white 5x5 ring, solid 3x3 center.
    for dy in 0..7 {
        for dx in 0..7 {
            let expected = dx == 0
                || dx == 6
                || dy == 0
                || dy == 6
                || ((2..=4).contains(&dx) && (2..=4).contains(&dy));
            assert_eq!(
                module_at(sym, ox + dx, oy + dy),
                expected,
                "QR finder mismatch at ({}, {})",
                ox + dx,
                oy + dy
            );
        }
    }
}

#[test]
fn gs1_datamatrix_encodes_ecc200_with_l_finder_and_round_trips() {
    let encoded = Gs1Builder::new()
        .ai("01", "09506000134352")
        .ai("10", "LOT42")
        .ai("21", "SN001")
        .build()
        .expect("valid GS1");

    let sym = encode_gs1_datamatrix("dm_layer", &encoded).expect("valid GS1 DataMatrix");
    assert!(sym.cols >= 10 && sym.rows >= 10);
    assert_eq!(sym.modules.len(), (sym.cols * sym.rows) as usize);
    assert_eq!(sym.payload, encoded.element_string());

    // ECC 200 L-shaped finder: left column and bottom row are solid black.
    for y in 0..sym.rows {
        assert!(
            module_at(&sym, 0, y),
            "DataMatrix left finder broken at y={y}"
        );
    }
    for x in 0..sym.cols {
        assert!(
            module_at(&sym, x, sym.rows - 1),
            "DataMatrix bottom finder broken at x={x}"
        );
    }

    // Top row is alternating black/white clock track (starts black at x=0).
    for x in 0..sym.cols {
        assert_eq!(
            module_at(&sym, x, 0),
            x % 2 == 0,
            "DataMatrix top clock track mismatch at x={x}"
        );
    }
}

#[test]
fn gs1_digital_link_qr_encodes_valid_qr_with_finder_patterns() {
    let uri = DigitalLinkUri::builder("https://id.gs1.org")
        .element("01", "09506000134352")
        .element("10", "LOT42")
        .build()
        .expect("valid Digital Link URI");

    let sym = encode_gs1_digital_link_qr("dl_qr", &uri).expect("valid Digital Link QR");
    assert_eq!(sym.cols, sym.rows);
    assert!(sym.cols >= 21 && (sym.cols - 21).is_multiple_of(4));
    assert_eq!(sym.modules.len(), (sym.cols * sym.rows) as usize);
    assert_eq!(sym.payload, uri.as_str());

    assert_qr_finder_pattern(&sym, 0, 0);
    assert_qr_finder_pattern(&sym, sym.cols - 7, 0);
    assert_qr_finder_pattern(&sym, 0, sym.rows - 7);
}

#[test]
fn qr_raw_encodes_text_and_rejects_empty_payload() {
    let sym = encode_qr_raw("qr_layer", "ZETIK-THERMAL-2026").expect("valid raw QR");
    assert_eq!(sym.cols, sym.rows);
    assert!(sym.cols >= 21);
    assert_eq!(sym.payload, "ZETIK-THERMAL-2026");
    assert_qr_finder_pattern(&sym, 0, 0);
    assert_qr_finder_pattern(&sym, sym.cols - 7, 0);
    assert_qr_finder_pattern(&sym, 0, sym.rows - 7);

    assert!(matches!(
        encode_qr_raw("qr_layer", ""),
        Err(RenderError::BarcodeEncoding {
            symbology: "qr_raw",
            ..
        })
    ));
}

#[test]
fn gs1_datamatrix_round_trips_through_ecc200_decoder() {
    let encoded = Gs1Builder::new()
        .ai("01", "09506000134352")
        .ai("10", "LOT42")
        .ai("21", "SN001")
        .build()
        .expect("valid GS1");

    let sym = encode_gs1_datamatrix("dm", &encoded).expect("encodes");
    let decoded = DataMatrix::decode(&sym.modules, sym.cols as usize).expect("decodes");
    assert_eq!(decoded, encoded.element_string().as_bytes());
}

#[test]
fn raw_datamatrix_is_the_smallest_square_symbol_and_reads_back_without_fnc1() {
    // Two letters, a hyphen and four digit pairs make 7 codewords: 14 x 14 holds 8.
    let sym = encode_datamatrix_raw("dm", "KP7741-2703").expect("encodes");
    assert_eq!((sym.cols, sym.rows), (14, 14));
    assert_eq!(sym.payload, "KP7741-2703");
    let decoded = DataMatrix::decode(&sym.modules, sym.cols as usize).expect("decodes");
    assert_eq!(decoded, b"KP7741-2703");

    // 19 codewords overflow the 8 x 32 rectangle's 10 and stay square: 22 x 22 holds 30.
    let sym = encode_datamatrix_raw("dm", "ABCDEFGHIJKLMNOPQRS").expect("encodes");
    assert_eq!(sym.cols, sym.rows);

    for refused in ["", "caf\u{e9}"] {
        assert!(
            matches!(
                encode_datamatrix_raw("dm", refused),
                Err(RenderError::BarcodeEncoding {
                    symbology: "datamatrix_raw",
                    ..
                })
            ),
            "{refused:?}"
        );
    }
}
