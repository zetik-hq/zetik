//! Integration tests for the virtual printer `~RV` RFID counters and lost read-backs.

// Rust guideline compliant 2026-12-08

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use zetik_spool::{
    FaultKind, LabelUnit, PayloadFormat, PoolRole, PrinterConfig, PrinterPoolSpooler, RfidCounters,
    SpoolerConfig, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle,
};

/// Golden ZPL II stream emitted by `zetik-backends` for the official SSCC-96 vector.
const SSCC96_GOLDEN: &str = include_str!("../../zetik-backends/tests/golden/rfid/sscc96_zpl2.zpl");
const SSCC96_EPC_HEX: &str = "3174257BF4499602D2000000";
const EPCS: [&str; 3] = [
    "3174257BF4499602D2000000",
    "3174257BF4499602D3000000",
    "3174257BF4499602D4000000",
];

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

async fn spawn_printer(name: &str) -> VirtualPrinterHandle {
    VirtualPrinter::spawn(
        VirtualPrinterConfig::new(name)
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral())
            .with_rfid_tid_seed(0x1234_5678),
    )
    .await
    .expect("spawn virtual printer")
}

/// Writes `request` and reads until `frames` ETX bytes arrived; returns the raw text.
async fn exchange(stream: &mut TcpStream, request: &[u8], frames: usize) -> String {
    stream.write_all(request).await.expect("write request");
    stream.flush().await.expect("flush");
    let mut raw = Vec::new();
    let mut etx_seen = 0_usize;
    let mut buf = [0u8; 512];
    while etx_seen < frames {
        let n = tokio::time::timeout(Duration::from_secs(1), stream.read(&mut buf))
            .await
            .expect("read timeout")
            .expect("read reply");
        assert_ne!(n, 0, "printer closed the socket");
        for &byte in &buf[..n] {
            if byte == 0x03 {
                etx_seen += 1;
            }
        }
        raw.extend_from_slice(&buf[..n]);
    }
    String::from_utf8(raw).expect("ASCII reply")
}

/// Prints the three RFID labels then `~HS`; returns the read-back text before the frames.
async fn print_three_labels(stream: &mut TcpStream) -> String {
    let mut request = String::new();
    for epc in EPCS {
        request.push_str(&SSCC96_GOLDEN.replace(SSCC96_EPC_HEX, epc));
    }
    request.push_str("~HS");
    let text = exchange(stream, request.as_bytes(), 3).await;
    let frames_start = text.find('\u{2}').expect("~HS frames");
    text[..frames_start].to_owned()
}

async fn query_counters(stream: &mut TcpStream) -> RfidCounters {
    let reply = exchange(stream, b"~RV", 1).await;
    RfidCounters::parse_zpl_rv(&reply).expect("parse ~RV reply")
}

#[test]
fn rfid_counters_round_trip_through_the_rv_wire_format() {
    let counters = RfidCounters { valid: 42, void: 7 };
    assert_eq!(
        RfidCounters::parse_zpl_rv(&counters.to_zpl_rv()).ok(),
        Some(counters)
    );
    assert!(RfidCounters::parse_zpl_rv("garbage").is_err());
}

#[test]
fn read_back_lost_parses_and_is_an_rfid_fault() {
    assert_eq!(
        FaultKind::parse_str("read-back-lost").ok(),
        Some(FaultKind::ReadBackLost)
    );
    assert_eq!(
        FaultKind::parse_str("read_back_lost").ok(),
        Some(FaultKind::ReadBackLost)
    );
    assert!(FaultKind::ReadBackLost.is_rfid());
}

#[tokio::test]
async fn rv_reports_cumulative_valid_and_void_counters() {
    let handle = spawn_printer("SIM-RV").await;
    let mut stream = TcpStream::connect(handle.tcp_addr())
        .await
        .expect("connect TCP 9100");
    assert_eq!(
        query_counters(&mut stream).await,
        RfidCounters { valid: 0, void: 0 }
    );

    handle.schedule_fault_at_label(1, FaultKind::DeadChip).await;
    let _ = print_three_labels(&mut stream).await;
    assert_eq!(
        query_counters(&mut stream).await,
        RfidCounters { valid: 2, void: 1 }
    );

    handle.schedule_fault_at_label(3, FaultKind::NoTag).await;
    let _ = print_three_labels(&mut stream).await;
    assert_eq!(
        query_counters(&mut stream).await,
        RfidCounters { valid: 4, void: 2 }
    );
    assert_eq!(
        handle.rfid_counters().await,
        RfidCounters { valid: 4, void: 2 }
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn read_back_lost_encodes_the_tag_but_answers_nothing() {
    let handle = spawn_printer("SIM-RV-LOST").await;
    handle
        .schedule_fault_at_label(1, FaultKind::ReadBackLost)
        .await;
    let mut stream = TcpStream::connect(handle.tcp_addr())
        .await
        .expect("connect TCP 9100");

    let read_back = print_three_labels(&mut stream).await;

    assert_eq!(
        read_back,
        "EPC:3174257BF4499602D2000000\r\nTID:E280116012345678\r\n\
         EPC:3174257BF4499602D4000000\r\nTID:E28011601234567A\r\n"
    );
    let tags = handle.encoded_tags().await;
    assert_eq!(tags.len(), 3, "the lost read-back tag is still encoded");
    assert_eq!(tags[1].epc_hex, EPCS[1]);
    assert_eq!(handle.voided_labels().await.len(), 0);
    assert_eq!(
        query_counters(&mut stream).await,
        RfidCounters { valid: 3, void: 0 }
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn spooler_reads_rfid_counters_from_a_pool_printer() {
    let handle = spawn_printer("SIM-RV-SPOOL").await;
    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("pool-rv")
            .with_tcp_timeout(Duration::from_millis(500))
            .with_probe_timeout(Duration::from_millis(300)),
        vec![PrinterConfig::tcp(
            "printer-rv",
            "RV printer",
            PoolRole::Primary,
            handle.tcp_addr(),
        )],
    )
    .expect("spooler");
    handle.schedule_fault_at_label(0, FaultKind::DeadChip).await;
    let label = LabelUnit {
        sequence: 0,
        format: PayloadFormat::Zpl2,
        payload: SSCC96_GOLDEN.as_bytes().to_vec(),
        height_um: 50_000,
        gap_um: 3_000,
        rfid_read_back: true,
    };
    let _ = spooler
        .dispatch_burst(std::slice::from_ref(&label))
        .await
        .expect("dispatch");

    let counters = spooler
        .read_rfid_counters("printer-rv")
        .await
        .expect("read ~RV");

    assert_eq!(counters, RfidCounters { valid: 0, void: 1 });
    assert!(spooler.read_rfid_counters("printer-unknown").await.is_err());
    handle.shutdown().await;
}
