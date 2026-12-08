//! SQLite WAL persistence operations for `edge_scales`.

// Rust guideline compliant 2026-10-09

use rusqlite::{OptionalExtension as _, TransactionBehavior, params};

use crate::auth::generate_id;
use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::scale::{
    CreateScaleInput, DEFAULT_SCALE_BAUD_RATE, DEFAULT_SCALE_DATA_BITS,
    DEFAULT_SCALE_POLL_INTERVAL_MS, DEFAULT_SCALE_STOP_BITS, EdgeScaleRecord,
    MAX_SCALE_POLL_INTERVAL_MS, MIN_SCALE_POLL_INTERVAL_MS, ScaleProtocol, ScaleTransportType,
    SerialParity, UpdateScaleInput, validate_scale_id,
};
use crate::store::EdgeStore;

const SELECT_SCALE_COLS: &str = "id, name, protocol, transport_type, host, port, device_path, \
     baud_rate, data_bits, parity, stop_bits, poll_interval_ms, \
     allow_remote_tare_zero, enabled, created_at, updated_at";

type RawScaleRow = (
    String,
    String,
    String,
    String,
    Option<String>,
    Option<i64>,
    Option<String>,
    i64,
    i64,
    String,
    i64,
    i64,
    i64,
    i64,
    String,
    String,
);

