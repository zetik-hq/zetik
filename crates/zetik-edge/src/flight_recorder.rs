//! Flight Recorder: a bounded SQLite ring of recent print transactions on [`EdgeStore`].
//!
//! Frames are stored in their canonical CBOR form in `flight_recorder_frames` and
//! survive daemon restarts through the SQLite WAL. Insertion evicts the oldest frames,
//! strictly first in, first out, until the ring holds at most
//! [`FLIGHT_RECORDER_MAX_FRAMES`] frames and [`FLIGHT_RECORDER_MAX_BYTES`] bytes.
//! Frames are stored as captured; the `.zdiag` export scrubs them before sealing.

// Rust guideline compliant 2026-12-11

use rusqlite::{Connection, TransactionBehavior, params};
use zetik_assist::FlightRecorderFrame;

use crate::error::EdgeError;
use crate::store::EdgeStore;

/// Most frames the Flight Recorder keeps.
pub const FLIGHT_RECORDER_MAX_FRAMES: u64 = 1_000;

/// Most frame bytes (canonical CBOR) the Flight Recorder keeps: 50 MiB.
pub const FLIGHT_RECORDER_MAX_BYTES: u64 = 50 * 1024 * 1024;

/// Current Flight Recorder occupancy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlightRecorderUsage {
    /// Number of stored frames.
    pub frame_count: u64,
    /// Total size of the stored frames in bytes.
    pub total_bytes: u64,
}

impl FlightRecorderUsage {
    const fn over_cap(self) -> bool {
        self.frame_count > FLIGHT_RECORDER_MAX_FRAMES
            || self.total_bytes > FLIGHT_RECORDER_MAX_BYTES
    }
}

fn storage_err(context: &str, err: &rusqlite::Error) -> EdgeError {
    EdgeError::Storage(format!("{context}: {err}"))
}

fn oversize(size: u64) -> EdgeError {
    EdgeError::BadRequest(format!(
        "flight recorder frame of {size} bytes exceeds the {FLIGHT_RECORDER_MAX_BYTES}-byte cap"
    ))
}

fn read_usage(conn: &Connection) -> Result<FlightRecorderUsage, EdgeError> {
    let (count, total): (i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(size_bytes), 0) FROM flight_recorder_frames",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|err| storage_err("read flight recorder usage", &err))?;
    let to_u64 = |value: i64| {
        u64::try_from(value)
            .map_err(|_| EdgeError::Storage("negative flight recorder usage".to_owned()))
    };
    Ok(FlightRecorderUsage {
        frame_count: to_u64(count)?,
        total_bytes: to_u64(total)?,
    })
}

impl EdgeStore {
    /// Appends a frame and evicts the oldest frames over the caps.
    ///
    /// Insertion and eviction run in one immediate transaction, so readers never see
    /// the ring above its caps.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::BadRequest`] when the frame alone exceeds
    /// [`FLIGHT_RECORDER_MAX_BYTES`], or [`EdgeError::Storage`] when the write fails.
    pub fn record_flight_frame(
        &self,
        frame: &FlightRecorderFrame,
    ) -> Result<FlightRecorderUsage, EdgeError> {
        // The payload alone over the cap rules the frame out before it is encoded.
        let payload_len = u64::try_from(frame.payload.len()).unwrap_or(u64::MAX);
        if payload_len > FLIGHT_RECORDER_MAX_BYTES {
            return Err(oversize(payload_len));
        }
        let bytes = frame.to_cbor_bytes();
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if size > FLIGHT_RECORDER_MAX_BYTES {
            return Err(oversize(size));
        }
        let size = i64::try_from(size)
            .map_err(|_| EdgeError::BadRequest("flight recorder frame is too large".to_owned()))?;
        let recorded_at = frame.recorded_at_utc.clone();

        self.run_write(move |conn, _head, _now_ms, _se, _si, _sk| {
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|err| storage_err("begin flight recorder write", &err))?;
            tx.execute(
                "INSERT INTO flight_recorder_frames (seq, recorded_at, frame_cbor, size_bytes)
                 VALUES ((SELECT COALESCE(MAX(seq), 0) + 1 FROM flight_recorder_frames), ?1, ?2, ?3)",
                params![recorded_at, bytes, size],
            )
            .map_err(|err| storage_err("insert flight recorder frame", &err))?;
            let mut usage = read_usage(&tx)?;
            while usage.over_cap() {
                tx.execute(
                    "DELETE FROM flight_recorder_frames
                     WHERE seq = (SELECT MIN(seq) FROM flight_recorder_frames)",
                    [],
                )
                .map_err(|err| storage_err("evict flight recorder frame", &err))?;
                usage = read_usage(&tx)?;
            }
            tx.commit()
                .map_err(|err| storage_err("commit flight recorder write", &err))?;
            Ok(usage)
        })
    }

    /// Returns every stored frame, oldest first.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] when the read fails or a stored frame does not decode.
    pub fn list_flight_frames(&self) -> Result<Vec<FlightRecorderFrame>, EdgeError> {
        self.run_read(|conn| {
            let mut stmt = conn
                .prepare("SELECT frame_cbor FROM flight_recorder_frames ORDER BY seq")
                .map_err(|err| storage_err("prepare flight recorder read", &err))?;
            let rows = stmt
                .query_map([], |row| row.get::<_, Vec<u8>>(0))
                .map_err(|err| storage_err("query flight recorder frames", &err))?;
            let mut frames = Vec::new();
            for row in rows {
                let bytes = row.map_err(|err| storage_err("read flight recorder frame", &err))?;
                let frame = FlightRecorderFrame::from_cbor_bytes(&bytes).map_err(|err| {
                    EdgeError::Storage(format!("stored flight recorder frame is invalid: {err}"))
                })?;
                frames.push(frame);
            }
            Ok(frames)
        })
    }

    /// Returns the current Flight Recorder occupancy.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::Storage`] when the read fails.
    pub fn flight_recorder_usage(&self) -> Result<FlightRecorderUsage, EdgeError> {
        self.run_read(read_usage)
    }
}
