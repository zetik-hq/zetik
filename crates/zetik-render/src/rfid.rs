//! Shared EPC resolution for a document's RFID block.
//!
//! The edge print path and the Studio Wasm preview both call
//! [`resolve_rfid_epc`], so the EPC a designer previews is the EPC the printer
//! encodes.

// Rust guideline compliant 2026-10-09

use zetik_expr::{EvalContext, Expression};
use zetik_gs1::{Gs1Error, RawEpc, Sgtin96, SgtinSerialViolation, Sscc96};
use zetik_ir::{LabelDocument, RfidConfig, RfidScheme, VariableSpec};

use crate::pipeline::evaluate_document_context;

/// EPC resolved from a document's RFID block and one record of data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedEpc {
    scheme: RfidScheme,
    epc_hex: String,
    pure_identity_uri: Option<String>,
    tag_uri: Option<String>,
}

impl ResolvedEpc {
    /// Returns the scheme the EPC was encoded with.
    #[must_use]
    pub fn scheme(&self) -> RfidScheme {
        self.scheme
    }

    /// Returns the EPC bank content as uppercase hexadecimal.
    #[must_use]
    pub fn epc_hex(&self) -> &str {
        &self.epc_hex
    }

    /// Returns the pure identity URI, or `None` for a raw hex EPC.
    ///
    /// Example: `urn:epc:id:sgtin:0614141.812345.6789`.
    #[must_use]
    pub fn pure_identity_uri(&self) -> Option<&str> {
        self.pure_identity_uri.as_deref()
    }

    /// Returns the EPC tag URI, or the raw URI for a raw hex EPC.
    ///
    /// Examples: `urn:epc:tag:sgtin-96:3.0614141.812345.6789` and
    /// `urn:epc:raw:32.xE2801160`.
    #[must_use]
    pub fn tag_uri(&self) -> Option<&str> {
        self.tag_uri.as_deref()
    }
}

/// Reason an RFID block could not be resolved to an EPC.
///
/// [`RfidEpcError::code`] returns a stable identifier the Studio maps to
/// localized inline messages.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RfidEpcError {
    /// The document has no `rfid` block.
    #[error("document has no rfid block")]
    MissingRfid,
    /// A GS1 scheme was selected without `gs1_company_prefix`.
    #[error("rfid.gs1_company_prefix is required for {scheme}")]
    MissingCompanyPrefix {
        /// Wire name of the selected scheme.
        scheme: &'static str,
    },
    /// `serial_expr` or a computed variable failed to parse or evaluate.
    #[error("rfid.serial_expr failed: {message}")]
    SerialExpression {
        /// Diagnostic from the expression engine.
        message: String,
    },
    /// SGTIN-96 was selected but the document declares no `gs1_gtin14` variable.
    #[error("sgtin_96 needs one gs1_gtin14 variable, the document declares none")]
    MissingGtinVariable,
    /// SGTIN-96 was selected and the document declares several `gs1_gtin14` variables.
    #[error("sgtin_96 needs one gs1_gtin14 variable, the document declares {count}")]
    AmbiguousGtinVariable {
        /// Number of `gs1_gtin14` variables found.
        count: usize,
    },
    /// The `gs1_gtin14` variable has no value in the supplied data.
    #[error("gs1_gtin14 variable `{name}` has no value")]
    MissingGtinValue {
        /// Variable name.
        name: String,
    },
    /// The SGTIN-96 serial broke a TDS 2.3 rule.
    #[error("invalid SGTIN-96 serial `{serial}`: {violation}")]
    Serial {
        /// Offending serial.
        serial: String,
        /// Rule the serial broke.
        violation: SgtinSerialViolation,
    },
    /// The GTIN is invalid or does not carry the company prefix.
    #[error("invalid GTIN for SGTIN-96: {source}")]
    InvalidGtin {
        /// Underlying GS1 error.
        source: Gs1Error,
    },
    /// The SSCC or raw hex value could not be encoded as an EPC.
    #[error("invalid EPC value: {source}")]
    InvalidEpc {
        /// Underlying GS1 error.
        source: Gs1Error,
    },
}

impl RfidEpcError {
    /// Returns a stable `snake_case` code identifying the failure.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::MissingRfid => "missing_rfid",
            Self::MissingCompanyPrefix { .. } => "missing_company_prefix",
            Self::SerialExpression { .. } => "serial_expression",
            Self::MissingGtinVariable => "missing_gtin_variable",
            Self::AmbiguousGtinVariable { .. } => "ambiguous_gtin_variable",
            Self::MissingGtinValue { .. } => "missing_gtin_value",
            Self::Serial { violation, .. } => match violation {
                SgtinSerialViolation::LeadingZero => "serial_leading_zero",
                SgtinSerialViolation::TooLarge => "serial_too_large",
                _ => "serial_non_numeric",
            },
            Self::InvalidGtin { .. } => "invalid_gtin",
            Self::InvalidEpc { .. } => "invalid_epc",
        }
    }
}

