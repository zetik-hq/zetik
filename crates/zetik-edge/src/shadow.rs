//! Shadow campaign, shadow sink, and capture records.
//!
//! A shadow campaign observes the label streams a legacy system sends, without
//! printing them. A shadow sink is a TCP listener that receives those streams; each
//! received stream becomes a capture.

// Rust guideline compliant 2026-12-09

use serde::{Deserialize, Serialize, Serializer};

use crate::auth::encode_hex;
use crate::error::EdgeError;

/// Default size cap of one shadow campaign: 1 GiB of received stream bytes.
pub const DEFAULT_SHADOW_SIZE_CAP_BYTES: u64 = 1024 * 1024 * 1024;

/// Default print resolution of a shadow sink, in dots per inch.
pub const DEFAULT_SHADOW_SINK_DPI: u32 = 203;

/// Lifecycle state of a shadow campaign.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ShadowCampaignStatus {
    /// The campaign's sinks listen and captures are accepted.
    Open,
    /// The campaign's sinks are stopped and captures are refused.
    Closed,
}

impl ShadowCampaignStatus {
    /// Returns the canonical database and API string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::Closed => "CLOSED",
        }
    }

    /// Parses a canonical status string from SQLite.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] when the status string is unknown.
    pub fn parse(raw: &str) -> Result<Self, EdgeError> {
        match raw {
            "OPEN" => Ok(Self::Open),
            "CLOSED" => Ok(Self::Closed),
            other => Err(EdgeError::Storage(format!(
                "unknown shadow campaign status `{other}`"
            ))),
        }
    }
}

/// Printer language a shadow sink expects to receive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ShadowLanguage {
    /// Zebra Programming Language II.
    Zpl,
    /// TSC Printer Language.
    Tspl,
}

impl ShadowLanguage {
    /// Returns the canonical database and API string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zpl => "ZPL",
            Self::Tspl => "TSPL",
        }
    }

    /// Parses a canonical language string from SQLite.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] when the language string is unknown.
    pub fn parse(raw: &str) -> Result<Self, EdgeError> {
        match raw {
            "ZPL" => Ok(Self::Zpl),
            "TSPL" => Ok(Self::Tspl),
            other => Err(EdgeError::Storage(format!(
                "unknown shadow language `{other}`"
            ))),
        }
    }
}

/// What a shadow sink writes back to the sender.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ShadowReplyMode {
    /// Answers each `~HS` with a fixed ready host status and writes nothing else.
    #[default]
    ReadyStatus,
    /// Never writes a byte.
    NeverReply,
}

impl ShadowReplyMode {
    /// Returns the canonical database and API string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadyStatus => "READY_STATUS",
            Self::NeverReply => "NEVER_REPLY",
        }
    }

    /// Parses a canonical reply mode string from SQLite.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] when the reply mode string is unknown.
    pub fn parse(raw: &str) -> Result<Self, EdgeError> {
        match raw {
            "READY_STATUS" => Ok(Self::ReadyStatus),
            "NEVER_REPLY" => Ok(Self::NeverReply),
            other => Err(EdgeError::Storage(format!(
                "unknown shadow reply mode `{other}`"
            ))),
        }
    }
}

/// Input for opening a shadow campaign.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CreateShadowCampaignInput {
    /// Operator-facing campaign name.
    pub name: String,
    /// Site the campaign observes.
    pub site_id: String,
    /// Size cap in received bytes; [`DEFAULT_SHADOW_SIZE_CAP_BYTES`] when `None`.
    #[serde(default)]
    pub size_cap_bytes: Option<u64>,
}

/// Persisted shadow campaign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShadowCampaignRecord {
    /// Campaign identifier.
    pub id: String,
    /// Operator-facing campaign name.
    pub name: String,
    /// Site the campaign observes.
    pub site_id: String,
    /// Lifecycle state.
    pub status: ShadowCampaignStatus,
    /// Size cap in received bytes.
    pub size_cap_bytes: u64,
    /// Sum of the sizes of all captures recorded so far.
    pub captured_bytes: u64,
    /// UTC RFC 3339 timestamp at which the campaign opened.
    pub opened_at: String,
    /// UTC RFC 3339 timestamp at which the campaign closed.
    pub closed_at: Option<String>,
    /// UTC RFC 3339 timestamp at which the size cap stopped capture.
    pub capture_stopped_at: Option<String>,
}

/// Input for declaring a shadow sink on an open campaign.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CreateShadowSinkInput {
    /// Operator-facing sink name.
    pub name: String,
    /// TCP port the sink listens on.
    pub tcp_port: u16,
    /// Print resolution; [`DEFAULT_SHADOW_SINK_DPI`] when `None`.
    #[serde(default)]
    pub dpi: Option<u32>,
    /// Printer language the sink expects.
    pub language: ShadowLanguage,
    /// What the sink writes back to the sender.
    #[serde(default)]
    pub reply_mode: ShadowReplyMode,
}

/// Persisted shadow sink declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShadowSinkRecord {
    /// Sink identifier.
    pub id: String,
    /// Campaign the sink belongs to.
    pub campaign_id: String,
    /// Operator-facing sink name.
    pub name: String,
    /// TCP port the sink listens on.
    pub tcp_port: u16,
    /// Print resolution in dots per inch.
    pub dpi: u32,
    /// Printer language the sink expects.
    pub language: ShadowLanguage,
    /// What the sink writes back to the sender.
    pub reply_mode: ShadowReplyMode,
    /// UTC RFC 3339 timestamp at which the sink was declared.
    pub created_at: String,
}

/// One stream to record as a capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewShadowCapture {
    /// Campaign the stream belongs to.
    pub campaign_id: String,
    /// Sink that received the stream, or `None` for another source.
    pub sink_id: Option<String>,
    /// Printer language of the stream.
    pub language: ShadowLanguage,
    /// Raw stream bytes exactly as received.
    pub stream: Vec<u8>,
    /// Bytes written back to the sender for this stream; empty when none.
    pub reply: Vec<u8>,
}

/// Persisted capture metadata; the raw stream is a file named by `sha256`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShadowCaptureRecord {
    /// Capture identifier.
    pub id: String,
    /// Campaign the capture belongs to.
    pub campaign_id: String,
    /// Sink that received the stream, or `None` for another source.
    pub sink_id: Option<String>,
    /// UTC RFC 3339 timestamp at which the stream was recorded.
    pub captured_at: String,
    /// Lowercase hexadecimal `SHA-256` of the raw stream, also its file name.
    pub sha256: String,
    /// Size of the raw stream in bytes.
    pub size_bytes: u64,
    /// Printer language of the stream.
    pub language: ShadowLanguage,
    /// Bytes written back to the sender for this stream; empty when none.
    #[serde(rename = "reply_hex", serialize_with = "serialize_hex")]
    pub reply: Vec<u8>,
    /// Equivalence verdict; `None` until a comparison fills it.
    pub verdict: Option<String>,
}

/// Result of recording one stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShadowCaptureOutcome {
    /// The stream was stored and its capture row written.
    Stored(ShadowCaptureRecord),
    /// The size cap was reached; the stream was discarded.
    Stopped {
        /// Campaign state after the refusal.
        campaign: ShadowCampaignRecord,
        /// `true` only for the stream that first reached the cap.
        newly_stopped: bool,
    },
}

fn serialize_hex<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&encode_hex(bytes))
}
