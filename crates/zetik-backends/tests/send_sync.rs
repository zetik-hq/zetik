//! Compile-time `Send + Sync` verification for all public types in `zetik-backends` (`M-TYPES-SEND`).

// Rust guideline compliant 2026-10-09

use zetik_backends::pdfa::{PageBoxUm, TextStyle};
use zetik_backends::{BackendError, BackendTarget, PrintJobConfig, SheetLayout};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<PageBoxUm>();
    assert_send_sync::<TextStyle>();
    assert_send_sync::<BackendError>();
    assert_send_sync::<BackendTarget>();
    assert_send_sync::<PrintJobConfig>();
    assert_send_sync::<SheetLayout>();
}
