//! Certified industrial scale drivers and zero-float integer-milligram metrology.

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

// Rust guideline compliant 2026-10-09

pub(crate) mod manager;
pub mod protocol;
mod store;
pub(crate) mod transport;

use std::collections::BTreeMap;
use std::fmt::{Display, Formatter};

use serde::{Deserialize, Serialize};

use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;

#[doc(inline)]
pub use protocol::{
    ParsedScaleFrame, encode_poll_command, encode_scale_command, parse_decimal_to_mg,
    parse_scale_frame,
};

/// Canonical mass unit returned by `GET /api/v1/scales/{scale_id}/weight`.
pub const SCALE_WEIGHT_UNIT: &str = "mg";

/// Maximum permitted `scale_id` path length in bytes.
pub const MAX_SCALE_ID_LEN: usize = 64;

/// Default RS-232/USB-Serial baud rate for industrial scales (9600 bps).
pub const DEFAULT_SCALE_BAUD_RATE: u32 = 9_600;

/// Default serial data bits (8N1).
pub const DEFAULT_SCALE_DATA_BITS: u8 = 8;

/// Default serial stop bits (8N1).
pub const DEFAULT_SCALE_STOP_BITS: u8 = 1;

/// Default scale polling interval in milliseconds (250 ms = 4 Hz).
pub const DEFAULT_SCALE_POLL_INTERVAL_MS: u64 = 250;

/// Minimum allowed scale polling interval in milliseconds (20 ms = 50 Hz).
pub const MIN_SCALE_POLL_INTERVAL_MS: u64 = 20;

/// Maximum allowed scale polling interval in milliseconds (60 seconds).
pub const MAX_SCALE_POLL_INTERVAL_MS: u64 = 60_000;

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

/// Supported certified industrial scale wire protocols.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScaleProtocol {
    /// Mettler Toledo Standard Interface Command Set (MT-SICS).
    MettlerToledoSics,
    /// Ohaus Defender/Valor/Ranger ASCII weight frames.
    Ohaus,
    /// Sartorius Balance Interface (SBI) 16/22-byte frames.
    Sartorius,
    /// Precia Molen industrial weight frames.
    PreciaMolen,
    /// Deterministic virtual scale simulator.
    Virtual,
}

impl ScaleProtocol {
    /// Returns the canonical database and API string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MettlerToledoSics => "METTLER_TOLEDO_SICS",
            Self::Ohaus => "OHAUS",
            Self::Sartorius => "SARTORIUS",
            Self::PreciaMolen => "PRECIA_MOLEN",
            Self::Virtual => "VIRTUAL",
        }
    }

    /// Parses a scale protocol identifier string.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if the protocol identifier is unrecognized.
    pub fn parse(raw: &str) -> Result<Self, EdgeError> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "METTLER_TOLEDO_SICS" => Ok(Self::MettlerToledoSics),
            "OHAUS" => Ok(Self::Ohaus),
            "SARTORIUS" => Ok(Self::Sartorius),
            "PRECIA_MOLEN" => Ok(Self::PreciaMolen),
            "VIRTUAL" => Ok(Self::Virtual),
            other => Err(EdgeError::BadRequest(format!(
                "unsupported scale protocol `{other}`"
            ))),
        }
    }
}

impl Display for ScaleProtocol {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Physical transport layer connecting `zetik-edge` to a scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScaleTransportType {
    /// Raw TCP socket (IP scale or serial-to-Ethernet gateway).
    Tcp,
    /// Local RS-232 or USB-Serial TTY device (`/dev/ttyS*`, `/dev/ttyUSB*`, `/dev/ttyACM*`).
    Serial,
    /// Deterministic in-process virtual scale.
    Virtual,
}

impl ScaleTransportType {
    /// Returns the canonical database and API string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "TCP",
            Self::Serial => "SERIAL",
            Self::Virtual => "VIRTUAL",
        }
    }

    /// Parses a transport type string (`"TCP"`, `"SERIAL"`, `"VIRTUAL"`).
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if the transport type is unrecognized.
    pub fn parse(raw: &str) -> Result<Self, EdgeError> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "TCP" => Ok(Self::Tcp),
            "SERIAL" => Ok(Self::Serial),
            "VIRTUAL" => Ok(Self::Virtual),
            other => Err(EdgeError::BadRequest(format!(
                "unsupported scale transport `{other}`"
            ))),
        }
    }
}

impl Display for ScaleTransportType {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Serial port parity configuration for RS-232/USB-Serial scales.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SerialParity {
    /// No parity bit (`N`).
    None,
    /// Even parity bit (`E`).
    Even,
    /// Odd parity bit (`O`).
    Odd,
}

impl SerialParity {
    /// Returns the canonical database and API string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Even => "EVEN",
            Self::Odd => "ODD",
        }
    }

    /// Parses a parity string (`"NONE"`, `"EVEN"`, `"ODD"`).
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if the parity value is unsupported.
    pub fn parse(raw: &str) -> Result<Self, EdgeError> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "NONE" | "N" => Ok(Self::None),
            "EVEN" | "E" => Ok(Self::Even),
            "ODD" | "O" => Ok(Self::Odd),
            other => Err(EdgeError::BadRequest(format!(
                "unsupported serial parity `{other}`"
            ))),
        }
    }
}

