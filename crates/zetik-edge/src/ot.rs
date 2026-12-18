//! Neutral OT Bridge ports and DTOs shared by Community and Enterprise builds.
//!
//! The Enterprise `zetik-ot` crate implements [`OtBridgePort`] and the PLC, vision,
//! and inline coder runtimes. This module holds only the vocabulary: ISO print
//! quality grades, the per-line [`VisionEscalationPolicy`], the declarative
//! [`PlcHandshakeProfile`], and the status snapshot the edge serves.
//!
//! All grades are integer tenths (`0..=40`); no float ever crosses this boundary.

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

// Rust guideline compliant 2026-12-13

use std::collections::BTreeMap;
use std::fmt;
use std::num::NonZeroU8;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::EdgeError;

/// Highest ISO grade value in tenths (grade `4.0`).
pub const ISO_GRADE_MAX_TENTHS: u8 = 40;

/// Longest accepted line identifier, in bytes.
pub const MAX_LINE_ID_LEN: usize = 64;

/// Longest accepted protocol address (`NodeId`, register, or metric name), in bytes.
pub const MAX_PLC_ADDRESS_LEN: usize = 256;

/// Largest accepted serialized OT idempotency outcome payload, in bytes.
pub const MAX_OT_IDEMPOTENCY_OUTCOME_BYTES: usize = 16 * 1024;

/// Default number of consecutive `D`/`F` reads before standby failover.
pub const DEFAULT_FAILOVER_AFTER_CONSECUTIVE_FAILURES: u8 = 3;

/// Letter grade of an ISO/IEC 15415 or 15416 print quality read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum IsoGrade {
    /// Grade `A` (4.0): excellent.
    A,
    /// Grade `B` (3.0): good.
    B,
    /// Grade `C` (2.0): acceptable, signals optical drift.
    C,
    /// Grade `D` (1.0): poor, the carton is rejected.
    D,
    /// Grade `F` (0.0): fail, the carton is rejected.
    F,
}

impl IsoGrade {
    /// Returns the nominal grade value in integer tenths (`A` is 40).
    #[must_use]
    pub const fn tenths(self) -> u8 {
        match self {
            Self::A => 40,
            Self::B => 30,
            Self::C => 20,
            Self::D => 10,
            Self::F => 0,
        }
    }

    /// Maps a numeric grade in tenths to its ISO letter band.
    ///
    /// Bands are `A >= 3.5`, `B >= 2.5`, `C >= 1.5`, `D >= 0.5`, else `F`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when `tenths` exceeds 40.
    pub fn from_tenths(tenths: u8) -> Result<Self, EdgeError> {
        match tenths {
            35..=ISO_GRADE_MAX_TENTHS => Ok(Self::A),
            25..=34 => Ok(Self::B),
            15..=24 => Ok(Self::C),
            5..=14 => Ok(Self::D),
            0..=4 => Ok(Self::F),
            _ => Err(EdgeError::BadRequest(format!(
                "ISO grade {tenths} tenths exceeds {ISO_GRADE_MAX_TENTHS}"
            ))),
        }
    }

    /// Returns the letter stored in `printer_endpoints.last_vision_grade`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
            Self::F => "F",
        }
    }

    /// Returns whether this grade rejects the carton (`D` or `F`).
    #[must_use]
    pub const fn is_reject(self) -> bool {
        matches!(self, Self::D | Self::F)
    }

    /// Returns whether this grade raises an optical drift warning (`C`).
    #[must_use]
    pub const fn is_drift_warning(self) -> bool {
        matches!(self, Self::C)
    }
}

impl fmt::Display for IsoGrade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for IsoGrade {
    type Err = EdgeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "A" => Ok(Self::A),
            "B" => Ok(Self::B),
            "C" => Ok(Self::C),
            "D" => Ok(Self::D),
            "F" => Ok(Self::F),
            _ => Err(EdgeError::BadRequest("unknown ISO grade".to_owned())),
        }
    }
}

