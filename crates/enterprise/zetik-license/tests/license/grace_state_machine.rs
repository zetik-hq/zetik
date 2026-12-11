//! Valid / Grace / Expired boundary tests for `evaluate_status`.

// Rust guideline compliant 2026-12-11

use zetik_edge::{GraceReason, LicenseStatus};
use zetik_license::{Edition, StatusSignals, evaluate_status};

use crate::support::{DAY_MS, EXPIRES_AT, ISSUED_AT, payload};

const GRACE_END: i64 = EXPIRES_AT + 30 * DAY_MS;

fn status_at(now: i64) -> LicenseStatus {
    evaluate_status(&payload(Edition::Enterprise), now, StatusSignals::default())
}

fn grace(reason: GraceReason) -> LicenseStatus {
    LicenseStatus::Grace {
        expires_at_unix_ms: EXPIRES_AT,
        grace_ends_at_unix_ms: GRACE_END,
        reason,
    }
}

#[test]
fn valid_through_expiry_day_inclusive() {
    let valid = LicenseStatus::Valid {
        expires_at_unix_ms: EXPIRES_AT,
    };
    assert_eq!(status_at(ISSUED_AT), valid);
    assert_eq!(status_at(EXPIRES_AT), valid, "day J itself is still valid");
}

#[test]
fn grace_from_j_plus_one_through_j_plus_thirty() {
    assert_eq!(status_at(EXPIRES_AT + 1), grace(GraceReason::Expiry));
    assert_eq!(
        status_at(EXPIRES_AT + DAY_MS),
        grace(GraceReason::Expiry),
        "J+1"
    );
    assert_eq!(status_at(GRACE_END), grace(GraceReason::Expiry), "J+30");
    assert!(!status_at(GRACE_END).enterprise_features_locked());
}

#[test]
fn expired_after_j_plus_thirty() {
    let expired = LicenseStatus::Expired {
        expired_at_unix_ms: GRACE_END,
    };
    assert_eq!(status_at(GRACE_END + 1), expired);
    assert_eq!(status_at(EXPIRES_AT + 31 * DAY_MS), expired, "J+31");
    assert!(expired.enterprise_features_locked());
}

#[test]
fn custom_grace_days_move_the_boundary() {
    let mut short = payload(Edition::Pro);
    short.grace_days = 0;
    assert!(matches!(
        evaluate_status(&short, EXPIRES_AT + 1, StatusSignals::default()),
        LicenseStatus::Expired { .. }
    ));
}

#[test]
fn clock_rollback_degrades_valid_license_to_grace() {
    let signals = StatusSignals {
        clock_rollback: true,
        fingerprint_mismatch: false,
    };
    assert_eq!(
        evaluate_status(&payload(Edition::Enterprise), ISSUED_AT + DAY_MS, signals),
        grace(GraceReason::ClockRollback)
    );
}

#[test]
fn clock_before_issue_date_counts_as_rollback() {
    assert_eq!(status_at(ISSUED_AT - 1), grace(GraceReason::ClockRollback));
}

#[test]
fn fingerprint_mismatch_degrades_to_grace() {
    let signals = StatusSignals {
        clock_rollback: false,
        fingerprint_mismatch: true,
    };
    assert_eq!(
        evaluate_status(&payload(Edition::Enterprise), ISSUED_AT + DAY_MS, signals),
        grace(GraceReason::FingerprintMismatch)
    );
}

#[test]
fn precedence_is_expired_then_expiry_then_rollback_then_fingerprint() {
    let both = StatusSignals {
        clock_rollback: true,
        fingerprint_mismatch: true,
    };
    let license = payload(Edition::Enterprise);
    assert_eq!(
        evaluate_status(&license, ISSUED_AT + DAY_MS, both),
        grace(GraceReason::ClockRollback)
    );
    assert_eq!(
        evaluate_status(&license, EXPIRES_AT + 1, both),
        grace(GraceReason::Expiry)
    );
    assert!(matches!(
        evaluate_status(&license, GRACE_END + 1, both),
        LicenseStatus::Expired { .. }
    ));
}
