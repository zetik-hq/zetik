//! Zetik Station domain models, validation helpers, and live session state.
//!
//! Covers shop-floor operator records, Air-Gap product catalog items with bounded
//! local reference photographs, active Work Orders (OF), no-code station profiles,
//! and in-memory kiosk runtime state broadcast over SSE.

// Rust guideline compliant 2026-10-09

#![deny(clippy::float_arithmetic)]
#![deny(clippy::float_cmp)]

use std::collections::BTreeMap;
use std::fmt::{Debug, Display, Formatter};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

use crate::auth::{
    DEFAULT_STATION_SESSION_TTL_MS, generate_id, generate_station_session_token,
    hash_station_session_token,
};
use crate::auto_print::AutoPrintPhase;
use crate::error::EdgeError;
use crate::match_verify::{MatchVerifyLockInfo, MatchVerifyStatus, PostPrintExpected};
use crate::scale::ScaleWeightSnapshot;

/// Maximum local Air-Gap product reference photo size (512 KiB).
///
/// Bounded to keep SQLite WAL databases compact and sub-100 ms on shop-floor tablets.
pub const MAX_STATION_PHOTO_BYTES: usize = 512 * 1024;

/// Default canonical controlled reprint reason codes for new station profiles.
pub const DEFAULT_REPRINT_REASONS: &[&str] = &[
    "DAMAGED_LABEL",
    "ROLL_CHANGE",
    "PRINT_DEFECT",
    "PEEL_ERROR",
    "OTHER",
];

/// Shop-floor operator role governing reprint and supervisor unlock permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StationOperatorRole {
    /// Standard shop-floor operator (cannot reprint without supervisor override).
    Operator,
    /// Operator authorized to execute controlled reprints directly.
    OperatorReprint,
    /// Line supervisor authorized to approve reprints and clear Match & Verify locks.
    Supervisor,
}

impl StationOperatorRole {
    /// Returns the canonical database and API string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Operator => "OPERATOR",
            Self::OperatorReprint => "OPERATOR_REPRINT",
            Self::Supervisor => "SUPERVISOR",
        }
    }

    /// Parses a canonical role string from SQLite or JSON input.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when the role string is unknown.
    pub fn parse(raw: &str) -> Result<Self, EdgeError> {
        match raw {
            "OPERATOR" => Ok(Self::Operator),
            "OPERATOR_REPRINT" => Ok(Self::OperatorReprint),
            "SUPERVISOR" => Ok(Self::Supervisor),
            other => Err(EdgeError::BadRequest(format!(
                "unsupported station operator role `{other}`"
            ))),
        }
    }
}

impl Display for StationOperatorRole {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Public non-secret operator summary returned in station state and API responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationOperatorPublic {
    /// Stable operator identifier.
    pub id: String,
    /// Human-readable operator name displayed on the kiosk.
    pub display_name: String,
    /// Assigned shop-floor role.
    pub role: StationOperatorRole,
}

/// Persisted shop-floor operator metadata stored in `station_operators`.
///
/// Badge and PIN hashes are intentionally excluded from this DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationOperatorRecord {
    /// Stable operator identifier.
    pub id: String,
    /// Human-readable operator name.
    pub display_name: String,
    /// Assigned shop-floor role.
    pub role: StationOperatorRole,
    /// Whether this operator is allowed to sign in.
    pub active: bool,
    /// Whether a gloved numeric PIN is configured alongside the badge.
    pub has_pin: bool,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

impl StationOperatorRecord {
    /// Converts this persisted record into a public runtime summary.
    #[must_use]
    pub fn to_public(&self) -> StationOperatorPublic {
        StationOperatorPublic {
            id: self.id.clone(),
            display_name: self.display_name.clone(),
            role: self.role,
        }
    }
}

/// Input payload for creating a shop-floor operator with hashed badge and PIN.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct CreateStationOperatorInput {
    /// Optional caller-chosen operator identifier.
    #[serde(default)]
    pub id: Option<String>,
    /// Human-readable operator display name.
    pub display_name: String,
    /// Raw RFID or barcode badge string (hashed before persistence).
    pub badge: String,
    /// Optional numeric keypad PIN (hashed with random salt before persistence).
    #[serde(default)]
    pub pin: Option<String>,
    /// Assigned shop-floor role (defaults to `OPERATOR`).
    #[serde(default = "default_operator_role")]
    pub role: StationOperatorRole,
    /// Whether the operator account is active (defaults to `true`).
    #[serde(default = "default_true")]
    pub active: bool,
}

