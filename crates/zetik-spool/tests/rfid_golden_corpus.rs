//! Golden RFID corpus played through the virtual printer under a defective antenna (issue #87).
//!
//! The SSCC-96 and SGTIN-96 ZPL II streams are the exact goldens that `zetik-backends`
//! compiles, so the backend output and the simulator input share one fixture set.

// Rust guideline compliant 2026-10-09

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

/// Golden SSCC-96 stream for `urn:epc:tag:sscc-96:3.0614141.1234567890`.
const SSCC96_GOLDEN: &str = include_str!("../../zetik-backends/tests/golden/rfid/sscc96_zpl2.zpl");
/// Golden SGTIN-96 stream for `urn:epc:tag:sgtin-96:3.0614141.812345.6789`.
const SGTIN96_GOLDEN: &str =
    include_str!("../../zetik-backends/tests/golden/rfid/sgtin96_zpl2.zpl");

const SSCC96_EPC_HEX: &str = "3174257BF4499602D2000000";
const SGTIN96_EPC_HEX: &str = "3074257BF7194E4000001A85";

async fn spawn_printer(name: &str) -> VirtualPrinterHandle {
    let loopback_any_port = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    VirtualPrinter::spawn(
        VirtualPrinterConfig::new(name)
            .with_tcp_bind(loopback_any_port)
            .with_snmp_bind(loopback_any_port)
            .with_rfid_tid_seed(0x1234_5678),
    )
    .await
    .expect("spawn virtual printer")
}

/// Sends `labels` then `~HS` and returns the `^HV` read-back text printed before the frames.
async fn print_burst(handle: &VirtualPrinterHandle, labels: &[&str]) -> String {
    let mut stream = TcpStream::connect(handle.tcp_addr())
        .await
        .expect("connect TCP 9100");
    for label in labels {
        stream
            .write_all(label.as_bytes())
            .await
            .expect("write label");
    }
    stream.write_all(b"~HS").await.expect("write ~HS");
    stream.flush().await.expect("flush");

    let mut raw = Vec::new();
    let mut buf = [0_u8; 512];
    // Three ETX-terminated `~HS` frames split the reply into four parts.
    while raw.split(|&b| b == 0x03).count() < 4 {
        let n = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buf))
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

#[tokio::test]
async fn golden_sscc96_and_sgtin96_labels_void_under_a_defective_antenna() {
    let printer = spawn_printer("SIM-RFID-ANTENNA").await;
    // A failing antenna kills one chip and garbles the write of another.
    printer
        .schedule_fault_at_label(0, FaultKind::DeadChip)
        .await;
    printer
        .schedule_fault_at_label(3, FaultKind::WeakWrite)
        .await;

    let read_back = print_burst(
        &printer,
        &[SSCC96_GOLDEN, SGTIN96_GOLDEN, SSCC96_GOLDEN, SGTIN96_GOLDEN],
    )
    .await;

    // The dead chip answers nothing; the weak write reads back a clobbered last word.
    assert_eq!(
        read_back,
        "EPC:3074257BF7194E4000001A85\r\nTID:E280116012345679\r\n\
         EPC:3174257BF4499602D2000000\r\nTID:E28011601234567A\r\n\
         EPC:3074257BF7194E4000000000\r\nTID:E28011601234567B\r\n"
    );
    assert_eq!(printer.printed_count().await, 4, "voided labels still feed");
    assert_eq!(
        printer.voided_labels().await,
        vec![
            VoidedLabel {
                label_index: 0,
                fault: FaultKind::DeadChip,
            },
            VoidedLabel {
                label_index: 3,
                fault: FaultKind::WeakWrite,
            },
        ]
    );
    assert_eq!(
        printer.encoded_tags().await,
        vec![
            SimulatedTag {
                epc_hex: SGTIN96_EPC_HEX.to_owned(),
                tid_hex: "E280116012345679".to_owned(),
            },
            SimulatedTag {
                epc_hex: SSCC96_EPC_HEX.to_owned(),
                tid_hex: "E28011601234567A".to_owned(),
            },
        ]
    );
    assert_eq!(
        printer.rfid_counters().await,
        RfidCounters { valid: 2, void: 2 }
    );
    assert_eq!(printer.host_status().await, HostStatus::ready());
    printer.shutdown().await;
}

#[tokio::test]
async fn golden_labels_all_void_while_the_antenna_is_down() {
    let printer = spawn_printer("SIM-RFID-ANTENNA-DOWN").await;
    printer.inject_fault(FaultKind::DeadChip).await;

    let read_back = print_burst(&printer, &[SSCC96_GOLDEN, SGTIN96_GOLDEN]).await;

    assert_eq!(read_back, "");
    assert_eq!(printer.voided_labels().await.len(), 2);
    assert_eq!(printer.encoded_tags().await, []);
    assert_eq!(
        printer.rfid_counters().await,
        RfidCounters { valid: 0, void: 2 }
    );
    printer.shutdown().await;
}
