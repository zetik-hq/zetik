//! SSCC-96 RFID encoding and read-after-write verification for edge print jobs.
//!
//! A template whose `rfid.scheme` is `sscc_96` gets one fresh SSCC per label.
//! The edge injects the SSCC into the template variables, compiles a ZPL `^RFW`
//! write plus `^HV` read-back for its EPC, and checks every tag the printer read
//! back before the job is sealed in the ledger.

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zetik_backends::{PrintJobConfig, RfidEncodeJob};
use zetik_gs1::{DecodedEpc, Epc96, Sscc96, decode_epc96};
use zetik_ir::{LabelDocument, RfidConfig, RfidScheme};
use zetik_spool::{LabelUnit, PayloadFormat, RfidReadBack};

use crate::cbor::CborValue;
use crate::error::EdgeError;
use crate::models::PrinterRfidCalibration;
use crate::render_pipeline::compile_label_stream;
use crate::sscc::SsccAllocateRequest;
use crate::store::EdgeStore;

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
    /// 18-digit SSCC carried by the label and its tag.
    pub sscc: String,
    /// EPC bank contents as 24 uppercase hexadecimal digits.
    #[serde(rename = "epc")]
    pub epc_hex: String,
    /// Factory TID of the chip as uppercase hex, when the printer read it back.
    #[serde(rename = "tid", default, skip_serializing_if = "Option::is_none")]
    pub tid_hex: Option<String>,
    /// Write attempts the label consumed, `1` when the first tag verified.
    pub attempts: u32,
}

impl RfidTagRecord {
    /// Converts this record into the CBOR map stored in the ledger payload.
    pub(crate) fn to_cbor(&self) -> CborValue {
        let mut map = BTreeMap::new();
        map.insert("sequence".to_owned(), CborValue::Unsigned(self.sequence));
        map.insert("sscc".to_owned(), CborValue::Text(self.sscc.clone()));
        map.insert("epc".to_owned(), CborValue::Text(self.epc_hex.clone()));
        if let Some(tid) = &self.tid_hex {
            map.insert("tid".to_owned(), CborValue::Text(tid.clone()));
        }
        map.insert(
            "attempts".to_owned(),
            CborValue::Unsigned(u64::from(self.attempts)),
        );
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

/// SSCC-96 print job whose labels need one fresh SSCC each.
#[derive(Debug)]
pub(crate) struct RfidPrintJob {
    doc: LabelDocument,
    config: RfidConfig,
    company_prefix: String,
    items: Vec<serde_json::Value>,
    format: PayloadFormat,
    dpi: u32,
    calibration: PrinterRfidCalibration,
}

/// What the edge expects to read back from one encoded label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RfidLabelPlan {
    sequence: u64,
    sscc: String,
    epc: Epc96,
}

/// Verification result for one encoded label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RfidTagOutcome {
    /// The tag read back the intended EPC bit for bit.
    Verified(RfidTagRecord),
    /// The tag is missing or holds another EPC; dead-chip handling (#80) acts on it.
    Unverified {
        /// Zero-based label sequence within the print job.
        sequence: u64,
        /// EPC the edge asked the printer to write.
        intended_epc_hex: String,
        /// EPC the printer read back, when it returned one.
        read_back_epc_hex: Option<String>,
    },
}

impl RfidPrintJob {
    /// Returns an RFID job when `doc` asks for SSCC-96 encoding on a ZPL target.
    ///
    /// Raw payloads and non-ZPL formats keep the plain print path.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when the SSCC-96 template has no
    /// `gs1_company_prefix`.
    pub(crate) fn plan(
        doc: Option<&LabelDocument>,
        has_raw_payload: bool,
        format: PayloadFormat,
        dpi: u32,
        items: Vec<serde_json::Value>,
    ) -> Result<Option<Self>, EdgeError> {
        let Some(doc) = doc else {
            return Ok(None);
        };
        let Some(config) = doc.rfid.as_ref() else {
            return Ok(None);
        };
        if has_raw_payload || format != PayloadFormat::Zpl2 || config.scheme != RfidScheme::Sscc96 {
            return Ok(None);
        }
        let company_prefix = config.gs1_company_prefix.clone().ok_or_else(|| {
            EdgeError::BadRequest("rfid.gs1_company_prefix is required for sscc_96".to_owned())
        })?;
        Ok(Some(Self {
            doc: doc.clone(),
            config: config.clone(),
            company_prefix,
            items,
            format,
            dpi,
            calibration: PrinterRfidCalibration::default(),
        }))
    }

