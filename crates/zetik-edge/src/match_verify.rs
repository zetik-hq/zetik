//! Match & Verify barcode cross-check domain models, GS1 parser, and evaluator.
//!
//! Enforces Pre-Print raw-material tote verification and Post-Print finished
//! carton label verification to prevent SKU and lot inversions on shop-floor lines.

// Rust guideline compliant 2026-10-09

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

use std::fmt::{Debug, Display, Formatter};

use serde::{Deserialize, Serialize};

use crate::station::{StationOperatorPublic, StationStateSnapshot};

/// Canonical `print_ledger` event type sealed on Match & Verify mismatch lock.
pub const MATCH_VERIFY_FAILED_EVENT_TYPE: &str = "MATCH_VERIFY_FAILED";

/// Canonical `print_ledger` event type sealed on supervisor unlock.
pub const MATCH_VERIFY_UNLOCKED_EVENT_TYPE: &str = "MATCH_VERIFY_UNLOCKED";

/// Per-station Match & Verify configuration parsed from `station_profiles.match_verify_config`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MatchVerifyConfig {
    /// Require scanning a matching raw-material tote before arming printing.
    #[serde(default)]
    pub pre_print_enabled: bool,
    /// Require scanning each freshly printed carton label before advancing.
    #[serde(default)]
    pub post_print_enabled: bool,
    /// Require the scanned barcode to explicitly include a matching lot (GS1 AI `10`).
    #[serde(default)]
    pub require_lot_match: bool,
}

impl MatchVerifyConfig {
    /// Parses a [`MatchVerifyConfig`] from a station profile JSON value.
    #[must_use]
    pub fn from_profile_json(value: &serde_json::Value) -> Self {
        serde_json::from_value(value.clone()).unwrap_or_default()
    }

    /// Returns `true` when either Pre-Print or Post-Print verification is enabled.
    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.pre_print_enabled || self.post_print_enabled
    }
}

/// Verification stage evaluated by Match & Verify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MatchVerifyPhase {
    /// Raw-material tote scan verified against active Work Order before printing.
    PrePrint,
    /// Printed carton label scan verified against last dispatched print job.
    PostPrint,
}

impl MatchVerifyPhase {
    /// Returns the canonical uppercase string identifier for ledger payloads.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PrePrint => "PRE_PRINT",
            Self::PostPrint => "POST_PRINT",
        }
    }
}

impl Display for MatchVerifyPhase {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Details of an active Match & Verify station lock awaiting supervisor clearance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchVerifyLockInfo {
    /// Verification stage where the mismatch occurred.
    pub phase: MatchVerifyPhase,
    /// Expected GTIN/lot or carton barcode payload.
    pub expected: String,
    /// Actual barcode payload scanned by the operator.
    pub scanned: String,
    /// Human-readable mismatch explanation.
    pub reason: String,
    /// Active operator identifier at the time of the mismatch, if signed in.
    pub operator_id: Option<String>,
    /// Active Work Order identifier at the time of the mismatch, if selected.
    pub work_order_id: Option<String>,
    /// UTC RFC 3339 timestamp when the station was locked.
    pub locked_at: String,
    /// Append-only `print_ledger` sequence reference for `MATCH_VERIFY_FAILED`.
    pub ledger_ref: Option<String>,
}

/// Current Match & Verify gate status embedded in [`StationStateSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Wire DTO exposes independent Pre-Print, Post-Print, and lock status flags"
)]
pub struct MatchVerifyStatus {
    /// Whether Pre-Print raw-material tote verification is enabled on this station.
    #[serde(default)]
    pub pre_print_enabled: bool,
    /// Whether Post-Print carton label verification is enabled on this station.
    #[serde(default)]
    pub post_print_enabled: bool,
    /// Whether the active Work Order has passed Pre-Print verification.
    #[serde(default)]
    pub pre_print_verified: bool,
    /// Whether a freshly printed job is waiting for a Post-Print scan.
    #[serde(default)]
    pub post_print_pending: bool,
    /// Job identifier awaiting Post-Print verification, when pending.
    #[serde(default)]
    pub post_print_job_id: Option<String>,
    /// Whether the station is currently locked by a mismatch.
    #[serde(default)]
    pub locked: bool,
    /// Active lock details when `locked` is `true`.
    #[serde(default)]
    pub lock_info: Option<MatchVerifyLockInfo>,
}

