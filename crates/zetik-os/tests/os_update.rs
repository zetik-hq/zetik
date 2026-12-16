//! Staging a `.zos` release: fail closed before the passive slot, then flash and arm `+1`.

#![expect(
    clippy::expect_used,
    reason = "integration test helpers assert via expect"
)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rusqlite::Connection;
use tempfile::TempDir;
use zetik_crypto::{CompositeSigningKey, Domain, SuiteId};
use zetik_os::{
    ApplianceHost, BootCounter, BootEntry, BundleRejection, EDGE_DATABASE_FILE, FileApplianceHost,
    FileHostConfig, OsArch, OsError, OsUpdateManifest, OsUpdater, PendingUpdate, RebootReason,
    SNAPSHOT_DIR, SlotId, SlotPartition, ZosPayloads, seal_zos,
};

const ROOTFS: &[u8] = &[0x11; 9_000];
const VERITY: &[u8] = &[0x22; 1_500];
const UKI: &[u8] = &[0x33; 3_000];
const ROOTHASH: [u8; 32] = [0xAB; 32];
const OLD_ROOTFS: &[u8] = &[0x77; 4_000];
const OLD_UKI: &[u8] = &[0x66; 500];
const VERSION: &str = "2027.1.0";
const RUNNING: &str = "2026.12.0";
const LIVE_SCHEMA: u32 = 5;

fn cold_root() -> &'static CompositeSigningKey {
    static KEY: OnceLock<CompositeSigningKey> = OnceLock::new();
    KEY.get_or_init(|| {
        CompositeSigningKey::from_seed(SuiteId::Ed25519SlhDsaSha2_256s, &[0x5A; 64])
            .expect("cold root key")
    })
}

fn payloads() -> ZosPayloads<'static> {
    ZosPayloads {
        rootfs: ROOTFS,
        verity: VERITY,
        uki: UKI,
    }
}

fn manifest(arch: OsArch) -> OsUpdateManifest {
    OsUpdateManifest::for_payloads(VERSION, arch, ROOTHASH.to_vec(), 3, &payloads())
        .expect("manifest")
}

/// Sealed bundles are cached: SLH-DSA signing takes seconds per call.
fn bundle(arch: OsArch) -> Vec<u8> {
    static X86_64: OnceLock<Vec<u8>> = OnceLock::new();
    static AARCH64: OnceLock<Vec<u8>> = OnceLock::new();
    let cell = match arch {
        OsArch::Aarch64 => &AARCH64,
        _ => &X86_64,
    };
    cell.get_or_init(|| seal_zos(&manifest(arch), &payloads(), cold_root()).expect("seal"))
        .clone()
}

/// A bundle whose signed manifest pins another rootfs digest.
fn digest_mismatch_bundle() -> Vec<u8> {
    static CELL: OnceLock<Vec<u8>> = OnceLock::new();
    CELL.get_or_init(|| {
        let other = ZosPayloads {
            rootfs: &[0x12; 9_000],
            ..payloads()
        };
        let pinned =
            OsUpdateManifest::for_payloads(VERSION, OsArch::X86_64, ROOTHASH.to_vec(), 3, &other)
                .expect("manifest");
        seal_zos(&pinned, &payloads(), cold_root()).expect("seal")
    })
    .clone()
}

fn signature_offset(bytes: &[u8]) -> usize {
    let len = u32::from_be_bytes(bytes[9..13].try_into().expect("len"));
    13 + usize::try_from(len).expect("usize") + 4
}

/// A sealed bundle whose UKI stream is re-encoded: same image, other bytes.
fn re_encoded_uki_bundle() -> Vec<u8> {
    let bytes = bundle(OsArch::X86_64);
    let sig_at = signature_offset(&bytes);
    let sig_len = u32::from_be_bytes(bytes[sig_at - 4..sig_at].try_into().expect("len"));
    let mut at = sig_at + usize::try_from(sig_len).expect("usize");
    for _ in 0..2 {
        let len = u64::from_be_bytes(bytes[at..at + 8].try_into().expect("len"));
        at += 8 + usize::try_from(len).expect("usize");
    }
    let stored = ruzstd::encoding::compress_to_vec(
        payloads().uki,
        ruzstd::encoding::CompressionLevel::Uncompressed,
    );
    let mut out = bytes[..at].to_vec();
    out.extend_from_slice(&u64::try_from(stored.len()).expect("u64").to_be_bytes());
    out.extend_from_slice(&stored);
    out
}