    /// Allocates one SSCC per label and compiles each label with its EPC write.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] when serial allocation, EPC encoding, or label
    /// compilation fails.
    pub(crate) fn encode(
        &self,
        store: &EdgeStore,
        edge_node_id: &str,
    ) -> Result<(Vec<LabelUnit>, Vec<RfidLabelPlan>), EdgeError> {
        let ssccs = self.allocate_ssccs(store, edge_node_id)?;
        let mut labels = Vec::with_capacity(self.items.len());
        let mut plans = Vec::with_capacity(self.items.len());
        for (sequence, sscc) in (0_u64..).zip(ssccs) {
            let (label, plan) = self.compile_attempt(sequence, sequence, sscc)?;
            labels.push(label);
            plans.push(plan);
        }
        Ok((labels, plans))
    }

    /// Number of logical labels, one serial each, that the job must verify.
    pub(crate) fn label_count(&self) -> usize {
        self.items.len()
    }

    /// Allocates one contiguous SSCC per logical label of the job.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] when the job is too large or serial allocation fails.
    pub(crate) fn allocate_ssccs(
        &self,
        store: &EdgeStore,
        edge_node_id: &str,
    ) -> Result<Vec<String>, EdgeError> {
        let quantity = u32::try_from(self.items.len())
            .map_err(|_| EdgeError::BadRequest("RFID job exceeds u32::MAX labels".to_owned()))?;
        let allocation = store.allocate_sscc(
            &SsccAllocateRequest {
                company_prefix: Some(self.company_prefix.clone()),
                quantity: Some(quantity),
                ..SsccAllocateRequest::default()
            },
            edge_node_id,
        )?;
        Ok(allocation.ssccs)
    }

    /// Compiles one physical label that writes the EPC of `sscc`.
    ///
    /// `physical_sequence` numbers every label fed through the printer, voided
    /// ones included, and keys the read-back. `sequence` is the logical label
    /// whose variables and serial the attempt carries.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError`] when EPC encoding or label compilation fails.
    pub(crate) fn compile_attempt(
        &self,
        physical_sequence: u64,
        sequence: u64,
        sscc: String,
    ) -> Result<(LabelUnit, RfidLabelPlan), EdgeError> {
        let item = usize::try_from(sequence)
            .ok()
            .and_then(|idx| self.items.get(idx))
            .ok_or_else(|| EdgeError::BadRequest(format!("RFID label {sequence} out of range")))?;
        let epc = Sscc96::from_sscc(self.config.filter_value, &self.company_prefix, &sscc)
            .map_err(|err| EdgeError::BadRequest(format!("SSCC-96 encoding failed: {err}")))?
            .encode();
        let label = self.compile_label(physical_sequence, item, &sscc, epc)?;
        Ok((
            label,
            RfidLabelPlan {
                sequence,
                sscc,
                epc,
            },
        ))
    }

