//! Central serial pools, offline collision-free Range Leases, and pool migration handshake.

// Rust guideline compliant 2026-10-09

use std::fmt::{Display, Formatter};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio_postgres::Row;

use crate::error::HubError;
use crate::migrations::{format_unix_secs_rfc3339, now_rfc3339};
use crate::store::{AuthenticatedPrincipal, HubStore, append_audit_in_tx, generate_id, map_pg_err};

/// Default number of serials granted per Range Lease allocation slice.
///
/// Matches Edge `DEFAULT_SSCC_LEASE_BLOCK_SIZE` for offline batch sizing.
pub const DEFAULT_SLICE_SIZE: i64 = 1_000;

/// Default consumption percentage at which Edge nodes asynchronously pre-fetch a standby slice.
///
/// Locked by EPIC 3.1 design decision D7 (`watermark_pct = 70%`).
pub const DEFAULT_WATERMARK_PCT: u8 = 70;

/// Default advisory renewal hint duration in seconds (30 days) for monitoring only.
///
/// Range Leases are never automatically reissued when this advisory timestamp passes.
pub const DEFAULT_LEASE_ADVISORY_TTL_SECS: u64 = 30 * 86_400;

/// Maximum byte length allowed for a serial pool name.
pub const MAX_SERIAL_POOL_NAME_LEN: usize = 128;

/// Maximum byte length allowed for a serial pool prefix.
pub const MAX_SERIAL_PREFIX_LEN: usize = 64;

/// Maximum byte length allowed for an explicit lease close reason.
pub const MAX_CLOSE_REASON_LEN: usize = 256;

/// Minimum GS1 company prefix length in digits for `SSCC_18`.
const SSCC18_MIN_PREFIX_DIGITS: usize = 6;

/// Maximum GS1 company prefix length in digits for `SSCC_18`.
const SSCC18_MAX_PREFIX_DIGITS: usize = 12;

/// Total payload digits in an SSCC-18 before the Modulo-10 check digit (extension + prefix + serial).
const SSCC18_BODY_DIGITS: usize = 17;

/// Maximum 38-bit unsigned serial number permitted by GS1 EPC SGTIN-96 (`2^38 - 1`).
const SGTIN96_MAX_SERIAL: i64 = (1_i64 << 38) - 1;

/// Supported industrial serial numbering schemes managed by `zetik-hub`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SerialScheme {
    /// GS1 Serial Shipping Container Code (18 digits, Modulo-10 check digit).
    #[serde(rename = "SSCC_18")]
    Sscc18,
    /// GS1 EPC SGTIN-96 (38-bit unsigned serial space).
    #[serde(rename = "SGTIN_96")]
    Sgtin96,
    /// Generic monotonic numeric serial counter.
    #[serde(rename = "GENERIC_NUMERIC")]
    GenericNumeric,
    /// Digital Product Passport (DPP) monotonic numeric serial scheme.
    #[serde(rename = "DPP_NUMERIC")]
    DppNumeric,
}

impl SerialScheme {
    /// Canonical database and API string representation of this scheme.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sscc18 => "SSCC_18",
            Self::Sgtin96 => "SGTIN_96",
            Self::GenericNumeric => "GENERIC_NUMERIC",
            Self::DppNumeric => "DPP_NUMERIC",
        }
    }

    /// Parses a canonical serial scheme string.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `value` is not a supported scheme.
    pub fn parse(value: &str) -> Result<Self, HubError> {
        match value {
            "SSCC_18" => Ok(Self::Sscc18),
            "SGTIN_96" => Ok(Self::Sgtin96),
            "GENERIC_NUMERIC" => Ok(Self::GenericNumeric),
            "DPP_NUMERIC" => Ok(Self::DppNumeric),
            other => Err(HubError::InvalidInput(format!(
                "unknown serial scheme: {other}"
            ))),
        }
    }
}

impl Display for SerialScheme {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle state of an allocated Range Lease.
///
/// Unreturned leases remain `Active` indefinitely and are never automatically expired or reissued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SerialLeaseStatus {
    /// Lease is exclusively held by an Edge node and may be used offline.
    Active,
    /// Edge node explicitly confirmed all serials in the slice were consumed.
    Exhausted,
    /// Edge node explicitly returned the lease with its final cursor for auditability.
    Released,
}

impl SerialLeaseStatus {
    /// Canonical database and API string representation of this status.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Exhausted => "EXHAUSTED",
            Self::Released => "RELEASED",
        }
    }

    /// Parses a canonical lease status string.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] if `value` is not a recognized lease status.
    pub fn parse(value: &str) -> Result<Self, HubError> {
        match value {
            "ACTIVE" => Ok(Self::Active),
            "EXHAUSTED" => Ok(Self::Exhausted),
            "RELEASED" => Ok(Self::Released),
            other => Err(HubError::InvalidInput(format!(
                "unknown serial lease status: {other}"
            ))),
        }
    }
}

impl Display for SerialLeaseStatus {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Explicit terminal disposition reported when closing an active Range Lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CloseLeaseDisposition {
    /// Edge node explicitly returned the lease before consuming the full slice.
    Released,
    /// Edge node explicitly reported full consumption of the slice.
    Exhausted,
}

impl CloseLeaseDisposition {
    /// Maps this disposition to its canonical [`SerialLeaseStatus`].
    #[must_use]
    pub const fn as_status(self) -> SerialLeaseStatus {
        match self {
            Self::Released => SerialLeaseStatus::Released,
            Self::Exhausted => SerialLeaseStatus::Exhausted,
        }
    }
}

/// Centrally governed serial number pool scoped to a tenant and optional site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerialPoolRecord {
    /// Unique serial pool identifier.
    pub id: String,
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Optional owning site identifier (`None` for tenant-wide pools).
    pub site_id: Option<String>,
    /// Pool name unique within the tenant.
    pub name: String,
    /// Serial numbering scheme enforced on this pool.
    pub scheme: SerialScheme,
    /// Optional scheme prefix (for example, GS1 company prefix).
    pub prefix: String,
    /// Inclusive lower bound of the pool serial space.
    pub min_value: i64,
    /// Next unallocated serial value (monotonically non-decreasing).
    pub next_value: i64,
    /// Inclusive upper bound of the pool serial space.
    pub max_value: i64,
    /// Positive stride between consecutive serial values.
    pub step: i64,
    /// Default number of serials granted per Range Lease slice.
    pub default_slice_size: i64,
    /// Pre-fetch trigger threshold percentage (`1..=99`, default `70`).
    pub watermark_pct: u8,
    /// Remaining-serial alert threshold for operator monitoring.
    pub low_watermark: i64,
    /// RFC 3339 creation timestamp.
    pub created_at: String,
    /// RFC 3339 last update timestamp.
    pub updated_at: String,
}