/// Expected barcode fingerprint recorded for a dispatched job awaiting Post-Print scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PostPrintExpected {
    pub(crate) job_id: String,
    pub(crate) gtin: String,
    pub(crate) lot: String,
    pub(crate) sscc: Option<String>,
}

/// Request payload for submitting a barcode scan to Match & Verify.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchVerifyScanRequest {
    /// Raw or normalized barcode payload captured by the USB HID scanner.
    pub payload: String,
    /// Optional explicit phase override; inferred from station state when omitted.
    #[serde(default)]
    pub phase: Option<MatchVerifyPhase>,
}

/// Response returned after evaluating a Match & Verify barcode scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchVerifyScanResponse {
    /// Whether the scanned barcode matched the expected target.
    pub matched: bool,
    /// Whether the station is now locked (true on mismatch).
    pub locked: bool,
    /// Verification stage that was evaluated.
    pub phase: MatchVerifyPhase,
    /// Canonical expected payload description.
    pub expected: String,
    /// Normalized scanned payload evaluated by the server.
    pub scanned: String,
    /// Human-readable verification result message.
    pub message: String,
    /// Ledger sequence reference when `MATCH_VERIFY_FAILED` was sealed.
    pub ledger_ref: Option<String>,
    /// Updated station operational state snapshot.
    pub station_state: StationStateSnapshot,
}

/// Request payload for unlocking a Match & Verify locked station as a supervisor.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct MatchVerifyUnlockRequest {
    /// Supervisor RFID or barcode badge payload.
    #[serde(default)]
    pub badge: Option<String>,
    /// Supervisor gloved keypad PIN.
    #[serde(default)]
    pub pin: Option<String>,
    /// Optional explicit supervisor operator identifier for PIN disambiguation.
    #[serde(default)]
    pub operator_id: Option<String>,
    /// Optional corrective action note recorded in `print_ledger`.
    #[serde(default)]
    pub note: Option<String>,
}

impl Debug for MatchVerifyUnlockRequest {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MatchVerifyUnlockRequest")
            .field("badge", &self.badge.as_ref().map(|_| "[REDACTED]"))
            .field("pin", &self.pin.as_ref().map(|_| "[REDACTED]"))
            .field("operator_id", &self.operator_id)
            .field("note", &self.note)
            .finish()
    }
}

/// Response returned after a supervisor successfully unlocks a locked station.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchVerifyUnlockResponse {
    /// Always `true` when unlock succeeded.
    pub unlocked: bool,
    /// Public summary of the authorizing supervisor.
    pub supervisor: StationOperatorPublic,
    /// Ledger sequence reference for `MATCH_VERIFY_UNLOCKED`.
    pub ledger_ref: String,
    /// Updated station operational state snapshot.
    pub station_state: StationStateSnapshot,
}

/// SSE payload emitted when a Match & Verify mismatch locks a station.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchVerifyLockedEvent {
    /// Locked station identifier.
    pub station_id: String,
    /// Verification phase where the mismatch occurred.
    pub phase: MatchVerifyPhase,
    /// Expected barcode payload.
    pub expected: String,
    /// Scanned barcode payload.
    pub scanned: String,
    /// Human-readable mismatch reason.
    pub reason: String,
    /// Operator identifier at the time of the mismatch, if any.
    pub operator_id: Option<String>,
    /// Active Work Order identifier at the time of the mismatch, if any.
    pub work_order_id: Option<String>,
    /// UTC RFC 3339 lock timestamp.
    pub locked_at: String,
    /// Ledger sequence reference for `MATCH_VERIFY_FAILED`.
    pub ledger_ref: Option<String>,
}

/// SSE payload emitted when a supervisor clears a Match & Verify lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchVerifyClearedEvent {
    /// Unlocked station identifier.
    pub station_id: String,
    /// Authorizing supervisor operator identifier.
    pub supervisor_id: String,
    /// Authorizing supervisor display name.
    pub supervisor_name: String,
    /// UTC RFC 3339 unlock timestamp.
    pub cleared_at: String,
    /// Ledger sequence reference for `MATCH_VERIFY_UNLOCKED`.
    pub ledger_ref: String,
}

