//! Pure-Rust MQTT UNS bridge built on `rumqttc` for `zetik-edge`.
//!
//! Connects to factory Unified Namespace (UNS) and MES brokers using `rumqttc`
//! with zero OpenSSL or `native-tls` dependencies. Incoming `QoS` 1 print requests
//! are routed through [`EdgePrintPipeline::dispatch`] and deduplicated to
//! end-to-end exactly-once execution via `idempotency_key` in `print_jobs` and
//! `print_ledger`. Live pool telemetry and failover/health events publish as
//! JSON with `retain: true` on current pool state. Broker disconnects recover
//! automatically with bounded exponential backoff without blocking local REST
//! or watched-folder printing.

// Rust guideline compliant 2026-12-09

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tracing::{Level, event};
use zetik_spool::{PayloadFormat, PrinterHealth, PrinterSnapshot};

use crate::error::EdgeError;
use crate::events::EdgeEvent;
use crate::models::MqttConfigRecord;
use crate::print_pipeline::{EdgePrintPipeline, PrintAuditMetadata, PrintInput, PrintRequest};

/// Initial reconnect backoff after an MQTT broker disconnect.
///
/// Short enough for rapid local broker recovery without busy-looping the socket.
pub const DEFAULT_RECONNECT_INITIAL_BACKOFF: Duration = Duration::from_millis(250);

/// Maximum reconnect backoff cap during prolonged broker outages.
///
/// Bounds worst-case reconnect delay to 30 seconds so factory MES recovery stays timely.
pub const DEFAULT_RECONNECT_MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Default MQTT keep-alive interval in seconds.
///
/// Balances timely dead-peer detection against low control-packet overhead on factory LANs.
pub const DEFAULT_MQTT_KEEP_ALIVE: Duration = Duration::from_secs(15);

/// Default bounded `rumqttc` outbound request queue capacity.
///
/// Caps in-memory telemetry buffering during broker outages so memory stays bounded.
const DEFAULT_MQTT_CHANNEL_CAPACITY: usize = 128;

/// Default label height in micrometers (100 mm) when omitted in an MQTT request.
const DEFAULT_MQTT_LABEL_HEIGHT_UM: i64 = 100_000;

/// Default inter-label gap in micrometers (3 mm) when omitted in an MQTT request.
const DEFAULT_MQTT_LABEL_GAP_UM: i64 = 3_000;

/// Maximum per-printer wear ratio expressed in permille (`1000` = 100.0%).
const WEAR_PERMILLE_SCALE: i64 = 1_000;

/// Substitutes `{site}` and `{pool}` placeholders in a UNS topic template.
#[must_use]
pub fn resolve_topic_template(template: &str, site: &str, pool: &str) -> String {
    template.replace("{site}", site).replace("{pool}", pool)
}

/// Converts a UNS topic template into an MQTT subscription filter for `site`.
///
/// Replaces `{site}` with `site` and `{pool}` with the single-level MQTT
/// wildcard `+` so one subscription receives requests for every pool at the site.
#[must_use]
pub fn subscription_filter_from_template(template: &str, site: &str) -> String {
    template.replace("{site}", site).replace("{pool}", "+")
}

/// Extracts the `{pool}` segment from an incoming MQTT `topic` matching `template`.
///
/// Returns `None` if `topic` does not match the template structure or `site`.
#[must_use]
pub fn extract_pool_from_topic(template: &str, site: &str, topic: &str) -> Option<String> {
    let site_resolved = template.replace("{site}", site);
    let tpl_parts: Vec<&str> = site_resolved.split('/').collect();
    let topic_parts: Vec<&str> = topic.split('/').collect();
    if tpl_parts.len() != topic_parts.len() {
        return None;
    }

    let mut extracted_pool = None;
    for (tpl_seg, topic_seg) in tpl_parts.iter().zip(topic_parts.iter()) {
        if *tpl_seg == "{pool}" {
            if topic_seg.is_empty() {
                return None;
            }
            extracted_pool = Some((*topic_seg).to_owned());
        } else if tpl_seg != topic_seg {
            return None;
        }
    }
    extracted_pool
}

