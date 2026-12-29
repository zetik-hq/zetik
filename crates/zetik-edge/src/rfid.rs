//! RFID encoding and read-after-write verification for edge print jobs.
//!
//! A template whose `rfid.scheme` is `sscc_96` gets one fresh SSCC per label.
//! The edge injects the SSCC into the template variables, compiles a ZPL `^RFW`
//! write plus `^HV` read-back for its EPC, and checks every tag the printer read
//! back before the job is sealed in the ledger.
//!
//! `sgtin_96` and `raw_hex` templates take their EPC from the print variables
//! through [`zetik_render::resolve_rfid_epc`], the resolver the Studio preview
//! also uses. They allocate no serial.

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zetik_backends::{PrintJobConfig, RfidEncodeJob};
use zetik_gs1::{DecodedEpc, Epc96, Sscc96, decode_epc96};
use zetik_ir::{LabelDocument, RfidConfig, RfidScheme};
use zetik_render::resolve_rfid_epc;
use zetik_spool::{LabelUnit, PayloadFormat, RfidReadBack};

use crate::cbor::CborValue;
use crate::error::EdgeError;
use crate::models::PrinterRfidCalibration;
use crate::print_pipeline::ensure_copies_fit;
use crate::render_pipeline::{backend_target, build_eval_context, compile_label_stream};
use crate::rfid_lock::RfidLockSecret;
use crate::sscc::SsccAllocateRequest;
use crate::store::EdgeStore;

/// Summary of a paused RFID print job awaiting authorized operator resume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PausedRfidJobSummary {
    /// Print job identifier.
    pub job_id: String,
    /// Target printer pool identifier.
    pub pool_id: String,
    /// Printer whose dead chips triggered the pause, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub printer_id: Option<String>,
    /// Zero-based logical label sequence where the job paused.
    pub paused_sequence: u64,
    /// Total logical labels requested in the job.
    pub total_labels: u64,
    /// Logical labels already verified before the pause.
    pub confirmed_count: u64,
    /// Logical labels remaining to print on resume.
    pub remaining_labels: u64,
    /// Total voided physical labels accumulated so far.
    pub void_count: u32,
    /// Consecutive voided tags that triggered the pause.
    pub consecutive_voids: u32,
    /// Next SSCC to issue at the paused cursor, for `sscc_96` jobs only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_sscc: Option<String>,
    /// Human-readable reason the job paused.
    pub pause_reason: String,
    /// UTC RFC 3339 timestamp when the job first paused.
    pub paused_at: String,
    /// UTC RFC 3339 timestamp of the latest pause state update.
    pub updated_at: String,
}

/// One verified RFID tag encoded for a label and sealed in the print event.
///
/// Serialized in the `rfid` block of `job_completed` events and mirrored in the
/// `PRINT_COMPLETED` ledger payload.
///
/// # Examples
///
/// ```
/// use zetik_edge::RfidTagRecord;
///
/// let json = r#"{"sequence":0,"sscc":"006141410000000012","epc":"3154257BF400000001000000","attempts":1}"#;
/// let tag: RfidTagRecord = serde_json::from_str(json).expect("valid record");
/// assert_eq!(tag.tid_hex, None);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RfidTagRecord {
    /// Zero-based label sequence within the print job.
    pub sequence: u64,
    /// 18-digit SSCC carried by the label and its tag, for `sscc_96` only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sscc: Option<String>,
    /// EPC bank contents as uppercase hexadecimal digits.
    #[serde(rename = "epc")]
    pub epc_hex: String,
    /// Factory TID of the chip as uppercase hex, when the printer read it back.
    #[serde(rename = "tid", default, skip_serializing_if = "Option::is_none")]
    pub tid_hex: Option<String>,
    /// Write attempts the label consumed, `1` when the first tag verified.
    pub attempts: u32,
    /// Set when the tag was confirmed without a read-back, from `~RV` counters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_back: Option<RfidReadBackStatus>,
}

/// Read-back state of a tag confirmed by other means than its own read-back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RfidReadBackStatus {
    /// The printer lost the read-back but its `~RV` counters show a valid tag.
    Missing,
}

