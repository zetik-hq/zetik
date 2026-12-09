//! Compile-time `Send + Sync` verification for all public types in `zetik-migrate` (`M-TYPES-SEND`).

// Rust guideline compliant 2026-10-09

use zetik_migrate::{
    BarcodeDetail, DrawnElement, ElementKind, Import, ImportOptions, ImportReport, LegacyCommand,
    LegacyLanguage, LegacyStream, MigrateError, NativeElement, ReferenceRender, SkipReason,
    SkippedCommand, SupportLevel,
};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<BarcodeDetail>();
    assert_send_sync::<DrawnElement>();
    assert_send_sync::<ElementKind>();
    assert_send_sync::<Import>();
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
