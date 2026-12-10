//! Rich-text layout, EU INCO 1169/2011 allergen styling, `auto_shrink`, and 1-bit rasterization.

// Rust guideline compliant 2026-10-09

use zetik_expr::{AllergenLanguage, EvalContext, Expression, SpanStyle, format_eu_inco_allergens};
use zetik_ir::{
    AllergenEmphasis, INCO_STANDARD_MIN_FONT_UM, Orientation, RichTextLayer, TextAlign,
};

use crate::bitmap::Bitmap1Bit;
use crate::error::RenderError;
use crate::font::{EmbeddedFontFamily, FontWeight, LoadedFace, ScaledLineMetrics};
use crate::geometry::{DotRect, compose_orientations, oriented_dimensions, rotate_rect};
use crate::profile::ThermalHeadProfile;
use crate::quantized::{
    QuantizedRichText, RenderDiagnostic, RenderDiagnosticCode, RenderDiagnosticSeverity,
    StyledTextSpan,
};

/// Single character paired with its resolved INCO emphasis flags.
#[derive(Debug, Clone, Copy)]
struct StyledChar {
    ch: char,
    bold: bool,
    underline: bool,
}

/// Contiguous word or whitespace token preserving per-character styling.
#[derive(Debug, Clone)]
struct StyledToken {
    chars: Vec<StyledChar>,
    is_space: bool,
    width_dots: i64,
}

/// Single wrapped line of styled tokens with its measured horizontal width.
#[derive(Debug, Clone)]
struct WrappedLine {
    tokens: Vec<StyledToken>,
    width_dots: i64,
    is_paragraph_end: bool,
}

/// Complete wrapped layout measurement for a candidate font size.
struct TextLayout {
    lines: Vec<WrappedLine>,
    metrics: ScaledLineMetrics,
    total_height_dots: i64,
}

/// Evaluates, lays out (with optional `auto_shrink`), and rasterizes a [`RichTextLayer`].
pub(crate) fn quantize_rich_text(
    layer: &RichTextLayer,
    ctx: &EvalContext,
    profile: ThermalHeadProfile,
    canvas_w: i64,
    canvas_h: i64,
    canvas_orientation: Orientation,
) -> Result<(QuantizedRichText, Option<RenderDiagnostic>), RenderError> {
    validate_rich_text_geometry(layer)?;

    let family = EmbeddedFontFamily::resolve(&layer.font_family).ok_or_else(|| {
        RenderError::UnknownFontFamily {
            layer_id: layer.layer_id.clone(),
            font_family: layer.font_family.clone(),
        }
    })?;

    let expr =
        Expression::parse(&layer.text_expr).map_err(|err| RenderError::ExpressionEvaluation {
            context: layer.layer_id.clone(),
            message: err.to_string(),
        })?;
    let evaluated = expr
        .eval(ctx)
        .map_err(|err| RenderError::ExpressionEvaluation {
            context: layer.layer_id.clone(),
            message: err.to_string(),
        })?
        .to_string();

    let spans = build_styled_spans(layer, &evaluated, ctx)?;

    let x = profile.um_to_dots_round(layer.x_um)?;
    let y = profile.um_to_dots_round(layer.y_um)?;
    let w = profile.um_to_dots_round(layer.width_um)?.max(1);
    let h = profile.um_to_dots_round(layer.height_um)?.max(1);

    // Lay out text in its unrotated local box so rotating by `layer.rotation` fits `raw_rect`.
    let (local_w, local_h) = oriented_dimensions(w, h, layer.rotation);

    let regular_face = LoadedFace::load(family, FontWeight::Regular)?;
    let bold_face = LoadedFace::load(family, FontWeight::Bold)?;

    let (resolved_font_size_um, layout, diagnostic) = resolve_font_size_and_layout(
        layer,
        &spans,
        &regular_face,
        &bold_face,
        local_w,
        local_h,
        profile,
    )?;

    let bmp_width = u32::try_from(local_w).map_err(|_| RenderError::ArithmeticOverflow)?;
    let bmp_height = u32::try_from(local_h).map_err(|_| RenderError::ArithmeticOverflow)?;
    let mut local_bmp = Bitmap1Bit::new(bmp_width, bmp_height)?;

    rasterize_layout(
        &mut local_bmp,
        &layout,
        layer.align,
        local_w,
        resolved_font_size_um,
        profile,
        &regular_face,
        &bold_face,
    )?;

    let effective_rotation = compose_orientations(layer.rotation, canvas_orientation);
    let raster = local_bmp.rotated(effective_rotation);
    let raw_rect = DotRect::new(x, y, w, h);
    let bounds = rotate_rect(raw_rect, canvas_w, canvas_h, canvas_orientation);

    let quantized = QuantizedRichText {
        layer_id: layer.layer_id.clone(),
        bounds,
        font_family: family,
        resolved_font_size_um,
        align: layer.align,
        effective_rotation,
        spans,
        raster,
        reverse: layer.reverse,
        ink_channel: layer.ink_channel,
    };

    Ok((quantized, diagnostic))
}