fn wrong_domain_bundle() -> Vec<u8> {
    static CELL: OnceLock<Vec<u8>> = OnceLock::new();
    CELL.get_or_init(|| {
        let mut bytes = bundle(OsArch::X86_64);
        let sig_at = signature_offset(&bytes);
        let mut message = bytes[..9].to_vec();
        message.extend_from_slice(&bytes[13..sig_at - 4]);
        let wrong = cold_root()
            .sign(Domain::License, &message)
            .expect("sign")
            .to_bytes();
        bytes[sig_at..sig_at + wrong.len()].copy_from_slice(&wrong);
        bytes
    })
    .clone()
}

fn flipped(offset_in_signature: usize) -> Vec<u8> {
    let mut bytes = bundle(OsArch::X86_64);
    let at = signature_offset(&bytes) + offset_in_signature;
    bytes[at] ^= 0x01;
    bytes
}

/// An appliance running `RUNNING` from slot A, with an older release in slot B.
struct Appliance {
    _dir: TempDir,
    host: FileApplianceHost,
    inbox: PathBuf,
}

impl Appliance {
    fn new(running_version: &str) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let host = FileApplianceHost::create(
            dir.path().join("machine"),
            FileHostConfig {
                slot_capacity_bytes: 64 * 1024,
                ..FileHostConfig::default()
            },
        )
        .expect("host");
        host.write_boot_entry(&BootEntry::new(SlotId::A, running_version).expect("entry"))
            .expect("entry a");
        host.write_boot_entry(&BootEntry::new(SlotId::B, "2026.11.0").expect("entry"))
            .expect("entry b");
        let mut root = host
            .open_slot_writer(SlotId::B, SlotPartition::Root)
            .expect("slot b");
        root.write_all(OLD_ROOTFS).expect("old rootfs");
        root.flush().expect("flush");
        let mut uki = host.open_uki_writer(SlotId::B).expect("uki b");
        uki.write_all(OLD_UKI).expect("old uki");
        uki.flush().expect("flush");
        create_edge_db(&host.state_root().join(EDGE_DATABASE_FILE), LIVE_SCHEMA);
        let inbox = dir.path().join("inbox");
        fs::create_dir(&inbox).expect("inbox");
        Self {
            _dir: dir,
            host,
            inbox,
        }
    }

    fn drop_bundle(&self, bytes: &[u8]) {
        fs::write(self.inbox.join("update.zos"), bytes).expect("write bundle");
    }

    fn stage(&self) -> Result<zetik_os::StagedUpdate, OsError> {
        OsUpdater::new(&self.host, cold_root().verifying_key(), OsArch::X86_64)
            .stage(&self.inbox, Path::new("update.zos"))
    }

    /// Every slot image and ESP file, by path.
    fn fingerprint(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        for dir in [self.host.root().join("slots"), self.host.esp()] {
            collect(&dir, &mut files);
        }
        files
    }
}

fn collect(dir: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            collect(&path, files);
        } else {
            let _ = files.insert(path.clone(), fs::read(&path).expect("read"));
        }
    }
}

fn create_edge_db(path: &Path, schema: u32) {
    let conn = Connection::open(path).expect("db");
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS schema_migrations (
             version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at_ms INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS labels (id INTEGER PRIMARY KEY, body TEXT NOT NULL);
         INSERT INTO labels (body) VALUES ('kept across the update');",
    )
    .expect("schema");
    conn.execute(
        "INSERT INTO schema_migrations (version, name, applied_at_ms) VALUES (?1, 'test', 0)",
        [schema],
    )
    .expect("migration");
}

fn read_partition(host: &FileApplianceHost, slot: SlotId, partition: SlotPartition) -> Vec<u8> {
    let mut out = Vec::new();
    host.open_slot_reader(slot, partition)
        .expect("reader")
        .read_to_end(&mut out)
        .expect("read");
    out
}