/// ISO print quality standard a grade report follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IsoStandard {
    /// ISO/IEC 15415: two-dimensional symbols (`DataMatrix`, QR).
    #[serde(rename = "ISO_15415")]
    Iso15415,
    /// ISO/IEC 15416: linear barcodes (GS1-128, EAN).
    #[serde(rename = "ISO_15416")]
    Iso15416,
}

impl IsoStandard {
    /// Returns the wire code of this standard.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Iso15415 => "ISO_15415",
            Self::Iso15416 => "ISO_15416",
        }
    }
}

/// Optional ISO sub-grades a camera reports next to the overall grade.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IsoSubGrades {
    /// Symbol contrast grade.
    pub symbol_contrast: Option<IsoGrade>,
    /// Modulation grade.
    pub modulation: Option<IsoGrade>,
    /// Axial non-uniformity grade (ISO 15415 only).
    pub axial_nonuniformity: Option<IsoGrade>,
    /// Grid non-uniformity grade (ISO 15415 only).
    pub grid_nonuniformity: Option<IsoGrade>,
    /// Unused error correction grade (ISO 15415 only).
    pub unused_error_correction: Option<IsoGrade>,
    /// Fixed pattern damage grade (ISO 15415 only).
    pub fixed_pattern_damage: Option<IsoGrade>,
    /// Decodability grade (ISO 15416 only).
    pub decodability: Option<IsoGrade>,
    /// Defects grade (ISO 15416 only).
    pub defects: Option<IsoGrade>,
}

/// One normalized vision camera read, independent of the camera vendor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisionGradeReport {
    /// Standard the grades follow.
    pub standard: IsoStandard,
    /// Overall grade that drives escalation.
    pub overall: IsoGrade,
    /// Decoded symbol content, compared against the printed payload.
    pub decoded: String,
    /// Optional sub-grades.
    pub sub_grades: IsoSubGrades,
}

/// What a line does on a grade `C` read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GradeCAction {
    /// Raise an optical drift warning and keep the line running.
    #[default]
    WarnOnly,
    /// Pause the line until an operator resumes it.
    PauseLine,
    /// Eject the carton through the diverter.
    EjectCarton,
}

impl GradeCAction {
    /// Returns the code stored in `ot_vision_escalation_policies.grade_c_action`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WarnOnly => "WARN_ONLY",
            Self::PauseLine => "PAUSE_LINE",
            Self::EjectCarton => "EJECT_CARTON",
        }
    }
}

impl FromStr for GradeCAction {
    type Err = EdgeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "WARN_ONLY" => Ok(Self::WarnOnly),
            "PAUSE_LINE" => Ok(Self::PauseLine),
            "EJECT_CARTON" => Ok(Self::EjectCarton),
            _ => Err(EdgeError::BadRequest("unknown grade C action".to_owned())),
        }
    }
}

/// Per-line escalation rules applied to vision grades.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisionEscalationPolicy {
    /// Action on a grade `C` read.
    pub grade_c_action: GradeCAction,
    /// Whether a physical diverter ejects rejected cartons.
    pub diverter_enabled: bool,
    /// Consecutive `D`/`F` reads that trigger standby failover and `PLC_LINE_STOP`.
    pub failover_after_consecutive_failures: NonZeroU8,
}

impl VisionEscalationPolicy {
    /// Returns the Strict Pharma preset: fail over on the first rejected read.
    #[must_use]
    pub const fn strict_pharma() -> Self {
        Self {
            grade_c_action: GradeCAction::WarnOnly,
            diverter_enabled: false,
            failover_after_consecutive_failures: NonZeroU8::MIN,
        }
    }

    /// Returns whether rejected cartons can reach the pallet under this policy.
    ///
    /// True without a diverter when more than one rejected read is tolerated.
    #[must_use]
    pub const fn needs_diverter_warning(&self) -> bool {
        !self.diverter_enabled && self.failover_after_consecutive_failures.get() > 1
    }
}

