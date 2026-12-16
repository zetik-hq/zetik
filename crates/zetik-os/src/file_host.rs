//! Directory-backed `ApplianceHost` that emulates disks, ESP, and firmware.

// Rust guideline compliant 2026-12-12

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use crate::boot::{
    BOOT_ENTRIES_DIR, BootCounter, BootEntry, MAX_BOOT_ENTRY_BYTES, UKI_DIR, boot_order,
};
use crate::edge::EdgeEndpoint;
use crate::error::{OsError, io_context};
use crate::host::{
    ApplianceHost, MAX_NETWORK_DROPIN_BYTES, MAX_UNIT_DROPIN_BYTES, NETWORK_DROPIN_SUFFIXES,
    RebootReason, UNIT_DROPIN_SUFFIX, validate_zetik_unit,
};
use crate::paths::{confine_path, read_bounded, validate_file_name, write_atomic};
use crate::slot::{SlotId, SlotPartition};

/// Default emulated partition capacity: 64 MiB.
pub const DEFAULT_FILE_SLOT_CAPACITY: u64 = 64 * 1024 * 1024;

const MAX_FIRMWARE_RECORD_BYTES: u64 = 64 * 1024;

/// Settings for a [`FileApplianceHost`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHostConfig {
    /// Capacity of every emulated slot partition, in bytes.
    pub slot_capacity_bytes: u64,
    /// Loopback endpoint reported by [`ApplianceHost::edge_endpoint`].
    pub edge_endpoint: EdgeEndpoint,
}

impl Default for FileHostConfig {
    fn default() -> Self {
        Self {
            slot_capacity_bytes: DEFAULT_FILE_SLOT_CAPACITY,
            edge_endpoint: EdgeEndpoint::default(),
        }
    }
}

/// [`ApplianceHost`] backed by a directory tree, for tests and development.
///
/// Layout under the root directory:
///
/// - `slots/{a,b}-{root,verity}.img`: emulated slot partitions
/// - `esp/loader/entries/`, `esp/EFI/Linux/`: emulated EFI System Partition
/// - `var/`: persistent state root
/// - `network/`: `systemd-networkd` drop-ins
/// - `units/<unit>.d/`: systemd drop-ins of Zetik service units
/// - `firmware/booted`, `firmware/reboots.log`: emulated firmware records
///
/// [`FileApplianceHost::simulate_reboot`] applies systemd-boot boot counting,
/// so update, bless, and rollback flows run end to end without real hardware.
#[derive(Debug, Clone)]
pub struct FileApplianceHost {
    root: PathBuf,
    state_root: PathBuf,
    config: FileHostConfig,
}

