//! Integration tests for SQLite migration 021, neutral ERP ports, store CRUD, and ledger events (EPIC 4.2).

// Rust guideline compliant 2026-12-14

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and end-to-end assertions"
)]

use std::collections::BTreeMap;
use std::path::Path;
use std::str::FromStr as _;
use std::sync::Arc;

use rusqlite::Connection;
use tempfile::TempDir;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    CborValue, CommunityEntitlementProvider, CreatePrinterPoolInput, DisabledErpBridgePort,
    ERP_CALLBACK_FAILED_EVENT_TYPE, ERP_CALLBACK_SENT_EVENT_TYPE, ERP_JOB_RECEIVED_EVENT_TYPE,
    EdgeCapability, EdgeError, EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig,
    EntitlementProvider, ErpBridgePort, ErpBridgeStatus, ErpConnectorHealth, ErpConnectorKind,
    ErpConnectorProfileInput, ErpConnectorProfileRecord, ErpConnectorStatus, ErpDedupRecord,
    ErpDedupReservation, ErpFieldMappingInput, ErpFieldMappingRecord, ErpFieldMappingRule,
    ErpSubscriptionRenewalStatus, ErpSubscriptionStateInput, ErpSubscriptionStateRecord,
    ErpTransportMode, IdempotencyReservation, LedgerEventInput, MAX_ERP_DEDUP_KEY_LEN,
    MAX_ERP_OPTIONS_JSON_BYTES, MIGRATIONS, ManualClock, ReservePrintJobInput,
    check_pg17_ddl_parity, expected_schema_tables, require_capability,
};

const T0_MS: i64 = 1_760_000_000_000;
const ERP_TABLES: [&str; 4] = [
    "erp_connector_profiles",
    "erp_field_mappings",
    "erp_subscription_state",
    "erp_idempotency_dedup",
];

const fn assert_send_sync<T: Send + Sync>() {}

fn signing_key() -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x42_u8; 64])
        .expect("seeded signing key")
}

fn open_store(path: &Path) -> EdgeStore {
    let clock = Arc::new(ManualClock::new(T0_MS));
    EdgeStore::open(&EdgeStoreConfig::new(path), signing_key(), clock).expect("open store")
}

fn create_pool(store: &EdgeStore) -> String {
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-erp".to_owned()),
            site_id: "site-1".to_owned(),
            name: "erp-shipping-pool".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool")
        .id
}

#[test]
fn erp_public_types_are_send_and_sync() {
    assert_send_sync::<ErpConnectorKind>();
    assert_send_sync::<ErpTransportMode>();
    assert_send_sync::<ErpSubscriptionRenewalStatus>();
    assert_send_sync::<ErpConnectorHealth>();
    assert_send_sync::<ErpConnectorProfileInput>();
    assert_send_sync::<ErpConnectorProfileRecord>();
    assert_send_sync::<ErpFieldMappingRule>();
    assert_send_sync::<ErpFieldMappingInput>();
    assert_send_sync::<ErpFieldMappingRecord>();
    assert_send_sync::<ErpSubscriptionStateInput>();
    assert_send_sync::<ErpSubscriptionStateRecord>();
    assert_send_sync::<ErpDedupRecord>();
    assert_send_sync::<ErpDedupReservation>();
    assert_send_sync::<ErpConnectorStatus>();
    assert_send_sync::<ErpBridgeStatus>();
    assert_send_sync::<DisabledErpBridgePort>();
    assert_send_sync::<Arc<dyn ErpBridgePort>>();
}

#[test]
fn erp_ledger_event_constants_match_canonical_names() {
    assert_eq!(ERP_JOB_RECEIVED_EVENT_TYPE, "ERP_JOB_RECEIVED");
    assert_eq!(ERP_CALLBACK_SENT_EVENT_TYPE, "ERP_CALLBACK_SENT");
    assert_eq!(ERP_CALLBACK_FAILED_EVENT_TYPE, "ERP_CALLBACK_FAILED");
}

#[test]
fn community_entitlement_refuses_enterprise_erp_with_403_naming_enterprise() {
    let community = CommunityEntitlementProvider;
    assert!(!community.is_enabled(EdgeCapability::EnterpriseErp));
    assert_eq!(
        EdgeCapability::EnterpriseErp.required_edition(),
        "Enterprise"
    );

    let err = require_capability(&community, EdgeCapability::EnterpriseErp, "ERP connectors")
        .expect_err("Community must refuse EnterpriseErp");
    match err {
        EdgeError::Forbidden(msg) => {
            assert!(
                msg.contains("Enterprise"),
                "refusal message must name Enterprise edition: {msg}"
            );
            assert!(
                msg.contains("community"),
                "refusal message must name active community edition: {msg}"
            );
        }
        other => panic!("expected EdgeError::Forbidden, got {other:?}"),
    }
}

