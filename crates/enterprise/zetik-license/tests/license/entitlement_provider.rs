//! `ZlicEntitlementProvider` capability gating, clock guard, and host drift tests.

// Rust guideline compliant 2026-12-11

use std::sync::Arc;

use zetik_edge::{EdgeCapability, EntitlementProvider, GraceReason, LicensePort, LicenseStatus};
use zetik_license::{
    BindingCheck, DEFAULT_CLOCK_DRIFT_TOLERANCE_MS, Edition, HostSignals, LicenseError,
    LicenseEvent, LicenseVerifier, ZlicEntitlementProvider,
};

use crate::support::{
    DAY_MS, EXPIRES_AT, ISSUED_AT, ISSUER_KEY_ID, ManualClock, binding, fingerprint, flip_bit,
    host_signals, license_key, payload, signed_enterprise_zlic,
};

const COMMUNITY: [EdgeCapability; 7] = [
    EdgeCapability::EdgePrint,
    EdgeCapability::PrinterPoolFailover,
    EdgeCapability::WatchedFolders,
    EdgeCapability::MqttIngestion,
    EdgeCapability::TeleMaintenanceLevel1,
    EdgeCapability::TeleMaintenanceLevel2,
    EdgeCapability::LedgerVerification,
];

const ENTERPRISE: [EdgeCapability; 5] = [
    EdgeCapability::HubSync,
    EdgeCapability::CompliancePart11,
    EdgeCapability::AirGapDiagnostics,
    EdgeCapability::TeleMaintenanceLevel3,
    EdgeCapability::ShadowCampaigns,
];

fn provider_at(now: i64) -> (ZlicEntitlementProvider, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(now));
    let verifier =
        LicenseVerifier::with_direct_license_key(ISSUER_KEY_ID, license_key().verifying_key())
            .expect("direct verifier");
    let provider = ZlicEntitlementProvider::new(verifier, binding(), None, clock.clone());
    (provider, clock)
}

fn enterprise_provider_at(now: i64) -> (ZlicEntitlementProvider, Arc<ManualClock>) {
    let (provider, clock) = provider_at(now);
    provider
        .install_license(&signed_enterprise_zlic())
        .expect("install enterprise license");
    (provider, clock)
}

#[test]
fn without_license_provider_is_community() {
    let (provider, _clock) = provider_at(ISSUED_AT);
    assert_eq!(provider.status(), LicenseStatus::Community);
    assert_eq!(provider.edition_label(), "community");
    for capability in COMMUNITY {
        assert!(provider.is_enabled(capability), "{capability:?}");
    }
    for capability in ENTERPRISE.into_iter().chain([EdgeCapability::BatchImport]) {
        assert!(!provider.is_enabled(capability), "{capability:?}");
    }
    assert!(!provider.allows_enterprise_authoring());
    assert!(!provider.allows_new_hub_enrollment());
    assert_eq!(provider.max_sites(), None);
    assert_eq!(provider.active_license(), None);
}

#[test]
fn valid_enterprise_license_enables_everything() {
    let (provider, _clock) = enterprise_provider_at(ISSUED_AT + DAY_MS);
    assert_eq!(
        provider.status(),
        LicenseStatus::Valid {
            expires_at_unix_ms: EXPIRES_AT
        }
    );
    assert_eq!(provider.edition_label(), "enterprise");
    for capability in COMMUNITY
        .into_iter()
        .chain(ENTERPRISE)
        .chain([EdgeCapability::BatchImport])
    {
        assert!(provider.is_enabled(capability), "{capability:?}");
    }
    assert!(provider.allows_enterprise_authoring());
    assert!(provider.allows_new_hub_enrollment());
    assert_eq!(provider.max_sites(), Some(12));
    let active = provider.active_license().expect("active license");
    assert!(active.has_module("airgap-diagnostics"));
    assert!(!active.has_module("unknown-module"));
    assert_eq!(
        provider.drain_events(),
        vec![LicenseEvent::LicenseInstalled {
            license_id: "lic-0001".to_owned(),
            edition: Edition::Enterprise,
        }]
    );
}

#[test]
fn grace_keeps_enterprise_features_unlocked() {
    let (provider, clock) = enterprise_provider_at(ISSUED_AT + DAY_MS);
    clock.set(EXPIRES_AT + DAY_MS);
    assert!(matches!(
        provider.status(),
        LicenseStatus::Grace {
            reason: GraceReason::Expiry,
            ..
        }
    ));
    for capability in ENTERPRISE {
        assert!(provider.is_enabled(capability), "{capability:?}");
    }
    assert!(provider.allows_enterprise_authoring());
}

