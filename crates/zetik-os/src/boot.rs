//! Boot Loader Specification entries with systemd-boot boot counting.

// Rust guideline compliant 2026-12-12

use std::cmp::Ordering;

use crate::error::OsError;
use crate::slot::SlotId;

/// Largest boot entry file the parser accepts, in bytes.
pub const MAX_BOOT_ENTRY_BYTES: u64 = 4096;

/// Boot attempts granted to a freshly staged slot before it counts as bad.
///
/// A single try makes the Boot Assessment Window decisive: a slot that is not
/// blessed during its first boot is skipped by firmware on the next one.
pub const ASSESSMENT_TRIES: u32 = 1;

/// Directory of boot entries relative to the ESP root.
pub const BOOT_ENTRIES_DIR: &str = "loader/entries";

/// Directory of unified kernel images relative to the ESP root.
pub const UKI_DIR: &str = "EFI/Linux";

const ENTRY_PREFIX: &str = "zetik-os-";
const ENTRY_SUFFIX: &str = ".conf";
const MAX_VERSION_BYTES: usize = 64;

/// systemd-boot counter carried in a boot entry file name (`+LEFT-DONE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BootCounter {
    /// Boot attempts left before firmware treats the entry as bad.
    pub tries_left: u32,
    /// Boot attempts already consumed.
    pub tries_done: u32,
}

/// One Boot Loader Specification entry pointing at an A/B Root Slot.
///
/// The file name is `zetik-os-{a|b}.conf` once blessed and
/// `zetik-os-{a|b}+LEFT-DONE.conf` while under assessment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BootEntry {
    slot: SlotId,
    version: String,
    counter: Option<BootCounter>,
}

impl BootEntry {
    /// Creates a blessed entry (no boot counter) for `slot` running `version`.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidValue`] when `version` is empty, longer than
    /// 64 bytes, or holds bytes other than ASCII letters, digits, `.`, `_`, `-`.
    pub fn new(slot: SlotId, version: impl Into<String>) -> Result<Self, OsError> {
        let version = version.into();
        validate_version(&version)?;
        Ok(Self {
            slot,
            version,
            counter: None,
        })
    }

    /// Returns the entry with a fresh counter of `tries_left` attempts.
    #[must_use]
    pub fn with_tries(mut self, tries_left: u32) -> Self {
        self.counter = Some(BootCounter {
            tries_left,
            tries_done: 0,
        });
        self
    }

    /// Returns the entry with an explicit counter, or blessed when `None`.
    #[must_use]
    pub fn with_counter(mut self, counter: Option<BootCounter>) -> Self {
        self.counter = counter;
        self
    }

    /// Returns the slot this entry boots.
    #[must_use]
    pub fn slot(&self) -> SlotId {
        self.slot
    }

    /// Returns the OS version this entry boots.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Returns the boot counter, or `None` once the entry is blessed.
    #[must_use]
    pub fn counter(&self) -> Option<BootCounter> {
        self.counter
    }

    /// Reports whether the entry passed assessment (no counter left in its name).
    #[must_use]
    pub fn is_blessed(&self) -> bool {
        self.counter.is_none()
    }

    /// Reports whether firmware treats the entry as bad (zero tries left).
    #[must_use]
    pub fn is_bad(&self) -> bool {
        self.counter.is_some_and(|c| c.tries_left == 0)
    }

    /// Returns the ESP file name, including the boot counter suffix.
    #[must_use]
    pub fn file_name(&self) -> String {
        let slot = self.slot.as_str();
        match self.counter {
            None => format!("{ENTRY_PREFIX}{slot}{ENTRY_SUFFIX}"),
            Some(c) => format!(
                "{ENTRY_PREFIX}{slot}+{}-{}{ENTRY_SUFFIX}",
                c.tries_left, c.tries_done
            ),
        }
    }

