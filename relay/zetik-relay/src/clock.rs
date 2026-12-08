//! Monotonic millisecond clock abstraction for deterministic relay TTL and rate-limit tests.

// Rust guideline compliant 2026-12-08

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Clock source supplying Unix epoch milliseconds for relay expirations and rate limits.
pub trait RelayClock: Send + Sync {
    /// Returns the current Unix timestamp in milliseconds.
    fn now_ms(&self) -> i64;
}

/// Wall-clock [`RelayClock`] backed by [`SystemTime`].
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemRelayClock;

impl RelayClock for SystemRelayClock {
    fn now_ms(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .unwrap_or(0)
    }
}

/// Deterministic controllable [`RelayClock`] for unit and integration tests.
#[derive(Debug)]
pub struct ManualRelayClock {
    now_ms: AtomicI64,
}

impl ManualRelayClock {
    /// Creates a manual clock initialized to `initial_ms`.
    #[must_use]
    pub const fn new(initial_ms: i64) -> Self {
        Self {
            now_ms: AtomicI64::new(initial_ms),
        }
    }

    /// Advances the clock forward by `delta_ms` milliseconds.
    pub fn advance_ms(&self, delta_ms: i64) {
        self.now_ms.fetch_add(delta_ms, Ordering::SeqCst);
    }
}

impl RelayClock for ManualRelayClock {
    fn now_ms(&self) -> i64 {
        self.now_ms.load(Ordering::SeqCst)
    }
}
