//! Level-3 tele-maintenance allowlists, report types, and the appliance port.
//!
//! Level 3 lets an authorized support engineer read slot, log, host, and
//! disaster-recovery status of a Zetik OS appliance, restart one allowlisted
//! `zetik-*` service, or ask for an A/B rollback. Every input is a closed
//! enum or a validated newtype: there is no shell, PTY, arbitrary file path,
//! or free-form command anywhere in the protocol.

// Rust guideline compliant 2026-12-12

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::AssistError;
use crate::rpc::AssistRpcFuture;

/// Longest `systemd` unit name a Level-3 request may name, in bytes.
pub const MAX_UNIT_NAME_LEN: usize = 64;

/// Hard ceiling on log lines returned by one `get_unit_logs` call.
pub const MAX_UNIT_LOG_LINES: u32 = 1000;

/// Hard ceiling on log bytes returned by one `get_unit_logs` call (256 KiB).
pub const MAX_UNIT_LOG_BYTES: u32 = 256 * 1024;

/// `zetik-*` services a Level-3 session may restart.
///
/// Any other unit, including valid `zetik-*` timers, is refused by
/// [`crate::authorize_rpc`] before the appliance is touched. Every entry is a
/// unit the appliance image ships (`os/mkosi`).
pub const RESTARTABLE_ZETIK_UNITS: [&str; 2] = ["zetik-edge.service", "zetik-tui.service"];

const UNIT_PREFIX: &str = "zetik-";
const UNIT_SUFFIXES: [&str; 2] = [".service", ".timer"];

/// Validated `systemd` unit name of a Zetik service or timer.
///
/// The grammar is `zetik-[a-z0-9][a-z0-9-]*\.(service|timer)`, at most
/// [`MAX_UNIT_NAME_LEN`] bytes. Shell metacharacters, whitespace, path
/// separators, `@` instances, and uppercase letters can never appear.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ZetikUnitName(String);

impl ZetikUnitName {
    /// Parses `name` against the Zetik unit grammar.
    ///
    /// # Errors
    ///
    /// Returns [`AssistError::Protocol`] when `name` is not a `zetik-*`
    /// `.service` or `.timer` unit, holds any other byte, or is too long.
    pub fn parse(name: &str) -> Result<Self, AssistError> {
        let reject =
            |reason: &str| AssistError::Protocol(format!("unit name {name:?} rejected: {reason}"));
        if name.len() > MAX_UNIT_NAME_LEN {
            return Err(reject("too long"));
        }
        let stem = UNIT_SUFFIXES
            .iter()
            .find_map(|suffix| name.strip_suffix(suffix))
            .ok_or_else(|| reject("expected a .service or .timer unit"))?;
        let body = stem
            .strip_prefix(UNIT_PREFIX)
            .ok_or_else(|| reject("only zetik-* units are allowlisted"))?;
        let mut chars = body.chars();
        let first_ok = chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !first_ok || !rest_ok {
            return Err(reject("only [a-z0-9-] may follow the zetik- prefix"));
        }
        Ok(Self(name.to_owned()))
    }

    /// Returns the unit name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Reports whether the unit is in [`RESTARTABLE_ZETIK_UNITS`].
    #[must_use]
    pub fn is_restartable(&self) -> bool {
        RESTARTABLE_ZETIK_UNITS.contains(&self.0.as_str())
    }
}

