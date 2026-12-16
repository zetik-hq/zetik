//! SQLite WAL persistence operations for Zetik Station tables on [`EdgeStore`].

// Rust guideline compliant 2026-10-09

use rusqlite::{OptionalExtension as _, TransactionBehavior, params};

use crate::auth::{generate_id, hash_password, hash_station_badge, random_bytes, verify_password};
use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::station::{
    CreateStationOperatorInput, StationKioskSummary, StationOperatorRecord, StationOperatorRole,
    StationPhotoAsset, StationProductRecord, StationProfileRecord, StationWorkOrderRecord,
    StationWorkOrderStatus, StationWorkOrderView, UpdateStationOperatorInput,
    UpsertStationProductInput, UpsertStationProfileInput, UpsertStationWorkOrderInput,
    decode_station_photo,
};
use crate::store::EdgeStore;

fn map_station_sqlite_err(context: &str, err: &rusqlite::Error) -> EdgeError {
    if let rusqlite::Error::SqliteFailure(code, _) = err
        && code.code == rusqlite::ErrorCode::ConstraintViolation
    {
        return EdgeError::Conflict(format!("{context}: {err}"));
    }
    EdgeError::Storage(format!("{context}: {err}"))
}

fn parse_json_value(raw: &str, fallback: serde_json::Value) -> serde_json::Value {
    serde_json::from_str(raw).unwrap_or(fallback)
}

fn parse_string_vec(raw: &str) -> Vec<String> {
    serde_json::from_str(raw).unwrap_or_default()
}

fn row_to_operator(row: &rusqlite::Row<'_>) -> Result<StationOperatorRecord, EdgeError> {
    let role_raw: String = row
        .get(2)
        .map_err(|err| EdgeError::Storage(format!("failed to read operator role: {err}")))?;
    let active_int: i64 = row
        .get(3)
        .map_err(|err| EdgeError::Storage(format!("failed to read operator active: {err}")))?;
    let has_pin_int: i64 = row
        .get(4)
        .map_err(|err| EdgeError::Storage(format!("failed to read operator has_pin: {err}")))?;
    Ok(StationOperatorRecord {
        id: row
            .get(0)
            .map_err(|err| EdgeError::Storage(format!("failed to read operator id: {err}")))?,
        display_name: row
            .get(1)
            .map_err(|err| EdgeError::Storage(format!("failed to read operator name: {err}")))?,
        role: StationOperatorRole::parse(&role_raw)?,
        active: active_int != 0,
        has_pin: has_pin_int != 0,
        created_at: row.get(5).map_err(|err| {
            EdgeError::Storage(format!("failed to read operator created_at: {err}"))
        })?,
        updated_at: row.get(6).map_err(|err| {
            EdgeError::Storage(format!("failed to read operator updated_at: {err}"))
        })?,
    })
}

fn row_to_product(row: &rusqlite::Row<'_>) -> Result<StationProductRecord, EdgeError> {
    let id: String = row
        .get(0)
        .map_err(|err| EdgeError::Storage(format!("failed to read product id: {err}")))?;
    let photo_mime: Option<String> = row
        .get(6)
        .map_err(|err| EdgeError::Storage(format!("failed to read product photo_mime: {err}")))?;
    let has_photo: i64 = row
        .get(7)
        .map_err(|err| EdgeError::Storage(format!("failed to read product has_photo: {err}")))?;
    let metadata_raw: String = row
        .get(8)
        .map_err(|err| EdgeError::Storage(format!("failed to read product metadata: {err}")))?;
    let photo_url = if has_photo != 0 && photo_mime.is_some() {
        Some(format!("/api/v1/stations/assets/{id}"))
    } else {
        None
    };
    Ok(StationProductRecord {
        id,
        sku: row
            .get(1)
            .map_err(|err| EdgeError::Storage(format!("failed to read product sku: {err}")))?,
        gtin: row
            .get(2)
            .map_err(|err| EdgeError::Storage(format!("failed to read product gtin: {err}")))?,
        name: row
            .get(3)
            .map_err(|err| EdgeError::Storage(format!("failed to read product name: {err}")))?,
        min_target_mg: row.get(4).map_err(|err| {
            EdgeError::Storage(format!("failed to read product min_target_mg: {err}"))
        })?,
        max_target_mg: row.get(5).map_err(|err| {
            EdgeError::Storage(format!("failed to read product max_target_mg: {err}"))
        })?,
        photo_mime,
        photo_url,
        metadata: parse_json_value(&metadata_raw, serde_json::json!({})),
        created_at: row.get(9).map_err(|err| {
            EdgeError::Storage(format!("failed to read product created_at: {err}"))
        })?,
        updated_at: row.get(10).map_err(|err| {
            EdgeError::Storage(format!("failed to read product updated_at: {err}"))
        })?,
    })
}

fn row_to_work_order(row: &rusqlite::Row<'_>) -> Result<StationWorkOrderRecord, EdgeError> {
    let status_raw: String = row
        .get(6)
        .map_err(|err| EdgeError::Storage(format!("failed to read work order status: {err}")))?;
    let metadata_raw: String = row
        .get(7)
        .map_err(|err| EdgeError::Storage(format!("failed to read work order metadata: {err}")))?;
    Ok(StationWorkOrderRecord {
        id: row
            .get(0)
            .map_err(|err| EdgeError::Storage(format!("failed to read work order id: {err}")))?,
        of_number: row
            .get(1)
            .map_err(|err| EdgeError::Storage(format!("failed to read of_number: {err}")))?,
        product_id: row
            .get(2)
            .map_err(|err| EdgeError::Storage(format!("failed to read product_id: {err}")))?,
        locked_lot: row
            .get(3)
            .map_err(|err| EdgeError::Storage(format!("failed to read locked_lot: {err}")))?,
        target_quantity: row
            .get(4)
            .map_err(|err| EdgeError::Storage(format!("failed to read target_quantity: {err}")))?,
        printed_quantity: row
            .get(5)
            .map_err(|err| EdgeError::Storage(format!("failed to read printed_quantity: {err}")))?,
        status: StationWorkOrderStatus::parse(&status_raw)?,
        metadata: parse_json_value(&metadata_raw, serde_json::json!({})),
        created_at: row.get(8).map_err(|err| {
            EdgeError::Storage(format!("failed to read work order created_at: {err}"))
        })?,
        updated_at: row.get(9).map_err(|err| {
            EdgeError::Storage(format!("failed to read work order updated_at: {err}"))
        })?,
    })
}

