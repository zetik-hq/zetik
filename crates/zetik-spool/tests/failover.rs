//! Integration tests for bounded-window spooling, <1s HA failover, and printhead wear alerts.

#![expect(clippy::expect_used, reason = "integration tests assert via expect")]

// Rust guideline compliant 2026-12-08

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use zetik_spool::{
    BurstReport, FailoverRecord, FaultKind, LabelUnit, PayloadFormat, PoolRole, PrinterConfig,
    PrinterHealth, PrinterPoolSpooler, PrinterSnapshot, SpoolError, SpoolEvent,
    SpoolEventSubscription, SpoolSubscriptionError, SpoolerConfig, TransportKind, VirtualPrinter,
    VirtualPrinterConfig, WearAlert, WearAlertLevel, WearThresholds,
};

fn assert_send_sync<T: Send + Sync>() {}

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

fn make_zpl_burst(count: usize, height_um: i64, gap_um: i64) -> Vec<LabelUnit> {
    (0..count)
        .map(|i| {
            let seq = u64::try_from(i).expect("index fits u64");
            LabelUnit {
                sequence: seq,
                format: PayloadFormat::Zpl2,
                payload: format!("^XA^FO20,20^FDSSCC-{seq:06}^FS^XZ").into_bytes(),
                height_um,
                gap_um,
            }
        })
        .collect()
}

#[test]
fn spooler_types_are_send_and_sync() {
    assert_send_sync::<PayloadFormat>();
    assert_send_sync::<TransportKind>();
    assert_send_sync::<PoolRole>();
    assert_send_sync::<PrinterHealth>();
    assert_send_sync::<PrinterConfig>();
    assert_send_sync::<SpoolerConfig>();
    assert_send_sync::<LabelUnit>();
    assert_send_sync::<FailoverRecord>();
    assert_send_sync::<WearAlert>();
    assert_send_sync::<SpoolEvent>();
    assert_send_sync::<SpoolEventSubscription>();
    assert_send_sync::<SpoolSubscriptionError>();
    assert_send_sync::<PrinterSnapshot>();
    assert_send_sync::<BurstReport>();
    assert_send_sync::<PrinterPoolSpooler>();
}

#[tokio::test]
async fn burst_500_labels_ribbon_out_at_250_fails_over_under_1s_zero_loss_zero_duplicates() {
    let p1 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("PRN-01")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn printer 1");

    let p2 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("PRN-02")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn printer 2");

    // Inject Ribbon Out at exact label index 250 on Printer 01.
    p1.schedule_fault_at_label(250, FaultKind::RibbonOut).await;

    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("DOCK-A")
            .with_window_size(1)
            .with_tcp_timeout(Duration::from_millis(300))
            .with_probe_timeout(Duration::from_millis(300)),
        vec![
            PrinterConfig::tcp("prn-01", "Printer 01", PoolRole::Primary, p1.tcp_addr())
                .with_snmp_addr(p1.snmp_addr())
                .with_head_limit_mm(50_000_000),
            PrinterConfig::tcp(
                "prn-02",
                "Printer 02",
                PoolRole::StandbyFailover,
                p2.tcp_addr(),
            )
            .with_snmp_addr(p2.snmp_addr())
            .with_head_limit_mm(50_000_000),
        ],
    )
    .expect("valid pool config");

    // 100 mm label + 3 mm gap = 103,000 um per label.
    let labels = make_zpl_burst(500, 100_000, 3_000);
    let report = spooler
        .dispatch_burst(&labels)
        .await
        .expect("burst completes via failover");

    assert_eq!(report.total_labels, 500);
    assert_eq!(report.failovers.len(), 1);
    let fo = &report.failovers[0];
    assert_eq!(fo.from_printer_id, "prn-01");
    assert_eq!(fo.to_printer_id, "prn-02");
    assert_eq!(fo.reason, "ribbon_out");
    assert_eq!(fo.at_sequence, 250);
    assert!(
        fo.failover_latency_ms < 1_000,
        "failover latency must be < 1000 ms, got {} ms",
        fo.failover_latency_ms
    );

    let p1_printed = p1.printed_labels().await;
    let p2_printed = p2.printed_labels().await;
    assert_eq!(p1_printed.len(), 250);
    assert_eq!(p2_printed.len(), 250);

    // Verify exact 500 unique labels with 0 lost and 0 duplicates.
    let mut seen = BTreeSet::new();
    for payload in p1_printed.iter().chain(p2_printed.iter()) {
        assert!(
            seen.insert(payload.clone()),
            "duplicate label detected: {:?}",
            String::from_utf8_lossy(payload)
        );
    }
    assert_eq!(seen.len(), 500);
    for label in &labels {
        assert!(
            seen.contains(&label.payload),
            "missing label {}",
            label.sequence
        );
    }

    // Verify exact head_odometer_mm (250 * 103 mm = 25,750 mm per printer).
    let snapshots = spooler.snapshots().await;
    let first_printer = snapshots
        .iter()
        .find(|s| s.id == "prn-01")
        .expect("prn-01 snapshot");
    let second_printer = snapshots
        .iter()
        .find(|s| s.id == "prn-02")
        .expect("prn-02 snapshot");
    assert_eq!(first_printer.total_um, 250 * 103_000);
    assert_eq!(first_printer.head_odometer_mm, 25_750);
    assert_eq!(second_printer.total_um, 250 * 103_000);
    assert_eq!(second_printer.head_odometer_mm, 25_750);

    p1.shutdown().await;
    p2.shutdown().await;
}