/// Renders a single line of text into `bitmap` inside `cell_rect` using `align`.
///
/// Used by `DynamicTable` to draw crisp header and data cell labels without wrapping.
pub(crate) fn render_single_line_into(
    bitmap: &mut Bitmap1Bit,
    text: &str,
    cell_rect: DotRect,
    align: TextAlign,
    font_size_um: i64,
    profile: ThermalHeadProfile,
    face: &LoadedFace,
) -> Result<(), RenderError> {
    if text.is_empty() || cell_rect.width <= 0 || cell_rect.height <= 0 {
        return Ok(());
    }

    let metrics = face.line_metrics(font_size_um, profile);
    let mut total_w = 0i64;
    for ch in text.chars() {
        total_w = total_w.saturating_add(face.char_advance_dots(ch, font_size_um, profile));
    }

    let start_x = match align {
        TextAlign::Left | TextAlign::Justify => cell_rect.x,
        TextAlign::Center => cell_rect
            .x
            .saturating_add(cell_rect.width.saturating_sub(total_w).max(0) / 2),
        TextAlign::Right => cell_rect
            .x
            .saturating_add(cell_rect.width.saturating_sub(total_w).max(0)),
    };

    let text_h = metrics.ascender.saturating_add(metrics.descender);
    let top_pad = cell_rect.height.saturating_sub(text_h).max(0) / 2;
    let baseline_y = cell_rect
        .y
        .saturating_add(top_pad)
        .saturating_add(metrics.ascender);

    let mut pen_x = start_x;
    for ch in text.chars() {
        let glyph = face.rasterize_char(ch, font_size_um, profile)?;
        if pen_x >= cell_rect.right() {
            break;
        }
        if let Some(ref gbmp) = glyph.bitmap {
            blit_clipped(
                bitmap,
                gbmp,
                pen_x.saturating_add(glyph.bearing_x_dots),
                baseline_y.saturating_add(glyph.offset_y_dots),
                cell_rect,
            );
        }
        pen_x = pen_x.saturating_add(glyph.advance_dots);
    }
    Ok(())
}

fn validate_rich_text_geometry(layer: &RichTextLayer) -> Result<(), RenderError> {
    if layer.width_um <= 0 || layer.height_um <= 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: layer.layer_id.clone(),
            reason: format!(
                "width_um ({}) and height_um ({}) must be positive",
                layer.width_um, layer.height_um
            ),
        });
    }
    if layer.font_size_um <= 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: layer.layer_id.clone(),
            reason: format!("font_size_um ({}) must be positive", layer.font_size_um),
        });
    }
    if let Some(min_um) = layer.auto_shrink_min_um {
        if min_um <= 0 {
            return Err(RenderError::InvalidGeometry {
                layer_id: layer.layer_id.clone(),
                reason: format!("auto_shrink_min_um ({min_um}) must be positive"),
            });
        }
        if min_um > layer.font_size_um {
            return Err(RenderError::InvalidGeometry {
                layer_id: layer.layer_id.clone(),
                reason: format!(
                    "auto_shrink_min_um ({min_um}) cannot exceed font_size_um ({})",
                    layer.font_size_um
                ),
            });
        }
    }
    Ok(())
}