/// Request payload to create a centrally governed serial pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSerialPoolRequest {
    /// Optional site identifier within the tenant (`None` for tenant-wide pool).
    pub site_id: Option<String>,
    /// Pool name unique within the tenant.
    pub name: String,
    /// Serial numbering scheme (`SSCC_18`, `SGTIN_96`, `GENERIC_NUMERIC`, or `DPP_NUMERIC`).
    pub scheme: SerialScheme,
    /// Optional scheme prefix (6..=12 ASCII digits for `SSCC_18`).
    pub prefix: Option<String>,
    /// Optional inclusive lower bound (defaults to `1`).
    pub min_value: Option<i64>,
    /// Inclusive upper bound of the serial space.
    pub max_value: i64,
    /// Optional positive increment step (defaults to `1`).
    pub step: Option<i64>,
    /// Optional default slice size per Range Lease (defaults to `1000`).
    pub default_slice_size: Option<i64>,
    /// Optional pre-fetch watermark percentage `1..=99` (defaults to `70`).
    pub watermark_pct: Option<u8>,
    /// Optional low-watermark alert count (defaults to `0`).
    pub low_watermark: Option<i64>,
}

/// Exclusive non-overlapping `[range_start, range_end]` slice leased to an Edge node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerialLeaseRecord {
    /// Unique Range Lease identifier.
    pub id: String,
    /// Parent serial pool identifier.
    pub pool_id: String,
    /// Edge node holding exclusive rights to this slice.
    pub edge_node_id: String,
    /// Inclusive first serial in the leased slice.
    pub range_start: i64,
    /// Inclusive last serial in the leased slice.
    pub range_end: i64,
    /// Next unconsumed serial cursor recorded for this lease.
    pub cursor: i64,
    /// Number of serials confirmed consumed within this lease.
    pub consumed_count: i64,
    /// RFC 3339 timestamp when this slice was allocated.
    pub leased_at: String,
    /// Advisory RFC 3339 renewal hint timestamp (never triggers reissuance).
    pub expires_at: String,
    /// Current lifecycle status (`ACTIVE`, `EXHAUSTED`, or `RELEASED`).
    pub status: SerialLeaseStatus,
    /// RFC 3339 timestamp when explicitly returned or exhausted, if closed.
    pub closed_at: Option<String>,
    /// Optional audit reason recorded on explicit return or exhaustion.
    pub close_reason: Option<String>,
}

/// Request payload to allocate an exclusive Range Lease from a serial pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllocateSerialLeaseRequest {
    /// Target Edge node receiving exclusive ownership of the slice.
    pub edge_node_id: String,
    /// Optional slice size override (defaults to the pool's `default_slice_size`).
    pub slice_size: Option<i64>,
    /// Optional advisory renewal hint TTL in seconds (never reissues on expiry).
    pub advisory_ttl_secs: Option<u64>,
}

/// Request payload to explicitly return or exhaust an active Range Lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseSerialLeaseRequest {
    /// Terminal disposition (`RELEASED` or `EXHAUSTED`).
    pub disposition: CloseLeaseDisposition,
    /// Final next-unconsumed cursor (`range_start..=range_end + step`, defaults on `EXHAUSTED`).
    pub final_cursor: Option<i64>,
    /// Optional operator or Edge audit reason.
    pub reason: Option<String>,
}

/// Request payload for a standalone Edge pool migration handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrateStandalonePoolRequest {
    /// Enrolling Edge node migrating its pre-existing standalone serial pool.
    pub edge_node_id: String,
    /// Highest serial value already printed or reserved standalone by the Edge node.
    pub high_water_mark: i64,
    /// Optional slice size for the first Hub-managed Range Lease.
    pub initial_slice_size: Option<i64>,
    /// Optional advisory renewal hint TTL in seconds for the initial lease.
    pub advisory_ttl_secs: Option<u64>,
}

/// Audit record of one standalone Edge pool high-water mark migration handshake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerialPoolMigrationRecord {
    /// Unique migration record identifier.
    pub id: String,
    /// Target central serial pool identifier.
    pub pool_id: String,
    /// Migrated Edge node identifier.
    pub edge_node_id: String,
    /// High-water mark reported by the standalone Edge node.
    pub reported_high_water_mark: i64,
    /// Pool `next_value` immediately before applying the high-water mark.
    pub pool_next_value_before: i64,
    /// Pool `next_value` immediately after allocating the initial Hub-managed slice.
    pub pool_next_value_after: i64,
    /// Identifier of the first Hub-managed Range Lease issued after the handshake.
    pub initial_lease_id: String,
    /// RFC 3339 timestamp when the migration handshake committed.
    pub migrated_at: String,
}

/// Response returned after atomically migrating a standalone Edge serial pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrateStandalonePoolResponse {
    /// Recorded high-water mark migration audit entry.
    pub migration: SerialPoolMigrationRecord,
    /// First Hub-managed Range Lease allocated strictly above the high-water mark.
    pub initial_lease: SerialLeaseRecord,
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_u64, |d| d.as_secs())
}

