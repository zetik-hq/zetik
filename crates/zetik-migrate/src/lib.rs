//! Reverse ZPL/TSPL decompiler and pixel-level optical equivalence comparator.
//!
//! The crate turns legacy printer streams into Zetik IR in three pure stages, each usable
//! on its own:
//!
//! 1. [`parse_zpl`] or [`parse_tspl`] splits bytes into positioned [`LegacyCommand`]s and
//!    tags each with its [`SupportLevel`]. [`detect_language`] tells which parser a stream
//!    of unknown origin needs.
//! 2. [`interpret`] draws the commands into a reference raster and lists the drawn
//!    elements with their kind and bounding box.
//! 3. [`decompile`] maps the same commands to a native [`zetik_ir::LabelDocument`] and an
//!    [`ImportReport`].
//! 4. [`compare`] judges two rasters and their element lists layer by layer and returns an
//!    [`EquivalenceVerdict`].
//!
//! [`import`] chains the stages for one stream and puts the verdict in the report.
//! [`import_batch`] takes many streams: [`group_by_structure`] groups the ones that share
//! a label structure, and each group becomes one template whose changing fields are
//! variables.
//!
//! A command outside the support matrix is not fatal unless strict mode is on
//! ([`ImportOptions::with_strict`]): it is skipped, listed in the report, and marks the
//! label incomplete. An element the document model cannot express becomes a raster layer
//! of its own, listed in the report as a raster fallback. The matrix itself is
//! [`support_matrix`], published as `docs/migrate/support-matrix.md`. The crate performs
//! no I/O and builds for
//! `wasm32-unknown-unknown`.

// Rust guideline compliant 2026-10-09

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod bmp;
mod certificate;
mod comparator;
mod decompiler;
mod error;
mod field;
mod grouping;
mod import;
mod interpreter;
mod language;
mod parser;
mod split;
mod tspl;

#[doc(inline)]
pub use certificate::{
    ATTESTATION, Certificate, CertificateAnnexEntry, CertificateCapture, CertificateOutcome,
    CertificateScope, CertificateSink, CertificateStructure, CertificateTotals, ENGINE_VERSION,
    TEXT_RULE, build_certificate,
};
#[doc(inline)]
pub use comparator::{
    Equivalence, EquivalenceVerdict, LabelSide, LayerResult, LayerRule, Tolerances, compare,
};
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
pub use grouping::{
    BatchImport, FieldReport, FieldRole, GroupField, GroupImport, GroupReport, StreamFailure,
    StreamReport, StructureGroup, group_by_structure, import_batch,
};
#[doc(inline)]
pub use import::{IrRender, import, render_ir};
#[doc(inline)]
pub use interpreter::{BarcodeDetail, DrawnElement, ReferenceRender, interpret};
#[doc(inline)]
pub use language::{LegacyLanguage, detect_language, parse_legacy};
#[doc(inline)]
pub use parser::{
    LegacyCommand, LegacyStream, SUPPORT_MATRIX_VERSION, SupportEntry, SupportLevel, parse_zpl,
    support_level, support_matrix, support_matrix_markdown,
};
#[doc(inline)]
pub use split::{LabelStreams, split_labels};
#[doc(inline)]
pub use tspl::{parse_tspl, tspl_support_level};
