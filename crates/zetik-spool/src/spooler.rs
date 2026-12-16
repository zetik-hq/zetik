//! High-availability bounded-window thermal printer pool spooler.

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, broadcast};
use tracing::{Level, event};

use crate::error::SpoolError;
use crate::odometer::{HeadOdometer, WearAlertLevel, WearThresholds};
use crate::protocol::RfidCounters;
use crate::snmp::{SnmpStatus, query_snmp_status};
use crate::transport::{PayloadFormat, ProbeReply, Tcp9100Connection, TransportKind};

/// Default `SNMPv2c` community string used for Printer-MIB health polling.
const DEFAULT_SNMP_COMMUNITY: &str = "public";

/// Default in-flight label window size (strict 1-in-flight for serialized/SSCC labels).
pub const DEFAULT_WINDOW_SIZE: usize = 1;
/// Maximum allowed bounded window size for static batches.
pub const MAX_WINDOW_SIZE: usize = 8;
/// Default short TCP connect/write/probe timeout for `< 1s` failover.
pub const DEFAULT_TCP_TIMEOUT: Duration = Duration::from_millis(300);
/// Default rated printhead lifetime limit (50 km = 50,000,000 mm).
pub const DEFAULT_HEAD_LIMIT_MM: i64 = 50_000_000;
/// Broadcast channel capacity for live spooler events.
const EVENT_CHANNEL_CAPACITY: usize = 256;

/// Operational role of a printer within a high-availability pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PoolRole {
    /// Active primary printer receiving traffic first.
    Primary,
    /// Hot standby printer activated automatically upon primary failure.
    StandbyFailover,
    /// Active printer sharing burst windows in round-robin order.
    LoadBalanced,
}

/// Current operational health of a pool member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PrinterHealth {
    /// Printer is healthy and eligible to receive labels.
    Online,
    /// Printer faulted and is excluded from scheduling until cleared.
    Faulted {
        /// Fault reason detected by `~HS` probe or transport error.
        reason: String,
    },
}

/// Configuration for a single physical or virtual printer in a pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrinterConfig {
    /// Stable unique identifier for this printer.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Failover or load-balancing role in the pool.
    pub role: PoolRole,
    /// Network or local device transport endpoint.
    pub transport: TransportKind,
    /// Optional UDP SNMP socket address for telemetry polling.
    pub snmp_addr: Option<SocketAddr>,
    /// Rated thermal printhead lifetime in millimeters.
    pub head_limit_mm: i64,
    /// Preventive maintenance wear thresholds (Amber/Red).
    pub wear_thresholds: WearThresholds,
    /// Whether the printer carries a calibrated UHF RFID encoder.
    ///
    /// Once any pool member is flagged, labels that need an RFID read-back
    /// only go to flagged printers, and RFID failover only targets them.
    #[serde(default)]
    pub rfid_capable: bool,
}

impl PrinterConfig {
    /// Creates a printer configuration with an arbitrary [`TransportKind`].
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        role: PoolRole,
        transport: TransportKind,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            role,
            transport,
            snmp_addr: None,
            head_limit_mm: DEFAULT_HEAD_LIMIT_MM,
            wear_thresholds: WearThresholds::DEFAULT,
            rfid_capable: false,
        }
    }

    /// Creates a raw TCP 9100 printer configuration.
    #[must_use]
    pub fn tcp(
        id: impl Into<String>,
        name: impl Into<String>,
        role: PoolRole,
        addr: SocketAddr,
    ) -> Self {
        Self::new(id, name, role, TransportKind::TcpRaw9100 { addr })
    }

    /// Sets the optional UDP SNMP address.
    #[must_use]
    pub const fn with_snmp_addr(mut self, addr: SocketAddr) -> Self {
        self.snmp_addr = Some(addr);
        self
    }

    /// Overrides the rated printhead lifetime limit in millimeters.
    #[must_use]
    pub const fn with_head_limit_mm(mut self, head_limit_mm: i64) -> Self {
        self.head_limit_mm = head_limit_mm;
        self
    }

    /// Overrides the preventive wear alert thresholds.
    #[must_use]
    pub const fn with_wear_thresholds(mut self, thresholds: WearThresholds) -> Self {
        self.wear_thresholds = thresholds;
        self
    }

    /// Flags whether the printer can encode and read back RFID tags.
    #[must_use]
    pub const fn with_rfid_capable(mut self, rfid_capable: bool) -> Self {
        self.rfid_capable = rfid_capable;
        self
    }
}

