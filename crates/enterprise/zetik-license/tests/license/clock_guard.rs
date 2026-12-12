//! Monotonic high-water mark and rollback detection tests.

// Rust guideline compliant 2026-12-11

use zetik_license::{
    ClockForwardJump, ClockGuard, ClockRollback, DEFAULT_CLOCK_DRIFT_TOLERANCE_MS, LicenseClock,
    SystemLicenseClock,
};

const T0: i64 = 1_800_000_000_000;

#[test]
fn forward_time_moves_the_mark_without_rollback() {
    let mut guard = ClockGuard::new(None);
    let first = guard.observe(T0, 0);
    assert_eq!(first.trusted_now_unix_ms, T0);
    assert_eq!(first.rollback, None);
    let second = guard.observe(T0 + 1_000, 1_000);
    assert_eq!(second.trusted_now_unix_ms, T0 + 1_000);
    assert_eq!(guard.high_water_unix_ms(), Some(T0 + 1_000));
}

#[test]
fn drift_within_tolerance_is_not_a_rollback() {
    assert_eq!(DEFAULT_CLOCK_DRIFT_TOLERANCE_MS, 300_000);
    let mut guard = ClockGuard::new(Some(T0));
    let reading = guard.observe(T0 - DEFAULT_CLOCK_DRIFT_TOLERANCE_MS, 0);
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
    let reading = guard.observe(observed, 0);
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
            .observe(T0 - 10 * DEFAULT_CLOCK_DRIFT_TOLERANCE_MS, 0)
            .rollback
            .is_some()
    );
    assert_eq!(guard.observe(T0 + 1, 1_000).rollback, None);
}

#[test]
fn ledger_anchor_raises_the_mark_but_never_lowers_it() {
    let mut guard = ClockGuard::new(Some(T0));
    guard.anchor(T0 + 3_600_000);
    assert_eq!(guard.high_water_unix_ms(), Some(T0 + 3_600_000));
    guard.anchor(T0);
    assert_eq!(guard.high_water_unix_ms(), Some(T0 + 3_600_000));
    assert!(guard.observe(T0, 0).rollback.is_some());
}

#[test]
fn custom_tolerance_applies_and_negative_clamps_to_zero() {
    let mut strict = ClockGuard::new(Some(T0)).with_tolerance(-5);
    assert!(strict.observe(T0 - 1, 0).rollback.is_some());
    let mut loose = ClockGuard::new(Some(T0)).with_tolerance(60_000_000);
    assert!(loose.observe(T0 - 59_000_000, 0).rollback.is_none());
}

#[test]
fn system_clock_reports_a_post_2024_time() {
    assert!(SystemLicenseClock.now_unix_ms() > 1_704_067_200_000);
}

#[test]
fn system_clock_monotonic_reading_never_goes_back() {
    let first = SystemLicenseClock.monotonic_ms();
    let second = SystemLicenseClock.monotonic_ms();
    assert!(first >= 0);
    assert!(second >= first);
}

const TEN_YEARS_MS: i64 = 10 * 365 * 24 * 3_600_000;

#[test]
fn forward_spike_is_bounded_by_monotonic_elapsed_and_reported() {
    let mut guard = ClockGuard::new(None);
    let _ = guard.observe(T0, 0);
    let spike = T0 + TEN_YEARS_MS;

    let reading = guard.observe(spike, 60_000);

    assert_eq!(
        reading.forward_jump,
        Some(ClockForwardJump {
            observed_unix_ms: spike,
            high_water_unix_ms: T0 + 60_000,
        })
    );
    assert_eq!(reading.trusted_now_unix_ms, T0 + 60_000);
    assert_eq!(guard.high_water_unix_ms(), Some(T0 + 60_000));

    let held = guard.observe(spike, 120_000);
    assert_eq!(
        held.trusted_now_unix_ms,
        T0 + 120_000,
        "trusted time keeps ticking"
    );
    assert!(held.forward_jump.is_some());

    let corrected = guard.observe(T0 + 180_000, 180_000);
    assert_eq!(corrected.forward_jump, None);
    assert_eq!(
        corrected.rollback, None,
        "the spike left no rollback behind"
    );
    assert_eq!(guard.high_water_unix_ms(), Some(T0 + 180_000));
}

#[test]
fn forward_step_within_elapsed_plus_tolerance_is_trusted() {
    let mut guard = ClockGuard::new(None);
    let _ = guard.observe(T0, 0);
    let wall = T0 + 60_000 + DEFAULT_CLOCK_DRIFT_TOLERANCE_MS;

    let reading = guard.observe(wall, 60_000);

    assert_eq!(reading.forward_jump, None);
    assert_eq!(guard.high_water_unix_ms(), Some(wall));
    let beyond = wall + 1 + DEFAULT_CLOCK_DRIFT_TOLERANCE_MS + 1;
    assert!(guard.observe(beyond, 60_001).forward_jump.is_some());
}

#[test]
fn clock_corrected_after_a_rollback_is_not_a_forward_jump() {
    let mut guard = ClockGuard::new(None);
    let _ = guard.observe(T0, 0);
    assert!(guard.observe(T0 - 3_600_000, 60_000).rollback.is_some());

    let reading = guard.observe(T0 + 7_200_000, 7_200_000);

    assert_eq!(reading.forward_jump, None);
    assert_eq!(reading.rollback, None);
    assert_eq!(guard.high_water_unix_ms(), Some(T0 + 7_200_000));
}

#[test]
fn first_observation_after_restart_trusts_the_wall_clock() {
    let mut guard = ClockGuard::new(Some(T0));
    let after_downtime = T0 + 3 * 24 * 3_600_000;

    let reading = guard.observe(after_downtime, 0);

    assert_eq!(reading.forward_jump, None);
    assert_eq!(guard.high_water_unix_ms(), Some(after_downtime));
}

#[test]
fn ledger_anchor_moves_the_forward_bound_with_the_mark() {
    let mut guard = ClockGuard::new(None);
    let _ = guard.observe(T0, 0);
    guard.anchor(T0 + 3_600_000);

    let reading = guard.observe(T0 + 3_600_000 + 60_000, 60_000);

    assert_eq!(reading.forward_jump, None);
    assert_eq!(guard.high_water_unix_ms(), Some(T0 + 3_660_000));
}