impl Debug for CreateStationOperatorInput {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreateStationOperatorInput")
            .field("id", &self.id)
            .field("display_name", &self.display_name)
            .field("badge", &"[REDACTED]")
            .field("pin", &self.pin.as_ref().map(|_| "[REDACTED]"))
            .field("role", &self.role)
            .field("active", &self.active)
            .finish()
    }
}

/// Input payload for updating an existing shop-floor operator.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct UpdateStationOperatorInput {
    /// Updated operator display name.
    pub display_name: String,
    /// Optional replacement badge payload (hashed before persistence).
    #[serde(default)]
    pub badge: Option<String>,
    /// Optional replacement keypad PIN (hashed with fresh salt before persistence).
    #[serde(default)]
    pub pin: Option<String>,
    /// Updated shop-floor role.
    #[serde(default = "default_operator_role")]
    pub role: StationOperatorRole,
    /// Whether the operator account is active.
    #[serde(default = "default_true")]
    pub active: bool,
}

impl Debug for UpdateStationOperatorInput {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateStationOperatorInput")
            .field("display_name", &self.display_name)
            .field("badge", &self.badge.as_ref().map(|_| "[REDACTED]"))
            .field("pin", &self.pin.as_ref().map(|_| "[REDACTED]"))
            .field("role", &self.role)
            .field("active", &self.active)
            .finish()
    }
}

/// Persisted Air-Gap product catalog record stored in `station_products`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationProductRecord {
    /// Stable product identifier.
    pub id: String,
    /// Unique plant SKU code.
    pub sku: String,
    /// Optional GS1 GTIN-14 / EAN-13 code.
    pub gtin: String,
    /// Human-readable product name shown on the kiosk.
    pub name: String,
    /// Optional minimum target net weight in integer milligrams.
    pub min_target_mg: Option<i64>,
    /// Optional maximum target net weight in integer milligrams.
    pub max_target_mg: Option<i64>,
    /// Optional MIME type of the stored reference photograph (`image/webp` or `image/png`).
    pub photo_mime: Option<String>,
    /// Relative local URL serving the reference photograph when present.
    pub photo_url: Option<String>,
    /// Extensible product metadata JSON object.
    pub metadata: serde_json::Value,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Input payload for creating or updating a local Air-Gap product catalog item.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UpsertStationProductInput {
    /// Optional caller-chosen product identifier.
    #[serde(default)]
    pub id: Option<String>,
    /// Unique plant SKU code.
    pub sku: String,
    /// Optional GS1 GTIN code.
    #[serde(default)]
    pub gtin: String,
    /// Human-readable product name.
    pub name: String,
    /// Optional minimum target net weight in integer milligrams.
    #[serde(default)]
    pub min_target_mg: Option<i64>,
    /// Optional maximum target net weight in integer milligrams.
    #[serde(default)]
    pub max_target_mg: Option<i64>,
    /// Optional MIME type (`image/webp` or `image/png`) for `photo_base64`.
    #[serde(default)]
    pub photo_mime: Option<String>,
    /// Optional Base64-encoded reference photograph (`<= 512 KiB` decoded).
    #[serde(default)]
    pub photo_base64: Option<String>,
    /// Extensible product metadata JSON object.
    #[serde(default = "default_json_object")]
    pub metadata: serde_json::Value,
}

/// Binary product reference photograph retrieved from SQLite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StationPhotoAsset {
    /// Validated MIME type (`image/webp` or `image/png`).
    pub mime: String,
    /// Raw photograph bytes (`<= 512 KiB`).
    pub bytes: Vec<u8>,
}