#[tokio::test]
async fn fails_over_on_paper_out_head_open_and_socket_disconnect() {
    for fault in [
        FaultKind::PaperOut,
        FaultKind::HeadOpen,
        FaultKind::Disconnect,
    ] {
        let p1 = VirtualPrinter::spawn(
            VirtualPrinterConfig::new("P1")
                .with_tcp_bind(loopback_ephemeral())
                .with_snmp_bind(loopback_ephemeral()),
        )
        .await
        .expect("spawn p1");
        let p2 = VirtualPrinter::spawn(
            VirtualPrinterConfig::new("P2")
                .with_tcp_bind(loopback_ephemeral())
                .with_snmp_bind(loopback_ephemeral()),
        )
        .await
        .expect("spawn p2");

        p1.schedule_fault_at_label(5, fault).await;

        let spooler = PrinterPoolSpooler::new(
            SpoolerConfig::new("POOL-FAULT")
                .with_window_size(1)
                .with_tcp_timeout(Duration::from_millis(300)),
            vec![
                PrinterConfig::tcp("p1", "P1", PoolRole::Primary, p1.tcp_addr()),
                PrinterConfig::tcp("p2", "P2", PoolRole::StandbyFailover, p2.tcp_addr()),
            ],
        )
        .expect("spooler");

        let labels = make_zpl_burst(12, 50_000, 2_000);
        let report = spooler
            .dispatch_burst(&labels)
            .await
            .expect("failover succeeds");

        assert_eq!(report.failovers.len(), 1);
        assert!(report.failovers[0].failover_latency_ms < 1_000);
        assert_eq!(p1.printed_count().await, 5);
        assert_eq!(p2.printed_count().await, 7);

        p1.shutdown().await;
        p2.shutdown().await;
    }
}

#[tokio::test]
async fn bounded_window_8_recovers_exact_unprinted_suffix_on_mid_window_fault() {
    let p1 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("WIN-1")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn p1");
    let p2 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("WIN-2")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn p2");

    // Fault at label 11 (right in the middle of the second window of 8: labels 8..16).
    p1.schedule_fault_at_label(11, FaultKind::RibbonOut).await;

    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("STATIC-BATCH").with_window_size(8),
        vec![
            PrinterConfig::tcp("p1", "P1", PoolRole::Primary, p1.tcp_addr()),
            PrinterConfig::tcp("p2", "P2", PoolRole::StandbyFailover, p2.tcp_addr()),
        ],
    )
    .expect("spooler");

    let labels = make_zpl_burst(24, 50_000, 2_000);
    let report = spooler
        .dispatch_burst(&labels)
        .await
        .expect("burst succeeds");

    assert_eq!(report.total_labels, 24);
    assert_eq!(p1.printed_count().await, 11);
    assert_eq!(p2.printed_count().await, 13);

    let mut all = p1.printed_labels().await;
    all.extend(p2.printed_labels().await);
    let expected: Vec<Vec<u8>> = labels.into_iter().map(|l| l.payload).collect();
    assert_eq!(all, expected);

    p1.shutdown().await;
    p2.shutdown().await;
}

#[tokio::test]
async fn load_balanced_pool_distributes_and_fails_over_on_fault() {
    let p1 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("LB-1")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn p1");
    let p2 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("LB-2")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn p2");

    p1.schedule_fault_at_label(3, FaultKind::PaperOut).await;

    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("LB-POOL").with_window_size(1),
        vec![
            PrinterConfig::tcp("lb-1", "LB 1", PoolRole::LoadBalanced, p1.tcp_addr()),
            PrinterConfig::tcp("lb-2", "LB 2", PoolRole::LoadBalanced, p2.tcp_addr()),
        ],
    )
    .expect("spooler");

    let labels = make_zpl_burst(10, 40_000, 2_000);
    let report = spooler.dispatch_burst(&labels).await.expect("lb burst");

    assert_eq!(report.total_labels, 10);
    assert_eq!(p1.printed_count().await, 3);
    assert_eq!(p2.printed_count().await, 7);

    p1.shutdown().await;
    p2.shutdown().await;
}

