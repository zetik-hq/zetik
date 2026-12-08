//! Error types for the thermal printer spooler and simulator.

// Rust guideline compliant 2026-12-08

use thiserror::Error;

/// Errors returned by spooler, transport, protocol, and simulator operations.
#[derive(Debug, Error)]
pub enum SpoolError {
    /// Configuration parameter failed validation.
    #[error("invalid spooler configuration: {0}")]
    InvalidConfig(String),

    /// Label dimensions or odometer parameters are invalid or overflowed.
    #[error("invalid odometer measurement: {0}")]
    InvalidMeasurement(String),

    /// Underlying socket or I/O operation failed.
    #[error("I/O failure: {0}")]
    Io(#[from] std::io::Error),

    /// Network connect, write, or status probe exceeded its timeout.
    #[error("printer operation timed out after {timeout_ms} ms")]
    Timeout {
        /// Timeout threshold in milliseconds.
        timeout_ms: u64,
    },

    /// Zebra `~HS` or SNMP response could not be parsed.
    #[error("malformed printer protocol response: {0}")]
    Protocol(String),

    /// Printer reported an active hardware fault.
    #[error("printer '{printer_id}' faulted: {reason}")]
    PrinterFault {
        /// Identifier of the faulted printer.
        printer_id: String,
        /// Human-readable fault reason.
        reason: String,
    },

    /// Configured transport is not supported by the built-in driver.
    #[error("transport '{transport}' is not supported by the built-in driver")]
    TransportUnsupported {
        /// Name of the unsupported transport.
        transport: String,
    },

    /// No healthy printer remained in the pool to complete the job.
    #[error("all printers in pool '{pool_id}' are unavailable")]
    PoolExhausted {
        /// Identifier of the exhausted printer pool.
        pool_id: String,
    },
}