/// Parsed fields extracted from a scanned GS1 or plain barcode payload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ParsedScanBarcode {
    normalized_raw: String,
    sscc: Option<String>,
    gtin14: Option<String>,
    lot: Option<String>,
}

/// Formats a canonical expected payload description for audit and operator display.
#[must_use]
pub fn format_expected_payload(gtin: &str, lot: &str, sscc: Option<&str>) -> String {
    if let Some(s) = sscc
        && !s.trim().is_empty()
    {
        return format!("(00){}", s.trim());
    }
    let clean_gtin = normalize_gtin14(gtin);
    let clean_lot = lot.trim();
    match (clean_gtin, clean_lot.is_empty()) {
        (Some(g), false) => format!("(01){g}(10){clean_lot}"),
        (Some(g), true) => format!("(01){g}"),
        (None, false) => clean_lot.to_owned(),
        (None, true) => gtin.trim().to_owned(),
    }
}

/// Evaluates a scanned barcode against expected GTIN, lot, and optional SSCC.
///
/// Supports parenthesized GS1 (`(01)...(10)...`), unparenthesized GS1 with FNC1
/// (`\x1D`) and symbology identifiers (`]C1`, `]d2`), EAN-13, and GTIN-14 payloads.
///
/// # Errors
///
/// Returns a human-readable mismatch reason `String` when the scan does not match.
pub fn evaluate_match_verify_scan(
    raw_scan: &str,
    expected_gtin: &str,
    expected_lot: &str,
    expected_sscc: Option<&str>,
    config: &MatchVerifyConfig,
) -> Result<(), String> {
    let parsed = parse_scan_barcode(raw_scan);
    if parsed.normalized_raw.is_empty() {
        return Err("empty barcode scan payload".to_owned());
    }

    if let Some(exp_sscc) = expected_sscc
        && !exp_sscc.trim().is_empty()
    {
        let target_sscc = exp_sscc.trim();
        let scanned_sscc = parsed
            .sscc
            .as_deref()
            .unwrap_or(parsed.normalized_raw.as_str());
        if scanned_sscc != target_sscc {
            return Err(format!(
                "SSCC mismatch: expected `{target_sscc}`, scanned `{scanned_sscc}`"
            ));
        }
        return Ok(());
    }

    let expected_gtin14 = normalize_gtin14(expected_gtin);
    let trimmed_lot = expected_lot.trim();

    if let Some(exp_g) = expected_gtin14 {
        let Some(scanned_g) = parsed.gtin14.as_deref() else {
            return Err(format!(
                "GTIN mismatch: expected `{exp_g}`, scanned `{}`",
                parsed.normalized_raw
            ));
        };
        if scanned_g != exp_g {
            return Err(format!(
                "GTIN mismatch: expected `{exp_g}`, scanned `{scanned_g}`"
            ));
        }
        if !trimmed_lot.is_empty() {
            if let Some(scanned_lot) = parsed.lot.as_deref() {
                if scanned_lot != trimmed_lot {
                    return Err(format!(
                        "Lot mismatch: expected `{trimmed_lot}`, scanned `{scanned_lot}`"
                    ));
                }
            } else if config.require_lot_match {
                return Err(format!(
                    "Lot missing in scan: expected lot `{trimmed_lot}` (GS1 AI 10)"
                ));
            }
        }
        return Ok(());
    }

    // Fallback when product has no numeric GTIN: match trimmed exact payload or lot
    let fallback_expected = if expected_gtin.trim().is_empty() {
        trimmed_lot
    } else {
        expected_gtin.trim()
    };
    if !fallback_expected.is_empty() && parsed.normalized_raw != fallback_expected {
        return Err(format!(
            "Barcode mismatch: expected `{fallback_expected}`, scanned `{}`",
            parsed.normalized_raw
        ));
    }
    Ok(())
}

/// Normalizes a 13-digit EAN-13 or 14-digit GTIN-14 to a 14-digit GTIN string.
fn normalize_gtin14(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() == 14 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Some(trimmed.to_owned());
    }
    if trimmed.len() == 13 && trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Some(format!("0{trimmed}"));
    }
    None
}