impl EdgeStore {
    /// Creates a new certified industrial scale record in `edge_scales`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid transport/serial parameters,
    /// [`EdgeError::Conflict`] on duplicate ID or name, or [`EdgeError::Storage`].
    pub fn create_scale(&self, input: &CreateScaleInput) -> Result<EdgeScaleRecord, EdgeError> {
        let id = match &input.id {
            Some(raw) => validate_scale_id(raw)?.to_owned(),
            None => generate_id("scale")?,
        };
        let name = input.name.trim().to_owned();
        if name.is_empty() {
            return Err(EdgeError::BadRequest(
                "scale name cannot be empty".to_owned(),
            ));
        }

        let baud_rate = input.baud_rate.unwrap_or(DEFAULT_SCALE_BAUD_RATE);
        let data_bits = input.data_bits.unwrap_or(DEFAULT_SCALE_DATA_BITS);
        let parity = input.parity.unwrap_or(SerialParity::None);
        let stop_bits = input.stop_bits.unwrap_or(DEFAULT_SCALE_STOP_BITS);
        let poll_interval_ms = input
            .poll_interval_ms
            .unwrap_or(DEFAULT_SCALE_POLL_INTERVAL_MS);
        let allow_remote_tare_zero = input.allow_remote_tare_zero.unwrap_or(false);
        let enabled = input.enabled.unwrap_or(true);

        let host = input
            .host
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let port = input.port;
        let device_path = input
            .device_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        validate_scale_params(
            input.transport_type,
            host.as_deref(),
            port,
            device_path.as_deref(),
            baud_rate,
            data_bits,
            stop_bits,
            poll_interval_ms,
        )?;

        let protocol = input.protocol;
        let transport_type = input.transport_type;

        self.run_write(move |conn, _head, now_ms, _every, _interval, _key| {
            let now = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| EdgeError::Storage(format!("scale create tx: {err}")))?;

            tx.execute(
                "INSERT INTO edge_scales (
                    id, name, protocol, transport_type, host, port, device_path,
                    baud_rate, data_bits, parity, stop_bits, poll_interval_ms,
                    allow_remote_tare_zero, enabled, created_at, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                params![
                    id,
                    name,
                    protocol.as_str(),
                    transport_type.as_str(),
                    host,
                    port.map(i64::from),
                    device_path,
                    i64::from(baud_rate),
                    i64::from(data_bits),
                    parity.as_str(),
                    i64::from(stop_bits),
                    i64::try_from(poll_interval_ms).unwrap_or(250),
                    i64::from(allow_remote_tare_zero),
                    i64::from(enabled),
                    now,
                    now,
                ],
            )
            .map_err(|err| map_scale_sqlite_err("create scale", &err))?;

            tx.commit()
                .map_err(|err| EdgeError::Storage(format!("scale create commit: {err}")))?;

            Ok(EdgeScaleRecord {
                id,
                name,
                protocol,
                transport_type,
                host,
                port,
                device_path,
                baud_rate,
                data_bits,
                parity,
                stop_bits,
                poll_interval_ms,
                allow_remote_tare_zero,
                enabled,
                created_at: now.clone(),
                updated_at: now,
            })
        })
    }

    /// Fetches a single persisted scale record by `scale_id`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query or decode failure.
    pub fn get_scale(&self, scale_id: &str) -> Result<Option<EdgeScaleRecord>, EdgeError> {
        let query = format!("SELECT {SELECT_SCALE_COLS} FROM edge_scales WHERE id = ?1");
        self.run_read(|conn| {
            let raw = conn
                .query_row(&query, params![scale_id], extract_scale_raw)
                .optional()
                .map_err(|err| EdgeError::Storage(format!("get scale `{scale_id}`: {err}")))?;
            raw.map(decode_scale_raw).transpose()
        })
    }

    /// Lists all persisted scale records ordered by name.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query or decode failure.
    pub fn list_scales(&self) -> Result<Vec<EdgeScaleRecord>, EdgeError> {
        let query = format!("SELECT {SELECT_SCALE_COLS} FROM edge_scales ORDER BY name ASC");
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare(&query)
                .map_err(|err| EdgeError::Storage(format!("prepare list scales: {err}")))?;
            let rows = stmt
                .query_map([], extract_scale_raw)
                .map_err(|err| EdgeError::Storage(format!("list scales: {err}")))?;
            let mut out = Vec::new();
            for row_res in rows {
                let raw =
                    row_res.map_err(|err| EdgeError::Storage(format!("read scale row: {err}")))?;
                out.push(decode_scale_raw(raw)?);
            }
            Ok(out)
        })
    }

    /// Updates an existing scale configuration in `edge_scales`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if `scale_id` does not exist,
    /// [`EdgeError::BadRequest`] on invalid parameters, or [`EdgeError::Conflict`]
    /// on duplicate name.
    pub fn update_scale(
        &self,
        scale_id: &str,
        input: &UpdateScaleInput,
    ) -> Result<EdgeScaleRecord, EdgeError> {
        let existing = self
            .get_scale(scale_id)?
            .ok_or_else(|| EdgeError::NotFound(format!("scale `{scale_id}` not found")))?;
        let merged = merge_scale_update(existing, input)?;

        self.run_write(move |conn, _head, now_ms, _every, _interval, _key| {
            let now = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| EdgeError::Storage(format!("scale update tx: {err}")))?;

            let rows = tx
                .execute(
                    "UPDATE edge_scales SET
                        name = ?2,
                        protocol = ?3,
                        transport_type = ?4,
                        host = ?5,
                        port = ?6,
                        device_path = ?7,
                        baud_rate = ?8,
                        data_bits = ?9,
                        parity = ?10,
                        stop_bits = ?11,
                        poll_interval_ms = ?12,
                        allow_remote_tare_zero = ?13,
                        enabled = ?14,
                        updated_at = ?15
                    WHERE id = ?1",
                    params![
                        merged.id,
                        merged.name,
                        merged.protocol.as_str(),
                        merged.transport_type.as_str(),
                        merged.host,
                        merged.port.map(i64::from),
                        merged.device_path,
                        i64::from(merged.baud_rate),
                        i64::from(merged.data_bits),
                        merged.parity.as_str(),
                        i64::from(merged.stop_bits),
                        i64::try_from(merged.poll_interval_ms).unwrap_or(250),
                        i64::from(merged.allow_remote_tare_zero),
                        i64::from(merged.enabled),
                        now,
                    ],
                )
                .map_err(|err| map_scale_sqlite_err("update scale", &err))?;

            if rows == 0 {
                return Err(EdgeError::NotFound(format!(
                    "scale `{}` not found",
                    merged.id
                )));
            }

            tx.commit()
                .map_err(|err| EdgeError::Storage(format!("scale update commit: {err}")))?;

            Ok(EdgeScaleRecord {
                updated_at: now,
                ..merged
            })
        })
    }

    /// Deletes a persisted scale configuration by `scale_id`.
    ///
    /// Returns `true` if a row was deleted, `false` if no scale matched.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure.
    pub fn delete_scale(&self, scale_id: &str) -> Result<bool, EdgeError> {
        let id = scale_id.to_owned();
        self.run_write(move |conn, _head, _now_ms, _every, _interval, _key| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| EdgeError::Storage(format!("scale delete tx: {err}")))?;
            let deleted = tx
                .execute("DELETE FROM edge_scales WHERE id = ?1", params![id])
                .map_err(|err| EdgeError::Storage(format!("delete scale: {err}")))?;
            tx.commit()
                .map_err(|err| EdgeError::Storage(format!("scale delete commit: {err}")))?;
            Ok(deleted > 0)
        })
    }
}

