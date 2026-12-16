//! Error type shared by every Zetik OS appliance operation.

// Rust guideline compliant 2026-12-12

use std::io;
use std::net::SocketAddr;

use crate::bundle::BundleRejection;
use crate::slot::SlotId;

/// Failure raised by an appliance host, path guard, or edge client.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OsError {
    /// An underlying filesystem or socket operation failed.
    #[error("I/O failure while {context}: {source}")]
    Io {
        /// What the appliance was doing when the failure happened.
        context: String,
        /// The original I/O error.
        #[source]
        source: io::Error,
    },
    /// A relative path left its confinement root (absolute, `..`, or empty).
    #[error("path `{path}` escapes its confinement root")]
    PathEscape {
        /// The offending relative path, lossily rendered.
        path: String,
    },
    /// A path component under a confinement root is a symbolic link.
    #[error("refusing to follow symbolic link at `{path}`")]
    SymlinkRefused {
        /// The symlinked path, lossily rendered.
        path: String,
    },
    /// A file name failed the allowlist for its store.
    #[error("invalid file name `{name}`: {reason}")]
    InvalidName {
        /// The rejected name.
        name: String,
        /// Why the name was rejected.
        reason: &'static str,
    },
    /// A write targeted the A/B Root Slot the appliance is running from.
    #[error("refusing to write to the active A/B Root Slot {slot}")]
    ActiveSlotWrite {
        /// The active slot.
        slot: SlotId,
    },
    /// A slot stream grew past the partition capacity.
    #[error("A/B Root Slot {slot} capacity of {capacity} bytes exceeded")]
    SlotCapacityExceeded {
        /// The slot being written.
        slot: SlotId,
        /// The partition capacity in bytes.
        capacity: u64,
    },
    /// A bounded input grew past its named byte cap.
    #[error("{what} exceeds the {limit}-byte cap")]
    InputTooLarge {
        /// The kind of input that was too large.
        what: &'static str,
        /// The cap in bytes.
        limit: u64,
    },
    /// A value failed validation before it reached the host.
    #[error("invalid {what}: {reason}")]
    InvalidValue {
        /// The kind of value that was rejected.
        what: &'static str,
        /// Why the value was rejected.
        reason: String,
    },
    /// A boot entry file on the ESP could not be parsed.
    #[error("malformed boot entry `{name}`: {reason}")]
    MalformedBootEntry {
        /// The boot entry file name.
        name: String,
        /// Why the entry was rejected.
        reason: String,
    },
    /// The ESP holds no boot entry for the requested slot.
    #[error("no boot entry exists for A/B Root Slot {slot}")]
    MissingBootEntry {
        /// The slot without an entry.
        slot: SlotId,
    },
    /// Every boot entry on the ESP is out of tries.
    #[error("no bootable entry is left on the ESP")]
    NoBootableEntry,
    /// The edge endpoint is not a loopback socket address.
    #[error("edge endpoint {addr} is not a loopback address")]
    NonLoopbackEndpoint {
        /// The rejected address.
        addr: SocketAddr,
    },
    /// The loopback edge server answered with an unreadable HTTP response.
    #[error("edge HTTP exchange failed: {reason}")]
    EdgeProtocol {
        /// Why the response was rejected.
        reason: String,
    },
    /// A `.zos` OS Update Bundle failed verification and was not applied.
    #[error(".zos bundle rejected: {reason}")]
    BundleRejected {
        /// Why the bundle was refused.
        reason: BundleRejection,
    },
}

impl OsError {
    /// Converts an [`io::Error`] into an [`OsError`], unwrapping a nested one.
    ///
    /// Slot writers report [`OsError::SlotCapacityExceeded`] through the
    /// `io::Write` interface by wrapping it in an `io::Error`; this recovers
    /// the original variant and wraps any other error as [`OsError::Io`].
    #[must_use]
    pub fn from_io(context: impl Into<String>, err: io::Error) -> Self {
        if err
            .get_ref()
            .is_some_and(<dyn std::error::Error + Send + Sync>::is::<Self>)
        {
            let kind = err.kind();
            if let Some(inner) = err.into_inner() {
                return match inner.downcast::<Self>() {
                    Ok(os) => *os,
                    Err(other) => Self::Io {
                        context: context.into(),
                        source: io::Error::new(kind, other),
                    },
                };
            }
            return Self::Io {
                context: context.into(),
                source: io::Error::from(kind),
            };
        }
        Self::Io {
            context: context.into(),
            source: err,
        }
    }
}

/// Builds a closure mapping an [`io::Error`] to [`OsError::Io`] with context.
pub(crate) fn io_context(context: impl Into<String>) -> impl FnOnce(io::Error) -> OsError {
    let context = context.into();
    move |source| OsError::Io { context, source }
}