/// Configuration for a [`PrinterPoolSpooler`] instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpoolerConfig {
    /// Identifier of the printer pool (for example `DOCK-A`).
    pub pool_id: String,
    /// Maximum labels in flight before a synchronous `~HS` barrier (`1..=8`).
    pub window_size: usize,
    /// TCP connect and write timeout.
    pub tcp_timeout: Duration,
    /// Synchronous `~HS` host status read timeout.
    pub probe_timeout: Duration,
}

impl SpoolerConfig {
    /// Creates a pool spooler configuration with industrial HA defaults.
    #[must_use]
    pub fn new(pool_id: impl Into<String>) -> Self {
        Self {
            pool_id: pool_id.into(),
            window_size: DEFAULT_WINDOW_SIZE,
            tcp_timeout: DEFAULT_TCP_TIMEOUT,
            probe_timeout: DEFAULT_TCP_TIMEOUT,
        }
    }

    /// Sets the bounded send window size (`1..=8`).
    #[must_use]
    pub const fn with_window_size(mut self, window_size: usize) -> Self {
        self.window_size = window_size;
        self
    }

    /// Sets the TCP connect and write timeout.
    #[must_use]
    pub const fn with_tcp_timeout(mut self, timeout: Duration) -> Self {
        self.tcp_timeout = timeout;
        self
    }

    /// Sets the synchronous `~HS` status probe timeout.
    #[must_use]
    pub const fn with_probe_timeout(mut self, timeout: Duration) -> Self {
        self.probe_timeout = timeout;
        self
    }

    fn validate(&self) -> Result<(), SpoolError> {
        if self.pool_id.trim().is_empty() {
            return Err(SpoolError::InvalidConfig(
                "pool_id must not be empty".to_owned(),
            ));
        }
        if self.window_size == 0 || self.window_size > MAX_WINDOW_SIZE {
            return Err(SpoolError::InvalidConfig(format!(
                "window_size must be in 1..={MAX_WINDOW_SIZE}, got {}",
                self.window_size
            )));
        }
        if self.tcp_timeout.is_zero() || self.probe_timeout.is_zero() {
            return Err(SpoolError::InvalidConfig(
                "tcp_timeout and probe_timeout must be non-zero".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Single label unit submitted to a [`PrinterPoolSpooler`] burst.
///
/// `Debug` prints the payload length only: an RFID payload can carry a tag
/// access password, which must never reach logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelUnit {
    /// Monotonic sequence number within the print burst.
    pub sequence: u64,
    /// Native printer language format of `payload`.
    pub format: PayloadFormat,
    /// Raw bytes for this single label.
    pub payload: Vec<u8>,
    /// Label canvas height in integer micrometers (`canvas.height_um`).
    pub height_um: i64,
    /// Inter-label gap in integer micrometers (`canvas.gap_um`).
    pub gap_um: i64,
    /// Whether `payload` asks the printer for an EPC/TID `^HV` read-back.
    ///
    /// Read-back lines are matched to such labels in print order and reported in
    /// [`BurstReport::rfid_read_backs`].
    #[serde(default)]
    pub rfid_read_back: bool,
}

impl std::fmt::Debug for LabelUnit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LabelUnit")
            .field("sequence", &self.sequence)
            .field("format", &self.format)
            .field("payload_len", &self.payload.len())
            .field("height_um", &self.height_um)
            .field("gap_um", &self.gap_um)
            .field("rfid_read_back", &self.rfid_read_back)
            .finish()
    }
}

/// EPC and TID that a printer read back from an encoded UHF tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RfidReadBack {
    /// EPC bank contents read back after the write, as uppercase hex.
    pub epc_hex: String,
    /// Factory TID of the chip as uppercase hex, when the printer returned it.
    pub tid_hex: Option<String>,
}

impl RfidReadBack {
    /// Groups `EPC:` and `TID:` read-back lines into one entry per tag.
    ///
    /// Each `EPC:` line opens a tag; a following `TID:` line completes it.
    /// Unrelated lines are ignored.
    fn parse_lines(lines: &[String]) -> Vec<Self> {
        let mut tags: Vec<Self> = Vec::new();
        for line in lines {
            if let Some(epc) = line.strip_prefix("EPC:") {
                tags.push(Self {
                    epc_hex: epc.trim().to_ascii_uppercase(),
                    tid_hex: None,
                });
            } else if let Some(tid) = line.strip_prefix("TID:")
                && let Some(last) = tags.last_mut()
                && last.tid_hex.is_none()
            {
                last.tid_hex = Some(tid.trim().to_ascii_uppercase());
            }
        }
        tags
    }
}

/// Lines a printer sends back per RFID label: one `EPC:` and one `TID:` line.
const READ_BACK_LINES_PER_LABEL: usize = 2;

/// Record of an automatic failover transition executed during a burst.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailoverRecord {
    /// Printer identifier that faulted.
    pub from_printer_id: String,
    /// Standby or healthy peer printer that took over.
    pub to_printer_id: String,
    /// Fault reason reported by `~HS` or transport I/O.
    pub reason: String,
    /// First unprinted label sequence replayed on the target printer.
    pub at_sequence: u64,
    /// Measured failover duration in milliseconds.
    pub failover_latency_ms: u64,
}