impl FileApplianceHost {
    /// Opens the tree at `root`, creating any missing part of the layout.
    ///
    /// A new tree boots from slot A with empty slot images. Reopening an
    /// existing tree keeps its slots, entries, drop-ins, and boot record.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] when a directory or file cannot be created.
    pub fn create(root: impl Into<PathBuf>, config: FileHostConfig) -> Result<Self, OsError> {
        let root = root.into();
        let host = Self {
            state_root: root.join("var"),
            root,
            config,
        };
        for dir in [
            host.root.join("slots"),
            host.esp().join(BOOT_ENTRIES_DIR),
            host.esp().join(UKI_DIR),
            host.state_root.clone(),
            host.network_dir(),
            host.units_dir(),
            host.firmware_dir(),
        ] {
            fs::create_dir_all(&dir).map_err(io_context(format!("creating {}", dir.display())))?;
        }
        for slot in SlotId::ALL {
            for partition in SlotPartition::ALL {
                let path = host.slot_image(slot, partition);
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path)
                    .map_err(io_context(format!("creating {}", path.display())))?;
            }
        }
        if !host.booted_record().exists() {
            host.set_booted(SlotId::A)?;
        }
        Ok(host)
    }

    /// Returns the root directory of the emulated machine.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the emulated EFI System Partition directory.
    #[must_use]
    pub fn esp(&self) -> PathBuf {
        self.root.join("esp")
    }

    /// Emulates a power cycle through systemd-boot and returns the booted slot.
    ///
    /// Firmware picks the first entry in [`boot_order`]: good entries before
    /// bad ones, newest version first. Booting an entry that still carries a
    /// counter consumes one try (`+LEFT-DONE` becomes `+(LEFT-1)-(DONE+1)`).
    /// When every entry is bad, the first one still boots as a last resort.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::NoBootableEntry`] when the ESP holds no entry, or the
    /// errors of [`ApplianceHost::boot_entries`].
    pub fn simulate_reboot(&self) -> Result<SlotId, OsError> {
        let entries = self.boot_entries()?;
        let chosen = entries.first().ok_or(OsError::NoBootableEntry)?;
        if let Some(counter) = chosen.counter()
            && counter.tries_left > 0
        {
            let consumed = chosen.clone().with_counter(Some(BootCounter {
                tries_left: counter.tries_left - 1,
                tries_done: counter.tries_done.saturating_add(1),
            }));
            self.rename_entry(chosen, &consumed)?;
        }
        self.set_booted(chosen.slot())?;
        Ok(chosen.slot())
    }

    /// Returns every reboot requested through [`ApplianceHost::request_reboot`].
    ///
    /// # Errors
    ///
    /// Returns [`OsError::Io`] or [`OsError::InputTooLarge`] when the journal
    /// cannot be read.
    pub fn reboot_requests(&self) -> Result<Vec<RebootReason>, OsError> {
        let path = self.reboot_journal();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = read_bounded(&path, MAX_FIRMWARE_RECORD_BYTES, "reboot journal")?;
        Ok(String::from_utf8_lossy(&raw)
            .lines()
            .filter_map(RebootReason::parse)
            .collect())
    }

    fn slot_image(&self, slot: SlotId, partition: SlotPartition) -> PathBuf {
        self.root
            .join("slots")
            .join(format!("{}-{}.img", slot.as_str(), partition.as_str()))
    }

    fn entries_dir(&self) -> PathBuf {
        self.esp().join(BOOT_ENTRIES_DIR)
    }

    fn network_dir(&self) -> PathBuf {
        self.root.join("network")
    }

    fn firmware_dir(&self) -> PathBuf {
        self.root.join("firmware")
    }

    fn booted_record(&self) -> PathBuf {
        self.firmware_dir().join("booted")
    }

    fn reboot_journal(&self) -> PathBuf {
        self.firmware_dir().join("reboots.log")
    }

    fn set_booted(&self, slot: SlotId) -> Result<(), OsError> {
        write_atomic(&self.booted_record(), slot.as_str().as_bytes())
    }

    fn refuse_active(&self, slot: SlotId) -> Result<(), OsError> {
        if self.active_slot()? == slot {
            Err(OsError::ActiveSlotWrite { slot })
        } else {
            Ok(())
        }
    }

    fn rename_entry(&self, from: &BootEntry, to: &BootEntry) -> Result<(), OsError> {
        let source = confine_path(&self.entries_dir(), Path::new(&from.file_name()))?;
        let target = confine_path(&self.entries_dir(), Path::new(&to.file_name()))?;
        fs::rename(&source, &target).map_err(io_context(format!("renaming {}", source.display())))
    }

    fn dropin_path(&self, name: &str) -> Result<PathBuf, OsError> {
        validate_file_name(name, &NETWORK_DROPIN_SUFFIXES)?;
        confine_path(&self.network_dir(), Path::new(name))
    }

    fn units_dir(&self) -> PathBuf {
        self.root.join("units")
    }

    /// Resolves `units/<unit>.d` without following symlinks.
    fn unit_dropin_dir(&self, unit: &str) -> Result<PathBuf, OsError> {
        validate_zetik_unit(unit)?;
        confine_path(&self.units_dir(), Path::new(&format!("{unit}.d")))
    }

    fn unit_dropin_path(&self, unit: &str, name: &str) -> Result<PathBuf, OsError> {
        validate_zetik_unit(unit)?;
        validate_file_name(name, &[UNIT_DROPIN_SUFFIX])?;
        confine_path(
            &self.units_dir(),
            &Path::new(&format!("{unit}.d")).join(name),
        )
    }
}

impl ApplianceHost for FileApplianceHost {
    fn active_slot(&self) -> Result<SlotId, OsError> {
        let raw = read_bounded(&self.booted_record(), 16, "firmware boot record")?;
        let token = String::from_utf8_lossy(&raw);
        SlotId::parse(token.trim()).ok_or_else(|| OsError::InvalidValue {
            what: "firmware boot record",
            reason: format!("unknown slot `{}`", token.trim()),
        })
    }

