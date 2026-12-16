//! Shared helpers for native thermal printer backends.

// Rust guideline compliant 2026-10-09

use zetik_gs1::{EncodedGs1, FNC1_SEPARATOR, Gs1Token};
use zetik_ir::Orientation;
use zetik_render::DotRect;

use crate::config::{MAX_DARKNESS, MIN_DARKNESS};

/// Streams GS1 barcode payload data into `out`, replacing each FNC1 separator with `fnc1_seq`
/// and sanitizing literal data segments through `write_data`.
pub(crate) fn write_gs1_payload<F>(
    out: &mut String,
    gs1: Option<&EncodedGs1>,
    payload: &str,
    fnc1_seq: &str,
    mut write_data: F,
) where
    F: FnMut(&mut String, &str),
{
    if let Some(encoded) = gs1 {
        for token in encoded.tokens() {
            match token {
                Gs1Token::Fnc1 => out.push_str(fnc1_seq),
                Gs1Token::Data(chunk) => write_data(out, chunk),
            }
        }
    } else {
        for ch in payload.chars() {
            if ch == FNC1_SEPARATOR {
                out.push_str(fnc1_seq);
            } else {
                let mut buf = [0u8; 4];
                write_data(out, ch.encode_utf8(&mut buf));
            }
        }
    }
}

/// Scales `PrintJobConfig.darkness` (`-30..=30`) linearly into the closed target range `[min, max]`.
pub(crate) fn scale_darkness(darkness: i8, min: i32, max: i32) -> i32 {
    let span = i32::from(MAX_DARKNESS) - i32::from(MIN_DARKNESS);
    let offset = i32::from(darkness) - i32::from(MIN_DARKNESS);
    let range = max - min;
    (min + (offset * range + span / 2) / span).clamp(min, max)
}

/// Computes the rotated barcode origin `(x, y)` inside `bounds` for top-left-origin printers
/// (such as TSPL2 and Sato SBPL) that rotate symbols clockwise around their anchor point.
///
/// - `Deg0`: top-left `(x, y)`
/// - `Deg90`: top-right `(x + width, y)`
/// - `Deg180`: bottom-right `(x + width, y + height)`
/// - `Deg270`: bottom-left `(x, y + height)`
pub(crate) fn rotated_anchor_top_left(bounds: DotRect, rotation: Orientation) -> (i64, i64) {
    let (x, y) = match rotation {
        Orientation::Deg0 => (bounds.x, bounds.y),
        Orientation::Deg90 => (bounds.right(), bounds.y),
        Orientation::Deg180 => (bounds.right(), bounds.bottom()),
        Orientation::Deg270 => (bounds.x, bounds.bottom()),
    };
    (x.max(0), y.max(0))
}

/// Reports whether any text layer of `label` prints in reverse.
///
/// Backends whose language has no inverting graphic send such a label as one full raster.
pub(crate) fn has_reverse_text(label: &zetik_render::QuantizedLabel) -> bool {
    label
        .layers
        .iter()
        .any(|layer| matches!(layer, zetik_render::QuantizedLayer::RichText(text) if text.reverse))
}
