//! Async Raw TCP and safe Unix RS-232/USB-Serial transports for industrial scales.

// Rust guideline compliant 2026-10-09

use std::io;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::scale::{EdgeScaleRecord, ScaleTransportType, SerialParity};

/// Maximum buffered bytes for a single scale wire frame before discarding noise.
const MAX_FRAME_BYTES: usize = 1024;

/// Maximum time allowed to establish a TCP connection to an IP scale or serial gateway.
const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

/// Transport-layer connection or I/O error with optional Linux serial permission guidance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScaleTransportError {
    /// Human-readable error description.
    pub message: String,
    /// Actionable Linux `dialout`/udev hint when serial open fails with `PermissionDenied`.
    pub permission_hint: Option<String>,
}

impl ScaleTransportError {
    /// Formats a transport error, adding a Linux `dialout` hint on `PermissionDenied`.
    #[must_use]
    pub fn from_serial_io(device_path: &str, err: &io::Error) -> Self {
        let permission_hint = (err.kind() == io::ErrorKind::PermissionDenied).then(|| {
            format!(
                "Permission denied opening `{device_path}`. Add the zetik-edge service user to the Linux `dialout` group (`sudo usermod -aG dialout <user>`) or install a udev rule granting read/write access to `{device_path}`."
            )
        });
        Self {
            message: format!("serial transport `{device_path}` error: {err}"),
            permission_hint,
        }
    }

    /// Formats a TCP transport error.
    #[must_use]
    pub fn from_tcp_io(endpoint: &str, err: &io::Error) -> Self {
        Self {
            message: format!("TCP scale transport `{endpoint}` error: {err}"),
            permission_hint: None,
        }
    }
}

/// Active physical transport stream for a connected industrial scale.
pub(crate) enum ScaleConnection {
    /// Connected Raw TCP socket (IP scale or serial-to-Ethernet gateway).
    Tcp {
        stream: TcpStream,
        read_buf: Vec<u8>,
    },
    /// Connected Unix RS-232/USB-Serial TTY bridged via safe `rustix::event::poll`.
    #[cfg(unix)]
    Serial {
        writer: std::sync::Arc<std::sync::Mutex<std::fs::File>>,
        rx: tokio::sync::mpsc::Receiver<io::Result<Option<Vec<u8>>>>,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        read_buf: Vec<u8>,
    },
}