fn actor_kind(actor: &AuthenticatedPrincipal) -> &'static str {
    if actor.is_break_glass {
        "BREAK_GLASS"
    } else {
        "USER"
    }
}

struct ValidatedPoolParams<'a> {
    name: &'a str,
    prefix: &'a str,
    min_value: i64,
    max_value: i64,
    step: i64,
    default_slice_size: i64,
    watermark_pct: u8,
    low_watermark: i64,
}

fn validate_create_pool(
    req: &CreateSerialPoolRequest,
) -> Result<ValidatedPoolParams<'_>, HubError> {
    let name = req.name.trim();
    if name.is_empty() || name.len() > MAX_SERIAL_POOL_NAME_LEN {
        return Err(HubError::InvalidInput(format!(
            "serial pool name must be 1..={MAX_SERIAL_POOL_NAME_LEN} bytes"
        )));
    }

    let prefix = req.prefix.as_deref().unwrap_or("").trim();
    if prefix.len() > MAX_SERIAL_PREFIX_LEN {
        return Err(HubError::InvalidInput(format!(
            "serial pool prefix must be at most {MAX_SERIAL_PREFIX_LEN} bytes"
        )));
    }

    let min_value = req.min_value.unwrap_or(1);
    let step = req.step.unwrap_or(1);
    let default_slice_size = req.default_slice_size.unwrap_or(DEFAULT_SLICE_SIZE);
    let watermark_pct = req.watermark_pct.unwrap_or(DEFAULT_WATERMARK_PCT);
    let low_watermark = req.low_watermark.unwrap_or(0);

    if min_value < 0 {
        return Err(HubError::InvalidInput(
            "serial pool min_value must be non-negative".to_owned(),
        ));
    }
    if step <= 0 {
        return Err(HubError::InvalidInput(
            "serial pool step must be positive".to_owned(),
        ));
    }
    if req.max_value < min_value {
        return Err(HubError::InvalidInput(
            "serial pool max_value must be >= min_value".to_owned(),
        ));
    }
    if req.max_value > i64::MAX - step {
        return Err(HubError::InvalidInput(
            "serial pool max_value must leave room for next_value + step without i64 overflow"
                .to_owned(),
        ));
    }
    if default_slice_size <= 0 {
        return Err(HubError::InvalidInput(
            "serial pool default_slice_size must be positive".to_owned(),
        ));
    }
    if !(1..=99).contains(&watermark_pct) {
        return Err(HubError::InvalidInput(
            "serial pool watermark_pct must be between 1 and 99".to_owned(),
        ));
    }
    if low_watermark < 0 {
        return Err(HubError::InvalidInput(
            "serial pool low_watermark must be non-negative".to_owned(),
        ));
    }

    match req.scheme {
        SerialScheme::Sscc18 => {
            if !(SSCC18_MIN_PREFIX_DIGITS..=SSCC18_MAX_PREFIX_DIGITS).contains(&prefix.len())
                || !prefix.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(HubError::InvalidInput(format!(
                    "SSCC_18 prefix must be {SSCC18_MIN_PREFIX_DIGITS}..={SSCC18_MAX_PREFIX_DIGITS} ASCII digits"
                )));
            }
            let serial_digits = SSCC18_BODY_DIGITS.saturating_sub(prefix.len());
            let digits_u32 = u32::try_from(serial_digits).map_err(|_| {
                HubError::Internal("SSCC_18 serial digit width overflow".to_owned())
            })?;
            let max_allowed = 10_i64
                .checked_pow(digits_u32)
                .and_then(|v| v.checked_sub(1))
                .ok_or_else(|| {
                    HubError::Internal("SSCC_18 maximum serial calculation overflow".to_owned())
                })?;
            if req.max_value > max_allowed {
                return Err(HubError::InvalidInput(format!(
                    "SSCC_18 max_value {} exceeds {max_allowed} for {}-digit prefix",
                    req.max_value,
                    prefix.len()
                )));
            }
        }
        SerialScheme::Sgtin96 => {
            if req.max_value > SGTIN96_MAX_SERIAL {
                return Err(HubError::InvalidInput(format!(
                    "SGTIN_96 max_value {} exceeds 38-bit limit {SGTIN96_MAX_SERIAL}",
                    req.max_value
                )));
            }
        }
        SerialScheme::GenericNumeric | SerialScheme::DppNumeric => {}
    }

    Ok(ValidatedPoolParams {
        name,
        prefix,
        min_value,
        max_value: req.max_value,
        step,
        default_slice_size,
        watermark_pct,
        low_watermark,
    })
}

/// Computes `(range_start, range_end, new_next_value)` for a slice request, clamping to `max_value`.
fn compute_slice(
    start_value: i64,
    max_value: i64,
    step: i64,
    requested_slice_size: i64,
) -> Result<(i64, i64, i64), HubError> {
    if requested_slice_size <= 0 {
        return Err(HubError::InvalidInput(
            "slice_size must be positive".to_owned(),
        ));
    }
    if start_value > max_value {
        return Err(HubError::Conflict("serial pool is exhausted".to_owned()));
    }
    let span = max_value
        .checked_sub(start_value)
        .ok_or_else(|| HubError::Internal("serial pool span underflow".to_owned()))?;
    let available = (span / step)
        .checked_add(1)
        .ok_or_else(|| HubError::Internal("serial pool capacity overflow".to_owned()))?;
    let granted = requested_slice_size.min(available);
    let range_span = (granted - 1)
        .checked_mul(step)
        .ok_or_else(|| HubError::Internal("serial lease range span overflow".to_owned()))?;
    let range_end = start_value
        .checked_add(range_span)
        .ok_or_else(|| HubError::Internal("serial lease range_end overflow".to_owned()))?;
    let new_next_value = range_end
        .checked_add(step)
        .ok_or_else(|| HubError::Internal("serial pool next_value overflow".to_owned()))?;
    Ok((start_value, range_end, new_next_value))
}

