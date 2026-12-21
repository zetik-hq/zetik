//! Integration tests for pipelined ZPL2 RFID read-back correlation and window sessions.

// Rust guideline compliant 2026-12-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use zetik_spool::{
    FaultKind, LabelUnit, PayloadFormat, PoolRole, PrinterConfig, PrinterPoolSpooler,
    RfidDrainReport, RfidHeadOutcome, RfidPipelineSession, SpoolerConfig, VirtualPrinter,
    VirtualPrinterConfig,
};

const SSCC96_GOLDEN: &str = include_str!("../../zetik-backends/tests/golden/rfid/sscc96_zpl2.zpl");
const SSCC96_EPC_HEX: &str = "3174257BF4499602D2000000";
const TID_SEED: u32 = 0x1234_5678;

fn assert_send_sync<T: Send + Sync>() {}
fn assert_future_send<F: std::future::Future + Send>(_: &F) {}

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

fn rfid_label(sequence: u64, epc_hex: &str) -> LabelUnit {
    LabelUnit {
        sequence,
        format: PayloadFormat::Zpl2,
        payload: SSCC96_GOLDEN.replace(SSCC96_EPC_HEX, epc_hex).into_bytes(),
        height_um: 50_000,
        gap_um: 3_000,
        rfid_read_back: true,
    }
}

fn epc_for(index: u64) -> String {
    // Shift the serial out of the low 16-bit word (matching SSCC-96 layout) so
    // WeakWrite clobbering the low word never collides with another test label.
    format!("3174257BF449{index:06X}000000")
}

#[test]
fn pipeline_types_are_send_and_sync() {
    assert_send_sync::<RfidPipelineSession>();
    assert_send_sync::<RfidHeadOutcome>();
    assert_send_sync::<RfidDrainReport>();
}

#[tokio::test]
async fn pipeline_futures_are_send() {
    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("POOL-SEND").with_window_size(2),
        vec![PrinterConfig::tcp(
            "p1",
            "Primary",
            PoolRole::Primary,
            loopback_ephemeral(),
        )],
    )
    .expect("spooler");
    let open_fut = spooler.open_rfid_session();
    assert_future_send(&open_fut);
    drop(open_fut);
}

#[tokio::test]
async fn dispatch_burst_does_not_shift_read_backs_across_a_silent_dead_chip() {
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("SIM-BURST-GAP")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral())
            .with_rfid_tid_seed(TID_SEED),
    )
    .await
    .expect("spawn printer");
    printer
        .schedule_fault_at_label(1, FaultKind::DeadChip)
        .await;

    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("POOL-GAP")
            .with_window_size(3)
            .with_tcp_timeout(Duration::from_millis(500))
            .with_probe_timeout(Duration::from_millis(300)),
        vec![PrinterConfig::tcp(
            "p1",
            "Primary",
            PoolRole::Primary,
            printer.tcp_addr(),
        )],
    )
    .expect("spooler");

    let epcs = [epc_for(0), epc_for(1), epc_for(2)];
    let labels: Vec<LabelUnit> = epcs
        .iter()
        .enumerate()
        .map(|(i, epc)| rfid_label(u64::try_from(i).expect("idx"), epc))
        .collect();

    let report = spooler.dispatch_burst(&labels).await.expect("burst");
    assert_eq!(report.total_labels, 3);
    assert_eq!(
        report.rfid_read_backs.get(&0).map(|r| r.epc_hex.as_str()),
        Some(epcs[0].as_str())
    );
    assert_eq!(
        report.rfid_read_backs.get(&1),
        None,
        "dead chip must stay missing, not receive label 2's read-back"
    );
    assert_eq!(
        report.rfid_read_backs.get(&2).map(|r| r.epc_hex.as_str()),
        Some(epcs[2].as_str())
    );
    printer.shutdown().await;
}