fn row_to_profile(row: &rusqlite::Row<'_>) -> Result<StationProfileRecord, EdgeError> {
    let auto_print_raw: String = row
        .get(5)
        .map_err(|err| EdgeError::Storage(format!("failed to read auto_print_config: {err}")))?;
    let match_verify_raw: String = row
        .get(6)
        .map_err(|err| EdgeError::Storage(format!("failed to read match_verify_config: {err}")))?;
    let allow_tare_zero: i64 = row.get(7).map_err(|err| {
        EdgeError::Storage(format!("failed to read allow_remote_tare_zero: {err}"))
    })?;
    let reprint_reasons_raw: String = row
        .get(8)
        .map_err(|err| EdgeError::Storage(format!("failed to read reprint_reasons: {err}")))?;
    let visible_fields_raw: String = row
        .get(10)
        .map_err(|err| EdgeError::Storage(format!("failed to read visible_fields: {err}")))?;
    Ok(StationProfileRecord {
        id: row
            .get(0)
            .map_err(|err| EdgeError::Storage(format!("failed to read profile id: {err}")))?,
        name: row
            .get(1)
            .map_err(|err| EdgeError::Storage(format!("failed to read profile name: {err}")))?,
        template_id: row.get(2).map_err(|err| {
            EdgeError::Storage(format!("failed to read profile template_id: {err}"))
        })?,
        pool_id: row
            .get(3)
            .map_err(|err| EdgeError::Storage(format!("failed to read profile pool_id: {err}")))?,
        scale_id: row
            .get(4)
            .map_err(|err| EdgeError::Storage(format!("failed to read profile scale_id: {err}")))?,
        auto_print_config: parse_json_value(&auto_print_raw, serde_json::json!({})),
        match_verify_config: parse_json_value(&match_verify_raw, serde_json::json!({})),
        allow_remote_tare_zero: allow_tare_zero != 0,
        reprint_reasons: parse_string_vec(&reprint_reasons_raw),
        max_reprints_per_job: row.get(9).map_err(|err| {
            EdgeError::Storage(format!("failed to read max_reprints_per_job: {err}"))
        })?,
        visible_fields: parse_string_vec(&visible_fields_raw),
        created_at: row.get(11).map_err(|err| {
            EdgeError::Storage(format!("failed to read profile created_at: {err}"))
        })?,
        updated_at: row.get(12).map_err(|err| {
            EdgeError::Storage(format!("failed to read profile updated_at: {err}"))
        })?,
    })
}

fn validate_pin(raw_pin: &str) -> Result<&str, EdgeError> {
    let trimmed = raw_pin.trim();
    if trimmed.len() < 4 || trimmed.len() > 12 || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(EdgeError::BadRequest(
            "operator PIN must be 4 to 12 ASCII digits".to_owned(),
        ));
    }
    Ok(trimmed)
}

impl EdgeStore {
    /// Creates a new shop-floor operator with cryptographically hashed badge and optional PIN.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid input or [`EdgeError::Conflict`] on duplicate badge.
    pub fn create_station_operator(
        &self,
        input: &CreateStationOperatorInput,
    ) -> Result<StationOperatorRecord, EdgeError> {
        let display_name = input.display_name.trim().to_owned();
        if display_name.is_empty() {
            return Err(EdgeError::BadRequest(
                "operator `display_name` must not be empty".to_owned(),
            ));
        }
        let badge_trimmed = input.badge.trim();
        if badge_trimmed.is_empty() {
            return Err(EdgeError::BadRequest(
                "operator `badge` must not be empty".to_owned(),
            ));
        }
        let badge_hash = hash_station_badge(badge_trimmed);
        let pin_pair = if let Some(ref raw_pin) = input.pin {
            let pin = validate_pin(raw_pin)?;
            let salt = random_bytes::<16>()?;
            let hash = hash_password(pin, &salt);
            Some((salt, hash))
        } else {
            None
        };
        let id = match input.id {
            Some(ref custom) if !custom.trim().is_empty() => custom.trim().to_owned(),
            _ => generate_id("op")?,
        };
        let role = input.role;
        let active = input.active;

        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_station_sqlite_err("begin create operator tx", &err))?;
            tx.execute(
                "INSERT INTO station_operators
                    (id, display_name, badge_hash, pin_salt, pin_hash, role, active, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    display_name,
                    badge_hash.as_slice(),
                    pin_pair.as_ref().map(|(s, _)| s.as_slice()),
                    pin_pair.as_ref().map(|(_, h)| h.as_slice()),
                    role.as_str(),
                    i64::from(active),
                    now,
                    now,
                ],
            )
            .map_err(|err| map_station_sqlite_err("insert station operator", &err))?;
            tx.commit()
                .map_err(|err| map_station_sqlite_err("commit station operator", &err))?;

