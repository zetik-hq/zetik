//! `ZlicEntitlementProvider`: license-driven `EntitlementProvider` and `LicensePort`.

// Rust guideline compliant 2026-12-11

use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use zetik_edge::{
    CommunityEntitlementProvider, EdgeCapability, EntitlementProvider, LicensePort, LicenseStatus,
};

use crate::clock::{ClockForwardJump, ClockGuard, ClockRollback, LicenseClock};
use crate::delegation::LicenseDelegationCertificate;
use crate::error::LicenseError;
use crate::fingerprint::{
    BindingCheck, FingerprintBinding, HardwareFingerprint, HostSignals, RebindRecord,
};
use crate::grace::{StatusSignals, evaluate_status};
use crate::trust::{LicenseVerifier, VerifiedLicense};
use crate::zlic::{Edition, LicensePayload};

/// Largest number of undrained events kept; the oldest are dropped first.
pub const MAX_PENDING_LICENSE_EVENTS: usize = 256;

/// Auditable license event for the host to append to the print ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LicenseEvent {
    /// A verified `.zlic` replaced the active license.
    LicenseInstalled {
        /// Identifier of the installed license.
        license_id: String,
        /// Edition it grants.
        edition: Edition,
    },
    /// An imported delegation certificate revoked the active license's issuing key.
    LicenseRevoked {
        /// Identifier of the dropped license.
        license_id: String,
        /// Revoked issuing key id.
        issuer_key_id: String,
    },
    /// The wall clock jumped back past the tolerance; printing continues in Grace.
    ClockRollbackDetected(ClockRollback),
    /// The wall clock ran ahead of elapsed monotonic time past the tolerance; the
    /// high-water mark kept following monotonic time instead.
    ClockForwardJumpDetected(ClockForwardJump),
    /// Host signals no longer match the fingerprint binding.
    HostDriftDetected {
        /// The node's bound fingerprint.
        fingerprint: HardwareFingerprint,
    },
    /// An administrator accepted new host signals for the bound fingerprint.
    FingerprintRebound(RebindRecord),
}

#[derive(Debug)]
struct State {
    verifier: LicenseVerifier,
    active: Option<VerifiedLicense>,
    guard: ClockGuard,
    binding: FingerprintBinding,
    host_drift: bool,
    rollback_active: bool,
    forward_jump_active: bool,
    events: VecDeque<LicenseEvent>,
}

/// One wall-clock reading with the monotonic reading taken alongside it.
#[derive(Debug, Clone, Copy)]
struct ClockSample {
    wall_unix_ms: i64,
    monotonic_ms: i64,
}

