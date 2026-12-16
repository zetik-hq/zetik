//! Contract fixture for per-target RFID capabilities shared with Studio.
//!
//! Studio mirrors `BackendTarget::encodes_rfid`, `supports_rfid_read_back`, and
//! `supports_rfid_lock` in `apps/studio/src/lib/rfid-target-warnings.ts`. Both sides
//! compare against `tests/fixtures/rfid_capabilities.json`, so a change on one side
//! without the other fails the gate. After an intended capability change, regenerate
//! the fixture with `ZETIK_BLESS_FIXTURES=1 cargo test -p zetik-backends --test
//! rfid_capabilities_contract`, then update the Studio table to match.

// Rust guideline compliant 2026-10-09

use std::path::PathBuf;

use serde_json::{Map, Value, json};
use zetik_backends::BackendTarget;

/// Environment variable that rewrites the fixture instead of comparing against it.
const BLESS_ENV: &str = "ZETIK_BLESS_FIXTURES";

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rfid_capabilities.json")
}

fn capabilities_from_backend() -> Value {
    let mut targets = Map::new();
    for target in BackendTarget::ALL {
        targets.insert(
            target.as_str().to_owned(),
            json!({
                "encodes_rfid": target.encodes_rfid(),
                "supports_rfid_read_back": target.supports_rfid_read_back(),
                "supports_rfid_lock": target.supports_rfid_lock(),
            }),
        );
    }
    json!({
        "_generated_by": "crates/zetik-backends/tests/rfid_capabilities_contract.rs",
        "targets": Value::Object(targets),
    })
}

#[test]
fn rfid_capabilities_match_shared_studio_fixture() {
    let expected = capabilities_from_backend();
    let path = fixture_path();

    if std::env::var_os(BLESS_ENV).is_some() {
        let mut text = serde_json::to_string_pretty(&expected).expect("serialize fixture");
        text.push('\n');
        std::fs::write(&path, text).expect("write fixture");
        return;
    }

    let raw = std::fs::read_to_string(&path).expect("read rfid_capabilities.json fixture");
    let on_disk: Value = serde_json::from_str(&raw).expect("parse rfid_capabilities.json fixture");
    assert_eq!(
        on_disk, expected,
        "RFID capability fixture drifted from BackendTarget; rerun with {BLESS_ENV}=1 and update \
         RFID_CAPABILITIES in apps/studio/src/lib/rfid-target-warnings.ts"
    );
}

#[test]
fn every_backend_target_round_trips_through_its_identifier() {
    for target in BackendTarget::ALL {
        let parsed: BackendTarget = target.as_str().parse().expect("parse target identifier");
        assert_eq!(parsed, target);
    }
}