    /// Returns the unified kernel image path the entry loads, relative to the ESP.
    #[must_use]
    pub fn uki_path(slot: SlotId) -> String {
        format!("{UKI_DIR}/zetik-{}.efi", slot.as_str())
    }

    /// Renders the entry file body.
    #[must_use]
    pub fn render(&self) -> String {
        format!(
            "title Zetik OS {version} (slot {slot})\nversion {version}\nefi /{uki}\n",
            version = self.version,
            slot = self.slot,
            uki = Self::uki_path(self.slot),
        )
    }

    /// Parses an entry from its ESP file name and body.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::MalformedBootEntry`] when the name is not a Zetik OS
    /// entry, the counter is not numeric, the body exceeds
    /// [`MAX_BOOT_ENTRY_BYTES`], or `version`/`efi` disagree with the name.
    pub fn parse(file_name: &str, body: &str) -> Result<Self, OsError> {
        let malformed = |reason: &str| OsError::MalformedBootEntry {
            name: file_name.to_owned(),
            reason: reason.to_owned(),
        };
        if u64::try_from(body.len()).unwrap_or(u64::MAX) > MAX_BOOT_ENTRY_BYTES {
            return Err(malformed("entry body is too large"));
        }
        let stem = file_name
            .strip_prefix(ENTRY_PREFIX)
            .and_then(|rest| rest.strip_suffix(ENTRY_SUFFIX))
            .ok_or_else(|| malformed("not a Zetik OS boot entry name"))?;
        let (slot_token, counter) = match stem.split_once('+') {
            None => (stem, None),
            Some((slot_token, counter)) => (
                slot_token,
                Some(parse_counter(counter).ok_or_else(|| malformed("invalid boot counter"))?),
            ),
        };
        let slot = SlotId::parse(slot_token).ok_or_else(|| malformed("unknown slot"))?;
        let mut version = None;
        let mut efi = None;
        for line in body.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            match key {
                "version" => version = Some(value.trim().to_owned()),
                "efi" => efi = Some(value.trim().to_owned()),
                _ => {}
            }
        }
        let version = version.ok_or_else(|| malformed("missing version line"))?;
        if efi.as_deref() != Some(format!("/{}", Self::uki_path(slot)).as_str()) {
            return Err(malformed("efi line does not match the slot"));
        }
        let entry = Self::new(slot, version).map_err(|_| malformed("invalid version"))?;
        Ok(entry.with_counter(counter))
    }
}

/// Orders entries the way firmware picks them: good before bad, newest first.
///
/// Versions compare segment by segment, numerically when both segments are
/// digits; ties fall back to slot order so the result is deterministic.
#[must_use]
pub fn boot_order(a: &BootEntry, b: &BootEntry) -> Ordering {
    a.is_bad()
        .cmp(&b.is_bad())
        .then_with(|| compare_versions(b.version(), a.version()))
        .then_with(|| a.slot().cmp(&b.slot()))
}

/// Compares two version strings segment by segment, numeric segments as numbers.
#[must_use]
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let mut left = a.split(['.', '-', '_']);
    let mut right = b.split(['.', '-', '_']);
    loop {
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ordering = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(x), Ok(y)) => x.cmp(&y),
                    _ => x.cmp(y),
                };
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
        }
    }
}

fn parse_counter(raw: &str) -> Option<BootCounter> {
    let (left, done) = match raw.split_once('-') {
        Some((left, done)) => (left, done),
        None => (raw, "0"),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(left) || !digits(done) {
        return None;
    }
    Some(BootCounter {
        tries_left: left.parse().ok()?,
        tries_done: done.parse().ok()?,
    })
}

fn validate_version(version: &str) -> Result<(), OsError> {
    let ok = !version.is_empty()
        && version.len() <= MAX_VERSION_BYTES
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(OsError::InvalidValue {
            what: "OS version",
            reason: format!(
                "`{version}` must be 1-{MAX_VERSION_BYTES} ASCII letters, digits, '.', '_' or '-'"
            ),
        })
    }
}