/// Aligns the first serial strictly above `high_water_mark` onto the pool's `min_value + k * step` grid.
fn align_above_high_water_mark(
    min_value: i64,
    step: i64,
    high_water_mark: i64,
) -> Result<i64, HubError> {
    let min_next = high_water_mark
        .checked_add(1)
        .ok_or_else(|| HubError::InvalidInput("high_water_mark overflow".to_owned()))?;
    if min_next <= min_value {
        return Ok(min_value);
    }
    let offset = min_next
        .checked_sub(min_value)
        .ok_or_else(|| HubError::Internal("high-water mark alignment underflow".to_owned()))?;
    let rem = offset % step;
    if rem == 0 {
        Ok(min_next)
    } else {
        min_next
            .checked_add(step - rem)
            .ok_or_else(|| HubError::InvalidInput("high_water_mark alignment overflow".to_owned()))
    }
}

fn map_pool_row(row: &Row) -> Result<SerialPoolRecord, HubError> {
    let scheme_raw: String = row.get(4);
    let wm_i16: i16 = row.get(11);
    let watermark_pct = u8::try_from(wm_i16)
        .map_err(|_| HubError::Internal(format!("invalid watermark_pct in database: {wm_i16}")))?;
    Ok(SerialPoolRecord {
        id: row.get(0),
        tenant_id: row.get(1),
        site_id: row.get(2),
        name: row.get(3),
        scheme: SerialScheme::parse(&scheme_raw)?,
        prefix: row.get(5),
        min_value: row.get(6),
        next_value: row.get(7),
        max_value: row.get(8),
        step: row.get(9),
        default_slice_size: row.get(10),
        watermark_pct,
        low_watermark: row.get(12),
        created_at: row.get(13),
        updated_at: row.get(14),
    })
}

fn map_lease_row(row: &Row) -> Result<SerialLeaseRecord, HubError> {
    let status_raw: String = row.get(9);
    Ok(SerialLeaseRecord {
        id: row.get(0),
        pool_id: row.get(1),
        edge_node_id: row.get(2),
        range_start: row.get(3),
        range_end: row.get(4),
        cursor: row.get(5),
        consumed_count: row.get(6),
        leased_at: row.get(7),
        expires_at: row.get(8),
        status: SerialLeaseStatus::parse(&status_raw)?,
        closed_at: row.get(10),
        close_reason: row.get(11),
    })
}

fn map_migration_row(row: &Row) -> SerialPoolMigrationRecord {
    SerialPoolMigrationRecord {
        id: row.get(0),
        pool_id: row.get(1),
        edge_node_id: row.get(2),
        reported_high_water_mark: row.get(3),
        pool_next_value_before: row.get(4),
        pool_next_value_after: row.get(5),
        initial_lease_id: row.get(6),
        migrated_at: row.get(7),
    }
}

async fn lock_serial_pool_for_update(
    tx: &tokio_postgres::Transaction<'_>,
    pool_id: &str,
) -> Result<SerialPoolRecord, HubError> {
    let pool_row = tx
        .query_opt(
            "SELECT id, tenant_id, site_id, name, scheme, prefix,
                    min_value, next_value, max_value, step,
                    default_slice_size, watermark_pct, low_watermark,
                    created_at, updated_at
             FROM serial_pools
             WHERE id = $1
             FOR UPDATE",
            &[&pool_id],
        )
        .await
        .map_err(map_pg_err)?
        .ok_or_else(|| HubError::NotFound(format!("serial pool `{pool_id}` not found")))?;
    map_pool_row(&pool_row)
}

#[expect(
    clippy::too_many_arguments,
    reason = "lease insertion helper carries explicit pool, node, range, and timestamp fields"
)]
async fn insert_serial_lease_in_tx(
    tx: &tokio_postgres::Transaction<'_>,
    pool_id: &str,
    edge_node_id: &str,
    range_start: i64,
    range_end: i64,
    new_next_value: i64,
    leased_at: &str,
    expires_at: &str,
) -> Result<SerialLeaseRecord, HubError> {
    tx.execute(
        "UPDATE serial_pools SET next_value = $1, updated_at = $2 WHERE id = $3",
        &[&new_next_value, &leased_at, &pool_id],
    )
    .await
    .map_err(map_pg_err)?;

    let lease_id = generate_id("slease")?;
    tx.execute(
        "INSERT INTO serial_leases (
            id, pool_id, edge_node_id, range_start, range_end, cursor,
            consumed_count, leased_at, expires_at, status, closed_at, close_reason
         ) VALUES ($1, $2, $3, $4, $5, $4, 0, $6, $7, 'ACTIVE', NULL, NULL)",
        &[
            &lease_id,
            &pool_id,
            &edge_node_id,
            &range_start,
            &range_end,
            &leased_at,
            &expires_at,
        ],
    )
    .await
    .map_err(map_pg_err)?;

    Ok(SerialLeaseRecord {
        id: lease_id,
        pool_id: pool_id.to_owned(),
        edge_node_id: edge_node_id.to_owned(),
        range_start,
        range_end,
        cursor: range_start,
        consumed_count: 0,
        leased_at: leased_at.to_owned(),
        expires_at: expires_at.to_owned(),
        status: SerialLeaseStatus::Active,
        closed_at: None,
        close_reason: None,
    })
}

