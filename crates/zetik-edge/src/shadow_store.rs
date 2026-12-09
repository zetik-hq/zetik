//! SQLite and file persistence of shadow campaigns, sinks, and captures on [`EdgeStore`].
//!
//! Capture metadata lives in `shadow_captures`. The raw stream of a capture is a file
//! named by its lowercase hexadecimal `SHA-256` in [`EdgeStore::shadow_capture_dir`],
//! so identical streams share one file.

// Rust guideline compliant 2026-12-09

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension as _, Row, TransactionBehavior, params};
use zetik_crypto::compute_sha256;

use crate::auth::{encode_hex, generate_id};
use crate::clock::format_unix_ms_rfc3339;
use crate::error::EdgeError;
use crate::shadow::{
    CreateShadowCampaignInput, CreateShadowSinkInput, DEFAULT_SHADOW_SINK_DPI,
    DEFAULT_SHADOW_SIZE_CAP_BYTES, NewShadowCapture, ShadowCampaignRecord, ShadowCampaignStatus,
    ShadowCaptureOutcome, ShadowCaptureRecord, ShadowLanguage, ShadowPurgeReport, ShadowReplyMode,
    ShadowSinkRecord, ShadowVerdict,
};
use crate::store::EdgeStore;

/// Length of a lowercase hexadecimal `SHA-256` digest.
const SHA256_HEX_LEN: usize = 64;

const CAMPAIGN_COLUMNS: &str = "c.id, c.name, c.site_id, c.status, c.size_cap_bytes,
    (SELECT COALESCE(SUM(k.size_bytes), 0) FROM shadow_captures k WHERE k.campaign_id = c.id),
    c.opened_at, c.closed_at, c.capture_stopped_at, c.watched_folder, c.raw_purged_at,
    c.watched_folder_dpi";

const SINK_COLUMNS: &str = "id, campaign_id, name, tcp_port, dpi, language, reply_mode, created_at";

const CAPTURE_COLUMNS: &str =
    "id, campaign_id, sink_id, captured_at, sha256, size_bytes, language, reply, verdict";

fn map_shadow_sqlite_err(context: &str, err: &rusqlite::Error) -> EdgeError {
    if let rusqlite::Error::SqliteFailure(code, _) = err
        && code.code == rusqlite::ErrorCode::ConstraintViolation
    {
        return EdgeError::Conflict(format!("{context}: {err}"));
    }
    EdgeError::Storage(format!("{context}: {err}"))
}

fn to_u64(value: i64, column: &str) -> Result<u64, EdgeError> {
    u64::try_from(value)
        .map_err(|_| EdgeError::Storage(format!("negative value in shadow column `{column}`")))
}

fn to_i64(value: u64, what: &str) -> Result<i64, EdgeError> {
    i64::try_from(value).map_err(|_| EdgeError::BadRequest(format!("{what} is too large")))
}

/// Raw campaign row, converted to a record outside the `rusqlite` row closure.
type CampaignRow = (
    String,
    String,
    String,
    String,
    i64,
    i64,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    u32,
);

fn read_campaign_row(row: &Row<'_>) -> rusqlite::Result<CampaignRow> {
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
    ))
}

fn campaign_from_row(raw: CampaignRow) -> Result<ShadowCampaignRecord, EdgeError> {
    let (
        id,
        name,
        site_id,
        status,
        cap,
        captured,
        opened_at,
        closed_at,
        capture_stopped_at,
        watched_folder,
        raw_purged_at,
        watched_folder_dpi,
    ) = raw;
    Ok(ShadowCampaignRecord {
        id,
        name,
        site_id,
        status: ShadowCampaignStatus::parse(&status)?,
        size_cap_bytes: to_u64(cap, "size_cap_bytes")?,
        captured_bytes: to_u64(captured, "size_bytes")?,
        opened_at,
        closed_at,
        capture_stopped_at,
        watched_folder,
        watched_folder_dpi,
        raw_purged_at,
    })
}