impl Display for SerialParity {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Explicit metrological hardware status for a scale snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScaleStatus {
    /// Scale reading is valid and stabilized.
    Ok,
    /// Load cell is in motion and reading is unstable.
    Motion,
    /// Applied load exceeds the scale maximum capacity.
    Overload,
    /// Applied load is below the scale minimum range.
    Underload,
    /// Scale transport is disconnected or unreachable.
    Disconnected,
}

/// Active metrological command sent to an industrial scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ScaleCommand {
    /// Active Tare (`T`) command; disabled by default for OIML/MID compliance.
    Tare,
    /// Active Zero (`Z`) command; disabled by default for OIML/MID compliance.
    Zero,
}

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

/// Metrological weight telemetry returned by scale APIs and SSE events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScaleWeightSnapshot {
    /// Logical identifier of the queried industrial scale.
    pub scale_id: String,
    /// Net weight reading in integer milligrams (backward-compatible alias for `net_mg`).
    pub weight_mg: i64,
    /// Gross weight reading in integer milligrams.
    pub gross_mg: i64,
    /// Active tare weight in integer milligrams.
    pub tare_mg: i64,
    /// Net weight reading in integer milligrams.
    pub net_mg: i64,
    /// Canonical unit string (`"mg"`).
    pub unit: String,
    /// Raw unit string reported by the scale frame (e.g. `"g"`, `"kg"`, `"lb"`).
    pub unit_raw: String,
    /// Whether the load cell reading is stabilized.
    pub stable: bool,
    /// Explicit metrological hardware status.
    pub status: ScaleStatus,
    /// UTC RFC 3339 timestamp when the reading was captured.
    pub timestamp_utc: String,
}

impl ScaleWeightSnapshot {
    /// Builds a `DISCONNECTED` snapshot preserving `scale_id` and timestamp.
    #[must_use]
    pub fn disconnected(scale_id: impl Into<String>, now_unix_ms: i64) -> Self {
        Self {
            scale_id: scale_id.into(),
            weight_mg: 0,
            gross_mg: 0,
            tare_mg: 0,
            net_mg: 0,
            unit: SCALE_WEIGHT_UNIT.to_owned(),
            unit_raw: SCALE_WEIGHT_UNIT.to_owned(),
            stable: false,
            status: ScaleStatus::Disconnected,
            timestamp_utc: format_unix_ms_rfc3339(now_unix_ms),
        }
    }
}

/// Live health and diagnostic report for a configured scale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScaleHealthDiagnostic {
    /// Logical identifier of the configured scale.
    pub scale_id: String,
    /// Whether the underlying transport is currently connected.
    pub connected: bool,
    /// Current metrological status of the scale.
    pub status: ScaleStatus,
    /// Latest weight snapshot when available.
    pub last_reading: Option<ScaleWeightSnapshot>,
    /// Most recent transport or protocol error message.
    pub last_error: Option<String>,
    /// Actionable Linux serial permission hint when `PermissionDenied` occurs.
    pub permission_hint: Option<String>,
    /// Total number of transport reconnection attempts performed.
    pub reconnect_count: u64,
    /// Total number of valid wire frames parsed since startup.
    pub frames_parsed: u64,
    /// Total number of malformed frames encountered since startup.
    pub parse_errors: u64,
}

/// Persisted industrial scale configuration stored in `edge_scales`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeScaleRecord {
    /// Logical scale identifier (`[A-Za-z0-9._-]`, max 64 chars).
    pub id: String,
    /// Unique human-readable scale display name.
    pub name: String,
    /// Wire protocol spoken by the scale.
    pub protocol: ScaleProtocol,
    /// Physical transport type (`TCP`, `SERIAL`, or `VIRTUAL`).
    pub transport_type: ScaleTransportType,
    /// Target hostname or IP address for `TCP` transport.
    pub host: Option<String>,
    /// Target TCP port for `TCP` transport.
    pub port: Option<u16>,
    /// Local TTY path (e.g. `/dev/ttyUSB0`) for `SERIAL` transport.
    pub device_path: Option<String>,
    /// Serial baud rate in bits per second (default 9600).
    pub baud_rate: u32,
    /// Serial data bits (`5`, `6`, `7`, or `8`, default `8`).
    pub data_bits: u8,
    /// Serial parity mode (default `NONE`).
    pub parity: SerialParity,
    /// Serial stop bits (`1` or `2`, default `1`).
    pub stop_bits: u8,
    /// Polling interval in milliseconds (`20..=60000`, default `250`).
    pub poll_interval_ms: u64,
    /// Whether remote Tare (`T`) and Zero (`Z`) commands are enabled (default `false`).
    pub allow_remote_tare_zero: bool,
    /// Whether the background scale driver is active.
    pub enabled: bool,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last-update timestamp.
    pub updated_at: String,
}

