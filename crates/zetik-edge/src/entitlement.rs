//! Minimal capability entitlement boundary ready for offline `.zlic` license integration.

// Rust guideline compliant 2026-12-08

use std::fmt::Debug;

/// Feature capability evaluated by an [`EntitlementProvider`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EdgeCapability {
    /// Core edge label rendering and printing.
    EdgePrint,
    /// High-availability twin printer pool failover.
    PrinterPoolFailover,
    /// Transactional local watched folder ingestion.
    WatchedFolders,
    /// Local MQTT print trigger and telemetry ingestion.
    MqttIngestion,
    /// Read-only Level 1 post-quantum tele-maintenance.
    TeleMaintenanceLevel1,
    /// Simulator replay and printer port-forward Level 2 tele-maintenance.
    TeleMaintenanceLevel2,
    /// Local `print_ledger` chain and PQC seal verification.
    LedgerVerification,
    /// Central `zetik-hub` synchronization (Enterprise, EPIC 3.1).
    HubSync,
    /// 21 CFR Part 11 Four-Eyes compliance workflows (Enterprise, EPIC 3.2).
    CompliancePart11,
    /// Air-gap `.zdiag` diagnostics and `.zfix` patches (Enterprise, EPIC 3.3).
    AirGapDiagnostics,
    /// OS appliance Level 3 tele-maintenance console (Enterprise, EPIC 3.3).
    TeleMaintenanceLevel3,
}

/// Policy provider deciding which [`EdgeCapability`] features are active.
///
/// Community builds use [`CommunityEntitlementProvider`]. Future Enterprise builds
/// inject a `.zlic`-backed implementation without altering Community crate boundaries.
pub trait EntitlementProvider: Debug + Send + Sync {
    /// Returns whether `capability` is enabled under the active license policy.
    fn is_enabled(&self, capability: EdgeCapability) -> bool;

    /// Returns a human-readable edition label such as `"community"`.
    fn edition_label(&self) -> &'static str;
}

/// Default Community entitlement provider enabling all EPIC 1.6 capabilities.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CommunityEntitlementProvider;

impl EntitlementProvider for CommunityEntitlementProvider {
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
        )
    }

    fn edition_label(&self) -> &'static str {
        "community"
    }
}
