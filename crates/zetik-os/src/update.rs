//! Staging a verified `.zos` release into the passive A/B Root Slot.
//!
//! [`OsUpdater::stage`] fails closed: every check (path, size caps, both
//! signature components, architecture, payload digests, downgrade, database
//! schema) runs before the passive slot or the ESP is touched. Only then does
//! it snapshot the edge database, stream the payloads into the passive slot,
//! arm a single-shot `+1` boot entry, record the pending-update journal, and
//! ask the host for a reboot.

// Rust guideline compliant 2026-12-12

use std::cmp::Ordering;
use std::io::Write;
use std::path::Path;

use zetik_crypto::CompositeVerifyingKey;

use crate::boot::{ASSESSMENT_TRIES, BootCounter, BootEntry, compare_versions};
use crate::bundle::{
    BundleRejection, MAX_ZOS_UKI_BYTES, OsArch, OsEdition, VerifiedZos, ZosLimits, ZosPayload,
    ZosVerifier,
};
use crate::edge_db;
use crate::error::OsError;
use crate::host::{ApplianceHost, RebootReason};
use crate::journal::{EDGE_DATABASE_FILE, PendingUpdate, SNAPSHOT_DIR, ensure_parent};
use crate::slot::{SlotId, SlotPartition};

/// Outcome of a successful [`OsUpdater::stage`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedUpdate {
    /// Passive slot that now holds the new release.
    pub slot: SlotId,
    /// Version of the staged release.
    pub version: String,
    /// Snapshot file name under the state root's `snapshots/` directory.
    pub snapshot: String,
    /// Edge schema version captured in the snapshot.
    pub snapshot_schema: u32,
}

/// Applies `.zos` OS Update Bundles through an [`ApplianceHost`].
pub struct OsUpdater<'h> {
    host: &'h dyn ApplianceHost,
    root: CompositeVerifyingKey,
    arch: OsArch,
    edition: OsEdition,
}

impl std::fmt::Debug for OsUpdater<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OsUpdater")
            .field("arch", &self.arch)
            .field("edition", &self.edition)
            .finish_non_exhaustive()
    }
}

impl<'h> OsUpdater<'h> {
    /// Creates an updater trusting the Cold Root key `root` on an `arch` appliance.
    #[must_use]
    pub fn new(host: &'h dyn ApplianceHost, root: CompositeVerifyingKey, arch: OsArch) -> Self {
        Self {
            host,
            root,
            arch,
            edition: OsEdition::Community,
        }
    }

    /// Pins the updater to accept bundles for `edition` only.
    #[must_use]
    pub const fn with_edition(mut self, edition: OsEdition) -> Self {
        self.edition = edition;
        self
    }

    /// Verifies the bundle `name` under `inbox` without staging it.
    ///
    /// Payload caps come from the passive slot's partition capacities, so a
    /// bundle that verifies also fits the slot.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`ZosVerifier::verify`], plus
    /// [`BundleRejection::NotNewer`] for a release that is not newer than the
    /// running one.
    pub fn verify(&self, inbox: &Path, name: &Path) -> Result<VerifiedZos, OsError> {
        let passive = self.host.active_slot()?.other();
        let limits = ZosLimits {
            rootfs_bytes: self.host.slot_capacity(passive, SlotPartition::Root)?,
            verity_bytes: self.host.slot_capacity(passive, SlotPartition::Verity)?,
            uki_bytes: MAX_ZOS_UKI_BYTES,
        };
        let verified = ZosVerifier::new(self.root.clone(), self.arch, limits)
            .with_edition(self.edition)
            .verify(inbox, name)?;
        if let Some(running) = self.running_version()?
            && compare_versions(&verified.manifest().version, &running) != Ordering::Greater
        {
            return Err(OsError::BundleRejected {
                reason: BundleRejection::NotNewer {
                    running,
                    offered: verified.manifest().version.clone(),
                },
            });
        }
        Ok(verified)
    }