impl RfidReadBackStatus {
    /// Wire name used in events and ledger payloads.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "missing",
        }
    }
}

impl RfidTagRecord {
    /// Converts this record into the CBOR map stored in the ledger payload.
    pub(crate) fn to_cbor(&self) -> CborValue {
        let mut map = BTreeMap::new();
        map.insert("sequence".to_owned(), CborValue::Unsigned(self.sequence));
        if let Some(sscc) = &self.sscc {
            map.insert("sscc".to_owned(), CborValue::Text(sscc.clone()));
        }
        map.insert("epc".to_owned(), CborValue::Text(self.epc_hex.clone()));
        if let Some(tid) = &self.tid_hex {
            map.insert("tid".to_owned(), CborValue::Text(tid.clone()));
        }
        map.insert(
            "attempts".to_owned(),
            CborValue::Unsigned(u64::from(self.attempts)),
        );
        if let Some(read_back) = self.read_back {
            map.insert(
                "read_back".to_owned(),
                CborValue::Text(read_back.as_str().to_owned()),
            );
        }
        CborValue::Map(map)
    }
}

/// Labels of a print job, either already compiled or waiting for RFID serials.
#[derive(Debug)]
pub(crate) enum JobLabels {
    /// Labels compiled before the job was reserved.
    Ready(Vec<LabelUnit>),
    /// RFID labels compiled once the job is reserved, so replays burn no serial.
    Rfid(Box<RfidPrintJob>),
}

impl From<Vec<LabelUnit>> for JobLabels {
    fn from(labels: Vec<LabelUnit>) -> Self {
        Self::Ready(labels)
    }
}

/// RFID print job: SSCC-96 labels need one fresh SSCC each, other schemes
/// carry the EPC resolved from their variables.
#[derive(Debug)]
pub(crate) struct RfidPrintJob {
    doc: LabelDocument,
    config: RfidConfig,
    source: EpcSource,
    items: Vec<serde_json::Value>,
    format: PayloadFormat,
    dpi: u32,
    /// Edge secret deriving each tag's access password, set for `lock_epc` only.
    lock_secret: Option<RfidLockSecret>,
}

impl RfidPrintJob {
    /// Payload format the RFID labels compile to.
    pub(crate) const fn format(&self) -> PayloadFormat {
        self.format
    }

    /// Target print-head DPI the RFID labels compile to.
    pub(crate) const fn dpi(&self) -> u32 {
        self.dpi
    }

    /// Per-label variable maps for the job.
    pub(crate) fn items(&self) -> &[serde_json::Value] {
        &self.items
    }
}

/// Serials reserved for an RFID job, one per logical label.
#[derive(Debug)]
pub(crate) struct SerialReservation {
    /// One SSCC per logical label for `sscc_96`, `None` for other schemes.
    pub(crate) serials: Vec<Option<String>>,
    /// Lease the SSCCs came from and the serial number of the first one at `lease_base_index`.
    lease: Option<(String, i64)>,
    /// Logical label index where `lease` begins (`0` for fresh jobs, `confirmed_count` after resume).
    lease_base_index: usize,
}

impl SerialReservation {
    /// Reconstructs a serial reservation from persisted continuation state.
    pub(crate) const fn from_parts(
        serials: Vec<Option<String>>,
        lease: Option<(String, i64)>,
    ) -> Self {
        Self {
            serials,
            lease,
            lease_base_index: 0,
        }
    }

    /// Reconstructs a serial reservation for a resumed job with a newly allocated tail.
    pub(crate) const fn from_resumed_parts(
        serials: Vec<Option<String>>,
        lease: Option<(String, i64)>,
        lease_base_index: usize,
    ) -> Self {
        Self {
            serials,
            lease,
            lease_base_index,
        }
    }

    /// Lease identifier and first serial number, when allocated from an SSCC lease.
    pub(crate) fn lease(&self) -> Option<(String, i64)> {
        self.lease.clone()
    }