/// Input parameters for registering a new scale in `edge_scales`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateScaleInput {
    /// Optional caller-provided scale identifier (generated when omitted).
    #[serde(default)]
    pub id: Option<String>,
    /// Unique human-readable scale display name.
    pub name: String,
    /// Wire protocol spoken by the scale.
    pub protocol: ScaleProtocol,
    /// Physical transport type (`TCP`, `SERIAL`, or `VIRTUAL`).
    pub transport_type: ScaleTransportType,
    /// Target hostname or IP address for `TCP` transport.
    #[serde(default)]
    pub host: Option<String>,
    /// Target TCP port for `TCP` transport.
    #[serde(default)]
    pub port: Option<u16>,
    /// Local TTY path for `SERIAL` transport.
    #[serde(default)]
    pub device_path: Option<String>,
    /// Optional serial baud rate (defaults to `9600`).
    #[serde(default)]
    pub baud_rate: Option<u32>,
    /// Optional serial data bits (defaults to `8`).
    #[serde(default)]
    pub data_bits: Option<u8>,
    /// Optional serial parity (defaults to `NONE`).
    #[serde(default)]
    pub parity: Option<SerialParity>,
    /// Optional serial stop bits (defaults to `1`).
    #[serde(default)]
    pub stop_bits: Option<u8>,
    /// Optional polling interval in milliseconds (defaults to `250`).
    #[serde(default)]
    pub poll_interval_ms: Option<u64>,
    /// Optional opt-in flag for remote Tare/Zero commands (defaults to `false`).
    #[serde(default)]
    pub allow_remote_tare_zero: Option<bool>,
    /// Optional enabled flag (defaults to `true`).
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// Partial update payload for an existing `edge_scales` entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateScaleInput {
    /// Optional updated display name.
    #[serde(default)]
    pub name: Option<String>,
    /// Optional updated wire protocol.
    #[serde(default)]
    pub protocol: Option<ScaleProtocol>,
    /// Optional updated transport type.
    #[serde(default)]
    pub transport_type: Option<ScaleTransportType>,
    /// Optional updated TCP host.
    #[serde(default)]
    pub host: Option<String>,
    /// Optional updated TCP port.
    #[serde(default)]
    pub port: Option<u16>,
    /// Optional updated serial device path.
    #[serde(default)]
    pub device_path: Option<String>,
    /// Optional updated serial baud rate.
    #[serde(default)]
    pub baud_rate: Option<u32>,
    /// Optional updated serial data bits.
    #[serde(default)]
    pub data_bits: Option<u8>,
    /// Optional updated serial parity.
    #[serde(default)]
    pub parity: Option<SerialParity>,
    /// Optional updated serial stop bits.
    #[serde(default)]
    pub stop_bits: Option<u8>,
    /// Optional updated polling interval in milliseconds.
    #[serde(default)]
    pub poll_interval_ms: Option<u64>,
    /// Optional updated opt-in flag for remote Tare/Zero commands.
    #[serde(default)]
    pub allow_remote_tare_zero: Option<bool>,
    /// Optional updated enabled flag.
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// Scale configuration paired with its live health diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScaleWithHealth {
    /// Persisted scale configuration.
    pub scale: EdgeScaleRecord,
    /// Live transport and metrological health diagnostic.
    pub health: ScaleHealthDiagnostic,
}

/// Validates a logical `scale_id` against `[A-Za-z0-9._-]` length bounds.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if `scale_id` is empty, exceeds 64 bytes, or
/// contains disallowed characters.
pub fn validate_scale_id(scale_id: &str) -> Result<&str, EdgeError> {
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
    Ok(trimmed)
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
    let trimmed = validate_scale_id(scale_id)?;

    let reading = if let Some(configured) = overrides.get(trimmed) {
        *configured
    } else {
        deterministic_reading_for(trimmed)
    };

    let status = if reading.stable {
        ScaleStatus::Ok
    } else {
        ScaleStatus::Motion
    };
    let gross_mg = reading.weight_mg.saturating_add(reading.tare_mg);

    Ok(ScaleWeightSnapshot {
        scale_id: trimmed.to_owned(),
        weight_mg: reading.weight_mg,
        gross_mg,
        tare_mg: reading.tare_mg,
        net_mg: reading.weight_mg,
        unit: SCALE_WEIGHT_UNIT.to_owned(),
        unit_raw: SCALE_WEIGHT_UNIT.to_owned(),
        stable: reading.stable,
        status,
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
