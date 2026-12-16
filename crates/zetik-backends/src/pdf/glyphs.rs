//! Vector glyph outline emission for `RichText`, `DynamicTable`, and barcode HRI via `skrifa`.

// Rust guideline compliant 2026-10-09

use pdf_writer::Content;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider};
use zetik_ir::{InkChannel, Orientation, TextAlign};
use zetik_render::{
    EmbeddedFontFamily, FontWeight, QuantizedRichText, StyledTextSpan, oriented_dimensions,
};

use crate::pdf::draw::{LabelCoords, set_ink_fill};
use crate::pdf::um_to_pt;

/// Line-height multiplier relative to font em-size (`1.2x`).
const LINE_HEIGHT_FACTOR: f32 = 1.2;

/// Underline stroke thickness as a fraction of font em-size (`6%`).
const UNDERLINE_THICKNESS_FACTOR: f32 = 0.06;

/// Underline vertical offset below baseline as a fraction of font em-size (`12%`).
const UNDERLINE_OFFSET_FACTOR: f32 = 0.12;

/// Minimum underline stroke thickness in PDF points (`0.25 pt`).
const MIN_UNDERLINE_PT: f32 = 0.25;

/// `skrifa` outline pen that writes vector Bézier paths directly into a PDF [`Content`] stream.
struct PdfOutlinePen<'a> {
    content: &'a mut Content,
    origin_x: f32,
    origin_y: f32,
    cur_x: f32,
    cur_y: f32,
    has_ops: bool,
}

impl<'a> PdfOutlinePen<'a> {
    fn new(content: &'a mut Content, origin_x: f32, origin_y: f32) -> Self {
        Self {
            content,
            origin_x,
            origin_y,
            cur_x: 0.0,
            cur_y: 0.0,
            has_ops: false,
        }
    }
}

impl OutlinePen for PdfOutlinePen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.content.move_to(self.origin_x + x, self.origin_y + y);
        self.cur_x = x;
        self.cur_y = y;
        self.has_ops = true;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.content.line_to(self.origin_x + x, self.origin_y + y);
        self.cur_x = x;
        self.cur_y = y;
        self.has_ops = true;
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        // Degree-elevate quadratic Bézier (P0, C, P1) to exact cubic Bézier.
        let c1x = self.cur_x + (2.0 / 3.0) * (cx0 - self.cur_x);
        let c1y = self.cur_y + (2.0 / 3.0) * (cy0 - self.cur_y);
        let c2x = x + (2.0 / 3.0) * (cx0 - x);
        let c2y = y + (2.0 / 3.0) * (cy0 - y);
        self.content.cubic_to(
            self.origin_x + c1x,
            self.origin_y + c1y,
            self.origin_x + c2x,
            self.origin_y + c2y,
            self.origin_x + x,
            self.origin_y + y,
        );
        self.cur_x = x;
        self.cur_y = y;
        self.has_ops = true;
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.content.cubic_to(
            self.origin_x + cx0,
            self.origin_y + cy0,
            self.origin_x + cx1,
            self.origin_y + cy1,
            self.origin_x + x,
            self.origin_y + y,
        );
        self.cur_x = x;
        self.cur_y = y;
        self.has_ops = true;
    }

    fn close(&mut self) {
        self.content.close_path();
    }
}

#[derive(Debug, Clone, Copy)]
struct StyledChar {
    ch: char,
    bold: bool,
    underline: bool,
    advance_pt: f32,
}

#[derive(Debug, Clone)]
struct StyledToken {
    chars: Vec<StyledChar>,
    is_space: bool,
    width_pt: f32,
}

struct WrappedLine {
    tokens: Vec<StyledToken>,
    width_pt: f32,
    is_paragraph_end: bool,
}

/// Sets the fill color of the glyphs: their ink, or white for reverse text.
///
/// PDF has no inverting fill here. Reverse text sits on ink, so white matches.
fn set_glyph_fill(content: &mut Content, reverse: bool, channel: InkChannel) {
    if reverse {
        content.set_fill_rgb(1.0, 1.0, 1.0);
    } else {
        set_ink_fill(content, channel);
    }
}

