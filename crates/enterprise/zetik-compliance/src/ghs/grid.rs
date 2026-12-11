//! Compacting pictogram grid: lays out only the active pictograms, never an empty diamond.

// Rust guideline compliant 2026-12-10

use serde::{Deserialize, Serialize};
use zetik_ir::{IrVersion, LabelDocument, Layer};

use super::GHS_LAYER_PREFIX;
use super::diagnostic::GhsDiagnostic;
use super::pictogram::GhsPictogram;

/// Rectangular label region that holds the hazard pictograms, in integer micrometers.
///
/// Active pictograms fill rows left to right in `GHS01..GHS09` order. Each row is centered
/// horizontally and the block of rows is centered vertically, so removing a pictogram
/// compacts the grid instead of leaving an empty diamond.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GhsPictogramGrid {
    /// Left edge of the region in micrometers (`µm`).
    pub x_um: i64,
    /// Top edge of the region in micrometers (`µm`).
    pub y_um: i64,
    /// Region width in micrometers (`µm`).
    pub width_um: i64,
    /// Region height in micrometers (`µm`).
    pub height_um: i64,
    /// Side of the square bounding box of each diamond in micrometers (`µm`).
    pub diamond_um: i64,
    /// Gap between neighboring diamond boxes in micrometers (`µm`).
    pub gap_um: i64,
}

/// Position of one active pictogram inside a [`GhsPictogramGrid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GhsPlacement {
    /// The pictogram drawn in this box.
    pub pictogram: GhsPictogram,
    /// Left edge of the diamond bounding box in micrometers (`µm`).
    pub x_um: i64,
    /// Top edge of the diamond bounding box in micrometers (`µm`).
    pub y_um: i64,
    /// Side of the diamond bounding box in micrometers (`µm`).
    pub size_um: i64,
}

impl GhsPlacement {
    /// Builds the spot-red border and black symbol layers of this placement.
    #[must_use]
    pub fn layers(&self) -> Vec<Layer> {
        self.pictogram.layers(self.x_um, self.y_um, self.size_um)
    }
}

impl GhsPictogramGrid {
    /// Number of diamonds that fit in one row.
    fn columns(&self) -> i64 {
        self.width_um
            .saturating_add(self.gap_um)
            .checked_div(self.diamond_um.saturating_add(self.gap_um))
            .unwrap_or(0)
    }

    /// Number of rows that fit in the region.
    fn rows(&self) -> i64 {
        self.height_um
            .saturating_add(self.gap_um)
            .checked_div(self.diamond_um.saturating_add(self.gap_um))
            .unwrap_or(0)
    }

    /// Maximum number of pictograms the region holds.
    #[must_use]
    pub fn capacity(&self) -> usize {
        if !self.is_well_formed() {
            return 0;
        }
        usize::try_from(self.columns().saturating_mul(self.rows())).unwrap_or(0)
    }

    fn is_well_formed(&self) -> bool {
        self.width_um > 0 && self.height_um > 0 && self.diamond_um > 0 && self.gap_um >= 0
    }

    /// Lays out `pictograms` (sorted and deduplicated first).
    ///
    /// An empty list yields no placement.
    ///
    /// # Errors
    ///
    /// Returns [`GhsDiagnostic::InvalidGrid`] for non-positive dimensions or a negative gap,
    /// and [`GhsDiagnostic::GridOverflow`] when the region cannot hold every pictogram.
    pub fn layout(&self, pictograms: &[GhsPictogram]) -> Result<Vec<GhsPlacement>, GhsDiagnostic> {
        if !self.is_well_formed() {
            return Err(GhsDiagnostic::InvalidGrid {
                reason: "width, height and diamond size must be positive and the gap non-negative"
                    .to_owned(),
            });
        }
        let mut active = pictograms.to_vec();
        active.sort_unstable();
        active.dedup();
        if active.len() > self.capacity() {
            return Err(GhsDiagnostic::GridOverflow {
                pictograms: active.len(),
                capacity: self.capacity(),
            });
        }
        let Some(columns) = usize::try_from(self.columns()).ok().filter(|c| *c > 0) else {
            return Ok(Vec::new());
        };
        let pitch = self.diamond_um.saturating_add(self.gap_um);
        // Distance from the first box to box `n` of a row or column.
        let offset = |n: usize| i64::try_from(n).unwrap_or(i64::MAX).saturating_mul(pitch);
        // Extent of `n` boxes and the `n - 1` gaps between them.
        let span = |n: usize| offset(n).saturating_sub(self.gap_um).max(0);
        let row_count = active.len().div_ceil(columns);
        let top = self
            .y_um
            .saturating_add(self.height_um.saturating_sub(span(row_count)) / 2);
        let mut placements = Vec::with_capacity(active.len());
        for (row_index, row) in active.chunks(columns).enumerate() {
            let left = self
                .x_um
                .saturating_add(self.width_um.saturating_sub(span(row.len())) / 2);
            let y_um = top.saturating_add(offset(row_index));
            for (col_index, pictogram) in row.iter().enumerate() {
                let x_um = left.saturating_add(offset(col_index));
                placements.push(GhsPlacement {
                    pictogram: *pictogram,
                    x_um,
                    y_um,
                    size_um: self.diamond_um,
                });
            }
        }
        Ok(placements)
    }

    /// Builds the layers of `pictograms` laid out in this grid.
    ///
    /// # Errors
    ///
    /// Same as [`GhsPictogramGrid::layout`].
    pub fn layers(&self, pictograms: &[GhsPictogram]) -> Result<Vec<Layer>, GhsDiagnostic> {
        Ok(self
            .layout(pictograms)?
            .iter()
            .flat_map(GhsPlacement::layers)
            .collect())
    }

    /// Replaces every `ghs_` layer of `doc` with the layers of `pictograms`.
    ///
    /// The document is upgraded to `ir_version` `"1.1"`.
    /// The new layers take the position of the first replaced layer, or go last when the
    /// document had none.
    ///
    /// # Errors
    ///
    /// Same as [`GhsPictogramGrid::layout`]; `doc` is left unchanged on error.
    pub fn materialize(
        &self,
        doc: &mut LabelDocument,
        pictograms: &[GhsPictogram],
    ) -> Result<Vec<GhsPlacement>, GhsDiagnostic> {
        let placements = self.layout(pictograms)?;
        let insert_at = doc
            .layers
            .iter()
            .position(is_ghs_layer)
            .unwrap_or(doc.layers.len());
        doc.layers.retain(|layer| !is_ghs_layer(layer));
        let new_layers = placements.iter().flat_map(GhsPlacement::layers);
        doc.layers.splice(insert_at..insert_at, new_layers);
        doc.ir_version = IrVersion::V1_1;
        Ok(placements)
    }
}

/// Whether `layer` was produced by (or is reserved for) the pictogram grid.
fn is_ghs_layer(layer: &Layer) -> bool {
    layer.layer_id().starts_with(GHS_LAYER_PREFIX)
}