/// Incoming JSON print request received on a UNS MQTT print topic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MqttPrintRequest {
    /// Mandatory caller-supplied deduplication key for `QoS` 1 idempotency.
    pub idempotency_key: String,
    /// Optional target printer pool identifier overriding the `{pool}` topic segment.
    #[serde(default)]
    pub pool_id: Option<String>,
    /// Optional immutable template commit identifier.
    #[serde(default)]
    pub template_commit_id: Option<String>,
    /// Structured label variable payload.
    #[serde(default)]
    pub variables: serde_json::Value,
    /// Native printer protocol format (`Zpl2`, `Tspl`, etc.).
    #[serde(default = "default_payload_format")]
    pub format: PayloadFormat,
    /// Optional raw printer command payload overriding template rendering.
    #[serde(default)]
    pub raw_payload: Option<String>,
    /// Number of labels to print (defaults to `1`).
    #[serde(default = "default_quantity")]
    pub quantity: u32,
    /// Label height in integer micrometers (defaults to `100_000` = 100 mm).
    #[serde(default = "default_height_um")]
    pub height_um: i64,
    /// Inter-label gap in integer micrometers (defaults to `3_000` = 3 mm).
    #[serde(default = "default_gap_um")]
    pub gap_um: i64,
}

const fn default_payload_format() -> PayloadFormat {
    PayloadFormat::Zpl2
}

const fn default_quantity() -> u32 {
    1
}

const fn default_height_um() -> i64 {
    DEFAULT_MQTT_LABEL_HEIGHT_UM
}

const fn default_gap_um() -> i64 {
    DEFAULT_MQTT_LABEL_GAP_UM
}

/// Per-printer wear and health snapshot included in MQTT telemetry JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MqttPrinterWearSnapshot {
    /// Stable printer endpoint identifier.
    pub printer_id: String,
    /// Current operational health (`ONLINE` or `FAULT`).
    pub status: String,
    /// Accumulated printhead linear travel in whole millimeters.
    pub head_odometer_mm: i64,
    /// Rated printhead lifetime limit in millimeters.
    pub head_limit_mm: i64,
    /// Printhead wear ratio in permille (`0..=1000`, integer math).
    pub wear_permille: i64,
}

impl MqttPrinterWearSnapshot {
    fn from_snapshot(snap: &PrinterSnapshot) -> Self {
        let status = match &snap.health {
            PrinterHealth::Online => "ONLINE".to_owned(),
            PrinterHealth::Faulted { .. } => "FAULT".to_owned(),
        };
        let wear_permille = if snap.head_limit_mm > 0 {
            snap.head_odometer_mm
                .saturating_mul(WEAR_PERMILLE_SCALE)
                .checked_div(snap.head_limit_mm)
                .unwrap_or(0)
                .clamp(0, WEAR_PERMILLE_SCALE)
        } else {
            0
        };
        Self {
            printer_id: snap.id.clone(),
            status,
            head_odometer_mm: snap.head_odometer_mm,
            head_limit_mm: snap.head_limit_mm,
            wear_permille,
        }
    }
}

/// Pool telemetry JSON payload published to `zetik/{site}/{pool}/telemetry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MqttPoolTelemetry {
    /// Factory site identifier.
    pub site_id: String,
    /// Printer pool identifier.
    pub pool_id: String,
    /// Cumulative labels printed on this pool since bridge startup.
    pub labels_printed_total: u64,
    /// Cumulative jobs completed on this pool since bridge startup.
    pub jobs_completed_total: u64,
    /// Current per-printer wear and health snapshots.
    pub printers: Vec<MqttPrinterWearSnapshot>,
    /// Unix timestamp in milliseconds when telemetry was emitted.
    pub timestamp_ms: i64,
}

