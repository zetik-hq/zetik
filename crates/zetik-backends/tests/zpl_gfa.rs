//! Integration tests for ZPL II `^GFA` compression and round-trip decoding.

// Rust guideline compliant 2026-10-09

use zetik_backends::{BackendError, decode_zpl_gfa, encode_zpl_gfa};
use zetik_render::{Bitmap1Bit, DotRect, ThermalHeadProfile, render_b3_stencil_for_profile};

#[test]
fn gfa_all_white_uses_comma_and_colon_tokens_and_round_trips() {
    let bmp = Bitmap1Bit::new(64, 5).expect("valid bitmap");
    let encoded = encode_zpl_gfa(&bmp);

    assert!(
        encoded.contains(','),
        "all-white row must use ',' token: {encoded}"
    );
    assert!(
        encoded.contains(':'),
        "repeated rows must use ':' token: {encoded}"
    );
    assert_eq!(
        encoded, ",::::",
        "5 identical all-white rows compress to ',::::'"
    );

    let decoded = decode_zpl_gfa(&encoded, bmp.row_stride_bytes(), 5).expect("decode");
    assert_eq!(decoded, bmp.as_bytes());
}

#[test]
fn gfa_all_black_uses_bang_and_colon_tokens_and_round_trips() {
    let mut bmp = Bitmap1Bit::new(32, 4).expect("valid bitmap");
    bmp.fill_rect(DotRect::new(0, 0, 32, 4), true);

    let encoded = encode_zpl_gfa(&bmp);
    assert!(
        encoded.contains('!'),
        "all-black row must use '!' token: {encoded}"
    );
    assert!(
        encoded.contains(':'),
        "repeated black rows must use ':' token: {encoded}"
    );
    assert_eq!(
        encoded, "!:::",
        "4 identical all-black rows compress to '!:::'"
    );

    let decoded = decode_zpl_gfa(&encoded, bmp.row_stride_bytes(), 4).expect("decode");
    assert_eq!(decoded, bmp.as_bytes());
}

#[test]
fn gfa_trailing_zeros_ones_and_long_rle_round_trip() {
    // 256 dots = 32 bytes = 64 hex nibbles per row.
    let mut bmp = Bitmap1Bit::new(256, 4).expect("valid bitmap");
    // Row 0: 8 black dots at start, rest white -> trailing ','
    bmp.fill_rect(DotRect::new(0, 0, 8, 1), true);
    // Row 1: 8 white dots at start, rest black -> trailing '!'
    bmp.fill_rect(DotRect::new(8, 1, 248, 1), true);
    // Row 2: 4 black, 248 white, 4 black -> interior RLE ('g'..'z' + 'G'..'Y')
    bmp.fill_rect(DotRect::new(0, 2, 4, 1), true);
    bmp.fill_rect(DotRect::new(252, 2, 4, 1), true);
    // Row 3: identical to row 2 -> ':'
    bmp.fill_rect(DotRect::new(0, 3, 4, 1), true);
    bmp.fill_rect(DotRect::new(252, 3, 4, 1), true);

    let encoded = encode_zpl_gfa(&bmp);
    assert!(encoded.contains(','), "expected ',' token: {encoded}");
    assert!(encoded.contains('!'), "expected '!' token: {encoded}");
    assert!(encoded.contains(':'), "expected ':' token: {encoded}");
    assert!(
        encoded.len() < bmp.as_bytes().len() * 2,
        "compressed GFA ({}) should be much smaller than raw hex ({})",
        encoded.len(),
        bmp.as_bytes().len() * 2
    );

    let decoded = decode_zpl_gfa(&encoded, bmp.row_stride_bytes(), 4).expect("decode");
    assert_eq!(decoded, bmp.as_bytes());
}

#[test]
fn gfa_round_trips_non_byte_aligned_and_b3_swiss_stencil_bitmaps() {
    // Odd width (13 dots = 2 bytes/row) checkerboard
    let mut odd = Bitmap1Bit::new(13, 7).expect("odd bitmap");
    for y in 0..7 {
        for x in 0..13 {
            if (x + y) % 2 == 0 {
                odd.set_dot(x, y, true);
            }
        }
    }
    let odd_encoded = encode_zpl_gfa(&odd);
    let odd_decoded = decode_zpl_gfa(&odd_encoded, odd.row_stride_bytes(), 7).expect("decode odd");
    assert_eq!(odd_decoded, odd.as_bytes());

    // Complex real-world thermal bitmap: B3 Swiss Stencil at 203 dpi
    let stencil = render_b3_stencil_for_profile(ThermalHeadProfile::Dpi203).expect("b3 stencil");
    let stencil_encoded = encode_zpl_gfa(&stencil);
    let stencil_decoded = decode_zpl_gfa(
        &stencil_encoded,
        stencil.row_stride_bytes(),
        usize::try_from(stencil.height_dots()).expect("height fits usize"),
    )
    .expect("decode stencil");
    assert_eq!(stencil_decoded, stencil.as_bytes());
}

#[test]
fn gfa_decoder_rejects_malformed_streams() {
    // ':' on first row has no previous row
    let err = decode_zpl_gfa(":", 2, 1).expect_err("colon on row 0 must fail");
    assert!(matches!(err, BackendError::InvalidGraphicData { .. }));

    // Unknown token '?'
    let err = decode_zpl_gfa("FF?0", 2, 1).expect_err("unknown char must fail");
    assert!(matches!(err, BackendError::InvalidGraphicData { .. }));

    // Truncated stream (missing second row)
    let err = decode_zpl_gfa(",", 2, 2).expect_err("truncated stream must fail");
    assert!(matches!(err, BackendError::InvalidGraphicData { .. }));

    // Overflowing row nibbles
    let err = decode_zpl_gfa("FFFFFF", 2, 1).expect_err("row overflow must fail");
    assert!(matches!(err, BackendError::InvalidGraphicData { .. }));
}
