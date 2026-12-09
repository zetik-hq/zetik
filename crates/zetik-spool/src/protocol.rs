//! Zebra `~HS` host status protocol codec and fault injection types.

// Rust guideline compliant 2026-12-08

use serde::{Deserialize, Serialize};

use crate::error::SpoolError;

/// ASCII Start-of-Text delimiter used by Zebra `~HS` responses.
const STX: char = '\x02';
/// ASCII End-of-Text delimiter used by Zebra `~HS` responses.
const ETX: char = '\x03';

/// Programmable hardware or transport fault for virtual thermal printers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaultKind {
    /// Thermal transfer ribbon exhausted.
    RibbonOut,
    /// Label stock media exhausted.
    PaperOut,
    /// Thermal printhead latch opened.
    HeadOpen,
    /// Printer manually or automatically paused.
    Paused,
    /// Media path jammed.
    Jammed,
    /// Abrupt TCP socket disconnect.
    Disconnect,
    /// RFID chip present but unresponsive; the label is voided with no read-back.
    DeadChip,
    /// RFID write only partially lands; the read-back EPC differs from the write.
    WeakWrite,
    /// RFID read-back reports a neighbor tag's EPC instead of the written one.
    ReadMismatch,
    /// RFID inlay missing from the label; the label is voided with no read-back.
    NoTag,
    /// RFID tag encoded correctly but its `^HV` read-back never reaches the host.
    ///
    /// The printer still counts the tag as valid in its `~RV` counters, which
    /// lets the host reconcile the lost answer.
    ReadBackLost,
}

impl FaultKind {
    /// Returns a concise uppercase console message for the fault.
    #[must_use]
    pub const fn console_label(self) -> &'static str {
        match self {
            Self::RibbonOut => "RIBBON OUT",
            Self::PaperOut => "PAPER OUT",
            Self::HeadOpen => "HEAD OPEN",
            Self::Paused => "PAUSED",
            Self::Jammed => "MEDIA JAM",
            Self::Disconnect => "OFFLINE",
            Self::DeadChip | Self::WeakWrite | Self::ReadMismatch | Self::NoTag => "RFID VOID",
            Self::ReadBackLost => "RFID READ LOST",
        }
    }

    /// Returns `true` for per-label RFID encoding faults.
    ///
    /// RFID faults void one label at a time and leave the printer healthy:
    /// they never change `~HS` status, SNMP error state, or the console.
    #[must_use]
    pub const fn is_rfid(self) -> bool {
        matches!(
            self,
            Self::DeadChip
                | Self::WeakWrite
                | Self::ReadMismatch
                | Self::NoTag
                | Self::ReadBackLost
        )
    }

    /// Parses a fault kind from CLI or HTTP snake-case text.
    ///
    /// # Errors
    /// Returns [`SpoolError::InvalidConfig`] when `value` is not recognized.
    pub fn parse_str(value: &str) -> Result<Self, SpoolError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "ribbon_out" | "ribbon-out" => Ok(Self::RibbonOut),
            "paper_out" | "paper-out" => Ok(Self::PaperOut),
            "head_open" | "head-open" => Ok(Self::HeadOpen),
            "paused" => Ok(Self::Paused),
            "jammed" | "jam" => Ok(Self::Jammed),
            "disconnect" => Ok(Self::Disconnect),
            "dead_chip" | "dead-chip" => Ok(Self::DeadChip),
            "weak_write" | "weak-write" => Ok(Self::WeakWrite),
            "read_mismatch" | "read-mismatch" => Ok(Self::ReadMismatch),
            "no_tag" | "no-tag" => Ok(Self::NoTag),
            "read_back_lost" | "read-back-lost" => Ok(Self::ReadBackLost),
            other => Err(SpoolError::InvalidConfig(format!(
                "unknown fault kind '{other}'"
            ))),
        }
    }
}

/// Parsed Zebra `~HS` three-line host status response.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Maps 1:1 to Zebra ~HS host-status boolean telemetry flags"
)]
pub struct HostStatus {
    /// True when label stock media is exhausted.
    pub paper_out: bool,
    /// True when the printer is paused.
    pub paused: bool,
    /// Configured label length in printer dots.
    pub label_length_dots: u32,
    /// Number of label formats currently queued in receive buffer.
    pub formats_in_receive_buffer: u32,
    /// True when the receive buffer is full.
    pub buffer_full: bool,
    /// True when the thermal printhead assembly is open.
    pub head_open: bool,
    /// True when thermal transfer ribbon is exhausted.
    pub ribbon_out: bool,
    /// Number of labels remaining unprinted in the active batch.
    pub labels_remaining_in_batch: u32,
}

impl HostStatus {
    /// Creates a healthy ready-to-print status snapshot.
    #[must_use]
    pub const fn ready() -> Self {
        Self {
            paper_out: false,
            paused: false,
            label_length_dots: 600,
            formats_in_receive_buffer: 0,
            buffer_full: false,
            head_open: false,
            ribbon_out: false,
            labels_remaining_in_batch: 0,
        }
    }

    /// Returns `true` when no hardware fault or pause is active.
    #[must_use]
    pub const fn is_healthy(&self) -> bool {
        !self.paper_out && !self.paused && !self.head_open && !self.ribbon_out && !self.buffer_full
    }

