//! Two-stage thermal quantification (`prepare_label`) and 1-bit rasterization (`rasterize`).

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;

use zetik_expr::{EvalContext, ExprError, Expression};
use zetik_ir::{
    InkChannel, LabelDocument, Layer, LineLayer, MonochromeGraphicLayer, Orientation, ShapeBoxLayer,
};

use crate::asset::{AssetResolver, ResolvedAsset};
use crate::barcode::{
    quantize_barcode_1d, quantize_barcode_2d, rasterize_barcode_1d, rasterize_barcode_2d,
};
use crate::bitmap::{Bitmap1Bit, SPOT_RED_RGBA};
use crate::dither::quantize_asset_to_bitmap;
use crate::error::RenderError;
use crate::geometry::{
    DotPoint, DotRect, compose_orientations, line_bounding_rect, oriented_dimensions, rotate_point,
    rotate_rect,
};
use crate::overlay::{OverlayBox, OverlayKind};
use crate::polygon::quantize_polygon;
use crate::profile::ThermalHeadProfile;
use crate::quantized::{
    QuantizedDynamicTable, QuantizedLabel, QuantizedLayer, QuantizedLine,
    QuantizedMonochromeGraphic, QuantizedShapeBox, RenderDiagnostic,
};
use crate::stencil::{BUILTIN_B3_STENCIL_URI, render_b3_stencil};
use crate::table::quantize_dynamic_table;
use crate::text::quantize_rich_text;

enum PreparedEntry {
    Static {
        layer: Box<QuantizedLayer>,
        overlays: Vec<OverlayBox>,
    },
    PaginatedTable {
        pages: Vec<QuantizedDynamicTable>,
        overlay: OverlayBox,
    },
}

impl PreparedEntry {
    fn static_box(
        layer: QuantizedLayer,
        kind: OverlayKind,
        bounds: DotRect,
        label: Option<String>,
    ) -> Self {
        let overlay = OverlayBox {
            layer_id: layer.layer_id().to_owned(),
            kind,
            bounds,
            label,
        };
        Self::Static {
            layer: Box::new(layer),
            overlays: vec![overlay],
        }
    }

    fn static_multi(layer: QuantizedLayer, overlays: Vec<OverlayBox>) -> Self {
        Self::Static {
            layer: Box::new(layer),
            overlays,
        }
    }
}

/// Evaluates `doc.computed` expressions on top of runtime `data` in deterministic dependency order.
///
/// Computed variables may reference runtime variables in `data` or other computed variables
/// declared in `doc.computed`. Evaluation resolves dependencies iteratively and rejects
/// cyclic references deterministically.
///
/// # Errors
/// Returns [`RenderError::ExpressionEvaluation`] if any computed expression fails to parse or
/// evaluate, or [`RenderError::ComputedCycle`] if computed variables form a cycle.
pub fn evaluate_document_context(
    doc: &LabelDocument,
    data: &EvalContext,
) -> Result<EvalContext, RenderError> {
    let mut ctx = data.clone();
    if doc.computed.is_empty() {
        return Ok(ctx);
    }

    // Parse all computed expressions upfront so syntax errors fail deterministically.
    let mut pending: BTreeMap<&str, Expression> = BTreeMap::new();
    for (name, src) in &doc.computed {
        let expr = Expression::parse(src).map_err(|err| RenderError::ExpressionEvaluation {
            context: format!("computed.{name}"),
            message: err.to_string(),
        })?;
        pending.insert(name.as_str(), expr);
    }

    while !pending.is_empty() {
        let mut progressed = false;
        let mut next_pending: BTreeMap<&str, Expression> = BTreeMap::new();
        let mut deferred_errors: Vec<(&str, ExprError)> = Vec::new();

        for (name, expr) in pending {
            match expr.eval(&ctx) {
                Ok(value) => {
                    ctx.set_var(name, value);
                    progressed = true;
                }
                Err(err @ ExprError::UnknownVariable { .. }) => {
                    deferred_errors.push((name, err));
                    next_pending.insert(name, expr);
                }
                Err(err) => {
                    return Err(RenderError::ExpressionEvaluation {
                        context: format!("computed.{name}"),
                        message: err.to_string(),
                    });
                }
            }
        }

        if !progressed {
            // Check whether every unresolved variable name is another pending computed variable
            // (a cycle) versus a genuinely missing runtime variable.
            let pending_names: Vec<&str> = next_pending.keys().copied().collect();
            for (name, err) in &deferred_errors {
                if let ExprError::UnknownVariable { name: missing } = err
                    && !next_pending.contains_key(missing.as_str())
                {
                    return Err(RenderError::ExpressionEvaluation {
                        context: format!("computed.{name}"),
                        message: err.to_string(),
                    });
                }
            }
            return Err(RenderError::ComputedCycle {
                variables: pending_names.join(", "),
            });
        }

        pending = next_pending;
    }

    Ok(ctx)
}