fn merge_scale_update(
    existing: EdgeScaleRecord,
    input: &UpdateScaleInput,
) -> Result<EdgeScaleRecord, EdgeError> {
    let name = input
        .name
        .as_deref()
        .map_or_else(|| existing.name.clone(), |s| s.trim().to_owned());
    if name.is_empty() {
        return Err(EdgeError::BadRequest(
            "scale name cannot be empty".to_owned(),
        ));
    }

    let protocol = input.protocol.unwrap_or(existing.protocol);
    let transport_type = input.transport_type.unwrap_or(existing.transport_type);
    let host = match &input.host {
        Some(v) => (!v.trim().is_empty()).then(|| v.trim().to_owned()),
        None => existing.host,
    };
    let port = input.port.or(existing.port);
    let device_path = match &input.device_path {
        Some(v) => (!v.trim().is_empty()).then(|| v.trim().to_owned()),
        None => existing.device_path,
    };
    let baud_rate = input.baud_rate.unwrap_or(existing.baud_rate);
    let data_bits = input.data_bits.unwrap_or(existing.data_bits);
    let parity = input.parity.unwrap_or(existing.parity);
    let stop_bits = input.stop_bits.unwrap_or(existing.stop_bits);
    let poll_interval_ms = input.poll_interval_ms.unwrap_or(existing.poll_interval_ms);
    let allow_remote_tare_zero = input
        .allow_remote_tare_zero
        .unwrap_or(existing.allow_remote_tare_zero);
    let enabled = input.enabled.unwrap_or(existing.enabled);

    validate_scale_params(
        transport_type,
        host.as_deref(),
        port,
        device_path.as_deref(),
        baud_rate,
        data_bits,
        stop_bits,
        poll_interval_ms,
    )?;

    Ok(EdgeScaleRecord {
        id: existing.id,
        name,
        protocol,
        transport_type,
        host,
        port,
        device_path,
        baud_rate,
        data_bits,
        parity,
        stop_bits,
        poll_interval_ms,
        allow_remote_tare_zero,
        enabled,
        created_at: existing.created_at,
        updated_at: existing.updated_at,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "Validates all scale transport and serial configuration columns together"
)]
fn validate_scale_params(
    transport_type: ScaleTransportType,
    host: Option<&str>,
    port: Option<u16>,
    device_path: Option<&str>,
    baud_rate: u32,
    data_bits: u8,
    stop_bits: u8,
    poll_interval_ms: u64,
) -> Result<(), EdgeError> {
    if !(MIN_SCALE_POLL_INTERVAL_MS..=MAX_SCALE_POLL_INTERVAL_MS).contains(&poll_interval_ms) {
        return Err(EdgeError::BadRequest(format!(
            "poll_interval_ms must be between {MIN_SCALE_POLL_INTERVAL_MS} and {MAX_SCALE_POLL_INTERVAL_MS}"
        )));
    }
    if baud_rate == 0 {
        return Err(EdgeError::BadRequest(
            "serial baud_rate must be greater than zero".to_owned(),
        ));
    }
    if !(5..=8).contains(&data_bits) {
        return Err(EdgeError::BadRequest(
            "serial data_bits must be 5, 6, 7, or 8".to_owned(),
        ));
    }
    if !matches!(stop_bits, 1 | 2) {
        return Err(EdgeError::BadRequest(
            "serial stop_bits must be 1 or 2".to_owned(),
        ));
    }

    match transport_type {
        ScaleTransportType::Tcp => {
            if host.is_none_or(|h| h.trim().is_empty()) {
                return Err(EdgeError::BadRequest(
                    "TCP scale transport requires a non-empty `host`".to_owned(),
                ));
            }
            if port.is_none_or(|p| p == 0) {
                return Err(EdgeError::BadRequest(
                    "TCP scale transport requires a valid `port` (1..=65535)".to_owned(),
                ));
            }
        }
        ScaleTransportType::Serial => {
            let Some(path) = device_path else {
                return Err(EdgeError::BadRequest(
                    "SERIAL scale transport requires a non-empty `device_path`".to_owned(),
                ));
            };
            if path.contains('\0') {
                return Err(EdgeError::BadRequest(
                    "serial device_path cannot contain NUL bytes".to_owned(),
                ));
            }
        }
        ScaleTransportType::Virtual => {}
    }

    Ok(())
}

fn extract_scale_raw(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawScaleRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
        row.get(8)?,
        row.get(9)?,
        row.get(10)?,
        row.get(11)?,
        row.get(12)?,
        row.get(13)?,
        row.get(14)?,
        row.get(15)?,
    ))
}