    /// Returns the serials after the first `used` ones to their lease.
    ///
    /// The tail goes back only when no other job allocated from the lease
    /// since, so the next job starts at the first serial no tag carries.
    /// Returns whether the tail was released.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] when the lease update fails.
    pub(crate) fn release_unused(&self, store: &EdgeStore, used: usize) -> Result<bool, EdgeError> {
        let Some((lease_id, first_serial)) = &self.lease else {
            return Ok(false);
        };
        let count = |n: usize| {
            i64::try_from(n).map_err(|_| EdgeError::BadRequest("RFID job too large".to_owned()))
        };
        let lease_len = self.serials.len().saturating_sub(self.lease_base_index);
        let used_in_lease = used
            .min(self.serials.len())
            .saturating_sub(self.lease_base_index);
        let reserved_end = first_serial + count(lease_len)?;
        let first_unused = first_serial + count(used_in_lease)?;
        store.release_sscc_tail(lease_id, first_unused, reserved_end)
    }
}

/// Where the per-label EPCs of an RFID job come from.
#[derive(Debug)]
enum EpcSource {
    /// SSCC-96: allocate SSCCs under this company prefix once the job is reserved.
    Sscc { company_prefix: String },
    /// SGTIN-96 or raw hex: one EPC per item, resolved when the job was planned.
    Resolved(Vec<String>),
}

/// What the edge expects to read back from one encoded label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RfidLabelPlan {
    sequence: u64,
    scheme: RfidScheme,
    sscc: Option<String>,
    epc_hex: String,
}

/// Verification result for one encoded label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RfidTagOutcome {
    /// The tag read back the intended EPC bit for bit.
    Verified(RfidTagRecord),
    /// The tag is missing or holds another EPC; dead-chip handling voids it.
    Unverified {
        /// Zero-based label sequence within the print job.
        sequence: u64,
        /// EPC the edge asked the printer to write.
        intended_epc_hex: String,
        /// EPC the printer read back, when it returned one.
        read_back_epc_hex: Option<String>,
    },
}

/// What a print request hands to [`RfidPrintJob::plan`].
#[derive(Debug)]
pub(crate) struct RfidPlanRequest<'a> {
    /// Compiled template document, when the request names one.
    pub(crate) doc: Option<&'a LabelDocument>,
    /// Whether any label carries a raw printer payload instead of a template.
    pub(crate) has_raw_payload: bool,
    /// Printer language the job compiles to.
    pub(crate) format: PayloadFormat,
    /// Print head resolution of the target pool.
    pub(crate) dpi: u32,
    /// Per-label variables, one entry per label.
    pub(crate) items: Vec<serde_json::Value>,
    /// Edge key that derives the access password of `lock_epc` templates.
    pub(crate) lock_secret: Option<&'a RfidLockSecret>,
}

impl RfidPrintJob {
    /// Returns an RFID job when `doc` asks for EPC encoding on a thermal target.
    ///
    /// Raw payloads and PDF keep the plain print path: PDF has no RFID encoder.
    /// TSPL2, SBPL and DPL write the EPC with the printer's native retry and
    /// VOID, but cannot report a per-tag result. SGTIN-96 and
    /// raw hex EPCs are resolved here, so an invalid serial fails the request
    /// before any label is reserved or printed.
    ///
    /// `lock_secret` derives the per-tag access password of `lock_epc`
    /// templates; other templates ignore it.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when the SSCC-96 template has no
    /// `gs1_company_prefix`, `verify_after_write` or `lock_epc` targets a format
    /// other than ZPL2, or an item's EPC cannot be resolved. The message
    /// starts with `rfid <code>`, the [`zetik_render::RfidEpcError::code`].
    /// Returns [`EdgeError::Conflict`] when the template sets `lock_epc` but the
    /// edge has no RFID lock secret.
    pub(crate) fn plan(request: RfidPlanRequest<'_>) -> Result<Option<Self>, EdgeError> {
        let RfidPlanRequest {
            doc,
            has_raw_payload,
            format,
            dpi,
            items,
            lock_secret,
        } = request;
        let Some(doc) = doc else {
            return Ok(None);
        };
        let Some(config) = doc.rfid.as_ref() else {
            return Ok(None);
        };
        let target = backend_target(format);
        if has_raw_payload || !target.encodes_rfid() {
            return Ok(None);
        }
        if config.verify_after_write && !target.supports_rfid_read_back() {
            return Err(EdgeError::BadRequest(format!(
                "rfid.verify_after_write is only supported on ZPL2, not {format:?}"
            )));
        }
        if config.lock_epc && !target.supports_rfid_lock() {
            return Err(EdgeError::BadRequest(format!(
                "rfid.lock_epc is only supported on ZPL2, not {format:?}"
            )));
        }
        let source = match config.scheme {
            RfidScheme::Sscc96 => EpcSource::Sscc {
                company_prefix: config.gs1_company_prefix.clone().ok_or_else(|| {
                    EdgeError::BadRequest(
                        "rfid.gs1_company_prefix is required for sscc_96".to_owned(),
                    )
                })?,
            },
            RfidScheme::Sgtin96 | RfidScheme::RawHex => EpcSource::Resolved(
                items
                    .iter()
                    .map(|item| resolve_item_epc(doc, item))
                    .collect::<Result<_, _>>()?,
            ),
        };
        let lock_secret = if config.lock_epc {
            Some(lock_secret.cloned().ok_or_else(|| {
                EdgeError::Conflict(
                    "rfid.lock_epc requires an RFID lock key on this edge".to_owned(),
                )
            })?)
        } else {
            None
        };
        Ok(Some(Self {
            doc: doc.clone(),
            config: config.clone(),
            source,
            items,
            format,
            dpi,
            lock_secret,
        }))
    }

