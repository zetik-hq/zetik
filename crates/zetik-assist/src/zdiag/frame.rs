//! Flight Recorder frame model, its canonical CBOR form, and its scrubbed copy.

// Rust guideline compliant 2026-12-11

use std::collections::BTreeMap;

use zetik_crypto::cbor::{CborValue, DecodeLimits, decode_canonical, encode_canonical};
use zetik_ir::LabelDocument;

use super::ZdiagError;
use crate::scrub::{PiiScrubber, ScrubError};

/// Printer payload formats kept verbatim by the scrubber (`zetik-spool` `PayloadFormat` names).
const PROTOCOL_VOCABULARY: &[&str] = &["ZPL2", "TSPL2", "SBPL", "DPL", "PDF"];

/// Fault kinds kept verbatim by the scrubber (`zetik-spool` `FaultKind` names).
const FAULT_KIND_VOCABULARY: &[&str] = &[
    "ribbon_out",
    "paper_out",
    "head_open",
    "paused",
    "jammed",
    "disconnect",
    "dead_chip",
    "weak_write",
    "read_mismatch",
    "no_tag",
    "read_back_lost",
];

/// Nesting depth of a frame: frame map, nested map, then leaf values.
const FRAME_MAX_DEPTH: usize = 4;

/// Printer a Flight Recorder frame was sent to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrinterProfile {
    /// Printer identifier; scrubbed on export because operators name printers freely.
    pub printer_id: String,
    /// Network host or IP address; scrubbed on export.
    pub host: Option<String>,
    /// Payload format such as `ZPL2`; kept when it is a known format name.
    pub protocol: String,
    /// Print density in dots per inch; always kept.
    pub dpi: u32,
}

/// Printer status flags decoded from a ZPL `~HS` reply or an SNMP poll.
///
/// Every field is a flag or a counter, so a snapshot cannot carry personal data
/// and is exported unchanged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag mirrors an independent bit of the printer status reply"
)]
pub struct PrinterStatusSnapshot {
    /// The printer reports it is out of media.
    pub paper_out: bool,
    /// The printer is paused.
    pub paused: bool,
    /// The printhead is open.
    pub head_open: bool,
    /// The ribbon is exhausted.
    pub ribbon_out: bool,
    /// The receive buffer is full.
    pub buffer_full: bool,
    /// Labels left in the current batch.
    pub labels_remaining_in_batch: u32,
    /// Formats waiting in the receive buffer.
    pub formats_in_receive_buffer: u32,
}

/// One Flight Recorder transaction: what was printed, where, and what went wrong.
///
/// Frames are stored as captured. Export always goes through
/// [`seal_zdiag`](super::seal_zdiag), which scrubs every frame before encryption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlightRecorderFrame {
    /// Capture instant as an RFC 3339 UTC timestamp.
    pub recorded_at_utc: String,
    /// Print job the frame belongs to, if any.
    pub job_id: Option<String>,
    /// Template IR commit the label was compiled from, if any.
    pub template_commit_id: Option<String>,
    /// Template IR (`LabelDocument` JSON); kept on export as layout geometry and boilerplate.
    pub template_ir_json: Option<String>,
    /// ERP variables JSON; every value is scrubbed on export, keys are kept.
    pub variables_json: Option<String>,
    /// Target printer.
    pub printer: PrinterProfile,
    /// Compiled thermal payload; field data is scrubbed on export, commands are kept.
    pub payload: Vec<u8>,
    /// Printer status at capture time.
    pub status: Option<PrinterStatusSnapshot>,
    /// Fault kind such as `ribbon_out`; kept when it is a known fault name.
    pub fault_kind: Option<String>,
    /// Free-form fault metadata; values are scrubbed on export, keys are kept.
    pub fault_metadata: BTreeMap<String, String>,
}

impl FlightRecorderFrame {
    /// Encodes the frame as canonical CBOR.
    #[must_use]
    pub fn to_cbor_bytes(&self) -> Vec<u8> {
        encode_canonical(&self.to_cbor())
    }

    /// Decodes a frame from its canonical CBOR form.
    ///
    /// # Errors
    ///
    /// Returns [`ZdiagError::Malformed`] when `bytes` is not the canonical CBOR of a frame
    /// or exceeds [`MAX_ZDIAG_PAYLOAD_BYTES`](super::MAX_ZDIAG_PAYLOAD_BYTES).
    pub fn from_cbor_bytes(bytes: &[u8]) -> Result<Self, ZdiagError> {
        let limits = DecodeLimits::new(super::MAX_ZDIAG_PAYLOAD_BYTES, FRAME_MAX_DEPTH);
        let value = decode_canonical(bytes, &limits)
            .map_err(|_| ZdiagError::Malformed("frame is not canonical CBOR"))?;
        Self::from_cbor(&value)
    }

