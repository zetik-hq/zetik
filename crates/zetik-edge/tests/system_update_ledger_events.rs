//! Zetik OS A/B update outcomes land in `print_ledger` under their canonical event types.

use std::collections::BTreeMap;
use std::sync::Arc;

use tempfile::tempdir;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    CborValue, EdgeStore, EdgeStoreConfig, LedgerEventInput, SYSTEM_UPDATE_BLESSED_EVENT_TYPE,
    SYSTEM_UPDATE_ROLLBACK_EVENT_TYPE, SystemClock,
};

#[test]
fn system_update_event_types_match_the_epic_3_4_ledger_contract() {
    // Spec #155, user story 8: the ledger names are part of the audit contract.
    assert_eq!(SYSTEM_UPDATE_BLESSED_EVENT_TYPE, "SYSTEM_UPDATE_BLESSED");
    assert_eq!(SYSTEM_UPDATE_ROLLBACK_EVENT_TYPE, "SYSTEM_UPDATE_ROLLBACK");
}

#[test]
fn blessed_and_rollback_events_append_to_a_verifiable_chain() {
    let dir = tempdir().expect("tempdir");
    let key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        Arc::new(SystemClock),
    )
    .expect("open store");

    for (event_id, event_type, slot) in [
        ("evt-blessed", SYSTEM_UPDATE_BLESSED_EVENT_TYPE, "b"),
        ("evt-rollback", SYSTEM_UPDATE_ROLLBACK_EVENT_TYPE, "a"),
    ] {
        let mut payload = BTreeMap::new();
        payload.insert("slot".to_owned(), CborValue::Text(slot.to_owned()));
        store
            .append_ledger_event(LedgerEventInput {
                event_id: event_id.to_owned(),
                event_type: event_type.to_owned(),
                job_id: None,
                actor_id: "system:zetik-boot-assess".to_owned(),
                payload,
            })
            .expect("append event");
    }

    let entries = store.read_ledger_entries(1, 10).expect("read ledger");
    let types: Vec<&str> = entries.iter().map(|e| e.event_type.as_str()).collect();
    assert_eq!(types, ["SYSTEM_UPDATE_BLESSED", "SYSTEM_UPDATE_ROLLBACK"]);

    let report = store.verify_ledger(None).expect("verify ledger chain");
    assert_eq!(report.total_entries, 2);
}
