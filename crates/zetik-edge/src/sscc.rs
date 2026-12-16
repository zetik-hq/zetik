//! GS1 SSCC-18 allocation and Modulo-10 validation backed by local serial leases.

// Rust guideline compliant 2026-12-08

use serde::{Deserialize, Serialize};
use zetik_gs1::{compute_mod10_check_digit, validate_sscc};

use crate::error::EdgeError;

/// Default local `serial_pools` identifier used when the caller omits `pool_id`.
pub const DEFAULT_SSCC_POOL_ID: &str = "sscc-default";

/// Default 7-digit GS1 company prefix used when initializing a new SSCC pool.
///
/// Leaves 9 digits (`000000001`..=`999999999`) for the serial reference component.
pub const DEFAULT_SSCC_COMPANY_PREFIX: &str = "0000000";

/// Default lease block size reserved per `serial_leases` allocation window.
///
/// Large enough to amortize lease rollovers while keeping local ranges bounded.
pub const DEFAULT_SSCC_LEASE_BLOCK_SIZE: i64 = 1_000;

/// Maximum number of SSCC-18 identifiers allocated in a single REST request.
///
/// Prevents accidental exhaustion of a serial pool by a single misconfigured call.
pub const MAX_SSCC_ALLOCATE_QUANTITY: u32 = 1_000;

/// Minimum allowed GS1 company prefix length in ASCII digits.
const MIN_COMPANY_PREFIX_LEN: usize = 6;

/// Maximum allowed GS1 company prefix length in ASCII digits.
const MAX_COMPANY_PREFIX_LEN: usize = 12;

/// Combined digit length of company prefix plus serial reference in an SSCC-18.
const SSCC_BODY_WITHOUT_EXTENSION_LEN: usize = 16;

/// Request body for `POST /api/v1/sscc/allocate`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsccAllocateRequest {
    /// Optional local `serial_pools` identifier (defaults to `"sscc-default"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool_id: Option<String>,
    /// Optional GS1 extension digit `0..=9` (defaults to `0`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension_digit: Option<u8>,
    /// Optional GS1 company prefix of 6 to 12 ASCII digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company_prefix: Option<String>,
    /// Optional number of consecutive SSCC-18 identifiers to allocate (defaults to `1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quantity: Option<u32>,
    /// Optional caller-supplied SSCC-18 to validate instead of allocating a new serial.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sscc: Option<String>,
}

/// Response body returned by `POST /api/v1/sscc/allocate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SsccAllocateResponse {
    /// Operation mode: `"allocated"` or `"validated"`.
    pub mode: String,
    /// Primary 18-digit GS1 SSCC identifier (first item when `quantity > 1`).
    pub sscc: String,
    /// All allocated or validated 18-digit GS1 SSCC identifiers in monotonic order.
    pub ssccs: Vec<String>,
    /// Local `serial_pools` identifier when allocated from a pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool_id: Option<String>,
    /// Local `serial_leases` identifier when allocated from a pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease_id: Option<String>,
    /// GS1 extension digit (`0..=9`).
    pub extension_digit: u8,
    /// GS1 company prefix used during allocation, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub company_prefix: Option<String>,
    /// Zero-padded serial reference of the primary allocated SSCC, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial_reference: Option<String>,
    /// Verified GS1 Modulo-10 check digit (`0..=9`).
    pub check_digit: u8,
    /// Always `true` on `200 OK` responses after `zetik-gs1` verification.
    pub valid: bool,
}

/// Validates a caller-supplied GS1 SSCC-18 string and returns its parsed metadata.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] with an actionable reason if the string is not
/// 18 ASCII digits or fails GS1 Modulo-10 check-digit verification.
pub fn validate_caller_sscc(candidate: &str) -> Result<SsccAllocateResponse, EdgeError> {
    let trimmed = candidate.trim();
    validate_sscc(trimmed)
        .map_err(|err| EdgeError::BadRequest(format!("invalid SSCC-18 `{trimmed}`: {err}")))?;

    let bytes = trimmed.as_bytes();
    let extension_digit = bytes[0] - b'0';
    let check_digit = bytes[17] - b'0';

    Ok(SsccAllocateResponse {
        mode: "validated".to_owned(),
        sscc: trimmed.to_owned(),
        ssccs: vec![trimmed.to_owned()],
        pool_id: None,
        lease_id: None,
        extension_digit,
        company_prefix: None,
        serial_reference: None,
        check_digit,
        valid: true,
    })
}

/// Validates `company_prefix` and returns the maximum serial number fitting in SSCC-18.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if `company_prefix` is not 6 to 12 ASCII digits.
pub(crate) fn validate_company_prefix_and_max_serial(
    company_prefix: &str,
) -> Result<(usize, i64), EdgeError> {
    if !(MIN_COMPANY_PREFIX_LEN..=MAX_COMPANY_PREFIX_LEN).contains(&company_prefix.len())
        || !company_prefix.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(EdgeError::BadRequest(format!(
            "company_prefix must be {MIN_COMPANY_PREFIX_LEN} to {MAX_COMPANY_PREFIX_LEN} ASCII digits"
        )));
    }
    let serial_width = SSCC_BODY_WITHOUT_EXTENSION_LEN - company_prefix.len();
    let mut pow10: i64 = 1;
    for _ in 0..serial_width {
        pow10 = pow10.saturating_mul(10);
    }
    Ok((serial_width, pow10 - 1))
}

/// Formats one 18-digit SSCC from its components and verifies the Modulo-10 check digit.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if `extension_digit > 9`, `serial < 0`, or the
/// serial exceeds the width available for `company_prefix`.
pub(crate) fn format_verified_sscc18(
    extension_digit: u8,
    company_prefix: &str,
    serial: i64,
) -> Result<(String, String, u8), EdgeError> {
    if extension_digit > 9 {
        return Err(EdgeError::BadRequest(format!(
            "extension_digit must be between 0 and 9, got {extension_digit}"
        )));
    }
    let (serial_width, max_serial) = validate_company_prefix_and_max_serial(company_prefix)?;
    if serial < 0 || serial > max_serial {
        return Err(EdgeError::Conflict(format!(
            "SSCC serial {serial} exceeds range 0..={max_serial} for prefix `{company_prefix}`"
        )));
    }

    let serial_ref = format!("{serial:0>serial_width$}");
    let body = format!("{extension_digit}{company_prefix}{serial_ref}");
    let check_digit = compute_mod10_check_digit(&body).map_err(|err| {
        EdgeError::Storage(format!("failed to compute SSCC-18 check digit: {err}"))
    })?;
    let sscc = format!("{body}{check_digit}");
    validate_sscc(&sscc).map_err(|err| {
        EdgeError::Storage(format!("generated SSCC-18 failed verification: {err}"))
    })?;

    Ok((sscc, serial_ref, check_digit))
}