/// Resolves the EPC a document's RFID block encodes for one data record.
///
/// Computed variables are evaluated first, then `rfid.serial_expr`. The result
/// feeds the scheme:
///
/// - `sscc_96`: the value is an 18-digit SSCC.
/// - `sgtin_96`: the value is the serial; the GTIN comes from the document's
///   single `gs1_gtin14` variable.
/// - `raw_hex`: the value is the EPC bank in hexadecimal.
///
/// # Errors
///
/// Returns an [`RfidEpcError`] when the document has no RFID block, an
/// expression fails, or the GS1 rules reject the resulting value.
///
/// # Examples
///
/// ```
/// # use std::collections::BTreeMap;
/// # use std::str::FromStr;
/// # use zetik_expr::EvalContext;
/// # use zetik_ir::{Canvas, DocumentId, IrVersion, LabelDocument, MediaType, Orientation,
/// #     RfidConfig, RfidScheme};
/// use zetik_render::resolve_rfid_epc;
/// # let doc = LabelDocument {
/// #     ir_version: IrVersion::V1_1,
/// #     id: DocumentId::from_str("0194f1a2-7b3c-7def-8012-3456789abc01").map_err(|e| e.to_string())?,
/// #     canvas: Canvas { width_um: 50_000, height_um: 30_000, corner_radius_um: 0, gap_um: 3_000,
/// #         media_type: MediaType::DirectThermal, orientation: Orientation::Deg0 },
/// #     variables: BTreeMap::new(), computed: BTreeMap::new(), fragments: Vec::new(),
/// #     rfid: Some(RfidConfig { scheme: RfidScheme::RawHex, gs1_company_prefix: None,
/// #         serial_expr: "payload".to_owned(), verify_after_write: true,
/// #         void_pattern_on_fail: false, filter_value: 0, lock_epc: false }),
/// #     translations: BTreeMap::new(), layers: Vec::new(),
/// # };
/// let data = EvalContext::new().with_var("payload", "e2801160");
/// let epc = resolve_rfid_epc(&doc, &data).map_err(|e| e.to_string())?;
/// assert_eq!(epc.epc_hex(), "E2801160");
/// # Ok::<(), String>(())
/// ```
pub fn resolve_rfid_epc(
    doc: &LabelDocument,
    data: &EvalContext,
) -> Result<ResolvedEpc, RfidEpcError> {
    let rfid = doc.rfid.as_ref().ok_or(RfidEpcError::MissingRfid)?;
    let ctx =
        evaluate_document_context(doc, data).map_err(|err| RfidEpcError::SerialExpression {
            message: err.to_string(),
        })?;
    let value = Expression::parse(&rfid.serial_expr)
        .and_then(|expr| expr.eval(&ctx))
        .map_err(|err| RfidEpcError::SerialExpression {
            message: err.to_string(),
        })?
        .to_string();

    match rfid.scheme {
        RfidScheme::Sscc96 => resolve_sscc96(rfid, &value),
        RfidScheme::Sgtin96 => resolve_sgtin96(doc, rfid, &ctx, &value),
        RfidScheme::RawHex => resolve_raw(&value),
    }
}

fn company_prefix(rfid: &RfidConfig) -> Result<&str, RfidEpcError> {
    rfid.gs1_company_prefix
        .as_deref()
        .filter(|prefix| !prefix.is_empty())
        .ok_or(RfidEpcError::MissingCompanyPrefix {
            scheme: rfid.scheme.as_str(),
        })
}

fn resolve_sscc96(rfid: &RfidConfig, sscc: &str) -> Result<ResolvedEpc, RfidEpcError> {
    let prefix = company_prefix(rfid)?;
    let identity = Sscc96::from_sscc(rfid.filter_value, prefix, sscc)
        .map_err(|source| RfidEpcError::InvalidEpc { source })?;
    Ok(ResolvedEpc {
        scheme: RfidScheme::Sscc96,
        epc_hex: identity.encode().to_hex(),
        pure_identity_uri: Some(identity.pure_identity_uri()),
        tag_uri: Some(identity.tag_uri()),
    })
}

fn gtin_variable(doc: &LabelDocument) -> Result<&str, RfidEpcError> {
    let mut names = doc
        .variables
        .iter()
        .filter(|(_, spec)| matches!(spec, VariableSpec::Gs1Gtin14 {}))
        .map(|(name, _)| name.as_str());
    let first = names.next().ok_or(RfidEpcError::MissingGtinVariable)?;
    let extra = names.count();
    if extra > 0 {
        return Err(RfidEpcError::AmbiguousGtinVariable { count: extra + 1 });
    }
    Ok(first)
}

fn resolve_sgtin96(
    doc: &LabelDocument,
    rfid: &RfidConfig,
    ctx: &EvalContext,
    serial: &str,
) -> Result<ResolvedEpc, RfidEpcError> {
    let prefix = company_prefix(rfid)?;
    let name = gtin_variable(doc)?;
    let gtin = ctx.get_var(name).map(ToString::to_string).ok_or_else(|| {
        RfidEpcError::MissingGtinValue {
            name: name.to_owned(),
        }
    })?;
    let identity =
        Sgtin96::from_gtin(rfid.filter_value, prefix, &gtin, serial).map_err(|err| match err {
            Gs1Error::InvalidSgtinSerial { serial, violation } => {
                RfidEpcError::Serial { serial, violation }
            }
            source => RfidEpcError::InvalidGtin { source },
        })?;
    Ok(ResolvedEpc {
        scheme: RfidScheme::Sgtin96,
        epc_hex: identity.encode().to_hex(),
        pure_identity_uri: Some(identity.pure_identity_uri()),
        tag_uri: Some(identity.tag_uri()),
    })
}

fn resolve_raw(hex: &str) -> Result<ResolvedEpc, RfidEpcError> {
    let raw: RawEpc = hex
        .parse()
        .map_err(|source| RfidEpcError::InvalidEpc { source })?;
    Ok(ResolvedEpc {
        scheme: RfidScheme::RawHex,
        epc_hex: raw.to_hex(),
        pure_identity_uri: None,
        tag_uri: Some(raw.raw_uri()),
    })
}