#[test]
fn expired_license_keeps_printing_and_sync_but_locks_authoring() {
    let (provider, clock) = enterprise_provider_at(ISSUED_AT + DAY_MS);
    clock.set(EXPIRES_AT + 31 * DAY_MS);
    assert!(matches!(provider.status(), LicenseStatus::Expired { .. }));
    for capability in COMMUNITY {
        assert!(provider.is_enabled(capability), "{capability:?}");
    }
    // Spec story 18: Expired locks only Enterprise authoring, new Hub
    // enrollments and AirGapDiagnostics; every runtime feature keeps working.
    for capability in [
        EdgeCapability::HubSync,
        EdgeCapability::CompliancePart11,
        EdgeCapability::TeleMaintenanceLevel3,
        EdgeCapability::ShadowCampaigns,
        EdgeCapability::BatchImport,
    ] {
        assert!(provider.is_enabled(capability), "{capability:?}");
    }
    assert!(!provider.is_enabled(EdgeCapability::AirGapDiagnostics));
    assert!(!provider.allows_enterprise_authoring());
    assert!(!provider.allows_new_hub_enrollment());
}

#[test]
fn pro_license_enables_batch_import_only() {
    let (provider, _clock) = provider_at(ISSUED_AT + DAY_MS);
    let zlic = payload(Edition::Pro).sign(license_key()).expect("sign pro");
    provider.install_license(&zlic).expect("install pro");
    assert_eq!(provider.edition_label(), "pro");
    assert!(provider.is_enabled(EdgeCapability::BatchImport));
    for capability in ENTERPRISE {
        assert!(!provider.is_enabled(capability), "{capability:?}");
    }
    assert!(!provider.allows_enterprise_authoring());
}

#[test]
fn clock_rollback_emits_one_event_and_keeps_printing() {
    let (provider, clock) = enterprise_provider_at(ISSUED_AT + 10 * DAY_MS);
    let _ = provider.drain_events();
    let rolled_back = ISSUED_AT + 2 * DAY_MS;
    clock.set(rolled_back);

    assert_eq!(
        provider.status(),
        LicenseStatus::Grace {
            expires_at_unix_ms: EXPIRES_AT,
            grace_ends_at_unix_ms: EXPIRES_AT + 30 * DAY_MS,
            reason: GraceReason::ClockRollback,
        }
    );
    assert!(provider.is_enabled(EdgeCapability::EdgePrint));
    assert!(provider.is_enabled(EdgeCapability::AirGapDiagnostics));
    let events = provider.drain_events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert!(matches!(
        &events[0],
        LicenseEvent::ClockRollbackDetected(rollback)
            if rollback.observed_unix_ms == rolled_back
                && rollback.high_water_unix_ms == ISSUED_AT + 10 * DAY_MS
    ));

    clock.set(ISSUED_AT + 10 * DAY_MS + 1);
    assert!(matches!(provider.status(), LicenseStatus::Valid { .. }));
    assert_eq!(provider.drain_events(), Vec::new());
}

#[test]
fn small_drift_is_tolerated() {
    let (provider, clock) = enterprise_provider_at(ISSUED_AT + DAY_MS);
    clock.set(ISSUED_AT + DAY_MS - DEFAULT_CLOCK_DRIFT_TOLERANCE_MS);
    assert!(matches!(provider.status(), LicenseStatus::Valid { .. }));
}

#[test]
fn forward_clock_spike_cannot_expire_the_license_and_is_reported_once() {
    let now = ISSUED_AT + DAY_MS;
    let (provider, clock) = enterprise_provider_at(now);
    let _ = provider.drain_events();
    let spike = EXPIRES_AT + 400 * DAY_MS;
    clock.spike(spike);

    assert!(matches!(provider.status(), LicenseStatus::Valid { .. }));
    assert!(provider.is_enabled(EdgeCapability::HubSync));
    assert_eq!(provider.high_water_unix_ms(), Some(now));
    let events = provider.drain_events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert!(matches!(
        &events[0],
        LicenseEvent::ClockForwardJumpDetected(jump)
            if jump.observed_unix_ms == spike && jump.high_water_unix_ms == now
    ));
    let _ = provider.status();
    assert_eq!(provider.drain_events(), Vec::new(), "one event per episode");

    clock.spike(now + 1_000);
    assert!(matches!(provider.status(), LicenseStatus::Valid { .. }));
    assert_eq!(provider.drain_events(), Vec::new());
    assert!(provider.high_water_unix_ms() < Some(EXPIRES_AT));
}

