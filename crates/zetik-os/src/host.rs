//! The `ApplianceHost` port: every side effect Zetik OS has on the machine.

// Rust guideline compliant 2026-12-12

use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::boot::BootEntry;
use crate::edge::EdgeEndpoint;
use crate::error::OsError;
use crate::paths::confine_path;
use crate::slot::{SlotId, SlotPartition};

/// Largest `systemd-networkd` drop-in the host accepts, in bytes.
pub const MAX_NETWORK_DROPIN_BYTES: u64 = 64 * 1024;

/// File extensions accepted for `systemd-networkd` drop-ins.
pub const NETWORK_DROPIN_SUFFIXES: [&str; 4] = [".network", ".netdev", ".link", ".conf"];

/// Largest systemd unit drop-in the host accepts, in bytes.
pub const MAX_UNIT_DROPIN_BYTES: u64 = 64 * 1024;

/// File extension accepted for systemd unit drop-ins.
pub const UNIT_DROPIN_SUFFIX: &str = ".conf";

/// Checks that `unit` names a Zetik service: `zetik-<name>.service`.
///
/// `<name>` is one or more lowercase ASCII letters, digits, or `-`, so a
/// unit drop-in can only ever reconfigure a Zetik-owned service.
///
/// # Errors
///
/// Returns [`OsError::InvalidName`] for any other unit name.
pub fn validate_zetik_unit(unit: &str) -> Result<(), OsError> {
    let stem = unit
        .strip_prefix("zetik-")
        .and_then(|rest| rest.strip_suffix(".service"))
        .ok_or_else(|| OsError::InvalidName {
            name: unit.to_owned(),
            reason: "must be a zetik-<name>.service unit",
        })?;
    let valid = !stem.is_empty()
        && stem.len() <= 64
        && !stem.starts_with('-')
        && stem
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if valid {
        Ok(())
    } else {
        Err(OsError::InvalidName {
            name: unit.to_owned(),
            reason: "unit stem must be 1 to 64 lowercase ASCII letters, digits, or '-'",
        })
    }
}

/// Why the appliance asks for a reboot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RebootReason {
    /// A verified OS Update Bundle was staged on the passive slot.
    UpdateStaged,
    /// Boot assessment failed; firmware should fall back to the blessed slot.
    AssessmentFailed,
    /// An operator asked for a reboot from the console.
    Operator,
}

impl RebootReason {
    /// Returns the stable token used in logs and the reboot journal.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UpdateStaged => "update-staged",
            Self::AssessmentFailed => "assessment-failed",
            Self::Operator => "operator",
        }
    }

    /// Parses a token produced by [`RebootReason::as_str`].
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "update-staged" => Some(Self::UpdateStaged),
            "assessment-failed" => Some(Self::AssessmentFailed),
            "operator" => Some(Self::Operator),
            _ => None,
        }
    }
}

impl fmt::Display for RebootReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Port between Zetik OS logic and the machine it runs on.
///
/// Update staging, boot assessment, disaster recovery, and the console talk to
/// block devices, the ESP, `systemd-networkd`, and power control only through
/// this trait. [`crate::FileApplianceHost`] backs it with a directory tree so
/// every flow runs in tests without root or real disks.
///
/// Implementations must refuse writes to the active slot, cap slot streams at
/// the partition capacity, and keep state paths confined with [`confine_path`].
pub trait ApplianceHost: Send + Sync {
    /// Returns the A/B Root Slot the running system booted from.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] when the boot record cannot be read.
    fn active_slot(&self) -> Result<SlotId, OsError>;

    /// Returns the capacity of `partition` on `slot`, in bytes.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] when the partition cannot be inspected.
    fn slot_capacity(&self, slot: SlotId, partition: SlotPartition) -> Result<u64, OsError>;

    /// Opens `partition` on `slot` for reading from its first byte.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] when the partition cannot be opened.
    fn open_slot_reader(
        &self,
        slot: SlotId,
        partition: SlotPartition,
    ) -> Result<Box<dyn Read + Send>, OsError>;

    /// Opens `partition` on the passive `slot` for a full rewrite.
    ///
    /// The writer fails once more than [`ApplianceHost::slot_capacity`] bytes
    /// are written; its `io::Error` wraps [`OsError::SlotCapacityExceeded`],
    /// which [`OsError::from_io`] recovers. Call `flush` to make data durable.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::ActiveSlotWrite`] for the active slot, or
    /// [`OsError::Io`] when the partition cannot be opened.
    fn open_slot_writer(
        &self,
        slot: SlotId,
        partition: SlotPartition,
    ) -> Result<Box<dyn Write + Send>, OsError>;

