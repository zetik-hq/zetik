//! Integration tests for `zetik-license`, built as one binary so the slow Cold Root
//! fixtures are signed once.

// Rust guideline compliant 2026-12-11

#![expect(
    clippy::expect_used,
    reason = "integration tests unwrap fixtures and expected results with expect"
)]

mod clock_guard;
mod delegation_chain;
mod entitlement_provider;
mod fountain;
mod grace_state_machine;
mod hardware_fingerprint;
mod send_sync;
mod support;
mod zlic_format;