/// Evaluates and quantizes a [`LabelDocument`] into one or more dot-snapped [`QuantizedLabel`] pages.
///
/// Performs integer nanometer Dot-Snapping for the target `profile`, resolves `doc.computed`
/// expressions against runtime `data`, applies `doc.canvas.orientation`, and builds
/// structured [`OverlayBox`] metadata for preview and audit consumers.
///
/// # Errors
/// Returns [`RenderError`] when canvas dimensions or layer geometry are invalid, expression
/// evaluation fails, arithmetic overflows, or an unsupported layer type is encountered.
pub fn prepare_label(
    doc: &LabelDocument,
    data: &EvalContext,
    profile: ThermalHeadProfile,
    assets: &(impl AssetResolver + ?Sized),
) -> Result<Vec<QuantizedLabel>, RenderError> {
    if doc.canvas.width_um <= 0 || doc.canvas.height_um <= 0 {
        return Err(RenderError::InvalidCanvasDimensions {
            reason: format!(
                "canvas width_um ({}) and height_um ({}) must be positive",
                doc.canvas.width_um, doc.canvas.height_um
            ),
        });
    }
    if doc.canvas.gap_um < 0 {
        return Err(RenderError::InvalidCanvasDimensions {
            reason: format!("canvas gap_um ({}) must be non-negative", doc.canvas.gap_um),
        });
    }

    let resolved_ctx = evaluate_document_context(doc, data)?;

    let raw_w = profile.um_to_dots_round(doc.canvas.width_um)?;
    let raw_h = profile.um_to_dots_round(doc.canvas.height_um)?;
    let gap_dots_i64 = profile.um_to_dots_round(doc.canvas.gap_um)?;
    if raw_w <= 0 || raw_h <= 0 {
        return Err(RenderError::InvalidCanvasDimensions {
            reason: format!("snapped canvas dimensions ({raw_w}x{raw_h} dots) must be positive"),
        });
    }

    let orientation = doc.canvas.orientation;
    let (oriented_width, oriented_height) = oriented_dimensions(raw_w, raw_h, orientation);
    let width_dots = u32::try_from(oriented_width).map_err(|_| RenderError::ArithmeticOverflow)?;
    let height_dots =
        u32::try_from(oriented_height).map_err(|_| RenderError::ArithmeticOverflow)?;
    let gap_dots = u32::try_from(gap_dots_i64).map_err(|_| RenderError::ArithmeticOverflow)?;

    let mut entries = Vec::with_capacity(doc.layers.len());
    let mut diagnostics: Vec<RenderDiagnostic> = Vec::new();
    let mut total_pages_usize = 1usize;

    for layer in &doc.layers {
        let entry = prepare_layer(
            layer,
            &resolved_ctx,
            profile,
            raw_w,
            raw_h,
            orientation,
            assets,
            &mut diagnostics,
        )?;
        if let PreparedEntry::PaginatedTable { ref pages, .. } = entry {
            total_pages_usize = total_pages_usize.max(pages.len());
        }
        entries.push(entry);
    }

    assemble_pages(
        doc.id,
        profile,
        width_dots,
        height_dots,
        orientation,
        gap_dots,
        total_pages_usize,
        &entries,
        &diagnostics,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "dispatches per-layer quantification with context, canvas bounds, asset resolver, and diagnostics"
)]
fn prepare_layer(
    layer: &Layer,
    resolved_ctx: &EvalContext,
    profile: ThermalHeadProfile,
    raw_w: i64,
    raw_h: i64,
    orientation: Orientation,
    assets: &(impl AssetResolver + ?Sized),
    diagnostics: &mut Vec<RenderDiagnostic>,
) -> Result<PreparedEntry, RenderError> {
    match layer {
        Layer::ShapeBox(shape) => {
            let quantized = quantize_shape_box(shape, profile, raw_w, raw_h, orientation)?;
            let bounds = quantized.bounds;
            Ok(PreparedEntry::static_box(
                QuantizedLayer::ShapeBox(quantized),
                OverlayKind::ShapeBox,
                bounds,
                None,
            ))
        }
        Layer::Line(line) => {
            let quantized = quantize_line(line, profile, raw_w, raw_h, orientation)?;
            let bounds = line_bounding_rect(quantized.start, quantized.end, quantized.stroke_dots);
            Ok(PreparedEntry::static_box(
                QuantizedLayer::Line(quantized),
                OverlayKind::Line,
                bounds,
                None,
            ))
        }
        Layer::RichText(rt) => {
            let (quantized, diag) =
                quantize_rich_text(rt, resolved_ctx, profile, raw_w, raw_h, orientation)?;
            if let Some(d) = diag {
                diagnostics.push(d);
            }
            let bounds = quantized.bounds;
            Ok(PreparedEntry::static_box(
                QuantizedLayer::RichText(quantized),
                OverlayKind::TextBox,
                bounds,
                None,
            ))
        }
        Layer::DynamicTable(table) => {
            let table_pages =
                quantize_dynamic_table(table, resolved_ctx, profile, raw_w, raw_h, orientation)?;
            let overlay = OverlayBox {
                layer_id: table.layer_id.clone(),
                kind: OverlayKind::Table,
                bounds: table_pages[0].bounds,
                label: None,
            };
            Ok(PreparedEntry::PaginatedTable {
                pages: table_pages,
                overlay,
            })
        }
        Layer::Barcode1d(barcode) => {
            let mut layer_overlays = Vec::new();
            let quantized = quantize_barcode_1d(
                barcode,
                resolved_ctx,
                profile,
                raw_w,
                raw_h,
                orientation,
                &mut layer_overlays,
                diagnostics,
            )?;
            Ok(PreparedEntry::static_multi(
                QuantizedLayer::Barcode1d(quantized),
                layer_overlays,
            ))
        }
        Layer::Barcode2d(barcode) => {
            let mut layer_overlays = Vec::new();
            let quantized = quantize_barcode_2d(
                barcode,
                resolved_ctx,
                profile,
                raw_w,
                raw_h,
                orientation,
                &mut layer_overlays,
                diagnostics,
            )?;
            Ok(PreparedEntry::static_multi(
                QuantizedLayer::Barcode2d(quantized),
                layer_overlays,
            ))
        }
        Layer::MonochromeGraphic(graphic) => {
            let quantized =
                quantize_monochrome_graphic(graphic, profile, raw_w, raw_h, orientation, assets)?;
            let bounds = quantized.bounds;
            let label = Some(quantized.asset_ref.clone());
            Ok(PreparedEntry::static_box(
                QuantizedLayer::MonochromeGraphic(quantized),
                OverlayKind::Graphic,
                bounds,
                label,
            ))
        }
        Layer::Polygon(polygon) => prepare_polygon(polygon, profile, raw_w, raw_h, orientation),
    }
}