/// Emits pure-vector glyph outlines and EU INCO underlines for a [`QuantizedRichText`] layer.
pub(crate) fn draw_rich_text(
    content: &mut Content,
    coords: LabelCoords,
    rich_text: &QuantizedRichText,
) {
    if rich_text.bounds.width <= 0 || rich_text.bounds.height <= 0 || rich_text.spans.is_empty() {
        return;
    }

    let Ok(regular_font) = FontRef::new(rich_text.font_family.font_bytes(FontWeight::Regular))
    else {
        return;
    };
    let Ok(bold_font) = FontRef::new(rich_text.font_family.font_bytes(FontWeight::Bold)) else {
        return;
    };

    let font_size_pt = um_to_pt(rich_text.resolved_font_size_um).max(1.0);
    let (local_width_dots, local_height_dots) = oriented_dimensions(
        rich_text.bounds.width,
        rich_text.bounds.height,
        rich_text.effective_rotation,
    );
    let local_width_pt = coords.pt(local_width_dots);
    let local_height_pt = coords.pt(local_height_dots);
    let (box_x, box_y, box_w, box_h) = coords.rect(rich_text.bounds);

    let metrics = regular_font.metrics(Size::new(font_size_pt), LocationRef::default());
    let ascent_pt = if metrics.ascent > 0.0 {
        metrics.ascent
    } else {
        font_size_pt * 0.8
    };
    let line_height_pt =
        (metrics.ascent - metrics.descent + metrics.leading).max(font_size_pt * LINE_HEIGHT_FACTOR);

    let lines = wrap_styled_spans(
        &rich_text.spans,
        &regular_font,
        &bold_font,
        font_size_pt,
        local_width_pt,
    );
    if lines.is_empty() {
        return;
    }

    content.save_state();
    apply_box_rotation(
        content,
        box_x,
        box_y,
        box_w,
        box_h,
        rich_text.effective_rotation,
    );
    set_glyph_fill(content, rich_text.reverse, rich_text.ink_channel);

    let underline_thickness = (font_size_pt * UNDERLINE_THICKNESS_FACTOR).max(MIN_UNDERLINE_PT);
    let underline_offset = font_size_pt * UNDERLINE_OFFSET_FACTOR;

    for (line_idx, line) in lines.iter().enumerate() {
        #[expect(
            clippy::cast_precision_loss,
            reason = "line index is small (< 1000) and fits cleanly in f32"
        )]
        let baseline_y = local_height_pt - ascent_pt - (line_idx as f32) * line_height_pt;
        if baseline_y < -font_size_pt {
            break;
        }

        let slack = (local_width_pt - line.width_pt).max(0.0);
        let (mut cursor_x, extra_space_gap) = match rich_text.align {
            TextAlign::Left => (0.0, 0.0),
            TextAlign::Center => (slack * 0.5, 0.0),
            TextAlign::Right => (slack, 0.0),
            TextAlign::Justify => {
                let space_count = line.tokens.iter().filter(|t| t.is_space).count();
                if !line.is_paragraph_end && space_count > 0 {
                    #[expect(
                        clippy::cast_precision_loss,
                        reason = "space token count per line fits cleanly in f32"
                    )]
                    let gap = slack / (space_count as f32);
                    (0.0, gap)
                } else {
                    (0.0, 0.0)
                }
            }
        };

        for token in &line.tokens {
            let token_start_x = cursor_x;
            for sc in &token.chars {
                let font = if sc.bold { &bold_font } else { &regular_font };
                draw_glyph_outline(content, font, font_size_pt, sc.ch, cursor_x, baseline_y);
                if sc.underline {
                    content.rect(
                        cursor_x,
                        baseline_y - underline_offset - underline_thickness,
                        sc.advance_pt,
                        underline_thickness,
                    );
                    content.fill_nonzero();
                }
                cursor_x += sc.advance_pt;
            }
            if token.is_space {
                cursor_x += extra_space_gap;
            }
            let _ = token_start_x;
        }
    }

    content.restore_state();
}

