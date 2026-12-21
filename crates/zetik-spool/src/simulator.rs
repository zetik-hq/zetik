//! Virtual thermal printer simulator with real TCP 9100, UDP SNMP, and HTTP control.

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{Mutex, watch};
use tracing::{Level, event};

use crate::error::SpoolError;
use crate::protocol::{FaultKind, HostStatus, RfidCounters};
use crate::sim_rfid::{
    RfidCommands, SimulatedTag, VoidedLabel, faulted_read_back_epc, read_back_reply, simulated_tid,
};
use crate::snmp::{
    OID_HR_PRINTER_ERROR_STATE, OID_HR_PRINTER_STATUS, OID_PRT_CONSOLE_DISPLAY,
    OID_PRT_MARKER_LIFE_COUNT, OID_SYS_DESCR, SnmpValue, decode_get_request, encode_get_response,
};

/// Default loopback TCP 9100 socket address for the simulator.
pub const DEFAULT_TCP_BIND: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 9100);
/// Default loopback UDP SNMP socket address for the simulator.
pub const DEFAULT_SNMP_BIND: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 1161);

/// Configuration for spawning a [`VirtualPrinter`] simulator instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VirtualPrinterConfig {
    /// Human-readable printer identifier reported over SNMP and HTTP.
    pub name: String,
    /// Socket address for the raw TCP 9100 print listener.
    pub tcp_bind: SocketAddr,
    /// Socket address for the UDP SNMP status agent.
    pub snmp_bind: SocketAddr,
    /// Optional socket address for the local HTTP fault-injection server.
    pub http_control_bind: Option<SocketAddr>,
    /// Seed of the deterministic TIDs reported by the simulated RFID encoder.
    ///
    /// The `n`-th encoded tag (zero-based) reports TID `E2801160` followed by
    /// `seed + n` as eight uppercase hex digits.
    #[serde(default)]
    pub rfid_tid_seed: u32,
}

impl VirtualPrinterConfig {
    /// Creates a simulator configuration bound to default loopback ports.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            tcp_bind: DEFAULT_TCP_BIND,
            snmp_bind: DEFAULT_SNMP_BIND,
            http_control_bind: None,
            rfid_tid_seed: 0,
        }
    }

    /// Sets the seed of the simulated RFID chip TIDs.
    #[must_use]
    pub const fn with_rfid_tid_seed(mut self, seed: u32) -> Self {
        self.rfid_tid_seed = seed;
        self
    }

    /// Overrides the TCP 9100 bind address.
    #[must_use]
    pub const fn with_tcp_bind(mut self, addr: SocketAddr) -> Self {
        self.tcp_bind = addr;
        self
    }

    /// Overrides the UDP SNMP bind address.
    #[must_use]
    pub const fn with_snmp_bind(mut self, addr: SocketAddr) -> Self {
        self.snmp_bind = addr;
        self
    }

    /// Enables the local HTTP fault-injection control server on `addr`.
    #[must_use]
    pub const fn with_http_control_bind(mut self, addr: SocketAddr) -> Self {
        self.http_control_bind = Some(addr);
        self
    }
}

#[derive(Debug)]
struct PrinterState {
    name: String,
    active_fault: Option<FaultKind>,
    scheduled_fault: Option<(u64, FaultKind)>,
    /// Sticky RFID fault applied to every RFID label until cleared.
    active_rfid_fault: Option<FaultKind>,
    /// One-shot RFID faults keyed by zero-based physical label index.
    scheduled_rfid_faults: BTreeMap<u64, FaultKind>,
    printed_labels: Vec<Vec<u8>>,
    unprinted_in_batch: u32,
    rfid_tid_seed: u32,
    /// Number of physical chips met so far; indexes the next simulated TID.
    chips_seen: usize,
    encoded_tags: Vec<SimulatedTag>,
    voided_labels: Vec<VoidedLabel>,
    /// Cumulative `~RV` counters of valid tags and voided labels.
    rfid_counters: RfidCounters,
}

/// Result of processing one label payload on a TCP 9100 connection.
#[derive(Debug, Default)]
struct LabelOutcome {
    /// Drop the TCP connection immediately (`Disconnect`).
    drop_connection: bool,
    /// Bytes sent back to the host, such as `^HV` read-back lines.
    reply: Vec<u8>,
}