/// Pool state and alert JSON payload published to `zetik/{site}/{pool}/events`.
///
/// Published at `QoS` 1 with `retain: true` so newly connected MES/UNS consumers
/// immediately observe the latest pool health and failover state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MqttPoolEventPayload {
    /// Factory site identifier.
    pub site_id: String,
    /// Printer pool identifier.
    pub pool_id: String,
    /// Event kind (`pool_state`, `printer_faulted`, `failover_triggered`, `wear_alert`,
    /// `rfid_failover`, `rfid_paused`, `rfid_reconciliation_required`).
    pub event_type: String,
    /// Unix timestamp in milliseconds when the event was emitted.
    pub timestamp_ms: i64,
    /// Current per-printer health and wear snapshots for this pool.
    pub printers: Vec<MqttPrinterWearSnapshot>,
    /// Optional structured event details (failover record, fault reason, or wear alert).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<serde_json::Value>,
}

/// Runtime configuration for launching an [`MqttBridgeHandle`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MqttBridgeConfig {
    /// Persisted MQTT broker and UNS topic configuration.
    pub record: MqttConfigRecord,
    /// Initial reconnect backoff after a broker disconnect.
    pub reconnect_initial_backoff: Duration,
    /// Maximum reconnect backoff cap during broker outages.
    pub reconnect_max_backoff: Duration,
    /// MQTT keep-alive interval.
    pub keep_alive: Duration,
    /// Bounded outbound `rumqttc` client queue capacity.
    pub channel_capacity: usize,
}

impl MqttBridgeConfig {
    /// Creates a bridge configuration from a persisted [`MqttConfigRecord`].
    #[must_use]
    pub const fn new(record: MqttConfigRecord) -> Self {
        Self {
            record,
            reconnect_initial_backoff: DEFAULT_RECONNECT_INITIAL_BACKOFF,
            reconnect_max_backoff: DEFAULT_RECONNECT_MAX_BACKOFF,
            keep_alive: DEFAULT_MQTT_KEEP_ALIVE,
            channel_capacity: DEFAULT_MQTT_CHANNEL_CAPACITY,
        }
    }

