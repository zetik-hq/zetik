//! Slot partitions: passive writes stream through, active writes and overflow are refused.

#![expect(
    clippy::expect_used,
    reason = "integration test helpers assert via expect"
)]

use std::io::{self, Read, Write};

use tempfile::tempdir;
use zetik_os::{ApplianceHost, FileApplianceHost, FileHostConfig, OsError, SlotId, SlotPartition};

fn host_with_capacity(dir: &std::path::Path, capacity: u64) -> FileApplianceHost {
    FileApplianceHost::create(
        dir,
        FileHostConfig {
            slot_capacity_bytes: capacity,
            ..FileHostConfig::default()
        },
    )
    .expect("create host")
}

#[test]
fn a_new_host_boots_from_slot_a() {
    let dir = tempdir().expect("tempdir");
    let host = host_with_capacity(dir.path(), 1024);
    assert_eq!(host.active_slot().expect("active slot"), SlotId::A);
    assert_eq!(SlotId::A.other(), SlotId::B);
}

#[test]
fn passive_slot_round_trips_written_bytes() {
    let dir = tempdir().expect("tempdir");
    let host = host_with_capacity(dir.path(), 1024);

    let mut writer = host
        .open_slot_writer(SlotId::B, SlotPartition::Root)
        .expect("open passive writer");
    io::copy(&mut &b"root filesystem image"[..], &mut writer).expect("copy");
    writer.flush().expect("flush");
    drop(writer);

    let mut back = Vec::new();
    host.open_slot_reader(SlotId::B, SlotPartition::Root)
        .expect("open reader")
        .read_to_end(&mut back)
        .expect("read back");
    assert_eq!(back, b"root filesystem image");
}

#[test]
fn writing_the_active_slot_is_refused() {
    let dir = tempdir().expect("tempdir");
    let host = host_with_capacity(dir.path(), 1024);
    for partition in SlotPartition::ALL {
        let err = host
            .open_slot_writer(SlotId::A, partition)
            .err()
            .expect("active slot write must fail");
        assert!(
            matches!(err, OsError::ActiveSlotWrite { slot: SlotId::A }),
            "{err}"
        );
    }
    let err = host
        .open_uki_writer(SlotId::A)
        .err()
        .expect("active UKI write must fail");
    assert!(
        matches!(err, OsError::ActiveSlotWrite { slot: SlotId::A }),
        "{err}"
    );
}

#[test]
fn slot_writer_accepts_exactly_capacity_and_refuses_one_byte_more() {
    let dir = tempdir().expect("tempdir");
    let host = host_with_capacity(dir.path(), 8);

    let mut writer = host
        .open_slot_writer(SlotId::B, SlotPartition::Verity)
        .expect("open writer");
    writer.write_all(&[7_u8; 8]).expect("exactly capacity fits");
    let err = writer
        .write_all(&[7_u8])
        .expect_err("one byte over must fail");
    let err = OsError::from_io("writing verity", err);
    assert!(
        matches!(
            err,
            OsError::SlotCapacityExceeded {
                slot: SlotId::B,
                capacity: 8
            }
        ),
        "{err}"
    );
}

#[test]
fn from_io_keeps_plain_io_errors_as_io() {
    let err = OsError::from_io("reading", io::Error::from(io::ErrorKind::UnexpectedEof));
    assert!(matches!(err, OsError::Io { .. }), "{err}");
}
