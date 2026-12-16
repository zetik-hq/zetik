//! Minimal capability entitlement boundary ready for offline `.zlic` license integration.

// Rust guideline compliant 2026-12-13

use std::fmt::Debug;

use crate::error::EdgeError;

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
    /// Shadow campaigns, shadow sinks, and their capture store (Enterprise, EPIC 2.3).
    ShadowCampaigns,
    /// OPC-UA, Modbus TCP and Sparkplug B PLC connectors (Enterprise, EPIC 4.1).
    OtPlcConnectors,
    /// ISO 15415/15416 closed-loop vision grading and escalation (Enterprise, EPIC 4.1).
    VisionClosedLoop,
    /// Domino, Markem-Imaje and Videojet inline coder drivers (Enterprise, EPIC 4.1).
    InlineCoders,
    /// Enterprise ERP connectors such as SAP and Oracle (Enterprise, EPIC 4.2).
    EnterpriseErp,
    /// Batch import of legacy streams grouped by label structure (Pro, EPIC 2.3).
    ///
    /// The import of a single legacy stream needs no capability.
    BatchImport,
}

impl EdgeCapability {
    /// Returns the lowest edition that includes this capability.
    ///
    /// The value is a display name such as `"Community"`, `"Pro"` or `"Enterprise"`, meant
    /// for refusal messages that tell the caller which edition to obtain.
    #[must_use]
    pub const fn required_edition(self) -> &'static str {
        match self {
            Self::EdgePrint
            | Self::PrinterPoolFailover
            | Self::WatchedFolders
            | Self::MqttIngestion
            | Self::TeleMaintenanceLevel1
            | Self::TeleMaintenanceLevel2
            | Self::LedgerVerification => "Community",
            Self::BatchImport => "Pro",
            Self::HubSync
            | Self::CompliancePart11
            | Self::AirGapDiagnostics
            | Self::TeleMaintenanceLevel3
            | Self::ShadowCampaigns
            | Self::OtPlcConnectors
            | Self::VisionClosedLoop
            | Self::InlineCoders
            | Self::EnterpriseErp => "Enterprise",
        }
    }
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

/// Refuses `feature` unless `entitlement` enables `capability`.
///
/// The refusal names the edition the caller needs and the active edition.
///
/// # Errors
///
/// Returns [`EdgeError::Forbidden`] when `capability` is disabled.
pub fn require_capability(
    entitlement: &dyn EntitlementProvider,
    capability: EdgeCapability,
    feature: &str,
) -> Result<(), EdgeError> {
    if entitlement.is_enabled(capability) {
        return Ok(());
    }
    Err(EdgeError::Forbidden(format!(
        "{feature} require the {} edition (active edition: {})",
        capability.required_edition(),
        entitlement.edition_label()
    )))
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
