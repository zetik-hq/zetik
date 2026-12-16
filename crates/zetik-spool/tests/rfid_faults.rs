//! Integration tests for per-label RFID faults injected into the virtual printer.

// Rust guideline compliant 2026-12-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use zetik_spool::{
    FaultKind, HostStatus, RfidCounters, SimulatedTag, VirtualPrinter, VirtualPrinterConfig,
    VirtualPrinterHandle, VoidedLabel,
};

/// Golden ZPL II stream emitted by `zetik-backends` for the official SSCC-96 vector.
const SSCC96_GOLDEN: &str = include_str!("../../zetik-backends/tests/golden/rfid/sscc96_zpl2.zpl");
const SSCC96_EPC_HEX: &str = "3174257BF4499602D2000000";
const TID_SEED: u32 = 0x1234_5678;
const EPCS: [&str; 3] = [
    "3174257BF4499602D2000000",
    "3174257BF4499602D3000000",
    "3174257BF4499602D4000000",
];

fn assert_send_sync<T: Send + Sync>() {}

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

async fn spawn_printer(name: &str) -> VirtualPrinterHandle {
    VirtualPrinter::spawn(
        VirtualPrinterConfig::new(name)
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral())
            .with_rfid_tid_seed(TID_SEED),
    )
    .await
    .expect("spawn virtual printer")
}

/// Sends the three RFID labels followed by `~HS` and returns the read-back text before the frames.
async fn print_three_labels(handle: &VirtualPrinterHandle) -> String {
    let mut stream = TcpStream::connect(handle.tcp_addr())
        .await
        .expect("connect TCP 9100");
    for epc in EPCS {
        stream
            .write_all(SSCC96_GOLDEN.replace(SSCC96_EPC_HEX, epc).as_bytes())
            .await
            .expect("write label");
    }
    stream.write_all(b"~HS").await.expect("write ~HS");
    stream.flush().await.expect("flush");

    let mut raw = Vec::new();
    let mut buf = [0u8; 512];
    while raw.split(|&b| b == 0x03).count() < 4 {
        let n = tokio::time::timeout(Duration::from_secs(1), stream.read(&mut buf))
            .await
            .expect("read timeout")
            .expect("read reply");
        assert_ne!(n, 0, "printer closed the socket");
        raw.extend_from_slice(&buf[..n]);
    }
    let text = String::from_utf8(raw).expect("ASCII reply");
    let frames_start = text.find('\u{2}').expect("~HS frames");
    text[..frames_start].to_owned()
}

#[test]
fn voided_label_is_send_and_sync() {
    assert_send_sync::<VoidedLabel>();
    assert_send_sync::<RfidCounters>();
}

#[test]
fn rfid_fault_kinds_parse_from_snake_and_kebab_case() {
    assert_eq!(
        FaultKind::parse_str("dead_chip").ok(),
        Some(FaultKind::DeadChip)
    );
    assert_eq!(
        FaultKind::parse_str("weak-write").ok(),
        Some(FaultKind::WeakWrite)
    );
    assert_eq!(
        FaultKind::parse_str("read_mismatch").ok(),
        Some(FaultKind::ReadMismatch)
    );
    assert_eq!(FaultKind::parse_str("no-tag").ok(), Some(FaultKind::NoTag));
    assert!(FaultKind::DeadChip.is_rfid());
    assert!(!FaultKind::PaperOut.is_rfid());
}

#[tokio::test]
async fn scheduled_dead_chip_voids_one_label_and_keeps_the_printer_ready() {
    let handle = spawn_printer("SIM-RFID-DEAD").await;
    handle.schedule_fault_at_label(1, FaultKind::DeadChip).await;

    let read_back = print_three_labels(&handle).await;

    assert_eq!(
        read_back,
        "EPC:3174257BF4499602D2000000\r\nTID:E280116012345678\r\n\
         EPC:3174257BF4499602D4000000\r\nTID:E28011601234567A\r\n"
    );
    assert_eq!(
        handle.printed_count().await,
        3,
        "a voided label still feeds"
    );
    assert_eq!(
        handle.voided_labels().await,
        vec![VoidedLabel {
            label_index: 1,
            fault: FaultKind::DeadChip,
        }]
    );
    assert_eq!(
        handle.encoded_tags().await,
        vec![
            SimulatedTag {
                epc_hex: EPCS[0].to_owned(),
                tid_hex: "E280116012345678".to_owned(),
            },
            SimulatedTag {
                epc_hex: EPCS[2].to_owned(),
                tid_hex: "E28011601234567A".to_owned(),
            },
        ]
    );
    assert_eq!(handle.host_status().await, HostStatus::ready());
    handle.shutdown().await;
}

#[tokio::test]
async fn weak_write_reads_back_a_corrupted_epc_with_the_chip_tid() {
    let handle = spawn_printer("SIM-RFID-WEAK").await;
    handle
        .schedule_fault_at_label(0, FaultKind::WeakWrite)
        .await;

    let read_back = print_three_labels(&handle).await;

    assert!(
        read_back.starts_with("EPC:3174257BF4499602D200FFFF\r\nTID:E280116012345678\r\n"),
        "weak write must clobber the last EPC word: {read_back:?}"
    );
    assert_eq!(handle.voided_labels().await.len(), 1);
    assert_eq!(handle.encoded_tags().await.len(), 2);
    handle.shutdown().await;
}

#[tokio::test]
async fn read_mismatch_reads_back_a_neighbor_epc() {
    let handle = spawn_printer("SIM-RFID-MISMATCH").await;
    handle
        .schedule_fault_at_label(2, FaultKind::ReadMismatch)
        .await;

    let read_back = print_three_labels(&handle).await;

    assert!(
        read_back.ends_with("EPC:3174257BF4499602D4000001\r\nTID:E28011601234567A\r\n"),
        "mismatch must read a neighbor EPC: {read_back:?}"
    );
    assert_eq!(
        handle.voided_labels().await,
        vec![VoidedLabel {
            label_index: 2,
            fault: FaultKind::ReadMismatch,
        }]
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn no_tag_answers_nothing_and_consumes_no_chip() {
    let handle = spawn_printer("SIM-RFID-NOTAG").await;
    handle.schedule_fault_at_label(0, FaultKind::NoTag).await;

    let read_back = print_three_labels(&handle).await;

    assert_eq!(
        read_back,
        "EPC:3174257BF4499602D3000000\r\nTID:E280116012345678\r\n\
         EPC:3174257BF4499602D4000000\r\nTID:E280116012345679\r\n"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn injected_rfid_fault_voids_every_label_until_cleared() {
    let handle = spawn_printer("SIM-RFID-STICKY").await;
    handle.inject_fault(FaultKind::DeadChip).await;

    let read_back = print_three_labels(&handle).await;
    assert_eq!(read_back, "");
    assert_eq!(handle.voided_labels().await.len(), 3);
    assert_eq!(handle.printed_count().await, 3);

    handle.clear_faults().await;
    let read_back = print_three_labels(&handle).await;
    assert_eq!(read_back.matches("EPC:").count(), 3);
    assert_eq!(handle.voided_labels().await.len(), 3);
    handle.shutdown().await;
}
