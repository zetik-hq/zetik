//! Retail formats that `zetik-render` does not print, drawn from their published patterns.

// Rust guideline compliant 2026-10-09

use zetik_decode_wasm::{Symbology, decode_luma};

/// Pixel rows of each drawn image.
const HEIGHT: usize = 60;

/// Modules of the EAN-8 number 9638 5074.
const EAN_8_MODULES: &str = concat!(
    "101", "0001011", "0101111", "0111101", "0110111", // 9 6 3 8
    "01010", "1001110", "1110010", "1000100", "1011100", // 5 0 7 4
    "101",
);

/// Draws the bars on the first `bar_rows` rows, and leaves the other rows white.
///
/// A module is 3 pixels wide, and the quiet zone has 12 modules.
fn draw(modules: &str, bar_rows: usize) -> (Vec<u8>, u32, u32) {
    let row: Vec<u8> = format!("{0}{modules}{0}", "0".repeat(12))
        .bytes()
        .flat_map(|module| [if module == b'1' { 0 } else { 255 }; 3])
        .collect();
    let mut pixels = row.repeat(bar_rows);
    pixels.resize(row.len() * HEIGHT, 255);
    let side = |length: usize| u32::try_from(length).unwrap_or(0);
    (pixels, side(row.len()), side(HEIGHT))
}

/// Reads the symbols of a barcode that covers the whole image height.
fn read(modules: &str) -> Vec<(Symbology, String)> {
    read_rows(modules, HEIGHT)
}

/// Reads the symbols of a barcode that covers `bar_rows` rows.
fn read_rows(modules: &str, bar_rows: usize) -> Vec<(Symbology, String)> {
    let (pixels, width, height) = draw(modules, bar_rows);
    decode_luma(&pixels, width, height)
        .unwrap_or_default()
        .into_iter()
        .map(|symbol| (symbol.symbology, symbol.payload))
        .collect()
}

#[test]
fn ean_8_keeps_its_check_digit() {
    assert_eq!(
        read(EAN_8_MODULES),
        [(Symbology::Ean8, "96385074".to_owned())]
    );
}

#[test]
fn a_linear_symbol_needs_two_rows_that_agree() {
    assert_eq!(read_rows(EAN_8_MODULES, 1), []);
    assert_eq!(
        read_rows(EAN_8_MODULES, 2),
        [(Symbology::Ean8, "96385074".to_owned())]
    );
}

#[test]
fn upc_e_keeps_its_number_system_and_check_digit() {
    // Digits 6 5 4 3 2 1: the parity E O E O E O encodes the check digit 7.
    let modules = concat!(
        "101", "0000101", "0110001", "0011101", "0111101", "0011011", "0011001", "010101",
    );
    assert_eq!(read(modules), [(Symbology::UpcE, "06543217".to_owned())]);
}

#[test]
fn upc_a_reads_as_twelve_digits() {
    // Number 0 36000 29145 2, the example of the UPC-A specification.
    let modules = concat!(
        "101", "0001101", "0111101", "0101111", "0001101", "0001101",
        "0001101", // 0 3 6 0 0 0
        "01010", "1101100", "1110100", "1100110", "1011100", "1001110",
        "1101100", // 2 9 1 4 5 2
        "101",
    );
    assert_eq!(
        read(modules),
        [(Symbology::UpcA, "036000291452".to_owned())]
    );
}