    /// Allocates serials and compiles each label with its EPC write.
    ///
    /// `calibration` is the one of the printer expected to encode the labels.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] when serial allocation, EPC encoding, or label
    /// compilation fails, or when the compiled labels need too much memory.
    pub(crate) fn encode(
        &self,
        store: &EdgeStore,
        edge_node_id: &str,
        calibration: &PrinterRfidCalibration,
    ) -> Result<(Vec<LabelUnit>, Vec<RfidLabelPlan>), EdgeError> {
        let reservation = self.allocate_serials(store, edge_node_id)?;
        let mut labels = Vec::with_capacity(self.items.len());
        let mut plans = Vec::with_capacity(self.items.len());
        let mut compiled_bytes = 0_usize;
        for (sequence, serial) in (0_u64..).zip(reservation.serials.iter().cloned()) {
            let (label, plan) = self.compile_attempt(sequence, sequence, serial, calibration)?;
            compiled_bytes = compiled_bytes.saturating_add(label.payload.len());
            ensure_copies_fit(compiled_bytes)?;
            labels.push(label);
            plans.push(plan);
        }
        Ok((labels, plans))
    }

    /// Number of logical labels, one serial each, that the job must verify.
    pub(crate) fn label_count(&self) -> usize {
        self.items.len()
    }

    /// Returns one serial per logical label of the job.
    ///
    /// SSCC-96 jobs allocate one contiguous SSCC each. SGTIN-96 and raw hex
    /// jobs carry their serial in the resolved EPC and allocate nothing, so
    /// every entry is `None`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] when the job is too large or serial allocation fails.
    pub(crate) fn allocate_serials(
        &self,
        store: &EdgeStore,
        edge_node_id: &str,
    ) -> Result<SerialReservation, EdgeError> {
        self.allocate_serials_from(store, edge_node_id, &[])
    }