impl Default for VisionEscalationPolicy {
    fn default() -> Self {
        Self {
            grade_c_action: GradeCAction::WarnOnly,
            diverter_enabled: false,
            failover_after_consecutive_failures: NonZeroU8::new(
                DEFAULT_FAILOVER_AFTER_CONSECUTIVE_FAILURES,
            )
            .unwrap_or(NonZeroU8::MIN),
        }
    }
}

/// Vision camera family and the wire protocol its adapter speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VisionCameraVendor {
    /// Cognex In-Sight / `DataMan` over TCP.
    Cognex,
    /// Keyence SR/CV series over TCP.
    Keyence,
    /// SICK `CoLa A` (ASCII) framing.
    SickColaA,
    /// SICK `CoLa B` (binary) framing.
    SickColaB,
    /// Datalogic Matrix series over TCP.
    Datalogic,
}

impl VisionCameraVendor {
    /// Returns the code stored in `ot_vision_camera_endpoints.vendor`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cognex => "COGNEX",
            Self::Keyence => "KEYENCE",
            Self::SickColaA => "SICK_COLA_A",
            Self::SickColaB => "SICK_COLA_B",
            Self::Datalogic => "DATALOGIC",
        }
    }
}

impl FromStr for VisionCameraVendor {
    type Err = EdgeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "COGNEX" => Ok(Self::Cognex),
            "KEYENCE" => Ok(Self::Keyence),
            "SICK_COLA_A" => Ok(Self::SickColaA),
            "SICK_COLA_B" => Ok(Self::SickColaB),
            "DATALOGIC" => Ok(Self::Datalogic),
            _ => Err(EdgeError::BadRequest(
                "unknown vision camera vendor".to_owned(),
            )),
        }
    }
}

/// PLC protocol a line's handshake profile speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlcProtocol {
    /// OPC-UA binary over `opc.tcp`.
    #[serde(rename = "OPC_UA")]
    OpcUa,
    /// Modbus TCP client (Zetik polls PLC).
    #[serde(rename = "MODBUS")]
    Modbus,
    /// Modbus TCP server (Zetik listens; PLC polls).
    #[serde(rename = "MODBUS_SERVER")]
    ModbusServer,
    /// MQTT Sparkplug B v3.0.
    #[serde(rename = "SPARKPLUG_B")]
    SparkplugB,
}

impl PlcProtocol {
    /// Returns the code stored in `ot_plc_handshake_profiles.protocol`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpcUa => "OPC_UA",
            Self::Modbus => "MODBUS",
            Self::ModbusServer => "MODBUS_SERVER",
            Self::SparkplugB => "SPARKPLUG_B",
        }
    }
}

impl FromStr for PlcProtocol {
    type Err = EdgeError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "OPC_UA" => Ok(Self::OpcUa),
            "MODBUS" => Ok(Self::Modbus),
            "MODBUS_SERVER" => Ok(Self::ModbusServer),
            "SPARKPLUG_B" => Ok(Self::SparkplugB),
            _ => Err(EdgeError::BadRequest("unknown PLC protocol".to_owned())),
        }
    }
}

/// Label variable a PLC can supply through its handshake profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlcLabelVariable {
    /// Batch or lot number.
    Lot,
    /// Global Trade Item Number.
    Gtin,
    /// Expiry date.
    Expiry,
    /// Serial number.
    Serial,
    /// Template to render.
    TemplateId,
    /// Job name shown to operators.
    JobName,
}

/// Declarative per-line PLC handshake mapping, persisted as `profile_json`.
///
/// Addresses are protocol specific: OPC-UA `NodeId`s, Modbus register or coil
/// offsets, or Sparkplug metric names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlcHandshakeProfile {
    /// Production line the profile drives.
    pub line_id: String,
    /// Protocol the addresses belong to.
    pub protocol: PlcProtocol,
    /// Address the PLC writes the monotonic trigger sequence to.
    pub trigger_seq: String,
    /// Address the edge writes the acknowledged sequence to.
    pub ack_seq: String,
    /// Address the edge writes a reject code to.
    pub reject_code: String,
    /// Address the edge asserts to stop the line.
    pub line_stop: String,
    /// Label variables read from the PLC on each trigger.
    #[serde(default)]
    pub variables: BTreeMap<PlcLabelVariable, String>,
}