    pub(super) fn to_cbor(&self) -> CborValue {
        let mut map = BTreeMap::new();
        map.insert(
            "recorded_at_utc".to_owned(),
            CborValue::Text(self.recorded_at_utc.clone()),
        );
        insert_text(&mut map, "job_id", self.job_id.as_ref());
        insert_text(
            &mut map,
            "template_commit_id",
            self.template_commit_id.as_ref(),
        );
        insert_text(&mut map, "template_ir_json", self.template_ir_json.as_ref());
        insert_text(&mut map, "variables_json", self.variables_json.as_ref());
        map.insert("printer".to_owned(), printer_to_cbor(&self.printer));
        map.insert("payload".to_owned(), CborValue::Bytes(self.payload.clone()));
        if let Some(status) = &self.status {
            map.insert("status".to_owned(), status_to_cbor(status));
        }
        insert_text(&mut map, "fault_kind", self.fault_kind.as_ref());
        map.insert(
            "fault_metadata".to_owned(),
            CborValue::Map(
                self.fault_metadata
                    .iter()
                    .map(|(key, value)| (key.clone(), CborValue::Text(value.clone())))
                    .collect(),
            ),
        );
        CborValue::Map(map)
    }

    pub(super) fn from_cbor(value: &CborValue) -> Result<Self, ZdiagError> {
        let map = value
            .as_map()
            .ok_or(ZdiagError::Malformed("frame is not a CBOR map"))?;
        let fault_metadata = map
            .get("fault_metadata")
            .and_then(CborValue::as_map)
            .ok_or(ZdiagError::Malformed("frame fault_metadata is missing"))?
            .iter()
            .map(|(key, value)| {
                value
                    .as_text()
                    .map(|text| (key.clone(), text.to_owned()))
                    .ok_or(ZdiagError::Malformed(
                        "frame fault_metadata value is not text",
                    ))
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        Ok(Self {
            recorded_at_utc: required_text(map, "recorded_at_utc")?,
            job_id: optional_text(map, "job_id")?,
            template_commit_id: optional_text(map, "template_commit_id")?,
            template_ir_json: optional_text(map, "template_ir_json")?,
            variables_json: optional_text(map, "variables_json")?,
            printer: printer_from_cbor(
                map.get("printer")
                    .ok_or(ZdiagError::Malformed("frame printer is missing"))?,
            )?,
            payload: map
                .get("payload")
                .and_then(CborValue::as_bytes)
                .ok_or(ZdiagError::Malformed("frame payload is missing"))?
                .to_vec(),
            status: map.get("status").map(status_from_cbor).transpose()?,
            fault_kind: optional_text(map, "fault_kind")?,
            fault_metadata,
        })
    }

    /// Returns the copy of this frame that may leave the site.
    ///
    /// Variables, printer field data, printer identity, host, and fault metadata
    /// values are redacted. Template IR, DPI, status flags, identifiers generated by
    /// Zetik, and known protocol and fault names are kept.
    pub(super) fn scrubbed(&self, scrubber: PiiScrubber) -> Result<Self, ScrubError> {
        let template = self
            .template_ir_json
            .as_deref()
            .and_then(|json| LabelDocument::from_json(json).ok());
        let variables_json = self
            .variables_json
            .as_deref()
            .map(|json| scrubber.scrub_variables_json(json, template.as_ref()))
            .transpose()?;
        let host = self
            .printer
            .host
            .as_deref()
            .map(|host| scrubber.scrub_text(host))
            .transpose()?;
        let fault_kind = self
            .fault_kind
            .as_deref()
            .map(|kind| keep_vocabulary(scrubber, kind, FAULT_KIND_VOCABULARY))
            .transpose()?;
        Ok(Self {
            recorded_at_utc: self.recorded_at_utc.clone(),
            job_id: self.job_id.clone(),
            template_commit_id: self.template_commit_id.clone(),
            template_ir_json: self.template_ir_json.clone(),
            variables_json,
            printer: PrinterProfile {
                printer_id: scrubber.scrub_text(&self.printer.printer_id)?,
                host,
                protocol: keep_vocabulary(scrubber, &self.printer.protocol, PROTOCOL_VOCABULARY)?,
                dpi: self.printer.dpi,
            },
            payload: scrubber.scrub_printer_stream(&self.payload)?,
            status: self.status,
            fault_kind,
            fault_metadata: scrubber.scrub_metadata(&self.fault_metadata)?,
        })
    }
}

/// Keeps `value` when it is one of the fixed `vocabulary` tokens, else class-maps it.
fn keep_vocabulary(
    scrubber: PiiScrubber,
    value: &str,
    vocabulary: &[&str],
) -> Result<String, ScrubError> {
    if vocabulary.contains(&value) {
        Ok(value.to_owned())
    } else {
        scrubber.scrub_text(value)
    }
}

fn insert_text(map: &mut BTreeMap<String, CborValue>, key: &str, value: Option<&String>) {
    if let Some(value) = value {
        map.insert(key.to_owned(), CborValue::Text(value.clone()));
    }
}

fn required_text(
    map: &BTreeMap<String, CborValue>,
    key: &'static str,
) -> Result<String, ZdiagError> {
    map.get(key)
        .and_then(CborValue::as_text)
        .map(str::to_owned)
        .ok_or(ZdiagError::Malformed("frame text field is missing"))
}

fn optional_text(
    map: &BTreeMap<String, CborValue>,
    key: &'static str,
) -> Result<Option<String>, ZdiagError> {
    map.get(key)
        .map(|value| {
            value
                .as_text()
                .map(str::to_owned)
                .ok_or(ZdiagError::Malformed("frame text field is not text"))
        })
        .transpose()
}

fn required_u32(map: &BTreeMap<String, CborValue>, key: &'static str) -> Result<u32, ZdiagError> {
    map.get(key)
        .and_then(CborValue::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .ok_or(ZdiagError::Malformed(
            "frame counter is missing or out of range",
        ))
}

fn required_bool(map: &BTreeMap<String, CborValue>, key: &'static str) -> Result<bool, ZdiagError> {
    map.get(key)
        .and_then(CborValue::as_bool)
        .ok_or(ZdiagError::Malformed("frame status flag is missing"))
}

fn printer_to_cbor(printer: &PrinterProfile) -> CborValue {
    let mut map = BTreeMap::new();
    map.insert(
        "printer_id".to_owned(),
        CborValue::Text(printer.printer_id.clone()),
    );
    insert_text(&mut map, "host", printer.host.as_ref());
    map.insert(
        "protocol".to_owned(),
        CborValue::Text(printer.protocol.clone()),
    );
    map.insert(
        "dpi".to_owned(),
        CborValue::Unsigned(u64::from(printer.dpi)),
    );
    CborValue::Map(map)
}

fn printer_from_cbor(value: &CborValue) -> Result<PrinterProfile, ZdiagError> {
    let map = value
        .as_map()
        .ok_or(ZdiagError::Malformed("frame printer is not a CBOR map"))?;
    Ok(PrinterProfile {
        printer_id: required_text(map, "printer_id")?,
        host: optional_text(map, "host")?,
        protocol: required_text(map, "protocol")?,
        dpi: required_u32(map, "dpi")?,
    })
}

fn status_to_cbor(status: &PrinterStatusSnapshot) -> CborValue {
    let mut map = BTreeMap::new();
    map.insert("paper_out".to_owned(), CborValue::Bool(status.paper_out));
    map.insert("paused".to_owned(), CborValue::Bool(status.paused));
    map.insert("head_open".to_owned(), CborValue::Bool(status.head_open));
    map.insert("ribbon_out".to_owned(), CborValue::Bool(status.ribbon_out));
    map.insert(
        "buffer_full".to_owned(),
        CborValue::Bool(status.buffer_full),
    );
    map.insert(
        "labels_remaining_in_batch".to_owned(),
        CborValue::Unsigned(u64::from(status.labels_remaining_in_batch)),
    );
    map.insert(
        "formats_in_receive_buffer".to_owned(),
        CborValue::Unsigned(u64::from(status.formats_in_receive_buffer)),
    );
    CborValue::Map(map)
}

fn status_from_cbor(value: &CborValue) -> Result<PrinterStatusSnapshot, ZdiagError> {
    let map = value
        .as_map()
        .ok_or(ZdiagError::Malformed("frame status is not a CBOR map"))?;
    Ok(PrinterStatusSnapshot {
        paper_out: required_bool(map, "paper_out")?,
        paused: required_bool(map, "paused")?,
        head_open: required_bool(map, "head_open")?,
        ribbon_out: required_bool(map, "ribbon_out")?,
        buffer_full: required_bool(map, "buffer_full")?,
        labels_remaining_in_batch: required_u32(map, "labels_remaining_in_batch")?,
        formats_in_receive_buffer: required_u32(map, "formats_in_receive_buffer")?,
    })
}