/// Lifecycle status of a shop-floor Work Order (OF).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StationWorkOrderStatus {
    /// Scheduled work order not yet started.
    Queued,
    /// Work order open for shop-floor production.
    Active,
    /// Work order finished.
    Completed,
    /// Work order cancelled.
    Cancelled,
}

impl StationWorkOrderStatus {
    /// Returns the canonical database and API string representation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Active => "ACTIVE",
            Self::Completed => "COMPLETED",
            Self::Cancelled => "CANCELLED",
        }
    }

    /// Parses a work order status string from SQLite or JSON input.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when the status string is unknown.
    pub fn parse(raw: &str) -> Result<Self, EdgeError> {
        match raw {
            "QUEUED" => Ok(Self::Queued),
            "ACTIVE" => Ok(Self::Active),
            "COMPLETED" => Ok(Self::Completed),
            "CANCELLED" => Ok(Self::Cancelled),
            other => Err(EdgeError::BadRequest(format!(
                "unsupported work order status `{other}`"
            ))),
        }
    }
}

/// Persisted Work Order (OF) record stored in `station_work_orders`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationWorkOrderRecord {
    /// Stable work order identifier.
    pub id: String,
    /// Unique shop-floor Work Order (OF) barcode number.
    pub of_number: String,
    /// Linked product identifier in `station_products`.
    pub product_id: String,
    /// Locked production lot number enforced during printing.
    pub locked_lot: String,
    /// Target number of labels for this work order.
    pub target_quantity: i64,
    /// Number of labels printed so far for this work order.
    pub printed_quantity: i64,
    /// Current work order lifecycle status.
    pub status: StationWorkOrderStatus,
    /// Extensible work order metadata JSON object.
    pub metadata: serde_json::Value,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Work Order view enriched with its linked Air-Gap product catalog record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationWorkOrderView {
    /// Underlying work order fields.
    #[serde(flatten)]
    pub work_order: StationWorkOrderRecord,
    /// Linked product metadata including local `photo_url`.
    pub product: StationProductRecord,
}

/// Input payload for creating or updating a shop-floor Work Order (OF).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UpsertStationWorkOrderInput {
    /// Optional caller-chosen work order identifier.
    #[serde(default)]
    pub id: Option<String>,
    /// Unique Work Order (OF) number.
    pub of_number: String,
    /// Referenced product identifier in `station_products`.
    pub product_id: String,
    /// Locked production lot number.
    pub locked_lot: String,
    /// Target label quantity (must be at least `1`).
    #[serde(default = "default_target_quantity")]
    pub target_quantity: i64,
    /// Lifecycle status (defaults to `ACTIVE`).
    #[serde(default = "default_work_order_status")]
    pub status: StationWorkOrderStatus,
    /// Extensible work order metadata JSON object.
    #[serde(default = "default_json_object")]
    pub metadata: serde_json::Value,
}

/// Persisted no-code Zetik Station profile stored in `station_profiles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationProfileRecord {
    /// Stable station profile identifier.
    pub id: String,
    /// Unique station display name.
    pub name: String,
    /// Bound label template identifier.
    pub template_id: String,
    /// Bound high-availability printer pool identifier.
    pub pool_id: String,
    /// Optional bound industrial scale identifier.
    pub scale_id: Option<String>,
    /// JSON configuration for Auto-Print on Stable Weight.
    pub auto_print_config: serde_json::Value,
    /// JSON configuration for Pre/Post-Print Match & Verify.
    pub match_verify_config: serde_json::Value,
    /// Opt-in flag permitting remote scale Tare/Zero commands (defaults to `false`).
    pub allow_remote_tare_zero: bool,
    /// Configured canonical controlled reprint reason codes.
    pub reprint_reasons: Vec<String>,
    /// Optional maximum reprint count allowed per original print job.
    pub max_reprints_per_job: Option<i64>,
    /// Allowed operator-visible template fields for this station.
    pub visible_fields: Vec<String>,
    /// UTC RFC 3339 creation timestamp.
    pub created_at: String,
    /// UTC RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Input payload for creating or updating a Zetik Station profile.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UpsertStationProfileInput {
    /// Optional caller-chosen station profile identifier.
    #[serde(default)]
    pub id: Option<String>,
    /// Unique station display name.
    pub name: String,
    /// Bound label template identifier.
    pub template_id: String,
    /// Bound printer pool identifier.
    pub pool_id: String,
    /// Optional bound industrial scale identifier.
    #[serde(default)]
    pub scale_id: Option<String>,
    /// JSON configuration for Auto-Print on Stable Weight.
    #[serde(default = "default_json_object")]
    pub auto_print_config: serde_json::Value,
    /// JSON configuration for Pre/Post-Print Match & Verify.
    #[serde(default = "default_json_object")]
    pub match_verify_config: serde_json::Value,
    /// Opt-in flag permitting remote scale Tare/Zero commands (defaults to `false`).
    #[serde(default)]
    pub allow_remote_tare_zero: bool,
    /// Optional controlled reprint reason codes (defaults to canonical list).
    #[serde(default = "default_reprint_reasons")]
    pub reprint_reasons: Vec<String>,
    /// Optional maximum reprint count allowed per original job.
    #[serde(default)]
    pub max_reprints_per_job: Option<i64>,
    /// Operator-visible template fields.
    #[serde(default)]
    pub visible_fields: Vec<String>,
}