#[test]
fn erp_enums_round_trip_database_codes() {
    for (kind, wire) in [
        (ErpConnectorKind::SapIdoc, "SAP_IDOC"),
        (ErpConnectorKind::SapBcXom, "SAP_BC_XOM"),
        (ErpConnectorKind::DynamicsBc, "DYNAMICS_BC"),
        (ErpConnectorKind::DynamicsFscm, "DYNAMICS_FSCM"),
        (ErpConnectorKind::SageX3, "SAGE_X3"),
    ] {
        assert_eq!(kind.as_str(), wire);
        assert_eq!(kind.to_string(), wire);
        assert_eq!(ErpConnectorKind::from_str(wire).expect("parse kind"), kind);
    }
    assert!(ErpConnectorKind::from_str("ORACLE_EBS").is_err());

    for (mode, wire) in [
        (ErpTransportMode::IdocXmlHttp, "IDOC_XML_HTTP"),
        (ErpTransportMode::BcXomCli, "BC_XOM_CLI"),
        (ErpTransportMode::OdataV4, "ODATA_V4"),
        (ErpTransportMode::ClassicSoap, "CLASSIC_SOAP"),
        (ErpTransportMode::SyracuseRest, "SYRACUSE_REST"),
        (ErpTransportMode::XtremGraphql, "XTREM_GRAPHQL"),
    ] {
        assert_eq!(mode.as_str(), wire);
        assert_eq!(mode.to_string(), wire);
        assert_eq!(ErpTransportMode::from_str(wire).expect("parse mode"), mode);
    }
    assert!(ErpTransportMode::from_str("RFC_C_SDK").is_err());

    for (status, wire) in [
        (ErpSubscriptionRenewalStatus::Active, "ACTIVE"),
        (ErpSubscriptionRenewalStatus::Renewing, "RENEWING"),
        (ErpSubscriptionRenewalStatus::Failed, "FAILED"),
        (ErpSubscriptionRenewalStatus::Expired, "EXPIRED"),
    ] {
        assert_eq!(status.as_str(), wire);
        assert_eq!(
            ErpSubscriptionRenewalStatus::from_str(wire).expect("parse status"),
            status
        );
    }
    assert_eq!(ErpConnectorHealth::Connected.as_str(), "CONNECTED");
    assert_eq!(ErpConnectorHealth::Degraded.as_str(), "DEGRADED");
    assert_eq!(ErpConnectorHealth::Disconnected.as_str(), "DISCONNECTED");
    assert_eq!(ErpConnectorHealth::Disabled.as_str(), "DISABLED");
}

#[derive(Debug)]
struct StubErpBridge;

impl ErpBridgePort for StubErpBridge {
    fn status(&self) -> ErpBridgeStatus {
        ErpBridgeStatus {
            enabled: true,
            connectors: vec![ErpConnectorStatus {
                profile_id: "erp_sap_1".to_owned(),
                name: "sap-prod".to_owned(),
                connector_kind: ErpConnectorKind::SapIdoc,
                transport_mode: ErpTransportMode::IdocXmlHttp,
                health: ErpConnectorHealth::Connected,
                last_event_at: Some("2026-12-14T08:00:00Z".to_owned()),
                error_count: 0,
                last_error: None,
            }],
        }
    }
}

#[test]
fn disabled_erp_bridge_port_is_the_edge_server_default() {
    let dir = TempDir::new().expect("tempdir");
    let store = open_store(&dir.path().join("edge.db"));
    let clock = Arc::new(ManualClock::new(T0_MS));
    let server = EdgeServer::new(store, clock.clone(), EdgeServerConfig::default())
        .expect("build default edge server");
    let status = server.erp_bridge().status();
    assert!(!status.enabled);
    assert_eq!(status.connectors, Vec::new());

    let store2 = open_store(&dir.path().join("edge2.db"));
    let config = EdgeServerConfig {
        erp_bridge: Arc::new(StubErpBridge),
        ..EdgeServerConfig::default()
    };
    let enterprise_server =
        EdgeServer::new(store2, clock, config).expect("build enterprise edge server");
    let ent_status = enterprise_server.erp_bridge().status();
    assert!(ent_status.enabled);
    assert_eq!(ent_status.connectors.len(), 1);
    assert_eq!(ent_status.connectors[0].name, "sap-prod");
}