fn prepare_polygon(
    polygon: &zetik_ir::PolygonLayer,
    profile: ThermalHeadProfile,
    raw_w: i64,
    raw_h: i64,
    orientation: Orientation,
) -> Result<PreparedEntry, RenderError> {
    let quantized = quantize_polygon(polygon, profile, raw_w, raw_h, orientation)?;
    let bounds = quantized.bounds;
    Ok(PreparedEntry::static_box(
        QuantizedLayer::Polygon(quantized),
        OverlayKind::Polygon,
        bounds,
        None,
    ))
}

#[expect(
    clippy::too_many_arguments,
    reason = "assembles paginated QuantizedLabel pages from pre-snapped canvas metadata"
)]
fn assemble_pages(
    document_id: zetik_ir::DocumentId,
    profile: ThermalHeadProfile,
    width_dots: u32,
    height_dots: u32,
    canvas_orientation: Orientation,
    gap_dots: u32,
    total_pages_usize: usize,
    entries: &[PreparedEntry],
    diagnostics: &[RenderDiagnostic],
) -> Result<Vec<QuantizedLabel>, RenderError> {
    let total_pages =
        u32::try_from(total_pages_usize).map_err(|_| RenderError::ArithmeticOverflow)?;
    let mut output_pages = Vec::with_capacity(total_pages_usize);

    for page_idx in 0..total_pages_usize {
        let mut page_layers = Vec::with_capacity(entries.len());
        let mut page_overlays = Vec::with_capacity(entries.len());

        for entry in entries {
            match entry {
                PreparedEntry::Static { layer, overlays } => {
                    page_layers.push(layer.as_ref().clone());
                    page_overlays.extend(overlays.iter().cloned());
                }
                PreparedEntry::PaginatedTable { pages, overlay } => {
                    if let Some(table_slice) = pages.get(page_idx) {
                        page_layers.push(QuantizedLayer::DynamicTable(table_slice.clone()));
                        page_overlays.push(overlay.clone());
                    }
                }
            }
        }

        let page_index = u32::try_from(page_idx).map_err(|_| RenderError::ArithmeticOverflow)?;
        output_pages.push(QuantizedLabel {
            document_id,
            profile,
            page_index,
            total_pages,
            width_dots,
            height_dots,
            canvas_orientation,
            gap_dots,
            layers: page_layers,
            overlays: page_overlays,
            diagnostics: diagnostics.to_vec(),
        });
    }

    Ok(output_pages)
}