/// Emits a single-line vector text string aligned inside `(x, y, w, h)` in bottom-up PDF points.
#[expect(
    clippy::too_many_arguments,
    reason = "single-line PDF vector text helper accepts box coordinates, alignment, and font spec"
)]
pub(crate) fn draw_single_line_text(
    content: &mut Content,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    align: TextAlign,
    family: EmbeddedFontFamily,
    weight: FontWeight,
    font_size_pt: f32,
    rotation: Orientation,
) {
    if text.is_empty() || w <= 0.0 || h <= 0.0 || font_size_pt <= 0.0 {
        return;
    }

    let Ok(font) = FontRef::new(family.font_bytes(weight)) else {
        return;
    };

    let (local_w, local_h) = match rotation {
        Orientation::Deg0 | Orientation::Deg180 => (w, h),
        Orientation::Deg90 | Orientation::Deg270 => (h, w),
    };

    let size = Size::new(font_size_pt);
    let glyph_metrics = font.glyph_metrics(size, LocationRef::default());
    let charmap = font.charmap();
    let metrics = font.metrics(size, LocationRef::default());
    let ascent = if metrics.ascent > 0.0 {
        metrics.ascent
    } else {
        font_size_pt * 0.8
    };
    let descent = metrics.descent.min(0.0);
    let text_height = (ascent - descent).max(font_size_pt);

    let mut total_w = 0.0f32;
    for ch in text.chars() {
        let gid = charmap.map(ch).unwrap_or_default();
        total_w += glyph_metrics
            .advance_width(gid)
            .unwrap_or(font_size_pt * 0.5);
    }

    let slack = (local_w - total_w).max(0.0);
    let mut cursor_x = match align {
        TextAlign::Left | TextAlign::Justify => 0.0,
        TextAlign::Center => slack * 0.5,
        TextAlign::Right => slack,
    };
    let baseline_y = (local_h - text_height) * 0.5 - descent;

    content.save_state();
    apply_box_rotation(content, x, y, w, h, rotation);
    content.set_fill_rgb(0.0, 0.0, 0.0);

    for ch in text.chars() {
        let gid = charmap.map(ch).unwrap_or_default();
        let adv = glyph_metrics
            .advance_width(gid)
            .unwrap_or(font_size_pt * 0.5);
        if cursor_x + adv > local_w + 0.5 {
            break;
        }
        draw_glyph_outline(content, &font, font_size_pt, ch, cursor_x, baseline_y);
        cursor_x += adv;
    }

    content.restore_state();
}

/// Applies a PDF affine transform mapping local `[0..local_w] x [0..local_h]` into rotated `[x..x+w] x [y..y+h]`.
pub(crate) fn apply_box_rotation(
    content: &mut Content,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rotation: Orientation,
) {
    // Thermal rotations are clockwise (Deg90 = 90° CW = -90° CCW in PDF Y-up space).
    let matrix = match rotation {
        Orientation::Deg0 => [1.0, 0.0, 0.0, 1.0, x, y],
        Orientation::Deg90 => [0.0, -1.0, 1.0, 0.0, x, y + h],
        Orientation::Deg180 => [-1.0, 0.0, 0.0, -1.0, x + w, y + h],
        Orientation::Deg270 => [0.0, 1.0, -1.0, 0.0, x + w, y],
    };
    content.transform(matrix);
}