#[test]
fn migration_021_passes_pg17_parity_and_lists_all_four_erp_tables() {
    check_pg17_ddl_parity().expect("PG17 DDL parity must hold");
    let v21 = MIGRATIONS
        .iter()
        .find(|m| m.version == 21)
        .expect("migration 021 must exist");
    assert_eq!(v21.name, "021_erp_bridge_schema");
    assert!(
        !v21.sql.contains("DROP TABLE print_jobs"),
        "migration 021 must not rebuild print_jobs"
    );
    for table in ERP_TABLES {
        assert!(
            expected_schema_tables().contains(&table),
            "{table} missing from expected_schema_tables"
        );
    }
}

fn create_sample_sap_profile(store: &EdgeStore) -> ErpConnectorProfileRecord {
    store
        .create_erp_connector_profile(ErpConnectorProfileInput {
            name: "sap-s4-plant-a".to_owned(),
            connector_kind: ErpConnectorKind::SapIdoc,
            transport_mode: ErpTransportMode::IdocXmlHttp,
            endpoint_url: "/api/v1/erp/sap/idoc".to_owned(),
            callback_url: Some("https://sap.plant.local:8443/sap/bc/idoc_xml".to_owned()),
            secret_env_ref: Some("SAP_PLANT_A_BASIC".to_owned()),
            options_json: r#"{"sndprn":"SAPPRD100","rcvprn":"ZETIK_EDGE"}"#.to_owned(),
            enabled: true,
        })
        .expect("create ERP profile")
}

#[test]
fn migration_021_persists_profiles_and_field_mappings() {
    let dir = TempDir::new().expect("tempdir");
    let store = open_store(&dir.path().join("fresh-profiles.db"));
    assert_eq!(
        store.schema_version().expect("schema version"),
        MIGRATIONS.last().expect("migration").version
    );

    let pool_id = create_pool(&store);
    let profile = create_sample_sap_profile(&store);
    assert!(profile.id.starts_with("erp_"));
    assert_eq!(
        store
            .get_erp_connector_profile_by_name("sap-s4-plant-a")
            .expect("get by name")
            .as_ref()
            .map(|p| p.id.as_str()),
        Some(profile.id.as_str())
    );

    // Duplicate profile name must conflict.
    let dup_err = store
        .create_erp_connector_profile(ErpConnectorProfileInput {
            name: "sap-s4-plant-a".to_owned(),
            connector_kind: ErpConnectorKind::SapIdoc,
            transport_mode: ErpTransportMode::IdocXmlHttp,
            endpoint_url: "/api/v1/erp/sap/idoc".to_owned(),
            callback_url: None,
            secret_env_ref: None,
            options_json: "{}".to_owned(),
            enabled: true,
        })
        .expect_err("duplicate name must fail");
    assert!(matches!(dup_err, EdgeError::Conflict(_)));

    // Field mapping upsert + list.
    let mapping = store
        .upsert_erp_field_mapping(ErpFieldMappingInput {
            profile_id: profile.id.clone(),
            document_type: "DELVRY07".to_owned(),
            template_commit_id: None,
            pool_id,
            rules: vec![ErpFieldMappingRule {
                source_path: "E1EDL37/EXIDV".to_owned(),
                target_variable: "sscc".to_owned(),
                default_value: None,
                required: true,
            }],
            enabled: true,
        })
        .expect("upsert field mapping");
    assert!(mapping.id.starts_with("efm_"));
    assert_eq!(
        store
            .list_erp_field_mappings(Some(&profile.id))
            .expect("list mappings")
            .len(),
        1
    );

    store
        .delete_erp_connector_profile(&profile.id)
        .expect("delete profile");
    assert_eq!(
        store
            .list_erp_field_mappings(Some(&profile.id))
            .expect("list mappings after cascade"),
        Vec::new()
    );
}