fn decode_scale_raw(raw: RawScaleRow) -> Result<EdgeScaleRecord, EdgeError> {
    let (
        id,
        name,
        protocol_str,
        transport_str,
        host,
        port_i64,
        device_path,
        baud_i64,
        data_bits_i64,
        parity_str,
        stop_bits_i64,
        poll_i64,
        allow_tz_i64,
        enabled_i64,
        created_at,
        updated_at,
    ) = raw;

    let protocol = ScaleProtocol::parse(&protocol_str)
        .map_err(|err| EdgeError::Storage(format!("corrupt scale protocol: {err}")))?;
    let transport_type = ScaleTransportType::parse(&transport_str)
        .map_err(|err| EdgeError::Storage(format!("corrupt scale transport: {err}")))?;
    let parity = SerialParity::parse(&parity_str)
        .map_err(|err| EdgeError::Storage(format!("corrupt serial parity: {err}")))?;
    let port = port_i64
        .map(|p| u16::try_from(p).map_err(|_| EdgeError::Storage(format!("invalid port `{p}`"))))
        .transpose()?;
    let baud_rate = u32::try_from(baud_i64)
        .map_err(|_| EdgeError::Storage(format!("invalid baud_rate `{baud_i64}`")))?;
    let data_bits = u8::try_from(data_bits_i64)
        .map_err(|_| EdgeError::Storage(format!("invalid data_bits `{data_bits_i64}`")))?;
    let stop_bits = u8::try_from(stop_bits_i64)
        .map_err(|_| EdgeError::Storage(format!("invalid stop_bits `{stop_bits_i64}`")))?;
    let poll_interval_ms = u64::try_from(poll_i64)
        .map_err(|_| EdgeError::Storage(format!("invalid poll_interval_ms `{poll_i64}`")))?;

    Ok(EdgeScaleRecord {
        id,
        name,
        protocol,
        transport_type,
        host,
        port,
        device_path,
        baud_rate,
        data_bits,
        parity,
        stop_bits,
        poll_interval_ms,
        allow_remote_tare_zero: allow_tz_i64 != 0,
        enabled: enabled_i64 != 0,
        created_at,
        updated_at,
    })
}

fn map_scale_sqlite_err(context: &str, err: &rusqlite::Error) -> EdgeError {
    if let rusqlite::Error::SqliteFailure(code, _) = err
        && code.code == rusqlite::ErrorCode::ConstraintViolation
    {
        return EdgeError::Conflict(format!("{context}: {err}"));
    }
    EdgeError::Storage(format!("{context}: {err}"))
}
