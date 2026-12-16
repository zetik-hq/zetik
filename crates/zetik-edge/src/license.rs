//! Neutral license port: the Community side of offline commercial licensing.
//!
//! `zetik-edge` (AGPL) never verifies `.zlic` tokens itself. It only asks a
//! [`LicensePort`] for the current [`LicenseStatus`]. Community builds use
//! [`NoopCommunityLicensePort`], which always answers [`LicenseStatus::Community`].
//! The commercial verifier lives in an Enterprise crate and implements this trait, so no
//! Community crate depends on Enterprise code.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;
use std::fmt::Debug;

/// Why a commercial license runs in its grace period instead of fully valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GraceReason {
    /// The license validity window has ended and the post-expiry grace window is running.
    Expiry,
    /// The trusted clock went backwards past the allowed tolerance.
    ClockRollback,
    /// The machine fingerprint drifted from the one bound into the license.
    FingerprintMismatch,
}

impl GraceReason {
    /// Stable `snake_case` label for APIs, logs and audit records.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Expiry => "expiry",
            Self::ClockRollback => "clock_rollback",
            Self::FingerprintMismatch => "fingerprint_mismatch",
        }
    }
}

/// Licensing state of an Edge node, as reported by a [`LicensePort`].
///
/// Timestamps are Unix epoch milliseconds, like the rest of the Edge API. An expired or
/// missing commercial license locks only Enterprise features; Community features never
/// degrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LicenseStatus {
    /// No commercial license is installed or expected (Community edition).
    Community,
    /// A verified commercial license is active.
    Valid {
        /// End of the license validity window.
        expires_at_unix_ms: i64,
    },
    /// A commercial license is degraded but Enterprise features stay unlocked.
    Grace {
        /// End of the license validity window.
        expires_at_unix_ms: i64,
        /// Instant after which Enterprise features lock.
        grace_ends_at_unix_ms: i64,
        /// What triggered the grace period.
        reason: GraceReason,
    },
    /// The commercial license and its grace period are over; Enterprise features lock.
    Expired {
        /// Instant at which Enterprise features locked.
        expired_at_unix_ms: i64,
    },
}

impl LicenseStatus {
    /// Stable `snake_case` label for APIs, logs and audit records.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Community => "community",
            Self::Valid { .. } => "valid",
            Self::Grace { .. } => "grace",
            Self::Expired { .. } => "expired",
        }
    }

    /// Returns `true` when the node runs under a commercial license, in any state.
    #[must_use]
    pub const fn is_commercial(&self) -> bool {
        !matches!(self, Self::Community)
    }

    /// Returns `true` when a commercial license has fully expired, so Enterprise
    /// features must lock. Community features are never affected.
    #[must_use]
    pub const fn enterprise_features_locked(&self) -> bool {
        matches!(self, Self::Expired { .. })
    }
}

/// Error returned by the administrative [`LicensePort`] operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LicenseAdminError {
    /// This build cannot manage commercial licenses (Community edition).
    #[error("license management requires the Enterprise edition")]
    Unsupported,
    /// The uploaded artifact failed verification or is malformed.
    #[error("{0}")]
    Rejected(String),
    /// The request conflicts with the current state (for example another
    /// Fountain Code session is in progress).
    #[error("{0}")]
    Conflict(String),
    /// The license runtime is not configured (for example no Cold Root key).
    #[error("{0}")]
    Unavailable(String),
    /// Persistence or another internal step failed.
    #[error("{0}")]
    Internal(String),
}

/// Progress of a Fountain Code reception.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FountainReception {
    /// Source slices recovered so far.
    pub recovered: usize,
    /// Source slices needed to rebuild the `.zlic`.
    pub needed: usize,
}

/// Outcome of one Fountain Code frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FountainIngest {
    /// More frames are needed.
    Pending(FountainReception),
    /// The `.zlic` was rebuilt, verified and installed.
    Installed(LicenseStatus),
}