    fn validate(&self) -> Result<(), EdgeError> {
        if self.record.broker_host.trim().is_empty() {
            return Err(EdgeError::InvalidConfig(
                "MQTT broker_host must not be empty".to_owned(),
            ));
        }
        if self.record.broker_port == 0 {
            return Err(EdgeError::InvalidConfig(
                "MQTT broker_port must be between 1 and 65535".to_owned(),
            ));
        }
        if self.record.client_id.trim().is_empty() {
            return Err(EdgeError::InvalidConfig(
                "MQTT client_id must not be empty".to_owned(),
            ));
        }
        if self.record.site_id.trim().is_empty() {
            return Err(EdgeError::InvalidConfig(
                "MQTT site_id must not be empty".to_owned(),
            ));
        }
        if self.record.subscribe_topic.trim().is_empty()
            || self.record.telemetry_topic.trim().is_empty()
            || self.record.events_topic.trim().is_empty()
        {
            return Err(EdgeError::InvalidConfig(
                "MQTT topic templates must not be empty".to_owned(),
            ));
        }
        if self.record.qos > 2 {
            return Err(EdgeError::InvalidConfig(
                "MQTT qos must be 0, 1, or 2".to_owned(),
            ));
        }
        if self.record.use_tls {
            return Err(EdgeError::InvalidConfig(
                "MQTT TLS requested (`use_tls = true`), but TLS transport is unavailable in this build; refusing plaintext downgrade".to_owned(),
            ));
        }
        if self.reconnect_initial_backoff.is_zero() || self.reconnect_max_backoff.is_zero() {
            return Err(EdgeError::InvalidConfig(
                "MQTT reconnect backoff durations must be non-zero".to_owned(),
            ));
        }
        if self.reconnect_initial_backoff > self.reconnect_max_backoff {
            return Err(EdgeError::InvalidConfig(
                "MQTT reconnect_initial_backoff must not exceed reconnect_max_backoff".to_owned(),
            ));
        }
        if self.channel_capacity == 0 {
            return Err(EdgeError::InvalidConfig(
                "MQTT channel_capacity must be at least 1".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Snapshot of live [`MqttBridgeHandle`] connectivity and message counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MqttBridgeMetrics {
    /// Whether the MQTT client currently holds an active broker session.
    pub connected: bool,
    /// Number of broker connection errors / reconnect attempts observed.
    pub reconnect_count: u64,
    /// Total incoming MQTT print request messages received.
    pub requests_received: u64,
    /// Total new print jobs dispatched from incoming MQTT requests.
    pub requests_dispatched: u64,
    /// Total duplicate `QoS` 1 print requests deduplicated via `idempotency_key`.
    pub requests_deduplicated: u64,
    /// Total invalid or failed incoming MQTT print requests rejected.
    pub requests_rejected: u64,
    /// Total pool telemetry JSON messages queued for publication.
    pub telemetry_published: u64,
    /// Total pool state / failover event JSON messages queued for publication.
    pub events_published: u64,
}

#[derive(Debug, Default)]
struct AtomicMetrics {
    connected: AtomicBool,
    reconnect_count: AtomicU64,
    requests_received: AtomicU64,
    requests_dispatched: AtomicU64,
    requests_deduplicated: AtomicU64,
    requests_rejected: AtomicU64,
    telemetry_published: AtomicU64,
    events_published: AtomicU64,
}

impl AtomicMetrics {
    fn snapshot(&self) -> MqttBridgeMetrics {
        MqttBridgeMetrics {
            connected: self.connected.load(Ordering::Acquire),
            reconnect_count: self.reconnect_count.load(Ordering::Relaxed),
            requests_received: self.requests_received.load(Ordering::Relaxed),
            requests_dispatched: self.requests_dispatched.load(Ordering::Relaxed),
            requests_deduplicated: self.requests_deduplicated.load(Ordering::Relaxed),
            requests_rejected: self.requests_rejected.load(Ordering::Relaxed),
            telemetry_published: self.telemetry_published.load(Ordering::Relaxed),
            events_published: self.events_published.load(Ordering::Relaxed),
        }
    }
}

/// Handle to a running background `rumqttc` UNS bridge wired to [`EdgePrintPipeline`].
#[derive(Debug)]
pub struct MqttBridgeHandle {
    client: AsyncClient,
    metrics: Arc<AtomicMetrics>,
    shutdown_tx: watch::Sender<bool>,
    eventloop_task: JoinHandle<()>,
    publisher_task: JoinHandle<()>,
}

impl MqttBridgeHandle {
    /// Validates `config` and spawns the non-blocking MQTT UNS bridge tasks.
    ///
    /// Broker connectivity is managed asynchronously in background tasks so
    /// broker unavailability never blocks local REST or watched-folder printing.
    ///
    /// # Errors
    ///
    /// Returns [`EdgeError::InvalidConfig`] if `config` is invalid or requests
    /// an unavailable TLS transport.
    pub fn spawn(pipeline: EdgePrintPipeline, config: MqttBridgeConfig) -> Result<Self, EdgeError> {
        config.validate()?;

        let mut options = MqttOptions::new(
            config.record.client_id.clone(),
            config.record.broker_host.clone(),
            config.record.broker_port,
        );
        options.set_keep_alive(config.keep_alive);
        options.set_clean_session(true);

        let (client, eventloop) = AsyncClient::new(options, config.channel_capacity);
        let metrics = Arc::new(AtomicMetrics::default());
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let eventloop_task = tokio::spawn(run_eventloop_task(
            pipeline.clone(),
            config.clone(),
            client.clone(),
            eventloop,
            Arc::clone(&metrics),
            shutdown_rx.clone(),
        ));

        let publisher_task = tokio::spawn(run_publisher_task(
            pipeline,
            config,
            client.clone(),
            Arc::clone(&metrics),
            shutdown_rx,
        ));

        Ok(Self {
            client,
            metrics,
            shutdown_tx,
            eventloop_task,
            publisher_task,
        })
    }

    /// Returns `true` when the MQTT client is currently connected to the broker.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.metrics.connected.load(Ordering::Acquire)
    }

    /// Returns a point-in-time snapshot of MQTT bridge connectivity and counters.
    #[must_use]
    pub fn metrics(&self) -> MqttBridgeMetrics {
        self.metrics.snapshot()
    }

    /// Gracefully disconnects the MQTT client and awaits background task shutdown.
    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.client.try_disconnect();
        let _ = self.eventloop_task.await;
        let _ = self.publisher_task.await;
    }
}

const fn map_qos(qos: u8) -> QoS {
    match qos {
        0 => QoS::AtMostOnce,
        2 => QoS::ExactlyOnce,
        _ => QoS::AtLeastOnce,
    }
}

async fn run_eventloop_task(
    pipeline: EdgePrintPipeline,
    config: MqttBridgeConfig,
    client: AsyncClient,
    mut eventloop: rumqttc::EventLoop,
    metrics: Arc<AtomicMetrics>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let sub_filter =
        subscription_filter_from_template(&config.record.subscribe_topic, &config.record.site_id);
    let sub_qos = map_qos(config.record.qos);
    let mut backoff = config.reconnect_initial_backoff;

    loop {
        if *shutdown_rx.borrow() {
            break;
        }

        let poll_res = tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
            res = eventloop.poll() => res,
        };

        match poll_res {
            Ok(Event::Incoming(Packet::ConnAck(_))) => {
                metrics.connected.store(true, Ordering::Release);
                backoff = config.reconnect_initial_backoff;
                event!(
                    name: "edge.mqtt.connected",
                    Level::INFO,
                    broker.host = %config.record.broker_host,
                    broker.port = config.record.broker_port,
                    mqtt.subscribe_filter = %sub_filter,
                    "MQTT bridge connected to broker"
                );
                if let Err(err) = client.try_subscribe(sub_filter.clone(), sub_qos) {
                    event!(
                        name: "edge.mqtt.subscribe_failed",
                        Level::WARN,
                        error.message = %err,
                        "failed to enqueue MQTT UNS subscription"
                    );
                }
                publish_all_pool_states(&pipeline, &config.record, &client, &metrics).await;
            }
            Ok(Event::Incoming(Packet::Publish(publish))) => {
                metrics.requests_received.fetch_add(1, Ordering::Relaxed);
                let pipe = pipeline.clone();
                let rec = config.record.clone();
                let met = Arc::clone(&metrics);
                let topic = publish.topic;
                let payload = publish.payload.to_vec();
                tokio::spawn(async move {
                    handle_incoming_print_request(&pipe, &rec, &met, &topic, &payload).await;
                });
            }
            Ok(_) => {}
            Err(err) => {
                metrics.connected.store(false, Ordering::Release);
                metrics.reconnect_count.fetch_add(1, Ordering::Relaxed);
                event!(
                    name: "edge.mqtt.disconnected",
                    Level::WARN,
                    broker.host = %config.record.broker_host,
                    broker.port = config.record.broker_port,
                    backoff.ms = u64::try_from(backoff.as_millis()).unwrap_or(u64::MAX),
                    error.message = %err,
                    "MQTT broker connection error; backing off before reconnect"
                );

                let sleep = tokio::time::sleep(backoff);
                tokio::select! {
                    biased;
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    () = sleep => {}
                }
                backoff = backoff.saturating_mul(2).min(config.reconnect_max_backoff);
            }
        }
    }

    metrics.connected.store(false, Ordering::Release);
}

async fn handle_incoming_print_request(
    pipeline: &EdgePrintPipeline,
    record: &MqttConfigRecord,
    metrics: &AtomicMetrics,
    topic: &str,
    payload: &[u8],
) {
    let parsed: MqttPrintRequest = match serde_json::from_slice(payload) {
        Ok(req) => req,
        Err(err) => {
            metrics.requests_rejected.fetch_add(1, Ordering::Relaxed);
            event!(
                name: "edge.mqtt.request_parse_failed",
                Level::WARN,
                mqtt.topic = %topic,
                error.message = %err,
                "rejected malformed MQTT print request JSON"
            );
            return;
        }
    };

    let topic_pool = extract_pool_from_topic(&record.subscribe_topic, &record.site_id, topic);
    let Some(pool_id) = parsed.pool_id.or(topic_pool) else {
        metrics.requests_rejected.fetch_add(1, Ordering::Relaxed);
        event!(
            name: "edge.mqtt.request_missing_pool",
            Level::WARN,
            mqtt.topic = %topic,
            "rejected MQTT print request without pool_id"
        );
        return;
    };

    let input = match parsed.raw_payload {
        Some(raw) => PrintInput::PreRendered {
            payload: raw.into_bytes(),
            template_commit_id: parsed.template_commit_id,
            variables: parsed.variables,
            quantity: parsed.quantity,
        },
        None => PrintInput::Template {
            template_commit_id: parsed.template_commit_id,
            variables: parsed.variables,
            quantity: parsed.quantity,
        },
    };
    let dispatch_req = PrintRequest {
        pool_id,
        idempotency_key: parsed.idempotency_key,
        input,
        format: parsed.format,
        height_um: parsed.height_um,
        gap_um: parsed.gap_um,
        source: "MQTT".to_owned(),
        actor_id: format!("mqtt:{}", record.client_id),
        audit: PrintAuditMetadata::default(),
        fingerprint_tag: None,
    };

    match pipeline.dispatch(dispatch_req).await {
        Ok(resp) => {
            if resp.deduplicated {
                metrics
                    .requests_deduplicated
                    .fetch_add(1, Ordering::Relaxed);
            } else {
                metrics.requests_dispatched.fetch_add(1, Ordering::Relaxed);
            }
        }
        Err(err) => {
            metrics.requests_rejected.fetch_add(1, Ordering::Relaxed);
            event!(
                name: "edge.mqtt.request_dispatch_failed",
                Level::WARN,
                mqtt.topic = %topic,
                error.message = %err,
                "failed to dispatch incoming MQTT print request"
            );
        }
    }
}

async fn publish_all_pool_states(
    pipeline: &EdgePrintPipeline,
    record: &MqttConfigRecord,
    client: &AsyncClient,
    metrics: &AtomicMetrics,
) {
    let Ok(pools) = pipeline.pool_states().await else {
        return;
    };
    let timestamp_ms = pipeline.clock_unix_ms();
    for pool in pools {
        let payload = MqttPoolEventPayload {
            site_id: record.site_id.clone(),
            pool_id: pool.pool_id.clone(),
            event_type: "pool_state".to_owned(),
            timestamp_ms,
            printers: pool
                .printers
                .iter()
                .map(MqttPrinterWearSnapshot::from_snapshot)
                .collect(),
            detail: None,
        };
        let topic = resolve_topic_template(&record.events_topic, &record.site_id, &pool.pool_id);
        if publish_json_nonblocking(client, &topic, QoS::AtLeastOnce, true, &payload) {
            metrics.events_published.fetch_add(1, Ordering::Relaxed);
        }
    }
}

async fn run_publisher_task(
    pipeline: EdgePrintPipeline,
    config: MqttBridgeConfig,
    client: AsyncClient,
    metrics: Arc<AtomicMetrics>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut events_rx = pipeline.subscribe_events();
    let mut cadence: BTreeMap<String, (u64, u64)> = BTreeMap::new();

    loop {
        if *shutdown_rx.borrow() {
            break;
        }

        let received = tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
            evt = events_rx.recv() => evt,
        };

        let Ok(edge_evt) = received else {
            continue;
        };

        if !metrics.connected.load(Ordering::Acquire) {
            // Update local cadence counters even while disconnected; never block.
            if let EdgeEvent::JobCompleted {
                pool_id,
                total_labels,
                ..
            } = edge_evt
            {
                let entry = cadence.entry(pool_id).or_insert((0, 0));
                entry.0 = entry
                    .0
                    .saturating_add(u64::try_from(total_labels).unwrap_or(0));
                entry.1 = entry.1.saturating_add(1);
            }
            continue;
        }

        let ctx = PublishCtx {
            pipeline: &pipeline,
            record: &config.record,
            client: &client,
            metrics: &metrics,
        };
        handle_edge_event_publish(&ctx, &mut cadence, edge_evt).await;
    }
}

struct PublishCtx<'a> {
    pipeline: &'a EdgePrintPipeline,
    record: &'a MqttConfigRecord,
    client: &'a AsyncClient,
    metrics: &'a AtomicMetrics,
}

