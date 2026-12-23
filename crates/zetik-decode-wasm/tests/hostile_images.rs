//! Images that carry no barcode must be read without a panic.

// Rust guideline compliant 2026-10-09

use zetik_decode_wasm::decode_luma;

/// Fills an image with noise from a fixed-seed linear congruential generator.
fn noise(width: u32, height: u32, levels: &[u8]) -> Vec<u8> {
    let mut state = 0x2545_F491_u32;
    (0..width * height)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            levels[(state >> 16) as usize % levels.len()]
        })
        .collect()
}

#[test]
fn images_smaller_than_a_barcode_are_empty() {
    for width in 1..=24 {
        for height in 1..=24 {
            for levels in [&[0][..], &[255], &[0, 255]] {
                let symbols = decode_luma(&noise(width, height, levels), width, height);
                assert_eq!(symbols, Ok(Vec::new()), "{width}x{height} {levels:?}");
            }
        }
    }
}

#[test]
fn noise_holds_no_barcode() {
    for (width, height, levels) in [
        (301, 203, &[0, 255][..]),
        (301, 203, &[0, 60, 120, 180, 255]),
        (1_000, 40, &[0, 0, 255, 255, 255]),
        (40, 1_000, &[0, 255, 255]),
    ] {
        let symbols = decode_luma(&noise(width, height, levels), width, height);
        assert_eq!(symbols, Ok(Vec::new()), "{width}x{height} {levels:?}");
    }
}