    /// Opens the unified kernel image of the passive `slot` for a full rewrite.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::ActiveSlotWrite`] for the active slot, or
    /// [`OsError::Io`] when the ESP file cannot be opened.
    fn open_uki_writer(&self, slot: SlotId) -> Result<Box<dyn Write + Send>, OsError>;

    /// Lists the Zetik OS boot entries on the ESP, in firmware boot order.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::MalformedBootEntry`] for an unreadable Zetik OS
    /// entry, or [`OsError::Io`] when the ESP cannot be listed.
    fn boot_entries(&self) -> Result<Vec<BootEntry>, OsError>;

    /// Writes `entry`, replacing any existing entry for the same slot.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] when the ESP cannot be written.
    fn write_boot_entry(&self, entry: &BootEntry) -> Result<(), OsError>;

    /// Removes the boot entry of `slot`, if any.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] when the ESP cannot be written.
    fn remove_boot_entry(&self, slot: SlotId) -> Result<(), OsError>;

    /// Marks the entry of `slot` as good by dropping its boot counter.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::MissingBootEntry`] when `slot` has no entry, or
    /// [`OsError::Io`] when the rename fails.
    fn bless_boot(&self, slot: SlotId) -> Result<(), OsError>;

    /// Returns the trusted root of persistent appliance state.
    fn state_root(&self) -> &Path;

    /// Resolves `relative` under [`ApplianceHost::state_root`] without following symlinks.
    ///
    /// # Errors
    ///
    /// Returns the [`confine_path`] errors.
    fn state_path(&self, relative: &Path) -> Result<PathBuf, OsError> {
        confine_path(self.state_root(), relative)
    }

    /// Lists `systemd-networkd` drop-in names, sorted.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] when the drop-in directory cannot be listed.
    fn network_dropins(&self) -> Result<Vec<String>, OsError>;

    /// Reads one `systemd-networkd` drop-in.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidName`], [`OsError::SymlinkRefused`],
    /// [`OsError::InputTooLarge`], or [`OsError::Io`].
    fn read_network_dropin(&self, name: &str) -> Result<Vec<u8>, OsError>;

    /// Atomically writes one `systemd-networkd` drop-in.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidName`], [`OsError::SymlinkRefused`],
    /// [`OsError::InputTooLarge`] past [`MAX_NETWORK_DROPIN_BYTES`], or
    /// [`OsError::Io`].
    fn write_network_dropin(&self, name: &str, contents: &[u8]) -> Result<(), OsError>;

    /// Removes one `systemd-networkd` drop-in; a missing file is not an error.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidName`], [`OsError::SymlinkRefused`], or
    /// [`OsError::Io`].
    fn remove_network_dropin(&self, name: &str) -> Result<(), OsError>;

    /// Lists the drop-in names of one Zetik service unit, sorted.
    ///
    /// A unit without drop-ins yields an empty list.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidName`] when `unit` fails
    /// [`validate_zetik_unit`], or [`OsError::Io`] when the directory cannot
    /// be listed.
    fn unit_dropins(&self, unit: &str) -> Result<Vec<String>, OsError>;

    /// Reads one drop-in of a Zetik service unit (`<unit>.d/<name>`).
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidName`], [`OsError::SymlinkRefused`],
    /// [`OsError::InputTooLarge`], or [`OsError::Io`].
    fn read_unit_dropin(&self, unit: &str, name: &str) -> Result<Vec<u8>, OsError>;

    /// Atomically writes one drop-in of a Zetik service unit.
    ///
    /// The unit picks the drop-in up on its next start; the host does not
    /// restart it.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidName`] when `unit` fails
    /// [`validate_zetik_unit`] or `name` does not end in
    /// [`UNIT_DROPIN_SUFFIX`], [`OsError::SymlinkRefused`],
    /// [`OsError::InputTooLarge`] past [`MAX_UNIT_DROPIN_BYTES`], or
    /// [`OsError::Io`].
    fn write_unit_dropin(&self, unit: &str, name: &str, contents: &[u8]) -> Result<(), OsError>;

    /// Removes one drop-in of a Zetik service unit; a missing file is not an error.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidName`], [`OsError::SymlinkRefused`], or
    /// [`OsError::Io`].
    fn remove_unit_dropin(&self, unit: &str, name: &str) -> Result<(), OsError>;

    /// Returns the loopback endpoint of the local `zetik-edge` API.
    fn edge_endpoint(&self) -> EdgeEndpoint;

    /// Asks the machine to reboot for `reason`.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] when the request cannot be delivered.
    fn request_reboot(&self, reason: RebootReason) -> Result<(), OsError>;
}
