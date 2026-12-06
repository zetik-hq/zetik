//! Deterministic integer-micrometer label intermediate representation for Zetik.

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

// Rust guideline compliant 2026-10-09

mod canvas;
mod diff;
mod document;
mod error;
mod fragment;
mod id;
mod layer;
mod rfid;
mod validate;
mod variable;

#[doc(inline)]
pub use canvas::{Canvas, MediaType, Orientation};
#[doc(inline)]
pub use diff::{DiffEntry, DiffKind, DiffSection, DocumentDiff, structural_diff};
#[doc(inline)]
pub use document::LabelDocument;
#[doc(inline)]
pub use error::IrError;
#[doc(inline)]
pub use fragment::{FragmentDocument, FragmentInclusion, FragmentResolver, MAX_FRAGMENT_DEPTH};
#[doc(inline)]
pub use id::{CommitId, DocumentId, FragmentRef, IR_VERSION_V1_0, IrVersion};
#[doc(inline)]
pub use layer::{
    AllergenEmphasis, Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology,
    DitherMode, DynamicTableLayer, Gs1Element, IncoFormatterConfig, Layer, LineLayer,
    MonochromeGraphicLayer, RichTextLayer, ShapeBoxLayer, TableColumn, TextAlign,
};
#[doc(inline)]
pub use rfid::{RfidConfig, RfidScheme};
#[doc(inline)]
pub use validate::{
    INCO_SMALL_PACKAGE_MAX_AREA_UM2, INCO_SMALL_PACKAGE_MIN_FONT_UM, INCO_STANDARD_MIN_FONT_UM,
    ValidationCode, ValidationDiagnostic, ValidationProfile, ValidationReport, ValidationSeverity,
};
#[doc(inline)]
pub use variable::VariableSpec;