impl TryFrom<String> for ZetikUnitName {
    type Error = AssistError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<ZetikUnitName> for String {
    fn from(value: ZetikUnitName) -> Self {
        value.0
    }
}

impl fmt::Display for ZetikUnitName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Number of log lines asked for, between 1 and [`MAX_UNIT_LOG_LINES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct LogLineLimit(u32);

impl LogLineLimit {
    /// Checks `lines` against the hard ceiling.
    ///
    /// # Errors
    ///
    /// Returns [`AssistError::Protocol`] when `lines` is 0 or above
    /// [`MAX_UNIT_LOG_LINES`].
    pub fn new(lines: u32) -> Result<Self, AssistError> {
        if (1..=MAX_UNIT_LOG_LINES).contains(&lines) {
            Ok(Self(lines))
        } else {
            Err(AssistError::Protocol(format!(
                "max_lines {lines} outside 1..={MAX_UNIT_LOG_LINES}"
            )))
        }
    }

    /// Returns the line count.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl TryFrom<u32> for LogLineLimit {
    type Error = AssistError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<LogLineLimit> for u32 {
    fn from(value: LogLineLimit) -> Self {
        value.0
    }
}

/// Number of log bytes asked for, between 1 and [`MAX_UNIT_LOG_BYTES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct LogByteLimit(u32);

impl LogByteLimit {
    /// Checks `bytes` against the hard ceiling.
    ///
    /// # Errors
    ///
    /// Returns [`AssistError::Protocol`] when `bytes` is 0 or above
    /// [`MAX_UNIT_LOG_BYTES`].
    pub fn new(bytes: u32) -> Result<Self, AssistError> {
        if (1..=MAX_UNIT_LOG_BYTES).contains(&bytes) {
            Ok(Self(bytes))
        } else {
            Err(AssistError::Protocol(format!(
                "max_bytes {bytes} outside 1..={MAX_UNIT_LOG_BYTES}"
            )))
        }
    }

    /// Returns the byte count.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl TryFrom<u32> for LogByteLimit {
    type Error = AssistError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<LogByteLimit> for u32 {
    fn from(value: LogByteLimit) -> Self {
        value.0
    }
}

/// Keeps the newest log lines that fit both ceilings and reports any loss.
///
/// Each kept line costs its UTF-8 length plus one newline byte. When the
/// newest line alone exceeds the byte budget, it is cut on a character
/// boundary. Returns the kept lines, oldest first, and whether anything was
/// dropped or cut.
#[must_use]
pub fn clamp_unit_log_lines(
    lines: Vec<String>,
    max_lines: LogLineLimit,
    max_bytes: LogByteLimit,
) -> (Vec<String>, bool) {
    let line_cap = usize::try_from(max_lines.get()).unwrap_or(usize::MAX);
    let mut budget = usize::try_from(max_bytes.get()).unwrap_or(usize::MAX);
    let total = lines.len();
    let mut kept = Vec::new();
    let mut truncated = false;
    for line in lines.into_iter().rev() {
        if kept.len() == line_cap || budget == 0 {
            truncated = true;
            break;
        }
        let cost = line.len().saturating_add(1);
        if cost <= budget {
            budget -= cost;
            kept.push(line);
            continue;
        }
        truncated = true;
        if kept.is_empty() {
            let mut cut = budget.saturating_sub(1);
            while !line.is_char_boundary(cut) {
                cut -= 1;
            }
            if cut > 0 {
                kept.push(line[..cut].to_owned());
            }
        }
        break;
    }
    if kept.len() < total {
        truncated = true;
    }
    kept.reverse();
    (kept, truncated)
}

/// Boot status of one A/B Root Slot entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotEntryStatus {
    /// Slot label (`"a"` or `"b"`).
    pub slot: String,
    /// OS version the entry boots.
    pub version: String,
    /// Whether the entry passed boot assessment.
    pub blessed: bool,
    /// Whether firmware treats the entry as bad (zero tries left).
    pub bad: bool,
    /// Boot attempts left, when the entry is still under assessment.
    pub tries_left: Option<u32>,
    /// Boot attempts consumed, when the entry is still under assessment.
    pub tries_done: Option<u32>,
}

/// Answer to `get_slot_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotStatusReport {
    /// Slot the running system booted from.
    pub active_slot: String,
    /// Boot entries in firmware boot order.
    pub entries: Vec<SlotEntryStatus>,
}

/// Answer to `get_unit_logs`, clamped to the request ceilings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitLogReport {
    /// Unit the lines come from.
    pub unit: ZetikUnitName,
    /// Newest log lines, oldest first.
    pub lines: Vec<String>,
    /// Whether lines were dropped or cut to honor the ceilings.
    pub truncated: bool,
}

/// State of one network interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInterfaceStatus {
    /// Interface name (for example `eth0`).
    pub name: String,
    /// Whether the link is up.
    pub up: bool,
    /// Assigned addresses in CIDR notation.
    pub addresses: Vec<String>,
}