fn resolve_close_cursor(
    lease: &SerialLeaseRecord,
    step: i64,
    req: &CloseSerialLeaseRequest,
) -> Result<(i64, i64), HubError> {
    if lease.status != SerialLeaseStatus::Active {
        return Err(HubError::Conflict(format!(
            "serial lease `{}` is already closed with status {}",
            lease.id, lease.status
        )));
    }
    let max_cursor = lease
        .range_end
        .checked_add(step)
        .ok_or_else(|| HubError::Internal("serial lease max_cursor overflow".to_owned()))?;
    let final_cursor = match (req.disposition, req.final_cursor) {
        (CloseLeaseDisposition::Exhausted, None) => max_cursor,
        (CloseLeaseDisposition::Exhausted | CloseLeaseDisposition::Released, Some(c)) => c,
        (CloseLeaseDisposition::Released, None) => {
            return Err(HubError::InvalidInput(
                "final_cursor is required when releasing a serial lease".to_owned(),
            ));
        }
    };
    if final_cursor < lease.cursor || final_cursor < lease.range_start || final_cursor > max_cursor
    {
        return Err(HubError::InvalidInput(format!(
            "final_cursor {final_cursor} must be within {}..={max_cursor}",
            lease.cursor
        )));
    }
    if (final_cursor - lease.range_start) % step != 0 {
        return Err(HubError::InvalidInput(format!(
            "final_cursor {final_cursor} is not aligned with pool step {step}"
        )));
    }
    let consumed_count = (final_cursor - lease.range_start) / step;
    Ok((final_cursor, consumed_count))
}

async fn insert_migration_record_in_tx(
    tx: &tokio_postgres::Transaction<'_>,
    pool: &SerialPoolRecord,
    edge_node_id: &str,
    reported_high_water_mark: i64,
    new_next_value: i64,
    initial_lease: &SerialLeaseRecord,
    migrated_at: &str,
) -> Result<SerialPoolMigrationRecord, HubError> {
    let migration_id = generate_id("smig")?;
    tx.execute(
        "INSERT INTO serial_pool_migrations (
            id, pool_id, edge_node_id, reported_high_water_mark,
            pool_next_value_before, pool_next_value_after,
            initial_lease_id, migrated_at
         ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        &[
            &migration_id,
            &pool.id,
            &edge_node_id,
            &reported_high_water_mark,
            &pool.next_value,
            &new_next_value,
            &initial_lease.id,
            &migrated_at,
        ],
    )
    .await
    .map_err(map_pg_err)?;

    Ok(SerialPoolMigrationRecord {
        id: migration_id,
        pool_id: pool.id.clone(),
        edge_node_id: edge_node_id.to_owned(),
        reported_high_water_mark,
        pool_next_value_before: pool.next_value,
        pool_next_value_after: new_next_value,
        initial_lease_id: initial_lease.id.clone(),
        migrated_at: migrated_at.to_owned(),
    })
}

async fn verify_edge_node_in_pool_scope(
    tx: &tokio_postgres::Transaction<'_>,
    pool: &SerialPoolRecord,
    edge_node_id: &str,
) -> Result<(String, Option<String>), HubError> {
    let row = tx
        .query_opt(
            "SELECT tenant_id, site_id, line_id, status FROM edge_nodes WHERE id = $1",
            &[&edge_node_id],
        )
        .await
        .map_err(map_pg_err)?
        .ok_or_else(|| HubError::NotFound(format!("edge node `{edge_node_id}` not found")))?;

    let node_tenant_id: String = row.get(0);
    let node_site_id: String = row.get(1);
    let node_line_id: Option<String> = row.get(2);
    let node_status: String = row.get(3);

    if node_tenant_id != pool.tenant_id {
        return Err(HubError::InvalidInput(format!(
            "edge node `{edge_node_id}` does not belong to pool tenant `{}`",
            pool.tenant_id
        )));
    }
    if let Some(pool_site_id) = pool.site_id.as_deref()
        && node_site_id != pool_site_id
    {
        return Err(HubError::InvalidInput(format!(
            "edge node `{edge_node_id}` belongs to site `{node_site_id}`, not pool site `{pool_site_id}`"
        )));
    }
    if node_status == "REVOKED" {
        return Err(HubError::Forbidden(format!(
            "edge node `{edge_node_id}` is revoked and cannot receive Range Leases"
        )));
    }
    Ok((node_site_id, node_line_id))
}