impl State {
    fn push(&mut self, event: LicenseEvent) {
        if self.events.len() >= MAX_PENDING_LICENSE_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    fn evaluate(&mut self, now: ClockSample) -> Option<(Edition, LicenseStatus)> {
        let reading = self.guard.observe(now.wall_unix_ms, now.monotonic_ms);
        match reading.rollback {
            Some(rollback) if !self.rollback_active => {
                self.rollback_active = true;
                self.push(LicenseEvent::ClockRollbackDetected(rollback));
            }
            Some(_) => {}
            None => self.rollback_active = false,
        }
        match reading.forward_jump {
            Some(jump) if !self.forward_jump_active => {
                self.forward_jump_active = true;
                self.push(LicenseEvent::ClockForwardJumpDetected(jump));
            }
            Some(_) => {}
            None => self.forward_jump_active = false,
        }
        let license = self.active.as_ref()?.payload();
        let signals = StatusSignals {
            clock_rollback: reading.rollback.is_some(),
            fingerprint_mismatch: self.host_drift
                || &license.hardware_fingerprint != self.binding.fingerprint(),
        };
        let edition = license.edition;
        Some((
            edition,
            evaluate_status(license, reading.trusted_now_unix_ms, signals),
        ))
    }
}

/// Entitlement provider and license port driven by an installed `.zlic`.
///
/// Without a license it behaves like the Community provider. Clock observations and
/// host checks queue [`LicenseEvent`]s; drain them with
/// [`ZlicEntitlementProvider::drain_events`] and append them to the audit ledger.
#[derive(Debug)]
pub struct ZlicEntitlementProvider {
    clock: Arc<dyn LicenseClock>,
    state: Mutex<State>,
}

impl ZlicEntitlementProvider {
    /// Creates a provider with no license installed.
    ///
    /// `persisted_high_water_unix_ms` restores the clock guard mark saved by
    /// [`ZlicEntitlementProvider::high_water_unix_ms`].
    #[must_use]
    pub fn new(
        verifier: LicenseVerifier,
        binding: FingerprintBinding,
        persisted_high_water_unix_ms: Option<i64>,
        clock: Arc<dyn LicenseClock>,
    ) -> Self {
        Self {
            clock,
            state: Mutex::new(State {
                verifier,
                active: None,
                guard: ClockGuard::new(persisted_high_water_unix_ms),
                binding,
                host_drift: false,
                rollback_active: false,
                forward_jump_active: false,
                events: VecDeque::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn sample(&self) -> ClockSample {
        ClockSample {
            wall_unix_ms: self.clock.now_unix_ms(),
            monotonic_ms: self.clock.monotonic_ms(),
        }
    }

    fn snapshot(&self) -> Option<(Edition, LicenseStatus)> {
        let now = self.sample();
        self.lock().evaluate(now)
    }

    /// Verifies a `.zlic` and makes it the active license.
    ///
    /// A failed verification keeps the previous license.
    ///
    /// # Errors
    ///
    /// Returns any [`LicenseVerifier::verify`] error.
    pub fn install_license(&self, zlic: &[u8]) -> Result<LicenseStatus, LicenseError> {
        self.install_license_with(zlic, || Ok::<(), Infallible>(()))
            .map(|staged| staged.unwrap_or_else(|never| match never {}))
    }

    /// Verifies a `.zlic` against the trusted keys without installing it.
    ///
    /// Lets a host with an async store persist a license before installing it.
    ///
    /// # Errors
    ///
    /// Returns any [`LicenseVerifier::verify`] error.
    pub fn verify_license(&self, zlic: &[u8]) -> Result<LicensePayload, LicenseError> {
        Ok(self.lock().verifier.verify(zlic)?.payload().clone())
    }

    /// Verifies a License Delegation Certificate without trusting it.
    ///
    /// Applies the same checks as [`ZlicEntitlementProvider::import_delegation`],
    /// trust store capacity included, so a host with an async store can persist
    /// the certificate before importing it.
    ///
    /// # Errors
    ///
    /// Returns any [`LicenseVerifier::import_delegation`] error.
    pub fn verify_delegation(
        &self,
        bytes: &[u8],
    ) -> Result<LicenseDelegationCertificate, LicenseError> {
        let mut staged = self.lock().verifier.clone();
        staged.import_delegation(bytes)
    }

    /// Verifies a `.zlic` and activates it once `persist` succeeds.
    ///
    /// `persist` runs under the provider lock, so it must be short (one file write).
    /// A failed verification or a failed `persist` keeps the previous license and
    /// queues no event.
    ///
    /// # Errors
    ///
    /// Returns any [`LicenseVerifier::verify`] error as the outer error, and the
    /// `persist` error as the inner one.
    pub fn install_license_with<E>(
        &self,
        zlic: &[u8],
        persist: impl FnOnce() -> Result<(), E>,
    ) -> Result<Result<LicenseStatus, E>, LicenseError> {
        let now = self.sample();
        let mut state = self.lock();
        let verified = state.verifier.verify(zlic)?;
        if let Err(err) = persist() {
            return Ok(Err(err));
        }
        let payload = verified.payload();
        let event = LicenseEvent::LicenseInstalled {
            license_id: payload.license_id.clone(),
            edition: payload.edition,
        };
        state.active = Some(verified);
        state.push(event);
        Ok(Ok(state
            .evaluate(now)
            .map_or(LicenseStatus::Community, |(_, status)| status)))
    }

    /// Verifies and trusts a License Delegation Certificate.
    ///
    /// Drops the active license when the certificate revokes its issuing key.
    ///
    /// # Errors
    ///
    /// Returns any [`LicenseVerifier::import_delegation`] error.
    pub fn import_delegation(
        &self,
        bytes: &[u8],
    ) -> Result<LicenseDelegationCertificate, LicenseError> {
        self.import_delegation_with(bytes, || Ok::<(), Infallible>(()))
            .map(|staged| staged.unwrap_or_else(|never| match never {}))
    }

    /// Verifies a License Delegation Certificate and trusts it once `persist` succeeds.
    ///
    /// `persist` runs under the provider lock, so it must be short (one file write).
    /// A failed verification or a failed `persist` leaves the trusted set and the
    /// active license unchanged. A trusted certificate drops the active license when
    /// it revokes its issuing key.
    ///
    /// # Errors
    ///
    /// Returns any [`LicenseVerifier::import_delegation`] error as the outer error,
    /// and the `persist` error as the inner one.
    pub fn import_delegation_with<E>(
        &self,
        bytes: &[u8],
        persist: impl FnOnce() -> Result<(), E>,
    ) -> Result<Result<LicenseDelegationCertificate, E>, LicenseError> {
        let mut state = self.lock();
        let mut staged = state.verifier.clone();
        let cert = staged.import_delegation(bytes)?;
        if let Err(err) = persist() {
            return Ok(Err(err));
        }
        state.verifier = staged;
        let revoked = state.verifier.revoked_key_ids();
        let dropped = state
            .active
            .as_ref()
            .map(VerifiedLicense::payload)
            .filter(|payload| revoked.contains(&payload.issuer_key_id))
            .map(|payload| LicenseEvent::LicenseRevoked {
                license_id: payload.license_id.clone(),
                issuer_key_id: payload.issuer_key_id.clone(),
            });
        if let Some(event) = dropped {
            state.active = None;
            state.push(event);
        }
        Ok(Ok(cert))
    }

    /// Compares current host signals with the binding; drift degrades to Grace.
    pub fn observe_host(&self, current: &HostSignals) -> BindingCheck {
        let mut state = self.lock();
        let check = state.binding.check(current);
        let drift = check == BindingCheck::HostDrift;
        if drift && !state.host_drift {
            let fingerprint = state.binding.fingerprint().clone();
            state.push(LicenseEvent::HostDriftDetected { fingerprint });
        }
        state.host_drift = drift;
        check
    }

    /// Accepts `current` host signals on administrator approval and clears drift.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseError::InvalidField`] for a malformed `admin_id`.
    pub fn rebind(
        &self,
        current: &HostSignals,
        admin_id: &str,
    ) -> Result<RebindRecord, LicenseError> {
        let mut state = self.lock();
        let record = state.binding.rebind(current, admin_id)?;
        state.host_drift = false;
        state.push(LicenseEvent::FingerprintRebound(record.clone()));
        Ok(record)
    }

    /// Returns the current binding, for persistence after a re-bind.
    #[must_use]
    pub fn binding(&self) -> FingerprintBinding {
        self.lock().binding.clone()
    }

    /// Returns the node's Hardware Fingerprint.
    #[must_use]
    pub fn fingerprint(&self) -> HardwareFingerprint {
        self.lock().binding.fingerprint().clone()
    }

    /// Raises the clock guard mark to a trusted timestamp.
    ///
    /// Pass the newest print ledger row timestamp at startup.
    pub fn anchor_clock(&self, trusted_unix_ms: i64) {
        self.lock().guard.anchor(trusted_unix_ms);
    }

    /// Returns the clock guard mark, for persistence.
    #[must_use]
    pub fn high_water_unix_ms(&self) -> Option<i64> {
        self.lock().guard.high_water_unix_ms()
    }

    /// Removes and returns all queued events, oldest first.
    #[must_use]
    pub fn drain_events(&self) -> Vec<LicenseEvent> {
        self.lock().events.drain(..).collect()
    }

    /// Returns the active license payload, if any.
    #[must_use]
    pub fn active_license(&self) -> Option<LicensePayload> {
        self.lock()
            .active
            .as_ref()
            .map(|verified| verified.payload().clone())
    }

    /// Returns the licensed Edge site cap for Hub enrollment checks.
    #[must_use]
    pub fn max_sites(&self) -> Option<u32> {
        self.lock()
            .active
            .as_ref()
            .map(|verified| verified.payload().max_sites)
    }

    /// Returns whether the Enterprise designer may create or edit templates.
    #[must_use]
    pub fn allows_enterprise_authoring(&self) -> bool {
        matches!(
            self.snapshot(),
            Some((Edition::Enterprise, status)) if !status.enterprise_features_locked()
        )
    }

    /// Returns whether the Hub may enroll a new Edge site.
    #[must_use]
    pub fn allows_new_hub_enrollment(&self) -> bool {
        self.allows_enterprise_authoring()
    }
}

impl LicensePort for ZlicEntitlementProvider {
    fn status(&self) -> LicenseStatus {
        self.snapshot()
            .map_or(LicenseStatus::Community, |(_, status)| status)
    }
}

impl EntitlementProvider for ZlicEntitlementProvider {
    fn is_enabled(&self, capability: EdgeCapability) -> bool {
        if CommunityEntitlementProvider.is_enabled(capability) {
            return true;
        }
        let Some((edition, status)) = self.snapshot() else {
            return false;
        };
        let locked = status.enterprise_features_locked();
        let enterprise = edition == Edition::Enterprise;
        // Spec story 18: Expired locks only Enterprise authoring, new Hub
        // enrollments and AirGapDiagnostics; runtime features keep working.
        match capability {
            EdgeCapability::BatchImport => true,
            EdgeCapability::HubSync
            | EdgeCapability::CompliancePart11
            | EdgeCapability::ShadowCampaigns
            | EdgeCapability::TeleMaintenanceLevel3 => enterprise,
            EdgeCapability::AirGapDiagnostics => enterprise && !locked,
            _ => false,
        }
    }

    fn edition_label(&self) -> &'static str {
        match self.active_license().map(|license| license.edition) {
            None => "community",
            Some(Edition::Pro) => "pro",
            Some(Edition::Enterprise) => "enterprise",
        }
    }
}