/// Minimal station summary exposed to the kiosk sign-in selector before login.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationKioskSummary {
    /// Stable station identifier.
    pub id: String,
    /// Human-readable station name.
    pub name: String,
    /// Bound template identifier.
    pub template_id: String,
    /// Bound printer pool identifier.
    pub pool_id: String,
    /// Optional bound scale identifier.
    pub scale_id: Option<String>,
}

/// Live Zetik Station operational snapshot streamed over SSE `station_state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StationStateSnapshot {
    /// Stable station identifier.
    pub station_id: String,
    /// Station display name.
    pub station_name: String,
    /// Bound template identifier.
    pub template_id: String,
    /// Bound printer pool identifier.
    pub pool_id: String,
    /// Optional bound scale identifier.
    pub scale_id: Option<String>,
    /// Currently signed-in shop-floor operator, if any.
    pub active_operator: Option<StationOperatorPublic>,
    /// Currently selected Work Order enriched with product details, if any.
    pub active_work_order: Option<StationWorkOrderView>,
    /// Whether Auto-Print on Stable Weight is currently armed.
    pub auto_print_enabled: bool,
    /// Whether remote scale Tare/Zero commands are permitted on this station.
    #[serde(default)]
    pub allow_remote_tare_zero: bool,
    /// Current server-side Auto-Print on Stable Weight state machine phase.
    #[serde(default)]
    pub weighing_phase: AutoPrintPhase,
    /// Optional operator alert for out-of-tolerance or scale fault states.
    #[serde(default)]
    pub weighing_alert: Option<String>,
    /// Latest live weight reading from the bound scale, if available.
    #[serde(default)]
    pub last_weight: Option<ScaleWeightSnapshot>,
    /// Whether the station is locked by a Match & Verify mismatch.
    pub match_verify_locked: bool,
    /// Detailed Match & Verify Pre-Print, Post-Print, and lock state.
    #[serde(default)]
    pub match_verify: MatchVerifyStatus,
    /// Identifier of the most recently dispatched print job on this station.
    pub last_job_id: Option<String>,
    /// Allowed operator-visible template fields configured on this station profile.
    #[serde(default)]
    pub visible_fields: Vec<String>,
    /// UTC RFC 3339 timestamp of the last runtime state update.
    pub updated_at: String,
}

