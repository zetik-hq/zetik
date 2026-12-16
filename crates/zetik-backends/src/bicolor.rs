//! Spot-red handling for single-ribbon thermal targets.
//!
//! Thermal printers burn one ribbon, so a label with [`InkChannel::SpotRed`]
//! layers needs the job to say how red reaches the media (see [`BicolorMode`]).

// Rust guideline compliant 2026-12-10

use zetik_ir::InkChannel;
use zetik_render::{DotRect, QuantizedLabel, QuantizedLayer, oriented_dimensions, rotate_rect};

use crate::config::{BicolorMode, PreprintedSlot};
use crate::error::BackendError;

/// Labels a thermal target compiles once spot red has been resolved.
pub(crate) enum ThermalPlan {
    /// The batch has no spot red: compile it unchanged.
    Unchanged,
    /// Compile these planes instead of the input batch, in order.
    Planes(Vec<Plane>),
}

/// One monochrome plane and whether it carries the job's RFID encode.
pub(crate) struct Plane {
    /// Labels of this plane.
    pub(crate) labels: Vec<QuantizedLabel>,
    /// Whether the RFID job (if any) runs with this plane.
    pub(crate) with_rfid: bool,
}

/// Resolves spot red for a thermal target according to `mode`.
///
/// # Errors
/// Returns [`BackendError::UnsupportedFeature`] under [`BicolorMode::Monochrome`]
/// when a label carries spot red, and [`BackendError::PreprintedStockMismatch`]
/// when a spot-red layer does not land on a preprinted slot.
pub(crate) fn plan_thermal(
    labels: &[QuantizedLabel],
    target: crate::BackendTarget,
    mode: &BicolorMode,
) -> Result<ThermalPlan, BackendError> {
    if !labels.iter().any(QuantizedLabel::has_spot_red) {
        return Ok(ThermalPlan::Unchanged);
    }
    match mode {
        BicolorMode::Monochrome => Err(BackendError::UnsupportedFeature {
            target,
            feature: "spot_red ink channel",
        }),
        BicolorMode::DualHead => {
            // Each label is sent as its black plane followed by its red plane, so the
            // two heads stay in step label by label.
            let planes = labels
                .iter()
                .flat_map(|label| {
                    [
                        Plane {
                            labels: vec![label.ink_plane(InkChannel::Black)],
                            with_rfid: true,
                        },
                        Plane {
                            labels: vec![label.ink_plane(InkChannel::SpotRed)],
                            with_rfid: false,
                        },
                    ]
                })
                .collect();
            Ok(ThermalPlan::Planes(planes))
        }
        BicolorMode::PreprintedStock { slots } => {
            for label in labels {
                check_preprinted(label, slots)?;
            }
            Ok(ThermalPlan::Planes(vec![Plane {
                labels: labels
                    .iter()
                    .map(|label| label.ink_plane(InkChannel::Black))
                    .collect(),
                with_rfid: true,
            }]))
        }
    }
}

/// Checks that every spot-red layer of `label` lands on one preprinted slot.
fn check_preprinted(label: &QuantizedLabel, slots: &[PreprintedSlot]) -> Result<(), BackendError> {
    let slot_rects = slots
        .iter()
        .map(|slot| slot_rect(label, slot))
        .collect::<Result<Vec<_>, _>>()?;
    for layer in &label.layers {
        if layer.ink_channel() != InkChannel::SpotRed {
            continue;
        }
        let bounds = layer.bounds();
        let tolerance = 1 + stroke_dots(layer).div_euclid(2) + stroke_dots(layer).rem_euclid(2);
        if !slot_rects
            .iter()
            .any(|slot| rect_matches(bounds, *slot, tolerance))
        {
            return Err(BackendError::PreprintedStockMismatch {
                layer_id: layer.layer_id().to_owned(),
                reason: format!(
                    "bounds {}x{} at ({}, {}) dots match no declared slot within {tolerance} dots",
                    bounds.width, bounds.height, bounds.x, bounds.y
                ),
            });
        }
    }
    Ok(())
}

/// Converts a slot to final, oriented dot space of `label`.
fn slot_rect(label: &QuantizedLabel, slot: &PreprintedSlot) -> Result<DotRect, BackendError> {
    let profile = label.profile;
    let x = profile.um_to_dots_round(slot.x_um)?;
    let y = profile.um_to_dots_round(slot.y_um)?;
    let width = profile.um_to_dots_round(slot.width_um)?;
    let height = profile.um_to_dots_round(slot.height_um)?;
    let (canvas_w, canvas_h) = oriented_dimensions(
        i64::from(label.width_dots),
        i64::from(label.height_dots),
        label.canvas_orientation,
    );
    Ok(rotate_rect(
        DotRect::new(x, y, width, height),
        canvas_w,
        canvas_h,
        label.canvas_orientation,
    ))
}

/// Stroke width of an outlined layer, which widens its bounds around the outline.
const fn stroke_dots(layer: &QuantizedLayer) -> i64 {
    match layer {
        QuantizedLayer::ShapeBox(b) => b.stroke_dots,
        QuantizedLayer::Line(l) => l.stroke_dots,
        QuantizedLayer::Polygon(p) => p.stroke_dots,
        _ => 0,
    }
}

/// Whether every edge of `bounds` lies within `tolerance` dots of the same edge of `slot`.
fn rect_matches(bounds: DotRect, slot: DotRect, tolerance: i64) -> bool {
    let close = |a: i64, b: i64| a.abs_diff(b) <= tolerance.unsigned_abs();
    close(bounds.x, slot.x)
        && close(bounds.y, slot.y)
        && close(bounds.x + bounds.width, slot.x + slot.width)
        && close(bounds.y + bounds.height, slot.y + slot.height)
}
