//! Compile-time `Send + Sync` verification for all native public types in `zetik-wasm` (`M-TYPES-SEND`).

// Rust guideline compliant 2026-10-09

use zetik_wasm::{
    AuditLabelOptions, AuditStringOptions, BarcodeAuditEntry, CompileOptions, IsoOpticalGrade,
    LabelAuditReport, PreviewFrame, PreviewOptions, WasmError,
};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_native_types_are_send_and_sync() {
    assert_send_sync::<AuditLabelOptions>();
    assert_send_sync::<AuditStringOptions>();
    assert_send_sync::<BarcodeAuditEntry>();
    assert_send_sync::<CompileOptions>();
    assert_send_sync::<IsoOpticalGrade>();
    assert_send_sync::<LabelAuditReport>();
    assert_send_sync::<PreviewFrame>();
    assert_send_sync::<PreviewOptions>();
    assert_send_sync::<WasmError>();
}