async fn handle_edge_event_publish(
    ctx: &PublishCtx<'_>,
    cadence: &mut BTreeMap<String, (u64, u64)>,
    edge_evt: EdgeEvent,
) {
    let ts = ctx.pipeline.clock_unix_ms();

    match edge_evt {
        EdgeEvent::JobCompleted {
            pool_id,
            total_labels,
            ..
        } => {
            let entry = cadence.entry(pool_id.clone()).or_insert((0, 0));
            entry.0 = entry
                .0
                .saturating_add(u64::try_from(total_labels).unwrap_or(0));
            entry.1 = entry.1.saturating_add(1);
            publish_pool_telemetry(ctx, &pool_id, entry.0, entry.1, ts).await;
        }
        EdgeEvent::OdometerUpdated(odom) => {
            let (labels, jobs) = cadence.get(&odom.pool_id).copied().unwrap_or((0, 0));
            publish_pool_telemetry(ctx, &odom.pool_id, labels, jobs, ts).await;
        }
        EdgeEvent::PoolState { pools } => {
            for pool in pools {
                let printers = pool
                    .printers
                    .iter()
                    .map(MqttPrinterWearSnapshot::from_snapshot)
                    .collect();
                publish_retained_pool_event(ctx, &pool.pool_id, "pool_state", ts, printers, None);
            }
        }
        EdgeEvent::PrinterFaulted {
            pool_id,
            printer_id,
            reason,
        } => {
            let detail = Some(serde_json::json!({ "printer_id": printer_id, "reason": reason }));
            publish_pool_alert_event(ctx, &pool_id, "printer_faulted", ts, detail).await;
        }
        EdgeEvent::FailoverTriggered {
            pool_id,
            record: fo,
        } => {
            let detail = serde_json::to_value(fo).ok();
            publish_pool_alert_event(ctx, &pool_id, "failover_triggered", ts, detail).await;
        }
        EdgeEvent::WearAlert { pool_id, alert } => {
            let detail = serde_json::to_value(alert).ok();
            publish_pool_alert_event(ctx, &pool_id, "wear_alert", ts, detail).await;
        }
        evt @ (EdgeEvent::RfidFailover { .. }
        | EdgeEvent::RfidPaused { .. }
        | EdgeEvent::RfidReconciliationRequired(_)) => {
            if let Some(alert) = RfidTeamLeadAlert::from_event(evt) {
                publish_pool_alert_event(ctx, &alert.pool_id, alert.kind, ts, alert.detail).await;
            }
        }
        EdgeEvent::AssistSessionStarted { .. }
        | EdgeEvent::RfidVoided { .. }
        | EdgeEvent::RfidResumed { .. }
        | EdgeEvent::RfidReconciliationResolved { .. }
        | EdgeEvent::AssistSessionExtended { .. }
        | EdgeEvent::AssistSessionEnded { .. }
        | EdgeEvent::ScaleWeight(_)
        | EdgeEvent::StationState(_)
        | EdgeEvent::MatchVerifyLocked(_)
        | EdgeEvent::MatchVerifyCleared(_)
        | EdgeEvent::AutoPrintTriggered(_)
        | EdgeEvent::ShadowCaptureStopped { .. }
        | EdgeEvent::OtHandshake(_)
        | EdgeEvent::ErpStatus(_) => {
            // Assist session, scale telemetry, local station state, and shadow campaign events remain strictly local to SSE.
        }
    }
}