    /// Verifies and stages the bundle `name` under `inbox` into the passive slot.
    ///
    /// On success the passive slot holds the new release, its boot entry has
    /// one try left, the edge database snapshot and journal are on disk, and a
    /// reboot with [`RebootReason::UpdateStaged`] was requested.
    ///
    /// # Errors
    ///
    /// Returns [`OsError::InvalidValue`] when an update is already pending or
    /// the edge database is missing or unreadable, the errors of
    /// [`OsUpdater::verify`], [`BundleRejection::SchemaTooOld`] when the
    /// database predates the release, and host write errors. Every error
    /// before the snapshot leaves the passive slot and the ESP untouched.
    ///
    /// # Passive slot on a late failure
    ///
    /// [`OsUpdater::verify`] decompresses every payload and checks every
    /// digest, compressed and decompressed, before any slot writer opens, so a
    /// tampered or corrupt bundle never reaches the passive slot. The payloads
    /// are then decompressed a second time while they are written, and checked
    /// again. That second pass fails only if the bundle file changes on disk
    /// after verification, or on a write error. By then the old passive boot
    /// entry is removed and the slot is partly overwritten: the passive release
    /// is lost, the active slot keeps booting, and a new update must be staged.
    /// Buffering the payloads to avoid this would need a slot-sized scratch
    /// area, which the appliance does not have.
    pub fn stage(&self, inbox: &Path, name: &Path) -> Result<StagedUpdate, OsError> {
        if PendingUpdate::load(self.host)?.is_some() {
            return Err(OsError::InvalidValue {
                what: "update state",
                reason: "an update is already pending boot assessment".to_owned(),
            });
        }
        let mut verified = self.verify(inbox, name)?;
        let manifest = verified.manifest().clone();

        let live = self.host.state_path(Path::new(EDGE_DATABASE_FILE))?;
        let schema = edge_db::schema_version(&live)?;
        if schema < manifest.min_schema_version {
            return Err(OsError::BundleRejected {
                reason: BundleRejection::SchemaTooOld {
                    required: manifest.min_schema_version,
                    found: schema,
                },
            });
        }

        let active = self.host.active_slot()?;
        let passive = active.other();
        let previous_version = self.running_version()?;
        let snapshot = format!("pre-update-{}.sqlite", manifest.version);
        let snapshot_path = self
            .host
            .state_path(&Path::new(SNAPSHOT_DIR).join(&snapshot))?;
        ensure_parent(&snapshot_path)?;
        edge_db::snapshot(&live, &snapshot_path)?;

        // The old passive entry would boot a half-written slot.
        self.host.remove_boot_entry(passive)?;
        for (payload, partition) in [
            (ZosPayload::Rootfs, SlotPartition::Root),
            (ZosPayload::Verity, SlotPartition::Verity),
        ] {
            let writer = self.host.open_slot_writer(passive, partition)?;
            stream(&mut verified, payload, writer)?;
        }
        let uki = self.host.open_uki_writer(passive)?;
        stream(&mut verified, ZosPayload::Uki, uki)?;

        let entry = BootEntry::new(passive, manifest.version.clone())?.with_tries(ASSESSMENT_TRIES);
        self.host.write_boot_entry(&entry)?;
        PendingUpdate {
            slot: passive,
            previous_slot: active,
            version: manifest.version.clone(),
            previous_version,
            snapshot: snapshot.clone(),
            snapshot_schema: schema,
            verity_roothash: manifest.verity_roothash.clone(),
            restored: false,
            failure: None,
            dropped_ledger_rows: None,
            dropped_ledger_head: None,
        }
        .store(self.host)?;
        self.host.request_reboot(RebootReason::UpdateStaged)?;
        Ok(StagedUpdate {
            slot: passive,
            version: manifest.version,
            snapshot,
            snapshot_schema: schema,
        })
    }

    /// Returns the version in the boot entry of the active slot, if it has one.
    fn running_version(&self) -> Result<Option<String>, OsError> {
        let active = self.host.active_slot()?;
        Ok(self
            .host
            .boot_entries()?
            .into_iter()
            .find(|entry| entry.slot() == active)
            .map(|entry| entry.version().to_owned()))
    }
}

