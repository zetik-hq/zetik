//! Deterministic integer-micrometer label intermediate representation for Zetik.
//!
//! `zetik-ir` defines the canonical `LabelDocument` v1.0 schema, version-pinned
//! Master Fragment resolution, exhaustive geometric and EU INCO regulatory
//! validation, and deterministic structural diffing.
//!
//! # Architectural Invariants
//!
//! - **Integer micrometers (`i64`)**: All coordinates, dimensions, quiet zones,
//!   and font heights use exact signed integer micrometers (`µm`) with zero
//!   floating-point arithmetic (`#![deny(clippy::float_arithmetic)]`).
//! - **Canonical serialization**: Associative maps use [`std::collections::BTreeMap`]
//!   so JSON serialization is strictly key-sorted and byte-for-byte deterministic
//!   across native and `wasm32` targets.
//! - **Cryptographic identity**: Document and fragment [`CommitId`] values are
//!   computed as `SHA-512` digests over canonical UTF-8 JSON via `zetik-crypto`.
//!
//! # Examples
//!
//! ```
//! use zetik_ir::{LabelDocument, ValidationProfile};
//!
//! let raw = r#"{
//!     "ir_version": "1.0",
//!     "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
//!     "canvas": {
//!         "width_um": 100000,
//!         "height_um": 150000,
//!         "corner_radius_um": 2000,
//!         "gap_um": 3000,
//!         "media_type": "thermal_transfer",
//!         "orientation": 0
//!     },
//!     "layers": []
//! }"#;
//!
//! let doc = LabelDocument::from_json(raw).expect("valid LabelDocument v1.0");
//! let commit_id = doc.commit_id().expect("canonical SHA-512 commit_id");
//! assert_eq!(commit_id.as_bytes().len(), 64);
//! assert!(doc.validate(ValidationProfile::Standard).is_valid());
//! ```

// Rust guideline compliant 2026-10-09

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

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
pub use id::{CommitId, DocumentId, FragmentRef, IR_VERSION_V1_0, IR_VERSION_V1_1, IrVersion};
#[doc(inline)]
pub use layer::{
    AllergenEmphasis, Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology,
    DitherMode, DynamicTableLayer, Gs1Element, IncoFormatterConfig, InkChannel, Layer, LineLayer,
    MonochromeGraphicLayer, PointUm, PolygonLayer, RichTextLayer, ShapeBoxLayer, TableColumn,
    TextAlign,
};
#[doc(inline)]
pub use rfid::{MAX_RFID_FILTER_VALUE, RfidConfig, RfidScheme};
#[doc(inline)]
pub use validate::{
    INCO_SMALL_PACKAGE_MAX_AREA_UM2, INCO_SMALL_PACKAGE_MIN_FONT_UM, INCO_STANDARD_MIN_FONT_UM,
    ValidationCode, ValidationDiagnostic, ValidationProfile, ValidationReport, ValidationSeverity,
};
#[doc(inline)]
pub use variable::VariableSpec;