fn build_styled_spans(
    layer: &RichTextLayer,
    text: &str,
    ctx: &EvalContext,
) -> Result<Vec<StyledTextSpan>, RenderError> {
    let Some(ref inco) = layer.inco_formatter else {
        return Ok(vec![StyledTextSpan {
            text: text.to_owned(),
            bold: false,
            underline: false,
        }]);
    };

    let lang: AllergenLanguage =
        inco.language
            .parse()
            .map_err(|_| RenderError::InvalidGeometry {
                layer_id: layer.layer_id.clone(),
                reason: format!("unsupported EU INCO language `{}`", inco.language),
            })?;

    let formatted = format_eu_inco_allergens(text, lang, ctx);
    let mut out = Vec::with_capacity(formatted.len());
    for span in formatted {
        match span.style {
            SpanStyle::AllergenEmphasis => match inco.emphasis {
                AllergenEmphasis::Bold => out.push(StyledTextSpan {
                    text: span.text,
                    bold: true,
                    underline: false,
                }),
                AllergenEmphasis::Underline => out.push(StyledTextSpan {
                    text: span.text,
                    bold: false,
                    underline: true,
                }),
                AllergenEmphasis::BoldUnderline => out.push(StyledTextSpan {
                    text: span.text,
                    bold: true,
                    underline: true,
                }),
                AllergenEmphasis::Uppercase => out.push(StyledTextSpan {
                    text: span.text.to_uppercase(),
                    bold: false,
                    underline: false,
                }),
            },
            _ => out.push(StyledTextSpan {
                text: span.text,
                bold: false,
                underline: false,
            }),
        }
    }
    Ok(out)
}

fn resolve_font_size_and_layout(
    layer: &RichTextLayer,
    spans: &[StyledTextSpan],
    regular_face: &LoadedFace,
    bold_face: &LoadedFace,
    max_width: i64,
    max_height: i64,
    profile: ThermalHeadProfile,
) -> Result<(i64, TextLayout, Option<RenderDiagnostic>), RenderError> {
    let nominal_layout = layout_spans(
        spans,
        layer.font_size_um,
        max_width,
        profile,
        regular_face,
        bold_face,
    );

    if nominal_layout.total_height_dots <= max_height {
        return Ok((layer.font_size_um, nominal_layout, None));
    }

    // Determine whether auto_shrink is active or INCO strict non-truncation applies.
    let Some(requested_min_um) = layer.auto_shrink_min_um else {
        if layer.inco_formatter.is_some() {
            let floor_um = layer.font_size_um.max(INCO_STANDARD_MIN_FONT_UM);
            return Err(RenderError::TextOverflowAtFloor {
                layer_id: layer.layer_id.clone(),
                floor_um,
                required_height_dots: nominal_layout.total_height_dots,
                available_height_dots: max_height,
            });
        }
        return Ok((layer.font_size_um, nominal_layout, None));
    };

    let effective_floor_um = if layer.inco_formatter.is_some() {
        requested_min_um.max(INCO_STANDARD_MIN_FONT_UM)
    } else {
        requested_min_um
    };

    if effective_floor_um > layer.font_size_um {
        return Err(RenderError::TextOverflowAtFloor {
            layer_id: layer.layer_id.clone(),
            floor_um: effective_floor_um,
            required_height_dots: nominal_layout.total_height_dots,
            available_height_dots: max_height,
        });
    }

    let floor_layout = layout_spans(
        spans,
        effective_floor_um,
        max_width,
        profile,
        regular_face,
        bold_face,
    );
    if floor_layout.total_height_dots > max_height {
        return Err(RenderError::TextOverflowAtFloor {
            layer_id: layer.layer_id.clone(),
            floor_um: effective_floor_um,
            required_height_dots: floor_layout.total_height_dots,
            available_height_dots: max_height,
        });
    }

    // Pure i64 binary search for the largest font_size_um in [effective_floor_um, layer.font_size_um] that fits.
    let mut lo = effective_floor_um;
    let mut hi = layer.font_size_um;
    let mut best_size = effective_floor_um;
    let mut best_layout = floor_layout;

    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let candidate = layout_spans(spans, mid, max_width, profile, regular_face, bold_face);
        if candidate.total_height_dots <= max_height {
            best_size = mid;
            best_layout = candidate;
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }

    let diagnostic = RenderDiagnostic {
        layer_id: layer.layer_id.clone(),
        severity: RenderDiagnosticSeverity::Info,
        code: RenderDiagnosticCode::TextAutoShrunk,
        message: format!(
            "auto_shrink reduced font size from {} um to {} um (floor {} um)",
            layer.font_size_um, best_size, effective_floor_um
        ),
    };

    Ok((best_size, best_layout, Some(diagnostic)))
}

