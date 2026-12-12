//! Monotonic clock guard: a persisted high-water mark that detects wall-clock rollback
//! and bounds forward spikes by elapsed monotonic time.

// Rust guideline compliant 2026-12-11

use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Default tolerated drift before a rollback or forward jump is reported (5 minutes).
pub const DEFAULT_CLOCK_DRIFT_TOLERANCE_MS: i64 = 300_000;

/// Source of wall-clock and monotonic time for license evaluation.
pub trait LicenseClock: std::fmt::Debug + Send + Sync {
    /// Returns the current wall-clock time in Unix milliseconds.
    fn now_unix_ms(&self) -> i64;

    /// Returns a monotonic reading in milliseconds from an arbitrary origin.
    ///
    /// It must never go back within one process. [`ClockGuard`] uses it to bound how
    /// far the wall clock may move the high-water mark forward.
    fn monotonic_ms(&self) -> i64;
}

/// Wall clock backed by [`SystemTime`], monotonic time backed by [`Instant`].
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemLicenseClock;

impl LicenseClock for SystemLicenseClock {
    fn now_unix_ms(&self) -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(elapsed) => i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX),
            Err(_) => 0,
        }
    }

    fn monotonic_ms(&self) -> i64 {
        static ORIGIN: OnceLock<Instant> = OnceLock::new();
        let origin = ORIGIN.get_or_init(Instant::now);
        i64::try_from(origin.elapsed().as_millis()).unwrap_or(i64::MAX)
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

/// Details of a wall-clock reading that ran ahead of elapsed monotonic time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockForwardJump {
    /// Wall-clock reading that triggered the detection, in Unix milliseconds.
    pub observed_unix_ms: i64,
    /// High-water mark kept instead of the reading, in Unix milliseconds.
    pub high_water_unix_ms: i64,
}

/// Result of one [`ClockGuard::observe`] call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockReading {
    /// Time to use for license evaluation: never earlier than the high-water mark.
    pub trusted_now_unix_ms: i64,
    /// Present when the wall clock fell behind the mark by more than the tolerance.
    pub rollback: Option<ClockRollback>,
    /// Present when the wall clock ran ahead of elapsed monotonic time by more than
    /// the tolerance; the mark then follows monotonic time, not the reading.
    pub forward_jump: Option<ClockForwardJump>,
}

/// Tracks the latest trusted instant so a rolled-back clock cannot extend a license.
///
/// The mark only moves forward. Persist [`ClockGuard::high_water_unix_ms`] after each
/// observation and feed print-ledger timestamps through [`ClockGuard::anchor`].
///
/// Within one process the mark advances at most by the elapsed monotonic time plus
/// the tolerance, so a transient forward spike cannot persist a far-future mark. The
/// first observation after construction has no monotonic reference and trusts the
/// wall clock, since downtime is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockGuard {
    high_water_unix_ms: Option<i64>,
    tolerance_ms: i64,
    /// `(monotonic_ms, mark)` at the last trusted wall-clock reading.
    reference: Option<(i64, i64)>,
}

impl ClockGuard {
    /// Creates a guard from the persisted mark, with the default tolerance.
    #[must_use]
    pub const fn new(persisted_high_water_unix_ms: Option<i64>) -> Self {
        Self {
            high_water_unix_ms: persisted_high_water_unix_ms,
            tolerance_ms: DEFAULT_CLOCK_DRIFT_TOLERANCE_MS,
            reference: None,
        }
    }

    /// Returns a copy that tolerates `tolerance_ms` of drift (negative means 0).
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
        let previous = self.high_water_unix_ms;
        self.raise(trusted_unix_ms);
        if let (Some(before), Some(after), Some((monotonic, mark))) =
            (previous, self.high_water_unix_ms, self.reference)
        {
            self.reference = Some((monotonic, mark.saturating_add(after - before)));
        }
    }

    /// Records a wall-clock reading taken at `monotonic_ms` and returns the time to trust.
    ///
    /// `monotonic_ms` comes from [`LicenseClock::monotonic_ms`] on the same clock for
    /// every call.
    pub fn observe(&mut self, wall_unix_ms: i64, monotonic_ms: i64) -> ClockReading {
        let rollback = self.high_water_unix_ms.and_then(|mark| {
            (wall_unix_ms < mark.saturating_sub(self.tolerance_ms)).then_some(ClockRollback {
                observed_unix_ms: wall_unix_ms,
                high_water_unix_ms: mark,
            })
        });
        let forward_jump = self.bounded_mark(monotonic_ms).and_then(|bound| {
            (wall_unix_ms > bound.saturating_add(self.tolerance_ms)).then_some(ClockForwardJump {
                observed_unix_ms: wall_unix_ms,
                high_water_unix_ms: bound,
            })
        });
        if let Some(jump) = forward_jump {
            self.raise(jump.high_water_unix_ms);
        } else {
            let before = self.high_water_unix_ms;
            self.raise(wall_unix_ms);
            if self.reference.is_none() || before != self.high_water_unix_ms {
                self.reference = self.high_water_unix_ms.map(|mark| (monotonic_ms, mark));
            }
        }
        ClockReading {
            trusted_now_unix_ms: self.high_water_unix_ms.unwrap_or(wall_unix_ms),
            rollback,
            forward_jump,
        }
    }

    /// Latest time the monotonic clock vouches for, or `None` without a reference.
    fn bounded_mark(&self, monotonic_ms: i64) -> Option<i64> {
        let (reference_monotonic, reference_mark) = self.reference?;
        let elapsed = monotonic_ms.saturating_sub(reference_monotonic).max(0);
        let ticked = reference_mark.saturating_add(elapsed);
        Some(
            self.high_water_unix_ms
                .map_or(ticked, |mark| mark.max(ticked)),
        )
    }

    fn raise(&mut self, candidate: i64) {
        self.high_water_unix_ms = Some(match self.high_water_unix_ms {
            Some(mark) => mark.max(candidate),
            None => candidate,
        });
    }
}
