//! Compile-time `Send + Sync` verification for all native public types in `zetik-wasm` (`M-TYPES-SEND`).

// Rust guideline compliant 2026-10-09

use zetik_wasm::{
    AuditLabelOptions, AuditStringOptions, BarcodeAuditEntry, CompileOptions, DemoApprovalPayload,
    DemoApprovalRequest, DemoApprovalSeal, DemoApprovalVerification, DemoApprovalVerifyRequest,
    DemoSignatureMeaning, IsoOpticalGrade, LabelAuditReport, MigrateStreamOptions, MigrationFrame,
    MigrationReport, PreviewFrame, PreviewOptions, WasmError,
};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_native_types_are_send_and_sync() {
    assert_send_sync::<AuditLabelOptions>();
    assert_send_sync::<AuditStringOptions>();
    assert_send_sync::<BarcodeAuditEntry>();
    assert_send_sync::<CompileOptions>();
    assert_send_sync::<DemoApprovalPayload>();
    assert_send_sync::<DemoApprovalRequest>();
    assert_send_sync::<DemoApprovalSeal>();
    assert_send_sync::<DemoApprovalVerification>();
    assert_send_sync::<DemoApprovalVerifyRequest>();
    assert_send_sync::<DemoSignatureMeaning>();
    assert_send_sync::<IsoOpticalGrade>();
    assert_send_sync::<LabelAuditReport>();
    assert_send_sync::<MigrateStreamOptions>();
    assert_send_sync::<MigrationFrame>();
    assert_send_sync::<MigrationReport>();
    assert_send_sync::<PreviewFrame>();
    assert_send_sync::<PreviewOptions>();
    assert_send_sync::<WasmError>();
}