    /// Allocates fresh serials for the remaining unconfirmed labels of a resumed job.
    ///
    /// `confirmed_prefix` holds the SSCCs (or `None` for non-SSCC schemes) already
    /// confirmed before the pause so logical indices stay aligned.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] when the remaining count is invalid or SSCC allocation fails.
    pub(crate) fn allocate_serials_from(
        &self,
        store: &EdgeStore,
        edge_node_id: &str,
        confirmed_prefix: &[Option<String>],
    ) -> Result<SerialReservation, EdgeError> {
        let remaining = self.items.len().saturating_sub(confirmed_prefix.len());
        let EpcSource::Sscc { company_prefix } = &self.source else {
            return Ok(SerialReservation {
                serials: vec![None; self.items.len()],
                lease: None,
                lease_base_index: 0,
            });
        };
        if remaining == 0 {
            return Ok(SerialReservation {
                serials: confirmed_prefix.to_vec(),
                lease: None,
                lease_base_index: confirmed_prefix.len(),
            });
        }
        let quantity = u32::try_from(remaining)
            .map_err(|_| EdgeError::BadRequest("RFID job exceeds u32::MAX labels".to_owned()))?;
        let allocation = store.allocate_sscc(
            &SsccAllocateRequest {
                company_prefix: Some(company_prefix.clone()),
                quantity: Some(quantity),
                ..SsccAllocateRequest::default()
            },
            edge_node_id,
        )?;
        let first_serial = allocation
            .serial_reference
            .as_deref()
            .and_then(|serial| serial.parse::<i64>().ok());
        let mut serials = Vec::with_capacity(self.items.len());
        serials.extend_from_slice(confirmed_prefix);
        serials.extend(allocation.ssccs.into_iter().map(Some));
        Ok(SerialReservation {
            lease: allocation.lease_id.zip(first_serial),
            serials,
            lease_base_index: confirmed_prefix.len(),
        })
    }

    /// Compiles one physical label that writes the EPC of logical label `sequence`.
    ///
    /// `physical_sequence` numbers every label fed through the printer, voided
    /// ones included, and keys the read-back. `sequence` is the logical label
    /// whose variables and serial the attempt carries. `sscc` is the serial
    /// [`Self::allocate_serials`] returned for it. `calibration` is the one of
    /// the printer that will encode the label.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] when EPC encoding or label compilation fails.
    pub(crate) fn compile_attempt(
        &self,
        physical_sequence: u64,
        sequence: u64,
        sscc: Option<String>,
        calibration: &PrinterRfidCalibration,
    ) -> Result<(LabelUnit, RfidLabelPlan), EdgeError> {
        let index = usize::try_from(sequence).ok();
        let out_of_range = || EdgeError::BadRequest(format!("RFID label {sequence} out of range"));
        let item = index
            .and_then(|idx| self.items.get(idx))
            .ok_or_else(out_of_range)?;
        let (variables, epc_hex) = match (&self.source, &sscc) {
            (EpcSource::Sscc { company_prefix }, Some(sscc)) => {
                let epc_hex = Sscc96::from_sscc(self.config.filter_value, company_prefix, sscc)
                    .map_err(|err| {
                        EdgeError::BadRequest(format!("SSCC-96 encoding failed: {err}"))
                    })?
                    .encode()
                    .to_hex();
                (
                    inject_serial(item, &self.config.serial_expr, sscc)?,
                    epc_hex,
                )
            }
            (EpcSource::Sscc { .. }, None) => {
                return Err(EdgeError::BadRequest(format!(
                    "RFID label {sequence} has no SSCC"
                )));
            }
            (EpcSource::Resolved(epcs), _) => {
                let epc_hex = index
                    .and_then(|idx| epcs.get(idx))
                    .ok_or_else(out_of_range)?
                    .clone();
                (item.clone(), epc_hex)
            }
        };
        let label = self.compile_label(physical_sequence, &variables, &epc_hex, calibration)?;
        Ok((
            label,
            RfidLabelPlan {
                sequence,
                scheme: self.config.scheme,
                sscc,
                epc_hex,
            },
        ))
    }

    fn compile_label(
        &self,
        sequence: u64,
        variables: &serde_json::Value,
        epc_hex: &str,
        calibration: &PrinterRfidCalibration,
    ) -> Result<LabelUnit, EdgeError> {
        let mut encode_job = RfidEncodeJob::new(epc_hex);
        encode_job.read_back = self.verifies();
        encode_job.max_attempts = calibration.max_attempts;
        encode_job.void_length_dots = calibration.void_length_dots;
        encode_job.write_power = calibration.write_power;
        encode_job
            .encode_position
            .clone_from(&calibration.encode_position);
        encode_job.access_password = self
            .lock_secret
            .as_ref()
            .map(|secret| secret.access_password(epc_hex))
            .transpose()?;
        let job_config = PrintJobConfig {
            rfid: Some(encode_job),
            ..PrintJobConfig::default()
        };
        let compiled =
            compile_label_stream(&self.doc, variables, self.dpi, self.format, &job_config)?;
        Ok(LabelUnit {
            sequence,
            format: self.format,
            payload: compiled.payload,
            height_um: compiled.height_um,
            gap_um: compiled.gap_um,
            rfid_read_back: self.verifies(),
        })
    }