/// Licensing details shown to administrators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenseDetails {
    /// Current licensing state.
    pub status: LicenseStatus,
    /// Edition label (`community`, `pro`, `enterprise`).
    pub edition: String,
    /// Identifier of the installed license, if any.
    pub license_id: Option<String>,
    /// Tenant the installed license was issued to, if any.
    pub tenant_id: Option<String>,
    /// Licensed Edge site cap, if any.
    pub max_sites: Option<u32>,
    /// The node's Hardware Fingerprint, which a license must be issued for.
    pub hardware_fingerprint: Option<String>,
    /// Progress of an in-flight Fountain Code reception, if any.
    pub fountain: Option<FountainReception>,
}

impl LicenseDetails {
    /// Details of a node without license management.
    #[must_use]
    pub fn community(status: LicenseStatus) -> Self {
        Self {
            status,
            edition: "community".to_owned(),
            license_id: None,
            tenant_id: None,
            max_sites: None,
            hardware_fingerprint: None,
            fountain: None,
        }
    }
}

/// Auditable license event the server appends to `print_ledger`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenseAuditEvent {
    /// Stable `SCREAMING_SNAKE_CASE` action (for example `LICENSE_INSTALLED`).
    pub action: String,
    /// Actor the event is attributed to.
    pub actor_id: String,
    /// Text attributes recorded with the event.
    pub attributes: BTreeMap<String, String>,
}

/// Source of the node's current [`LicenseStatus`], and administrative entry point.
///
/// `status` must be cheap to call: callers may query it on every request that touches
/// an Enterprise feature. The administrative methods may be slow (signature checks,
/// disk writes); async callers run them on a blocking thread. Their default
/// implementations answer [`LicenseAdminError::Unsupported`], which is what Community
/// builds serve.
pub trait LicensePort: Debug + Send + Sync {
    /// Returns the current licensing state.
    fn status(&self) -> LicenseStatus;

    /// Returns licensing details for administrators.
    fn details(&self) -> LicenseDetails {
        LicenseDetails::community(self.status())
    }

    /// Verifies and installs a `.zlic` file.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseAdminError`] when the file is rejected or cannot be stored.
    fn install_license(
        &self,
        zlic: &[u8],
        actor_id: &str,
    ) -> Result<LicenseStatus, LicenseAdminError> {
        let _ = (zlic, actor_id);
        Err(LicenseAdminError::Unsupported)
    }

    /// Feeds one scanned Fountain Code frame; installs the `.zlic` once complete.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseAdminError`] for a malformed frame, a frame of another
    /// session, or a rebuilt file that fails verification.
    fn push_fountain_frame(
        &self,
        frame: &str,
        actor_id: &str,
    ) -> Result<FountainIngest, LicenseAdminError> {
        let _ = (frame, actor_id);
        Err(LicenseAdminError::Unsupported)
    }

    /// Discards an in-flight Fountain Code reception.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseAdminError::Unsupported`] without license management.
    fn reset_fountain(&self) -> Result<(), LicenseAdminError> {
        Err(LicenseAdminError::Unsupported)
    }

    /// Verifies and trusts a License Delegation Certificate; returns its identifier.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseAdminError`] when the certificate is rejected or cannot be
    /// stored.
    fn import_delegation(&self, cert: &[u8], actor_id: &str) -> Result<String, LicenseAdminError> {
        let _ = (cert, actor_id);
        Err(LicenseAdminError::Unsupported)
    }

    /// Re-binds the Hardware Fingerprint to the current host; returns the fingerprint.
    ///
    /// # Errors
    ///
    /// Returns [`LicenseAdminError`] when the binding cannot be updated or stored.
    fn rebind_fingerprint(&self, actor_id: &str) -> Result<String, LicenseAdminError> {
        let _ = actor_id;
        Err(LicenseAdminError::Unsupported)
    }

    /// Removes and returns queued audit events, oldest first.
    fn drain_audit_events(&self) -> Vec<LicenseAuditEvent> {
        Vec::new()
    }
}

/// Community default: no license verification, always [`LicenseStatus::Community`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoopCommunityLicensePort;

impl LicensePort for NoopCommunityLicensePort {
    fn status(&self) -> LicenseStatus {
        LicenseStatus::Community
    }
}
