//! Integration tests for the neutral license port and its Community default.

// Rust guideline compliant 2026-12-11

use std::fmt::Debug;
use std::sync::Arc;

use zetik_edge::{
    CommunityEntitlementProvider, EdgeCapability, EntitlementProvider, GraceReason, LicensePort,
    LicenseStatus, NoopCommunityLicensePort,
};

const fn assert_send_sync<T: Send + Sync + ?Sized>() {}
const fn assert_debug<T: Debug + ?Sized>() {}
const _: () = {
    assert_send_sync::<dyn LicensePort>();
    assert_send_sync::<NoopCommunityLicensePort>();
    assert_send_sync::<LicenseStatus>();
    assert_send_sync::<GraceReason>();
    assert_debug::<dyn LicensePort>();
    assert_debug::<NoopCommunityLicensePort>();
    assert_debug::<LicenseStatus>();
    assert_debug::<GraceReason>();
};

#[test]
fn community_port_always_reports_community_status() {
    let port: Arc<dyn LicensePort> = Arc::new(NoopCommunityLicensePort);
    let status = port.status();
    assert_eq!(status, LicenseStatus::Community);
    assert_eq!(status.as_str(), "community");
    assert!(!status.is_commercial());
    assert!(!status.enterprise_features_locked());
    assert_eq!(format!("{port:?}"), "NoopCommunityLicensePort");
}

#[test]
fn license_status_labels_and_lock_policy_match_the_degradation_model() {
    let valid = LicenseStatus::Valid {
        expires_at_unix_ms: 2_000,
    };
    let grace = LicenseStatus::Grace {
        expires_at_unix_ms: 1_000,
        grace_ends_at_unix_ms: 3_000,
        reason: GraceReason::Expiry,
    };
    let expired = LicenseStatus::Expired {
        expired_at_unix_ms: 1_000,
    };

    assert_eq!(valid.as_str(), "valid");
    assert_eq!(grace.as_str(), "grace");
    assert_eq!(expired.as_str(), "expired");

    // Valid and grace keep Enterprise features; expiry locks them without touching Community.
    assert!(valid.is_commercial() && !valid.enterprise_features_locked());
    assert!(grace.is_commercial() && !grace.enterprise_features_locked());
    assert!(expired.is_commercial() && expired.enterprise_features_locked());

    assert_eq!(GraceReason::Expiry.as_str(), "expiry");
    assert_eq!(GraceReason::ClockRollback.as_str(), "clock_rollback");
    assert_eq!(
        GraceReason::FingerprintMismatch.as_str(),
        "fingerprint_mismatch"
    );
}

#[test]
fn community_entitlements_are_unchanged_by_the_license_port() {
    let provider = CommunityEntitlementProvider;
    let enabled = [
        EdgeCapability::EdgePrint,
        EdgeCapability::PrinterPoolFailover,
        EdgeCapability::WatchedFolders,
        EdgeCapability::MqttIngestion,
        EdgeCapability::TeleMaintenanceLevel1,
        EdgeCapability::TeleMaintenanceLevel2,
        EdgeCapability::LedgerVerification,
    ];
    for capability in enabled {
        assert!(provider.is_enabled(capability), "{capability:?}");
    }
    let disabled = [
        EdgeCapability::HubSync,
        EdgeCapability::CompliancePart11,
        EdgeCapability::AirGapDiagnostics,
        EdgeCapability::TeleMaintenanceLevel3,
        EdgeCapability::ShadowCampaigns,
        EdgeCapability::BatchImport,
    ];
    for capability in disabled {
        assert!(!provider.is_enabled(capability), "{capability:?}");
    }
    assert_eq!(provider.edition_label(), "community");
}
