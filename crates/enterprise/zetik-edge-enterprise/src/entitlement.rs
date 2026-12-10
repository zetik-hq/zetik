//! Commercial Enterprise capability entitlement provider for `zetik-edge-enterprise`.

// Rust guideline compliant 2026-10-09

use zetik_edge::{EdgeCapability, EntitlementProvider};

/// Commercial Enterprise entitlement provider enabling Hub sync and Enterprise features.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct EnterpriseEntitlementProvider;

impl EntitlementProvider for EnterpriseEntitlementProvider {
    fn is_enabled(&self, capability: EdgeCapability) -> bool {
        matches!(
            capability,
            EdgeCapability::EdgePrint
                | EdgeCapability::PrinterPoolFailover
                | EdgeCapability::WatchedFolders
                | EdgeCapability::MqttIngestion
                | EdgeCapability::TeleMaintenanceLevel1
                | EdgeCapability::TeleMaintenanceLevel2
                | EdgeCapability::LedgerVerification
                | EdgeCapability::BatchImport
                | EdgeCapability::HubSync
                | EdgeCapability::ShadowCampaigns
        )
    }

    fn edition_label(&self) -> &'static str {
        "enterprise"
    }
}