/// An RFID event the team lead must see on the pool's events topic.
struct RfidTeamLeadAlert {
    pool_id: String,
    kind: &'static str,
    detail: Option<serde_json::Value>,
}

impl RfidTeamLeadAlert {
    /// Builds the alert for an RFID event that needs a person, if any.
    fn from_event(evt: EdgeEvent) -> Option<Self> {
        match evt {
            EdgeEvent::RfidFailover {
                job_id,
                pool_id,
                sscc,
                consecutive_voids,
                record,
            } => Some(Self {
                // Dead chips forced the job onto another encoder.
                pool_id,
                kind: "rfid_failover",
                detail: Some(serde_json::json!({
                    "job_id": job_id,
                    "sscc": sscc,
                    "consecutive_voids": consecutive_voids,
                    "from_printer_id": record.from_printer_id,
                    "to_printer_id": record.to_printer_id,
                    "at_sequence": record.at_sequence,
                })),
            }),
            EdgeEvent::RfidPaused {
                job_id,
                pool_id,
                printer_id,
                sequence,
                sscc,
                consecutive_voids,
            } => Some(Self {
                // The job is stuck until an RFID printer is back.
                pool_id,
                kind: "rfid_paused",
                detail: Some(serde_json::json!({
                    "job_id": job_id,
                    "printer_id": printer_id,
                    "sequence": sequence,
                    "sscc": sscc,
                    "consecutive_voids": consecutive_voids,
                })),
            }),
            EdgeEvent::RfidReconciliationRequired(pending) => Some(Self {
                // A lost read-back holds the job until someone answers.
                detail: serde_json::to_value(&pending).ok(),
                pool_id: pending.pool_id,
                kind: "rfid_reconciliation_required",
            }),
            _ => None,
        }
    }
}

