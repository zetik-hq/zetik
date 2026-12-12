//! Pure Valid / Grace / Expired state machine for a verified license.

// Rust guideline compliant 2026-12-11

use zetik_edge::{GraceReason, LicenseStatus};

use crate::zlic::LicensePayload;

/// Inputs that can degrade an otherwise valid license to Grace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StatusSignals {
    /// The clock guard detected a backward wall-clock jump.
    pub clock_rollback: bool,
    /// The node's Hardware Fingerprint differs from the licensed one.
    pub fingerprint_mismatch: bool,
}

/// Computes the license state at `trusted_now_unix_ms`.
///
/// Precedence: Expired, then Grace(Expiry), Grace(ClockRollback),
/// Grace(FingerprintMismatch), then Valid. Every Grace state reports the same
/// `grace_ends_at` (expiry plus `grace_days`). A clock earlier than `issued_at_utc`
/// counts as a rollback (dead RTC battery). Boundaries are inclusive: the license is
/// Valid at exactly `expires_at` and in Grace at exactly `expires_at + grace_days`.
#[must_use]
pub fn evaluate_status(
    payload: &LicensePayload,
    trusted_now_unix_ms: i64,
    signals: StatusSignals,
) -> LicenseStatus {
    let expires_at_unix_ms = payload.expires_at_unix_ms;
    let grace_ends_at_unix_ms = payload.grace_ends_at_unix_ms();
    let grace = |reason| LicenseStatus::Grace {
        expires_at_unix_ms,
        grace_ends_at_unix_ms,
        reason,
    };

    if trusted_now_unix_ms > grace_ends_at_unix_ms {
        return LicenseStatus::Expired {
            expired_at_unix_ms: grace_ends_at_unix_ms,
        };
    }
    if trusted_now_unix_ms > expires_at_unix_ms {
        return grace(GraceReason::Expiry);
    }
    if signals.clock_rollback || trusted_now_unix_ms < payload.issued_at_unix_ms {
        return grace(GraceReason::ClockRollback);
    }
    if signals.fingerprint_mismatch {
        return grace(GraceReason::FingerprintMismatch);
    }
    LicenseStatus::Valid { expires_at_unix_ms }
}