/// Preventive maintenance wear alert emitted when a printhead crosses a threshold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WearAlert {
    /// Identifier of the printer whose printhead crossed the threshold.
    pub printer_id: String,
    /// Newly reached wear alert severity (`Amber` or `Red`).
    pub level: WearAlertLevel,
    /// Current accumulated linear travel in whole millimeters.
    pub head_odometer_mm: i64,
    /// Rated printhead lifetime limit in millimeters.
    pub head_limit_mm: i64,
}

/// Live operational event broadcast by [`PrinterPoolSpooler`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SpoolEvent {
    /// A printer encountered a hardware or socket fault.
    PrinterFaulted {
        /// Identifier of the faulted printer.
        printer_id: String,
        /// Human-readable fault reason.
        reason: String,
    },
    /// Traffic failed over from a faulted printer to a healthy peer.
    FailoverCompleted(FailoverRecord),
    /// A printer's thermal head crossed a preventive wear threshold.
    WearAlert(WearAlert),
    /// A print burst finished across the pool.
    BurstCompleted {
        /// Pool identifier.
        pool_id: String,
        /// Total labels printed in the burst.
        total_labels: usize,
    },
}

/// Subscription receive error returned by [`SpoolEventSubscription::recv`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpoolSubscriptionError {
    /// Event stream closed because the pool spooler was dropped.
    Closed,
    /// Subscriber lagged behind the broadcast buffer and missed events.
    Lagged {
        /// Number of missed events.
        skipped: u64,
    },
}

/// Owned subscription handle for live [`SpoolEvent`] notifications.
#[derive(Debug)]
pub struct SpoolEventSubscription {
    rx: broadcast::Receiver<SpoolEvent>,
}

impl SpoolEventSubscription {
    /// Awaits the next [`SpoolEvent`] emitted by the pool spooler.
    ///
    /// # Errors
    ///
    /// Returns [`SpoolSubscriptionError::Lagged`] if buffered events were overwritten or
    /// [`SpoolSubscriptionError::Closed`] when the spooler shuts down.
    pub async fn recv(&mut self) -> Result<SpoolEvent, SpoolSubscriptionError> {
        self.rx.recv().await.map_err(|err| match err {
            broadcast::error::RecvError::Closed => SpoolSubscriptionError::Closed,
            broadcast::error::RecvError::Lagged(skipped) => {
                SpoolSubscriptionError::Lagged { skipped }
            }
        })
    }

    /// Attempts to receive a buffered [`SpoolEvent`] without awaiting.
    #[must_use]
    pub fn try_recv(&mut self) -> Option<SpoolEvent> {
        self.rx.try_recv().ok()
    }
}

/// Point-in-time status and odometer snapshot for a pool member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrinterSnapshot {
    /// Printer identifier.
    pub id: String,
    /// Printer display name.
    pub name: String,
    /// Configured pool role.
    pub role: PoolRole,
    /// Current operational health.
    pub health: PrinterHealth,
    /// Total labels successfully printed by this printer.
    pub printed_labels: u64,
    /// Accumulated thermal head travel in whole millimeters.
    pub head_odometer_mm: i64,
    /// Exact accumulated thermal head travel in integer micrometers.
    pub total_um: i64,
    /// Rated thermal head lifetime limit in millimeters.
    pub head_limit_mm: i64,
    /// Current preventive wear alert level.
    pub wear_level: WearAlertLevel,
}

/// Summary report returned after [`PrinterPoolSpooler::dispatch_burst`] completes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BurstReport {
    /// Identifier of the pool that processed the burst.
    pub pool_id: String,
    /// Total number of labels successfully printed.
    pub total_labels: usize,
    /// Per-printer breakdown of printed label counts.
    pub printed_by_printer: BTreeMap<String, usize>,
    /// Failover transitions triggered during the burst.
    pub failovers: Vec<FailoverRecord>,
    /// Preventive wear alerts emitted during the burst.
    pub wear_alerts: Vec<WearAlert>,
    /// RFID read-back per label sequence, for labels flagged `rfid_read_back`.
    ///
    /// A printed RFID label without an entry got no read-back from the printer.
    pub rfid_read_backs: BTreeMap<u64, RfidReadBack>,
    /// End-to-end wall-clock duration of the burst.
    pub elapsed: Duration,
}