    /// Whether the printer reads every tag back for verification.
    ///
    /// Read-back is mandatory wherever the printer language can report it:
    /// every ZPL2 tag is verified, whatever `verify_after_write` says. The
    /// other thermal languages rely on the printer's own retry and VOID.
    pub(crate) const fn verifies(&self) -> bool {
        backend_target(self.format).supports_rfid_read_back()
    }
}

/// Resolves the EPC one print item encodes, as the Studio preview does.
fn resolve_item_epc(doc: &LabelDocument, item: &serde_json::Value) -> Result<String, EdgeError> {
    let (ctx, _) = build_eval_context(doc, item);
    resolve_rfid_epc(doc, &ctx)
        .map(|epc| epc.epc_hex().to_owned())
        .map_err(|err| EdgeError::BadRequest(format!("rfid {}: {err}", err.code())))
}

/// Sets `variables[name] = sscc`, creating the object when `variables` is null.
fn inject_serial(
    variables: &serde_json::Value,
    name: &str,
    sscc: &str,
) -> Result<serde_json::Value, EdgeError> {
    let mut map = match variables {
        serde_json::Value::Null => serde_json::Map::new(),
        serde_json::Value::Object(map) => map.clone(),
        _ => {
            return Err(EdgeError::BadRequest(
                "variables must be a JSON object for RFID templates".to_owned(),
            ));
        }
    };
    map.insert(name.to_owned(), serde_json::Value::String(sscc.to_owned()));
    Ok(serde_json::Value::Object(map))
}

/// Matches each planned label with the tag the printer read back.
///
/// When `verify` is `false` every label is recorded without a TID.
pub(crate) fn verify_read_backs(
    plans: &[RfidLabelPlan],
    read_backs: &BTreeMap<u64, RfidReadBack>,
    verify: bool,
) -> Vec<RfidTagOutcome> {
    plans
        .iter()
        .map(|plan| {
            if verify {
                verify_tag(plan, read_backs.get(&plan.sequence), 1)
            } else {
                RfidTagOutcome::Verified(plan.record(None, 1))
            }
        })
        .collect()
}

/// Checks one encoded label against the tag the printer read back.
///
/// `attempt` is the one-based write attempt recorded on a verified tag.
pub(crate) fn verify_tag(
    plan: &RfidLabelPlan,
    read_back: Option<&RfidReadBack>,
    attempt: u32,
) -> RfidTagOutcome {
    let read_back = read_back.filter(|tag| !tag.epc_hex.is_empty());
    match read_back {
        Some(tag) if read_back_matches(plan, &tag.epc_hex) => {
            RfidTagOutcome::Verified(plan.record(tag.tid_hex.clone(), attempt))
        }
        _ => RfidTagOutcome::Unverified {
            sequence: plan.sequence,
            intended_epc_hex: plan.epc_hex.clone(),
            read_back_epc_hex: read_back.map(|tag| tag.epc_hex.clone()),
        },
    }
}

impl RfidLabelPlan {
    /// Zero-based logical label sequence within the job.
    pub(crate) const fn sequence(&self) -> u64 {
        self.sequence
    }

    /// 18-digit SSCC this label carries, for `sscc_96` only.
    pub(crate) fn sscc(&self) -> Option<&str> {
        self.sscc.as_deref()
    }

    /// EPC this label intends to encode, as uppercase hex.
    pub(crate) fn epc_hex(&self) -> &str {
        &self.epc_hex
    }

    /// Records a tag the `~RV` counters confirmed without a read-back.
    pub(crate) fn record_missing(&self, attempts: u32) -> RfidTagRecord {
        RfidTagRecord {
            read_back: Some(RfidReadBackStatus::Missing),
            ..self.record(None, attempts)
        }
    }

    fn record(&self, tid_hex: Option<String>, attempts: u32) -> RfidTagRecord {
        RfidTagRecord {
            sequence: self.sequence,
            sscc: self.sscc.clone(),
            epc_hex: self.epc_hex.clone(),
            tid_hex,
            attempts,
            read_back: None,
        }
    }
}