#[test]
fn persisted_high_water_survives_restart() {
    let (provider, clock) = enterprise_provider_at(ISSUED_AT + 20 * DAY_MS);
    let _ = provider.status();
    let mark = provider.high_water_unix_ms();
    assert_eq!(mark, Some(ISSUED_AT + 20 * DAY_MS));

    let verifier =
        LicenseVerifier::with_direct_license_key(ISSUER_KEY_ID, license_key().verifying_key())
            .expect("direct verifier");
    clock.set(ISSUED_AT + DAY_MS);
    let restarted = ZlicEntitlementProvider::new(verifier, binding(), mark, clock);
    restarted
        .install_license(&signed_enterprise_zlic())
        .expect("reinstall");
    assert!(matches!(
        restarted.status(),
        LicenseStatus::Grace {
            reason: GraceReason::ClockRollback,
            ..
        }
    ));
}

#[test]
fn ledger_anchor_detects_rollback_on_fresh_install() {
    let (provider, _clock) = provider_at(ISSUED_AT + DAY_MS);
    provider.anchor_clock(ISSUED_AT + 50 * DAY_MS);
    provider
        .install_license(&signed_enterprise_zlic())
        .expect("install");
    assert!(matches!(
        provider.status(),
        LicenseStatus::Grace {
            reason: GraceReason::ClockRollback,
            ..
        }
    ));
}

#[test]
fn host_drift_degrades_to_grace_and_rebind_restores_valid() {
    let (provider, _clock) = enterprise_provider_at(ISSUED_AT + DAY_MS);
    let _ = provider.drain_events();
    assert_eq!(provider.observe_host(&host_signals()), BindingCheck::Match);
    assert_eq!(provider.fingerprint(), fingerprint());

    let swapped = HostSignals::new(Some("feedfacefeedfacefeedfacefeedface"), None);
    assert_eq!(provider.observe_host(&swapped), BindingCheck::HostDrift);
    assert!(matches!(
        provider.status(),
        LicenseStatus::Grace {
            reason: GraceReason::FingerprintMismatch,
            ..
        }
    ));
    assert!(provider.is_enabled(EdgeCapability::EdgePrint));
    assert_eq!(
        provider.drain_events(),
        vec![LicenseEvent::HostDriftDetected {
            fingerprint: fingerprint()
        }]
    );

    let record = provider.rebind(&swapped, "admin-jdoe").expect("rebind");
    assert_eq!(record.fingerprint, fingerprint());
    assert!(matches!(provider.status(), LicenseStatus::Valid { .. }));
    assert_eq!(provider.observe_host(&swapped), BindingCheck::Match);
    assert_eq!(provider.binding().check(&swapped), BindingCheck::Match);
    assert_eq!(
        provider.drain_events(),
        vec![LicenseEvent::FingerprintRebound(record)]
    );
}

#[test]
fn license_for_other_node_installs_in_fingerprint_grace() {
    let (provider, _clock) = provider_at(ISSUED_AT + DAY_MS);
    let mut foreign = payload(Edition::Enterprise);
    foreign.hardware_fingerprint =
        zetik_license::HardwareFingerprint::parse("NODE-0000-0000-0000").expect("fingerprint");
    let zlic = foreign.sign(license_key()).expect("sign foreign");
    assert!(matches!(
        provider.install_license(&zlic),
        Ok(LicenseStatus::Grace {
            reason: GraceReason::FingerprintMismatch,
            ..
        })
    ));
}

#[test]
fn failed_install_keeps_previous_license() {
    let (provider, _clock) = enterprise_provider_at(ISSUED_AT + DAY_MS);
    let tampered = flip_bit(&signed_enterprise_zlic(), 9 + 40);
    assert!(provider.install_license(&tampered).is_err());
    assert_eq!(
        provider.install_license(b"garbage"),
        Err(LicenseError::Truncated)
    );
    assert_eq!(
        provider.active_license(),
        Some(payload(Edition::Enterprise))
    );
    assert!(matches!(provider.status(), LicenseStatus::Valid { .. }));
}
