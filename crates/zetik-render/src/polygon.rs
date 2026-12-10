//! Integer nanometer quantification and 1-bit rasterization of closed polygon layers.

// Rust guideline compliant 2026-12-10

use zetik_ir::{Orientation, PolygonLayer};

use crate::bitmap::Bitmap1Bit;
use crate::error::RenderError;
use crate::geometry::{DotPoint, DotRect, oriented_dimensions};
use crate::profile::{NM_PER_UM, ThermalHeadProfile};
use crate::quantized::QuantizedPolygon;

/// Vertex in post-orientation integer nanometers.
#[derive(Debug, Clone, Copy)]
struct NmPoint {
    x: i128,
    y: i128,
}

/// Quantizes an IR polygon into post-orientation dots with a pre-rendered raster.
///
/// Vertices stay in exact integer nanometers while the raster is computed: each dot
/// is painted when its center lies inside the polygon (even-odd rule, when `filled`)
/// or within half the snapped stroke of an edge (round joins). No float is involved.
///
/// # Errors
/// Returns [`RenderError::InvalidGeometry`] for fewer than three points, a negative
/// stroke, or a polygon with neither stroke nor fill, and
/// [`RenderError::ArithmeticOverflow`] when coordinates exceed the integer range.
pub(crate) fn quantize_polygon(
    polygon: &PolygonLayer,
    profile: ThermalHeadProfile,
    canvas_w: i64,
    canvas_h: i64,
    orientation: Orientation,
) -> Result<QuantizedPolygon, RenderError> {
    let invalid = |reason: String| RenderError::InvalidGeometry {
        layer_id: polygon.layer_id.clone(),
        reason,
    };
    if polygon.points.len() < 3 {
        return Err(invalid(format!(
            "polygon needs at least 3 points, got {}",
            polygon.points.len()
        )));
    }
    if polygon.stroke_um < 0 {
        return Err(invalid(format!(
            "stroke_um ({}) must be non-negative",
            polygon.stroke_um
        )));
    }
    if polygon.stroke_um == 0 && !polygon.filled {
        return Err(invalid(
            "polygon with zero stroke_um must be filled".to_owned(),
        ));
    }

    let pitch = i128::from(profile.dot_pitch_nm());
    let width_nm = i128::from(canvas_w) * pitch;
    let height_nm = i128::from(canvas_h) * pitch;
    let points: Vec<NmPoint> = polygon
        .points
        .iter()
        .map(|point| {
            let x = i128::from(point.x_um) * i128::from(NM_PER_UM);
            let y = i128::from(point.y_um) * i128::from(NM_PER_UM);
            rotate_nm(NmPoint { x, y }, width_nm, height_nm, orientation)
        })
        .collect();

    let stroke_dots = profile.snap_stroke_dots(polygon.stroke_um)?;
    let stroke_nm = i128::from(stroke_dots) * pitch;
    let half_stroke = stroke_nm / 2;

    let (oriented_w, oriented_h) = oriented_dimensions(canvas_w, canvas_h, orientation);
    let min_x = points.iter().map(|p| p.x).min().unwrap_or(0) - half_stroke;
    let min_y = points.iter().map(|p| p.y).min().unwrap_or(0) - half_stroke;
    let max_x = points.iter().map(|p| p.x).max().unwrap_or(0) + half_stroke;
    let max_y = points.iter().map(|p| p.y).max().unwrap_or(0) + half_stroke;
    let x0 = clamp_dot(min_x.div_euclid(pitch), oriented_w)?;
    let y0 = clamp_dot(min_y.div_euclid(pitch), oriented_h)?;
    let x1 = clamp_dot(ceil_div(max_x, pitch).saturating_add(1), oriented_w)?;
    let y1 = clamp_dot(ceil_div(max_y, pitch).saturating_add(1), oriented_h)?;
    let width = (x1 - x0).max(1);
    let height = (y1 - y0).max(1);

    let raster_w = u32::try_from(width).map_err(|_| RenderError::ArithmeticOverflow)?;
    let raster_h = u32::try_from(height).map_err(|_| RenderError::ArithmeticOverflow)?;
    let mut raster = Bitmap1Bit::new(raster_w, raster_h)?;

    // Work relative to the raster origin to keep the squared terms small.
    let origin = NmPoint {
        x: i128::from(x0) * pitch,
        y: i128::from(y0) * pitch,
    };
    let local: Vec<NmPoint> = points
        .iter()
        .map(|p| NmPoint {
            x: p.x - origin.x,
            y: p.y - origin.y,
        })
        .collect();

    for dy in 0..height {
        let cy = i128::from(dy) * pitch + pitch / 2;
        for dx in 0..width {
            let cx = i128::from(dx) * pitch + pitch / 2;
            let center = NmPoint { x: cx, y: cy };
            let inside = polygon.filled && contains_even_odd(&local, center);
            let on_stroke = stroke_nm > 0 && near_outline(&local, center, stroke_nm)?;
            if inside || on_stroke {
                raster.set_dot(dx, dy, true);
            }
        }
    }

    let dot_points = points
        .iter()
        .map(|p| {
            Ok(DotPoint::new(
                round_div(p.x, pitch)?,
                round_div(p.y, pitch)?,
            ))
        })
        .collect::<Result<Vec<_>, RenderError>>()?;

    Ok(QuantizedPolygon {
        layer_id: polygon.layer_id.clone(),
        bounds: DotRect::new(x0, y0, width, height),
        points: dot_points,
        stroke_dots,
        filled: polygon.filled,
        ink_channel: polygon.ink_channel,
        raster,
    })
}

