//! systemd-boot boot counting: a staged slot boots once, then is blessed or rolled back.

#![expect(
    clippy::expect_used,
    reason = "integration test helpers assert via expect"
)]

use std::io::Write;

use tempfile::tempdir;
use zetik_os::{
    ASSESSMENT_TRIES, ApplianceHost, BootCounter, BootEntry, FileApplianceHost, FileHostConfig,
    OsError, RebootReason, SlotId, compare_versions,
};

fn factory_host(dir: &std::path::Path) -> FileApplianceHost {
    let host = FileApplianceHost::create(dir, FileHostConfig::default()).expect("create host");
    host.write_boot_entry(&BootEntry::new(SlotId::A, "1.0.0").expect("entry"))
        .expect("write factory entry");
    host
}

fn stage_update(host: &FileApplianceHost, version: &str) {
    let mut uki = host.open_uki_writer(SlotId::B).expect("uki writer");
    uki.write_all(b"MZ unified kernel image")
        .expect("write uki");
    uki.flush().expect("flush uki");
    host.write_boot_entry(
        &BootEntry::new(SlotId::B, version)
            .expect("entry")
            .with_tries(ASSESSMENT_TRIES),
    )
    .expect("write staged entry");
}

#[test]
fn entry_file_names_follow_the_boot_loader_specification() {
    let blessed = BootEntry::new(SlotId::A, "1.0.0").expect("entry");
    assert_eq!(blessed.file_name(), "zetik-os-a.conf");
    let staged = BootEntry::new(SlotId::B, "1.1.0")
        .expect("entry")
        .with_tries(1);
    assert_eq!(staged.file_name(), "zetik-os-b+1-0.conf");
    assert_eq!(BootEntry::uki_path(SlotId::B), "EFI/Linux/zetik-b.efi");
}

#[test]
fn rendered_entries_parse_back_to_the_same_value() {
    let entry = BootEntry::new(SlotId::B, "2.3.4-rc1")
        .expect("entry")
        .with_counter(Some(BootCounter {
            tries_left: 0,
            tries_done: 1,
        }));
    let parsed = BootEntry::parse(&entry.file_name(), &entry.render()).expect("parse");
    assert_eq!(parsed, entry);
    assert!(parsed.is_bad());
}

#[test]
fn malformed_entries_and_versions_are_rejected() {
    let body = BootEntry::new(SlotId::A, "1.0.0").expect("entry").render();
    for name in ["zetik-os-c.conf", "zetik-os-a+x-0.conf", "other.conf"] {
        assert!(
            matches!(
                BootEntry::parse(name, &body),
                Err(OsError::MalformedBootEntry { .. })
            ),
            "{name}"
        );
    }
    let wrong_efi = body.replace("zetik-a.efi", "zetik-b.efi");
    assert!(BootEntry::parse("zetik-os-a.conf", &wrong_efi).is_err());
    assert!(BootEntry::parse("zetik-os-a.conf", &"x".repeat(5000)).is_err());
    for version in ["", "1.0 evil", "1.0\nefi /x", &"9".repeat(65)] {
        assert!(BootEntry::new(SlotId::A, version).is_err(), "{version:?}");
    }
}

#[test]
fn versions_compare_numerically_per_segment() {
    use std::cmp::Ordering;
    assert_eq!(compare_versions("1.10.0", "1.9.0"), Ordering::Greater);
    assert_eq!(compare_versions("1.0", "1.0.1"), Ordering::Less);
    assert_eq!(compare_versions("2.0.0", "2.0.0"), Ordering::Equal);
}

#[test]
fn a_staged_slot_boots_once_and_stays_after_blessing() {
    let dir = tempdir().expect("tempdir");
    let host = factory_host(dir.path());
    stage_update(&host, "1.1.0");

    assert_eq!(host.simulate_reboot().expect("reboot"), SlotId::B);
    assert_eq!(host.active_slot().expect("active"), SlotId::B);
    let staged = host
        .boot_entries()
        .expect("entries")
        .into_iter()
        .find(|e| e.slot() == SlotId::B)
        .expect("slot B entry");
    assert_eq!(
        staged.counter(),
        Some(BootCounter {
            tries_left: 0,
            tries_done: 1
        })
    );

    host.bless_boot(SlotId::B).expect("bless");
    let names: Vec<String> = host
        .boot_entries()
        .expect("entries")
        .iter()
        .map(BootEntry::file_name)
        .collect();
    assert_eq!(names, ["zetik-os-b.conf", "zetik-os-a.conf"]);
    assert_eq!(host.simulate_reboot().expect("reboot"), SlotId::B);
}

#[test]
fn an_unblessed_slot_falls_back_to_the_previous_slot() {
    let dir = tempdir().expect("tempdir");
    let host = factory_host(dir.path());
    stage_update(&host, "1.1.0");

    assert_eq!(host.simulate_reboot().expect("first boot"), SlotId::B);
    // Assessment fails: no bless, the appliance asks for a reboot.
    host.request_reboot(RebootReason::AssessmentFailed)
        .expect("request reboot");
    assert_eq!(host.simulate_reboot().expect("second boot"), SlotId::A);
    assert_eq!(host.active_slot().expect("active"), SlotId::A);
    assert_eq!(
        host.reboot_requests().expect("journal"),
        [RebootReason::AssessmentFailed]
    );
}

#[test]
fn rewriting_an_entry_replaces_the_previous_file_for_that_slot() {
    let dir = tempdir().expect("tempdir");
    let host = factory_host(dir.path());
    stage_update(&host, "1.1.0");
    stage_update(&host, "1.2.0");
    let b_entries: Vec<BootEntry> = host
        .boot_entries()
        .expect("entries")
        .into_iter()
        .filter(|e| e.slot() == SlotId::B)
        .collect();
    assert_eq!(b_entries.len(), 1);
    assert_eq!(b_entries[0].version(), "1.2.0");

    host.remove_boot_entry(SlotId::B).expect("remove");
    assert_eq!(host.boot_entries().expect("entries").len(), 1);
    assert!(matches!(
        host.bless_boot(SlotId::B),
        Err(OsError::MissingBootEntry { slot: SlotId::B })
    ));
}

#[test]
fn rebooting_without_any_entry_is_an_error() {
    let dir = tempdir().expect("tempdir");
    let host = FileApplianceHost::create(dir.path(), FileHostConfig::default()).expect("host");
    assert!(matches!(
        host.simulate_reboot(),
        Err(OsError::NoBootableEntry)
    ));
}

#[test]
fn the_booted_slot_survives_reopening_the_host() {
    let dir = tempdir().expect("tempdir");
    let host = factory_host(dir.path());
    stage_update(&host, "1.1.0");
    host.simulate_reboot().expect("reboot");
    drop(host);
    let reopened =
        FileApplianceHost::create(dir.path(), FileHostConfig::default()).expect("reopen");
    assert_eq!(reopened.active_slot().expect("active"), SlotId::B);
}
