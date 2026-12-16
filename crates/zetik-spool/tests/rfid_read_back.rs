//! Integration tests for the simulated RFID encoder and per-label `^HV` read-back.

// Rust guideline compliant 2026-12-08

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use zetik_spool::{
    LabelUnit, PayloadFormat, PoolRole, PrinterConfig, PrinterPoolSpooler, RfidReadBack,
    SimulatedTag, SpoolerConfig, VirtualPrinter, VirtualPrinterConfig,
};

/// Golden ZPL II stream emitted by `zetik-backends` for the official SSCC-96 vector.
const SSCC96_GOLDEN: &str = include_str!("../../zetik-backends/tests/golden/rfid/sscc96_zpl2.zpl");
const SSCC96_EPC_HEX: &str = "3174257BF4499602D2000000";
const TID_SEED: u32 = 0x1234_5678;

fn assert_send_sync<T: Send + Sync>() {}

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

fn golden_with_epc(epc_hex: &str) -> Vec<u8> {
    SSCC96_GOLDEN.replace(SSCC96_EPC_HEX, epc_hex).into_bytes()
}

#[test]
fn rfid_types_are_send_and_sync() {
    assert_send_sync::<SimulatedTag>();
    assert_send_sync::<RfidReadBack>();
}

#[test]
fn label_unit_debug_shows_the_payload_length_not_its_bytes() {
    // A locked RFID label carries the tag access password in its payload.
    let payload = b"^XA^RFW,H,P^FD1A2B3C4D,00000000^FS^XZ".to_vec();
    let label = LabelUnit {
        sequence: 7,
        format: PayloadFormat::Zpl2,
        payload,
        height_um: 50_000,
        gap_um: 3_000,
        rfid_read_back: true,
    };
    let rendered = format!("{label:?}");
    assert!(rendered.contains("payload_len: 37"), "{rendered}");
    assert!(!rendered.contains("1A2B3C4D"), "{rendered}");
    assert!(!rendered.contains("RFW"), "{rendered}");
}

#[tokio::test]
async fn simulator_encodes_golden_stream_and_answers_hv_with_epc_and_seeded_tid() {
    let handle = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("SIM-RFID-01")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral())
            .with_rfid_tid_seed(TID_SEED),
    )
    .await
    .expect("spawn virtual printer");

    let mut stream = TcpStream::connect(handle.tcp_addr())
        .await
        .expect("connect TCP 9100");
    stream
        .write_all(SSCC96_GOLDEN.as_bytes())
        .await
        .expect("write golden label");
    stream.write_all(b"~HS").await.expect("write ~HS");
    stream.flush().await.expect("flush");

    let mut raw = Vec::new();
    let mut buf = [0u8; 512];
    // Three ETX bytes split the reply into four parts once every `~HS` frame arrived.
    while raw.split(|&b| b == 0x03).count() < 4 {
        let n = tokio::time::timeout(Duration::from_secs(1), stream.read(&mut buf))
            .await
            .expect("read timeout")
            .expect("read reply");
        assert_ne!(n, 0, "printer closed the socket");
        raw.extend_from_slice(&buf[..n]);
    }
    let text = String::from_utf8(raw).expect("ASCII reply");
    let expected_prefix = format!("EPC:{SSCC96_EPC_HEX}\r\nTID:E280116012345678\r\n\u{2}");
    assert!(
        text.starts_with(&expected_prefix),
        "read-back must precede ~HS frames: {text:?}"
    );

    let tags = handle.encoded_tags().await;
    assert_eq!(
        tags,
        vec![SimulatedTag {
            epc_hex: SSCC96_EPC_HEX.to_owned(),
            tid_hex: "E280116012345678".to_owned(),
        }]
    );
    assert_eq!(handle.printed_count().await, 1);
    handle.shutdown().await;
}

#[tokio::test]
async fn burst_report_carries_per_label_epc_and_tid_read_back() {
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("SIM-RFID-02")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral())
            .with_rfid_tid_seed(TID_SEED),
    )
    .await
    .expect("spawn virtual printer");

    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("RFID-POOL")
            .with_window_size(2)
            .with_tcp_timeout(Duration::from_millis(500))
            .with_probe_timeout(Duration::from_millis(500)),
        vec![PrinterConfig::tcp(
            "prn-rfid",
            "RFID Printer",
            PoolRole::Primary,
            printer.tcp_addr(),
        )],
    )
    .expect("valid pool config");

    let epcs = [
        "3174257BF4499602D2000000",
        "3174257BF4499602D3000000",
        "3174257BF4499602D4000000",
    ];
    let mut labels: Vec<LabelUnit> = epcs
        .iter()
        .zip(10u64..)
        .map(|(epc, sequence)| LabelUnit {
            sequence,
            format: PayloadFormat::Zpl2,
            payload: golden_with_epc(epc),
            height_um: 50_000,
            gap_um: 3_000,
            rfid_read_back: true,
        })
        .collect();
    labels.push(LabelUnit {
        sequence: 13,
        format: PayloadFormat::Zpl2,
        payload: b"^XA^FO20,20^FDPLAIN^FS^XZ".to_vec(),
        height_um: 50_000,
        gap_um: 3_000,
        rfid_read_back: false,
    });

    let report = spooler
        .dispatch_burst(&labels)
        .await
        .expect("burst completes");
    assert_eq!(report.total_labels, 4);
    assert_eq!(report.rfid_read_backs.len(), 3);
    for ((epc, sequence), tid) in
        epcs.iter()
            .zip(10u64..)
            .zip(["E280116012345678", "E280116012345679", "E28011601234567A"])
    {
        let read_back = report
            .rfid_read_backs
            .get(&sequence)
            .expect("read-back for every RFID label");
        assert_eq!(read_back.epc_hex, *epc);
        assert_eq!(read_back.tid_hex.as_deref(), Some(tid));
    }
    assert!(!report.rfid_read_backs.contains_key(&13));
    printer.shutdown().await;
}