fn layout_spans(
    spans: &[StyledTextSpan],
    font_size_um: i64,
    box_w_dots: i64,
    profile: ThermalHeadProfile,
    regular_face: &LoadedFace,
    bold_face: &LoadedFace,
) -> TextLayout {
    let metrics = regular_face.line_metrics(font_size_um, profile);

    // Split styled spans into explicit newline-separated paragraphs.
    let mut paragraphs: Vec<Vec<StyledChar>> = vec![Vec::new()];
    for span in spans {
        for ch in span.text.chars() {
            if ch == '\n' {
                paragraphs.push(Vec::new());
            } else if ch != '\r'
                && let Some(last) = paragraphs.last_mut()
            {
                last.push(StyledChar {
                    ch,
                    bold: span.bold,
                    underline: span.underline,
                });
            }
        }
    }

    let mut lines: Vec<WrappedLine> = Vec::new();
    for para in paragraphs {
        if para.is_empty() {
            lines.push(WrappedLine {
                tokens: Vec::new(),
                width_dots: 0,
                is_paragraph_end: true,
            });
            continue;
        }
        let tokens = tokenize_paragraph(&para, font_size_um, profile, regular_face, bold_face);
        wrap_tokens_into_lines(
            &tokens,
            box_w_dots,
            font_size_um,
            profile,
            regular_face,
            bold_face,
            &mut lines,
        );
    }

    let line_count = i64::try_from(lines.len()).unwrap_or(0);
    let total_height_dots = line_count.saturating_mul(metrics.line_height);

    TextLayout {
        lines,
        metrics,
        total_height_dots,
    }
}

fn tokenize_paragraph(
    chars: &[StyledChar],
    font_size_um: i64,
    profile: ThermalHeadProfile,
    regular_face: &LoadedFace,
    bold_face: &LoadedFace,
) -> Vec<StyledToken> {
    let mut tokens: Vec<StyledToken> = Vec::new();
    let mut idx = 0usize;
    while idx < chars.len() {
        let is_space = chars[idx].ch.is_whitespace();
        let start = idx;
        let mut width_dots = 0i64;
        while idx < chars.len() && chars[idx].ch.is_whitespace() == is_space {
            let face = if chars[idx].bold {
                bold_face
            } else {
                regular_face
            };
            width_dots = width_dots.saturating_add(face.char_advance_dots(
                chars[idx].ch,
                font_size_um,
                profile,
            ));
            idx += 1;
        }
        tokens.push(StyledToken {
            chars: chars[start..idx].to_vec(),
            is_space,
            width_dots,
        });
    }
    tokens
}

fn wrap_tokens_into_lines(
    tokens: &[StyledToken],
    box_w_dots: i64,
    font_size_um: i64,
    profile: ThermalHeadProfile,
    regular_face: &LoadedFace,
    bold_face: &LoadedFace,
    out_lines: &mut Vec<WrappedLine>,
) {
    let mut cur_tokens: Vec<StyledToken> = Vec::new();
    let mut cur_width = 0i64;

    for token in tokens {
        if token.is_space && cur_tokens.is_empty() {
            // Skip leading whitespace at the start of a wrapped line.
            continue;
        }

        if !cur_tokens.is_empty() && cur_width.saturating_add(token.width_dots) > box_w_dots {
            trim_trailing_space(&mut cur_tokens, &mut cur_width);
            out_lines.push(WrappedLine {
                tokens: cur_tokens,
                width_dots: cur_width,
                is_paragraph_end: false,
            });
            cur_tokens = Vec::new();
            cur_width = 0;

            if token.is_space {
                continue;
            }
        }

        if token.width_dots > box_w_dots && !token.is_space {
            // Break overlong word character-by-character so it never clips horizontally.
            let mut chunk: Vec<StyledChar> = Vec::new();
            let mut chunk_w = 0i64;
            for &sc in &token.chars {
                let face = if sc.bold { bold_face } else { regular_face };
                let cw = face.char_advance_dots(sc.ch, font_size_um, profile);
                if !chunk.is_empty() && chunk_w.saturating_add(cw) > box_w_dots {
                    out_lines.push(WrappedLine {
                        tokens: vec![StyledToken {
                            chars: chunk,
                            is_space: false,
                            width_dots: chunk_w,
                        }],
                        width_dots: chunk_w,
                        is_paragraph_end: false,
                    });
                    chunk = Vec::new();
                    chunk_w = 0;
                }
                chunk.push(sc);
                chunk_w = chunk_w.saturating_add(cw);
            }
            if !chunk.is_empty() {
                cur_tokens.push(StyledToken {
                    chars: chunk,
                    is_space: false,
                    width_dots: chunk_w,
                });
                cur_width = chunk_w;
            }
        } else {
            cur_width = cur_width.saturating_add(token.width_dots);
            cur_tokens.push(token.clone());
        }
    }

    trim_trailing_space(&mut cur_tokens, &mut cur_width);
    out_lines.push(WrappedLine {
        tokens: cur_tokens,
        width_dots: cur_width,
        is_paragraph_end: true,
    });
}