/// Decodes and validates an optional Base64 product reference photograph.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if the MIME type is unsupported, the Base64
/// payload is malformed, or the decoded size exceeds [`MAX_STATION_PHOTO_BYTES`].
pub(crate) fn decode_station_photo(
    mime: Option<&str>,
    photo_base64: Option<&str>,
) -> Result<Option<(String, Vec<u8>)>, EdgeError> {
    match (mime, photo_base64) {
        (None, None) => Ok(None),
        (Some(_), None) | (None, Some(_)) => Err(EdgeError::BadRequest(
            "both `photo_mime` and `photo_base64` must be supplied together".to_owned(),
        )),
        (Some(raw_mime), Some(raw_b64)) => {
            let normalized_mime = raw_mime.trim().to_ascii_lowercase();
            if normalized_mime != "image/webp" && normalized_mime != "image/png" {
                return Err(EdgeError::BadRequest(format!(
                    "unsupported product photo MIME `{raw_mime}` (expected `image/webp` or `image/png`)"
                )));
            }
            let bytes = decode_standard_base64(raw_b64.trim()).map_err(|msg| {
                EdgeError::BadRequest(format!("invalid base64 product photo: {msg}"))
            })?;
            if bytes.is_empty() {
                return Err(EdgeError::BadRequest(
                    "product photo must not be empty".to_owned(),
                ));
            }
            if bytes.len() > MAX_STATION_PHOTO_BYTES {
                return Err(EdgeError::BadRequest(format!(
                    "product photo exceeds maximum size of {MAX_STATION_PHOTO_BYTES} bytes"
                )));
            }
            Ok(Some((normalized_mime, bytes)))
        }
    }
}

fn decode_base64_char(byte: u8) -> Result<u8, &'static str> {
    match byte {
        b'A'..=b'Z' => Ok(byte - b'A'),
        b'a'..=b'z' => Ok(byte - b'a' + 26),
        b'0'..=b'9' => Ok(byte - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err("invalid base64 character"),
    }
}

fn decode_standard_base64(input: &str) -> Result<Vec<u8>, &'static str> {
    let cleaned: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if !cleaned.len().is_multiple_of(4) {
        return Err("base64 input length must be a multiple of 4");
    }
    let mut out = Vec::with_capacity((cleaned.len() / 4) * 3);
    for chunk in cleaned.as_chunks::<4>().0 {
        let a = decode_base64_char(chunk[0])?;
        let b = decode_base64_char(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = decode_base64_char(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = decode_base64_char(chunk[3])?;
                out.push((c << 6) | d);
            }
        } else if chunk[3] != b'=' {
            return Err("invalid base64 padding");
        }
    }
    Ok(out)
}

/// Active in-memory station operator session bound to a cookie token digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StationSession {
    pub(crate) session_id: String,
    pub(crate) station_id: String,
    pub(crate) operator: StationOperatorPublic,
    pub(crate) expires_at_ms: i64,
}

/// In-memory per-station runtime state owned by `zetik-edge`.
#[derive(Debug, Clone, Default)]
pub(crate) struct StationRuntimeEntry {
    pub(crate) active_operator: Option<StationOperatorPublic>,
    pub(crate) active_work_order_id: Option<String>,
    pub(crate) auto_print_enabled: Option<bool>,
    pub(crate) weighing_phase: AutoPrintPhase,
    pub(crate) weighing_alert: Option<String>,
    pub(crate) last_weight: Option<ScaleWeightSnapshot>,
    pub(crate) match_verify_locked: bool,
    pub(crate) pre_print_verified: bool,
    pub(crate) post_print_pending: bool,
    pub(crate) post_print_expected: Option<PostPrintExpected>,
    pub(crate) match_verify_lock_info: Option<MatchVerifyLockInfo>,
    pub(crate) last_job_id: Option<String>,
    pub(crate) updated_at: String,
}

/// Thread-safe manager for station operator sessions and per-station runtime state.
#[derive(Debug, Default)]
pub(crate) struct StationSessionManager {
    sessions: RwLock<BTreeMap<[u8; 32], StationSession>>,
    runtimes: RwLock<BTreeMap<String, StationRuntimeEntry>>,
}

impl StationSessionManager {
    /// Creates an empty station session and runtime state manager.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Issues a new operator session token and sets the active operator for `station_id`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] if CSPRNG entropy generation fails.
    pub(crate) fn create_session(
        &self,
        station_id: &str,
        operator: StationOperatorPublic,
        now_ms: i64,
        updated_at: String,
    ) -> Result<(String, StationSession), EdgeError> {
        let session_id = generate_id("stsess")?;
        let (raw_token, token_hash) = generate_station_session_token()?;
        let session = StationSession {
            session_id,
            station_id: station_id.to_owned(),
            operator: operator.clone(),
            expires_at_ms: now_ms.saturating_add(DEFAULT_STATION_SESSION_TTL_MS),
        };
        if let Ok(mut guard) = self.sessions.write() {
            guard.retain(|_, s| s.expires_at_ms > now_ms);
            guard.insert(token_hash, session.clone());
        }
        if let Ok(mut guard) = self.runtimes.write() {
            let entry = guard.entry(station_id.to_owned()).or_default();
            entry.active_operator = Some(operator);
            entry.updated_at = updated_at;
        }
        Ok((raw_token, session))
    }