/// Default consecutive voided tags on one serial after which the job fails.
///
/// Each printer overrides it with `PrinterRfidCalibration::max_consecutive_voids`.
/// Automatic failover to a standby printer (#82) hooks in at this threshold.
pub const MAX_CONSECUTIVE_VOIDS: u32 = 3;

/// Why a label's RFID tag was voided.
///
/// Serialized as its stable wire name in `rfid_voided` events and `VOID_RFID`
/// ledger rows.
///
/// # Examples
///
/// ```
/// use zetik_edge::RfidVoidReason;
///
/// assert_eq!(RfidVoidReason::from_read_back(None), RfidVoidReason::NoReadBack);
/// assert_eq!(RfidVoidReason::EpcMismatch.as_str(), "epc_mismatch");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RfidVoidReason {
    /// The printer read no tag back.
    NoReadBack,
    /// The printer read back another EPC than the one it was asked to write.
    EpcMismatch,
    /// An operator voided a label whose read-back was lost.
    OperatorVoid,
}

impl RfidVoidReason {
    /// Reason for an unverified tag, from the EPC the printer read back.
    #[must_use]
    pub const fn from_read_back(read_back_epc_hex: Option<&str>) -> Self {
        if read_back_epc_hex.is_some() {
            Self::EpcMismatch
        } else {
            Self::NoReadBack
        }
    }

    /// Wire name used in events and ledger payloads.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoReadBack => "no_read_back",
            Self::EpcMismatch => "epc_mismatch",
            Self::OperatorVoid => "operator_void",
        }
    }
}

/// Whether `epc_hex` equals the planned EPC and decodes to the planned identity.
///
/// SSCC-96 tags must decode to the planned SSCC, SGTIN-96 tags to an SGTIN.
/// Raw hex tags only need the same bits.
fn read_back_matches(plan: &RfidLabelPlan, epc_hex: &str) -> bool {
    if !epc_hex.eq_ignore_ascii_case(&plan.epc_hex) {
        return false;
    }
    let decoded = || epc_hex.parse::<Epc96>().ok().map(decode_epc96);
    match plan.scheme {
        RfidScheme::Sscc96 => matches!(
            decoded(),
            Some(Ok(DecodedEpc::Sscc96(sscc))) if plan.sscc.as_deref() == Some(sscc.sscc().as_str())
        ),
        RfidScheme::Sgtin96 => matches!(decoded(), Some(Ok(DecodedEpc::Sgtin96(_)))),
        RfidScheme::RawHex => true,
    }
}