fn query_campaigns(
    conn: &Connection,
    sql: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<Vec<ShadowCampaignRecord>, EdgeError> {
    let mut stmt = conn
        .prepare(sql)
        .map_err(|err| map_shadow_sqlite_err("prepare shadow campaigns", &err))?;
    let rows = stmt
        .query_map(args, read_campaign_row)
        .map_err(|err| map_shadow_sqlite_err("query shadow campaigns", &err))?;
    let mut campaigns = Vec::new();
    for row in rows {
        let raw = row.map_err(|err| map_shadow_sqlite_err("read shadow campaign", &err))?;
        campaigns.push(campaign_from_row(raw)?);
    }
    Ok(campaigns)
}

/// Returns the latest closing time a campaign due for the purge can have.
fn purge_cutoff(now_ms: i64, delay: Duration) -> String {
    let delay_ms = i64::try_from(delay.as_millis()).unwrap_or(i64::MAX);
    format_unix_ms_rfc3339(now_ms.saturating_sub(delay_ms))
}

/// Lists the campaigns closed at or before `cutoff` that are not purged, oldest first.
fn due_for_purge(conn: &Connection, cutoff: &str) -> Result<Vec<String>, EdgeError> {
    // RFC 3339 timestamps of this store have a fixed width, so they sort as text.
    let mut stmt = conn
        .prepare(
            "SELECT id FROM shadow_campaigns
             WHERE status = 'CLOSED' AND raw_purged_at IS NULL AND closed_at <= ?1
             ORDER BY closed_at, id",
        )
        .map_err(|err| map_shadow_sqlite_err("prepare shadow purge", &err))?;
    let rows = stmt
        .query_map(params![cutoff], |row| row.get(0))
        .map_err(|err| map_shadow_sqlite_err("query shadow purge", &err))?;
    rows.collect::<rusqlite::Result<_>>()
        .map_err(|err| map_shadow_sqlite_err("read shadow purge", &err))
}

fn load_campaign(conn: &Connection, campaign_id: &str) -> Result<ShadowCampaignRecord, EdgeError> {
    let raw = conn
        .query_row(
            &format!("SELECT {CAMPAIGN_COLUMNS} FROM shadow_campaigns c WHERE c.id = ?1"),
            params![campaign_id],
            read_campaign_row,
        )
        .optional()
        .map_err(|err| map_shadow_sqlite_err("load shadow campaign", &err))?
        .ok_or_else(|| EdgeError::NotFound(format!("shadow campaign `{campaign_id}` not found")))?;
    campaign_from_row(raw)
}

type SinkRow = (String, String, String, i64, i64, String, String, String);

fn read_sink_row(row: &Row<'_>) -> rusqlite::Result<SinkRow> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
    ))
}

fn sink_from_row(raw: SinkRow) -> Result<ShadowSinkRecord, EdgeError> {
    let (id, campaign_id, name, tcp_port, dpi, language, reply_mode, created_at) = raw;
    Ok(ShadowSinkRecord {
        id,
        campaign_id,
        name,
        tcp_port: u16::try_from(tcp_port)
            .map_err(|_| EdgeError::Storage("shadow sink port out of range".to_owned()))?,
        dpi: u32::try_from(dpi)
            .map_err(|_| EdgeError::Storage("shadow sink dpi out of range".to_owned()))?,
        language: ShadowLanguage::parse(&language)?,
        reply_mode: ShadowReplyMode::parse(&reply_mode)?,
        created_at,
    })
}

fn query_sinks(
    conn: &Connection,
    sql: &str,
    args: &[&dyn rusqlite::ToSql],
) -> Result<Vec<ShadowSinkRecord>, EdgeError> {
    let mut stmt = conn
        .prepare(sql)
        .map_err(|err| map_shadow_sqlite_err("prepare shadow sinks", &err))?;
    let rows = stmt
        .query_map(args, read_sink_row)
        .map_err(|err| map_shadow_sqlite_err("query shadow sinks", &err))?;
    let mut sinks = Vec::new();
    for row in rows {
        let raw = row.map_err(|err| map_shadow_sqlite_err("read shadow sink", &err))?;
        sinks.push(sink_from_row(raw)?);
    }
    Ok(sinks)
}

