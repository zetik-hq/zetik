//! Integration tests for the virtual thermal printer simulator (TCP 9100, ~HS, SNMP, HTTP control).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use zetik_spool::{
    FaultKind, HostStatus, SnmpStatus, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle,
    query_snmp_status,
};

fn assert_send_sync<T: Send + Sync>() {}

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

#[test]
fn simulator_types_are_send_and_sync() {
    assert_send_sync::<HostStatus>();
    assert_send_sync::<FaultKind>();
    assert_send_sync::<SnmpStatus>();
    assert_send_sync::<VirtualPrinterConfig>();
    assert_send_sync::<VirtualPrinterHandle>();
    assert_send_sync::<zetik_spool::SnmpValue>();
    assert_send_sync::<zetik_spool::VirtualPrinter>();
}

#[tokio::test]
async fn responds_to_zpl_hs_and_snmp_queries_over_real_loopback_sockets() {
    let config = VirtualPrinterConfig::new("SIM-ZEBRA-01")
        .with_tcp_bind(loopback_ephemeral())
        .with_snmp_bind(loopback_ephemeral());
    let handle = VirtualPrinter::spawn(config)
        .await
        .expect("spawn virtual printer");

    let mut stream = TcpStream::connect(handle.tcp_addr())
        .await
        .expect("connect to virtual printer TCP 9100");

    // Send one ZPL label followed by a Zebra ~HS host status query.
    stream
        .write_all(b"^XA^FO50,50^FDLABEL-0001^FS^XZ~HS")
        .await
        .expect("write label and ~HS");
    stream.flush().await.expect("flush");

    let mut buf = [0u8; 256];
    let n = tokio::time::timeout(Duration::from_secs(1), stream.read(&mut buf))
        .await
        .expect("read timeout")
        .expect("read ~HS response");
    let raw = std::str::from_utf8(&buf[..n]).expect("valid ASCII ~HS response");
    let status = HostStatus::parse_zpl_hs(raw).expect("parse Zebra ~HS");

    assert!(status.is_healthy());
    assert!(!status.paper_out);
    assert!(!status.ribbon_out);
    assert!(!status.head_open);
    assert!(!status.paused);
    assert_eq!(status.formats_in_receive_buffer, 0);
    assert_eq!(handle.printed_count().await, 1);
    assert_eq!(
        handle.printed_labels().await,
        vec![b"^XA^FO50,50^FDLABEL-0001^FS^XZ".to_vec()]
    );

    // Query real UDP SNMP socket for Printer-MIB / Host-Resources-MIB status.
    let snmp = query_snmp_status(handle.snmp_addr(), "public", Duration::from_secs(1))
        .await
        .expect("SNMP query succeeds");
    assert_eq!(snmp.hr_printer_status, 3); // idle
    assert_eq!(snmp.marker_life_count, 1);
    assert_eq!(snmp.console_display, "READY");
    assert!(snmp.sys_descr.contains("SIM-ZEBRA-01"));

    // Inject RibbonOut fault and verify both ~HS and SNMP reflect it immediately.
    handle.inject_fault(FaultKind::RibbonOut).await;

    stream.write_all(b"~HS").await.expect("write ~HS");
    let n = tokio::time::timeout(Duration::from_secs(1), stream.read(&mut buf))
        .await
        .expect("read timeout")
        .expect("read faulted ~HS");
    let faulted = HostStatus::parse_zpl_hs(std::str::from_utf8(&buf[..n]).expect("ascii"))
        .expect("parse faulted ~HS");
    assert!(!faulted.is_healthy());
    assert!(faulted.ribbon_out);

    let snmp_fault = query_snmp_status(handle.snmp_addr(), "public", Duration::from_secs(1))
        .await
        .expect("SNMP fault query succeeds");
    assert_eq!(snmp_fault.hr_printer_status, 5); // warning/down
    assert_eq!(snmp_fault.console_display, "RIBBON OUT");
    assert_ne!(snmp_fault.detected_error_state, vec![0]);

    handle.shutdown().await;
}

#[tokio::test]
async fn schedules_fault_at_exact_label_index_and_supports_http_fault_control() {
    let config = VirtualPrinterConfig::new("SIM-HTTP-01")
        .with_tcp_bind(loopback_ephemeral())
        .with_snmp_bind(loopback_ephemeral())
        .with_http_control_bind(loopback_ephemeral());
    let handle = VirtualPrinter::spawn(config)
        .await
        .expect("spawn virtual printer with HTTP control");

    let http_addr = handle
        .http_control_addr()
        .expect("HTTP control server bound");

    // Program fault at label index 2 via HTTP POST /fault.
    let mut http = TcpStream::connect(http_addr)
        .await
        .expect("connect HTTP control");
    let body = r#"{"kind":"ribbon_out","at_label":2}"#;
    let req = format!(
        "POST /fault HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    http.write_all(req.as_bytes())
        .await
        .expect("write HTTP POST");
    let mut resp = String::new();
    http.read_to_string(&mut resp)
        .await
        .expect("read HTTP response");
    assert!(
        resp.starts_with("HTTP/1.1 200 OK"),
        "unexpected HTTP response: {resp}"
    );

    // Send 3 labels over TCP 9100: indices 0 and 1 succeed, index 2 trips RibbonOut.
    let mut tcp = TcpStream::connect(handle.tcp_addr())
        .await
        .expect("connect TCP 9100");
    for idx in 0..3 {
        let payload = format!("^XA^FDL-{idx}^FS^XZ~HS");
        tcp.write_all(payload.as_bytes())
            .await
            .expect("write label");
        let mut buf = [0u8; 256];
        let n = tokio::time::timeout(Duration::from_secs(1), tcp.read(&mut buf))
            .await
            .expect("timeout")
            .expect("read ~HS");
        let status = HostStatus::parse_zpl_hs(std::str::from_utf8(&buf[..n]).expect("ascii"))
            .expect("parse ~HS");
        if idx < 2 {
            assert!(status.is_healthy(), "label {idx} should succeed");
        } else {
            assert!(status.ribbon_out, "label 2 should trigger ribbon_out");
            assert_eq!(status.labels_remaining_in_batch, 1);
        }
    }

    assert_eq!(handle.printed_count().await, 2);

    // Clear fault via HTTP POST /clear and verify status recovers.
    let mut http_clear = TcpStream::connect(http_addr)
        .await
        .expect("connect HTTP clear");
    http_clear
        .write_all(b"POST /clear HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
        .await
        .expect("write clear");
    let mut clear_resp = String::new();
    http_clear
        .read_to_string(&mut clear_resp)
        .await
        .expect("read clear response");
    assert!(clear_resp.starts_with("HTTP/1.1 200 OK"));
    assert!(handle.host_status().await.is_healthy());

    handle.shutdown().await;
}