impl PlcHandshakeProfile {
    /// Checks lengths and characters of the line identifier and every address.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] naming the first invalid field.
    pub fn validate(&self) -> Result<(), EdgeError> {
        check_field("line_id", &self.line_id, MAX_LINE_ID_LEN)?;
        check_field("trigger_seq", &self.trigger_seq, MAX_PLC_ADDRESS_LEN)?;
        check_field("ack_seq", &self.ack_seq, MAX_PLC_ADDRESS_LEN)?;
        check_field("reject_code", &self.reject_code, MAX_PLC_ADDRESS_LEN)?;
        check_field("line_stop", &self.line_stop, MAX_PLC_ADDRESS_LEN)?;
        for address in self.variables.values() {
            check_field("variables", address, MAX_PLC_ADDRESS_LEN)?;
        }
        if matches!(
            self.protocol,
            PlcProtocol::Modbus | PlcProtocol::ModbusServer
        ) {
            check_modbus_ack_width(&self.trigger_seq, &self.ack_seq)?;
        }
        Ok(())
    }
}

/// Register count of a Modbus `table:address[:count]` register address.
///
/// Returns `None` for a coil, a discrete input, or an address that does not
/// parse; the bridge reports those when it opens the session.
fn modbus_register_count(address: &str) -> Option<u16> {
    let mut parts = address.split(':');
    if !matches!(parts.next(), Some("hr" | "ir")) {
        return None;
    }
    parts.next()?.parse::<u16>().ok()?;
    match parts.next() {
        None => Some(1),
        Some(count) => count.parse().ok(),
    }
}

/// Refuses an ACK narrower than the trigger: the edge could not write back
/// every trigger value, and the PLC would never see `ACK == TRIGGER`.
fn check_modbus_ack_width(trigger_seq: &str, ack_seq: &str) -> Result<(), EdgeError> {
    if let (Some(trigger), Some(ack)) = (
        modbus_register_count(trigger_seq),
        modbus_register_count(ack_seq),
    ) && ack < trigger
    {
        return Err(EdgeError::BadRequest(format!(
            "ack_seq spans {ack} register(s) but trigger_seq spans {trigger}: \
             the ACK must be at least as wide as the trigger"
        )));
    }
    Ok(())
}

/// Validates a `MODBUS_SERVER` local TCP bind address (`host:port` or `[ipv6]:port`).
fn check_modbus_server_bind_addr(endpoint_url: &str) -> Result<(), EdgeError> {
    let invalid = || {
        EdgeError::BadRequest(
            "MODBUS_SERVER endpoint_url must be a valid host:port bind address".to_owned(),
        )
    };
    if endpoint_url.contains("://")
        || endpoint_url.contains('/')
        || endpoint_url.chars().any(char::is_whitespace)
    {
        return Err(invalid());
    }
    if let Ok(addr) = endpoint_url.parse::<std::net::SocketAddr>() {
        if addr.port() == 0 {
            return Err(EdgeError::BadRequest(
                "MODBUS_SERVER endpoint_url port must not be 0".to_owned(),
            ));
        }
        return Ok(());
    }
    let (host, port_str) = endpoint_url.rsplit_once(':').ok_or_else(invalid)?;
    if host.is_empty() || host.contains([':', '[', ']']) {
        return Err(invalid());
    }
    let port: u16 = port_str.parse().map_err(|_| invalid())?;
    if port == 0 {
        return Err(EdgeError::BadRequest(
            "MODBUS_SERVER endpoint_url port must not be 0".to_owned(),
        ));
    }
    Ok(())
}

/// Checks a line identifier taken from a URL path.
pub(crate) fn check_line_id(line_id: &str) -> Result<(), EdgeError> {
    check_field("line_id", line_id, MAX_LINE_ID_LEN)
}

