//! Monotonic clock guard: a persisted high-water mark that detects wall-clock rollback.

// Rust guideline compliant 2026-12-11

use std::time::{SystemTime, UNIX_EPOCH};

/// Default tolerated backward drift before a rollback is reported (5 minutes).
pub const DEFAULT_CLOCK_DRIFT_TOLERANCE_MS: i64 = 300_000;

/// Source of wall-clock time for license evaluation.
pub trait LicenseClock: std::fmt::Debug + Send + Sync {
    /// Returns the current wall-clock time in Unix milliseconds.
    fn now_unix_ms(&self) -> i64;
}

/// Wall clock backed by [`SystemTime`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemLicenseClock;

impl LicenseClock for SystemLicenseClock {
    fn now_unix_ms(&self) -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(elapsed) => i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX),
            Err(_) => 0,
        }
    }
}

/// Details of a detected backward clock jump.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockRollback {
    /// Wall-clock reading that triggered the detection, in Unix milliseconds.
    pub observed_unix_ms: i64,
    /// High-water mark at detection time, in Unix milliseconds.
    pub high_water_unix_ms: i64,
}

/// Result of one [`ClockGuard::observe`] call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockReading {
    /// Time to use for license evaluation: never earlier than the high-water mark.
    pub trusted_now_unix_ms: i64,
    /// Present when the wall clock fell behind the mark by more than the tolerance.
    pub rollback: Option<ClockRollback>,
}

/// Tracks the latest trusted instant so a rolled-back clock cannot extend a license.
///
/// The mark only moves forward. Persist [`ClockGuard::high_water_unix_ms`] after each
/// observation and feed print-ledger timestamps through [`ClockGuard::anchor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockGuard {
    high_water_unix_ms: Option<i64>,
    tolerance_ms: i64,
}

impl ClockGuard {
    /// Creates a guard from the persisted mark, with the default tolerance.
    #[must_use]
    pub const fn new(persisted_high_water_unix_ms: Option<i64>) -> Self {
        Self {
            high_water_unix_ms: persisted_high_water_unix_ms,
            tolerance_ms: DEFAULT_CLOCK_DRIFT_TOLERANCE_MS,
        }
    }

    /// Returns a copy that tolerates `tolerance_ms` of backward drift (negative means 0).
    #[must_use]
    pub const fn with_tolerance(mut self, tolerance_ms: i64) -> Self {
        self.tolerance_ms = if tolerance_ms < 0 { 0 } else { tolerance_ms };
        self
    }

    /// Returns the current high-water mark, for persistence.
    #[must_use]
    pub const fn high_water_unix_ms(&self) -> Option<i64> {
        self.high_water_unix_ms
    }

    /// Raises the mark to a trusted external timestamp such as the newest ledger row.
    pub fn anchor(&mut self, trusted_unix_ms: i64) {
        self.raise(trusted_unix_ms);
    }

    /// Records a wall-clock reading and returns the time to trust.
    pub fn observe(&mut self, wall_unix_ms: i64) -> ClockReading {
        let rollback = self.high_water_unix_ms.and_then(|mark| {
            (wall_unix_ms < mark.saturating_sub(self.tolerance_ms)).then_some(ClockRollback {
                observed_unix_ms: wall_unix_ms,
                high_water_unix_ms: mark,
            })
        });
        self.raise(wall_unix_ms);
        ClockReading {
            trusted_now_unix_ms: self.high_water_unix_ms.unwrap_or(wall_unix_ms),
            rollback,
        }
    }

    fn raise(&mut self, candidate: i64) {
        self.high_water_unix_ms = Some(match self.high_water_unix_ms {
            Some(mark) => mark.max(candidate),
            None => candidate,
        });
    }
}
