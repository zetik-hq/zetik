//! Neutral license port: the Community side of offline commercial licensing.
//!
//! `zetik-edge` (AGPL) never verifies `.zlic` tokens itself. It only asks a
//! [`LicensePort`] for the current [`LicenseStatus`]. Community builds use
//! [`NoopCommunityLicensePort`], which always answers [`LicenseStatus::Community`].
//! The commercial verifier lives in an Enterprise crate and implements this trait, so no
//! Community crate depends on Enterprise code.

// Rust guideline compliant 2026-12-11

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

/// Source of the node's current [`LicenseStatus`].
///
/// Implementations must be cheap to call: callers may query the status on every request
/// that touches an Enterprise feature.
pub trait LicensePort: Debug + Send + Sync {
    /// Returns the current licensing state.
    fn status(&self) -> LicenseStatus;
}

/// Community default: no license verification, always [`LicenseStatus::Community`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NoopCommunityLicensePort;

impl LicensePort for NoopCommunityLicensePort {
    fn status(&self) -> LicenseStatus {
        LicenseStatus::Community
    }
}