/// Refuses an empty, oversized, or control-character field.
fn check_field(name: &str, value: &str, max_len: usize) -> Result<(), EdgeError> {
    if value.trim().is_empty() {
        return Err(EdgeError::BadRequest(format!("{name} must not be empty")));
    }
    if value.len() > max_len {
        return Err(EdgeError::BadRequest(format!(
            "{name} exceeds {max_len} bytes"
        )));
    }
    if value.chars().any(char::is_control) {
        return Err(EdgeError::BadRequest(format!(
            "{name} must not contain control characters"
        )));
    }
    Ok(())
}

/// Longest accepted PLC endpoint URL or camera host, in bytes.
pub const MAX_OT_ENDPOINT_LEN: usize = 512;

/// Longest accepted camera name, in bytes.
pub const MAX_OT_NAME_LEN: usize = 128;

/// Body of `POST /api/v1/ot/profiles` and `PUT /api/v1/ot/profiles/{line_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OtPlcProfileInput {
    /// PLC endpoint: `opc.tcp://` URL, Modbus `host:port`, or MQTT `host:port/group/node`.
    pub endpoint_url: String,
    /// Printer pool the line prints to; coder pools route to inline coders.
    pub pool_id: Option<String>,
    /// Declarative handshake mapping.
    pub profile: PlcHandshakeProfile,
    /// Whether the bridge drives this line.
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl OtPlcProfileInput {
    /// Checks the handshake profile and the endpoint URL.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] naming the first invalid field.
    pub fn validate(&self) -> Result<(), EdgeError> {
        self.profile.validate()?;
        check_field("endpoint_url", &self.endpoint_url, MAX_OT_ENDPOINT_LEN)?;
        if self.profile.protocol == PlcProtocol::ModbusServer {
            check_modbus_server_bind_addr(&self.endpoint_url)?;
        }
        if let Some(pool_id) = &self.pool_id {
            check_field("pool_id", pool_id, MAX_LINE_ID_LEN)?;
        }
        Ok(())
    }
}

/// Persisted PLC Handshake Profile from `ot_plc_handshake_profiles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtPlcProfileRecord {
    /// Stable profile identifier.
    pub id: String,
    /// Production line, unique per edge.
    pub line_id: String,
    /// PLC protocol of the line.
    pub protocol: PlcProtocol,
    /// PLC endpoint URL or address.
    pub endpoint_url: String,
    /// Printer pool the line prints to.
    pub pool_id: Option<String>,
    /// Declarative handshake mapping.
    pub profile: PlcHandshakeProfile,
    /// Whether the bridge drives this line.
    pub enabled: bool,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Body of `POST /api/v1/ot/cameras`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateOtVisionCameraInput {
    /// Optional caller-provided identifier (generated when omitted).
    #[serde(default)]
    pub id: Option<String>,
    /// Production line the camera watches.
    pub line_id: String,
    /// Camera name, unique per line.
    pub name: String,
    /// Camera family and wire protocol.
    pub vendor: VisionCameraVendor,
    /// Camera IP address or hostname.
    pub host: String,
    /// Camera TCP port.
    pub port: u16,
    /// Printer or coder whose output the camera grades.
    #[serde(default)]
    pub printer_endpoint_id: Option<String>,
    /// Whether the bridge triggers this camera.
    #[serde(default = "default_true")]
    pub enabled: bool,
}

impl CreateOtVisionCameraInput {
    /// Checks the line, name, host and port.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] naming the first invalid field.
    pub fn validate(&self) -> Result<(), EdgeError> {
        check_field("line_id", &self.line_id, MAX_LINE_ID_LEN)?;
        check_field("name", &self.name, MAX_OT_NAME_LEN)?;
        check_field("host", &self.host, MAX_OT_ENDPOINT_LEN)?;
        if self.port == 0 {
            return Err(EdgeError::BadRequest("port must not be 0".to_owned()));
        }
        Ok(())
    }
}