#[cfg(unix)]
impl Drop for ScaleConnection {
    fn drop(&mut self) {
        if let Self::Serial { stop, .. } = self {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

impl ScaleConnection {
    /// Connects to the physical scale described by `record`.
    pub(crate) async fn connect(record: &EdgeScaleRecord) -> Result<Self, ScaleTransportError> {
        match record.transport_type {
            ScaleTransportType::Tcp => {
                let host = record.host.as_deref().unwrap_or("127.0.0.1");
                let port = record.port.unwrap_or(0);
                let endpoint = format!("{host}:{port}");
                let stream = timeout(TCP_CONNECT_TIMEOUT, TcpStream::connect((host, port)))
                    .await
                    .map_err(|_| ScaleTransportError {
                        message: format!("TCP scale `{endpoint}` connect timed out"),
                        permission_hint: None,
                    })?
                    .map_err(|err| ScaleTransportError::from_tcp_io(&endpoint, &err))?;
                let _ = stream.set_nodelay(true);
                Ok(Self::Tcp {
                    stream,
                    read_buf: Vec::with_capacity(128),
                })
            }
            ScaleTransportType::Serial => {
                let device_path =
                    record
                        .device_path
                        .as_deref()
                        .ok_or_else(|| ScaleTransportError {
                            message: "serial scale missing device_path".to_owned(),
                            permission_hint: None,
                        })?;
                open_unix_serial(
                    device_path,
                    record.baud_rate,
                    record.data_bits,
                    record.parity,
                    record.stop_bits,
                )
            }
            ScaleTransportType::Virtual => Err(ScaleTransportError {
                message: "virtual scale does not use a physical transport".to_owned(),
                permission_hint: None,
            }),
        }
    }

    /// Writes a command or poll payload to the connected scale.
    pub(crate) async fn write_all(&mut self, payload: &[u8]) -> io::Result<()> {
        if payload.is_empty() {
            return Ok(());
        }
        match self {
            Self::Tcp { stream, .. } => stream.write_all(payload).await,
            #[cfg(unix)]
            Self::Serial { writer, .. } => {
                use std::io::Write as _;

                let writer = std::sync::Arc::clone(writer);
                let data = payload.to_vec();
                tokio::task::spawn_blocking(move || {
                    let mut file = writer
                        .lock()
                        .map_err(|_| io::Error::other("serial writer mutex poisoned"))?;
                    file.write_all(&data)?;
                    file.flush()
                })
                .await
                .map_err(|err| io::Error::other(format!("serial write task failed: {err}")))?
            }
        }
    }

    /// Reads one delimited wire frame (terminated by `\n` or ETX `0x03`).
    ///
    /// Returns `Ok(None)` on clean EOF / disconnect.
    pub(crate) async fn read_frame(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut chunk = [0u8; 256];
        loop {
            let read_buf = match self {
                Self::Tcp { read_buf, .. } => read_buf,
                #[cfg(unix)]
                Self::Serial { read_buf, .. } => read_buf,
            };

            if let Some(pos) = read_buf.iter().position(|&b| b == b'\n' || b == 0x03) {
                let frame: Vec<u8> = read_buf.drain(..=pos).collect();
                return Ok(Some(frame));
            }
            if read_buf.len() >= MAX_FRAME_BYTES {
                // Discard unbounded line noise so a noisy serial line cannot exhaust memory.
                read_buf.clear();
            }

            match self {
                Self::Tcp { stream, read_buf } => {
                    let bytes_read = stream.read(&mut chunk).await?;
                    if bytes_read == 0 {
                        return Ok(None);
                    }
                    read_buf.extend_from_slice(&chunk[..bytes_read]);
                }
                #[cfg(unix)]
                Self::Serial { rx, read_buf, .. } => match rx.recv().await {
                    Some(Ok(Some(bytes))) => read_buf.extend_from_slice(&bytes),
                    Some(Ok(None)) | None => return Ok(None),
                    Some(Err(err)) => return Err(err),
                },
            }
        }
    }
}

#[cfg(unix)]
fn open_unix_serial(
    device_path: &str,
    baud_rate: u32,
    data_bits: u8,
    parity: SerialParity,
    stop_bits: u8,
) -> Result<ScaleConnection, ScaleTransportError> {
    use rustix::fs::{Mode, OFlags, open};
    use rustix::termios::{ControlModes, OptionalActions, tcgetattr, tcsetattr};

    let owned_fd = open(
        device_path,
        OFlags::RDWR | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|errno| {
        let io_err = io::Error::from_raw_os_error(errno.raw_os_error());
        ScaleTransportError::from_serial_io(device_path, &io_err)
    })?;

    if let Ok(mut termios) = tcgetattr(&owned_fd) {
        termios.make_raw();
        termios
            .control_modes
            .insert(ControlModes::CREAD | ControlModes::CLOCAL);
        termios.control_modes.remove(ControlModes::CSIZE);
        let cs = match data_bits {
            5 => ControlModes::CS5,
            6 => ControlModes::CS6,
            7 => ControlModes::CS7,
            _ => ControlModes::CS8,
        };
        termios.control_modes.insert(cs);

        match parity {
            SerialParity::None => {
                termios
                    .control_modes
                    .remove(ControlModes::PARENB | ControlModes::PARODD);
            }
            SerialParity::Even => {
                termios.control_modes.insert(ControlModes::PARENB);
                termios.control_modes.remove(ControlModes::PARODD);
            }
            SerialParity::Odd => {
                termios
                    .control_modes
                    .insert(ControlModes::PARENB | ControlModes::PARODD);
            }
        }

        if stop_bits == 2 {
            termios.control_modes.insert(ControlModes::CSTOPB);
        } else {
            termios.control_modes.remove(ControlModes::CSTOPB);
        }

        let _ = termios.set_speed(baud_rate);
        tcsetattr(&owned_fd, OptionalActions::Now, &termios).map_err(|errno| {
            let io_err = io::Error::from_raw_os_error(errno.raw_os_error());
            ScaleTransportError::from_serial_io(device_path, &io_err)
        })?;
    }

    let reader_file = std::fs::File::from(owned_fd);
    let writer_file = reader_file
        .try_clone()
        .map_err(|err| ScaleTransportError::from_serial_io(device_path, &err))?;

    let (tx, rx) = tokio::sync::mpsc::channel::<io::Result<Option<Vec<u8>>>>(32);
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader_stop = std::sync::Arc::clone(&stop);

    std::thread::Builder::new()
        .name("zetik-scale-serial".to_owned())
        .spawn(move || {
            serial_reader_loop(reader_file, &tx, &reader_stop);
        })
        .map_err(|err| ScaleTransportError::from_serial_io(device_path, &err))?;

    Ok(ScaleConnection::Serial {
        writer: std::sync::Arc::new(std::sync::Mutex::new(writer_file)),
        rx,
        stop,
        read_buf: Vec::with_capacity(128),
    })
}

#[cfg(unix)]
fn serial_reader_loop(
    mut file: std::fs::File,
    tx: &tokio::sync::mpsc::Sender<io::Result<Option<Vec<u8>>>>,
    stop: &std::sync::atomic::AtomicBool,
) {
    use std::io::Read as _;
    use std::sync::atomic::Ordering;

    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    /// Poll slice timeout so shutdown is observed promptly without busy-spinning.
    const SERIAL_POLL_SLICE: Timespec = Timespec {
        tv_sec: 0,
        tv_nsec: 50_000_000,
    };

    let mut chunk = [0u8; 256];
    while !stop.load(Ordering::Relaxed) {
        let mut fds = [PollFd::new(&file, PollFlags::IN)];
        match poll(&mut fds, Some(&SERIAL_POLL_SLICE)) {
            Ok(0) => {}
            Ok(_) => {
                let revents = fds[0].revents();
                if revents.contains(PollFlags::IN) {
                    match file.read(&mut chunk) {
                        Ok(0) => {
                            let _ = tx.blocking_send(Ok(None));
                            break;
                        }
                        Ok(n) => {
                            if tx.blocking_send(Ok(Some(chunk[..n].to_vec()))).is_err() {
                                break;
                            }
                        }
                        Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                        Err(err) => {
                            let _ = tx.blocking_send(Err(err));
                            break;
                        }
                    }
                } else if revents.intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL) {
                    let _ = tx.blocking_send(Ok(None));
                    break;
                }
            }
            Err(errno) if errno == rustix::io::Errno::INTR => {}
            Err(errno) => {
                let _ = tx.blocking_send(Err(io::Error::from_raw_os_error(errno.raw_os_error())));
                break;
            }
        }
    }
}

#[cfg(not(unix))]
fn open_unix_serial(
    device_path: &str,
    _baud_rate: u32,
    _data_bits: u8,
    _parity: SerialParity,
    _stop_bits: u8,
) -> Result<ScaleConnection, ScaleTransportError> {
    Err(ScaleTransportError {
        message: format!(
            "local RS-232/USB-Serial transport `{device_path}` is only supported on Unix hosts"
        ),
        permission_hint: None,
    })
}
