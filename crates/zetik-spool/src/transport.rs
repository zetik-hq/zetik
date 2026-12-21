//! Printer payload formats and network/local transport abstractions.

// Rust guideline compliant 2026-12-08

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::error::SpoolError;
use crate::protocol::{HostStatus, RfidCounters};
use crate::spooler::RfidReadBack;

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
    ///
    /// Bytes outside the `~HS` STX..ETX frames are `^HV` read-back lines. When the
    /// printer is healthy, reading continues until `expected_read_back_lines` lines
    /// arrived or `probe_timeout` elapsed; missing lines are not an error here.
    pub(crate) async fn send_and_probe(
        &mut self,
        payload: &[u8],
        expected_read_back_lines: usize,
        write_timeout: Duration,
        probe_timeout: Duration,
    ) -> Result<ProbeReply, SpoolError> {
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
        let deadline = tokio::time::Instant::now() + probe_timeout;
        let mut reply = ReplySplitter::default();
        let mut buf = [0u8; READ_BUF_BYTES];

        let status = loop {
            let n = tokio::time::timeout_at(deadline, self.stream.read(&mut buf))
                .await
                .map_err(|_| SpoolError::Timeout {
                    timeout_ms: probe_ms,
                })??;
            if n == 0 {
                return Err(SpoolError::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "printer closed TCP socket during ~HS probe",
                )));
            }
            reply.push(&buf[..n])?;
            if reply.etx_count >= HS_FRAME_COUNT {
                break HostStatus::parse_zpl_hs(&reply.frames_text()?)?;
            }
        };

        // Late `^HV` lines only matter when every label in the window printed.
        while status.is_healthy() && reply.line_count() < expected_read_back_lines {
            let Ok(read) = tokio::time::timeout_at(deadline, self.stream.read(&mut buf)).await
            else {
                break;
            };
            let n = read?;
            if n == 0 {
                break;
            }
            reply.push(&buf[..n])?;
        }

        Ok(ProbeReply {
            status,
            read_back_lines: reply.lines(),
        })
    }

    /// Writes `~RV` and reads the cumulative [`RfidCounters`] reply frame.
    ///
    /// Stray `^HV` lines that arrive before the frame are discarded.
    pub(crate) async fn query_rfid_counters(
        &mut self,
        write_timeout: Duration,
        probe_timeout: Duration,
    ) -> Result<RfidCounters, SpoolError> {
        let write_ms = duration_ms(write_timeout);
        tokio::time::timeout(write_timeout, async {
            self.stream.write_all(b"~RV").await?;
            self.stream.flush().await
        })
        .await
        .map_err(|_| SpoolError::Timeout {
            timeout_ms: write_ms,
        })??;

        let probe_ms = duration_ms(probe_timeout);
        let deadline = tokio::time::Instant::now() + probe_timeout;
        let mut reply = ReplySplitter::default();
        let mut buf = [0u8; READ_BUF_BYTES];
        while reply.etx_count < 1 {
            let n = tokio::time::timeout_at(deadline, self.stream.read(&mut buf))
                .await
                .map_err(|_| SpoolError::Timeout {
                    timeout_ms: probe_ms,
                })??;
            if n == 0 {
                return Err(SpoolError::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "printer closed TCP socket during ~RV query",
                )));
            }
            reply.push(&buf[..n])?;
        }
        RfidCounters::parse_zpl_rv(&reply.frames_text()?)
    }

    /// Writes `payload` and flushes immediately without waiting for any reply.
    pub(crate) async fn write_raw(
        &mut self,
        payload: &[u8],
        write_timeout: Duration,
    ) -> Result<(), SpoolError> {
        let write_ms = duration_ms(write_timeout);
        tokio::time::timeout(write_timeout, async {
            self.stream.write_all(payload).await?;
            self.stream.flush().await
        })
        .await
        .map_err(|_| SpoolError::Timeout {
            timeout_ms: write_ms,
        })?
        .map_err(SpoolError::from)
    }

    /// Reads one chunk of reply bytes up to `deadline`.
    pub(crate) async fn read_chunk(
        &mut self,
        buf: &mut [u8],
        deadline: tokio::time::Instant,
        timeout_ms: u64,
    ) -> Result<usize, SpoolError> {
        let n = tokio::time::timeout_at(deadline, self.stream.read(buf))
            .await
            .map_err(|_| SpoolError::Timeout { timeout_ms })??;
        if n == 0 {
            return Err(SpoolError::Io(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "printer closed TCP socket during RFID read-back",
            )));
        }
        Ok(n)
    }

    /// Sends `~HS`, reads its three frames, and collects remaining `^HV` tags.
    pub(crate) async fn read_hs_and_tags(
        &mut self,
        reader: &mut StreamingReplyReader,
        expected_tags: usize,
        write_timeout: Duration,
        probe_timeout: Duration,
    ) -> Result<HostStatus, SpoolError> {
        self.write_raw(b"~HS", write_timeout).await?;

        let probe_ms = duration_ms(probe_timeout);
        let deadline = tokio::time::Instant::now() + probe_timeout;
        let mut buf = [0u8; READ_BUF_BYTES];

        let status = loop {
            if reader.etx_count >= HS_FRAME_COUNT {
                break HostStatus::parse_zpl_hs(&reader.frames_text()?)?;
            }
            let n = self.read_chunk(&mut buf, deadline, probe_ms).await?;
            reader.push(&buf[..n])?;
        };

        // Wait for remaining `^HV` tags only when every label in the window printed.
        while status.is_healthy() && reader.completed_count() < expected_tags {
            let Ok(read) = tokio::time::timeout_at(deadline, self.stream.read(&mut buf)).await
            else {
                break;
            };
            let n = read?;
            if n == 0 {
                break;
            }
            reader.push(&buf[..n])?;
        }

        Ok(status)
    }
}