#[test]
fn migration_021_persists_subscriptions_dedup_and_cascades() {
    let dir = TempDir::new().expect("tempdir");
    let store = open_store(&dir.path().join("fresh-dedup.db"));
    let pool_id = create_pool(&store);
    let profile = create_sample_sap_profile(&store);

    // Business Central subscription state upsert + renewal update.
    let sub = store
        .upsert_erp_subscription_state(ErpSubscriptionStateInput {
            profile_id: profile.id.clone(),
            subscription_id: "sub-bc-001".to_owned(),
            resource: "api/v2.0/companies(123)/salesShipments".to_owned(),
            notification_url: "https://tunnel.zetik.local/api/v1/erp/d365/bc/webhook".to_owned(),
            client_state_ref: Some("BC_CLIENT_STATE".to_owned()),
            expiration_date_time: "2026-12-17T08:00:00Z".to_owned(),
            last_renewed_at: None,
            last_renewal_status: ErpSubscriptionRenewalStatus::Active,
            last_error: None,
        })
        .expect("upsert subscription");
    assert!(sub.id.starts_with("esb_"));
    let renewed = store
        .upsert_erp_subscription_state(ErpSubscriptionStateInput {
            profile_id: profile.id.clone(),
            subscription_id: "sub-bc-001".to_owned(),
            resource: "api/v2.0/companies(123)/salesShipments".to_owned(),
            notification_url: "https://tunnel.zetik.local/api/v1/erp/d365/bc/webhook".to_owned(),
            client_state_ref: Some("BC_CLIENT_STATE".to_owned()),
            expiration_date_time: "2026-12-20T08:00:00Z".to_owned(),
            last_renewed_at: Some("2026-12-17T07:00:00Z".to_owned()),
            last_renewal_status: ErpSubscriptionRenewalStatus::Active,
            last_error: None,
        })
        .expect("renew subscription");
    assert_eq!(renewed.id, sub.id);
    assert_eq!(renewed.expiration_date_time, "2026-12-20T08:00:00Z");

    // Atomic ERP idempotency dedup linked to an ERP print_jobs row.
    let IdempotencyReservation::Created(job) = store
        .reserve_print_job(ReservePrintJobInput {
            idempotency_key: "erp:SAPPRD100:0000000000123456".to_owned(),
            payload_hash: [0x22_u8; 32],
            template_commit_id: None,
            pool_id,
            quantity: 1,
            source: "ERP".to_owned(),
        })
        .expect("reserve ERP print job")
    else {
        panic!("expected new print job");
    };

    let first = store
        .reserve_erp_dedup(
            &profile.id,
            "SAPPRD100:0000000000123456",
            &job.id,
            Some("DELVRY07"),
        )
        .expect("first dedup");
    assert!(matches!(first, ErpDedupReservation::Inserted(ref rec) if rec.job_id == job.id));

    let second = store
        .reserve_erp_dedup(
            &profile.id,
            "SAPPRD100:0000000000123456",
            &job.id,
            Some("DELVRY07"),
        )
        .expect("second dedup");
    assert!(matches!(second, ErpDedupReservation::Duplicate(ref rec) if rec.job_id == job.id));

    // Delete cascades cleanly.
    store
        .delete_erp_connector_profile(&profile.id)
        .expect("delete profile");
    assert_eq!(
        store
            .list_erp_subscription_states(Some(&profile.id))
            .expect("list subs after cascade"),
        Vec::new()
    );
    assert!(
        store
            .get_erp_dedup(&profile.id, "SAPPRD100:0000000000123456")
            .expect("get dedup after cascade")
            .is_none()
    );
}