/// Persisted vision camera from `ot_vision_camera_endpoints`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtVisionCameraRecord {
    /// Stable camera identifier.
    pub id: String,
    /// Production line the camera watches.
    pub line_id: String,
    /// Camera name, unique per line.
    pub name: String,
    /// Camera family and wire protocol.
    pub vendor: VisionCameraVendor,
    /// Camera IP address or hostname.
    pub host: String,
    /// Camera TCP port.
    pub port: u16,
    /// Printer or coder whose output the camera grades.
    pub printer_endpoint_id: Option<String>,
    /// Whether the bridge triggers this camera.
    pub enabled: bool,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Escalation policy of one line, as served by the escalation policy routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtEscalationPolicyRecord {
    /// Production line identifier.
    pub line_id: String,
    /// Policy in force; the default when none is stored.
    pub policy: VisionEscalationPolicy,
    /// UTC RFC 3339 last update, `None` while the default applies.
    pub updated_at: Option<String>,
}

const fn default_true() -> bool {
    true
}

/// Protocol prefix of inline coder endpoints in `printer_endpoints.protocol`.
pub const CODER_PROTOCOL_PREFIX: &str = "CODER_";

/// Returns whether a printer endpoint protocol names an inline coder.
///
/// Inline coders (Domino, Markem-Imaje, Videojet) speak vendor protocols, so the
/// raw TCP thermal spooler never drives them.
#[must_use]
pub fn is_coder_protocol(protocol: &str) -> bool {
    protocol.starts_with(CODER_PROTOCOL_PREFIX)
}

/// Live state of one OT line, as served by `GET /api/v1/ot/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtLineStatus {
    /// Production line identifier.
    pub line_id: String,
    /// PLC protocol of the line.
    pub protocol: PlcProtocol,
    /// Whether the PLC session is up.
    pub plc_connected: bool,
    /// Latest overall vision grade, if any read happened.
    pub last_vision_grade: Option<IsoGrade>,
    /// Current run of consecutive `D`/`F` reads.
    pub consecutive_failures: u8,
    /// Telemetry of the line's inline coder after its last dispatch, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coder: Option<OtCoderStatus>,
}

/// Operating state an inline coder reported with its last dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OtCoderState {
    /// Idle and able to print.
    Ready,
    /// Printing the selected job.
    Printing,
    /// Stopped on a fault.
    Fault,
}

impl OtCoderState {
    /// Returns the wire code (`READY`, `PRINTING`, `FAULT`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "READY",
            Self::Printing => "PRINTING",
            Self::Fault => "FAULT",
        }
    }
}

/// Consumable and fault telemetry of an inline coder (Domino, Markem-Imaje, Videojet).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtCoderStatus {
    /// Printer endpoint of the coder.
    pub endpoint_id: String,
    /// Endpoint protocol (`CODER_DOMINO`, `CODER_MARKEM`, `CODER_VIDEOJET`).
    pub protocol: String,
    /// Operating state.
    pub state: OtCoderState,
    /// Ink level in percent, when the coder uses ink.
    pub ink_percent: Option<u8>,
    /// Makeup fluid level in percent (CIJ only).
    pub makeup_percent: Option<u8>,
    /// Ribbon level in percent (thermal transfer overprint only).
    pub ribbon_percent: Option<u8>,
    /// Vendor fault code, when the coder reports one.
    pub fault_code: Option<String>,
}

/// Snapshot of the OT Bridge runtime.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtBridgeStatus {
    /// Whether an OT Bridge runtime is composed into this edge.
    pub enabled: bool,
    /// Whether this HA node is currently paused as a non-leader standby.
    #[serde(default)]
    pub standby: bool,
    /// One entry per configured line.
    pub lines: Vec<OtLineStatus>,
}