/// Deterministic 1-bit ink planes of one rasterized [`QuantizedLabel`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InkPlanes {
    /// Black thermal plane (every [`InkChannel::Black`] layer).
    pub black: Bitmap1Bit,
    /// Spot red plane, present only when at least one layer prints on
    /// [`InkChannel::SpotRed`]. Same dimensions as `black`.
    pub spot_red: Option<Bitmap1Bit>,
}

impl InkPlanes {
    /// Composites both planes into an RGBA8888 preview buffer.
    ///
    /// Black dots use `ink`, spot-red dots use [`SPOT_RED_RGBA`] and are drawn over
    /// black, and every other dot uses `media`.
    #[must_use]
    pub fn to_rgba_with_colors(&self, ink: [u8; 4], media: [u8; 4]) -> Vec<u8> {
        let mut rgba = self.black.to_rgba_with_colors(ink, media);
        if let Some(red) = &self.spot_red {
            let width = i64::from(red.width_dots());
            let mut pixels = rgba.as_chunks_mut::<4>().0.iter_mut();
            for y in 0..i64::from(red.height_dots()) {
                for x in 0..width {
                    let Some(pixel) = pixels.next() else {
                        return rgba;
                    };
                    if red.get_dot(x, y) {
                        *pixel = SPOT_RED_RGBA;
                    }
                }
            }
        }
        rgba
    }
}

/// Rasterizes the black plane of a [`QuantizedLabel`] into a deterministic 1-bit [`Bitmap1Bit`].
///
/// Layers on [`InkChannel::SpotRed`] are left out; use [`rasterize_planes`] to get them.
///
/// # Errors
/// Returns [`RenderError::InvalidBitmapDimensions`] if the quantized label dimensions are
/// invalid or exceed [`MAX_BITMAP_DOTS`](crate::MAX_BITMAP_DOTS).
pub fn rasterize(label: &QuantizedLabel) -> Result<Bitmap1Bit, RenderError> {
    rasterize_channel(label, InkChannel::Black)
}