#[tokio::test]
async fn supports_all_payload_formats_wear_alerts_and_transport_abstractions() {
    let p1 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("MULTI-FMT")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn p1");

    // 100 mm head limit so 5 labels of 20 mm reach 100% (triggering Amber at 80% and Red at 95%).
    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("MULTI-POOL").with_window_size(1),
        vec![
            PrinterConfig::tcp("multi", "Multi Format", PoolRole::Primary, p1.tcp_addr())
                .with_head_limit_mm(100)
                .with_wear_thresholds(WearThresholds::DEFAULT),
        ],
    )
    .expect("spooler");

    let mut rx = spooler.subscribe();

    let labels = vec![
        LabelUnit {
            sequence: 0,
            format: PayloadFormat::Zpl2,
            payload: b"^XA^FDZPL^FS^XZ".to_vec(),
            height_um: 18_000,
            gap_um: 2_000,
        },
        LabelUnit {
            sequence: 1,
            format: PayloadFormat::Tspl2,
            payload: b"SIZE 100 mm,50 mm\r\nCLS\r\nPRINT 1\r\n".to_vec(),
            height_um: 18_000,
            gap_um: 2_000,
        },
        LabelUnit {
            sequence: 2,
            format: PayloadFormat::Sbpl,
            payload: b"\x1bA\x1bH0050\x1bV0050\x1bL0101\x1bXMHELLO\x1bQ1\x1bZ".to_vec(),
            height_um: 18_000,
            gap_um: 2_000,
        },
        LabelUnit {
            sequence: 3,
            format: PayloadFormat::Dpl,
            payload: b"\x02L\r\nD11\r\n121100000100010HELLO\r\nE\r\n".to_vec(),
            height_um: 18_000,
            gap_um: 2_000,
        },
        LabelUnit {
            sequence: 4,
            format: PayloadFormat::Pdf,
            payload: b"%PDF-1.7\n%%EOF\n".to_vec(),
            height_um: 18_000,
            gap_um: 2_000,
        },
    ];

    let report = spooler
        .dispatch_burst(&labels)
        .await
        .expect("multi-format burst");
    assert_eq!(report.total_labels, 5);
    assert_eq!(p1.printed_count().await, 5);
    assert_eq!(report.wear_alerts.len(), 2);
    assert_eq!(report.wear_alerts[0].level, WearAlertLevel::Amber);
    assert_eq!(report.wear_alerts[1].level, WearAlertLevel::Red);

    let mut saw_amber = false;
    let mut saw_red = false;
    while let Some(evt) = rx.try_recv() {
        if let SpoolEvent::WearAlert(alert) = evt {
            if alert.level == WearAlertLevel::Amber {
                saw_amber = true;
            }
            if alert.level == WearAlertLevel::Red {
                saw_red = true;
            }
        }
    }
    assert!(saw_amber && saw_red);

    // Verify TLS, USB, and Serial transport variants are represented and fail explicitly.
    for transport in [
        TransportKind::Tls {
            addr: p1.tcp_addr(),
            server_name: "printer.local".to_owned(),
        },
        TransportKind::Usb {
            device_path: "/dev/usb/lp0".to_owned(),
        },
        TransportKind::Serial {
            port_path: "/dev/ttyS0".to_owned(),
            baud_rate: 115_200,
        },
    ] {
        let cfg = PrinterConfig::new("ext", "Ext", PoolRole::Primary, transport);
        let ext_spooler =
            PrinterPoolSpooler::new(SpoolerConfig::new("EXT"), vec![cfg]).expect("valid config");
        let err = ext_spooler
            .dispatch_burst(&labels[..1])
            .await
            .expect_err("unsupported transport should fail cleanly");
        assert!(matches!(err, SpoolError::PoolExhausted { .. }));
    }

    p1.shutdown().await;
}

#[tokio::test]
async fn snmp_reported_fault_triggers_failover_to_standby() {
    let p1 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("SNMP-PRIMARY")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn primary");
    let p2 = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("SNMP-STANDBY")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn standby");

    // Inject paper-out fault on primary BEFORE dispatching; spooler polls SNMP and fails over.
    p1.inject_fault(FaultKind::PaperOut).await;

    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("SNMP-POOL").with_window_size(1),
        vec![
            PrinterConfig::tcp("p1", "SNMP Primary", PoolRole::Primary, p1.tcp_addr())
                .with_snmp_addr(p1.snmp_addr()),
            PrinterConfig::tcp(
                "p2",
                "SNMP Standby",
                PoolRole::StandbyFailover,
                p2.tcp_addr(),
            )
            .with_snmp_addr(p2.snmp_addr()),
        ],
    )
    .expect("spooler");

    let labels = make_zpl_burst(4, 18_000, 2_000);
    let report = spooler
        .dispatch_burst(&labels)
        .await
        .expect("burst must succeed via standby failover");

    assert_eq!(report.total_labels, 4);
    assert_eq!(p1.printed_count().await, 0);
    assert_eq!(p2.printed_count().await, 4);
    assert_eq!(report.failovers.len(), 1);
    assert_eq!(report.failovers[0].from_printer_id, "p1");
    assert_eq!(report.failovers[0].to_printer_id, "p2");
    assert!(
        report.failovers[0].reason.starts_with("snmp_fault("),
        "expected snmp_fault reason, got: {}",
        report.failovers[0].reason
    );

    p1.shutdown().await;
    p2.shutdown().await;
}