#[test]
fn erp_profile_and_dedup_validation_rejects_malformed_and_oversized_inputs() {
    let dir = TempDir::new().expect("tempdir");
    let store = open_store(&dir.path().join("validation.db"));

    let bad_url = store.create_erp_connector_profile(ErpConnectorProfileInput {
        name: "bad-url".to_owned(),
        connector_kind: ErpConnectorKind::SageX3,
        transport_mode: ErpTransportMode::ClassicSoap,
        endpoint_url: "ftp://syracuse.local".to_owned(),
        callback_url: None,
        secret_env_ref: None,
        options_json: "{}".to_owned(),
        enabled: true,
    });
    assert!(matches!(bad_url, Err(EdgeError::BadRequest(_))));

    let bad_secret_ref = store.create_erp_connector_profile(ErpConnectorProfileInput {
        name: "bad-ref".to_owned(),
        connector_kind: ErpConnectorKind::DynamicsBc,
        transport_mode: ErpTransportMode::OdataV4,
        endpoint_url: "https://api.businesscentral.dynamics.com".to_owned(),
        callback_url: None,
        secret_env_ref: Some("not a valid/ref!".to_owned()),
        options_json: "{}".to_owned(),
        enabled: true,
    });
    assert!(matches!(bad_secret_ref, Err(EdgeError::BadRequest(_))));

    let oversized_options = format!(r#"{{"pad":"{}"}}"#, "x".repeat(MAX_ERP_OPTIONS_JSON_BYTES));
    let bad_options = store.create_erp_connector_profile(ErpConnectorProfileInput {
        name: "huge-opts".to_owned(),
        connector_kind: ErpConnectorKind::SageX3,
        transport_mode: ErpTransportMode::SyracuseRest,
        endpoint_url: "https://syracuse.local/api1".to_owned(),
        callback_url: None,
        secret_env_ref: None,
        options_json: oversized_options,
        enabled: true,
    });
    assert!(matches!(bad_options, Err(EdgeError::BadRequest(_))));

    let oversized_key = "k".repeat(MAX_ERP_DEDUP_KEY_LEN + 1);
    let bad_dedup = store.reserve_erp_dedup("erp_none", &oversized_key, "job_1", None);
    assert!(matches!(bad_dedup, Err(EdgeError::BadRequest(_))));
}

#[test]
fn upgrading_from_v20_preserves_existing_print_jobs_and_sha512_ledger_chain() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("upgrade-v20.db");

    // Seed a v20 database manually by applying migrations 1..=20.
    {
        let conn = Connection::open(&db_path).expect("open raw sqlite");
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF;
             CREATE TABLE schema_migrations (
                 version INTEGER PRIMARY KEY,
                 name TEXT NOT NULL,
                 applied_at_ms INTEGER NOT NULL
             );",
        )
        .expect("init schema_migrations");
        for migration in MIGRATIONS.iter().filter(|m| m.version <= 20) {
            conn.execute_batch(migration.sql)
                .expect("apply pre-v21 migration");
            conn.execute(
                "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, ?2, ?3)",
                rusqlite::params![migration.version, migration.name, T0_MS],
            )
            .expect("record migration");
        }
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             INSERT INTO printer_pools (id, site_id, name, failover_policy, max_in_flight, created_at, updated_at)
             VALUES ('pool_legacy', 'site-1', 'legacy', 'ACTIVE_STANDBY', 1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z');
             INSERT INTO print_jobs (
                 id, idempotency_key, payload_hash, template_commit_id, pool_id,
                 printer_endpoint_id, quantity, printed_count, status, source,
                 error_message, created_at, updated_at
             ) VALUES (
                 'job_legacy_erp', 'legacy-erp-key', X'0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20',
                 NULL, 'pool_legacy', NULL, 2, 2, 'COMPLETED', 'ERP', NULL,
                 '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z'
             );",
        )
        .expect("seed legacy v20 rows");
    }

    // Open with EdgeStore — applies migration 021 automatically.
    let store = open_store(&db_path);
    assert_eq!(
        store.schema_version().expect("schema version"),
        MIGRATIONS.last().expect("migration").version
    );

    // Pre-existing ERP job row survives untouched.
    let existing = store
        .get_print_job("job_legacy_erp")
        .expect("read legacy job")
        .expect("legacy job must survive v21");
    assert_eq!(existing.source, "ERP");
    assert_eq!(existing.quantity, 2);

    // Append all three canonical ERP ledger events and verify the SHA-512 chain.
    for (idx, event_type) in [
        ERP_JOB_RECEIVED_EVENT_TYPE,
        ERP_CALLBACK_SENT_EVENT_TYPE,
        ERP_CALLBACK_FAILED_EVENT_TYPE,
    ]
    .iter()
    .enumerate()
    {
        let mut payload = BTreeMap::new();
        payload.insert(
            "connector".to_owned(),
            CborValue::Text("sap-s4-plant-a".to_owned()),
        );
        store
            .append_ledger_event(LedgerEventInput {
                event_id: format!("evt-erp-{idx}"),
                event_type: (*event_type).to_owned(),
                job_id: Some("job_legacy_erp".to_owned()),
                actor_id: "erp:sap-s4-plant-a".to_owned(),
                payload,
            })
            .expect("append ERP ledger event");
    }

    let vk = signing_key().verifying_key();
    let report = store
        .verify_ledger(Some(&vk))
        .expect("verify SHA-512 ledger chain");
    assert_eq!(report.total_entries, 3);
}
