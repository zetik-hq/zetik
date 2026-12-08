//! Deterministic integer-milligram virtual scale simulator and weight API contract.

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;

/// Canonical mass unit returned by `GET /api/v1/scales/{scale_id}/weight`.
pub const SCALE_WEIGHT_UNIT: &str = "mg";

/// Maximum permitted `scale_id` path length in bytes.
const MAX_SCALE_ID_LEN: usize = 64;

/// Minimum simulated net weight in milligrams (500 g).
const BASE_VIRTUAL_WEIGHT_MG: i64 = 500_000;

/// Step increment in milligrams used for deterministic virtual scale hashing (10 g).
const VIRTUAL_WEIGHT_STEP_MG: i64 = 10_000;

/// Number of distinct deterministic weight buckets (covers 500 g .. 25.49 kg).
const VIRTUAL_WEIGHT_BUCKETS: u64 = 2_500;

/// Default container tare in milligrams (250 g).
const BASE_VIRTUAL_TARE_MG: i64 = 250_000;

/// Step increment in milligrams for deterministic tare buckets (50 g).
const VIRTUAL_TARE_STEP_MG: i64 = 50_000;

/// Number of distinct deterministic tare buckets (250 g .. 700 g).
const VIRTUAL_TARE_BUCKETS: u64 = 10;

/// Deterministic override reading for a named virtual industrial scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VirtualScaleReading {
    /// Net weight reading in integer milligrams.
    pub weight_mg: i64,
    /// Active tare offset in integer milligrams.
    pub tare_mg: i64,
    /// Whether the scale load cell has stabilized.
    pub stable: bool,
}

/// Stabilized weight telemetry returned by `GET /api/v1/scales/{scale_id}/weight`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScaleWeightSnapshot {
    /// Logical identifier of the queried industrial scale.
    pub scale_id: String,
    /// Net weight reading in integer milligrams (zero floating-point arithmetic).
    pub weight_mg: i64,
    /// Canonical unit string (`"mg"`).
    pub unit: String,
    /// Whether the load cell reading is stabilized.
    pub stable: bool,
    /// Active tare weight in integer milligrams.
    pub tare_mg: i64,
    /// UTC RFC 3339 timestamp when the reading was captured.
    pub timestamp_utc: String,
}

/// Evaluates a deterministic virtual scale snapshot for `scale_id` at `now_unix_ms`.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if `scale_id` is empty, exceeds 64 bytes, or
/// contains characters outside `[A-Za-z0-9._-]`.
pub fn read_virtual_scale_weight(
    scale_id: &str,
    overrides: &BTreeMap<String, VirtualScaleReading>,
    now_unix_ms: i64,
) -> Result<ScaleWeightSnapshot, EdgeError> {
    let trimmed = scale_id.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_SCALE_ID_LEN
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(EdgeError::BadRequest(format!(
            "invalid scale_id `{trimmed}`: must be 1..={MAX_SCALE_ID_LEN} ASCII characters in [A-Za-z0-9._-]"
        )));
    }

    let reading = if let Some(configured) = overrides.get(trimmed) {
        *configured
    } else {
        deterministic_reading_for(trimmed)
    };

    Ok(ScaleWeightSnapshot {
        scale_id: trimmed.to_owned(),
        weight_mg: reading.weight_mg,
        unit: SCALE_WEIGHT_UNIT.to_owned(),
        stable: reading.stable,
        tare_mg: reading.tare_mg,
        timestamp_utc: format_unix_ms_rfc3339(now_unix_ms),
    })
}

/// FNV-1a 64-bit hash to derive a stable, repeatable integer-milligram reading per scale ID.
fn deterministic_reading_for(scale_id: &str) -> VirtualScaleReading {
    const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;

    let mut hash = FNV_OFFSET_BASIS;
    for byte in scale_id.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }

    let weight_bucket = i64::try_from(hash % VIRTUAL_WEIGHT_BUCKETS).unwrap_or(0);
    let tare_bucket = i64::try_from((hash >> 16) % VIRTUAL_TARE_BUCKETS).unwrap_or(0);

    VirtualScaleReading {
        weight_mg: BASE_VIRTUAL_WEIGHT_MG + weight_bucket * VIRTUAL_WEIGHT_STEP_MG,
        tare_mg: BASE_VIRTUAL_TARE_MG + tare_bucket * VIRTUAL_TARE_STEP_MG,
        stable: true,
    }
}