impl PrinterState {
    fn new(name: String, rfid_tid_seed: u32) -> Self {
        Self {
            name,
            active_fault: None,
            scheduled_fault: None,
            active_rfid_fault: None,
            scheduled_rfid_faults: BTreeMap::new(),
            printed_labels: Vec::new(),
            unprinted_in_batch: 0,
            rfid_tid_seed,
            chips_seen: 0,
            encoded_tags: Vec::new(),
            voided_labels: Vec::new(),
            rfid_counters: RfidCounters::default(),
        }
    }

    /// Records `fault` as active, or scheduled at `at_label`, routing RFID faults apart.
    fn set_fault(&mut self, fault: FaultKind, at_label: Option<u64>) {
        match (fault.is_rfid(), at_label) {
            (true, Some(index)) => {
                self.scheduled_rfid_faults.insert(index, fault);
            }
            (true, None) => self.active_rfid_fault = Some(fault),
            (false, Some(index)) => self.scheduled_fault = Some((index, fault)),
            (false, None) => self.active_fault = Some(fault),
        }
    }

    /// Clears every active and scheduled fault, hardware and RFID alike.
    fn clear_faults(&mut self) {
        self.active_fault = None;
        self.scheduled_fault = None;
        self.active_rfid_fault = None;
        self.scheduled_rfid_faults.clear();
        self.unprinted_in_batch = 0;
    }

    /// Encodes the label's `^RFW` EPC into a new simulated tag and builds the `^HV` reply.
    ///
    /// An RFID fault scheduled at `label_index` (or a sticky one) voids the
    /// label instead: the voided chip is not added to the encoded tags and
    /// answers with a corrupted EPC or nothing at all. A `ReadBackLost` fault
    /// encodes the tag normally but drops its `^HV` reply.
    fn encode_rfid(&mut self, label_index: u64, label: &[u8]) -> Vec<u8> {
        let scheduled = self.scheduled_rfid_faults.remove(&label_index);
        let Some(commands) = RfidCommands::parse(label) else {
            return Vec::new();
        };
        let fault = scheduled.or(self.active_rfid_fault);
        let tid_hex = simulated_tid(self.rfid_tid_seed, self.chips_seen);
        if fault != Some(FaultKind::NoTag) {
            self.chips_seen = self.chips_seen.saturating_add(1);
        }
        let read_back_lost = match fault {
            None => false,
            Some(FaultKind::ReadBackLost) => true,
            Some(fault) => return self.void_rfid(label_index, fault, &commands, tid_hex),
        };
        let tag = SimulatedTag {
            epc_hex: commands.epc_hex.clone(),
            tid_hex,
        };
        let reply = read_back_reply(&commands, &tag);
        self.encoded_tags.push(tag);
        self.rfid_counters.valid = self.rfid_counters.valid.saturating_add(1);
        if read_back_lost { Vec::new() } else { reply }
    }

    /// Voids the label for `fault` and builds the faulted `^HV` reply, if any.
    fn void_rfid(
        &mut self,
        label_index: u64,
        fault: FaultKind,
        commands: &RfidCommands,
        tid_hex: String,
    ) -> Vec<u8> {
        self.rfid_counters.void = self.rfid_counters.void.saturating_add(1);
        self.voided_labels.push(VoidedLabel { label_index, fault });
        match faulted_read_back_epc(fault, &commands.epc_hex) {
            Some(epc_hex) => read_back_reply(commands, &SimulatedTag { epc_hex, tid_hex }),
            None => Vec::new(),
        }
    }

    fn host_status(&self) -> HostStatus {
        let mut status = HostStatus::ready();
        status.labels_remaining_in_batch = self.unprinted_in_batch;
        match self.active_fault {
            Some(FaultKind::RibbonOut) => status.ribbon_out = true,
            Some(FaultKind::PaperOut) => status.paper_out = true,
            Some(FaultKind::HeadOpen) => status.head_open = true,
            Some(FaultKind::Paused | FaultKind::Jammed) => status.paused = true,
            Some(
                FaultKind::Disconnect
                | FaultKind::DeadChip
                | FaultKind::WeakWrite
                | FaultKind::ReadMismatch
                | FaultKind::NoTag
                | FaultKind::ReadBackLost,
            )
            | None => {}
        }
        status
    }