/// Mock TCP 9100 printer that withholds all `^HV` replies until `barrier` labels arrive.
async fn spawn_barrier_printer(barrier: usize) -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind(loopback_ephemeral())
        .await
        .expect("bind mock printer");
    let addr = listener.local_addr().expect("addr");
    let max_seen = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&max_seen);
    tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let mut buf = [0u8; 4096];
        let mut pending = Vec::new();
        let mut held_epcs: Vec<String> = Vec::new();
        let mut hs_waiting = false;
        let ready_hs = "\x02014,0,0,0000,000,0,0,0,000,0,0,0\x03\r\n\
                        \x02001,0,0,0,0,0,0,0,00000000,0,0,0\x03\r\n\
                        \x020000,0\x03\r\n";
        while let Ok(n) = stream.read(&mut buf).await {
            if n == 0 {
                break;
            }
            pending.extend_from_slice(&buf[..n]);
            loop {
                let trim = pending
                    .iter()
                    .take_while(|&&b| b.is_ascii_whitespace())
                    .count();
                pending.drain(..trim);
                if pending.starts_with(b"~HS") {
                    pending.drain(..3);
                    hs_waiting = true;
                    continue;
                }
                if pending.starts_with(b"^XA")
                    && let Some(end) = pending.windows(3).position(|w| w == b"^XZ")
                {
                    let label: Vec<u8> = pending.drain(..end + 3).collect();
                    let text = String::from_utf8_lossy(&label);
                    let start = text.find("^RFW,").expect("RFW");
                    let fd = text[start..].find("^FD").expect("FD") + start + 3;
                    let fs = text[fd..].find("^FS").expect("FS") + fd;
                    held_epcs.push(text[fd..fs].to_owned());
                    seen.store(held_epcs.len(), Ordering::SeqCst);
                    continue;
                }
                break;
            }
            if held_epcs.len() >= barrier {
                let mut reply = String::new();
                for (i, epc) in held_epcs.drain(..).enumerate() {
                    let _ = write!(reply, "EPC:{epc}\r\nTID:E28011600000000{i:X}\r\n");
                }
                if stream.write_all(reply.as_bytes()).await.is_err() {
                    break;
                }
                if hs_waiting {
                    hs_waiting = false;
                    if stream.write_all(ready_hs.as_bytes()).await.is_err() {
                        break;
                    }
                }
                let _ = stream.flush().await;
            }
        }
    });
    (addr, max_seen)
}

#[tokio::test]
async fn pipeline_session_sends_multiple_labels_before_waiting_for_first_read_back() {
    let (addr, max_seen) = spawn_barrier_printer(3).await;
    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("POOL-PIPE")
            .with_window_size(4)
            .with_tcp_timeout(Duration::from_millis(500))
            .with_probe_timeout(Duration::from_millis(500)),
        vec![PrinterConfig::tcp("p1", "Primary", PoolRole::Primary, addr)],
    )
    .expect("spooler");
    assert_eq!(spooler.window_size(), 4);

    let (mut session, failovers) = spooler.open_rfid_session().await.expect("open session");
    assert_eq!(failovers.len(), 0);
    assert_eq!(session.printer_id(), "p1");

    for seq in 0..3_u64 {
        let epc = epc_for(seq);
        let label = rfid_label(seq, &epc);
        let send_fut = session.send_label(&label, Some(&epc));
        assert_future_send(&send_fut);
        send_fut.await.expect("send label");
    }
    assert_eq!(session.in_flight_len(), 3);

    let drained = tokio::time::timeout(Duration::from_secs(2), session.drain())
        .await
        .expect("barrier printer must release once all 3 labels are in flight")
        .expect("drain");
    assert_eq!(max_seen.load(Ordering::SeqCst), 3);
    assert_eq!(drained.printed_sequences, vec![0, 1, 2]);
    assert_eq!(drained.unprinted_sequences, Vec::<u64>::new());
    assert!(drained.faulted_reason.is_none());
    for seq in 0..3_u64 {
        assert_eq!(
            drained.read_backs.get(&seq).map(|r| r.epc_hex.as_str()),
            Some(epc_for(seq).as_str())
        );
    }
}

