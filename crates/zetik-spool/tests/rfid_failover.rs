//! RFID-aware routing and failover to an RFID-capable backup (issue #82).

#![expect(clippy::expect_used, reason = "integration tests assert via expect")]

// Rust guideline compliant 2026-12-08

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use zetik_spool::{
    LabelUnit, PayloadFormat, PoolRole, PrinterConfig, PrinterHealth, PrinterPoolSpooler,
    SpoolError, SpoolerConfig, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle,
};

/// Golden ZPL II stream emitted by `zetik-backends` for the official SSCC-96 vector.
const SSCC96_GOLDEN: &str = include_str!("../../zetik-backends/tests/golden/rfid/sscc96_zpl2.zpl");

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

fn spooler(printers: Vec<PrinterConfig>) -> PrinterPoolSpooler {
    PrinterPoolSpooler::new(
        SpoolerConfig::new("RFID-POOL")
            .with_window_size(1)
            .with_tcp_timeout(Duration::from_millis(500))
            .with_probe_timeout(Duration::from_millis(500)),
        printers,
    )
    .expect("valid pool config")
}

fn rfid_label(sequence: u64) -> LabelUnit {
    LabelUnit {
        sequence,
        format: PayloadFormat::Zpl2,
        payload: SSCC96_GOLDEN.as_bytes().to_vec(),
        height_um: 50_000,
        gap_um: 3_000,
        rfid_read_back: true,
    }
}

async fn health_of(spooler: &PrinterPoolSpooler, id: &str) -> PrinterHealth {
    spooler
        .snapshots()
        .await
        .into_iter()
        .find(|s| s.id == id)
        .expect("printer in pool")
        .health
}

#[tokio::test]
async fn rfid_failover_skips_plain_printers_and_resumes_on_the_rfid_backup() {
    let primary = spawn_printer("RFID-A").await;
    let plain = spawn_printer("PLAIN-B").await;
    let backup = spawn_printer("RFID-C").await;
    let spooler = spooler(vec![
        PrinterConfig::tcp("rfid-a", "RFID A", PoolRole::Primary, primary.tcp_addr())
            .with_rfid_capable(true),
        PrinterConfig::tcp(
            "plain-b",
            "Plain B",
            PoolRole::StandbyFailover,
            plain.tcp_addr(),
        ),
        PrinterConfig::tcp(
            "rfid-c",
            "RFID C",
            PoolRole::LoadBalanced,
            backup.tcp_addr(),
        )
        .with_rfid_capable(true),
    ]);

    let record = spooler
        .trigger_rfid_failover("rfid-a", "rfid_consecutive_voids", 7)
        .await
        .expect("RFID backup available");
    assert_eq!(record.from_printer_id, "rfid-a");
    assert_eq!(record.to_printer_id, "rfid-c");
    assert_eq!(record.at_sequence, 7);
    assert!(matches!(
        health_of(&spooler, "rfid-a").await,
        PrinterHealth::Faulted { .. }
    ));

    let report = spooler
        .dispatch_burst(&[rfid_label(7)])
        .await
        .expect("burst on the RFID backup");
    assert_eq!(report.printed_by_printer.get("rfid-c"), Some(&1));
    assert_eq!(plain.printed_count().await, 0);
    assert_eq!(backup.encoded_tags().await.len(), 1);

    primary.shutdown().await;
    plain.shutdown().await;
    backup.shutdown().await;
}

#[tokio::test]
async fn rfid_failover_without_an_rfid_backup_leaves_the_source_online() {
    let primary = spawn_printer("RFID-A").await;
    let plain = spawn_printer("PLAIN-B").await;
    let spooler = spooler(vec![
        PrinterConfig::tcp("rfid-a", "RFID A", PoolRole::Primary, primary.tcp_addr())
            .with_rfid_capable(true),
        PrinterConfig::tcp(
            "plain-b",
            "Plain B",
            PoolRole::StandbyFailover,
            plain.tcp_addr(),
        ),
    ]);

    let err = spooler
        .trigger_rfid_failover("rfid-a", "rfid_consecutive_voids", 0)
        .await
        .expect_err("no RFID backup");
    assert!(matches!(err, SpoolError::PoolExhausted { .. }));
    assert_eq!(health_of(&spooler, "rfid-a").await, PrinterHealth::Online);

    primary.shutdown().await;
    plain.shutdown().await;
}

#[tokio::test]
async fn rfid_labels_never_reach_a_plain_printer_when_the_encoder_is_down() {
    let primary = spawn_printer("RFID-A").await;
    let plain = spawn_printer("PLAIN-B").await;
    let spooler = spooler(vec![
        PrinterConfig::tcp("rfid-a", "RFID A", PoolRole::Primary, primary.tcp_addr())
            .with_rfid_capable(true),
        PrinterConfig::tcp(
            "plain-b",
            "Plain B",
            PoolRole::StandbyFailover,
            plain.tcp_addr(),
        ),
    ]);
    spooler
        .trigger_manual_failover("rfid-a", "operator")
        .await
        .expect("manual failover to the plain standby");

    let err = spooler
        .dispatch_burst(&[rfid_label(0)])
        .await
        .expect_err("no RFID printer left");
    assert!(matches!(err, SpoolError::PoolExhausted { .. }));
    assert_eq!(plain.printed_count().await, 0);

    primary.shutdown().await;
    plain.shutdown().await;
}

#[tokio::test]
async fn pools_without_rfid_flags_keep_their_historical_routing() {
    let primary = spawn_printer("PRN-A").await;
    let standby = spawn_printer("PRN-B").await;
    let spooler = spooler(vec![
        PrinterConfig::tcp("prn-a", "A", PoolRole::Primary, primary.tcp_addr()),
        PrinterConfig::tcp("prn-b", "B", PoolRole::StandbyFailover, standby.tcp_addr()),
    ]);
    spooler
        .trigger_manual_failover("prn-a", "operator")
        .await
        .expect("manual failover");

    let report = spooler
        .dispatch_burst(&[rfid_label(0)])
        .await
        .expect("standby prints");
    assert_eq!(report.printed_by_printer.get("prn-b"), Some(&1));

    primary.shutdown().await;
    standby.shutdown().await;
}