/// Persisted per-line OT idempotency replay state from `ot_idempotency_state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtIdempotencyStateRecord {
    /// Production line identifier.
    pub line_id: String,
    /// Strictly increasing PLC session epoch (Unix milliseconds).
    pub session_epoch: u64,
    /// Last acknowledged trigger sequence in this session, if any.
    pub last_trigger_seq: Option<u64>,
    /// Unconfirmed inline coder trigger sequence currently in flight, if any.
    pub pending_trigger_seq: Option<u64>,
    /// Optional serialized JSON of the last handled outcome for replay across restarts.
    pub last_outcome_json: Option<String>,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Input to atomically upsert a line's persisted OT idempotency state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpsertOtIdempotencyStateInput {
    /// Production line identifier.
    pub line_id: String,
    /// Strictly increasing PLC session epoch (Unix milliseconds).
    pub session_epoch: u64,
    /// Last acknowledged trigger sequence in this session, if any.
    pub last_trigger_seq: Option<u64>,
    /// Unconfirmed inline coder trigger sequence currently in flight, if any.
    pub pending_trigger_seq: Option<u64>,
    /// Optional serialized JSON of the last handled outcome for replay across restarts.
    pub last_outcome_json: Option<String>,
}

impl UpsertOtIdempotencyStateInput {
    /// Validates the line identifier, integer bounds, and outcome payload size.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when any field exceeds bounds or cannot
    /// be stored as a non-negative 64-bit SQLite integer.
    pub fn validate(&self) -> Result<(), EdgeError> {
        check_line_id(&self.line_id)?;
        if i64::try_from(self.session_epoch).is_err() {
            return Err(EdgeError::BadRequest(
                "session_epoch exceeds signed 64-bit SQLite integer range".to_owned(),
            ));
        }
        if let Some(seq) = self.last_trigger_seq
            && i64::try_from(seq).is_err()
        {
            return Err(EdgeError::BadRequest(
                "last_trigger_seq exceeds signed 64-bit SQLite integer range".to_owned(),
            ));
        }
        if let Some(seq) = self.pending_trigger_seq
            && i64::try_from(seq).is_err()
        {
            return Err(EdgeError::BadRequest(
                "pending_trigger_seq exceeds signed 64-bit SQLite integer range".to_owned(),
            ));
        }
        if let Some(json) = &self.last_outcome_json
            && json.len() > MAX_OT_IDEMPOTENCY_OUTCOME_BYTES
        {
            return Err(EdgeError::BadRequest(format!(
                "last_outcome_json exceeds {MAX_OT_IDEMPOTENCY_OUTCOME_BYTES} bytes"
            )));
        }
        Ok(())
    }
}

/// Step of the PLC handshake state machine reported over SSE.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OtHandshakePhase {
    /// The PLC raised a new trigger sequence.
    TriggerSeq,
    /// The label or code is being printed.
    Printing,
    /// The vision camera graded the print.
    VisionVerified,
    /// The edge acknowledged the sequence.
    AckSeq,
    /// The edge wrote a reject code.
    RejectCode,
    /// The edge asserted the line stop.
    LineStop,
}

/// One PLC handshake transition, broadcast as the `ot_handshake` SSE event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtHandshakeEvent {
    /// Production line identifier.
    pub line_id: String,
    /// PLC protocol of the line.
    pub protocol: PlcProtocol,
    /// Trigger sequence the transition belongs to.
    pub trigger_seq: u64,
    /// Handshake step reached.
    pub phase: OtHandshakePhase,
    /// Print job or coder dispatch identifier, once known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// Overall vision grade, once graded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<IsoGrade>,
    /// Reject code written to the PLC, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reject_code: Option<u16>,
    /// Whether this outcome was replayed from the idempotency cache.
    #[serde(default)]
    pub replayed: bool,
}

/// Neutral port the Enterprise OT Bridge runtime implements.
///
/// Community builds use [`DisabledOtBridgePort`].
pub trait OtBridgePort: fmt::Debug + Send + Sync {
    /// Returns a snapshot of the bridge and its lines.
    fn status(&self) -> OtBridgeStatus;

    /// Reloads the line configuration after an OT REST mutation.
    ///
    /// The default does nothing; runtimes restart their line sessions.
    fn reload(&self) {}
}

/// Community default: no OT Bridge runtime is composed.
#[derive(Debug, Clone, Copy, Default)]
pub struct DisabledOtBridgePort;

impl OtBridgePort for DisabledOtBridgePort {
    fn status(&self) -> OtBridgeStatus {
        OtBridgeStatus::default()
    }
}
