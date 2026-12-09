//! Shadow sink TCP listeners: receive legacy label streams without printing them.
//!
//! A sink is passive. It accepts inbound sessions, records what it receives, and in
//! its default reply mode answers each `~HS` host status query with a fixed ready
//! status so the sender keeps going. It sits off the print path: this module only
//! listens and never dials out, which a test checks against this source file.
//!
//! One capture is the inbound bytes up to and including a `~HS` query, or the bytes
//! left over when the sender ends the session.

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, watch};
use tokio::task::{JoinHandle, JoinSet};
use tracing::{Level, event};
use zetik_spool::HostStatus;

use crate::error::EdgeError;
use crate::events::EdgeEvent;
use crate::server::EdgeServer;
use crate::shadow::{
    NewShadowCapture, ShadowCampaignStatus, ShadowCaptureOutcome, ShadowReplyMode, ShadowSinkRecord,
};
use crate::shadow_campaign::compare_shadow_stream;

/// ZPL host status query a sender uses as its synchronous barrier; it prints nothing.
pub(crate) const HOST_STATUS_QUERY: &[u8] = b"~HS";

/// Read buffer size for one inbound session.
const READ_BUFFER_LEN: usize = 4096;

/// Bytes buffered without a `~HS` before they are recorded as a capture of their own.
///
/// Bounds the memory one session can hold when a sender never queries the status.
const MAX_PENDING_STREAM_BYTES: usize = 16 * 1024 * 1024;

/// Pause after a failed accept, so a persistent failure cannot spin the listener.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(100);

/// Running shadow sink listeners, keyed by sink identifier.
#[derive(Debug, Default)]
pub(crate) struct ShadowSinkManager {
    running: Mutex<BTreeMap<String, RunningSink>>,
}

#[derive(Debug)]
struct RunningSink {
    campaign_id: String,
    shutdown_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl RunningSink {
    /// Stops the listener and waits until its port is released and sessions ended.
    async fn stop(self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.task.await;
    }
}

impl ShadowSinkManager {
    /// Starts the listener of `sink`; a sink that already listens is left alone.
    ///
    /// Returns [`EdgeError::Conflict`] when the port cannot be bound.
    pub(crate) async fn start(
        &self,
        server: &EdgeServer,
        bind_ip: IpAddr,
        sink: ShadowSinkRecord,
    ) -> Result<(), EdgeError> {
        let mut running = self.running.lock().await;
        if running.contains_key(&sink.id) {
            return Ok(());
        }
        let listener = TcpListener::bind(SocketAddr::new(bind_ip, sink.tcp_port))
            .await
            .map_err(|err| {
                EdgeError::Conflict(format!(
                    "shadow sink cannot listen on TCP port {}: {err}",
                    sink.tcp_port
                ))
            })?;
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let sink_id = sink.id.clone();
        let campaign_id = sink.campaign_id.clone();
        let task = tokio::spawn(run_listener(listener, server.clone(), sink, shutdown_rx));
        running.insert(
            sink_id,
            RunningSink {
                campaign_id,
                shutdown_tx,
                task,
            },
        );
        Ok(())
    }

    /// Stops every listener of one campaign.
    pub(crate) async fn stop_campaign(&self, campaign_id: &str) {
        let stopped: Vec<RunningSink> = {
            let mut running = self.running.lock().await;
            let ids: Vec<String> = running
                .iter()
                .filter(|(_, sink)| sink.campaign_id == campaign_id)
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter().filter_map(|id| running.remove(id)).collect()
        };
        for sink in stopped {
            sink.stop().await;
        }
    }

    /// Stops every listener.
    pub(crate) async fn stop_all(&self) {
        let stopped = std::mem::take(&mut *self.running.lock().await);
        for sink in stopped.into_values() {
            sink.stop().await;
        }
    }
}

impl EdgeServer {
    /// Records one shadow stream and raises the alert when it first reaches the cap.
    ///
    /// Every source of shadow streams goes through this method so the size cap
    /// alert is raised exactly once per campaign. The stream is compared at `dpi`
    /// and its verdict stored in the capture row.
    pub(crate) fn ingest_shadow_capture(
        &self,
        capture: NewShadowCapture,
        dpi: u32,
    ) -> Result<ShadowCaptureOutcome, EdgeError> {
        // A stream the campaign will refuse is never compared: the comparison renders
        // the label twice, and the store only needs it for a stream it keeps.
        let campaign = self.store().get_shadow_campaign(&capture.campaign_id)?;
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
        let size_bytes = capture.stream.len() as u64;
        let fits = campaign.captured_bytes.saturating_add(size_bytes) <= campaign.size_cap_bytes;
        let verdict = (fits && !capture.stream.is_empty())
            .then(|| compare_shadow_stream(capture.language, dpi, &capture.stream));
        // The store checks again inside its transaction; it alone decides.
        let outcome = self
            .store()
            .record_shadow_capture_with_verdict(capture, verdict)?;
        if let ShadowCaptureOutcome::Stopped {
            campaign,
            newly_stopped: true,
        } = &outcome
        {
            event!(
                Level::WARN,
                campaign_id = %campaign.id,
                size_cap_bytes = campaign.size_cap_bytes,
                "shadow campaign reached its size cap; capture stopped"
            );
            self.publish_event(EdgeEvent::ShadowCaptureStopped {
                campaign_id: campaign.id.clone(),
                site_id: campaign.site_id.clone(),
                size_cap_bytes: campaign.size_cap_bytes,
                captured_bytes: campaign.captured_bytes,
                stopped_at: campaign.capture_stopped_at.clone().unwrap_or_default(),
            });
        }
        Ok(outcome)
    }
}

async fn run_listener(
    listener: TcpListener,
    server: EdgeServer,
    sink: ShadowSinkRecord,
    mut shutdown: watch::Receiver<bool>,
) {
    let max_sessions = server.shadow_sink_max_sessions();
    let mut sessions = JoinSet::new();
    loop {
        tokio::select! {
            // A dropped sender also ends the listener.
            _ = shutdown.changed() => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, _peer)) => {
                    // The sink is unauthenticated: without a cap, anyone who reaches
                    // the port could hold an unbounded number of sessions open.
                    if sessions.len() >= max_sessions {
                        event!(
                            Level::WARN,
                            sink_id = %sink.id,
                            max_sessions,
                            "shadow sink session refused: session cap reached"
                        );
                        drop(stream);
                        continue;
                    }
                    sessions.spawn(serve_session(
                        stream,
                        server.clone(),
                        sink.clone(),
                        shutdown.clone(),
                    ));
                }
                Err(err) => {
                    event!(Level::WARN, sink_id = %sink.id, error = %err, "shadow sink accept failed");
                    tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                }
            },
            Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
        }
    }
    drop(listener);
    while sessions.join_next().await.is_some() {}
}