    /// Validates an opaque station session cookie token against active sessions.
    #[must_use]
    pub(crate) fn validate_session(&self, raw_token: &str, now_ms: i64) -> Option<StationSession> {
        let token_hash = hash_station_session_token(raw_token);
        let candidate = self
            .sessions
            .read()
            .ok()
            .and_then(|guard| guard.get(&token_hash).cloned())?;
        if candidate.expires_at_ms <= now_ms {
            if let Ok(mut guard) = self.sessions.write() {
                guard.remove(&token_hash);
            }
            return None;
        }
        Some(candidate)
    }

    /// Revokes a station session token and clears the active operator on `station_id`.
    pub(crate) fn logout_station(
        &self,
        station_id: &str,
        raw_token: Option<&str>,
        updated_at: String,
    ) {
        if let Some(token) = raw_token {
            let token_hash = hash_station_session_token(token);
            if let Ok(mut guard) = self.sessions.write() {
                guard.remove(&token_hash);
            }
        }
        if let Ok(mut guard) = self.runtimes.write() {
            let entry = guard.entry(station_id.to_owned()).or_default();
            entry.active_operator = None;
            entry.updated_at = updated_at;
        }
    }

    /// Sets the active Work Order identifier on `station_id` and resets Pre/Post-Print flags.
    pub(crate) fn set_active_work_order(
        &self,
        station_id: &str,
        work_order_id: Option<String>,
        updated_at: String,
    ) {
        if let Ok(mut guard) = self.runtimes.write() {
            let entry = guard.entry(station_id.to_owned()).or_default();
            entry.active_work_order_id = work_order_id;
            entry.pre_print_verified = false;
            entry.post_print_pending = false;
            entry.post_print_expected = None;
            entry.updated_at = updated_at;
        }
    }

    /// Marks Pre-Print Match & Verify as satisfied for the active Work Order.
    pub(crate) fn mark_pre_print_verified(&self, station_id: &str, updated_at: String) {
        if let Ok(mut guard) = self.runtimes.write() {
            let entry = guard.entry(station_id.to_owned()).or_default();
            entry.pre_print_verified = true;
            entry.updated_at = updated_at;
        }
    }

    /// Arms Post-Print verification for a freshly dispatched print job.
    pub(crate) fn arm_post_print(
        &self,
        station_id: &str,
        expected: PostPrintExpected,
        updated_at: String,
    ) {
        if let Ok(mut guard) = self.runtimes.write() {
            let entry = guard.entry(station_id.to_owned()).or_default();
            entry.post_print_pending = true;
            entry.post_print_expected = Some(expected);
            entry.updated_at = updated_at;
        }
    }

    /// Clears a pending Post-Print verification gate after a matching carton scan.
    pub(crate) fn clear_post_print_pending(&self, station_id: &str, updated_at: String) {
        if let Ok(mut guard) = self.runtimes.write() {
            let entry = guard.entry(station_id.to_owned()).or_default();
            entry.post_print_pending = false;
            entry.post_print_expected = None;
            entry.updated_at = updated_at;
        }
    }

    /// Locks the station server-side following a Match & Verify mismatch.
    pub(crate) fn lock_match_verify(
        &self,
        station_id: &str,
        lock_info: MatchVerifyLockInfo,
        updated_at: String,
    ) {
        if let Ok(mut guard) = self.runtimes.write() {
            let entry = guard.entry(station_id.to_owned()).or_default();
            entry.match_verify_locked = true;
            entry.pre_print_verified = false;
            entry.match_verify_lock_info = Some(lock_info);
            entry.updated_at = updated_at;
        }
    }