    fn hr_printer_status(&self) -> i64 {
        if self.active_fault.is_some() {
            5 // warning / down
        } else {
            3 // idle
        }
    }

    fn detected_error_state(&self) -> Vec<u8> {
        let mask: u8 = match self.active_fault {
            None
            | Some(
                FaultKind::DeadChip
                | FaultKind::WeakWrite
                | FaultKind::ReadMismatch
                | FaultKind::NoTag
                | FaultKind::ReadBackLost,
            ) => 0x00,
            Some(FaultKind::PaperOut) => 0x40,  // bit 1: noPaper
            Some(FaultKind::RibbonOut) => 0x10, // bit 3: noToner / ribbon
            Some(FaultKind::HeadOpen) => 0x08,  // bit 4: doorOpen
            Some(FaultKind::Jammed) => 0x04,    // bit 5: jammed
            Some(FaultKind::Paused | FaultKind::Disconnect) => 0x02, // bit 6: offline
        };
        vec![mask]
    }

    fn console_display(&self) -> &'static str {
        match self.active_fault {
            None => "READY",
            Some(fault) => fault.console_label(),
        }
    }

    /// Processes a single incoming label payload.
    ///
    /// A printed label carrying `^RFW` is encoded into a simulated tag; its
    /// `^HV` read-back is returned as reply bytes.
    fn process_label(&mut self, payload: Vec<u8>) -> LabelOutcome {
        let next_index = u64::try_from(self.printed_labels.len()).unwrap_or(u64::MAX);

        if let Some((target_index, fault)) = self.scheduled_fault
            && next_index == target_index
        {
            self.active_fault = Some(fault);
            self.scheduled_fault = None;
        }

        match self.active_fault {
            Some(FaultKind::Disconnect) => LabelOutcome {
                drop_connection: true,
                reply: Vec::new(),
            },
            Some(_) => {
                self.unprinted_in_batch = self.unprinted_in_batch.saturating_add(1);
                LabelOutcome::default()
            }
            None => {
                let reply = self.encode_rfid(next_index, &payload);
                self.printed_labels.push(payload);
                LabelOutcome {
                    drop_connection: false,
                    reply,
                }
            }
        }
    }
}

/// Entrypoint for spawning a virtual thermal printer simulator.
///
/// Does not simulate `^RS` in-printer retries: each `^XA...^XZ` is one physical label.
#[derive(Debug, Clone, Copy)]
pub struct VirtualPrinter;

impl VirtualPrinter {
    /// Binds TCP 9100, UDP SNMP, and optional HTTP control sockets and starts serving.
    ///
    /// # Errors
    /// Returns [`SpoolError::Io`] if any configured socket fails to bind.
    pub async fn spawn(config: VirtualPrinterConfig) -> Result<VirtualPrinterHandle, SpoolError> {
        let tcp_listener = TcpListener::bind(config.tcp_bind).await?;
        let tcp_addr = tcp_listener.local_addr()?;

        let snmp_socket = UdpSocket::bind(config.snmp_bind).await?;
        let snmp_addr = snmp_socket.local_addr()?;

        let http_listener = match config.http_control_bind {
            Some(addr) => Some(TcpListener::bind(addr).await?),
            None => None,
        };
        let http_control_addr = match &http_listener {
            Some(listener) => Some(listener.local_addr()?),
            None => None,
        };

        let state = Arc::new(Mutex::new(PrinterState::new(
            config.name.clone(),
            config.rfid_tid_seed,
        )));
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let tcp_state = Arc::clone(&state);
        let tcp_rx = shutdown_rx.clone();
        let tcp_task = tokio::spawn(async move {
            run_tcp_server(tcp_listener, tcp_state, tcp_rx).await;
        });

        let snmp_state = Arc::clone(&state);
        let snmp_rx = shutdown_rx.clone();
        let snmp_task = tokio::spawn(async move {
            run_snmp_server(snmp_socket, snmp_state, snmp_rx).await;
        });

        let http_task = http_listener.map(|listener| {
            let http_state = Arc::clone(&state);
            let http_rx = shutdown_rx.clone();
            tokio::spawn(async move {
                run_http_server(listener, http_state, http_rx).await;
            })
        });

        event!(
            name: "simulator.printer.started",
            Level::INFO,
            printer.name = %config.name,
            tcp.addr = %tcp_addr,
            snmp.addr = %snmp_addr,
            "virtual thermal printer started",
        );

        Ok(VirtualPrinterHandle {
            tcp_addr,
            snmp_addr,
            http_control_addr,
            state,
            shutdown_tx,
            tasks: vec![Some(tcp_task), Some(snmp_task), http_task],
        })
    }
}