#[test]
fn a_valid_update_flashes_the_passive_slot_and_arms_a_single_shot_entry() {
    let appliance = Appliance::new(RUNNING);
    let active_root = read_partition(&appliance.host, SlotId::A, SlotPartition::Root);
    appliance.drop_bundle(&bundle(OsArch::X86_64));

    let staged = appliance.stage().expect("stage");
    assert_eq!(staged.slot, SlotId::B);
    assert_eq!(staged.version, VERSION);
    assert_eq!(staged.snapshot_schema, LIVE_SCHEMA);

    let host = &appliance.host;
    assert_eq!(read_partition(host, SlotId::B, SlotPartition::Root), ROOTFS);
    assert_eq!(
        read_partition(host, SlotId::B, SlotPartition::Verity),
        VERITY
    );
    assert_eq!(
        fs::read(host.esp().join(BootEntry::uki_path(SlotId::B))).expect("uki"),
        UKI
    );
    assert_eq!(
        read_partition(host, SlotId::A, SlotPartition::Root),
        active_root,
        "the active slot is untouched"
    );

    let entries = host.boot_entries().expect("entries");
    let new_entry = entries
        .iter()
        .find(|e| e.slot() == SlotId::B)
        .expect("slot b entry");
    assert_eq!(new_entry.version(), VERSION);
    assert_eq!(
        new_entry.counter(),
        Some(BootCounter {
            tries_left: 1,
            tries_done: 0
        })
    );
    let running = entries
        .iter()
        .find(|e| e.slot() == SlotId::A)
        .expect("slot a entry");
    assert!(running.is_blessed(), "the fallback entry stays blessed");
    assert_eq!(running.version(), RUNNING);

    let snapshot = host.state_root().join(SNAPSHOT_DIR).join(&staged.snapshot);
    let conn = Connection::open(&snapshot).expect("snapshot opens");
    let body: String = conn
        .query_row("SELECT body FROM labels", [], |row| row.get(0))
        .expect("snapshot holds the live rows");
    assert_eq!(body, "kept across the update");

    let pending = PendingUpdate::load(host)
        .expect("journal")
        .expect("pending");
    assert_eq!(pending.slot, SlotId::B);
    assert_eq!(pending.previous_slot, SlotId::A);
    assert_eq!(pending.previous_version.as_deref(), Some(RUNNING));
    assert_eq!(pending.snapshot, staged.snapshot);
    assert_eq!(pending.verity_roothash, ROOTHASH);
    assert!(!pending.restored);
    assert_eq!(
        host.reboot_requests().expect("reboots"),
        [RebootReason::UpdateStaged]
    );

    assert_eq!(host.simulate_reboot().expect("reboot"), SlotId::B);
    let second = appliance.stage();
    assert!(
        matches!(
            second,
            Err(OsError::InvalidValue {
                what: "update state",
                ..
            })
        ),
        "a pending update blocks another one: {second:?}"
    );
}

enum Expect {
    Rejected(BundleRejection),
    TooLarge,
    Symlink,
}