    /// Clears an active Match & Verify lock following supervisor authorization.
    pub(crate) fn unlock_match_verify(
        &self,
        station_id: &str,
        updated_at: String,
    ) -> Option<MatchVerifyLockInfo> {
        if let Ok(mut guard) = self.runtimes.write() {
            let entry = guard.entry(station_id.to_owned()).or_default();
            entry.match_verify_locked = false;
            entry.pre_print_verified = false;
            entry.post_print_pending = false;
            entry.post_print_expected = None;
            entry.updated_at = updated_at;
            return entry.match_verify_lock_info.take();
        }
        None
    }

    /// Records the most recent dispatched print job on `station_id`.
    pub(crate) fn record_last_job(&self, station_id: &str, job_id: String, updated_at: String) {
        if let Ok(mut guard) = self.runtimes.write() {
            let entry = guard.entry(station_id.to_owned()).or_default();
            entry.last_job_id = Some(job_id);
            entry.updated_at = updated_at;
        }
    }

    /// Overrides the runtime Auto-Print armed toggle for `station_id`.
    pub(crate) fn set_auto_print_enabled(
        &self,
        station_id: &str,
        enabled: bool,
        updated_at: String,
    ) {
        if let Ok(mut guard) = self.runtimes.write() {
            let entry = guard.entry(station_id.to_owned()).or_default();
            entry.auto_print_enabled = Some(enabled);
            entry.updated_at = updated_at;
        }
    }

    /// Updates the live weighing phase, alert, and latest scale snapshot for `station_id`.
    pub(crate) fn set_weighing_state(
        &self,
        station_id: &str,
        phase: AutoPrintPhase,
        alert: Option<String>,
        last_weight: Option<ScaleWeightSnapshot>,
        updated_at: String,
    ) {
        if let Ok(mut guard) = self.runtimes.write() {
            let entry = guard.entry(station_id.to_owned()).or_default();
            entry.weighing_phase = phase;
            entry.weighing_alert = alert;
            if let Some(weight) = last_weight {
                entry.last_weight = Some(weight);
            }
            entry.updated_at = updated_at;
        }
    }

    /// Returns a cloned copy of the current runtime entry for `station_id`.
    #[must_use]
    pub(crate) fn get_runtime(&self, station_id: &str) -> StationRuntimeEntry {
        self.runtimes
            .read()
            .ok()
            .and_then(|guard| guard.get(station_id).cloned())
            .unwrap_or_default()
    }

    /// Builds a live operational [`StationStateSnapshot`] from `store` and runtime state.
    pub(crate) fn build_state_snapshot(
        &self,
        store: &crate::store::EdgeStore,
        station_id: &str,
    ) -> Result<StationStateSnapshot, EdgeError> {
        let Some(profile) = store.get_station_profile(station_id)? else {
            return Err(EdgeError::NotFound(format!(
                "station `{station_id}` not found"
            )));
        };
        let runtime = self.get_runtime(station_id);
        let active_work_order = if let Some(ref wo_id) = runtime.active_work_order_id {
            store.get_station_work_order(wo_id)?
        } else {
            None
        };
        let updated_at = if runtime.updated_at.is_empty() {
            profile.updated_at.clone()
        } else {
            runtime.updated_at
        };
        let mv_config =
            crate::match_verify::MatchVerifyConfig::from_profile_json(&profile.match_verify_config);
        let match_verify = crate::match_verify::MatchVerifyStatus {
            pre_print_enabled: mv_config.pre_print_enabled,
            post_print_enabled: mv_config.post_print_enabled,
            pre_print_verified: runtime.pre_print_verified,
            post_print_pending: runtime.post_print_pending,
            post_print_job_id: runtime
                .post_print_expected
                .as_ref()
                .map(|exp| exp.job_id.clone()),
            locked: runtime.match_verify_locked,
            lock_info: runtime.match_verify_lock_info,
        };
        let auto_print_cfg =
            crate::auto_print::AutoPrintConfig::from_json_value(&profile.auto_print_config);
        let auto_print_enabled = runtime.auto_print_enabled.unwrap_or(auto_print_cfg.enabled);
        Ok(StationStateSnapshot {
            station_id: profile.id,
            station_name: profile.name,
            template_id: profile.template_id,
            pool_id: profile.pool_id,
            scale_id: profile.scale_id,
            active_operator: runtime.active_operator,
            active_work_order,
            auto_print_enabled,
            allow_remote_tare_zero: profile.allow_remote_tare_zero,
            weighing_phase: runtime.weighing_phase,
            weighing_alert: runtime.weighing_alert,
            last_weight: runtime.last_weight,
            match_verify_locked: runtime.match_verify_locked,
            match_verify,
            last_job_id: runtime.last_job_id,
            visible_fields: profile.visible_fields,
            updated_at,
        })
    }

