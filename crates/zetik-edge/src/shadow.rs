//! Shadow campaign, shadow sink, and capture records.
//!
//! A shadow campaign observes the label streams a legacy system sends, without
//! printing them. A shadow sink is a TCP listener that receives those streams; each
//! received stream becomes a capture. A watched folder is the second capture source.
//! Each capture carries an equivalence verdict, and the raw streams of a campaign are
//! purged a configurable delay after it closes.

// Rust guideline compliant 2026-12-09

use std::time::Duration;

use serde::{Deserialize, Serialize, Serializer};
use zetik_migrate::LegacyLanguage;

use crate::auth::encode_hex;
use crate::error::EdgeError;

/// Default size cap of one shadow campaign: 1 GiB of received stream bytes.
pub const DEFAULT_SHADOW_SIZE_CAP_BYTES: u64 = 1024 * 1024 * 1024;

/// Default print resolution of a shadow sink, in dots per inch.
pub const DEFAULT_SHADOW_SINK_DPI: u32 = 203;

/// Default number of inbound sessions one shadow sink serves at once.
pub const DEFAULT_SHADOW_SINK_MAX_SESSIONS: usize = 32;

/// Default silence after which a shadow sink ends a session.
///
/// The value is 5 minutes.
pub const DEFAULT_SHADOW_SINK_IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Default delay between closing a campaign and purging its raw streams.
///
/// The value is 30 days.
pub const DEFAULT_SHADOW_PURGE_DELAY: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// Default interval between two watched folder scans and purge checks.
pub const DEFAULT_SHADOW_MAINTENANCE_INTERVAL: Duration = Duration::from_secs(60);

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

impl From<ShadowLanguage> for LegacyLanguage {
    fn from(language: ShadowLanguage) -> Self {
        match language {
            ShadowLanguage::Zpl => Self::Zpl,
            ShadowLanguage::Tspl => Self::Tspl,
        }
    }
}

impl From<LegacyLanguage> for ShadowLanguage {
    fn from(language: LegacyLanguage) -> Self {
        match language {
            LegacyLanguage::Zpl => Self::Zpl,
            LegacyLanguage::Tspl => Self::Tspl,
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

/// Equivalence verdict of one capture: reference raster against the Zetik rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ShadowVerdict {
    /// Both renderings are complete and every layer passes its rule.
    Equivalent,
    /// Both renderings are complete and at least one layer fails its rule.
    NotEquivalent,
    /// Part of the stream was not understood; it can never be equivalent.
    Incomplete,
}

impl ShadowVerdict {
    /// Returns the canonical database and API string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Equivalent => "EQUIVALENT",
            Self::NotEquivalent => "NOT_EQUIVALENT",
            Self::Incomplete => "INCOMPLETE",
        }
    }

    /// Parses a canonical verdict string from SQLite.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] when the verdict string is unknown.
    pub fn parse(raw: &str) -> Result<Self, EdgeError> {
        match raw {
            "EQUIVALENT" => Ok(Self::Equivalent),
            "NOT_EQUIVALENT" => Ok(Self::NotEquivalent),
            "INCOMPLETE" => Ok(Self::Incomplete),
            other => Err(EdgeError::Storage(format!(
                "unknown shadow verdict `{other}`"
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

/// Input for setting or clearing the watched folder of a shadow campaign.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SetShadowWatchedFolderInput {
    /// Absolute path of the folder to watch; `None` stops watching.
    #[serde(default)]
    pub path: Option<String>,
    /// Print resolution of the dropped files; the campaign keeps its value when `None`.
    #[serde(default)]
    pub dpi: Option<u32>,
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
    /// Absolute path of the folder whose dropped files become captures.
    pub watched_folder: Option<String>,
    /// Print resolution, in dots per inch, of the files dropped in the watched folder.
    ///
    /// [`DEFAULT_SHADOW_SINK_DPI`] until it is set with the folder.
    pub watched_folder_dpi: u32,
    /// UTC RFC 3339 timestamp at which the raw streams were purged.
    pub raw_purged_at: Option<String>,
}

/// Counts of one comparison run over the stored captures of a campaign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShadowComparisonSummary {
    /// Campaign whose captures were compared.
    pub campaign_id: String,
    /// Number of captures whose verdict was written.
    pub compared: u64,
    /// Captures found equivalent.
    pub equivalent: u64,
    /// Captures found not equivalent.
    pub not_equivalent: u64,
    /// Captures that could not be compared in full.
    pub incomplete: u64,
}

/// Result of purging the raw streams of one closed campaign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ShadowPurgeReport {
    /// Campaign whose raw streams were purged.
    pub campaign_id: String,
    /// UTC RFC 3339 timestamp of the purge.
    pub purged_at: String,
    /// Number of stream files deleted; a stream another campaign still holds is kept.
    pub deleted_streams: u64,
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
    /// Equivalence verdict, one of the [`ShadowVerdict`] strings; `None` only for a
    /// capture recorded without a comparison.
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