/// In-process control handle for inspecting and fault-injecting a running [`VirtualPrinter`].
#[derive(Debug)]
pub struct VirtualPrinterHandle {
    tcp_addr: SocketAddr,
    snmp_addr: SocketAddr,
    http_control_addr: Option<SocketAddr>,
    state: Arc<Mutex<PrinterState>>,
    shutdown_tx: watch::Sender<bool>,
    tasks: Vec<Option<tokio::task::JoinHandle<()>>>,
}

impl VirtualPrinterHandle {
    /// Returns the bound loopback TCP 9100 address.
    #[must_use]
    pub const fn tcp_addr(&self) -> SocketAddr {
        self.tcp_addr
    }

    /// Returns the bound loopback UDP SNMP address.
    #[must_use]
    pub const fn snmp_addr(&self) -> SocketAddr {
        self.snmp_addr
    }

    /// Returns the bound local HTTP fault-injection address if enabled.
    #[must_use]
    pub const fn http_control_addr(&self) -> Option<SocketAddr> {
        self.http_control_addr
    }

    /// Immediately injects `fault` into the virtual printer.
    ///
    /// A hardware fault stops printing. An RFID fault ([`FaultKind::is_rfid`])
    /// voids every following RFID label until [`Self::clear_faults`].
    pub async fn inject_fault(&self, fault: FaultKind) {
        let mut st = self.state.lock().await;
        st.set_fault(fault, None);
    }

    /// Schedules `fault` to trigger at zero-based `label_index`.
    ///
    /// Labels `0..label_index` print normally; `label_index` triggers the fault
    /// before being printed. An RFID fault voids only that label, and several
    /// RFID faults may be scheduled at different labels.
    pub async fn schedule_fault_at_label(&self, label_index: u64, fault: FaultKind) {
        let mut st = self.state.lock().await;
        st.set_fault(fault, Some(label_index));
    }

    /// Clears all active and scheduled faults.
    pub async fn clear_faults(&self) {
        let mut st = self.state.lock().await;
        st.clear_faults();
    }

    /// Returns every label voided by an RFID fault, in print order.
    pub async fn voided_labels(&self) -> Vec<VoidedLabel> {
        let st = self.state.lock().await;
        st.voided_labels.clone()
    }

    /// Returns a cloned snapshot of all successfully printed label payloads.
    pub async fn printed_labels(&self) -> Vec<Vec<u8>> {
        let st = self.state.lock().await;
        st.printed_labels.clone()
    }

    /// Returns the total number of labels successfully printed.
    pub async fn printed_count(&self) -> u64 {
        let st = self.state.lock().await;
        u64::try_from(st.printed_labels.len()).unwrap_or(u64::MAX)
    }

    /// Returns every tag written by the simulated RFID encoder, in encoding order.
    pub async fn encoded_tags(&self) -> Vec<SimulatedTag> {
        let st = self.state.lock().await;
        st.encoded_tags.clone()
    }

    /// Returns the cumulative RFID counters that `~RV` reports.
    pub async fn rfid_counters(&self) -> RfidCounters {
        let st = self.state.lock().await;
        st.rfid_counters
    }

    /// Returns the current Zebra `~HS` host status snapshot.
    pub async fn host_status(&self) -> HostStatus {
        let st = self.state.lock().await;
        st.host_status()
    }

    /// Gracefully stops all simulator listener tasks.
    pub async fn shutdown(mut self) {
        let _ = self.shutdown_tx.send(true);
        for task in self.tasks.drain(..).flatten() {
            task.abort();
            let _ = task.await;
        }
    }
}

async fn run_tcp_server(
    listener: TcpListener,
    state: Arc<Mutex<PrinterState>>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let Ok((stream, _peer)) = accepted else {
                    break;
                };
                let conn_state = Arc::clone(&state);
                let conn_shutdown = shutdown.clone();
                tokio::spawn(async move {
                    handle_tcp_connection(stream, conn_state, conn_shutdown).await;
                });
            }
        }
    }
}