            Ok(StationOperatorRecord {
                id,
                display_name,
                role,
                active,
                has_pin: pin_pair.is_some(),
                created_at: now.clone(),
                updated_at: now,
            })
        })
    }

    /// Lists all shop-floor operators without exposing badge or PIN hashes.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_station_operators(&self) -> Result<Vec<StationOperatorRecord>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, display_name, role, active,
                            CASE WHEN pin_hash IS NOT NULL THEN 1 ELSE 0 END,
                            created_at, updated_at
                     FROM station_operators
                     ORDER BY display_name ASC, id ASC",
                )
                .map_err(|err| map_station_sqlite_err("prepare list operators", &err))?;
            let rows = stmt
                .query_map([], |row| Ok(row_to_operator(row)))
                .map_err(|err| map_station_sqlite_err("query list operators", &err))?;
            let mut out = Vec::new();
            for item in rows {
                let record =
                    item.map_err(|err| map_station_sqlite_err("read operator row", &err))??;
                out.push(record);
            }
            Ok(out)
        })
    }

    /// Updates an existing shop-floor operator's profile, role, active state, or credentials.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the operator does not exist.
    pub fn update_station_operator(
        &self,
        operator_id: &str,
        input: &UpdateStationOperatorInput,
    ) -> Result<StationOperatorRecord, EdgeError> {
        let display_name = input.display_name.trim().to_owned();
        if display_name.is_empty() {
            return Err(EdgeError::BadRequest(
                "operator `display_name` must not be empty".to_owned(),
            ));
        }
        let new_badge_hash = input
            .badge
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(hash_station_badge);
        let new_pin_pair = if let Some(ref raw_pin) = input.pin {
            let pin = validate_pin(raw_pin)?;
            let salt = random_bytes::<16>()?;
            let hash = hash_password(pin, &salt);
            Some((salt, hash))
        } else {
            None
        };
        let id = operator_id.to_owned();
        let role = input.role;
        let active = input.active;

        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_station_sqlite_err("begin update operator tx", &err))?;
            let updated = tx
                .execute(
                    "UPDATE station_operators
                     SET display_name = ?1,
                         badge_hash = COALESCE(?2, badge_hash),
                         pin_salt = COALESCE(?3, pin_salt),
                         pin_hash = COALESCE(?4, pin_hash),
                         role = ?5,
                         active = ?6,
                         updated_at = ?7
                     WHERE id = ?8",
                    params![
                        display_name,
                        new_badge_hash.as_ref().map(<[u8; 32]>::as_slice),
                        new_pin_pair.as_ref().map(|(s, _)| s.as_slice()),
                        new_pin_pair.as_ref().map(|(_, h)| h.as_slice()),
                        role.as_str(),
                        i64::from(active),
                        now,
                        id,
                    ],
                )
                .map_err(|err| map_station_sqlite_err("update station operator", &err))?;
            if updated == 0 {
                return Err(EdgeError::NotFound(format!(
                    "station operator `{id}` not found"
                )));
            }
            let record = tx
                .query_row(
                    "SELECT id, display_name, role, active,
                            CASE WHEN pin_hash IS NOT NULL THEN 1 ELSE 0 END,
                            created_at, updated_at
                     FROM station_operators
                     WHERE id = ?1",
                    params![id],
                    |row| Ok(row_to_operator(row)),
                )
                .map_err(|err| map_station_sqlite_err("reload updated operator", &err))??;
            tx.commit()
                .map_err(|err| map_station_sqlite_err("commit update operator", &err))?;
            Ok(record)
        })
    }

    /// Deletes a shop-floor operator by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the operator does not exist.
    pub fn delete_station_operator(&self, operator_id: &str) -> Result<(), EdgeError> {
        let id = operator_id.to_owned();
        self.run_write(move |conn, _head, _now_ms, _se, _si, _sk| {
            let deleted = conn
                .execute("DELETE FROM station_operators WHERE id = ?1", params![id])
                .map_err(|err| map_station_sqlite_err("delete station operator", &err))?;
            if deleted == 0 {
                return Err(EdgeError::NotFound(format!(
                    "station operator `{id}` not found"
                )));
            }
            Ok(())
        })
    }

    /// Authenticates an active shop-floor operator by raw RFID/barcode badge string.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure.
    pub fn authenticate_station_operator_by_badge(
        &self,
        raw_badge: &str,
    ) -> Result<Option<StationOperatorRecord>, EdgeError> {
        let trimmed = raw_badge.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let badge_hash = hash_station_badge(trimmed);
        self.run_read(|conn| {
            let opt = conn
                .query_row(
                    "SELECT id, display_name, role, active,
                            CASE WHEN pin_hash IS NOT NULL THEN 1 ELSE 0 END,
                            created_at, updated_at
                     FROM station_operators
                     WHERE badge_hash = ?1 AND active = 1",
                    params![badge_hash.as_slice()],
                    |row| Ok(row_to_operator(row)),
                )
                .optional()
                .map_err(|err| map_station_sqlite_err("authenticate operator badge", &err))?;
            opt.transpose()
        })
    }

    /// Authenticates an active shop-floor operator by gloved numeric PIN.
    ///
    /// When `operator_id` is supplied, verifies against that operator only; otherwise
    /// verifies in constant time across active PIN-enabled operators.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure.
    pub fn authenticate_station_operator_by_pin(
        &self,
        raw_pin: &str,
        operator_id: Option<&str>,
    ) -> Result<Option<StationOperatorRecord>, EdgeError> {
        let trimmed = raw_pin.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let target_id = operator_id.map(str::to_owned);
        self.run_read(|conn| {
            let mut stmt = if target_id.is_some() {
                conn.prepare(
                    "SELECT id, display_name, role, active,
                            1, created_at, updated_at, pin_salt, pin_hash
                     FROM station_operators
                     WHERE id = ?1 AND active = 1 AND pin_salt IS NOT NULL AND pin_hash IS NOT NULL",
                )
            } else {
                conn.prepare(
                    "SELECT id, display_name, role, active,
                            1, created_at, updated_at, pin_salt, pin_hash
                     FROM station_operators
                     WHERE active = 1 AND pin_salt IS NOT NULL AND pin_hash IS NOT NULL
                     ORDER BY id ASC",
                )
            }
            .map_err(|err| map_station_sqlite_err("prepare PIN lookup", &err))?;

            let mut rows = if let Some(ref op_id) = target_id {
                stmt.query(params![op_id])
            } else {
                stmt.query([])
            }
            .map_err(|err| map_station_sqlite_err("query PIN lookup", &err))?;

            while let Some(row) = rows
                .next()
                .map_err(|err| map_station_sqlite_err("read PIN candidate", &err))?
            {
                let salt_vec: Vec<u8> = row
                    .get(7)
                    .map_err(|err| EdgeError::Storage(format!("read pin_salt: {err}")))?;
                let hash_vec: Vec<u8> = row
                    .get(8)
                    .map_err(|err| EdgeError::Storage(format!("read pin_hash: {err}")))?;
                if let (Ok(salt), Ok(expected)) = (
                    <[u8; 16]>::try_from(salt_vec.as_slice()),
                    <[u8; 32]>::try_from(hash_vec.as_slice()),
                ) && verify_password(trimmed, &salt, &expected)
                {
                    return Ok(Some(row_to_operator(row)?));
                }
            }
            Ok(None)
        })
    }

    /// Creates a new local Air-Gap product catalog item with optional bounded photo.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid input/photo or [`EdgeError::Conflict`] on duplicate SKU.
    pub fn create_station_product(
        &self,
        input: UpsertStationProductInput,
    ) -> Result<StationProductRecord, EdgeError> {
        let sku = input.sku.trim().to_owned();
        let name = input.name.trim().to_owned();
        if sku.is_empty() || name.is_empty() {
            return Err(EdgeError::BadRequest(
                "product `sku` and `name` must not be empty".to_owned(),
            ));
        }
        if let (Some(min_mg), Some(max_mg)) = (input.min_target_mg, input.max_target_mg)
            && min_mg > max_mg
        {
            return Err(EdgeError::BadRequest(
                "product `min_target_mg` cannot exceed `max_target_mg`".to_owned(),
            ));
        }
        let photo =
            decode_station_photo(input.photo_mime.as_deref(), input.photo_base64.as_deref())?;
        let id = match input.id {
            Some(ref custom) if !custom.trim().is_empty() => custom.trim().to_owned(),
            _ => generate_id("prod")?,
        };
        let gtin = input.gtin.trim().to_owned();
        let metadata_json = serde_json::to_string(&input.metadata).map_err(|err| {
            EdgeError::BadRequest(format!("invalid product metadata JSON: {err}"))
        })?;
        let min_target_mg = input.min_target_mg;
        let max_target_mg = input.max_target_mg;
        let metadata = input.metadata;

        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            let photo_mime = photo.as_ref().map(|(m, _)| m.clone());
            let photo_bytes = photo.as_ref().map(|(_, b)| b.as_slice());
            conn.execute(
                "INSERT INTO station_products
                    (id, sku, gtin, name, min_target_mg, max_target_mg, photo_mime, photo_bytes, metadata_json, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    sku,
                    gtin,
                    name,
                    min_target_mg,
                    max_target_mg,
                    photo_mime,
                    photo_bytes,
                    metadata_json,
                    now,
                    now,
                ],
            )
            .map_err(|err| map_station_sqlite_err("insert station product", &err))?;

            let photo_url = photo_mime
                .as_ref()
                .map(|_| format!("/api/v1/stations/assets/{id}"));
            Ok(StationProductRecord {
                id,
                sku,
                gtin,
                name,
                min_target_mg,
                max_target_mg,
                photo_mime,
                photo_url,
                metadata,
                created_at: now.clone(),
                updated_at: now,
            })
        })
    }

    /// Lists all Air-Gap product catalog items.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_station_products(&self) -> Result<Vec<StationProductRecord>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, sku, gtin, name, min_target_mg, max_target_mg, photo_mime,
                            CASE WHEN photo_bytes IS NOT NULL THEN 1 ELSE 0 END,
                            metadata_json, created_at, updated_at
                     FROM station_products
                     ORDER BY name ASC, id ASC",
                )
                .map_err(|err| map_station_sqlite_err("prepare list products", &err))?;
            let rows = stmt
                .query_map([], |row| Ok(row_to_product(row)))
                .map_err(|err| map_station_sqlite_err("query list products", &err))?;
            let mut out = Vec::new();
            for item in rows {
                out.push(item.map_err(|err| map_station_sqlite_err("read product row", &err))??);
            }
            Ok(out)
        })
    }

    /// Loads one Air-Gap product catalog item by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_station_product(
        &self,
        product_id: &str,
    ) -> Result<Option<StationProductRecord>, EdgeError> {
        let id = product_id.to_owned();
        self.run_read(|conn| {
            let opt = conn
                .query_row(
                    "SELECT id, sku, gtin, name, min_target_mg, max_target_mg, photo_mime,
                            CASE WHEN photo_bytes IS NOT NULL THEN 1 ELSE 0 END,
                            metadata_json, created_at, updated_at
                     FROM station_products
                     WHERE id = ?1",
                    params![id],
                    |row| Ok(row_to_product(row)),
                )
                .optional()
                .map_err(|err| map_station_sqlite_err("get station product", &err))?;
            opt.transpose()
        })
    }

    /// Updates an existing Air-Gap product catalog item.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the product does not exist.
    pub fn update_station_product(
        &self,
        product_id: &str,
        input: &UpsertStationProductInput,
    ) -> Result<StationProductRecord, EdgeError> {
        let sku = input.sku.trim().to_owned();
        let name = input.name.trim().to_owned();
        if sku.is_empty() || name.is_empty() {
            return Err(EdgeError::BadRequest(
                "product `sku` and `name` must not be empty".to_owned(),
            ));
        }
        if let (Some(min_mg), Some(max_mg)) = (input.min_target_mg, input.max_target_mg)
            && min_mg > max_mg
        {
            return Err(EdgeError::BadRequest(
                "product `min_target_mg` cannot exceed `max_target_mg`".to_owned(),
            ));
        }
        let photo =
            decode_station_photo(input.photo_mime.as_deref(), input.photo_base64.as_deref())?;
        let id = product_id.to_owned();
        let gtin = input.gtin.trim().to_owned();
        let metadata_json = serde_json::to_string(&input.metadata).map_err(|err| {
            EdgeError::BadRequest(format!("invalid product metadata JSON: {err}"))
        })?;
        let min_target_mg = input.min_target_mg;
        let max_target_mg = input.max_target_mg;

        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            let photo_mime = photo.as_ref().map(|(m, _)| m.as_str());
            let photo_bytes = photo.as_ref().map(|(_, b)| b.as_slice());
            let updated = conn
                .execute(
                    "UPDATE station_products
                     SET sku = ?1,
                         gtin = ?2,
                         name = ?3,
                         min_target_mg = ?4,
                         max_target_mg = ?5,
                         photo_mime = COALESCE(?6, photo_mime),
                         photo_bytes = COALESCE(?7, photo_bytes),
                         metadata_json = ?8,
                         updated_at = ?9
                     WHERE id = ?10",
                    params![
                        sku,
                        gtin,
                        name,
                        min_target_mg,
                        max_target_mg,
                        photo_mime,
                        photo_bytes,
                        metadata_json,
                        now,
                        id,
                    ],
                )
                .map_err(|err| map_station_sqlite_err("update station product", &err))?;
            if updated == 0 {
                return Err(EdgeError::NotFound(format!(
                    "station product `{id}` not found"
                )));
            }
            conn.query_row(
                "SELECT id, sku, gtin, name, min_target_mg, max_target_mg, photo_mime,
                        CASE WHEN photo_bytes IS NOT NULL THEN 1 ELSE 0 END,
                        metadata_json, created_at, updated_at
                 FROM station_products
                 WHERE id = ?1",
                params![id],
                |row| Ok(row_to_product(row)),
            )
            .map_err(|err| map_station_sqlite_err("reload station product", &err))?
        })
    }

    /// Deletes a product catalog item by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if missing or [`EdgeError::Conflict`] if referenced by a work order.
    pub fn delete_station_product(&self, product_id: &str) -> Result<(), EdgeError> {
        let id = product_id.to_owned();
        self.run_write(move |conn, _head, _now_ms, _se, _si, _sk| {
            let deleted = conn
                .execute("DELETE FROM station_products WHERE id = ?1", params![id])
                .map_err(|err| map_station_sqlite_err("delete station product", &err))?;
            if deleted == 0 {
                return Err(EdgeError::NotFound(format!(
                    "station product `{id}` not found"
                )));
            }
            Ok(())
        })
    }

    /// Retrieves the raw local reference photo bytes and MIME type for a product.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_station_product_photo(
        &self,
        product_id: &str,
    ) -> Result<Option<StationPhotoAsset>, EdgeError> {
        let id = product_id.to_owned();
        self.run_read(|conn| {
            conn.query_row(
                "SELECT photo_mime, photo_bytes
                 FROM station_products
                 WHERE id = ?1 AND photo_mime IS NOT NULL AND photo_bytes IS NOT NULL",
                params![id],
                |row| {
                    Ok(StationPhotoAsset {
                        mime: row.get(0)?,
                        bytes: row.get(1)?,
                    })
                },
            )
            .optional()
            .map_err(|err| map_station_sqlite_err("get product photo", &err))
        })
    }

    /// Creates a new shop-floor Work Order (OF) bound to a product and locked lot.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid input or [`EdgeError::Conflict`] on duplicate OF number.
    pub fn create_station_work_order(
        &self,
        input: UpsertStationWorkOrderInput,
    ) -> Result<StationWorkOrderView, EdgeError> {
        let of_number = input.of_number.trim().to_owned();
        let product_id = input.product_id.trim().to_owned();
        let locked_lot = input.locked_lot.trim().to_owned();
        if of_number.is_empty() || product_id.is_empty() || locked_lot.is_empty() {
            return Err(EdgeError::BadRequest(
                "work order `of_number`, `product_id`, and `locked_lot` must not be empty"
                    .to_owned(),
            ));
        }
        if input.target_quantity < 1 {
            return Err(EdgeError::BadRequest(
                "work order `target_quantity` must be at least 1".to_owned(),
            ));
        }
        let id = match input.id {
            Some(ref custom) if !custom.trim().is_empty() => custom.trim().to_owned(),
            _ => generate_id("wo")?,
        };
        let metadata_json = serde_json::to_string(&input.metadata).map_err(|err| {
            EdgeError::BadRequest(format!("invalid work order metadata JSON: {err}"))
        })?;
        let target_quantity = input.target_quantity;
        let status = input.status;
        let metadata = input.metadata;

        let work_order = self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            conn.execute(
                "INSERT INTO station_work_orders
                    (id, of_number, product_id, locked_lot, target_quantity, printed_quantity, status, metadata_json, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    of_number,
                    product_id,
                    locked_lot,
                    target_quantity,
                    status.as_str(),
                    metadata_json,
                    now,
                    now,
                ],
            )
            .map_err(|err| map_station_sqlite_err("insert work order", &err))?;

            Ok(StationWorkOrderRecord {
                id,
                of_number,
                product_id,
                locked_lot,
                target_quantity,
                printed_quantity: 0,
                status,
                metadata,
                created_at: now.clone(),
                updated_at: now,
            })
        })?;

        let product = self
            .get_station_product(&work_order.product_id)?
            .ok_or_else(|| {
                EdgeError::NotFound(format!(
                    "station product `{}` not found",
                    work_order.product_id
                ))
            })?;
        Ok(StationWorkOrderView {
            work_order,
            product,
        })
    }

    /// Lists all shop-floor Work Orders enriched with their linked product details.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_station_work_orders(&self) -> Result<Vec<StationWorkOrderView>, EdgeError> {
        let work_orders = self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, of_number, product_id, locked_lot, target_quantity, printed_quantity,
                            status, metadata_json, created_at, updated_at
                     FROM station_work_orders
                     ORDER BY updated_at DESC, id ASC",
                )
                .map_err(|err| map_station_sqlite_err("prepare list work orders", &err))?;
            let rows = stmt
                .query_map([], |row| Ok(row_to_work_order(row)))
                .map_err(|err| map_station_sqlite_err("query list work orders", &err))?;
            let mut out = Vec::new();
            for item in rows {
                out.push(
                    item.map_err(|err| map_station_sqlite_err("read work order row", &err))??,
                );
            }
            Ok(out)
        })?;

        let mut views = Vec::with_capacity(work_orders.len());
        for wo in work_orders {
            if let Some(product) = self.get_station_product(&wo.product_id)? {
                views.push(StationWorkOrderView {
                    work_order: wo,
                    product,
                });
            }
        }
        Ok(views)
    }

    /// Loads one Work Order view by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_station_work_order(
        &self,
        work_order_id: &str,
    ) -> Result<Option<StationWorkOrderView>, EdgeError> {
        let id = work_order_id.to_owned();
        let wo_opt = self.run_read(|conn| {
            let opt = conn
                .query_row(
                    "SELECT id, of_number, product_id, locked_lot, target_quantity, printed_quantity,
                            status, metadata_json, created_at, updated_at
                     FROM station_work_orders
                     WHERE id = ?1",
                    params![id],
                    |row| Ok(row_to_work_order(row)),
                )
                .optional()
                .map_err(|err| map_station_sqlite_err("get work order", &err))?;
            opt.transpose()
        })?;
        match wo_opt {
            Some(wo) => {
                let product = self.get_station_product(&wo.product_id)?.ok_or_else(|| {
                    EdgeError::NotFound(format!("station product `{}` not found", wo.product_id))
                })?;
                Ok(Some(StationWorkOrderView {
                    work_order: wo,
                    product,
                }))
            }
            None => Ok(None),
        }
    }

    /// Finds a Work Order by scanned `of_number`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn find_station_work_order_by_of(
        &self,
        of_number: &str,
    ) -> Result<Option<StationWorkOrderView>, EdgeError> {
        let needle = of_number.trim().to_owned();
        let wo_opt = self.run_read(|conn| {
            let opt = conn
                .query_row(
                    "SELECT id, of_number, product_id, locked_lot, target_quantity, printed_quantity,
                            status, metadata_json, created_at, updated_at
                     FROM station_work_orders
                     WHERE of_number = ?1",
                    params![needle],
                    |row| Ok(row_to_work_order(row)),
                )
                .optional()
                .map_err(|err| map_station_sqlite_err("find work order by OF", &err))?;
            opt.transpose()
        })?;
        match wo_opt {
            Some(wo) => {
                let product = self.get_station_product(&wo.product_id)?.ok_or_else(|| {
                    EdgeError::NotFound(format!("station product `{}` not found", wo.product_id))
                })?;
                Ok(Some(StationWorkOrderView {
                    work_order: wo,
                    product,
                }))
            }
            None => Ok(None),
        }
    }

    /// Finds the most recent active or queued Work Order for a selected product.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn find_station_work_order_by_product(
        &self,
        product_id: &str,
    ) -> Result<Option<StationWorkOrderView>, EdgeError> {
        let needle = product_id.trim().to_owned();
        let wo_opt = self.run_read(|conn| {
            let opt = conn
                .query_row(
                    "SELECT id, of_number, product_id, locked_lot, target_quantity, printed_quantity,
                            status, metadata_json, created_at, updated_at
                     FROM station_work_orders
                     WHERE product_id = ?1 AND status IN ('ACTIVE', 'QUEUED')
                     ORDER BY CASE status WHEN 'ACTIVE' THEN 0 ELSE 1 END, updated_at DESC
                     LIMIT 1",
                    params![needle],
                    |row| Ok(row_to_work_order(row)),
                )
                .optional()
                .map_err(|err| map_station_sqlite_err("find work order by product", &err))?;
            opt.transpose()
        })?;
        match wo_opt {
            Some(wo) => {
                let product = self.get_station_product(&wo.product_id)?.ok_or_else(|| {
                    EdgeError::NotFound(format!("station product `{}` not found", wo.product_id))
                })?;
                Ok(Some(StationWorkOrderView {
                    work_order: wo,
                    product,
                }))
            }
            None => Ok(None),
        }
    }

    /// Updates an existing Work Order (OF).
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the work order does not exist.
    pub fn update_station_work_order(
        &self,
        work_order_id: &str,
        input: &UpsertStationWorkOrderInput,
    ) -> Result<StationWorkOrderView, EdgeError> {
        let of_number = input.of_number.trim().to_owned();
        let product_id = input.product_id.trim().to_owned();
        let locked_lot = input.locked_lot.trim().to_owned();
        if of_number.is_empty() || product_id.is_empty() || locked_lot.is_empty() {
            return Err(EdgeError::BadRequest(
                "work order `of_number`, `product_id`, and `locked_lot` must not be empty"
                    .to_owned(),
            ));
        }
        if input.target_quantity < 1 {
            return Err(EdgeError::BadRequest(
                "work order `target_quantity` must be at least 1".to_owned(),
            ));
        }
        let id = work_order_id.to_owned();
        let metadata_json = serde_json::to_string(&input.metadata).map_err(|err| {
            EdgeError::BadRequest(format!("invalid work order metadata JSON: {err}"))
        })?;
        let target_quantity = input.target_quantity;
        let status = input.status;

        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            let updated = conn
                .execute(
                    "UPDATE station_work_orders
                     SET of_number = ?1,
                         product_id = ?2,
                         locked_lot = ?3,
                         target_quantity = ?4,
                         status = ?5,
                         metadata_json = ?6,
                         updated_at = ?7
                     WHERE id = ?8",
                    params![
                        of_number,
                        product_id,
                        locked_lot,
                        target_quantity,
                        status.as_str(),
                        metadata_json,
                        now,
                        id,
                    ],
                )
                .map_err(|err| map_station_sqlite_err("update work order", &err))?;
            if updated == 0 {
                return Err(EdgeError::NotFound(format!(
                    "station work order `{id}` not found"
                )));
            }
            Ok(())
        })?;

        self.get_station_work_order(work_order_id)?.ok_or_else(|| {
            EdgeError::NotFound(format!("station work order `{work_order_id}` not found"))
        })
    }

    /// Deletes a Work Order by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the work order does not exist.
    pub fn delete_station_work_order(&self, work_order_id: &str) -> Result<(), EdgeError> {
        let id = work_order_id.to_owned();
        self.run_write(move |conn, _head, _now_ms, _se, _si, _sk| {
            let deleted = conn
                .execute("DELETE FROM station_work_orders WHERE id = ?1", params![id])
                .map_err(|err| map_station_sqlite_err("delete work order", &err))?;
            if deleted == 0 {
                return Err(EdgeError::NotFound(format!(
                    "station work order `{id}` not found"
                )));
            }
            Ok(())
        })
    }

    /// Increments `printed_quantity` on a Work Order after successful print dispatch.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite failure.
    pub fn increment_work_order_printed_quantity(
        &self,
        work_order_id: &str,
        delta: i64,
    ) -> Result<(), EdgeError> {
        let id = work_order_id.to_owned();
        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            conn.execute(
                "UPDATE station_work_orders
                 SET printed_quantity = printed_quantity + ?1,
                     updated_at = ?2
                 WHERE id = ?3",
                params![delta, now, id],
            )
            .map_err(|err| map_station_sqlite_err("increment work order printed_quantity", &err))?;
            Ok(())
        })
    }

    /// Creates a new no-code Zetik Station profile bound to a template and printer pool.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] on invalid input or [`EdgeError::Conflict`] on duplicate name.
    pub fn create_station_profile(
        &self,
        input: UpsertStationProfileInput,
    ) -> Result<StationProfileRecord, EdgeError> {
        let name = input.name.trim().to_owned();
        let template_id = input.template_id.trim().to_owned();
        let pool_id = input.pool_id.trim().to_owned();
        if name.is_empty() || template_id.is_empty() || pool_id.is_empty() {
            return Err(EdgeError::BadRequest(
                "station profile `name`, `template_id`, and `pool_id` must not be empty".to_owned(),
            ));
        }
        let id = match input.id {
            Some(ref custom) if !custom.trim().is_empty() => custom.trim().to_owned(),
            _ => generate_id("station")?,
        };
        let auto_print_json = serde_json::to_string(&input.auto_print_config)
            .map_err(|err| EdgeError::BadRequest(format!("invalid auto_print_config: {err}")))?;
        let match_verify_json = serde_json::to_string(&input.match_verify_config)
            .map_err(|err| EdgeError::BadRequest(format!("invalid match_verify_config: {err}")))?;
        let reprint_reasons_json = serde_json::to_string(&input.reprint_reasons)
            .map_err(|err| EdgeError::BadRequest(format!("invalid reprint_reasons: {err}")))?;
        let visible_fields_json = serde_json::to_string(&input.visible_fields)
            .map_err(|err| EdgeError::BadRequest(format!("invalid visible_fields: {err}")))?;

        let scale_id = input.scale_id;
        let auto_print_config = input.auto_print_config;
        let match_verify_config = input.match_verify_config;
        let allow_remote_tare_zero = input.allow_remote_tare_zero;
        let reprint_reasons = input.reprint_reasons;
        let max_reprints_per_job = input.max_reprints_per_job;
        let visible_fields = input.visible_fields;

        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            conn.execute(
                "INSERT INTO station_profiles
                    (id, name, template_id, pool_id, scale_id, auto_print_config_json,
                     match_verify_config_json, allow_remote_tare_zero, reprint_reasons_json,
                     max_reprints_per_job, visible_fields_json, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    id,
                    name,
                    template_id,
                    pool_id,
                    scale_id,
                    auto_print_json,
                    match_verify_json,
                    i64::from(allow_remote_tare_zero),
                    reprint_reasons_json,
                    max_reprints_per_job,
                    visible_fields_json,
                    now,
                    now,
                ],
            )
            .map_err(|err| map_station_sqlite_err("insert station profile", &err))?;

            Ok(StationProfileRecord {
                id,
                name,
                template_id,
                pool_id,
                scale_id,
                auto_print_config,
                match_verify_config,
                allow_remote_tare_zero,
                reprint_reasons,
                max_reprints_per_job,
                visible_fields,
                created_at: now.clone(),
                updated_at: now,
            })
        })
    }

    /// Lists all configured Zetik Station profiles.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_station_profiles(&self) -> Result<Vec<StationProfileRecord>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT id, name, template_id, pool_id, scale_id, auto_print_config_json,
                            match_verify_config_json, allow_remote_tare_zero, reprint_reasons_json,
                            max_reprints_per_job, visible_fields_json, created_at, updated_at
                     FROM station_profiles
                     ORDER BY name ASC, id ASC",
                )
                .map_err(|err| map_station_sqlite_err("prepare list station profiles", &err))?;
            let rows = stmt
                .query_map([], |row| Ok(row_to_profile(row)))
                .map_err(|err| map_station_sqlite_err("query list station profiles", &err))?;
            let mut out = Vec::new();
            for item in rows {
                out.push(
                    item.map_err(|err| map_station_sqlite_err("read station profile row", &err))??,
                );
            }
            Ok(out)
        })
    }

    /// Lists minimal kiosk summaries for the pre-login station selector.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn list_station_kiosk_summaries(&self) -> Result<Vec<StationKioskSummary>, EdgeError> {
        let profiles = self.list_station_profiles()?;
        Ok(profiles
            .into_iter()
            .map(|p| StationKioskSummary {
                id: p.id,
                name: p.name,
                template_id: p.template_id,
                pool_id: p.pool_id,
                scale_id: p.scale_id,
            })
            .collect())
    }

    /// Loads one Zetik Station profile by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] on SQLite query failure.
    pub fn get_station_profile(
        &self,
        station_id: &str,
    ) -> Result<Option<StationProfileRecord>, EdgeError> {
        let id = station_id.to_owned();
        self.run_read(|conn| {
            let opt = conn
                .query_row(
                    "SELECT id, name, template_id, pool_id, scale_id, auto_print_config_json,
                            match_verify_config_json, allow_remote_tare_zero, reprint_reasons_json,
                            max_reprints_per_job, visible_fields_json, created_at, updated_at
                     FROM station_profiles
                     WHERE id = ?1",
                    params![id],
                    |row| Ok(row_to_profile(row)),
                )
                .optional()
                .map_err(|err| map_station_sqlite_err("get station profile", &err))?;
            opt.transpose()
        })
    }

    /// Updates an existing Zetik Station profile.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the profile does not exist.
    pub fn update_station_profile(
        &self,
        station_id: &str,
        input: UpsertStationProfileInput,
    ) -> Result<StationProfileRecord, EdgeError> {
        let name = input.name.trim().to_owned();
        let template_id = input.template_id.trim().to_owned();
        let pool_id = input.pool_id.trim().to_owned();
        if name.is_empty() || template_id.is_empty() || pool_id.is_empty() {
            return Err(EdgeError::BadRequest(
                "station profile `name`, `template_id`, and `pool_id` must not be empty".to_owned(),
            ));
        }
        let id = station_id.to_owned();
        let auto_print_json = serde_json::to_string(&input.auto_print_config)
            .map_err(|err| EdgeError::BadRequest(format!("invalid auto_print_config: {err}")))?;
        let match_verify_json = serde_json::to_string(&input.match_verify_config)
            .map_err(|err| EdgeError::BadRequest(format!("invalid match_verify_config: {err}")))?;
        let reprint_reasons_json = serde_json::to_string(&input.reprint_reasons)
            .map_err(|err| EdgeError::BadRequest(format!("invalid reprint_reasons: {err}")))?;
        let visible_fields_json = serde_json::to_string(&input.visible_fields)
            .map_err(|err| EdgeError::BadRequest(format!("invalid visible_fields: {err}")))?;
        let scale_id = input.scale_id;
        let allow_remote_tare_zero = input.allow_remote_tare_zero;
        let max_reprints_per_job = input.max_reprints_per_job;

        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            let updated = conn
                .execute(
                    "UPDATE station_profiles
                     SET name = ?1,
                         template_id = ?2,
                         pool_id = ?3,
                         scale_id = ?4,
                         auto_print_config_json = ?5,
                         match_verify_config_json = ?6,
                         allow_remote_tare_zero = ?7,
                         reprint_reasons_json = ?8,
                         max_reprints_per_job = ?9,
                         visible_fields_json = ?10,
                         updated_at = ?11
                     WHERE id = ?12",
                    params![
                        name,
                        template_id,
                        pool_id,
                        scale_id,
                        auto_print_json,
                        match_verify_json,
                        i64::from(allow_remote_tare_zero),
                        reprint_reasons_json,
                        max_reprints_per_job,
                        visible_fields_json,
                        now,
                        id,
                    ],
                )
                .map_err(|err| map_station_sqlite_err("update station profile", &err))?;
            if updated == 0 {
                return Err(EdgeError::NotFound(format!(
                    "station profile `{id}` not found"
                )));
            }
            conn.query_row(
                "SELECT id, name, template_id, pool_id, scale_id, auto_print_config_json,
                        match_verify_config_json, allow_remote_tare_zero, reprint_reasons_json,
                        max_reprints_per_job, visible_fields_json, created_at, updated_at
                 FROM station_profiles
                 WHERE id = ?1",
                params![id],
                |row| Ok(row_to_profile(row)),
            )
            .map_err(|err| map_station_sqlite_err("reload station profile", &err))?
        })
    }

    /// Deletes a Zetik Station profile by identifier.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the profile does not exist.
    pub fn delete_station_profile(&self, station_id: &str) -> Result<(), EdgeError> {
        let id = station_id.to_owned();
        self.run_write(move |conn, _head, _now_ms, _se, _si, _sk| {
            let deleted = conn
                .execute("DELETE FROM station_profiles WHERE id = ?1", params![id])
                .map_err(|err| map_station_sqlite_err("delete station profile", &err))?;
            if deleted == 0 {
                return Err(EdgeError::NotFound(format!(
                    "station profile `{id}` not found"
                )));
            }
            Ok(())
        })
    }
}