/// Number of STX..ETX frames in a Zebra `~HS` reply.
const HS_FRAME_COUNT: usize = 3;
/// Scratch read buffer size for TCP 9100 `~HS` and `^HV` frames.
pub(crate) const READ_BUF_BYTES: usize = 256;
/// Upper bound on buffered reply bytes per probe or streaming read.
const MAX_REPLY_BYTES: usize = 64 * 1024;
/// Upper bound on unconsumed parsed `^HV` tags buffered on a session.
const MAX_BUFFERED_TAGS: usize = 256;
const STX: u8 = 0x02;
const ETX: u8 = 0x03;

/// Incrementally splits a TCP 9100 byte stream into `~HS` frames and `^HV` tags.
#[derive(Debug, Default)]
pub(crate) struct StreamingReplyReader {
    in_frame: bool,
    etx_count: usize,
    frames: Vec<u8>,
    outside: Vec<u8>,
    pending_tag: Option<RfidReadBack>,
    completed_tags: VecDeque<RfidReadBack>,
}

impl StreamingReplyReader {
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<(), SpoolError> {
        for &byte in bytes {
            if self.frames.len() + self.outside.len() >= MAX_REPLY_BYTES {
                return Err(SpoolError::Protocol(format!(
                    "printer reply exceeded {MAX_REPLY_BYTES} bytes"
                )));
            }
            match byte {
                STX => {
                    self.in_frame = true;
                    self.frames.push(byte);
                }
                ETX if self.in_frame => {
                    self.in_frame = false;
                    self.etx_count += 1;
                    self.frames.push(byte);
                }
                _ if self.in_frame => self.frames.push(byte),
                b'\n' => {
                    let raw = std::mem::take(&mut self.outside);
                    self.ingest_line(&raw)?;
                }
                _ => self.outside.push(byte),
            }
        }
        Ok(())
    }

    pub(crate) fn finish_outside(&mut self) -> Result<(), SpoolError> {
        if !self.outside.is_empty() {
            let raw = std::mem::take(&mut self.outside);
            self.ingest_line(&raw)?;
        }
        if let Some(tag) = self.pending_tag.take() {
            self.push_completed(tag)?;
        }
        Ok(())
    }