/// Strips ISO/IEC 15424 symbology identifiers and normalizes GS1 group separators.
fn normalize_scan_string(raw: &str) -> String {
    let mut s = raw
        .trim()
        .replace("<GS>", "\x1d")
        .replace("~1", "\x1d")
        .replace(['\r', '\n'], "");
    for prefix in ["]C1", "]d2", "]Q3", "]e0", "]E0"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_owned();
            break;
        }
    }
    s
}

/// Parses parenthesized GS1, unparenthesized GS1, or plain EAN-13/GTIN-14/SSCC-18 scans.
fn parse_scan_barcode(raw: &str) -> ParsedScanBarcode {
    let normalized = normalize_scan_string(raw);
    let mut parsed = ParsedScanBarcode {
        normalized_raw: normalized.clone(),
        sscc: None,
        gtin14: None,
        lot: None,
    };

    if normalized.is_empty() {
        return parsed;
    }

    // Case 1: Parenthesized GS1, e.g. `(01)03760123456789(10)LOT-26-441A`
    if normalized.starts_with('(') {
        parse_parenthesized_gs1(&normalized, &mut parsed);
        return parsed;
    }

    // Case 2: Plain EAN-13 or GTIN-14
    if let Some(gtin14) = normalize_gtin14(&normalized) {
        parsed.gtin14 = Some(gtin14);
        return parsed;
    }

    // Case 3: Plain 18-digit SSCC
    if normalized.len() == 18 && normalized.bytes().all(|b| b.is_ascii_digit()) {
        parsed.sscc = Some(normalized);
        return parsed;
    }

    // Case 4: Unparenthesized GS1 stream, e.g. `010376012345678910LOT-26-441A\x1d17261231`
    parse_unparenthesized_gs1(&normalized, &mut parsed);
    parsed
}

fn parse_parenthesized_gs1(input: &str, out: &mut ParsedScanBarcode) {
    let mut rest = input;
    while let Some(after_open) = rest.strip_prefix('(') {
        let Some((ai, after_close)) = after_open.split_once(')') else {
            break;
        };
        let value_end = after_close.find(['(', '\x1d']).unwrap_or(after_close.len());
        let val = after_close[..value_end].trim();
        match ai {
            "00" if val.len() == 18 => out.sscc = Some(val.to_owned()),
            "01" | "02" => {
                if let Some(g) = normalize_gtin14(val) {
                    out.gtin14 = Some(g);
                }
            }
            "10" if !val.is_empty() => out.lot = Some(val.to_owned()),
            _ => {}
        }
        rest = after_close[value_end..].trim_start_matches('\x1d');
    }
}

fn parse_unparenthesized_gs1(input: &str, out: &mut ParsedScanBarcode) {
    let mut rest = input;
    while !rest.is_empty() {
        rest = rest.trim_start_matches('\x1d');
        if rest.is_empty() {
            break;
        }
        if let Some(after) = rest.strip_prefix("00")
            && after.len() >= 18
            && after.as_bytes()[..18].iter().all(u8::is_ascii_digit)
        {
            out.sscc = Some(after[..18].to_owned());
            rest = &after[18..];
        } else if let Some(after) = rest.strip_prefix("01").or_else(|| rest.strip_prefix("02"))
            && after.len() >= 14
            && after.as_bytes()[..14].iter().all(u8::is_ascii_digit)
        {
            out.gtin14 = Some(after[..14].to_owned());
            rest = &after[14..];
        } else if let Some(after) = rest.strip_prefix("10") {
            let end = after.find('\x1d').unwrap_or(after.len());
            let val = after[..end].trim();
            if !val.is_empty() {
                out.lot = Some(val.to_owned());
            }
            rest = &after[end..];
        } else if (rest.starts_with("11")
            || rest.starts_with("13")
            || rest.starts_with("15")
            || rest.starts_with("17"))
            && rest.len() >= 8
            && rest.as_bytes()[2..8].iter().all(u8::is_ascii_digit)
        {
            rest = &rest[8..];
        } else if rest.starts_with("310")
            && rest.len() >= 10
            && rest.as_bytes()[3..10].iter().all(u8::is_ascii_digit)
        {
            rest = &rest[10..];
        } else {
            // Skip unknown variable-length segment until next FNC1 group separator
            match rest.find('\x1d') {
                Some(idx) => rest = &rest[idx + 1..],
                None => break,
            }
        }
    }
}
