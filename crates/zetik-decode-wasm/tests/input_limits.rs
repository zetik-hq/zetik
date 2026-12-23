//! Rejection of images outside the input limits.

// Rust guideline compliant 2026-10-09

use zetik_decode_wasm::{DecodeError, decode_luma, decode_rgba};

#[test]
fn an_image_at_the_dimension_limit_is_read() {
    assert_eq!(decode_luma(&[255; 4_096], 4_096, 1), Ok(Vec::new()));
    assert_eq!(decode_luma(&[255; 4_096], 1, 4_096), Ok(Vec::new()));
}

#[test]
fn a_luma_buffer_at_the_byte_limit_is_read() {
    assert_eq!(
        decode_luma(&vec![255; 16_777_216], 4_096, 4_096),
        Ok(Vec::new())
    );
}

#[test]
fn a_width_one_pixel_over_the_limit_is_rejected() {
    assert_eq!(
        decode_luma(&[255; 4_097], 4_097, 1),
        Err(DecodeError::DimensionOverLimit {
            width: 4_097,
            height: 1
        })
    );
}

#[test]
fn a_height_one_pixel_over_the_limit_is_rejected() {
    assert_eq!(
        decode_luma(&[255; 4_097], 1, 4_097),
        Err(DecodeError::DimensionOverLimit {
            width: 1,
            height: 4_097
        })
    );
}

#[test]
fn a_luma_buffer_one_byte_over_the_limit_is_rejected() {
    assert_eq!(
        decode_luma(&vec![255; 16_777_217], 4_096, 4_096),
        Err(DecodeError::ByteLengthOverLimit {
            actual: 16_777_217,
            limit: 16_777_216
        })
    );
}

#[test]
fn an_image_without_pixels_is_rejected() {
    for (width, height) in [(0, 0), (0, 5), (5, 0)] {
        assert_eq!(
            decode_luma(&[], width, height),
            Err(DecodeError::EmptyImage)
        );
    }
}

#[test]
fn a_luma_buffer_that_does_not_match_its_dimensions_is_rejected() {
    for actual in [11, 13] {
        assert_eq!(
            decode_luma(&vec![255; actual], 4, 3),
            Err(DecodeError::ByteLengthMismatch {
                actual,
                expected: 12
            })
        );
    }
}

#[test]
fn an_rgba_buffer_one_byte_over_the_limit_is_rejected() {
    assert_eq!(
        decode_rgba(&vec![255; 67_108_865], 4_096, 4_096),
        Err(DecodeError::ByteLengthOverLimit {
            actual: 67_108_865,
            limit: 67_108_864
        })
    );
}

#[test]
fn a_luma_buffer_submitted_as_rgba_is_rejected() {
    assert_eq!(
        decode_rgba(&[255; 12], 4, 3),
        Err(DecodeError::ByteLengthMismatch {
            actual: 12,
            expected: 48
        })
    );
}
