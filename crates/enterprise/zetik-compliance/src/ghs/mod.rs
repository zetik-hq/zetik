//! GHS / CLP regulatory chemistry: pictogram precedence, localized phrases, UFI and
//! pictogram size checks, and a compacting pictogram grid.

// Rust guideline compliant 2026-12-10

mod diagnostic;
mod engine;
mod grid;
mod hazard;
mod phrases;
mod pictogram;
mod sds;
mod ufi;

/// Layer identifier prefix reserved for pictogram grid output.
pub(crate) const GHS_LAYER_PREFIX: &str = "ghs_";

pub use diagnostic::GhsDiagnostic;
pub use engine::{
    GhsClassification, GhsEngine, MaterializedGhsLabel, ResolvedPhrase, minimum_pictogram_side_um,
};
pub use grid::{GhsPictogramGrid, GhsPlacement};
pub use hazard::SignalWord;
pub use pictogram::GhsPictogram;
pub use sds::{ClassifiedHazard, MAX_CONTAINER_VOLUME_ML, SdsInput};
pub use ufi::{UfiDefect, ufi_check_character, validate_ufi};