#[derive(Debug)]
struct ManagedPrinter {
    config: PrinterConfig,
    health: PrinterHealth,
    odometer: HeadOdometer,
    printed_labels: u64,
    connection: Option<Tcp9100Connection>,
}

impl ManagedPrinter {
    fn new(config: PrinterConfig) -> Result<Self, SpoolError> {
        let odometer = HeadOdometer::new(config.head_limit_mm, config.wear_thresholds)?;
        Ok(Self {
            config,
            health: PrinterHealth::Online,
            odometer,
            printed_labels: 0,
            connection: None,
        })
    }

    fn is_online(&self) -> bool {
        matches!(self.health, PrinterHealth::Online)
    }

    fn snapshot(&self) -> PrinterSnapshot {
        PrinterSnapshot {
            id: self.config.id.clone(),
            name: self.config.name.clone(),
            role: self.config.role,
            health: self.health.clone(),
            printed_labels: self.printed_labels,
            head_odometer_mm: self.odometer.head_odometer_mm(),
            total_um: self.odometer.total_um(),
            head_limit_mm: self.odometer.head_limit_mm(),
            wear_level: self.odometer.wear_level(),
        }
    }

    async fn ensure_connected(&mut self, timeout: Duration) -> Result<(), SpoolError> {
        if self.connection.is_some() {
            return Ok(());
        }
        match &self.config.transport {
            TransportKind::TcpRaw9100 { addr } => {
                let conn = Tcp9100Connection::connect(*addr, timeout).await?;
                self.connection = Some(conn);
                Ok(())
            }
            TransportKind::Tls { .. } => Err(SpoolError::TransportUnsupported {
                transport: "tls".to_owned(),
            }),
            TransportKind::Usb { .. } => Err(SpoolError::TransportUnsupported {
                transport: "usb".to_owned(),
            }),
            TransportKind::Serial { .. } => Err(SpoolError::TransportUnsupported {
                transport: "serial".to_owned(),
            }),
        }
    }
}

#[derive(Debug)]
struct PoolState {
    printers: Vec<ManagedPrinter>,
    lb_cursor: usize,
}

impl PoolState {
    /// Picks the next online printer, restricted to RFID encoders when `needs_rfid`.
    ///
    /// The RFID restriction only applies once some pool member is flagged
    /// `rfid_capable`, so pools without any RFID calibration keep their
    /// historical scheduling.
    fn select_next_printer(&mut self, needs_rfid: bool) -> Option<usize> {
        let (idx, load_balanced) = self.peek_next_printer(needs_rfid)?;
        if load_balanced {
            self.lb_cursor = self.lb_cursor.wrapping_add(1);
        }
        Some(idx)
    }

    /// Returns the printer [`Self::select_next_printer`] would pick, without moving the cursor.
    ///
    /// The flag tells whether the pick came from the load-balanced round-robin.
    fn peek_next_printer(&self, needs_rfid: bool) -> Option<(usize, bool)> {
        let rfid_only = needs_rfid && self.printers.iter().any(|p| p.config.rfid_capable);
        let eligible = |p: &ManagedPrinter, role: PoolRole| {
            p.config.role == role && p.is_online() && (!rfid_only || p.config.rfid_capable)
        };

        // 1. Prefer an online Primary printer.
        if let Some(idx) = self
            .printers
            .iter()
            .position(|p| eligible(p, PoolRole::Primary))
        {
            return Some((idx, false));
        }

        // 2. Round-robin across online LoadBalanced printers.
        let lb_indices: Vec<usize> = self
            .printers
            .iter()
            .enumerate()
            .filter_map(|(i, p)| eligible(p, PoolRole::LoadBalanced).then_some(i))
            .collect();
        if !lb_indices.is_empty() {
            return Some((lb_indices[self.lb_cursor % lb_indices.len()], true));
        }

        // 3. Fall back to an online StandbyFailover printer.
        self.printers
            .iter()
            .position(|p| eligible(p, PoolRole::StandbyFailover))
            .map(|idx| (idx, false))
    }
}

/// Async high-availability spooler managing a pool of thermal printers.
#[derive(Debug, Clone)]
pub struct PrinterPoolSpooler {
    config: SpoolerConfig,
    state: Arc<Mutex<PoolState>>,
    events: broadcast::Sender<SpoolEvent>,
}