async fn publish_pool_alert_event(
    ctx: &PublishCtx<'_>,
    pool_id: &str,
    event_type: &str,
    timestamp_ms: i64,
    detail: Option<serde_json::Value>,
) {
    let printers = pool_wear_snapshots(ctx.pipeline, pool_id).await;
    publish_retained_pool_event(ctx, pool_id, event_type, timestamp_ms, printers, detail);
}

async fn publish_pool_telemetry(
    ctx: &PublishCtx<'_>,
    pool_id: &str,
    labels_printed_total: u64,
    jobs_completed_total: u64,
    timestamp_ms: i64,
) {
    let printers = pool_wear_snapshots(ctx.pipeline, pool_id).await;
    let telemetry = MqttPoolTelemetry {
        site_id: ctx.record.site_id.clone(),
        pool_id: pool_id.to_owned(),
        labels_printed_total,
        jobs_completed_total,
        printers,
        timestamp_ms,
    };
    let topic = resolve_topic_template(&ctx.record.telemetry_topic, &ctx.record.site_id, pool_id);
    if publish_json_nonblocking(ctx.client, &topic, QoS::AtLeastOnce, false, &telemetry) {
        ctx.metrics
            .telemetry_published
            .fetch_add(1, Ordering::Relaxed);
    }
}