fn trim_trailing_space(tokens: &mut Vec<StyledToken>, width: &mut i64) {
    while let Some(last) = tokens.last() {
        if last.is_space {
            *width = width.saturating_sub(last.width_dots);
            tokens.pop();
        } else {
            break;
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "rasterizes wrapped layout using preloaded regular and bold font faces"
)]
fn rasterize_layout(
    bitmap: &mut Bitmap1Bit,
    layout: &TextLayout,
    align: TextAlign,
    box_w_dots: i64,
    font_size_um: i64,
    profile: ThermalHeadProfile,
    regular_face: &LoadedFace,
    bold_face: &LoadedFace,
) -> Result<(), RenderError> {
    let mut line_top = 0i64;
    let clip_rect = DotRect::new(
        0,
        0,
        i64::from(bitmap.width_dots()),
        i64::from(bitmap.height_dots()),
    );

    for line in &layout.lines {
        let baseline_y = line_top.saturating_add(layout.metrics.ascender);
        let space_count = line.tokens.iter().filter(|t| t.is_space).count();
        let extra_space_total = if align == TextAlign::Justify
            && !line.is_paragraph_end
            && space_count > 0
            && box_w_dots > line.width_dots
        {
            box_w_dots.saturating_sub(line.width_dots)
        } else {
            0
        };

        let start_x = match align {
            TextAlign::Left | TextAlign::Justify => 0,
            TextAlign::Center => box_w_dots.saturating_sub(line.width_dots).max(0) / 2,
            TextAlign::Right => box_w_dots.saturating_sub(line.width_dots).max(0),
        };

        let mut pen_x = start_x;
        let mut space_idx = 0usize;
        let space_count_i64 = i64::try_from(space_count).unwrap_or(1).max(1);
        let base_extra = extra_space_total / space_count_i64;
        let rem_extra = extra_space_total % space_count_i64;

        for token in &line.tokens {
            let token_start_x = pen_x;
            for &sc in &token.chars {
                let face = if sc.bold { bold_face } else { regular_face };
                let glyph = face.rasterize_char(sc.ch, font_size_um, profile)?;
                if let Some(ref gbmp) = glyph.bitmap {
                    blit_clipped(
                        bitmap,
                        gbmp,
                        pen_x.saturating_add(glyph.bearing_x_dots),
                        baseline_y.saturating_add(glyph.offset_y_dots),
                        clip_rect,
                    );
                }
                if sc.underline {
                    let ul_y = baseline_y.saturating_add(layout.metrics.underline_offset);
                    bitmap.fill_rect(
                        DotRect::new(
                            pen_x,
                            ul_y,
                            glyph.advance_dots,
                            layout.metrics.underline_thickness,
                        ),
                        true,
                    );
                }
                pen_x = pen_x.saturating_add(glyph.advance_dots);
            }

            if token.is_space && extra_space_total > 0 {
                let bonus = if i64::try_from(space_idx).unwrap_or(0) < rem_extra {
                    base_extra + 1
                } else {
                    base_extra
                };
                if token.chars.iter().any(|c| c.underline) {
                    let ul_y = baseline_y.saturating_add(layout.metrics.underline_offset);
                    bitmap.fill_rect(
                        DotRect::new(
                            token_start_x,
                            ul_y,
                            pen_x.saturating_sub(token_start_x).saturating_add(bonus),
                            layout.metrics.underline_thickness,
                        ),
                        true,
                    );
                }
                pen_x = pen_x.saturating_add(bonus);
                space_idx += 1;
            }
        }

        line_top = line_top.saturating_add(layout.metrics.line_height);
    }
    Ok(())
}

fn blit_clipped(dst: &mut Bitmap1Bit, src: &Bitmap1Bit, dst_x: i64, dst_y: i64, clip: DotRect) {
    for sy in 0..i64::from(src.height_dots()) {
        let ty = dst_y.saturating_add(sy);
        if ty < clip.y || ty >= clip.bottom() {
            continue;
        }
        for sx in 0..i64::from(src.width_dots()) {
            let tx = dst_x.saturating_add(sx);
            if tx < clip.x || tx >= clip.right() {
                continue;
            }
            if src.get_dot(sx, sy) {
                dst.set_dot(tx, ty, true);
            }
        }
    }
}