impl PrinterPoolSpooler {
    /// Creates a new high-availability spooler for `printers`.
    ///
    /// # Errors
    /// Returns [`SpoolError::InvalidConfig`] if `config` fails validation or
    /// `printers` is empty, or [`SpoolError::InvalidMeasurement`] if any
    /// printer's `head_limit_mm` is invalid.
    pub fn new(config: SpoolerConfig, printers: Vec<PrinterConfig>) -> Result<Self, SpoolError> {
        config.validate()?;
        if printers.is_empty() {
            return Err(SpoolError::InvalidConfig(
                "printer pool must contain at least one printer".to_owned(),
            ));
        }
        let mut managed = Vec::with_capacity(printers.len());
        for p in printers {
            managed.push(ManagedPrinter::new(p)?);
        }
        let (events, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Ok(Self {
            config,
            state: Arc::new(Mutex::new(PoolState {
                printers: managed,
                lb_cursor: 0,
            })),
            events,
        })
    }

    /// Subscribes to live [`SpoolEvent`] notifications emitted by this pool.
    #[must_use]
    pub fn subscribe(&self) -> SpoolEventSubscription {
        SpoolEventSubscription {
            rx: self.events.subscribe(),
        }
    }

    /// Polls configured SNMP endpoints for every printer in the pool and updates fault states.
    ///
    /// Returns the per-printer SNMP query result for every member with `snmp_addr` configured.
    pub async fn poll_snmp_health(&self) -> Vec<(String, Result<SnmpStatus, SpoolError>)> {
        let targets: Vec<(usize, String, SocketAddr)> = {
            let st = self.state.lock().await;
            st.printers
                .iter()
                .enumerate()
                .filter_map(|(idx, p)| {
                    p.config
                        .snmp_addr
                        .map(|addr| (idx, p.config.id.clone(), addr))
                })
                .collect()
        };

        let mut results = Vec::with_capacity(targets.len());
        for (idx, printer_id, snmp_addr) in targets {
            let res =
                query_snmp_status(snmp_addr, DEFAULT_SNMP_COMMUNITY, self.config.probe_timeout)
                    .await;
            if let Ok(ref status) = res
                && let Some(reason) = status.fault_reason()
            {
                let mut st = self.state.lock().await;
                if let Some(printer) = st.printers.get_mut(idx)
                    && printer.is_online()
                {
                    printer.health = PrinterHealth::Faulted {
                        reason: reason.clone(),
                    };
                    printer.connection = None;
                    let _ = self.events.send(SpoolEvent::PrinterFaulted {
                        printer_id: printer_id.clone(),
                        reason,
                    });
                }
            }
            results.push((printer_id, res));
        }
        results
    }

    /// Returns a point-in-time snapshot of every printer in the pool.
    pub async fn snapshots(&self) -> Vec<PrinterSnapshot> {
        let st = self.state.lock().await;
        st.printers.iter().map(ManagedPrinter::snapshot).collect()
    }

    /// Returns the printer the next dispatch would pick, without consuming the pick.
    ///
    /// `needs_rfid` restricts the pick to RFID encoders, as an RFID label does.
    /// Lets a caller compile a label for the printer that will print it. A
    /// failover during that dispatch can still move it to another printer.
    /// Returns `None` when no printer is online.
    pub async fn next_printer_id(&self, needs_rfid: bool) -> Option<String> {
        let st = self.state.lock().await;
        st.peek_next_printer(needs_rfid)
            .map(|(idx, _)| st.printers[idx].config.id.clone())
    }

    /// Marks a previously faulted printer back online after operator recovery.
    ///
    /// # Errors
    /// Returns [`SpoolError::InvalidConfig`] if `printer_id` is not in the pool.
    pub async fn mark_online(&self, printer_id: &str) -> Result<(), SpoolError> {
        let mut st = self.state.lock().await;
        let printer = st
            .printers
            .iter_mut()
            .find(|p| p.config.id == printer_id)
            .ok_or_else(|| {
                SpoolError::InvalidConfig(format!("unknown printer_id '{printer_id}'"))
            })?;
        printer.health = PrinterHealth::Online;
        printer.connection = None;
        Ok(())
    }

    /// Reads the cumulative `~RV` RFID counters of one pool printer.
    ///
    /// The query reuses the printer's TCP 9100 connection, opening it when
    /// needed. A failed query drops the connection but leaves the printer's
    /// health unchanged.
    ///
    /// # Errors
    /// Returns [`SpoolError::InvalidConfig`] if `printer_id` is not in the pool,
    /// or a transport, timeout or protocol error when the printer does not answer.
    pub async fn read_rfid_counters(&self, printer_id: &str) -> Result<RfidCounters, SpoolError> {
        let mut st = self.state.lock().await;
        let printer = st
            .printers
            .iter_mut()
            .find(|p| p.config.id == printer_id)
            .ok_or_else(|| {
                SpoolError::InvalidConfig(format!("unknown printer_id '{printer_id}'"))
            })?;
        printer.ensure_connected(self.config.tcp_timeout).await?;
        let result = match printer.connection.as_mut() {
            Some(conn) => {
                conn.query_rfid_counters(self.config.tcp_timeout, self.config.probe_timeout)
                    .await
            }
            None => Err(SpoolError::Protocol(
                "missing active TCP connection".to_owned(),
            )),
        };
        if result.is_err() {
            printer.connection = None;
        }
        result
    }

    /// Manually faults `from_printer_id` and fails traffic over to a healthy peer.
    ///
    /// # Errors
    /// Returns [`SpoolError::InvalidConfig`] if `from_printer_id` is unknown, or
    /// [`SpoolError::PoolExhausted`] if no healthy standby or peer printer is available.
    pub async fn trigger_manual_failover(
        &self,
        from_printer_id: &str,
        reason: &str,
    ) -> Result<FailoverRecord, SpoolError> {
        let normalized_reason = if reason.trim().is_empty() {
            "Manual operator failover".to_owned()
        } else {
            reason.trim().to_owned()
        };
        self.fail_over(from_printer_id, normalized_reason, 0, false)
            .await
    }

    /// Faults an RFID printer after dead chips and fails over to an RFID-capable peer.
    ///
    /// Only online printers flagged `rfid_capable` qualify as targets, with a
    /// `StandbyFailover` member preferred. `at_sequence` is the logical label
    /// cursor the target resumes at. When no target qualifies, the source
    /// printer stays online and untouched, so the caller can pause the job.
    ///
    /// # Errors
    /// Returns [`SpoolError::InvalidConfig`] if `from_printer_id` is unknown, or
    /// [`SpoolError::PoolExhausted`] if no other online RFID-capable printer exists.
    pub async fn trigger_rfid_failover(
        &self,
        from_printer_id: &str,
        reason: &str,
        at_sequence: u64,
    ) -> Result<FailoverRecord, SpoolError> {
        self.fail_over(from_printer_id, reason.trim().to_owned(), at_sequence, true)
            .await
    }

    /// Faults `from_printer_id`, picks an online peer and broadcasts the transition.
    async fn fail_over(
        &self,
        from_printer_id: &str,
        reason: String,
        at_sequence: u64,
        rfid_only: bool,
    ) -> Result<FailoverRecord, SpoolError> {
        let started = Instant::now();
        let record = {
            let mut st = self.state.lock().await;
            let from_idx = st
                .printers
                .iter()
                .position(|p| p.config.id == from_printer_id)
                .ok_or_else(|| {
                    SpoolError::InvalidConfig(format!("unknown printer_id '{from_printer_id}'"))
                })?;

            let candidate = |idx: usize, p: &ManagedPrinter| {
                idx != from_idx
                    && matches!(p.health, PrinterHealth::Online)
                    && (!rfid_only || p.config.rfid_capable)
            };
            let target_idx = st
                .printers
                .iter()
                .enumerate()
                .find(|(idx, p)| candidate(*idx, p) && p.config.role == PoolRole::StandbyFailover)
                .or_else(|| {
                    st.printers
                        .iter()
                        .enumerate()
                        .find(|(idx, p)| candidate(*idx, p))
                })
                .map(|(idx, _)| idx)
                .ok_or_else(|| SpoolError::PoolExhausted {
                    pool_id: self.config.pool_id.clone(),
                })?;

            let to_printer_id = st.printers[target_idx].config.id.clone();
            st.printers[from_idx].health = PrinterHealth::Faulted {
                reason: reason.clone(),
            };
            st.printers[from_idx].connection = None;

            let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            FailoverRecord {
                from_printer_id: from_printer_id.to_owned(),
                to_printer_id,
                reason: reason.clone(),
                at_sequence,
                failover_latency_ms: latency_ms,
            }
        };
        let normalized_reason = reason;

        let _ = self.events.send(SpoolEvent::PrinterFaulted {
            printer_id: record.from_printer_id.clone(),
            reason: normalized_reason,
        });
        let _ = self
            .events
            .send(SpoolEvent::FailoverCompleted(record.clone()));
        Ok(record)
    }

    /// Dispatches a burst of labels with bounded send window and `< 1s` HA failover.
    ///
    /// Guarantees zero lost labels and zero duplicates when failing over to a
    /// healthy standby or load-balanced peer.
    ///
    /// # Errors
    /// Returns [`SpoolError::InvalidMeasurement`] on negative label dimensions
    /// or [`SpoolError::PoolExhausted`] if no healthy printer remains.
    #[expect(
        clippy::too_many_lines,
        reason = "bounded-window dispatch loop with SNMP pre-check and ~HS failover"
    )]
    pub async fn dispatch_burst(&self, labels: &[LabelUnit]) -> Result<BurstReport, SpoolError> {
        let burst_start = Instant::now();
        let mut printed_by_printer: BTreeMap<String, usize> = BTreeMap::new();
        let mut failovers = Vec::new();
        let mut wear_alerts = Vec::new();
        let mut rfid_read_backs: BTreeMap<u64, RfidReadBack> = BTreeMap::new();
        let mut cursor = 0usize;
        let mut pending_failover: Option<PendingFailover> = None;

        while cursor < labels.len() {
            let mut st = self.state.lock().await;
            let needs_rfid = labels[cursor].rfid_read_back;
            let Some(printer_idx) = st.select_next_printer(needs_rfid) else {
                return Err(SpoolError::PoolExhausted {
                    pool_id: self.config.pool_id.clone(),
                });
            };

            let target_id = st.printers[printer_idx].config.id.clone();
            let window = slice_window(&labels[cursor..], self.config.window_size);

            if let Some(reason) =
                probe_snmp_fault(&st.printers[printer_idx], self.config.probe_timeout).await
            {
                let fo = begin_failover(
                    &mut st.printers[printer_idx],
                    reason,
                    window[0].sequence,
                    &self.events,
                );
                pending_failover.get_or_insert(fo);
                continue;
            }

            if let Err(err) = st.printers[printer_idx]
                .ensure_connected(self.config.tcp_timeout)
                .await
            {
                let fo = begin_failover(
                    &mut st.printers[printer_idx],
                    err.to_string(),
                    window[0].sequence,
                    &self.events,
                );
                pending_failover.get_or_insert(fo);
                continue;
            }

            if let Some(pending) = pending_failover.take() {
                failovers.push(pending.complete(&self.config.pool_id, &target_id, &self.events));
            }

            let wire = concat_window_payload(window);
            let expected_read_back_lines = window
                .iter()
                .filter(|label| label.rfid_read_back)
                .count()
                .saturating_mul(READ_BACK_LINES_PER_LABEL);
            let probe_result = send_window(
                &mut st.printers[printer_idx],
                &wire,
                expected_read_back_lines,
                self.config.tcp_timeout,
                self.config.probe_timeout,
            )
            .await;
            let probe_result = probe_result.map(|reply| {
                let printed = if reply.status.is_healthy() {
                    window.len()
                } else {
                    window
                        .len()
                        .saturating_sub(unprinted_in_window(&reply.status, window.len()))
                };
                assign_read_backs(
                    &window[..printed],
                    &reply.read_back_lines,
                    &mut rfid_read_backs,
                );
                reply.status
            });

            match probe_result {
                Ok(status) if status.is_healthy() => {
                    record_printed_labels(
                        &mut st.printers[printer_idx],
                        window,
                        &mut printed_by_printer,
                        &mut wear_alerts,
                        &self.events,
                    )?;
                    cursor += window.len();
                }
                Ok(status) => {
                    let reason = status.fault_reason().unwrap_or("hardware_fault").to_owned();
                    let succeeded = window
                        .len()
                        .saturating_sub(unprinted_in_window(&status, window.len()));

                    if succeeded > 0 {
                        record_printed_labels(
                            &mut st.printers[printer_idx],
                            &window[..succeeded],
                            &mut printed_by_printer,
                            &mut wear_alerts,
                            &self.events,
                        )?;
                        cursor += succeeded;
                    }

                    pending_failover = Some(begin_failover(
                        &mut st.printers[printer_idx],
                        reason,
                        labels[cursor].sequence,
                        &self.events,
                    ));
                }
                Err(err) => {
                    pending_failover = Some(begin_failover(
                        &mut st.printers[printer_idx],
                        err.to_string(),
                        labels[cursor].sequence,
                        &self.events,
                    ));
                }
            }
        }

        let _ = self.events.send(SpoolEvent::BurstCompleted {
            pool_id: self.config.pool_id.clone(),
            total_labels: labels.len(),
        });

        Ok(BurstReport {
            pool_id: self.config.pool_id.clone(),
            total_labels: labels.len(),
            printed_by_printer,
            failovers,
            wear_alerts,
            rfid_read_backs,
            elapsed: burst_start.elapsed(),
        })
    }
}

