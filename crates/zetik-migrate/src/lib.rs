//! Reverse ZPL/TSPL decompiler and pixel-level optical equivalence comparator.
//!
//! The crate turns legacy printer streams into Zetik IR in three pure stages, each usable
//! on its own:
//!
//! 1. [`parse_zpl`] splits bytes into positioned [`LegacyCommand`]s and tags each with its
//!    [`SupportLevel`].
//! 2. [`interpret`] draws the commands into a reference raster and lists the drawn
//!    elements with their kind and bounding box.
//! 3. [`decompile`] maps the same commands to a native [`zetik_ir::LabelDocument`] and an
//!    [`ImportReport`].
//! 4. [`compare`] judges two rasters and their element lists layer by layer and returns an
//!    [`EquivalenceVerdict`].
//!
//! [`import`] chains the stages for one stream and puts the verdict in the report.
//!
//! A command outside the support matrix is not fatal unless strict mode is on
//! ([`ImportOptions::with_strict`]): it is skipped, listed in the report, and marks the
//! label incomplete. The crate performs no I/O and builds for
//! `wasm32-unknown-unknown`.

// Rust guideline compliant 2026-10-09

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod comparator;
mod decompiler;
mod error;
mod field;
mod import;
mod interpreter;
mod parser;

#[doc(inline)]
pub use comparator::{
    Equivalence, EquivalenceVerdict, LabelSide, LayerResult, LayerRule, Tolerances, compare,
};
#[doc(inline)]
pub use decompiler::{Import, ImportOptions, ImportReport, NativeElement, decompile};
#[doc(inline)]
pub use error::MigrateError;
#[doc(inline)]
pub use field::{ElementKind, SkipReason, SkippedCommand};
#[doc(inline)]
pub use import::{IrRender, import, render_ir};
#[doc(inline)]
pub use interpreter::{BarcodeDetail, DrawnElement, ReferenceRender, interpret};
#[doc(inline)]
pub use parser::{LegacyCommand, LegacyStream, SupportLevel, parse_zpl, support_level};