/// Receives one inbound session until the sender ends it or the sink stops.
async fn serve_session(
    mut stream: TcpStream,
    server: EdgeServer,
    sink: ShadowSinkRecord,
    mut shutdown: watch::Receiver<bool>,
) {
    let ready_status = HostStatus::ready().to_zpl_hs().into_bytes();
    let idle_timeout = server.shadow_sink_idle_timeout();
    let mut pending: Vec<u8> = Vec::new();
    // Bytes of `pending` already searched for a query, so a search never starts over.
    let mut scanned = 0_usize;
    let mut buf = vec![0_u8; READ_BUFFER_LEN];
    'session: loop {
        let read = tokio::select! {
            _ = shutdown.changed() => break 'session,
            read = tokio::time::timeout(idle_timeout, stream.read(&mut buf)) => read,
        };
        let len = match read {
            // A silent sender is cut off; what it sent so far is still recorded.
            Err(_idle) => break 'session,
            Ok(Ok(0) | Err(_)) => break 'session,
            Ok(Ok(len)) => len,
        };
        pending.extend_from_slice(&buf[..len]);

        while let Some(end) = find_host_status_query_end(&pending, scanned) {
            let captured: Vec<u8> = pending.drain(..end).collect();
            scanned = 0;
            let reply = match sink.reply_mode {
                ShadowReplyMode::NeverReply => Vec::new(),
                ShadowReplyMode::ReadyStatus => {
                    if stream.write_all(&ready_status).await.is_ok() && stream.flush().await.is_ok()
                    {
                        ready_status.clone()
                    } else {
                        // The sender is gone: record what arrived, with no reply.
                        record(&server, &sink, captured, Vec::new()).await;
                        break 'session;
                    }
                }
            };
            record(&server, &sink, captured, reply).await;
        }
        scanned = pending.len();
        if pending.len() >= MAX_PENDING_STREAM_BYTES {
            record(&server, &sink, std::mem::take(&mut pending), Vec::new()).await;
            scanned = 0;
        }
    }
    if !pending.is_empty() {
        record(&server, &sink, pending, Vec::new()).await;
    }
}

/// Returns the index just past the first `~HS` in `bytes`, in either letter case.
///
/// The first `scanned` bytes were searched before and hold no complete query, so
/// the search resumes just before them: a query may straddle that boundary.
fn find_host_status_query_end(bytes: &[u8], scanned: usize) -> Option<usize> {
    let from = scanned
        .saturating_sub(HOST_STATUS_QUERY.len() - 1)
        .min(bytes.len());
    bytes[from..]
        .windows(HOST_STATUS_QUERY.len())
        .position(|window| window.eq_ignore_ascii_case(HOST_STATUS_QUERY))
        .map(|start| from + start + HOST_STATUS_QUERY.len())
}

/// Records one capture off the async workers.
///
/// Recording parses, imports, and renders the stream twice, then writes to SQLite
/// and to disk; all of that is blocking work.
async fn record(server: &EdgeServer, sink: &ShadowSinkRecord, stream: Vec<u8>, reply: Vec<u8>) {
    let capture = NewShadowCapture {
        campaign_id: sink.campaign_id.clone(),
        sink_id: Some(sink.id.clone()),
        language: sink.language,
        stream,
        reply,
    };
    let dpi = sink.dpi;
    let blocking_server = server.clone();
    let recorded =
        tokio::task::spawn_blocking(move || blocking_server.ingest_shadow_capture(capture, dpi))
            .await;
    match recorded {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => {
            event!(Level::WARN, sink_id = %sink.id, error = %err, "shadow capture was not recorded");
        }
        Err(err) => {
            event!(Level::WARN, sink_id = %sink.id, error = %err, "shadow capture task failed");
        }
    }
}