/// Rotates a continuous nanometer point clockwise inside a `width` by `height` extent.
const fn rotate_nm(point: NmPoint, width: i128, height: i128, orientation: Orientation) -> NmPoint {
    match orientation {
        Orientation::Deg0 => point,
        Orientation::Deg90 => NmPoint {
            x: height - point.y,
            y: point.x,
        },
        Orientation::Deg180 => NmPoint {
            x: width - point.x,
            y: height - point.y,
        },
        Orientation::Deg270 => NmPoint {
            x: point.y,
            y: width - point.x,
        },
    }
}

fn ceil_div(value: i128, divisor: i128) -> i128 {
    let quot = value.div_euclid(divisor);
    if value.rem_euclid(divisor) == 0 {
        quot
    } else {
        quot + 1
    }
}

fn round_div(value: i128, divisor: i128) -> Result<i64, RenderError> {
    let rounded = (2 * value + divisor).div_euclid(2 * divisor);
    i64::try_from(rounded).map_err(|_| RenderError::ArithmeticOverflow)
}

fn clamp_dot(value: i128, limit: i64) -> Result<i64, RenderError> {
    let clamped = value.clamp(0, i128::from(limit));
    i64::try_from(clamped).map_err(|_| RenderError::ArithmeticOverflow)
}

/// Even-odd point-in-polygon test with exact integer cross products.
fn contains_even_odd(points: &[NmPoint], p: NmPoint) -> bool {
    let mut inside = false;
    let count = points.len();
    for i in 0..count {
        let a = points[i];
        let b = points[(i + 1) % count];
        if (a.y > p.y) != (b.y > p.y) {
            let lhs = (p.x - a.x) * (b.y - a.y);
            let rhs = (p.y - a.y) * (b.x - a.x);
            let crosses = if b.y > a.y { lhs < rhs } else { lhs > rhs };
            if crosses {
                inside = !inside;
            }
        }
    }
    inside
}

/// Returns `true` when `p` lies within `stroke_nm / 2` of any polygon edge.
///
/// Compares `4 * distance^2 <= stroke_nm^2` so the half stroke never truncates.
fn near_outline(points: &[NmPoint], p: NmPoint, stroke_nm: i128) -> Result<bool, RenderError> {
    let limit = stroke_nm
        .checked_mul(stroke_nm)
        .ok_or(RenderError::ArithmeticOverflow)?;
    let count = points.len();
    for i in 0..count {
        let a = points[i];
        let b = points[(i + 1) % count];
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let (vx, vy) = (p.x - a.x, p.y - a.y);
        let dot = vx * dx + vy * dy;
        let len2 = dx * dx + dy * dy;
        let hit = if dot <= 0 || len2 == 0 {
            4 * (vx * vx + vy * vy) <= limit
        } else if dot >= len2 {
            let (wx, wy) = (p.x - b.x, p.y - b.y);
            4 * (wx * wx + wy * wy) <= limit
        } else {
            let cross = dx * vy - dy * vx;
            let lhs = cross
                .checked_mul(cross)
                .and_then(|c| c.checked_mul(4))
                .ok_or(RenderError::ArithmeticOverflow)?;
            let rhs = limit
                .checked_mul(len2)
                .ok_or(RenderError::ArithmeticOverflow)?;
            lhs <= rhs
        };
        if hit {
            return Ok(true);
        }
    }
    Ok(false)
}