fn validate_sha256_hex(sha256: &str) -> Result<(), EdgeError> {
    let well_formed = sha256.len() == SHA256_HEX_LEN
        && sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if well_formed {
        Ok(())
    } else {
        Err(EdgeError::BadRequest(
            "capture digest must be 64 lowercase hexadecimal characters".to_owned(),
        ))
    }
}

/// Writes `stream` as `<dir>/<sha256>` unless that file already exists.
fn store_stream_file(
    dir: &Path,
    sha256: &str,
    capture_id: &str,
    stream: &[u8],
) -> Result<(), EdgeError> {
    fs::create_dir_all(dir)?;
    let target = dir.join(sha256);
    if target.try_exists()? {
        return Ok(());
    }
    // Write beside the target, then rename: a crash never leaves a truncated
    // file under a digest name.
    let staging = dir.join(format!("{sha256}.{capture_id}.tmp"));
    fs::write(&staging, stream)?;
    fs::rename(&staging, &target)?;
    Ok(())
}

impl EdgeStore {
    /// Opens a shadow campaign.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if the name or site is blank or the size cap
    /// is zero, and [`EdgeError::Storage`] if the write fails.
    pub fn create_shadow_campaign(
        &self,
        input: &CreateShadowCampaignInput,
    ) -> Result<ShadowCampaignRecord, EdgeError> {
        let name = input.name.trim().to_owned();
        let site_id = input.site_id.trim().to_owned();
        if name.is_empty() || site_id.is_empty() {
            return Err(EdgeError::BadRequest(
                "shadow campaign name and site_id must not be blank".to_owned(),
            ));
        }
        let size_cap_bytes = input
            .size_cap_bytes
            .unwrap_or(DEFAULT_SHADOW_SIZE_CAP_BYTES);
        if size_cap_bytes == 0 {
            return Err(EdgeError::BadRequest(
                "shadow campaign size_cap_bytes must be positive".to_owned(),
            ));
        }
        let cap = to_i64(size_cap_bytes, "shadow campaign size_cap_bytes")?;
        let id = generate_id("shc")?;

        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let opened_at = format_unix_ms_rfc3339(now_ms);
            conn.execute(
                "INSERT INTO shadow_campaigns (id, name, site_id, status, size_cap_bytes, opened_at)
                 VALUES (?1, ?2, ?3, 'OPEN', ?4, ?5)",
                params![id, name, site_id, cap, opened_at],
            )
            .map_err(|err| map_shadow_sqlite_err("insert shadow campaign", &err))?;
            Ok(ShadowCampaignRecord {
                id,
                name,
                site_id,
                status: ShadowCampaignStatus::Open,
                size_cap_bytes,
                captured_bytes: 0,
                opened_at,
                closed_at: None,
                capture_stopped_at: None,
                watched_folder: None,
                watched_folder_dpi: DEFAULT_SHADOW_SINK_DPI,
                raw_purged_at: None,
            })
        })
    }

    /// Returns one shadow campaign.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if no campaign has this identifier.
    pub fn get_shadow_campaign(
        &self,
        campaign_id: &str,
    ) -> Result<ShadowCampaignRecord, EdgeError> {
        self.run_read(|conn| load_campaign(conn, campaign_id))
    }

    /// Lists all shadow campaigns, most recently opened first.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] if the read fails.
    pub fn list_shadow_campaigns(&self) -> Result<Vec<ShadowCampaignRecord>, EdgeError> {
        self.run_read(|conn| {
            query_campaigns(
                conn,
                &format!(
                    "SELECT {CAMPAIGN_COLUMNS} FROM shadow_campaigns c
                     ORDER BY c.opened_at DESC, c.id"
                ),
                &[],
            )
        })
    }

    /// Lists the open campaigns that watch a folder, oldest first.
    pub(crate) fn list_shadow_watching_campaigns(
        &self,
    ) -> Result<Vec<ShadowCampaignRecord>, EdgeError> {
        self.run_read(|conn| {
            query_campaigns(
                conn,
                &format!(
                    "SELECT {CAMPAIGN_COLUMNS} FROM shadow_campaigns c
                     WHERE c.status = 'OPEN' AND c.watched_folder IS NOT NULL
                     ORDER BY c.opened_at, c.id"
                ),
                &[],
            )
        })
    }

    /// Sets or clears the watched folder of an open campaign.
    ///
    /// The caller, [`EdgeServer::set_shadow_watched_folder`](crate::EdgeServer),
    /// has confined the path to the drop root and made it canonical, so two open
    /// campaigns watching one folder are found by comparing the stored paths.
    /// `dpi` is the print density of the dropped files; the campaign keeps its
    /// current density when it is `None`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if the path is not absolute or `dpi` is
    /// zero, [`EdgeError::NotFound`] if the campaign does not exist, and
    /// [`EdgeError::Conflict`] if it is closed or another open campaign already
    /// watches this folder.
    pub(crate) fn set_shadow_watched_folder(
        &self,
        campaign_id: &str,
        path: Option<&str>,
        dpi: Option<u32>,
    ) -> Result<ShadowCampaignRecord, EdgeError> {
        if dpi == Some(0) {
            return Err(EdgeError::BadRequest(
                "shadow watched folder dpi must be positive".to_owned(),
            ));
        }
        let folder = path.map(str::trim).filter(|path| !path.is_empty());
        if let Some(folder) = folder
            && !Path::new(folder).is_absolute()
        {
            return Err(EdgeError::BadRequest(
                "shadow watched folder must be an absolute path".to_owned(),
            ));
        }
        let folder = folder.map(str::to_owned);
        let id = campaign_id.to_owned();
        self.run_write(move |conn, _head, _now_ms, _se, _si, _sk| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_shadow_sqlite_err("begin shadow watched folder tx", &err))?;
            let campaign = load_campaign(&tx, &id)?;
            if campaign.status != ShadowCampaignStatus::Open {
                return Err(EdgeError::Conflict(format!(
                    "shadow campaign `{}` is closed",
                    campaign.id
                )));
            }
            if let Some(folder) = &folder {
                let taken: bool = tx
                    .query_row(
                        "SELECT EXISTS (
                             SELECT 1 FROM shadow_campaigns
                             WHERE watched_folder = ?1 AND status = 'OPEN' AND id <> ?2
                         )",
                        params![folder, id],
                        |row| row.get(0),
                    )
                    .map_err(|err| map_shadow_sqlite_err("check shadow watched folder", &err))?;
                if taken {
                    return Err(EdgeError::Conflict(format!(
                        "folder `{folder}` is already watched by another open shadow campaign"
                    )));
                }
            }
            let dpi = dpi.unwrap_or(campaign.watched_folder_dpi);
            tx.execute(
                "UPDATE shadow_campaigns SET watched_folder = ?1, watched_folder_dpi = ?2
                 WHERE id = ?3",
                params![folder, dpi, id],
            )
            .map_err(|err| map_shadow_sqlite_err("set shadow watched folder", &err))?;
            tx.commit()
                .map_err(|err| map_shadow_sqlite_err("commit shadow watched folder", &err))?;
            Ok(ShadowCampaignRecord {
                watched_folder: folder,
                watched_folder_dpi: dpi,
                ..campaign
            })
        })
    }

    /// Closes a shadow campaign; closing an already closed campaign changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if no campaign has this identifier.
    pub fn close_shadow_campaign(
        &self,
        campaign_id: &str,
    ) -> Result<ShadowCampaignRecord, EdgeError> {
        let id = campaign_id.to_owned();
        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let closed_at = format_unix_ms_rfc3339(now_ms);
            conn.execute(
                "UPDATE shadow_campaigns SET status = 'CLOSED', closed_at = ?1
                 WHERE id = ?2 AND status = 'OPEN'",
                params![closed_at, id],
            )
            .map_err(|err| map_shadow_sqlite_err("close shadow campaign", &err))?;
            load_campaign(conn, &id)
        })
    }

    /// Declares a shadow sink on an open campaign.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if the campaign does not exist,
    /// [`EdgeError::Conflict`] if it is closed or another open campaign already
    /// uses the port, and [`EdgeError::BadRequest`] if the input is invalid.
    pub fn create_shadow_sink(
        &self,
        campaign_id: &str,
        input: &CreateShadowSinkInput,
    ) -> Result<ShadowSinkRecord, EdgeError> {
        let name = input.name.trim().to_owned();
        if name.is_empty() {
            return Err(EdgeError::BadRequest(
                "shadow sink name must not be blank".to_owned(),
            ));
        }
        if input.tcp_port == 0 {
            return Err(EdgeError::BadRequest(
                "shadow sink tcp_port must be between 1 and 65535".to_owned(),
            ));
        }
        let dpi = input.dpi.unwrap_or(DEFAULT_SHADOW_SINK_DPI);
        if dpi == 0 {
            return Err(EdgeError::BadRequest(
                "shadow sink dpi must be positive".to_owned(),
            ));
        }
        let record = ShadowSinkRecord {
            id: generate_id("shs")?,
            campaign_id: campaign_id.to_owned(),
            name,
            tcp_port: input.tcp_port,
            dpi,
            language: input.language,
            reply_mode: input.reply_mode,
            created_at: String::new(),
        };

        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_shadow_sqlite_err("begin shadow sink tx", &err))?;
            let campaign = load_campaign(&tx, &record.campaign_id)?;
            if campaign.status != ShadowCampaignStatus::Open {
                return Err(EdgeError::Conflict(format!(
                    "shadow campaign `{}` is closed",
                    campaign.id
                )));
            }
            let port_taken: bool = tx
                .query_row(
                    "SELECT EXISTS (
                         SELECT 1 FROM shadow_sinks s
                         JOIN shadow_campaigns c ON c.id = s.campaign_id
                         WHERE s.tcp_port = ?1 AND c.status = 'OPEN'
                     )",
                    params![i64::from(record.tcp_port)],
                    |row| row.get(0),
                )
                .map_err(|err| map_shadow_sqlite_err("check shadow sink port", &err))?;
            if port_taken {
                return Err(EdgeError::Conflict(format!(
                    "TCP port {} is already used by a shadow sink of an open campaign",
                    record.tcp_port
                )));
            }
            let created_at = format_unix_ms_rfc3339(now_ms);
            tx.execute(
                "INSERT INTO shadow_sinks
                    (id, campaign_id, name, tcp_port, dpi, language, reply_mode, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    record.id,
                    record.campaign_id,
                    record.name,
                    i64::from(record.tcp_port),
                    i64::from(record.dpi),
                    record.language.as_str(),
                    record.reply_mode.as_str(),
                    created_at,
                ],
            )
            .map_err(|err| map_shadow_sqlite_err("insert shadow sink", &err))?;
            tx.commit()
                .map_err(|err| map_shadow_sqlite_err("commit shadow sink", &err))?;
            Ok(ShadowSinkRecord {
                created_at,
                ..record
            })
        })
    }

    /// Removes a sink declaration whose listener could not start.
    pub(crate) fn delete_shadow_sink(&self, sink_id: &str) -> Result<(), EdgeError> {
        let id = sink_id.to_owned();
        self.run_write(move |conn, _head, _now_ms, _se, _si, _sk| {
            conn.execute("DELETE FROM shadow_sinks WHERE id = ?1", params![id])
                .map_err(|err| map_shadow_sqlite_err("delete shadow sink", &err))?;
            Ok(())
        })
    }

    /// Lists the sinks declared on one campaign, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if no campaign has this identifier.
    pub fn list_shadow_sinks(&self, campaign_id: &str) -> Result<Vec<ShadowSinkRecord>, EdgeError> {
        self.run_read(|conn| {
            let _ = load_campaign(conn, campaign_id)?;
            query_sinks(
                conn,
                &format!(
                    "SELECT {SINK_COLUMNS} FROM shadow_sinks
                     WHERE campaign_id = ?1 ORDER BY created_at, id"
                ),
                &[&campaign_id],
            )
        })
    }

    /// Lists the sinks of every open campaign; these are the ones that must listen.
    pub(crate) fn list_open_shadow_sinks(&self) -> Result<Vec<ShadowSinkRecord>, EdgeError> {
        self.run_read(|conn| {
            query_sinks(
                conn,
                "SELECT s.id, s.campaign_id, s.name, s.tcp_port, s.dpi, s.language,
                        s.reply_mode, s.created_at
                 FROM shadow_sinks s
                 JOIN shadow_campaigns c ON c.id = s.campaign_id
                 WHERE c.status = 'OPEN'
                 ORDER BY s.created_at, s.id",
                &[],
            )
        })
    }

    /// Records one received stream as a capture of an open campaign.
    ///
    /// The stream file is written once per distinct `SHA-256`; every call that
    /// stores a stream adds its own capture row. A stream that would take the
    /// campaign past its size cap is discarded and capture stops for good.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if the stream is empty,
    /// [`EdgeError::NotFound`] if the campaign does not exist,
    /// [`EdgeError::Conflict`] if it is closed, and [`EdgeError::Io`] or
    /// [`EdgeError::Storage`] if persistence fails.
    pub fn record_shadow_capture(
        &self,
        capture: NewShadowCapture,
    ) -> Result<ShadowCaptureOutcome, EdgeError> {
        self.record_shadow_capture_with_verdict(capture, None)
    }

    /// Records one received stream together with its equivalence verdict.
    pub(crate) fn record_shadow_capture_with_verdict(
        &self,
        capture: NewShadowCapture,
        verdict: Option<ShadowVerdict>,
    ) -> Result<ShadowCaptureOutcome, EdgeError> {
        if capture.stream.is_empty() {
            return Err(EdgeError::BadRequest(
                "shadow capture stream must not be empty".to_owned(),
            ));
        }
        let size_bytes = capture.stream.len() as u64;
        let size = to_i64(size_bytes, "shadow capture stream")?;
        let sha256 = encode_hex(&compute_sha256(&capture.stream));
        let id = generate_id("shx")?;
        let dir = self.shadow_capture_dir().to_path_buf();

        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_shadow_sqlite_err("begin shadow capture tx", &err))?;
            let campaign = load_campaign(&tx, &capture.campaign_id)?;
            if campaign.status != ShadowCampaignStatus::Open {
                return Err(EdgeError::Conflict(format!(
                    "shadow campaign `{}` is closed",
                    campaign.id
                )));
            }
            if campaign.capture_stopped_at.is_some() {
                return Ok(ShadowCaptureOutcome::Stopped {
                    campaign,
                    newly_stopped: false,
                });
            }
            if campaign.captured_bytes.saturating_add(size_bytes) > campaign.size_cap_bytes {
                tx.execute(
                    "UPDATE shadow_campaigns SET capture_stopped_at = ?1 WHERE id = ?2",
                    params![now, campaign.id],
                )
                .map_err(|err| map_shadow_sqlite_err("stop shadow capture", &err))?;
                tx.commit()
                    .map_err(|err| map_shadow_sqlite_err("commit shadow capture stop", &err))?;
                return Ok(ShadowCaptureOutcome::Stopped {
                    campaign: ShadowCampaignRecord {
                        capture_stopped_at: Some(now),
                        ..campaign
                    },
                    newly_stopped: true,
                });
            }

            store_stream_file(&dir, &sha256, &id, &capture.stream)?;
            tx.execute(
                "INSERT INTO shadow_captures
                    (id, campaign_id, sink_id, captured_at, sha256, size_bytes, language, reply,
                     verdict)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    capture.campaign_id,
                    capture.sink_id,
                    now,
                    sha256,
                    size,
                    capture.language.as_str(),
                    capture.reply,
                    verdict.map(ShadowVerdict::as_str),
                ],
            )
            .map_err(|err| map_shadow_sqlite_err("insert shadow capture", &err))?;
            tx.commit()
                .map_err(|err| map_shadow_sqlite_err("commit shadow capture", &err))?;
            Ok(ShadowCaptureOutcome::Stored(ShadowCaptureRecord {
                id,
                campaign_id: capture.campaign_id,
                sink_id: capture.sink_id,
                captured_at: now,
                sha256,
                size_bytes,
                language: capture.language,
                reply: capture.reply,
                verdict: verdict.map(|verdict| verdict.as_str().to_owned()),
            }))
        })
    }

    /// Writes new verdicts on stored captures of an open campaign.
    ///
    /// All verdicts are written in one transaction, so a refused update changes none.
    pub(crate) fn update_shadow_capture_verdicts(
        &self,
        campaign_id: &str,
        verdicts: Vec<(String, ShadowVerdict)>,
    ) -> Result<(), EdgeError> {
        let id = campaign_id.to_owned();
        self.run_write(move |conn, _head, _now_ms, _se, _si, _sk| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| map_shadow_sqlite_err("begin shadow verdict tx", &err))?;
            let campaign = load_campaign(&tx, &id)?;
            if campaign.status != ShadowCampaignStatus::Open {
                return Err(EdgeError::Conflict(format!(
                    "shadow campaign `{}` is closed; its verdicts are final",
                    campaign.id
                )));
            }
            for (capture_id, verdict) in &verdicts {
                tx.execute(
                    "UPDATE shadow_captures SET verdict = ?1 WHERE id = ?2 AND campaign_id = ?3",
                    params![verdict.as_str(), capture_id, id],
                )
                .map_err(|err| map_shadow_sqlite_err("update shadow verdict", &err))?;
            }
            tx.commit()
                .map_err(|err| map_shadow_sqlite_err("commit shadow verdicts", &err))
        })
    }

    /// Lists the campaigns closed for at least `delay` whose raw streams are still stored.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] if the read fails.
    pub fn list_shadow_campaigns_due_for_purge(
        &self,
        delay: Duration,
    ) -> Result<Vec<ShadowCampaignRecord>, EdgeError> {
        // Runs on the writer, which holds the clock the cutoff is computed from.
        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            due_for_purge(conn, &purge_cutoff(now_ms, delay))?
                .iter()
                .map(|id| load_campaign(conn, id))
                .collect()
        })
    }

    /// Deletes the raw streams of the `certified` campaigns closed for at least `delay`.
    ///
    /// `certified` names the campaigns whose certificate is stored: the raw streams
    /// of any other campaign are kept, because its certificate cannot be built
    /// without them. Capture rows, verdicts and the campaign itself are kept; only
    /// the stream files go. A stream that a campaign not yet purged also holds is
    /// kept until that campaign is purged. Each campaign is purged once.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Io`] if a stream file cannot be deleted and
    /// [`EdgeError::Storage`] if the write fails.
    pub fn purge_shadow_raw_streams(
        &self,
        delay: Duration,
        certified: Vec<String>,
    ) -> Result<Vec<ShadowPurgeReport>, EdgeError> {
        let dir = self.shadow_capture_dir().to_path_buf();
        self.run_write(move |conn, _head, now_ms, _se, _si, _sk| {
            let now = format_unix_ms_rfc3339(now_ms);
            let mut due = due_for_purge(conn, &purge_cutoff(now_ms, delay))?;
            due.retain(|id| certified.contains(id));

            let mut reports = Vec::with_capacity(due.len());
            for campaign_id in due {
                let orphaned: Vec<String> = {
                    let mut stmt = conn
                        .prepare(
                            "SELECT DISTINCT k.sha256 FROM shadow_captures k
                             WHERE k.campaign_id = ?1 AND NOT EXISTS (
                                 SELECT 1 FROM shadow_captures o
                                 JOIN shadow_campaigns c ON c.id = o.campaign_id
                                 WHERE o.sha256 = k.sha256 AND o.campaign_id <> ?1
                                   AND c.raw_purged_at IS NULL
                             )",
                        )
                        .map_err(|err| map_shadow_sqlite_err("prepare shadow purge", &err))?;
                    let rows = stmt
                        .query_map(params![campaign_id], |row| row.get(0))
                        .map_err(|err| map_shadow_sqlite_err("query shadow purge", &err))?;
                    rows.collect::<rusqlite::Result<_>>()
                        .map_err(|err| map_shadow_sqlite_err("read shadow purge", &err))?
                };
                let mut deleted_streams = 0_u64;
                for sha256 in orphaned {
                    validate_sha256_hex(&sha256)?;
                    match fs::remove_file(dir.join(&sha256)) {
                        Ok(()) => deleted_streams += 1,
                        Err(err) if err.kind() == ErrorKind::NotFound => {}
                        Err(err) => return Err(err.into()),
                    }
                }
                // Marked after the files are gone: a failed deletion is retried.
                conn.execute(
                    "UPDATE shadow_campaigns SET raw_purged_at = ?1 WHERE id = ?2",
                    params![now, campaign_id],
                )
                .map_err(|err| map_shadow_sqlite_err("mark shadow purge", &err))?;
                reports.push(ShadowPurgeReport {
                    campaign_id,
                    purged_at: now.clone(),
                    deleted_streams,
                });
            }
            Ok(reports)
        })
    }

    /// Lists the captures of one campaign in recording order.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::NotFound`] if no campaign has this identifier.
    pub fn list_shadow_captures(
        &self,
        campaign_id: &str,
    ) -> Result<Vec<ShadowCaptureRecord>, EdgeError> {
        type CaptureRow = (
            String,
            String,
            Option<String>,
            String,
            String,
            i64,
            String,
            Vec<u8>,
            Option<String>,
        );
        self.run_read(|conn| {
            let _ = load_campaign(conn, campaign_id)?;
            let mut stmt = conn
                .prepare(&format!(
                    "SELECT {CAPTURE_COLUMNS} FROM shadow_captures
                     WHERE campaign_id = ?1 ORDER BY rowid"
                ))
                .map_err(|err| map_shadow_sqlite_err("prepare shadow captures", &err))?;
            let rows = stmt
                .query_map(params![campaign_id], |row| -> rusqlite::Result<CaptureRow> {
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
                    ))
                })
                .map_err(|err| map_shadow_sqlite_err("query shadow captures", &err))?;
            let mut captures = Vec::new();
            for row in rows {
                let (id, campaign_id, sink_id, captured_at, sha256, size, language, reply, verdict) =
                    row.map_err(|err| map_shadow_sqlite_err("read shadow capture", &err))?;
                captures.push(ShadowCaptureRecord {
                    id,
                    campaign_id,
                    sink_id,
                    captured_at,
                    sha256,
                    size_bytes: to_u64(size, "size_bytes")?,
                    language: ShadowLanguage::parse(&language)?,
                    reply,
                    verdict,
                });
            }
            Ok(captures)
        })
    }

    /// Reads the raw stream stored under `sha256`.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] if `sha256` is not a lowercase hexadecimal
    /// `SHA-256`, and [`EdgeError::NotFound`] if no stream has this digest.
    pub fn read_shadow_capture_stream(&self, sha256: &str) -> Result<Vec<u8>, EdgeError> {
        validate_sha256_hex(sha256)?;
        match fs::read(self.shadow_capture_dir().join(sha256)) {
            Ok(bytes) => Ok(bytes),
            Err(err) if err.kind() == ErrorKind::NotFound => Err(EdgeError::NotFound(format!(
                "no shadow capture stream with digest `{sha256}`"
            ))),
            Err(err) => Err(err.into()),
        }
    }
}