/// Space usage of one mounted filesystem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskUsage {
    /// Mount point.
    pub mount_point: String,
    /// Filesystem size in bytes.
    pub total_bytes: u64,
    /// Bytes still available to unprivileged writers.
    pub available_bytes: u64,
}

/// Time synchronization state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NtpStatus {
    /// Whether the system clock is synchronized.
    pub synchronized: bool,
    /// Last measured offset from the time source, in milliseconds.
    pub offset_ms: Option<i64>,
    /// Time source in use.
    pub server: Option<String>,
}

/// One mounted filesystem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountStatus {
    /// Mount point.
    pub mount_point: String,
    /// Filesystem type (for example `ext4`, `erofs`).
    pub filesystem: String,
    /// Whether the mount is read-only.
    pub read_only: bool,
}

/// Answer to `get_host_diagnostics`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostDiagnosticsReport {
    /// Network interfaces.
    pub network: Vec<NetworkInterfaceStatus>,
    /// Disk usage per filesystem.
    pub disks: Vec<DiskUsage>,
    /// Time synchronization.
    pub ntp: NtpStatus,
    /// Mounted filesystems.
    pub mounts: Vec<MountStatus>,
}

/// Answer to `restart_zetik_service`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceRestartReport {
    /// Restarted unit.
    pub unit: ZetikUnitName,
    /// Exit status of the restart job (0 on success).
    pub exit_status: i32,
}

/// Answer to `trigger_ab_rollback`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbRollbackReport {
    /// Slot that was running and is now marked bad.
    pub from_slot: String,
    /// Slot firmware boots next.
    pub to_slot: String,
    /// Whether a reboot was requested from the host.
    pub reboot_requested: bool,
}

/// Answer to `check_dr_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DrStatusReport {
    /// Whether the disaster-recovery chain is healthy.
    pub healthy: bool,
    /// Creation time of the newest DR archive, in Unix milliseconds.
    pub last_archive_unix_ms: Option<i64>,
    /// SHA-512 digest of the newest DR archive, in lowercase hex.
    pub last_archive_digest: Option<String>,
    /// Human-readable findings.
    pub details: Vec<String>,
}

/// Port a Zetik OS appliance implements to serve the six Level-3 RPCs.
///
/// Arguments reach the port only after [`crate::authorize_rpc`] accepted
/// them, so implementations receive allowlisted units and bounded limits.
/// The session clamps `unit_logs` output again before it leaves the node.
pub trait ApplianceMaintenance: Send + Sync {
    /// Reports the active slot and every boot entry.
    fn slot_status(&self) -> AssistRpcFuture<'_, SlotStatusReport>;

    /// Returns the newest journal lines of `unit` within both ceilings.
    fn unit_logs(
        &self,
        unit: ZetikUnitName,
        max_lines: LogLineLimit,
        max_bytes: LogByteLimit,
    ) -> AssistRpcFuture<'_, Vec<String>>;

    /// Reports network, disk, NTP, and mount state.
    fn host_diagnostics(&self) -> AssistRpcFuture<'_, HostDiagnosticsReport>;

    /// Restarts one allowlisted `zetik-*` service.
    fn restart_service(&self, unit: ZetikUnitName) -> AssistRpcFuture<'_, ServiceRestartReport>;

    /// Marks the active slot bad and asks for a reboot into the other slot.
    fn trigger_ab_rollback(&self) -> AssistRpcFuture<'_, AbRollbackReport>;

    /// Reports disaster-recovery archive health.
    fn dr_status(&self) -> AssistRpcFuture<'_, DrStatusReport>;
}

/// Audit record of one executed Level-3 RPC.
///
/// The edge node appends it to `print_ledger` as a `SUPPORT_ASSIST_ACTION`
/// entry before the response leaves the node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Level3ActionRecord {
    /// RPC method name (for example `"restart_zetik_service"`).
    pub rpc: String,
    /// Allowlisted unit the RPC targeted, if any.
    pub target: Option<String>,
    /// 0 on success, the restart exit status, or 1 when the appliance failed.
    pub exit_status: i32,
    /// SHA-512 of the clamped JSON response, in lowercase hex.
    pub output_sha512: String,
    /// Length of the clamped JSON response, in bytes.
    pub output_bytes: u64,
}