#[tokio::test]
async fn pipeline_session_slides_window_and_drains_on_dead_chip() {
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("SIM-SLIDE")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral())
            .with_rfid_tid_seed(TID_SEED),
    )
    .await
    .expect("spawn printer");
    printer
        .schedule_fault_at_label(4, FaultKind::DeadChip)
        .await;

    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("POOL-SLIDE")
            .with_window_size(3)
            .with_tcp_timeout(Duration::from_millis(500))
            .with_probe_timeout(Duration::from_millis(300)),
        vec![PrinterConfig::tcp(
            "p1",
            "Primary",
            PoolRole::Primary,
            printer.tcp_addr(),
        )],
    )
    .expect("spooler");

    let (mut session, _) = spooler.open_rfid_session().await.expect("open session");
    let mut matched = Vec::new();
    let mut saw_needs_drain = false;
    for seq in 0..6_u64 {
        let epc = epc_for(seq);
        session
            .send_label(&rfid_label(seq, &epc), Some(&epc))
            .await
            .expect("send");
        if session.in_flight_len() >= spooler.window_size() {
            let poll_fut = session.poll_head();
            assert_future_send(&poll_fut);
            match poll_fut.await.expect("poll head") {
                RfidHeadOutcome::Matched {
                    sequence,
                    read_back,
                    ..
                } => {
                    assert_eq!(read_back.epc_hex, epc_for(sequence));
                    matched.push(sequence);
                }
                RfidHeadOutcome::NeedsDrain => {
                    saw_needs_drain = true;
                    break;
                }
                other => panic!("unexpected head outcome: {other:?}"),
            }
        }
    }
    let drain_fut = session.drain();
    assert_future_send(&drain_fut);
    let drained = drain_fut.await.expect("drain");
    assert!(
        !matched.is_empty(),
        "healthy head tags must stream before drain"
    );
    assert!(!saw_needs_drain || drained.printed_sequences.contains(&4));
    assert_eq!(
        drained.read_backs.get(&4),
        None,
        "dead chip at physical label 4 must remain missing"
    );
    assert_eq!(
        drained.read_backs.get(&5).map(|r| r.epc_hex.as_str()),
        Some(epc_for(5).as_str())
    );
    let snap = spooler.snapshots().await;
    assert_eq!(snap[0].printed_labels, 6);
    printer.shutdown().await;
}

#[tokio::test]
async fn pipeline_session_does_not_guess_between_dead_chip_and_weak_write() {
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("SIM-AMBIG")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral())
            .with_rfid_tid_seed(TID_SEED),
    )
    .await
    .expect("spawn printer");
    printer
        .schedule_fault_at_label(0, FaultKind::DeadChip)
        .await;
    printer
        .schedule_fault_at_label(1, FaultKind::WeakWrite)
        .await;

    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("POOL-AMBIG")
            .with_window_size(3)
            .with_tcp_timeout(Duration::from_millis(500))
            .with_probe_timeout(Duration::from_millis(300)),
        vec![PrinterConfig::tcp(
            "p1",
            "Primary",
            PoolRole::Primary,
            printer.tcp_addr(),
        )],
    )
    .expect("spooler");

    let (mut session, _) = spooler.open_rfid_session().await.expect("open session");
    for seq in 0..3_u64 {
        let epc = epc_for(seq);
        session
            .send_label(&rfid_label(seq, &epc), Some(&epc))
            .await
            .expect("send");
    }
    let drain_fut = session.drain();
    assert_future_send(&drain_fut);
    let drained = drain_fut.await.expect("drain");
    assert_eq!(drained.read_backs.get(&0), None);
    assert_eq!(drained.read_backs.get(&1), None);
    assert_eq!(
        drained.read_backs.get(&2).map(|r| r.epc_hex.as_str()),
        Some(epc_for(2).as_str())
    );
    printer.shutdown().await;
}