/// Returns the verified records, or an error naming the first unverified tag.
///
/// # Errors
///
/// Returns a human-readable reason when any label failed verification.
pub(crate) fn require_all_verified(
    outcomes: Vec<RfidTagOutcome>,
) -> Result<Vec<RfidTagRecord>, String> {
    outcomes
        .into_iter()
        .map(|outcome| match outcome {
            RfidTagOutcome::Verified(record) => Ok(record),
            RfidTagOutcome::Unverified {
                sequence,
                intended_epc_hex,
                read_back_epc_hex,
            } => Err(format!(
                "RFID read-back failed for label {sequence}: wrote EPC {intended_epc_hex}, read {}",
                read_back_epc_hex.as_deref().unwrap_or("no tag")
            )),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> RfidLabelPlan {
        let sscc = "006141410000000012".to_owned();
        let epc_hex = Sscc96::from_sscc(2, "0614141", &sscc)
            .expect("valid SSCC")
            .encode()
            .to_hex();
        RfidLabelPlan {
            sequence: 0,
            scheme: RfidScheme::Sscc96,
            sscc: Some(sscc),
            epc_hex,
        }
    }

    fn sgtin_plan(epc_hex: &str) -> RfidLabelPlan {
        RfidLabelPlan {
            sequence: 0,
            scheme: RfidScheme::Sgtin96,
            sscc: None,
            epc_hex: epc_hex.to_owned(),
        }
    }

    fn sscc96_doc(verify_after_write: bool) -> LabelDocument {
        serde_json::from_value(serde_json::json!({
            "ir_version": "1.1",
            "id": "0194f1a2-7b3c-7def-8012-3456789abc84",
            "canvas": {
                "width_um": 100_000,
                "height_um": 50_000,
                "corner_radius_um": 0,
                "gap_um": 3_000,
                "media_type": "thermal_transfer",
                "orientation": 0
            },
            "variables": {},
            "layers": [],
            "rfid": {
                "scheme": "sscc_96",
                "gs1_company_prefix": "0614141",
                "serial_expr": "sscc",
                "verify_after_write": verify_after_write,
                "void_pattern_on_fail": true,
                "filter_value": 2
            }
        }))
        .expect("valid IR")
    }

    fn plan_for(
        doc: &LabelDocument,
        format: PayloadFormat,
    ) -> Result<Option<RfidPrintJob>, EdgeError> {
        RfidPrintJob::plan(RfidPlanRequest {
            doc: Some(doc),
            has_raw_payload: false,
            format,
            dpi: 203,
            items: vec![serde_json::Value::Null],
            lock_secret: None,
        })
    }

    // Refusing verify_after_write and lock_epc outside ZPL2 is public behavior,
    // covered over HTTP in tests/rfid_target_capabilities.rs.

    #[test]
    fn plan_encodes_rfid_on_tspl_sbpl_and_dpl_without_verification() {
        let doc = sscc96_doc(false);
        for format in [
            PayloadFormat::Zpl2,
            PayloadFormat::Tspl2,
            PayloadFormat::Sbpl,
            PayloadFormat::Dpl,
        ] {
            let job = plan_for(&doc, format).expect("plan");
            assert!(job.is_some(), "{format:?} must take the RFID path");
        }
    }

    #[test]
    fn plan_keeps_the_plain_path_for_pdf() {
        for verify in [false, true] {
            let doc = sscc96_doc(verify);
            let job = plan_for(&doc, PayloadFormat::Pdf).expect("pdf plan");
            assert!(job.is_none(), "PDF has no RFID encoder");
        }
    }

    #[test]
    fn sgtin_read_back_must_be_the_same_sgtin() {
        let plan = sgtin_plan("3074257BF7194E4000001A85");
        let ok = verify_read_backs(
            std::slice::from_ref(&plan),
            &read_back("3074257bf7194e4000001a85"),
            true,
        );
        let records = require_all_verified(ok).expect("verified");
        assert_eq!(records[0].sscc, None);

        // Same bits but not an SGTIN-96 header: the plan is inconsistent, reject.
        let gid = sgtin_plan("3574257BF7194E4000001A85");
        let wrong = verify_read_backs(&[gid], &read_back("3574257BF7194E4000001A85"), true);
        assert!(require_all_verified(wrong).is_err());
    }

    fn read_back(epc_hex: &str) -> BTreeMap<u64, RfidReadBack> {
        let json = serde_json::json!({ "epc_hex": epc_hex, "tid_hex": "E2801160000000AA" });
        let tag: RfidReadBack = serde_json::from_value(json).expect("read-back");
        BTreeMap::from([(0, tag)])
    }

    #[test]
    fn matching_read_back_is_verified_with_its_tid() {
        let plan = plan();
        let outcomes =
            verify_read_backs(std::slice::from_ref(&plan), &read_back(&plan.epc_hex), true);
        let records = require_all_verified(outcomes).expect("verified");
        assert_eq!(records[0].tid_hex.as_deref(), Some("E2801160000000AA"));
        assert_eq!(records[0].sscc.as_deref(), Some("006141410000000012"));
    }

    #[test]
    fn different_or_missing_epc_is_unverified() {
        let plan = plan();
        let wrong = verify_read_backs(
            std::slice::from_ref(&plan),
            &read_back("000000000000000000000000"),
            true,
        );
        assert!(matches!(
            wrong.as_slice(),
            [RfidTagOutcome::Unverified {
                read_back_epc_hex: Some(_),
                ..
            }]
        ));
        let missing = verify_read_backs(&[plan], &BTreeMap::new(), true);
        let err = require_all_verified(missing).expect_err("no tag read back");
        assert!(err.contains("no tag"), "{err}");
    }
}