    fn compile_label(
        &self,
        sequence: u64,
        item: &serde_json::Value,
        sscc: &str,
        epc: Epc96,
    ) -> Result<LabelUnit, EdgeError> {
        let variables = inject_serial(item, &self.config.serial_expr, sscc)?;
        let mut encode_job = RfidEncodeJob::new(epc.to_hex());
        encode_job.read_back = self.config.verify_after_write;
        encode_job.max_attempts = self.calibration.max_attempts;
        encode_job.void_length_dots = self.calibration.void_length_dots;
        encode_job.write_power = self.calibration.write_power;
        encode_job
            .encode_position
            .clone_from(&self.calibration.encode_position);
        let job_config = PrintJobConfig {
            rfid: Some(encode_job),
            ..PrintJobConfig::default()
        };
        let compiled =
            compile_label_stream(&self.doc, &variables, self.dpi, self.format, &job_config)?;
        Ok(LabelUnit {
            sequence,
            format: self.format,
            payload: compiled.payload,
            height_um: compiled.height_um,
            gap_um: compiled.gap_um,
            rfid_read_back: self.config.verify_after_write,
        })
    }

    /// Whether the printer reads every tag back for verification.
    pub(crate) fn verifies(&self) -> bool {
        self.config.verify_after_write
    }

    /// Applies the calibration of the printer that will encode the job.
    pub(crate) fn with_calibration(mut self, calibration: PrinterRfidCalibration) -> Self {
        self.calibration = calibration;
        self
    }

    /// Consecutive VOIDs on one serial after which the job stops.
    pub(crate) const fn max_consecutive_voids(&self) -> u32 {
        self.calibration.max_consecutive_voids
    }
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
            intended_epc_hex: plan.epc.to_hex(),
            read_back_epc_hex: read_back.map(|tag| tag.epc_hex.clone()),
        },
    }
}

impl RfidLabelPlan {
    /// Zero-based logical label sequence within the job.
    pub(crate) const fn sequence(&self) -> u64 {
        self.sequence
    }

    /// 18-digit SSCC this label carries.
    pub(crate) fn sscc(&self) -> &str {
        &self.sscc
    }

    fn record(&self, tid_hex: Option<String>, attempts: u32) -> RfidTagRecord {
        RfidTagRecord {
            sequence: self.sequence,
            sscc: self.sscc.clone(),
            epc_hex: self.epc.to_hex(),
            tid_hex,
            attempts,
        }
    }
}

/// Default consecutive voided tags on one serial after which the job fails.
///
/// Each printer overrides it with `PrinterRfidCalibration::max_consecutive_voids`.
/// Automatic failover to a standby printer (#82) hooks in at this threshold.
pub const MAX_CONSECUTIVE_VOIDS: u32 = 3;

/// Ledger and event reason for an unverified tag: `no_read_back` or `epc_mismatch`.
pub(crate) const fn void_reason(read_back_epc_hex: Option<&str>) -> &'static str {
    if read_back_epc_hex.is_some() {
        "epc_mismatch"
    } else {
        "no_read_back"
    }
}

/// Whether `epc_hex` equals the planned EPC and decodes to the planned SSCC.
fn read_back_matches(plan: &RfidLabelPlan, epc_hex: &str) -> bool {
    let Ok(epc) = epc_hex.parse::<Epc96>() else {
        return false;
    };
    epc == plan.epc
        && matches!(decode_epc96(epc), Ok(DecodedEpc::Sscc96(decoded)) if decoded.sscc() == plan.sscc)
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
        let epc = Sscc96::from_sscc(2, "0614141", &sscc)
            .expect("valid SSCC")
            .encode();
        RfidLabelPlan {
            sequence: 0,
            sscc,
            epc,
        }
    }

    fn read_back(epc_hex: &str) -> BTreeMap<u64, RfidReadBack> {
        let json = serde_json::json!({ "epc_hex": epc_hex, "tid_hex": "E2801160000000AA" });
        let tag: RfidReadBack = serde_json::from_value(json).expect("read-back");
        BTreeMap::from([(0, tag)])
    }

    #[test]
    fn matching_read_back_is_verified_with_its_tid() {
        let plan = plan();
        let outcomes = verify_read_backs(
            std::slice::from_ref(&plan),
            &read_back(&plan.epc.to_hex()),
            true,
        );
        let records = require_all_verified(outcomes).expect("verified");
        assert_eq!(records[0].tid_hex.as_deref(), Some("E2801160000000AA"));
        assert_eq!(records[0].sscc, "006141410000000012");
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
