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

// Rust guideline compliant 2026-12-08

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zetik_backends::{PrintJobConfig, RfidEncodeJob};
use zetik_gs1::{DecodedEpc, Epc96, Sscc96, decode_epc96};
use zetik_ir::{LabelDocument, RfidConfig, RfidScheme};
use zetik_render::resolve_rfid_epc;
use zetik_spool::{LabelUnit, PayloadFormat, RfidReadBack};

use crate::cbor::CborValue;
use crate::error::EdgeError;
use crate::render_pipeline::{build_eval_context, compile_label_stream};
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
    /// Returns an RFID job when `doc` asks for EPC encoding on a ZPL target.
    ///
    /// Raw payloads and non-ZPL formats keep the plain print path. SGTIN-96 and
    /// raw hex EPCs are resolved here, so an invalid serial fails the request
    /// before any label is reserved or printed.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when the SSCC-96 template has no
    /// `gs1_company_prefix`, or an item's EPC cannot be resolved. The message
    /// starts with `rfid <code>`, the [`zetik_render::RfidEpcError::code`].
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
        if has_raw_payload || format != PayloadFormat::Zpl2 {
            return Ok(None);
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
        Ok(Some(Self {
            doc: doc.clone(),
            config: config.clone(),
            source,
            items,
            format,
            dpi,
        }))
    }

    /// Compiles each label with its EPC write, allocating SSCCs for SSCC-96.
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
        match &self.source {
            EpcSource::Sscc { company_prefix } => {
                self.encode_sscc(store, edge_node_id, company_prefix)
            }
            EpcSource::Resolved(epcs) => self.encode_resolved(epcs),
        }
    }

    fn encode_resolved(
        &self,
        epcs: &[String],
    ) -> Result<(Vec<LabelUnit>, Vec<RfidLabelPlan>), EdgeError> {
        let mut labels = Vec::with_capacity(self.items.len());
        let mut plans = Vec::with_capacity(self.items.len());
        for ((sequence, item), epc_hex) in (0_u64..).zip(&self.items).zip(epcs) {
            labels.push(self.compile_label(sequence, item, epc_hex)?);
            plans.push(RfidLabelPlan {
                sequence,
                scheme: self.config.scheme,
                sscc: None,
                epc_hex: epc_hex.clone(),
            });
        }
        Ok((labels, plans))
    }

    fn encode_sscc(
        &self,
        store: &EdgeStore,
        edge_node_id: &str,
        company_prefix: &str,
    ) -> Result<(Vec<LabelUnit>, Vec<RfidLabelPlan>), EdgeError> {
        let quantity = u32::try_from(self.items.len())
            .map_err(|_| EdgeError::BadRequest("RFID job exceeds u32::MAX labels".to_owned()))?;
        let allocation = store.allocate_sscc(
            &SsccAllocateRequest {
                company_prefix: Some(company_prefix.to_owned()),
                quantity: Some(quantity),
                ..SsccAllocateRequest::default()
            },
            edge_node_id,
        )?;

        let mut labels = Vec::with_capacity(self.items.len());
        let mut plans = Vec::with_capacity(self.items.len());
        for ((sequence, item), sscc) in (0_u64..).zip(&self.items).zip(allocation.ssccs) {
            let epc_hex = Sscc96::from_sscc(self.config.filter_value, company_prefix, &sscc)
                .map_err(|err| EdgeError::BadRequest(format!("SSCC-96 encoding failed: {err}")))?
                .encode()
                .to_hex();
            let variables = inject_serial(item, &self.config.serial_expr, &sscc)?;
            labels.push(self.compile_label(sequence, &variables, &epc_hex)?);
            plans.push(RfidLabelPlan {
                sequence,
                scheme: RfidScheme::Sscc96,
                sscc: Some(sscc),
                epc_hex,
            });
        }
        Ok((labels, plans))
    }

    fn compile_label(
        &self,
        sequence: u64,
        variables: &serde_json::Value,
        epc_hex: &str,
    ) -> Result<LabelUnit, EdgeError> {
        let mut encode_job = RfidEncodeJob::new(epc_hex);
        encode_job.read_back = self.config.verify_after_write;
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
            rfid_read_back: self.config.verify_after_write,
        })
    }

    /// Whether the printer reads every tag back for verification.
    pub(crate) fn verifies(&self) -> bool {
        self.config.verify_after_write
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
            let record = |tid_hex: Option<String>| RfidTagRecord {
                sequence: plan.sequence,
                sscc: plan.sscc.clone(),
                epc_hex: plan.epc_hex.clone(),
                tid_hex,
                attempts: 1,
            };
            if !verify {
                return RfidTagOutcome::Verified(record(None));
            }
            let read_back = read_backs.get(&plan.sequence);
            match read_back {
                Some(tag) if read_back_matches(plan, &tag.epc_hex) => {
                    RfidTagOutcome::Verified(record(tag.tid_hex.clone()))
                }
                _ => RfidTagOutcome::Unverified {
                    sequence: plan.sequence,
                    intended_epc_hex: plan.epc_hex.clone(),
                    read_back_epc_hex: read_back.map(|tag| tag.epc_hex.clone()),
                },
            }
        })
        .collect()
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