    /// Validates that Match & Verify gates allow printing on `station_id`.
    pub(crate) fn check_match_verify_print_gate(
        &self,
        store: &crate::store::EdgeStore,
        station_id: &str,
    ) -> Result<(), EdgeError> {
        let Some(profile) = store.get_station_profile(station_id)? else {
            return Err(EdgeError::NotFound(format!(
                "station `{station_id}` not found"
            )));
        };
        let runtime = self.get_runtime(station_id);
        if runtime.match_verify_locked {
            return Err(EdgeError::Conflict(
                "station is locked by Match & Verify until supervisor unlock".to_owned(),
            ));
        }
        let mv_config =
            crate::match_verify::MatchVerifyConfig::from_profile_json(&profile.match_verify_config);
        if mv_config.pre_print_enabled && !runtime.pre_print_verified {
            return Err(EdgeError::Conflict(
                "Pre-Print Match & Verify scan required before printing".to_owned(),
            ));
        }
        if mv_config.post_print_enabled && runtime.post_print_pending {
            return Err(EdgeError::Conflict(
                "Post-Print Match & Verify scan required for previous job before printing"
                    .to_owned(),
            ));
        }
        Ok(())
    }

    /// Arms the Post-Print Match & Verify gate when enabled on `station_id`.
    pub(crate) fn arm_post_print_if_enabled(
        &self,
        store: &crate::store::EdgeStore,
        station_id: &str,
        snapshot: &StationStateSnapshot,
        variables: &serde_json::Value,
        job_id: &str,
        updated_at: String,
    ) -> Result<(), EdgeError> {
        if let Some(profile) = store.get_station_profile(station_id)? {
            let mv_config = crate::match_verify::MatchVerifyConfig::from_profile_json(
                &profile.match_verify_config,
            );
            if mv_config.post_print_enabled {
                let gtin = snapshot
                    .active_work_order
                    .as_ref()
                    .map(|wo| wo.product.gtin.clone())
                    .or_else(|| {
                        variables
                            .get("gtin")
                            .and_then(serde_json::Value::as_str)
                            .map(ToOwned::to_owned)
                    })
                    .unwrap_or_default();
                let lot = snapshot
                    .active_work_order
                    .as_ref()
                    .map(|wo| wo.work_order.locked_lot.clone())
                    .or_else(|| {
                        variables
                            .get("lot")
                            .and_then(serde_json::Value::as_str)
                            .map(ToOwned::to_owned)
                    })
                    .unwrap_or_default();
                let sscc = variables
                    .get("sscc")
                    .and_then(serde_json::Value::as_str)
                    .map(ToOwned::to_owned);
                self.arm_post_print(
                    station_id,
                    PostPrintExpected {
                        job_id: job_id.to_owned(),
                        gtin,
                        lot,
                        sscc,
                    },
                    updated_at,
                );
            }
        }
        Ok(())
    }
}

const fn default_operator_role() -> StationOperatorRole {
    StationOperatorRole::Operator
}

const fn default_true() -> bool {
    true
}

const fn default_target_quantity() -> i64 {
    1
}

const fn default_work_order_status() -> StationWorkOrderStatus {
    StationWorkOrderStatus::Active
}

fn default_json_object() -> serde_json::Value {
    serde_json::json!({})
}

fn default_reprint_reasons() -> Vec<String> {
    DEFAULT_REPRINT_REASONS
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}