/// Rasterizes a [`QuantizedLabel`] into its black plane and optional spot red plane.
///
/// Both planes share the label dimensions, so a dual-head printer can lay them over
/// each other dot for dot. `spot_red` is `None` when no layer uses
/// [`InkChannel::SpotRed`].
///
/// # Errors
/// Returns [`RenderError::InvalidBitmapDimensions`] if the quantized label dimensions are
/// invalid or exceed [`MAX_BITMAP_DOTS`](crate::MAX_BITMAP_DOTS).
pub fn rasterize_planes(label: &QuantizedLabel) -> Result<InkPlanes, RenderError> {
    let black = rasterize_channel(label, InkChannel::Black)?;
    let spot_red = if label.has_spot_red() {
        Some(rasterize_channel(label, InkChannel::SpotRed)?)
    } else {
        None
    };
    Ok(InkPlanes { black, spot_red })
}

fn rasterize_channel(
    label: &QuantizedLabel,
    channel: InkChannel,
) -> Result<Bitmap1Bit, RenderError> {
    let mut bitmap = Bitmap1Bit::new(label.width_dots, label.height_dots)?;
    for layer in label.layers.iter().filter(|l| l.ink_channel() == channel) {
        match layer {
            QuantizedLayer::ShapeBox(shape) => {
                bitmap.draw_shape_box(
                    shape.bounds,
                    shape.stroke_dots,
                    shape.corner_radius_dots,
                    shape.filled,
                );
            }
            QuantizedLayer::Line(line) => {
                bitmap.draw_line(line.start, line.end, line.stroke_dots);
            }
            QuantizedLayer::RichText(rt) if rt.reverse => {
                bitmap.blit_inverting(&rt.raster, rt.bounds.x, rt.bounds.y);
            }
            QuantizedLayer::RichText(rt) => {
                bitmap.blit(&rt.raster, rt.bounds.x, rt.bounds.y);
            }
            QuantizedLayer::DynamicTable(table) => {
                bitmap.blit(&table.raster, table.bounds.x, table.bounds.y);
            }
            QuantizedLayer::Barcode1d(barcode) => {
                rasterize_barcode_1d(&mut bitmap, barcode, label.profile)?;
            }
            QuantizedLayer::Barcode2d(barcode) => {
                rasterize_barcode_2d(&mut bitmap, barcode);
            }
            QuantizedLayer::MonochromeGraphic(graphic) => {
                bitmap.blit(&graphic.bitmap, graphic.bounds.x, graphic.bounds.y);
            }
            QuantizedLayer::Polygon(polygon) => {
                bitmap.blit(&polygon.raster, polygon.bounds.x, polygon.bounds.y);
            }
        }
    }
    Ok(bitmap)
}

fn quantize_shape_box(
    shape: &ShapeBoxLayer,
    profile: ThermalHeadProfile,
    canvas_w: i64,
    canvas_h: i64,
    orientation: Orientation,
) -> Result<QuantizedShapeBox, RenderError> {
    if shape.width_um <= 0 || shape.height_um <= 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: shape.layer_id.clone(),
            reason: format!(
                "width_um ({}) and height_um ({}) must be positive",
                shape.width_um, shape.height_um
            ),
        });
    }
    if shape.stroke_um < 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: shape.layer_id.clone(),
            reason: format!("stroke_um ({}) must be non-negative", shape.stroke_um),
        });
    }
    if shape.corner_radius_um < 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: shape.layer_id.clone(),
            reason: format!(
                "corner_radius_um ({}) must be non-negative",
                shape.corner_radius_um
            ),
        });
    }

    let x = profile.um_to_dots_round(shape.x_um)?;
    let y = profile.um_to_dots_round(shape.y_um)?;
    let w = profile.um_to_dots_round(shape.width_um)?.max(1);
    let h = profile.um_to_dots_round(shape.height_um)?.max(1);
    let stroke_dots = profile.snap_stroke_dots(shape.stroke_um)?;
    let corner_radius_dots = if shape.corner_radius_um == 0 {
        0
    } else {
        profile.um_to_dots_round(shape.corner_radius_um)?
    };

    let raw_rect = DotRect::new(x, y, w, h);
    let bounds = rotate_rect(raw_rect, canvas_w, canvas_h, orientation);

    Ok(QuantizedShapeBox {
        layer_id: shape.layer_id.clone(),
        bounds,
        stroke_dots,
        corner_radius_dots,
        filled: shape.filled,
        ink_channel: shape.ink_channel,
    })
}