async fn handle_tcp_connection(
    mut stream: TcpStream,
    state: Arc<Mutex<PrinterState>>,
    mut shutdown: watch::Receiver<bool>,
) {
    let _ = stream.set_nodelay(true);
    let mut pending = Vec::new();
    let mut chunk = [0u8; 4096];

    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    break;
                }
            }
            read_res = stream.read(&mut chunk) => {
                let Ok(n) = read_res else {
                    break;
                };
                if n == 0 {
                    break;
                }
                pending.extend_from_slice(&chunk[..n]);
                if process_tcp_buffer(&mut stream, &mut pending, &state).await {
                    break;
                }
            }
        }
    }
}

/// Extracts framed labels and `~HS` queries from `pending`.
///
/// Returns `true` when the connection must be dropped immediately.
async fn process_tcp_buffer(
    stream: &mut TcpStream,
    pending: &mut Vec<u8>,
    state: &Arc<Mutex<PrinterState>>,
) -> bool {
    loop {
        // Trim leading ASCII whitespace / CR / LF between commands.
        let trim_len = pending
            .iter()
            .take_while(|&&b| b == b' ' || b == b'\r' || b == b'\n' || b == b'\t')
            .count();
        if trim_len > 0 {
            pending.drain(..trim_len);
        }
        if pending.is_empty() {
            return false;
        }

        // Case 1: Leading `~HS` host status query.
        if pending.starts_with(b"~HS") {
            pending.drain(..3);
            let response = {
                let mut st = state.lock().await;
                if st.active_fault == Some(FaultKind::Disconnect) {
                    return true;
                }
                let hs = st.host_status().to_zpl_hs();
                st.unprinted_in_batch = 0;
                hs
            };
            if stream.write_all(response.as_bytes()).await.is_err() {
                return true;
            }
            if stream.flush().await.is_err() {
                return true;
            }
            continue;
        }

        // Case 1b: Leading `~RV` cumulative RFID counter query.
        if pending.starts_with(b"~RV") {
            pending.drain(..3);
            let response = {
                let st = state.lock().await;
                if st.active_fault == Some(FaultKind::Disconnect) {
                    return true;
                }
                st.rfid_counters.to_zpl_rv()
            };
            if !write_reply(stream, response.as_bytes()).await {
                return true;
            }
            continue;
        }

        // Case 2: Leading Zebra ZPL2 label `^XA ... ^XZ`.
        if pending.starts_with(b"^XA") {
            let Some(end_pos) = find_subslice(pending, b"^XZ") else {
                return false; // Wait for remainder of ZPL format.
            };
            let label: Vec<u8> = pending.drain(..end_pos + 3).collect();
            let outcome = {
                let mut st = state.lock().await;
                st.process_label(label)
            };
            if outcome.drop_connection || !write_reply(stream, &outcome.reply).await {
                return true;
            }
            continue;
        }

        // Case 3: Non-ZPL payload (TSPL2, SBPL, DPL, PDF) delimited by a trailing `~HS`.
        if let Some(hs_pos) = find_subslice(pending, b"~HS") {
            let label: Vec<u8> = pending.drain(..hs_pos).collect();
            if !label.is_empty() {
                let outcome = {
                    let mut st = state.lock().await;
                    st.process_label(label)
                };
                if outcome.drop_connection || !write_reply(stream, &outcome.reply).await {
                    return true;
                }
            }
            continue;
        }

        // Incomplete non-ZPL payload waiting for trailing `~HS` or more bytes.
        return false;
    }
}

