//! Monotonic high-water mark and rollback detection tests.

// Rust guideline compliant 2026-12-11

use zetik_license::{
    ClockGuard, ClockRollback, DEFAULT_CLOCK_DRIFT_TOLERANCE_MS, LicenseClock, SystemLicenseClock,
};

const T0: i64 = 1_800_000_000_000;

#[test]
fn forward_time_moves_the_mark_without_rollback() {
    let mut guard = ClockGuard::new(None);
    let first = guard.observe(T0);
    assert_eq!(first.trusted_now_unix_ms, T0);
    assert_eq!(first.rollback, None);
    let second = guard.observe(T0 + 1_000);
    assert_eq!(second.trusted_now_unix_ms, T0 + 1_000);
    assert_eq!(guard.high_water_unix_ms(), Some(T0 + 1_000));
}

#[test]
fn drift_within_tolerance_is_not_a_rollback() {
    assert_eq!(DEFAULT_CLOCK_DRIFT_TOLERANCE_MS, 300_000);
    let mut guard = ClockGuard::new(Some(T0));
    let reading = guard.observe(T0 - DEFAULT_CLOCK_DRIFT_TOLERANCE_MS);
    assert_eq!(reading.rollback, None);
    assert_eq!(
        reading.trusted_now_unix_ms, T0,
        "trusted time never goes back"
    );
}

#[test]
fn drift_beyond_tolerance_is_a_rollback_and_mark_holds() {
    let mut guard = ClockGuard::new(Some(T0));
    let observed = T0 - DEFAULT_CLOCK_DRIFT_TOLERANCE_MS - 1;
    let reading = guard.observe(observed);
    assert_eq!(
        reading.rollback,
        Some(ClockRollback {
            observed_unix_ms: observed,
            high_water_unix_ms: T0,
        })
    );
    assert_eq!(reading.trusted_now_unix_ms, T0);
    assert_eq!(guard.high_water_unix_ms(), Some(T0));
}

#[test]
fn rollback_clears_once_the_clock_catches_up() {
    let mut guard = ClockGuard::new(Some(T0));
    assert!(
        guard
            .observe(T0 - 10 * DEFAULT_CLOCK_DRIFT_TOLERANCE_MS)
            .rollback
            .is_some()
    );
    assert_eq!(guard.observe(T0 + 1).rollback, None);
}

#[test]
fn ledger_anchor_raises_the_mark_but_never_lowers_it() {
    let mut guard = ClockGuard::new(Some(T0));
    guard.anchor(T0 + 3_600_000);
    assert_eq!(guard.high_water_unix_ms(), Some(T0 + 3_600_000));
    guard.anchor(T0);
    assert_eq!(guard.high_water_unix_ms(), Some(T0 + 3_600_000));
    assert!(guard.observe(T0).rollback.is_some());
}

#[test]
fn custom_tolerance_applies_and_negative_clamps_to_zero() {
    let mut strict = ClockGuard::new(Some(T0)).with_tolerance(-5);
    assert!(strict.observe(T0 - 1).rollback.is_some());
    let mut loose = ClockGuard::new(Some(T0)).with_tolerance(60_000_000);
    assert!(loose.observe(T0 - 59_000_000).rollback.is_none());
}

#[test]
fn system_clock_reports_a_post_2024_time() {
    assert!(SystemLicenseClock.now_unix_ms() > 1_704_067_200_000);
}