type RejectionCase = (&'static str, Box<dyn Fn(&Appliance)>, Expect);

fn rejection_cases() -> Vec<RejectionCase> {
    vec![
        (
            "Ed25519 tamper",
            Box::new(|a: &Appliance| a.drop_bundle(&flipped(1 + 10))),
            Expect::Rejected(BundleRejection::Signature),
        ),
        (
            "SLH-DSA tamper",
            Box::new(|a: &Appliance| a.drop_bundle(&flipped(1 + 64 + 100))),
            Expect::Rejected(BundleRejection::Signature),
        ),
        (
            "wrong domain",
            Box::new(|a: &Appliance| a.drop_bundle(&wrong_domain_bundle())),
            Expect::Rejected(BundleRejection::Signature),
        ),
        (
            "arch mismatch",
            Box::new(|a: &Appliance| a.drop_bundle(&bundle(OsArch::Aarch64))),
            Expect::Rejected(BundleRejection::ArchMismatch {
                expected: OsArch::X86_64,
                found: OsArch::Aarch64,
            }),
        ),
        (
            "payload digest mismatch",
            Box::new(|a: &Appliance| a.drop_bundle(&digest_mismatch_bundle())),
            Expect::Rejected(BundleRejection::PayloadDigest(zetik_os::ZosPayload::Rootfs)),
        ),
        (
            "re-encoded payload stream",
            Box::new(|a: &Appliance| a.drop_bundle(&re_encoded_uki_bundle())),
            Expect::Rejected(BundleRejection::PayloadDigest(zetik_os::ZosPayload::Uki)),
        ),
        (
            "oversized bundle",
            Box::new(|a: &Appliance| {
                let file = fs::File::create(a.inbox.join("update.zos")).expect("create");
                file.set_len(zetik_os::MAX_ZOS_BUNDLE_BYTES + 1)
                    .expect("sparse file");
            }),
            Expect::TooLarge,
        ),
        (
            "symlink escaping the inbox",
            Box::new(|a: &Appliance| {
                let outside = a.inbox.parent().expect("parent").join("outside.zos");
                fs::write(&outside, bundle(OsArch::X86_64)).expect("outside");
                std::os::unix::fs::symlink(&outside, a.inbox.join("update.zos")).expect("link");
            }),
            Expect::Symlink,
        ),
        (
            "downgrade or replay",
            Box::new(|a: &Appliance| {
                a.host
                    .write_boot_entry(&BootEntry::new(SlotId::A, VERSION).expect("entry"))
                    .expect("entry");
                a.drop_bundle(&bundle(OsArch::X86_64));
            }),
            Expect::Rejected(BundleRejection::NotNewer {
                running: VERSION.to_owned(),
                offered: VERSION.to_owned(),
            }),
        ),
        (
            "database schema too old",
            Box::new(|a: &Appliance| {
                let db = a.host.state_root().join(EDGE_DATABASE_FILE);
                let conn = Connection::open(db).expect("db");
                let _ = conn
                    .execute("DELETE FROM schema_migrations", [])
                    .expect("reset");
                let _ = conn
                    .execute("INSERT INTO schema_migrations VALUES (2, 'old', 0)", [])
                    .expect("old schema");
                a.drop_bundle(&bundle(OsArch::X86_64));
            }),
            Expect::Rejected(BundleRejection::SchemaTooOld {
                required: 3,
                found: 2,
            }),
        ),
    ]
}

#[test]
fn rejected_bundles_leave_the_passive_slot_and_boot_entries_untouched() {
    for (name, arrange, expected) in rejection_cases() {
        let appliance = Appliance::new(RUNNING);
        arrange(&appliance);
        let before = appliance.fingerprint();
        let result = appliance.stage();
        match (&result, &expected) {
            (Err(OsError::BundleRejected { reason }), Expect::Rejected(want)) => {
                assert_eq!(reason, want, "{name}");
            }
            (Err(OsError::InputTooLarge { .. }), Expect::TooLarge)
            | (Err(OsError::SymlinkRefused { .. }), Expect::Symlink) => {}
            _ => panic!("{name}: unexpected result {result:?}"),
        }
        assert_eq!(
            appliance.fingerprint(),
            before,
            "{name}: slots and ESP untouched"
        );
        assert!(
            PendingUpdate::load(&appliance.host)
                .expect("journal")
                .is_none(),
            "{name}: no journal"
        );
        assert!(
            appliance
                .host
                .reboot_requests()
                .expect("reboots")
                .is_empty(),
            "{name}: no reboot"
        );
        assert!(
            !appliance.host.state_root().join(SNAPSHOT_DIR).exists(),
            "{name}: no snapshot"
        );
    }
}

#[test]
fn a_bundle_name_escaping_the_inbox_is_refused_before_reading() {
    let appliance = Appliance::new(RUNNING);
    appliance.drop_bundle(&bundle(OsArch::X86_64));
    let before = appliance.fingerprint();
    let escape = OsUpdater::new(&appliance.host, cold_root().verifying_key(), OsArch::X86_64)
        .stage(&appliance.inbox, Path::new("../inbox/update.zos"));
    assert!(
        matches!(escape, Err(OsError::PathEscape { .. })),
        "{escape:?}"
    );
    assert_eq!(appliance.fingerprint(), before);
}

#[test]
fn a_bundle_larger_than_the_passive_slot_is_refused_before_writing() {
    let appliance = Appliance::new(RUNNING);
    appliance.drop_bundle(&bundle(OsArch::X86_64));
    let small = FileApplianceHost::create(
        appliance.host.root(),
        FileHostConfig {
            slot_capacity_bytes: 8_000,
            ..FileHostConfig::default()
        },
    )
    .expect("small host");
    let before = appliance.fingerprint();
    let result = OsUpdater::new(&small, cold_root().verifying_key(), OsArch::X86_64)
        .stage(&appliance.inbox, Path::new("update.zos"));
    assert!(
        matches!(result, Err(OsError::InputTooLarge { limit: 8_000, .. })),
        "{result:?}"
    );
    assert_eq!(appliance.fingerprint(), before);
}

#[test]
fn a_missing_edge_database_refuses_the_update() {
    let appliance = Appliance::new(RUNNING);
    appliance.drop_bundle(&bundle(OsArch::X86_64));
    for suffix in ["", "-wal", "-shm"] {
        let path = appliance
            .host
            .state_root()
            .join(format!("{EDGE_DATABASE_FILE}{suffix}"));
        let _ = fs::remove_file(path);
    }
    let before = appliance.fingerprint();
    let result = appliance.stage();
    assert!(
        matches!(
            result,
            Err(OsError::InvalidValue {
                what: "edge database",
                ..
            })
        ),
        "{result:?}"
    );
    assert_eq!(appliance.fingerprint(), before);
}
