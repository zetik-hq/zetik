//! Non-fatal diagnostics reported alongside a compiled printer stream.

// Rust guideline compliant 2026-10-09

use std::fmt;

use crate::config::BackendTarget;

/// Non-fatal diagnostic raised while compiling a printer stream.
///
/// A warning means the stream was produced, but part of the job was not
/// honored. Callers should surface it to the person who requested the job.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum BackendWarning {
    /// The RFID encode job was dropped because the target has no RFID encoder.
    RfidIgnored {
        /// Target that ignored the RFID job.
        target: BackendTarget,
    },
}

impl fmt::Display for BackendWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RfidIgnored { target } => write!(
                f,
                "backend target '{target:?}' has no RFID encoder; the RFID encode job was ignored"
            ),
        }
    }
}

/// Printer stream produced by [`compile_with_warnings`](crate::compile_with_warnings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledStream {
    /// Native printer command stream or PDF document bytes.
    pub bytes: Vec<u8>,
    /// Parts of the job the target did not honor, in detection order.
    pub warnings: Vec<BackendWarning>,
}
