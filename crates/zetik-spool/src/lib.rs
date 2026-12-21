//! High-availability Tokio thermal printer spooler, failover pools, and virtual simulator.

// Rust guideline compliant 2026-12-08

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

mod error;
mod odometer;
mod protocol;
mod sim_rfid;
mod simulator;
mod snmp;
mod spooler;
mod transport;

#[doc(inline)]
pub use error::SpoolError;
#[doc(inline)]
pub use odometer::{
    DEFAULT_AMBER_THRESHOLD_PCT, DEFAULT_RED_THRESHOLD_PCT, HeadOdometer, WearAlertLevel,
    WearThresholds,
};
#[doc(inline)]
pub use protocol::{FaultKind, HostStatus, RfidCounters};
#[doc(inline)]
pub use sim_rfid::{SimulatedTag, VoidedLabel};
#[doc(inline)]
pub use simulator::{
    DEFAULT_SNMP_BIND, DEFAULT_TCP_BIND, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle,
};
#[doc(inline)]
pub use snmp::{
    OID_HR_PRINTER_ERROR_STATE, OID_HR_PRINTER_STATUS, OID_PRT_CONSOLE_DISPLAY,
    OID_PRT_MARKER_LIFE_COUNT, OID_SYS_DESCR, SnmpStatus, SnmpValue, query_snmp_oid,
    query_snmp_status,
};
#[doc(inline)]
pub use spooler::{
    BurstReport, DEFAULT_HEAD_LIMIT_MM, DEFAULT_TCP_TIMEOUT, DEFAULT_WINDOW_SIZE, FailoverRecord,
    LabelUnit, MAX_WINDOW_SIZE, PoolRole, PrinterConfig, PrinterHealth, PrinterPoolSpooler,
    PrinterSnapshot, RfidDrainReport, RfidHeadOutcome, RfidPipelineSession, RfidReadBack,
    SpoolEvent, SpoolEventSubscription, SpoolSubscriptionError, SpoolerConfig, WearAlert,
};
#[doc(inline)]
pub use transport::{PayloadFormat, TransportKind};