    /// Returns the primary human-readable fault reason if unhealthy.
    #[must_use]
    pub const fn fault_reason(&self) -> Option<&'static str> {
        if self.ribbon_out {
            Some("ribbon_out")
        } else if self.paper_out {
            Some("paper_out")
        } else if self.head_open {
            Some("head_open")
        } else if self.paused {
            Some("paused")
        } else if self.buffer_full {
            Some("buffer_full")
        } else {
            None
        }
    }

    /// Formats this status into the standard three-line Zebra `~HS` wire payload.
    #[must_use]
    pub fn to_zpl_hs(&self) -> String {
        let paper_out = u8::from(self.paper_out);
        let paused = u8::from(self.paused);
        let label_dots = self.label_length_dots.min(9999);
        let queued_formats = self.formats_in_receive_buffer.min(999);
        let buffer_full = u8::from(self.buffer_full);
        let head_open = u8::from(self.head_open);
        let ribbon_out = u8::from(self.ribbon_out);
        let remaining = self.labels_remaining_in_batch.min(99_999_999);

        format!(
            "{STX}030,{paper_out},{paused},{label_dots:04},{queued_formats:03},{buffer_full},0,0,000,0,0,0{ETX}\r\n\
             {STX}000,0,{head_open},{ribbon_out},1,2,6,0,{remaining:08},1,000{ETX}\r\n\
             {STX}0000,0{ETX}\r\n"
        )
    }

    /// Parses a standard three-line Zebra `~HS` wire response.
    ///
    /// # Errors
    /// Returns [`SpoolError::Protocol`] if fewer than three STX/ETX frames
    /// are present or required numeric fields cannot be parsed.
    pub fn parse_zpl_hs(raw: &str) -> Result<Self, SpoolError> {
        let frames: Vec<&str> = raw
            .split(STX)
            .filter_map(|part| part.split(ETX).next().filter(|s| !s.trim().is_empty()))
            .collect();

        if frames.len() < 3 {
            return Err(SpoolError::Protocol(format!(
                "expected 3 ~HS frames, found {}",
                frames.len()
            )));
        }

        let f1: Vec<&str> = frames[0].split(',').collect();
        let f2: Vec<&str> = frames[1].split(',').collect();
        if f1.len() < 12 || f2.len() < 11 {
            return Err(SpoolError::Protocol(format!(
                "unexpected ~HS field counts: line1={}, line2={}",
                f1.len(),
                f2.len()
            )));
        }

        Ok(Self {
            paper_out: parse_flag(f1[1], "paper_out")?,
            paused: parse_flag(f1[2], "paused")?,
            label_length_dots: parse_u32(f1[3], "label_length_dots")?,
            formats_in_receive_buffer: parse_u32(f1[4], "formats_in_receive_buffer")?,
            buffer_full: parse_flag(f1[5], "buffer_full")?,
            head_open: parse_flag(f2[2], "head_open")?,
            ribbon_out: parse_flag(f2[3], "ribbon_out")?,
            labels_remaining_in_batch: parse_u32(f2[8], "labels_remaining_in_batch")?,
        })
    }
}

/// Cumulative RFID encoding counters reported by a Zebra printer through `~RV`.
///
/// The printer counts every tag it encoded and verified (`valid`) and every
/// label it voided (`void`) since power-up. The host compares two readings to
/// learn what happened to a label whose `^HV` read-back was lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct RfidCounters {
    /// Number of tags encoded and verified by the printer.
    pub valid: u64,
    /// Number of labels the printer voided after a failed encode.
    pub void: u64,
}

impl RfidCounters {
    /// Formats the counters as one `~RV` STX..ETX reply frame.
    #[must_use]
    pub fn to_zpl_rv(&self) -> String {
        format!("{STX}RV,{:08},{:08}{ETX}\r\n", self.valid, self.void)
    }

    /// Parses a `~RV` reply frame.
    ///
    /// Bytes outside the first STX..ETX frame are ignored.
    ///
    /// # Errors
    /// Returns [`SpoolError::Protocol`] when no `RV` frame is present or a
    /// counter is not a non-negative integer.
    pub fn parse_zpl_rv(raw: &str) -> Result<Self, SpoolError> {
        let frame = raw
            .split(STX)
            .skip(1)
            .find_map(|part| part.split_once(ETX).map(|(frame, _)| frame))
            .ok_or_else(|| SpoolError::Protocol("missing ~RV STX..ETX frame".to_owned()))?;
        let mut fields = frame.split(',');
        if fields.next().map(str::trim) != Some("RV") {
            return Err(SpoolError::Protocol(format!(
                "unexpected ~RV frame '{frame}'"
            )));
        }
        let valid = parse_u64(fields.next().unwrap_or_default(), "rfid valid counter")?;
        let void = parse_u64(fields.next().unwrap_or_default(), "rfid void counter")?;
        Ok(Self { valid, void })
    }
}

fn parse_u64(token: &str, name: &str) -> Result<u64, SpoolError> {
    token
        .trim()
        .parse::<u64>()
        .map_err(|err| SpoolError::Protocol(format!("invalid integer '{token}' for {name}: {err}")))
}

fn parse_flag(token: &str, name: &str) -> Result<bool, SpoolError> {
    match token.trim() {
        "0" => Ok(false),
        "1" => Ok(true),
        other => Err(SpoolError::Protocol(format!(
            "invalid boolean flag '{other}' for {name}"
        ))),
    }
}

fn parse_u32(token: &str, name: &str) -> Result<u32, SpoolError> {
    token
        .trim()
        .parse::<u32>()
        .map_err(|err| SpoolError::Protocol(format!("invalid integer '{token}' for {name}: {err}")))
}