struct PendingFailover {
    from_id: String,
    reason: String,
    at_sequence: u64,
    started_at: Instant,
}

impl PendingFailover {
    fn complete(
        self,
        pool_id: &str,
        to_printer_id: &str,
        events: &broadcast::Sender<SpoolEvent>,
    ) -> FailoverRecord {
        let latency_ms = u64::try_from(self.started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
        let rec = FailoverRecord {
            from_printer_id: self.from_id,
            to_printer_id: to_printer_id.to_owned(),
            reason: self.reason,
            at_sequence: self.at_sequence,
            failover_latency_ms: latency_ms,
        };
        event!(
            name: "spooler.pool.failover",
            Level::WARN,
            pool.id = %pool_id,
            from.printer = %rec.from_printer_id,
            to.printer = %rec.to_printer_id,
            failover.latency_ms = rec.failover_latency_ms,
            "printer failover completed",
        );
        let _ = events.send(SpoolEvent::FailoverCompleted(rec.clone()));
        rec
    }
}

async fn probe_snmp_fault(printer: &ManagedPrinter, timeout: Duration) -> Option<String> {
    let snmp_addr = printer.config.snmp_addr?;
    query_snmp_status(snmp_addr, DEFAULT_SNMP_COMMUNITY, timeout)
        .await
        .ok()?
        .fault_reason()
}

/// Number of labels of a faulted window that the printer did not print (at least one).
fn unprinted_in_window(status: &crate::protocol::HostStatus, window_len: usize) -> usize {
    usize::try_from(status.labels_remaining_in_batch)
        .unwrap_or(window_len)
        .clamp(1, window_len)
}

/// Matches read-back lines, in order, to the printed labels flagged `rfid_read_back`.
///
/// The seam for per-label RFID outcomes: a flagged label left without a
/// read-back stays absent from `read_backs`.
fn assign_read_backs(
    printed: &[LabelUnit],
    lines: &[String],
    read_backs: &mut BTreeMap<u64, RfidReadBack>,
) {
    let tags = RfidReadBack::parse_lines(lines);
    let flagged = printed.iter().filter(|label| label.rfid_read_back);
    for (label, tag) in flagged.zip(tags) {
        read_backs.insert(label.sequence, tag);
    }
}

async fn send_window(
    printer: &mut ManagedPrinter,
    wire: &[u8],
    expected_read_back_lines: usize,
    tcp_timeout: Duration,
    probe_timeout: Duration,
) -> Result<ProbeReply, SpoolError> {
    match printer.connection.as_mut() {
        Some(conn) => {
            conn.send_and_probe(wire, expected_read_back_lines, tcp_timeout, probe_timeout)
                .await
        }
        None => Err(SpoolError::Protocol(
            "missing active TCP connection".to_owned(),
        )),
    }
}

fn slice_window(remaining: &[LabelUnit], window_size: usize) -> &[LabelUnit] {
    let max_window = if remaining[0].format == PayloadFormat::Zpl2 {
        let zpl_run = remaining
            .iter()
            .take(window_size)
            .take_while(|l| l.format == PayloadFormat::Zpl2)
            .count();
        zpl_run.max(1)
    } else {
        1
    };
    &remaining[..max_window]
}

fn concat_window_payload(window: &[LabelUnit]) -> Vec<u8> {
    let total_len: usize = window.iter().map(|item| item.payload.len()).sum();
    let mut wire = Vec::with_capacity(total_len);
    for item in window {
        wire.extend_from_slice(&item.payload);
    }
    wire
}

fn begin_failover(
    printer: &mut ManagedPrinter,
    reason: String,
    at_sequence: u64,
    events: &broadcast::Sender<SpoolEvent>,
) -> PendingFailover {
    let from_id = printer.config.id.clone();
    printer.health = PrinterHealth::Faulted {
        reason: reason.clone(),
    };
    printer.connection = None;
    let _ = events.send(SpoolEvent::PrinterFaulted {
        printer_id: from_id.clone(),
        reason: reason.clone(),
    });
    PendingFailover {
        from_id,
        reason,
        at_sequence,
        started_at: Instant::now(),
    }
}

fn record_printed_labels(
    printer: &mut ManagedPrinter,
    completed_labels: &[LabelUnit],
    printed_by_printer: &mut BTreeMap<String, usize>,
    wear_alerts: &mut Vec<WearAlert>,
    events: &broadcast::Sender<SpoolEvent>,
) -> Result<(), SpoolError> {
    for label in completed_labels {
        if let Some(level) = printer
            .odometer
            .record_label(label.height_um, label.gap_um)?
        {
            let alert = WearAlert {
                printer_id: printer.config.id.clone(),
                level,
                head_odometer_mm: printer.odometer.head_odometer_mm(),
                head_limit_mm: printer.odometer.head_limit_mm(),
            };
            event!(
                name: "spooler.head.wear_alert",
                Level::WARN,
                printer.id = %alert.printer_id,
                head.odometer_mm = alert.head_odometer_mm,
                head.limit_mm = alert.head_limit_mm,
                "thermal printhead crossed preventive wear threshold",
            );
            let _ = events.send(SpoolEvent::WearAlert(alert.clone()));
            wear_alerts.push(alert);
        }
        printer.printed_labels = printer.printed_labels.saturating_add(1);
    }
    *printed_by_printer
        .entry(printer.config.id.clone())
        .or_insert(0) += completed_labels.len();
    Ok(())
}
