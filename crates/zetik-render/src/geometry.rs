//! Integer dot-space geometry primitives and orthogonal quarter-turn rotations.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};
use zetik_ir::Orientation;

/// Signed integer 2D point in thermal print-head dot coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct DotPoint {
    /// Horizontal coordinate in thermal dots (increases left to right).
    pub x: i64,
    /// Vertical coordinate in thermal dots (increases top to bottom).
    pub y: i64,
}

impl DotPoint {
    /// Creates a new [`DotPoint`] at `(x, y)`.
    #[must_use]
    pub const fn new(x: i64, y: i64) -> Self {
        Self { x, y }
    }
}

/// Axis-aligned rectangle in thermal print-head dot coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct DotRect {
    /// Left edge X coordinate in thermal dots.
    pub x: i64,
    /// Top edge Y coordinate in thermal dots.
    pub y: i64,
    /// Rectangle width in thermal dots.
    pub width: i64,
    /// Rectangle height in thermal dots.
    pub height: i64,
}

impl DotRect {
    /// Creates a new [`DotRect`] with origin `(x, y)` and size `(width, height)`.
    #[must_use]
    pub const fn new(x: i64, y: i64, width: i64, height: i64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Returns the exclusive right edge (`x + width`) using saturating arithmetic.
    #[must_use]
    pub const fn right(self) -> i64 {
        self.x.saturating_add(self.width)
    }

    /// Returns the exclusive bottom edge (`y + height`) using saturating arithmetic.
    #[must_use]
    pub const fn bottom(self) -> i64 {
        self.y.saturating_add(self.height)
    }
}

/// Composes two clockwise orthogonal orientations modulo 360 degrees.
#[must_use]
pub const fn compose_orientations(a: Orientation, b: Orientation) -> Orientation {
    match (a.degrees() + b.degrees()) % 360 {
        90 => Orientation::Deg90,
        180 => Orientation::Deg180,
        270 => Orientation::Deg270,
        _ => Orientation::Deg0,
    }
}

/// Returns `(width, height)` after applying a clockwise orthogonal orientation.
#[must_use]
pub const fn oriented_dimensions(width: i64, height: i64, orientation: Orientation) -> (i64, i64) {
    match orientation {
        Orientation::Deg0 | Orientation::Deg180 => (width, height),
        Orientation::Deg90 | Orientation::Deg270 => (height, width),
    }
}

/// Rotates a single dot coordinate clockwise inside a `width` by `height` grid.
#[must_use]
pub const fn rotate_point(
    point: DotPoint,
    width: i64,
    height: i64,
    orientation: Orientation,
) -> DotPoint {
    match orientation {
        Orientation::Deg0 => point,
        Orientation::Deg90 => DotPoint::new(height - 1 - point.y, point.x),
        Orientation::Deg180 => DotPoint::new(width - 1 - point.x, height - 1 - point.y),
        Orientation::Deg270 => DotPoint::new(point.y, width - 1 - point.x),
    }
}

/// Returns the dot rectangle covered by a stroked line segment.
pub(crate) fn line_bounding_rect(start: DotPoint, end: DotPoint, stroke_dots: i64) -> DotRect {
    let half = stroke_dots.max(1) / 2;
    let expand = stroke_dots.max(1) - 1 - half;
    let min_x = start.x.min(end.x).saturating_sub(half);
    let min_y = start.y.min(end.y).saturating_sub(half);
    let max_x = start.x.max(end.x).saturating_add(expand);
    let max_y = start.y.max(end.y).saturating_add(expand);
    DotRect::new(
        min_x,
        min_y,
        max_x.saturating_sub(min_x).saturating_add(1),
        max_y.saturating_sub(min_y).saturating_add(1),
    )
}

/// Rotates an axis-aligned rectangle clockwise inside a `canvas_width` by `canvas_height` grid.
#[must_use]
pub const fn rotate_rect(
    rect: DotRect,
    canvas_width: i64,
    canvas_height: i64,
    orientation: Orientation,
) -> DotRect {
    match orientation {
        Orientation::Deg0 => rect,
        Orientation::Deg90 => DotRect::new(
            canvas_height - rect.y - rect.height,
            rect.x,
            rect.height,
            rect.width,
        ),
        Orientation::Deg180 => DotRect::new(
            canvas_width - rect.x - rect.width,
            canvas_height - rect.y - rect.height,
            rect.width,
            rect.height,
        ),
        Orientation::Deg270 => DotRect::new(
            rect.y,
            canvas_width - rect.x - rect.width,
            rect.height,
            rect.width,
        ),
    }
}