#[tokio::test]
async fn pipeline_session_reports_unprinted_labels_on_paper_out() {
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("SIM-PAPER")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral())
            .with_rfid_tid_seed(TID_SEED),
    )
    .await
    .expect("spawn printer");
    printer
        .schedule_fault_at_label(1, FaultKind::PaperOut)
        .await;

    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("POOL-PAPER")
            .with_window_size(3)
            .with_tcp_timeout(Duration::from_millis(500))
            .with_probe_timeout(Duration::from_millis(300)),
        vec![PrinterConfig::tcp(
            "p1",
            "Primary",
            PoolRole::Primary,
            printer.tcp_addr(),
        )],
    )
    .expect("spooler");

    let (mut session, _) = spooler.open_rfid_session().await.expect("open session");
    for seq in 0..3_u64 {
        let epc = epc_for(seq);
        session
            .send_label(&rfid_label(seq, &epc), Some(&epc))
            .await
            .expect("send");
    }
    let drain_fut = session.drain();
    assert_future_send(&drain_fut);
    let drained = drain_fut.await.expect("drain");
    assert!(drained.faulted_reason.is_some());
    assert_eq!(drained.printed_sequences, vec![0]);
    assert_eq!(drained.unprinted_sequences, vec![1, 2]);
    assert_eq!(
        drained.read_backs.get(&0).map(|r| r.epc_hex.as_str()),
        Some(epc_for(0).as_str())
    );
    assert_eq!(printer.printed_count().await, 1);
    printer.shutdown().await;
}

/// Spawns a mock TCP 9100 endpoint that immediately floods `payload` once a label arrives.
async fn spawn_flood_printer(payload: Vec<u8>) -> SocketAddr {
    let listener = TcpListener::bind(loopback_ephemeral())
        .await
        .expect("bind flood printer");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        let mut buf = [0u8; 4096];
        let _ = stream.read(&mut buf).await;
        let _ = stream.write_all(&payload).await;
        let _ = stream.flush().await;
        let _ = stream.read(&mut buf).await;
    });
    addr
}

#[tokio::test]
async fn pipeline_session_rejects_reply_one_byte_over_cap() {
    // 64 KiB + 1 byte without a newline breaches MAX_REPLY_BYTES before allocating further.
    let addr = spawn_flood_printer(vec![b'A'; 64 * 1024 + 1]).await;
    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("POOL-CAP-BYTES")
            .with_window_size(2)
            .with_tcp_timeout(Duration::from_millis(500))
            .with_probe_timeout(Duration::from_millis(300)),
        vec![PrinterConfig::tcp("p1", "Primary", PoolRole::Primary, addr)],
    )
    .expect("spooler");
    let (mut session, _) = spooler.open_rfid_session().await.expect("open");
    let epc = epc_for(0);
    session
        .send_label(&rfid_label(0, &epc), Some(&epc))
        .await
        .expect("send");
    let _ = session.poll_head().await.expect("poll");
    let err = session.drain().await.expect_err("reply over cap must fail");
    assert!(matches!(err, zetik_spool::SpoolError::Protocol(_)));
}

#[tokio::test]
async fn pipeline_session_rejects_buffered_tags_one_over_cap() {
    // 257 distinct tags exceed MAX_BUFFERED_TAGS (256) without matching the head label.
    let mut payload = Vec::new();
    for i in 1..=257_u64 {
        let epc = epc_for(i);
        payload.extend_from_slice(format!("EPC:{epc}\r\nTID:E2801160{i:08X}\r\n").as_bytes());
    }
    let addr = spawn_flood_printer(payload).await;
    let spooler = PrinterPoolSpooler::new(
        SpoolerConfig::new("POOL-CAP-TAGS")
            .with_window_size(2)
            .with_tcp_timeout(Duration::from_millis(500))
            .with_probe_timeout(Duration::from_millis(300)),
        vec![PrinterConfig::tcp("p1", "Primary", PoolRole::Primary, addr)],
    )
    .expect("spooler");
    let (mut session, _) = spooler.open_rfid_session().await.expect("open");
    let epc = epc_for(0);
    session
        .send_label(&rfid_label(0, &epc), Some(&epc))
        .await
        .expect("send");
    let _ = session.poll_head().await.expect("poll");
    let err = session.drain().await.expect_err("tags over cap must fail");
    assert!(matches!(err, zetik_spool::SpoolError::Protocol(_)));
}