fn publish_retained_pool_event(
    ctx: &PublishCtx<'_>,
    pool_id: &str,
    event_type: &str,
    timestamp_ms: i64,
    printers: Vec<MqttPrinterWearSnapshot>,
    detail: Option<serde_json::Value>,
) {
    let payload = MqttPoolEventPayload {
        site_id: ctx.record.site_id.clone(),
        pool_id: pool_id.to_owned(),
        event_type: event_type.to_owned(),
        timestamp_ms,
        printers,
        detail,
    };
    let topic = resolve_topic_template(&ctx.record.events_topic, &ctx.record.site_id, pool_id);
    if publish_json_nonblocking(ctx.client, &topic, QoS::AtLeastOnce, true, &payload) {
        ctx.metrics.events_published.fetch_add(1, Ordering::Relaxed);
    }
}

async fn pool_wear_snapshots(
    pipeline: &EdgePrintPipeline,
    pool_id: &str,
) -> Vec<MqttPrinterWearSnapshot> {
    let Ok(pools) = pipeline.pool_states().await else {
        return Vec::new();
    };
    pools
        .into_iter()
        .find(|p| p.pool_id == pool_id)
        .map(|p| {
            p.printers
                .iter()
                .map(MqttPrinterWearSnapshot::from_snapshot)
                .collect()
        })
        .unwrap_or_default()
}

fn publish_json_nonblocking<T: Serialize>(
    client: &AsyncClient,
    topic: &str,
    qos: QoS,
    retain: bool,
    payload: &T,
) -> bool {
    let Ok(bytes) = serde_json::to_vec(payload) else {
        return false;
    };
    match client.try_publish(topic, qos, retain, bytes) {
        Ok(()) => true,
        Err(err) => {
            event!(
                name: "edge.mqtt.publish_dropped",
                Level::WARN,
                mqtt.topic = %topic,
                error.message = %err,
                "dropped MQTT publish because outbound queue is full or disconnected"
            );
            false
        }
    }
}
