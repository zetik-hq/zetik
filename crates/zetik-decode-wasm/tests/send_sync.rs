//! Compile-time `Send + Sync` verification for the public types (`M-TYPES-SEND`).

// Rust guideline compliant 2026-10-09

use zetik_decode_wasm::{DecodeError, DecodedSymbol, SymbolBounds, Symbology};

const fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn public_types_are_send_and_sync() {
    assert_send_sync::<DecodeError>();
    assert_send_sync::<DecodedSymbol>();
    assert_send_sync::<SymbolBounds>();
    assert_send_sync::<Symbology>();
}
