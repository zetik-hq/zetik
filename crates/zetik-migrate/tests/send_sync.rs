//! Compile-time `Send + Sync` verification for all public types in `zetik-migrate` (`M-TYPES-SEND`).

// Rust guideline compliant 2026-10-09

use zetik_migrate::{
    BarcodeDetail, BatchImport, Certificate, CertificateAnnexEntry, CertificateCapture,
    CertificateOutcome, CertificateScope, CertificateSink, CertificateStructure, CertificateTotals,
    DrawnElement, ElementKind, EmbeddedImage, Equivalence, EquivalenceVerdict, FieldReport,
    FieldRole, GroupField, GroupImport, GroupReport, Import, ImportOptions, ImportReport,
    ImportedVariable, IrRender, LabelSide, LabelStreams, LayerResult, LayerRule, LegacyCommand,
    LegacyCounter, LegacyLanguage, LegacyStream, MigrateError, NativeElement, RasterFallback,
    ReferenceRender, SkipReason, SkippedCommand, StreamFailure, StreamReport, StructureGroup,
    SupportEntry, SupportLevel, Tolerances, VariableKind,
};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<BarcodeDetail>();
    assert_send_sync::<BatchImport>();
    assert_send_sync::<Certificate>();
    assert_send_sync::<CertificateAnnexEntry>();
    assert_send_sync::<CertificateCapture>();
    assert_send_sync::<CertificateOutcome>();
    assert_send_sync::<CertificateScope>();
    assert_send_sync::<CertificateSink>();
    assert_send_sync::<CertificateStructure>();
    assert_send_sync::<CertificateTotals>();
    assert_send_sync::<FieldReport>();
    assert_send_sync::<FieldRole>();
    assert_send_sync::<GroupField>();
    assert_send_sync::<GroupImport>();
    assert_send_sync::<GroupReport>();
    assert_send_sync::<StreamFailure>();
    assert_send_sync::<StreamReport>();
    assert_send_sync::<StructureGroup>();
    assert_send_sync::<DrawnElement>();
    assert_send_sync::<ElementKind>();
    assert_send_sync::<EmbeddedImage>();
    assert_send_sync::<ImportedVariable>();
    assert_send_sync::<LegacyCounter>();
    assert_send_sync::<RasterFallback>();
    assert_send_sync::<SupportEntry>();
    assert_send_sync::<VariableKind>();
    assert_send_sync::<Equivalence>();
    assert_send_sync::<EquivalenceVerdict>();
    assert_send_sync::<Import>();
    assert_send_sync::<IrRender>();
    assert_send_sync::<LabelSide<'_>>();
    assert_send_sync::<LabelStreams<'_>>();
    assert_send_sync::<LayerResult>();
    assert_send_sync::<LayerRule>();
    assert_send_sync::<Tolerances>();
    assert_send_sync::<ImportOptions>();
    assert_send_sync::<ImportReport>();
    assert_send_sync::<LegacyCommand>();
    assert_send_sync::<LegacyLanguage>();
    assert_send_sync::<LegacyStream>();
    assert_send_sync::<MigrateError>();
    assert_send_sync::<NativeElement>();
    assert_send_sync::<ReferenceRender>();
    assert_send_sync::<SkipReason>();
    assert_send_sync::<SkippedCommand>();
    assert_send_sync::<SupportLevel>();
}