fn draw_glyph_outline(
    content: &mut Content,
    font: &FontRef<'_>,
    font_size_pt: f32,
    ch: char,
    origin_x: f32,
    baseline_y: f32,
) {
    if ch.is_whitespace() {
        return;
    }
    let Some(gid) = font.charmap().map(ch) else {
        return;
    };
    let outlines = font.outline_glyphs();
    let Some(glyph) = outlines.get(gid) else {
        return;
    };
    let mut pen = PdfOutlinePen::new(content, origin_x, baseline_y);
    let settings = DrawSettings::unhinted(Size::new(font_size_pt), LocationRef::default());
    if glyph.draw(settings, &mut pen).is_ok() && pen.has_ops {
        content.fill_nonzero();
    }
}

fn wrap_styled_spans(
    spans: &[StyledTextSpan],
    regular_font: &FontRef<'_>,
    bold_font: &FontRef<'_>,
    font_size_pt: f32,
    max_width_pt: f32,
) -> Vec<WrappedLine> {
    let size = Size::new(font_size_pt);
    let reg_metrics = regular_font.glyph_metrics(size, LocationRef::default());
    let bold_metrics = bold_font.glyph_metrics(size, LocationRef::default());
    let reg_map = regular_font.charmap();
    let bold_map = bold_font.charmap();

    let mut paragraphs: Vec<Vec<StyledChar>> = vec![Vec::new()];
    for span in spans {
        for ch in span.text.chars() {
            if ch == '\n' {
                paragraphs.push(Vec::new());
                continue;
            }
            let adv = if span.bold {
                let gid = bold_map.map(ch).unwrap_or_default();
                bold_metrics
                    .advance_width(gid)
                    .unwrap_or(font_size_pt * 0.5)
            } else {
                let gid = reg_map.map(ch).unwrap_or_default();
                reg_metrics.advance_width(gid).unwrap_or(font_size_pt * 0.5)
            };
            if let Some(cur) = paragraphs.last_mut() {
                cur.push(StyledChar {
                    ch,
                    bold: span.bold,
                    underline: span.underline,
                    advance_pt: adv,
                });
            }
        }
    }

    let mut lines = Vec::new();
    for para in paragraphs {
        if para.is_empty() {
            lines.push(WrappedLine {
                tokens: Vec::new(),
                width_pt: 0.0,
                is_paragraph_end: true,
            });
            continue;
        }

        let tokens = tokenize_paragraph(&para);
        let mut cur_tokens: Vec<StyledToken> = Vec::new();
        let mut cur_width = 0.0f32;

        for token in tokens {
            if cur_tokens.is_empty() && token.is_space {
                continue;
            }
            if !cur_tokens.is_empty() && cur_width + token.width_pt > max_width_pt {
                while cur_tokens.last().is_some_and(|t| t.is_space) {
                    if let Some(removed) = cur_tokens.pop() {
                        cur_width -= removed.width_pt;
                    }
                }
                lines.push(WrappedLine {
                    tokens: std::mem::take(&mut cur_tokens),
                    width_pt: cur_width.max(0.0),
                    is_paragraph_end: false,
                });
                cur_width = 0.0;
                if token.is_space {
                    continue;
                }
            }
            cur_width += token.width_pt;
            cur_tokens.push(token);
        }

        while cur_tokens.last().is_some_and(|t| t.is_space) {
            if let Some(removed) = cur_tokens.pop() {
                cur_width -= removed.width_pt;
            }
        }
        lines.push(WrappedLine {
            tokens: cur_tokens,
            width_pt: cur_width.max(0.0),
            is_paragraph_end: true,
        });
    }

    lines
}

fn tokenize_paragraph(chars: &[StyledChar]) -> Vec<StyledToken> {
    let mut tokens = Vec::new();
    let mut idx = 0usize;
    while idx < chars.len() {
        let is_space = chars[idx].ch.is_whitespace();
        let start = idx;
        let mut width_pt = 0.0f32;
        while idx < chars.len() && chars[idx].ch.is_whitespace() == is_space {
            width_pt += chars[idx].advance_pt;
            idx += 1;
        }
        tokens.push(StyledToken {
            chars: chars[start..idx].to_vec(),
            is_space,
            width_pt,
        });
    }
    tokens
}
