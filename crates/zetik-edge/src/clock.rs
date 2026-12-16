//! Mockable clock abstraction for deterministic timestamps and seal scheduling.

// Rust guideline compliant 2026-12-08

use std::fmt::Debug;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds per second.
const MS_PER_SEC: i64 = 1_000;
/// Seconds per day (UTC, ignoring leap seconds per POSIX/RFC 3339).
const SECS_PER_DAY: i64 = 86_400;
/// Days between 0000-03-01 and 1970-01-01 (Howard Hinnant civil-from-days algorithm).
const CIVIL_EPOCH_OFFSET_DAYS: i64 = 719_468;
/// Days in one 400-year Gregorian era.
const DAYS_PER_ERA: i64 = 146_097;

/// Wall-clock time source used for ledger timestamps and periodic seals.
pub trait Clock: Debug + Send + Sync {
    /// Returns current UTC Unix timestamp in milliseconds.
    fn now_unix_ms(&self) -> i64;
}

/// System wall-clock implementation backed by [`SystemTime`].
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_unix_ms(&self) -> i64 {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
    }
}

/// Deterministic clock with manually controlled UTC Unix milliseconds.
#[derive(Debug, Clone)]
pub struct ManualClock {
    now_ms: Arc<AtomicI64>,
}

impl ManualClock {
    /// Creates a manual clock initialized to `initial_unix_ms`.
    #[must_use]
    pub fn new(initial_unix_ms: i64) -> Self {
        Self {
            now_ms: Arc::new(AtomicI64::new(initial_unix_ms)),
        }
    }

    /// Advances the clock by `delta_ms` milliseconds.
    pub fn advance_ms(&self, delta_ms: i64) {
        self.now_ms.fetch_add(delta_ms, Ordering::SeqCst);
    }

    /// Advances the clock by `delta_secs` seconds.
    pub fn advance_secs(&self, delta_secs: i64) {
        self.advance_ms(delta_secs.saturating_mul(MS_PER_SEC));
    }

    /// Sets the clock to an explicit UTC Unix timestamp in milliseconds.
    pub fn set_ms(&self, unix_ms: i64) {
        self.now_ms.store(unix_ms, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now_unix_ms(&self) -> i64 {
        self.now_ms.load(Ordering::SeqCst)
    }
}

/// Formats UTC Unix milliseconds as an RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SS.mmmZ`).
#[must_use]
pub fn format_unix_ms_rfc3339(unix_ms: i64) -> String {
    let total_secs = unix_ms.div_euclid(MS_PER_SEC);
    let millis = unix_ms.rem_euclid(MS_PER_SEC);
    let days = total_secs.div_euclid(SECS_PER_DAY);
    let secs_of_day = total_secs.rem_euclid(SECS_PER_DAY);

    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Converts days since 1970-01-01 to Gregorian `(year, month, day)` using Howard Hinnant's algorithm.
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + CIVIL_EPOCH_OFFSET_DAYS;
    let era = if z >= 0 { z } else { z - (DAYS_PER_ERA - 1) } / DAYS_PER_ERA;
    let doe = u64::try_from(z - era * DAYS_PER_ERA).unwrap_or(0);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = i64::try_from(yoe).unwrap_or(0) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    let month = u32::try_from(m).unwrap_or(1);
    let day = u32::try_from(d).unwrap_or(1);
    (year, month, day)
}