impl HubStore {
    /// Creates a centrally governed serial pool under `tenant_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for invalid bounds, prefix, scheme, or watermark,
    /// [`HubError::NotFound`] if the tenant or site does not exist, [`HubError::Conflict`]
    /// for duplicate pool names, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn create_serial_pool(
        &self,
        actor: &AuthenticatedPrincipal,
        tenant_id: &str,
        req: &CreateSerialPoolRequest,
    ) -> Result<SerialPoolRecord, HubError> {
        let params = validate_create_pool(req)?;

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin create_serial_pool tx: {err}")))?;

        if let Some(site_id) = req.site_id.as_deref() {
            let site_row = tx
                .query_opt("SELECT tenant_id FROM sites WHERE id = $1", &[&site_id])
                .await
                .map_err(map_pg_err)?
                .ok_or_else(|| HubError::NotFound(format!("site `{site_id}` not found")))?;
            let site_tenant_id: String = site_row.get(0);
            if site_tenant_id != tenant_id {
                return Err(HubError::InvalidInput(format!(
                    "site `{site_id}` does not belong to tenant `{tenant_id}`"
                )));
            }
        }

        let id = generate_id("spool")?;
        let now = now_rfc3339();
        let scheme_str = req.scheme.as_str();
        let watermark_i16 = i16::from(params.watermark_pct);

        tx.execute(
            "INSERT INTO serial_pools (
                id, tenant_id, site_id, name, scheme, prefix,
                min_value, next_value, max_value, step,
                default_slice_size, watermark_pct, low_watermark,
                created_at, updated_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $7, $8, $9, $10, $11, $12, $13, $13)",
            &[
                &id,
                &tenant_id,
                &req.site_id,
                &params.name,
                &scheme_str,
                &params.prefix,
                &params.min_value,
                &params.max_value,
                &params.step,
                &params.default_slice_size,
                &watermark_i16,
                &params.low_watermark,
                &now,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        let payload = serde_json::json!({
            "action": "create_serial_pool",
            "pool_id": id,
            "name": params.name,
            "scheme": scheme_str,
            "min_value": params.min_value,
            "max_value": params.max_value,
            "default_slice_size": params.default_slice_size,
            "watermark_pct": params.watermark_pct,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "SERIAL_POOL_CREATED",
            &actor.user_id,
            actor_kind(actor),
            &payload,
            Some(tenant_id),
            req.site_id.as_deref(),
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit create_serial_pool tx: {err}")))?;

        Ok(SerialPoolRecord {
            id,
            tenant_id: tenant_id.to_owned(),
            site_id: req.site_id.clone(),
            name: params.name.to_owned(),
            scheme: req.scheme,
            prefix: params.prefix.to_owned(),
            min_value: params.min_value,
            next_value: params.min_value,
            max_value: params.max_value,
            step: params.step,
            default_slice_size: params.default_slice_size,
            watermark_pct: params.watermark_pct,
            low_watermark: params.low_watermark,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    /// Lists all serial pools belonging to `tenant_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_serial_pools(
        &self,
        tenant_id: &str,
    ) -> Result<Vec<SerialPoolRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, tenant_id, site_id, name, scheme, prefix,
                        min_value, next_value, max_value, step,
                        default_slice_size, watermark_pct, low_watermark,
                        created_at, updated_at
                 FROM serial_pools
                 WHERE tenant_id = $1
                 ORDER BY created_at, id",
                &[&tenant_id],
            )
            .await
            .map_err(map_pg_err)?;

        rows.iter().map(map_pool_row).collect()
    }

    /// Fetches a single serial pool by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if no pool exists with `pool_id`, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn get_serial_pool(&self, pool_id: &str) -> Result<SerialPoolRecord, HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT id, tenant_id, site_id, name, scheme, prefix,
                        min_value, next_value, max_value, step,
                        default_slice_size, watermark_pct, low_watermark,
                        created_at, updated_at
                 FROM serial_pools
                 WHERE id = $1",
                &[&pool_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("serial pool `{pool_id}` not found")))?;

        map_pool_row(&row)
    }

    /// Atomically allocates a disjoint Range Lease from `pool_id` using current UTC time.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for invalid slice parameters or cross-scope nodes,
    /// [`HubError::NotFound`] if the pool or edge node does not exist, [`HubError::Conflict`]
    /// if the pool is exhausted, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn allocate_serial_lease(
        &self,
        actor: &AuthenticatedPrincipal,
        pool_id: &str,
        req: &AllocateSerialLeaseRequest,
    ) -> Result<SerialLeaseRecord, HubError> {
        self.allocate_serial_lease_at(actor, pool_id, req, current_unix_secs())
            .await
    }

    /// Atomically allocates a disjoint Range Lease from `pool_id` at `now_unix_secs`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for invalid slice parameters or cross-scope nodes,
    /// [`HubError::NotFound`] if the pool or edge node does not exist, [`HubError::Conflict`]
    /// if the pool is exhausted, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn allocate_serial_lease_at(
        &self,
        actor: &AuthenticatedPrincipal,
        pool_id: &str,
        req: &AllocateSerialLeaseRequest,
        now_unix_secs: u64,
    ) -> Result<SerialLeaseRecord, HubError> {
        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin allocate_serial_lease tx: {err}")))?;

        let pool = lock_serial_pool_for_update(&tx, pool_id).await?;
        let (node_site_id, node_line_id) =
            verify_edge_node_in_pool_scope(&tx, &pool, &req.edge_node_id).await?;

        let slice_size = req.slice_size.unwrap_or(pool.default_slice_size);
        let (range_start, range_end, new_next_value) =
            compute_slice(pool.next_value, pool.max_value, pool.step, slice_size)?;

        let leased_at = format_unix_secs_rfc3339(now_unix_secs);
        let ttl_secs = req
            .advisory_ttl_secs
            .unwrap_or(DEFAULT_LEASE_ADVISORY_TTL_SECS);
        let expires_at = format_unix_secs_rfc3339(now_unix_secs.saturating_add(ttl_secs));

        let lease = insert_serial_lease_in_tx(
            &tx,
            &pool.id,
            &req.edge_node_id,
            range_start,
            range_end,
            new_next_value,
            &leased_at,
            &expires_at,
        )
        .await?;

        let payload = serde_json::json!({
            "action": "allocate_serial_lease",
            "lease_id": lease.id,
            "pool_id": pool.id,
            "edge_node_id": req.edge_node_id,
            "range_start": range_start,
            "range_end": range_end,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "SERIAL_LEASE_ALLOCATED",
            &actor.user_id,
            actor_kind(actor),
            &payload,
            Some(&pool.tenant_id),
            Some(&node_site_id),
            node_line_id.as_deref(),
        )
        .await?;

        let _ = tx
            .query_one(
                "INSERT INTO lease_sync_log (edge_node_id, lease_id, created_at)
                 VALUES ($1, $2, $3)
                 RETURNING sync_seq",
                &[&req.edge_node_id, &lease.id, &lease.leased_at],
            )
            .await
            .map_err(map_pg_err)?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit allocate_serial_lease tx: {err}")))?;

        let _ = self
            .sync_events
            .send(crate::store::HubSyncEvent::LeaseAllocated {
                edge_node_id: req.edge_node_id.clone(),
            });

        Ok(lease)
    }

    /// Lists Range Leases belonging to `pool_id`, optionally filtered by status.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_serial_leases(
        &self,
        pool_id: &str,
        status_filter: Option<SerialLeaseStatus>,
    ) -> Result<Vec<SerialLeaseRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = if let Some(status) = status_filter {
            let status_str = status.as_str();
            client
                .query(
                    "SELECT id, pool_id, edge_node_id, range_start, range_end, cursor,
                            consumed_count, leased_at, expires_at, status, closed_at, close_reason
                     FROM serial_leases
                     WHERE pool_id = $1 AND status = $2
                     ORDER BY range_start ASC, id ASC",
                    &[&pool_id, &status_str],
                )
                .await
                .map_err(map_pg_err)?
        } else {
            client
                .query(
                    "SELECT id, pool_id, edge_node_id, range_start, range_end, cursor,
                            consumed_count, leased_at, expires_at, status, closed_at, close_reason
                     FROM serial_leases
                     WHERE pool_id = $1
                     ORDER BY range_start ASC, id ASC",
                    &[&pool_id],
                )
                .await
                .map_err(map_pg_err)?
        };

        rows.iter().map(map_lease_row).collect()
    }

    /// Fetches a single Range Lease by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::NotFound`] if no lease exists with `lease_id`, or
    /// [`HubError::Database`] on PostgreSQL failure.
    pub async fn get_serial_lease(&self, lease_id: &str) -> Result<SerialLeaseRecord, HubError> {
        let client = self.get_client().await?;
        let row = client
            .query_opt(
                "SELECT id, pool_id, edge_node_id, range_start, range_end, cursor,
                        consumed_count, leased_at, expires_at, status, closed_at, close_reason
                 FROM serial_leases
                 WHERE id = $1",
                &[&lease_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("serial lease `{lease_id}` not found")))?;

        map_lease_row(&row)
    }

    /// Explicitly returns or exhausts an active Range Lease using current UTC time.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for out-of-bounds or unaligned cursors,
    /// [`HubError::NotFound`] if the lease does not exist, [`HubError::Conflict`] if already
    /// closed, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn close_serial_lease(
        &self,
        actor: &AuthenticatedPrincipal,
        lease_id: &str,
        req: &CloseSerialLeaseRequest,
    ) -> Result<SerialLeaseRecord, HubError> {
        self.close_serial_lease_at(actor, lease_id, req, current_unix_secs())
            .await
    }

    /// Explicitly returns or exhausts an active Range Lease at `now_unix_secs`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for out-of-bounds or unaligned cursors,
    /// [`HubError::NotFound`] if the lease does not exist, [`HubError::Conflict`] if already
    /// closed, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn close_serial_lease_at(
        &self,
        actor: &AuthenticatedPrincipal,
        lease_id: &str,
        req: &CloseSerialLeaseRequest,
        now_unix_secs: u64,
    ) -> Result<SerialLeaseRecord, HubError> {
        let reason = req
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(r) = reason
            && r.len() > MAX_CLOSE_REASON_LEN
        {
            return Err(HubError::InvalidInput(format!(
                "close reason must be at most {MAX_CLOSE_REASON_LEN} bytes"
            )));
        }

        let mut client = self.get_client().await?;
        let tx = client
            .transaction()
            .await
            .map_err(|err| HubError::Database(format!("begin close_serial_lease tx: {err}")))?;

        let row = tx
            .query_opt(
                "SELECT l.id, l.pool_id, l.edge_node_id, l.range_start, l.range_end, l.cursor,
                        l.consumed_count, l.leased_at, l.expires_at, l.status, l.closed_at,
                        l.close_reason, p.tenant_id, p.site_id, p.step
                 FROM serial_leases l
                 JOIN serial_pools p ON p.id = l.pool_id
                 WHERE l.id = $1
                 FOR UPDATE OF l",
                &[&lease_id],
            )
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| HubError::NotFound(format!("serial lease `{lease_id}` not found")))?;

        let mut lease = map_lease_row(&row)?;
        let tenant_id: String = row.get(12);
        let site_id: Option<String> = row.get(13);
        let step: i64 = row.get(14);
        let (final_cursor, consumed_count) = resolve_close_cursor(&lease, step, req)?;

        let target_status = req.disposition.as_status();
        let target_status_str = target_status.as_str();
        let closed_at = format_unix_secs_rfc3339(now_unix_secs);

        tx.execute(
            "UPDATE serial_leases
             SET cursor = $1, consumed_count = $2, status = $3, closed_at = $4, close_reason = $5
             WHERE id = $6",
            &[
                &final_cursor,
                &consumed_count,
                &target_status_str,
                &closed_at,
                &reason,
                &lease.id,
            ],
        )
        .await
        .map_err(map_pg_err)?;

        let event_type = match target_status {
            SerialLeaseStatus::Exhausted => "SERIAL_LEASE_EXHAUSTED",
            SerialLeaseStatus::Released => "SERIAL_LEASE_RELEASED",
            SerialLeaseStatus::Active => "SERIAL_LEASE_UPDATED",
        };
        let payload = serde_json::json!({
            "action": "close_serial_lease",
            "lease_id": lease.id,
            "pool_id": lease.pool_id,
            "edge_node_id": lease.edge_node_id,
            "status": target_status_str,
            "range_start": lease.range_start,
            "range_end": lease.range_end,
            "final_cursor": final_cursor,
            "consumed_count": consumed_count,
            "reason": reason,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            event_type,
            &actor.user_id,
            actor_kind(actor),
            &payload,
            Some(&tenant_id),
            site_id.as_deref(),
            None,
        )
        .await?;

        tx.commit()
            .await
            .map_err(|err| HubError::Database(format!("commit close_serial_lease tx: {err}")))?;

        lease.cursor = final_cursor;
        lease.consumed_count = consumed_count;
        lease.status = target_status;
        lease.closed_at = Some(closed_at);
        lease.close_reason = reason.map(ToOwned::to_owned);
        Ok(lease)
    }

    /// Migrates a standalone Edge pool high-water mark atomically using current UTC time.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for invalid high-water marks or cross-scope nodes,
    /// [`HubError::NotFound`] if the pool or edge node does not exist, [`HubError::Conflict`]
    /// if already migrated or exhausted, or [`HubError::Database`] on PostgreSQL failure.
    pub async fn migrate_standalone_pool(
        &self,
        actor: &AuthenticatedPrincipal,
        pool_id: &str,
        req: &MigrateStandalonePoolRequest,
    ) -> Result<MigrateStandalonePoolResponse, HubError> {
        self.migrate_standalone_pool_at(actor, pool_id, req, current_unix_secs())
            .await
    }

    /// Migrates a standalone Edge pool high-water mark atomically at `now_unix_secs`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::InvalidInput`] for invalid high-water marks or cross-scope nodes,
    /// [`HubError::NotFound`] if the pool or edge node does not exist, [`HubError::Conflict`]
    /// if already migrated or exhausted, or [`HubError::Database`] on PostgreSQL failure.
    #[expect(
        clippy::too_many_lines,
        reason = "transactional pool lock, high-water-mark advance, lease insert, and sync log stay atomic"
    )]
    pub async fn migrate_standalone_pool_at(
        &self,
        actor: &AuthenticatedPrincipal,
        pool_id: &str,
        req: &MigrateStandalonePoolRequest,
        now_unix_secs: u64,
    ) -> Result<MigrateStandalonePoolResponse, HubError> {
        if req.high_water_mark < 0 {
            return Err(HubError::InvalidInput(
                "high_water_mark must be non-negative".to_owned(),
            ));
        }

        let mut client = self.get_client().await?;
        let tx = client.transaction().await.map_err(|err| {
            HubError::Database(format!("begin migrate_standalone_pool tx: {err}"))
        })?;

        let pool = lock_serial_pool_for_update(&tx, pool_id).await?;
        let (node_site_id, node_line_id) =
            verify_edge_node_in_pool_scope(&tx, &pool, &req.edge_node_id).await?;

        let existing: i64 = tx
            .query_one(
                "SELECT COUNT(*) FROM serial_pool_migrations
                 WHERE pool_id = $1 AND edge_node_id = $2",
                &[&pool.id, &req.edge_node_id],
            )
            .await
            .map_err(map_pg_err)?
            .get(0);
        if existing > 0 {
            return Err(HubError::Conflict(format!(
                "edge node `{}` has already migrated pool `{}`",
                req.edge_node_id, pool.id
            )));
        }
        if req.high_water_mark > pool.max_value {
            return Err(HubError::InvalidInput(format!(
                "high_water_mark {} exceeds pool max_value {}",
                req.high_water_mark, pool.max_value
            )));
        }

        let aligned_above_hwm =
            align_above_high_water_mark(pool.min_value, pool.step, req.high_water_mark)?;
        let effective_start = pool.next_value.max(aligned_above_hwm);
        let slice_size = req.initial_slice_size.unwrap_or(pool.default_slice_size);
        let (range_start, range_end, new_next_value) =
            compute_slice(effective_start, pool.max_value, pool.step, slice_size)?;

        let now = format_unix_secs_rfc3339(now_unix_secs);
        let ttl_secs = req
            .advisory_ttl_secs
            .unwrap_or(DEFAULT_LEASE_ADVISORY_TTL_SECS);
        let expires_at = format_unix_secs_rfc3339(now_unix_secs.saturating_add(ttl_secs));

        let initial_lease = insert_serial_lease_in_tx(
            &tx,
            &pool.id,
            &req.edge_node_id,
            range_start,
            range_end,
            new_next_value,
            &now,
            &expires_at,
        )
        .await?;

        let migration = insert_migration_record_in_tx(
            &tx,
            &pool,
            &req.edge_node_id,
            req.high_water_mark,
            new_next_value,
            &initial_lease,
            &now,
        )
        .await?;

        let payload = serde_json::json!({
            "action": "migrate_standalone_pool",
            "migration_id": migration.id,
            "pool_id": pool.id,
            "edge_node_id": req.edge_node_id,
            "reported_high_water_mark": req.high_water_mark,
            "pool_next_value_before": pool.next_value,
            "pool_next_value_after": new_next_value,
            "initial_lease_id": initial_lease.id,
            "range_start": range_start,
            "range_end": range_end,
        })
        .to_string();
        append_audit_in_tx(
            &tx,
            "SERIAL_POOL_MIGRATED",
            &actor.user_id,
            actor_kind(actor),
            &payload,
            Some(&pool.tenant_id),
            Some(&node_site_id),
            node_line_id.as_deref(),
        )
        .await?;

        let _ = tx
            .query_one(
                "INSERT INTO lease_sync_log (edge_node_id, lease_id, created_at)
                 VALUES ($1, $2, $3)
                 RETURNING sync_seq",
                &[&req.edge_node_id, &initial_lease.id, &now],
            )
            .await
            .map_err(map_pg_err)?;

        tx.commit().await.map_err(|err| {
            HubError::Database(format!("commit migrate_standalone_pool tx: {err}"))
        })?;

        let _ = self
            .sync_events
            .send(crate::store::HubSyncEvent::LeaseAllocated {
                edge_node_id: req.edge_node_id.clone(),
            });

        Ok(MigrateStandalonePoolResponse {
            migration,
            initial_lease,
        })
    }

    /// Lists standalone pool migration records committed against `pool_id`.
    ///
    /// # Errors
    ///
    /// Returns [`HubError::Database`] on PostgreSQL failure.
    pub async fn list_serial_pool_migrations(
        &self,
        pool_id: &str,
    ) -> Result<Vec<SerialPoolMigrationRecord>, HubError> {
        let client = self.get_client().await?;
        let rows = client
            .query(
                "SELECT id, pool_id, edge_node_id, reported_high_water_mark,
                        pool_next_value_before, pool_next_value_after,
                        initial_lease_id, migrated_at
                 FROM serial_pool_migrations
                 WHERE pool_id = $1
                 ORDER BY migrated_at ASC, id ASC",
                &[&pool_id],
            )
            .await
            .map_err(map_pg_err)?;

        Ok(rows.iter().map(map_migration_row).collect())
    }
}