/// Writes `reply` to the host; returns `false` when the socket failed.
async fn write_reply(stream: &mut TcpStream, reply: &[u8]) -> bool {
    if reply.is_empty() {
        return true;
    }
    stream.write_all(reply).await.is_ok() && stream.flush().await.is_ok()
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

async fn run_snmp_server(
    socket: UdpSocket,
    state: Arc<Mutex<PrinterState>>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut buf = [0u8; 2048];
    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    break;
                }
            }
            recv_res = socket.recv_from(&mut buf) => {
                let Ok((n, peer)) = recv_res else {
                    break;
                };
                let Ok(req) = decode_get_request(&buf[..n]) else {
                    continue;
                };
                let st = state.lock().await;
                let count = u32::try_from(st.printed_labels.len()).unwrap_or(u32::MAX);
                let mut pairs: Vec<(&[u32], SnmpValue)> = Vec::with_capacity(req.oids.len());
                for oid in &req.oids {
                    let val = if oid.as_slice() == OID_HR_PRINTER_STATUS {
                        SnmpValue::Integer(st.hr_printer_status())
                    } else if oid.as_slice() == OID_HR_PRINTER_ERROR_STATE {
                        SnmpValue::OctetString(st.detected_error_state())
                    } else if oid.as_slice() == OID_PRT_MARKER_LIFE_COUNT {
                        SnmpValue::Counter32(count)
                    } else if oid.as_slice() == OID_PRT_CONSOLE_DISPLAY {
                        SnmpValue::OctetString(st.console_display().as_bytes().to_vec())
                    } else if oid.as_slice() == OID_SYS_DESCR {
                        SnmpValue::OctetString(
                            format!("Zetik Virtual Thermal Printer ({})", st.name).into_bytes(),
                        )
                    } else {
                        SnmpValue::Null
                    };
                    pairs.push((oid.as_slice(), val));
                }
                if let Ok(resp) =
                    encode_get_response(req.version, &req.community, req.request_id, &pairs)
                {
                    let _ = socket.send_to(&resp, peer).await;
                }
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct HttpFaultRequest {
    kind: FaultKind,
    at_label: Option<u64>,
}

async fn run_http_server(
    listener: TcpListener,
    state: Arc<Mutex<PrinterState>>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            _ = shutdown.changed() => {
                if *shutdown.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let Ok((stream, _peer)) = accepted else {
                    break;
                };
                let conn_state = Arc::clone(&state);
                tokio::spawn(async move {
                    handle_http_connection(stream, conn_state).await;
                });
            }
        }
    }
}

async fn handle_http_connection(mut stream: TcpStream, state: Arc<Mutex<PrinterState>>) {
    let mut buf = vec![0u8; 8192];
    let Ok(n) = stream.read(&mut buf).await else {
        return;
    };
    if n == 0 {
        return;
    }
    let raw = String::from_utf8_lossy(&buf[..n]);
    let mut lines = raw.lines();
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();
    let body = raw.split("\r\n\r\n").nth(1).unwrap_or_default();

    let (status_line, json_body) = match (method, path) {
        ("GET", "/status") => {
            let st = state.lock().await;
            let payload = serde_json::json!({
                "name": st.name,
                "printed_count": st.printed_labels.len(),
                "active_fault": st.active_fault,
                "scheduled_fault": st.scheduled_fault,
                "active_rfid_fault": st.active_rfid_fault,
                "scheduled_rfid_faults": st.scheduled_rfid_faults,
                "voided_labels": st.voided_labels,
                "rfid_counters": st.rfid_counters,
                "host_status": st.host_status(),
            });
            ("200 OK", payload.to_string())
        }
        ("GET", "/labels") => {
            let st = state.lock().await;
            let payload = serde_json::json!({
                "count": st.printed_labels.len(),
            });
            ("200 OK", payload.to_string())
        }
        ("POST", "/fault") => match serde_json::from_str::<HttpFaultRequest>(body) {
            Ok(req) => {
                let mut st = state.lock().await;
                st.set_fault(req.kind, req.at_label);
                (
                    "200 OK",
                    serde_json::json!({ "ok": true, "kind": req.kind, "at_label": req.at_label })
                        .to_string(),
                )
            }
            Err(err) => (
                "400 Bad Request",
                serde_json::json!({ "error": err.to_string() }).to_string(),
            ),
        },
        ("POST", "/clear") => {
            let mut st = state.lock().await;
            st.clear_faults();
            ("200 OK", serde_json::json!({ "ok": true }).to_string())
        }
        ("POST", "/reset") => {
            let mut st = state.lock().await;
            st.clear_faults();
            st.printed_labels.clear();
            st.chips_seen = 0;
            st.encoded_tags.clear();
            st.voided_labels.clear();
            st.rfid_counters = RfidCounters::default();
            ("200 OK", serde_json::json!({ "ok": true }).to_string())
        }
        _ => (
            "404 Not Found",
            serde_json::json!({ "error": "not found" }).to_string(),
        ),
    };

    let response = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{json_body}",
        json_body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.flush().await;
}
