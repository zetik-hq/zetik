//! Reusable ISO 19005-2 (`PDF/A-2b`) building blocks for archival documents.
//!
//! The label backend and other archival composers (such as compliance reports)
//! share one sRGB ICC profile, one XMP packet layout, and one vector glyph path.
//! All coordinates are integer micrometers (`µm`) measured from the top-left corner
//! of the page; this module converts them to bottom-up PDF points internally.

// Rust guideline compliant 2026-12-10

use pdf_writer::Content;
use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, MetadataProvider};
use zetik_ir::{Orientation, TextAlign};
use zetik_render::{EmbeddedFontFamily, FontWeight};

use crate::pdf::glyphs::draw_single_line_text;
use crate::pdf::um_to_pt;

/// Binary comment bytes (all `>= 0x80`) that ISO 19005-2 requires on the second line.
pub const PDF_BINARY_MARKER: [u8; 4] = [0xE2, 0xE3, 0xCF, 0xD3];

/// Output condition identifier of the embedded sRGB `OutputIntent` profile.
pub const SRGB_OUTPUT_CONDITION: &str = "sRGB IEC61966-2.1";

/// Returns the deterministic ICC v2.4 sRGB profile used as the `PDF/A` `OutputIntent`.
#[must_use]
pub fn srgb_icc_profile() -> Vec<u8> {
    crate::pdf::icc::build_srgb_icc_profile()
}

/// Returns an unfiltered UTF-8 XMP packet declaring `PDF/A-2b` conformance.
///
/// `xmpMM:DocumentID` and `xmpMM:InstanceID` derive from `digest`, with no clock read,
/// so identical inputs yield identical bytes.
#[must_use]
pub fn pdfa2b_xmp(digest: &[u8; 32], title: &str) -> Vec<u8> {
    crate::pdf::xmp::build_pdfa2b_xmp(digest, title)
}

/// Converts integer micrometers to PDF typographic points (`72 pt = 25,400 µm`).
#[must_use]
pub fn um_to_points(um: i64) -> f32 {
    um_to_pt(um)
}

/// Text box on a page, in micrometers from the page's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PageBoxUm {
    /// Left edge in micrometers.
    pub x_um: i64,
    /// Top edge in micrometers, measured downward from the page top.
    pub top_um: i64,
    /// Width in micrometers.
    pub width_um: i64,
    /// Height in micrometers.
    pub height_um: i64,
}

/// Font face and size for vector text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextStyle {
    /// Embedded font family.
    pub family: EmbeddedFontFamily,
    /// Regular or bold face.
    pub weight: FontWeight,
    /// Em size in micrometers.
    pub font_size_um: i64,
}

/// Returns the advance width of `text` in micrometers, rounded up.
///
/// Characters the font does not map advance by half the em size, matching
/// [`draw_text_line`].
#[must_use]
pub fn text_width_um(text: &str, style: TextStyle) -> i64 {
    let Ok(font) = FontRef::new(style.family.font_bytes(style.weight)) else {
        return 0;
    };
    // Measure in micrometer units directly: a size of N units yields advances in µm.
    #[expect(
        clippy::cast_precision_loss,
        reason = "font sizes are a few thousand micrometers, exact in f32"
    )]
    let size_um = style.font_size_um.max(0) as f32;
    let metrics = font.glyph_metrics(Size::new(size_um), LocationRef::default());
    let charmap = font.charmap();
    let total: f32 = text
        .chars()
        .map(|ch| {
            let gid = charmap.map(ch).unwrap_or_default();
            metrics.advance_width(gid).unwrap_or(size_um * 0.5)
        })
        .sum();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "line widths stay far below i64 range"
    )]
    let width = total.ceil() as i64;
    width
}

/// Returns the first character of `text` that the `style` font cannot draw.
///
/// [`draw_text_line`] cannot draw such a character, so archival composers reject text
/// that holds one instead of printing a blank gap into a record.
#[must_use]
pub fn first_unmapped_char(text: &str, style: TextStyle) -> Option<char> {
    let Ok(font) = FontRef::new(style.family.font_bytes(style.weight)) else {
        return text.chars().next();
    };
    let charmap = font.charmap();
    text.chars().find(|&ch| charmap.map(ch).is_none())
}

/// Draws one line of filled vector glyph outlines inside `bounds`.
///
/// Glyphs are emitted as Bézier paths, so the page embeds no font program and no
/// standard Type 1 font. Text that overflows `bounds` horizontally is cut at the last
/// glyph that fits; callers wrap with [`text_width_um`] first.
pub fn draw_text_line(
    content: &mut Content,
    page_height_um: i64,
    bounds: PageBoxUm,
    text: &str,
    style: TextStyle,
    align: TextAlign,
) {
    let bottom_um = page_height_um
        .saturating_sub(bounds.top_um)
        .saturating_sub(bounds.height_um);
    draw_single_line_text(
        content,
        text,
        um_to_pt(bounds.x_um),
        um_to_pt(bottom_um),
        um_to_pt(bounds.width_um),
        um_to_pt(bounds.height_um),
        align,
        style.family,
        style.weight,
        um_to_pt(style.font_size_um),
        Orientation::Deg0,
    );
}

/// Fills the rectangle `bounds` with a neutral gray (`0` black, `1000` white).
///
/// The fill uses `DeviceRGB`, which the sRGB `OutputIntent` covers under ISO 19005-2.
pub fn fill_rect(
    content: &mut Content,
    page_height_um: i64,
    bounds: PageBoxUm,
    gray_permille: u16,
) {
    let bottom_um = page_height_um
        .saturating_sub(bounds.top_um)
        .saturating_sub(bounds.height_um);
    let level = f32::from(gray_permille.min(1000)) / 1000.0;
    content.save_state();
    content.set_fill_rgb(level, level, level);
    content.rect(
        um_to_pt(bounds.x_um),
        um_to_pt(bottom_um),
        um_to_pt(bounds.width_um),
        um_to_pt(bounds.height_um),
    );
    content.fill_nonzero();
    content.restore_state();
}