/// Slots of an accepted [`request_operator_rollback`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OperatorRollback {
    /// Slot that was running and is now demoted.
    pub from_slot: SlotId,
    /// Slot firmware boots next.
    pub to_slot: SlotId,
}

/// Failure reason recorded for an operator-requested rollback.
const OPERATOR_ROLLBACK_REASON: &str = "operator requested an A/B rollback";

/// Rolls the running release back to the other slot, like a failed update.
///
/// The rollback reuses the failed-update path. It writes a pending-update
/// journal that names the running slot as the failed one and the update
/// snapshot `pre-update-<running version>.sqlite`. It then demotes the running
/// boot entry and asks for a reboot with [`RebootReason::Operator`]. On the
/// fallback boot, [`crate::prepare_boot`] restores that snapshot when the live
/// database has a newer schema or is unreadable. [`crate::BootAssessor`] then
/// records `SYSTEM_UPDATE_ROLLBACK` and removes the demoted entry.
///
/// The journal's `verity_roothash` is empty: the running release's manifest
/// is gone, and the field is informational on this path.
///
/// # Errors
///
/// Returns [`OsError::InvalidValue`], with nothing changed, when an update is
/// pending, the fallback slot has no bootable entry, the running slot has no
/// entry, or the running release's update snapshot is missing or unreadable.
/// A release that never came through an update has no snapshot, so it cannot
/// be rolled back this way. Host write errors come back as they are.
pub fn request_operator_rollback(host: &dyn ApplianceHost) -> Result<OperatorRollback, OsError> {
    let refused = |reason: String| OsError::InvalidValue {
        what: "operator rollback",
        reason,
    };
    if PendingUpdate::load(host)?.is_some() {
        return Err(refused(
            "an update is pending boot assessment; rollback refused".to_owned(),
        ));
    }
    let active = host.active_slot()?;
    let fallback = active.other();
    let entries = host.boot_entries()?;
    let Some(target) = entries.iter().find(|e| e.slot() == fallback && !e.is_bad()) else {
        return Err(refused(format!(
            "no bootable entry for fallback slot {fallback}; rollback refused"
        )));
    };
    let Some(current) = entries.iter().find(|e| e.slot() == active) else {
        return Err(refused(format!(
            "active slot {active} has no boot entry; rollback refused"
        )));
    };
    let snapshot = format!("pre-update-{}.sqlite", current.version());
    let snapshot_path = host.state_path(&Path::new(SNAPSHOT_DIR).join(&snapshot))?;
    if !snapshot_path.is_file() {
        return Err(refused(format!(
            "no update snapshot {snapshot} for release {}; rollback refused",
            current.version()
        )));
    }
    let snapshot_schema = edge_db::schema_version(&snapshot_path).map_err(|err| {
        refused(format!(
            "update snapshot {snapshot} is unreadable ({err}); rollback refused"
        ))
    })?;
    PendingUpdate {
        slot: active,
        previous_slot: fallback,
        version: current.version().to_owned(),
        previous_version: Some(target.version().to_owned()),
        snapshot,
        snapshot_schema,
        verity_roothash: Vec::new(),
        restored: false,
        failure: Some(OPERATOR_ROLLBACK_REASON.to_owned()),
        dropped_ledger_rows: None,
        dropped_ledger_head: None,
    }
    .store(host)?;
    let demoted = current.clone().with_counter(Some(BootCounter {
        tries_left: 0,
        tries_done: 1,
    }));
    host.write_boot_entry(&demoted)?;
    host.request_reboot(RebootReason::Operator)?;
    Ok(OperatorRollback {
        from_slot: active,
        to_slot: fallback,
    })
}

/// Streams `payload` into `writer` and flushes it to durable storage.
fn stream(
    verified: &mut VerifiedZos,
    payload: ZosPayload,
    mut writer: Box<dyn Write + Send>,
) -> Result<(), OsError> {
    let _ = verified.write_payload(payload, &mut writer)?;
    writer
        .flush()
        .map_err(|err| OsError::from_io(format!("flushing the {payload} image"), err))
}
