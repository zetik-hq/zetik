//! Printer payload formats and network/local transport abstractions.

// Rust guideline compliant 2026-12-08

use std::net::SocketAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::error::SpoolError;
use crate::protocol::HostStatus;

/// Supported native thermal and document printer payload formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PayloadFormat {
    /// Zebra ZPL II thermal command stream.
    Zpl2,
    /// TSC TSPL2 thermal command stream.
    Tspl2,
    /// Sato SBPL thermal command stream.
    Sbpl,
    /// Datamax-O'Neil DPL thermal command stream.
    Dpl,
    /// Portable Document Format stream.
    Pdf,
}

/// Physical or network transport endpoint for a printer.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TransportKind {
    /// Raw TCP socket (typically port 9100 / `AppSocket` / `JetDirect`).
    TcpRaw9100 {
        /// Destination IP address and TCP port.
        addr: SocketAddr,
    },
    /// TLS-encrypted TCP printer endpoint.
    Tls {
        /// Destination IP address and TLS port.
        addr: SocketAddr,
        /// Expected TLS server name for certificate verification.
        server_name: String,
    },
    /// Direct local USB printer character device.
    Usb {
        /// Operating system USB device path (for example `/dev/usb/lp0`).
        device_path: String,
    },
    /// Direct RS-232/RS-485 serial printer port.
    Serial {
        /// Operating system serial port path (for example `/dev/ttyS0`).
        port_path: String,
        /// Configured serial baud rate.
        baud_rate: u32,
    },
}

/// Persistent raw TCP 9100 connection with bounded timeouts and `~HS` probing.
#[derive(Debug)]
pub(crate) struct Tcp9100Connection {
    stream: TcpStream,
}

impl Tcp9100Connection {
    /// Connects to `addr` within `timeout` and enables `TCP_NODELAY`.
    pub(crate) async fn connect(addr: SocketAddr, timeout: Duration) -> Result<Self, SpoolError> {
        let timeout_ms = duration_ms(timeout);
        let stream = tokio::time::timeout(timeout, TcpStream::connect(addr))
            .await
            .map_err(|_| SpoolError::Timeout { timeout_ms })??;
        stream.set_nodelay(true)?;
        Ok(Self { stream })
    }

    /// Writes `payload` followed by `~HS` and reads the three-line [`HostStatus`] reply.
    pub(crate) async fn send_and_probe(
        &mut self,
        payload: &[u8],
        write_timeout: Duration,
        probe_timeout: Duration,
    ) -> Result<HostStatus, SpoolError> {
        let write_ms = duration_ms(write_timeout);
        tokio::time::timeout(write_timeout, async {
            self.stream.write_all(payload).await?;
            self.stream.write_all(b"~HS").await?;
            self.stream.flush().await
        })
        .await
        .map_err(|_| SpoolError::Timeout {
            timeout_ms: write_ms,
        })??;

        let probe_ms = duration_ms(probe_timeout);
        let raw = tokio::time::timeout(probe_timeout, self.read_hs_response())
            .await
            .map_err(|_| SpoolError::Timeout {
                timeout_ms: probe_ms,
            })??;

        HostStatus::parse_zpl_hs(&raw)
    }

    async fn read_hs_response(&mut self) -> Result<String, SpoolError> {
        let mut response = Vec::with_capacity(128);
        let mut buf = [0u8; 256];
        let mut etx_count = 0usize;
        loop {
            let n = self.stream.read(&mut buf).await?;
            if n == 0 {
                return Err(SpoolError::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "printer closed TCP socket during ~HS probe",
                )));
            }
            for &byte in &buf[..n] {
                if byte == 0x03 {
                    etx_count += 1;
                }
            }
            response.extend_from_slice(&buf[..n]);
            if etx_count >= 3 {
                break;
            }
            if response.len() > 4096 {
                return Err(SpoolError::Protocol(
                    "~HS response exceeded 4096 bytes".to_owned(),
                ));
            }
        }
        String::from_utf8(response)
            .map_err(|err| SpoolError::Protocol(format!("non-UTF8 ~HS response: {err}")))
    }
}

fn duration_ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}