    fn slot_capacity(&self, _slot: SlotId, _partition: SlotPartition) -> Result<u64, OsError> {
        Ok(self.config.slot_capacity_bytes)
    }

    fn open_slot_reader(
        &self,
        slot: SlotId,
        partition: SlotPartition,
    ) -> Result<Box<dyn Read + Send>, OsError> {
        let path = self.slot_image(slot, partition);
        let file = File::open(&path).map_err(io_context(format!("opening {}", path.display())))?;
        Ok(Box::new(file))
    }

    fn open_slot_writer(
        &self,
        slot: SlotId,
        partition: SlotPartition,
    ) -> Result<Box<dyn Write + Send>, OsError> {
        self.refuse_active(slot)?;
        let path = self.slot_image(slot, partition);
        let file = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path)
            .map_err(io_context(format!("opening {}", path.display())))?;
        Ok(Box::new(CappedSlotWriter {
            file,
            slot,
            capacity: self.slot_capacity(slot, partition)?,
            written: 0,
        }))
    }

    fn open_uki_writer(&self, slot: SlotId) -> Result<Box<dyn Write + Send>, OsError> {
        self.refuse_active(slot)?;
        let path = self.esp().join(BootEntry::uki_path(slot));
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .map_err(io_context(format!("opening {}", path.display())))?;
        Ok(Box::new(SyncOnFlush { file }))
    }

    fn boot_entries(&self) -> Result<Vec<BootEntry>, OsError> {
        let dir = self.entries_dir();
        let listing =
            fs::read_dir(&dir).map_err(io_context(format!("listing {}", dir.display())))?;
        let mut entries = Vec::new();
        for item in listing {
            let item = item.map_err(io_context(format!("listing {}", dir.display())))?;
            let name = item.file_name().to_string_lossy().into_owned();
            // Boot Loader Specification names are case-sensitive; other vendors' entries are skipped.
            let ours = name
                .strip_prefix("zetik-os-")
                .and_then(|rest| rest.strip_suffix(".conf"))
                .is_some();
            if !ours {
                continue;
            }
            let path = confine_path(&dir, Path::new(&name))?;
            let raw = read_bounded(&path, MAX_BOOT_ENTRY_BYTES, "boot entry")?;
            entries.push(BootEntry::parse(&name, &String::from_utf8_lossy(&raw))?);
        }
        entries.sort_by(boot_order);
        Ok(entries)
    }

    fn write_boot_entry(&self, entry: &BootEntry) -> Result<(), OsError> {
        let stale: Vec<BootEntry> = self
            .boot_entries()?
            .into_iter()
            .filter(|e| e.slot() == entry.slot() && e.file_name() != entry.file_name())
            .collect();
        let path = confine_path(&self.entries_dir(), Path::new(&entry.file_name()))?;
        write_atomic(&path, entry.render().as_bytes())?;
        for old in stale {
            let old_path = confine_path(&self.entries_dir(), Path::new(&old.file_name()))?;
            fs::remove_file(&old_path)
                .map_err(io_context(format!("removing {}", old_path.display())))?;
        }
        Ok(())
    }

    fn remove_boot_entry(&self, slot: SlotId) -> Result<(), OsError> {
        for entry in self
            .boot_entries()?
            .into_iter()
            .filter(|e| e.slot() == slot)
        {
            let path = confine_path(&self.entries_dir(), Path::new(&entry.file_name()))?;
            fs::remove_file(&path).map_err(io_context(format!("removing {}", path.display())))?;
        }
        Ok(())
    }

    fn bless_boot(&self, slot: SlotId) -> Result<(), OsError> {
        let entry = self
            .boot_entries()?
            .into_iter()
            .find(|e| e.slot() == slot)
            .ok_or(OsError::MissingBootEntry { slot })?;
        if entry.is_blessed() {
            return Ok(());
        }
        let blessed = entry.clone().with_counter(None);
        self.rename_entry(&entry, &blessed)
    }

    fn state_root(&self) -> &Path {
        &self.state_root
    }

    fn network_dropins(&self) -> Result<Vec<String>, OsError> {
        let dir = self.network_dir();
        let listing =
            fs::read_dir(&dir).map_err(io_context(format!("listing {}", dir.display())))?;
        let mut names = Vec::new();
        for item in listing {
            let item = item.map_err(io_context(format!("listing {}", dir.display())))?;
            let name = item.file_name().to_string_lossy().into_owned();
            if validate_file_name(&name, &NETWORK_DROPIN_SUFFIXES).is_ok() {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    fn read_network_dropin(&self, name: &str) -> Result<Vec<u8>, OsError> {
        let path = self.dropin_path(name)?;
        read_bounded(&path, MAX_NETWORK_DROPIN_BYTES, "network drop-in")
    }

    fn write_network_dropin(&self, name: &str, contents: &[u8]) -> Result<(), OsError> {
        let path = self.dropin_path(name)?;
        if u64::try_from(contents.len()).unwrap_or(u64::MAX) > MAX_NETWORK_DROPIN_BYTES {
            return Err(OsError::InputTooLarge {
                what: "network drop-in",
                limit: MAX_NETWORK_DROPIN_BYTES,
            });
        }
        write_atomic(&path, contents)
    }

    fn remove_network_dropin(&self, name: &str) -> Result<(), OsError> {
        let path = self.dropin_path(name)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(io_context(format!("removing {}", path.display()))(err)),
        }
    }

    fn unit_dropins(&self, unit: &str) -> Result<Vec<String>, OsError> {
        let dir = self.unit_dropin_dir(unit)?;
        let listing = match fs::read_dir(&dir) {
            Ok(listing) => listing,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(io_context(format!("listing {}", dir.display()))(err)),
        };
        let mut names = Vec::new();
        for item in listing {
            let item = item.map_err(io_context(format!("listing {}", dir.display())))?;
            let name = item.file_name().to_string_lossy().into_owned();
            if validate_file_name(&name, &[UNIT_DROPIN_SUFFIX]).is_ok() {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    fn read_unit_dropin(&self, unit: &str, name: &str) -> Result<Vec<u8>, OsError> {
        let path = self.unit_dropin_path(unit, name)?;
        read_bounded(&path, MAX_UNIT_DROPIN_BYTES, "unit drop-in")
    }

    fn write_unit_dropin(&self, unit: &str, name: &str, contents: &[u8]) -> Result<(), OsError> {
        self.unit_dropin_path(unit, name)?;
        if u64::try_from(contents.len()).unwrap_or(u64::MAX) > MAX_UNIT_DROPIN_BYTES {
            return Err(OsError::InputTooLarge {
                what: "unit drop-in",
                limit: MAX_UNIT_DROPIN_BYTES,
            });
        }
        let dir = self.unit_dropin_dir(unit)?;
        fs::create_dir_all(&dir).map_err(io_context(format!("creating {}", dir.display())))?;
        // Resolve again once the directory exists, so every component is checked.
        let path = self.unit_dropin_path(unit, name)?;
        write_atomic(&path, contents)
    }

    fn remove_unit_dropin(&self, unit: &str, name: &str) -> Result<(), OsError> {
        let path = self.unit_dropin_path(unit, name)?;
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(io_context(format!("removing {}", path.display()))(err)),
        }
    }

    fn edge_endpoint(&self) -> EdgeEndpoint {
        self.config.edge_endpoint
    }

    fn request_reboot(&self, reason: RebootReason) -> Result<(), OsError> {
        let path = self.reboot_journal();
        let mut journal = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(io_context(format!("opening {}", path.display())))?;
        writeln!(journal, "{reason}").map_err(io_context(format!("writing {}", path.display())))?;
        journal
            .sync_all()
            .map_err(io_context(format!("syncing {}", path.display())))
    }
}

struct CappedSlotWriter {
    file: File,
    slot: SlotId,
    capacity: u64,
    written: u64,
}

impl Write for CappedSlotWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        if self.written.saturating_add(len) > self.capacity {
            return Err(io::Error::other(OsError::SlotCapacityExceeded {
                slot: self.slot,
                capacity: self.capacity,
            }));
        }
        let n = self.file.write(buf)?;
        self.written += u64::try_from(n).unwrap_or(u64::MAX);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.sync_all()
    }
}

struct SyncOnFlush {
    file: File,
}

impl Write for SyncOnFlush {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.sync_all()
    }
}