    pub(crate) fn peek_completed_tag(&self) -> Option<&RfidReadBack> {
        self.completed_tags.front()
    }

    pub(crate) fn pop_completed_tag(&mut self) -> Option<RfidReadBack> {
        self.completed_tags.pop_front()
    }

    pub(crate) fn completed_count(&self) -> usize {
        self.completed_tags.len()
    }

    pub(crate) fn drain_completed_tags(&mut self) -> Vec<RfidReadBack> {
        self.completed_tags.drain(..).collect()
    }

    fn ingest_line(&mut self, raw: &[u8]) -> Result<(), SpoolError> {
        let text = String::from_utf8_lossy(raw);
        let line = text.trim();
        if line.is_empty() {
            return Ok(());
        }
        if let Some(epc) = line.strip_prefix("EPC:") {
            if let Some(prev) = self.pending_tag.take() {
                self.push_completed(prev)?;
            }
            self.pending_tag = Some(RfidReadBack {
                epc_hex: epc.trim().to_ascii_uppercase(),
                tid_hex: None,
            });
        } else if let Some(tid) = line.strip_prefix("TID:")
            && let Some(mut tag) = self.pending_tag.take()
        {
            tag.tid_hex = Some(tid.trim().to_ascii_uppercase());
            self.push_completed(tag)?;
        }
        Ok(())
    }

    fn push_completed(&mut self, tag: RfidReadBack) -> Result<(), SpoolError> {
        if self.completed_tags.len() >= MAX_BUFFERED_TAGS {
            return Err(SpoolError::Protocol(format!(
                "buffered RFID read-back tags exceeded {MAX_BUFFERED_TAGS}"
            )));
        }
        self.completed_tags.push_back(tag);
        Ok(())
    }

    fn frames_text(&self) -> Result<String, SpoolError> {
        String::from_utf8(self.frames.clone())
            .map_err(|err| SpoolError::Protocol(format!("non-UTF8 ~HS response: {err}")))
    }
}

pub(crate) fn duration_ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Host status plus any `^HV` read-back lines returned for one window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProbeReply {
    /// Parsed `~HS` host status.
    pub(crate) status: HostStatus,
    /// Non-empty text lines sent outside the `~HS` frames, in arrival order.
    pub(crate) read_back_lines: Vec<String>,
}

/// Splits a printer reply into `~HS` frame bytes and out-of-frame `^HV` bytes.
#[derive(Debug, Default)]
struct ReplySplitter {
    in_frame: bool,
    etx_count: usize,
    frames: Vec<u8>,
    outside: Vec<u8>,
    outside_newlines: usize,
}

impl ReplySplitter {
    fn push(&mut self, bytes: &[u8]) -> Result<(), SpoolError> {
        for &byte in bytes {
            match byte {
                STX => {
                    self.in_frame = true;
                    self.frames.push(byte);
                }
                ETX if self.in_frame => {
                    self.in_frame = false;
                    self.etx_count += 1;
                    self.frames.push(byte);
                }
                _ if self.in_frame => self.frames.push(byte),
                _ => {
                    if byte == b'\n' {
                        self.outside_newlines += 1;
                    }
                    self.outside.push(byte);
                }
            }
        }
        if self.frames.len() + self.outside.len() > MAX_REPLY_BYTES {
            return Err(SpoolError::Protocol(format!(
                "printer reply exceeded {MAX_REPLY_BYTES} bytes"
            )));
        }
        Ok(())
    }

    fn frames_text(&self) -> Result<String, SpoolError> {
        String::from_utf8(self.frames.clone())
            .map_err(|err| SpoolError::Protocol(format!("non-UTF8 ~HS response: {err}")))
    }

    fn line_count(&self) -> usize {
        self.outside_newlines
    }

    fn lines(&self) -> Vec<String> {
        String::from_utf8_lossy(&self.outside)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }
}
