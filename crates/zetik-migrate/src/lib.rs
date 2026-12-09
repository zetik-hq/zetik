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
//!
//! A command outside the support matrix is never fatal: it is skipped, listed in the
//! report, and marks the label incomplete. An element the document model cannot express
//! becomes a raster layer of its own, listed in the report as a raster fallback. The
//! matrix itself is [`support_matrix`], published as `docs/migrate/support-matrix.md`. The crate performs no I/O and builds for
//! `wasm32-unknown-unknown`.

// Rust guideline compliant 2026-10-09

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod decompiler;
mod error;
mod field;
mod interpreter;
mod parser;

#[doc(inline)]
pub use decompiler::{
    EmbeddedImage, Import, ImportOptions, ImportReport, ImportedVariable, NativeElement,
    RasterFallback, VariableKind, decompile,
};
#[doc(inline)]
pub use error::MigrateError;
#[doc(inline)]
pub use field::{ElementKind, LegacyCounter, SkipReason, SkippedCommand};
#[doc(inline)]
pub use interpreter::{BarcodeDetail, DrawnElement, ReferenceRender, interpret};
#[doc(inline)]
pub use parser::{
    LegacyCommand, LegacyStream, SUPPORT_MATRIX_VERSION, SupportEntry, SupportLevel, parse_zpl,
    support_level, support_matrix, support_matrix_markdown,
};