fn quantize_line(
    line: &LineLayer,
    profile: ThermalHeadProfile,
    canvas_w: i64,
    canvas_h: i64,
    orientation: Orientation,
) -> Result<QuantizedLine, RenderError> {
    if line.stroke_um < 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: line.layer_id.clone(),
            reason: format!("stroke_um ({}) must be non-negative", line.stroke_um),
        });
    }

    let raw_start = DotPoint::new(
        profile.um_to_dots_round(line.x1_um)?,
        profile.um_to_dots_round(line.y1_um)?,
    );
    let raw_end = DotPoint::new(
        profile.um_to_dots_round(line.x2_um)?,
        profile.um_to_dots_round(line.y2_um)?,
    );
    let stroke_dots = profile.snap_stroke_dots(line.stroke_um)?;

    let start = rotate_point(raw_start, canvas_w, canvas_h, orientation);
    let end = rotate_point(raw_end, canvas_w, canvas_h, orientation);

    Ok(QuantizedLine {
        layer_id: line.layer_id.clone(),
        start,
        end,
        stroke_dots,
        ink_channel: line.ink_channel,
    })
}

fn quantize_monochrome_graphic(
    graphic: &MonochromeGraphicLayer,
    profile: ThermalHeadProfile,
    canvas_w: i64,
    canvas_h: i64,
    canvas_orientation: Orientation,
    assets: &(impl AssetResolver + ?Sized),
) -> Result<QuantizedMonochromeGraphic, RenderError> {
    if graphic.width_um <= 0 || graphic.height_um <= 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: graphic.layer_id.clone(),
            reason: format!(
                "width_um ({}) and height_um ({}) must be positive",
                graphic.width_um, graphic.height_um
            ),
        });
    }

    let x = profile.um_to_dots_round(graphic.x_um)?;
    let y = profile.um_to_dots_round(graphic.y_um)?;
    let w = profile.um_to_dots_round(graphic.width_um)?.max(1);
    let h = profile.um_to_dots_round(graphic.height_um)?.max(1);

    let raw_rect = DotRect::new(x, y, w, h);
    let bounds = rotate_rect(raw_rect, canvas_w, canvas_h, canvas_orientation);

    // Pre-rotation raster dimensions in the graphic's natural orientation.
    let (nat_width, nat_height) = oriented_dimensions(w, h, graphic.rotation);
    let nat_w = u32::try_from(nat_width).map_err(|_| RenderError::ArithmeticOverflow)?;
    let nat_h = u32::try_from(nat_height).map_err(|_| RenderError::ArithmeticOverflow)?;
    let total_orientation = compose_orientations(graphic.rotation, canvas_orientation);

    let resolved = match assets.resolve(&graphic.asset_ref)? {
        Some(asset) => asset,
        None if graphic.asset_ref == BUILTIN_B3_STENCIL_URI => {
            ResolvedAsset::Bitmap1Bit(render_b3_stencil(nat_w, nat_h)?)
        }
        None => {
            return Err(RenderError::AssetResolution {
                asset_ref: graphic.asset_ref.clone(),
                reason: "asset not found".to_owned(),
            });
        }
    };

    let bitmap = quantize_asset_to_bitmap(
        &graphic.asset_ref,
        &resolved,
        nat_w,
        nat_h,
        graphic.dither_mode,
        total_orientation,
    )?;

    Ok(QuantizedMonochromeGraphic {
        layer_id: graphic.layer_id.clone(),
        asset_ref: graphic.asset_ref.clone(),
        bounds,
        dither_mode: graphic.dither_mode,
        orientation: total_orientation,
        bitmap,
        ink_channel: graphic.ink_channel,
    })
}
