//! Loopback MQTT 3.1.1 integration tests for `zetik-edge` UNS bridge.

#![expect(clippy::expect_used, reason = "integration tests assert via expect")]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end loopback broker and edge integration scenarios"
)]

// Rust guideline compliant 2026-12-09

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CreatePrinterEndpointInput, CreatePrinterPoolInput, DEFAULT_EVENTS_TOPIC_TEMPLATE,
    DEFAULT_SUBSCRIBE_TOPIC_TEMPLATE, DEFAULT_TELEMETRY_TOPIC_TEMPLATE, EdgeError, EdgeEvent,
    EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig, ManualClock, MqttBridgeConfig,
    MqttBridgeHandle, MqttBridgeMetrics, MqttConfigRecord, MqttPoolEventPayload, MqttPoolTelemetry,
    MqttPrintRequest, RfidPendingDecision, UpsertMqttConfigInput, extract_pool_from_topic,
    resolve_topic_template, subscription_filter_from_template,
};
use zetik_spool::{FaultKind, PoolRole, VirtualPrinter, VirtualPrinterConfig};

fn assert_send_sync<T: Send + Sync>() {}

fn loopback_ephemeral() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
}

fn test_signing_key(seed_byte: u8) -> CompositeSigningKey {
    CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[seed_byte; 64])
        .expect("derive test signing key")
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BrokerPublish {
    topic: String,
    payload: Vec<u8>,
    qos: u8,
    retain: bool,
}

#[derive(Debug, Clone)]
struct OutboundPublish {
    topic: String,
    payload: Vec<u8>,
    packet_id: u16,
    dup: bool,
}

struct LoopbackMqttBroker {
    addr: SocketAddr,
    subscriptions: Arc<Mutex<Vec<(String, u8)>>>,
    published: Arc<Mutex<Vec<BrokerPublish>>>,
    pubacks: Arc<Mutex<Vec<u16>>>,
    outbound_tx: broadcast::Sender<OutboundPublish>,
    shutdown_tx: watch::Sender<bool>,
    accept_task: JoinHandle<()>,
}

impl LoopbackMqttBroker {
    async fn start_on(bind_addr: SocketAddr) -> Self {
        let listener = TcpListener::bind(bind_addr)
            .await
            .expect("bind loopback MQTT broker");
        let addr = listener.local_addr().expect("broker local_addr");
        let subscriptions = Arc::new(Mutex::new(Vec::new()));
        let published = Arc::new(Mutex::new(Vec::new()));
        let pubacks = Arc::new(Mutex::new(Vec::new()));
        let (outbound_tx, _) = broadcast::channel::<OutboundPublish>(64);
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let subs_c = Arc::clone(&subscriptions);
        let pubs_c = Arc::clone(&published);
        let acks_c = Arc::clone(&pubacks);
        let out_c = outbound_tx.clone();

        let accept_task = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    biased;
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                        continue;
                    }
                    res = listener.accept() => res,
                };
                let Ok((stream, _)) = accepted else {
                    break;
                };
                let s = Arc::clone(&subs_c);
                let p = Arc::clone(&pubs_c);
                let a = Arc::clone(&acks_c);
                let rx = out_c.subscribe();
                let shut = shutdown_rx.clone();
                tokio::spawn(async move {
                    handle_mqtt_client(stream, s, p, a, rx, shut).await;
                });
            }
        });

        Self {
            addr,
            subscriptions,
            published,
            pubacks,
            outbound_tx,
            shutdown_tx,
            accept_task,
        }
    }

    async fn start() -> Self {
        Self::start_on(loopback_ephemeral()).await
    }

    const fn addr(&self) -> SocketAddr {
        self.addr
    }

    fn subscriptions(&self) -> Vec<(String, u8)> {
        self.subscriptions.lock().expect("subs lock").clone()
    }

    fn published(&self) -> Vec<BrokerPublish> {
        self.published.lock().expect("pubs lock").clone()
    }

    fn pubacks(&self) -> Vec<u16> {
        self.pubacks.lock().expect("pubacks lock").clone()
    }

    fn send_qos1_publish(&self, topic: &str, payload: Vec<u8>, packet_id: u16, dup: bool) {
        let _ = self.outbound_tx.send(OutboundPublish {
            topic: topic.to_owned(),
            payload,
            packet_id,
            dup,
        });
    }

    async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.accept_task.await;
    }
}

fn encode_remaining_len(mut len: usize, out: &mut Vec<u8>) {
    loop {
        let mut byte = u8::try_from(len % 128).unwrap_or(0);
        len /= 128;
        if len > 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if len == 0 {
            break;
        }
    }
}

fn encode_qos1_publish_packet(msg: &OutboundPublish) -> Vec<u8> {
    let topic_bytes = msg.topic.as_bytes();
    let topic_len = u16::try_from(topic_bytes.len()).expect("topic length fits u16");
    let remaining_len = 2 + topic_bytes.len() + 2 + msg.payload.len();
    let mut pkt = Vec::with_capacity(remaining_len + 5);
    let mut header = 0x32_u8; // PUBLISH, QoS 1
    if msg.dup {
        header |= 0x08;
    }
    pkt.push(header);
    encode_remaining_len(remaining_len, &mut pkt);
    pkt.extend_from_slice(&topic_len.to_be_bytes());
    pkt.extend_from_slice(topic_bytes);
    pkt.extend_from_slice(&msg.packet_id.to_be_bytes());
    pkt.extend_from_slice(&msg.payload);
    pkt
}

async fn read_mqtt_packet(stream: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut first = [0_u8; 1];
    stream.read_exact(&mut first).await.ok()?;
    let mut multiplier: usize = 1;
    let mut remaining_len: usize = 0;
    loop {
        let mut b = [0_u8; 1];
        stream.read_exact(&mut b).await.ok()?;
        remaining_len += usize::from(b[0] & 0x7F) * multiplier;
        if (b[0] & 0x80) == 0 {
            break;
        }
        multiplier *= 128;
    }
    let mut body = vec![0_u8; remaining_len];
    if remaining_len > 0 {
        stream.read_exact(&mut body).await.ok()?;
    }
    Some((first[0], body))
}

async fn handle_mqtt_client(
    mut stream: TcpStream,
    subscriptions: Arc<Mutex<Vec<(String, u8)>>>,
    published: Arc<Mutex<Vec<BrokerPublish>>>,
    pubacks: Arc<Mutex<Vec<u16>>>,
    mut outbound_rx: broadcast::Receiver<OutboundPublish>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            biased;
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    break;
                }
            }
            out = outbound_rx.recv() => {
                if let Ok(msg) = out {
                    let pkt = encode_qos1_publish_packet(&msg);
                    if stream.write_all(&pkt).await.is_err() {
                        break;
                    }
                    let _ = stream.flush().await;
                }
            }
            pkt = read_mqtt_packet(&mut stream) => {
                let Some((header, body)) = pkt else {
                    break;
                };
                let packet_type = header >> 4;
                match packet_type {
                    1 => {
                        // CONNECT -> CONNACK (Accepted)
                        if stream.write_all(&[0x20, 0x02, 0x00, 0x00]).await.is_err() {
                            break;
                        }
                    }
                    3 => {
                        // PUBLISH
                        let qos = (header >> 1) & 0x03;
                        let retain = (header & 0x01) != 0;
                        if body.len() < 2 {
                            break;
                        }
                        let tlen = usize::from(u16::from_be_bytes([body[0], body[1]]));
                        if body.len() < 2 + tlen {
                            break;
                        }
                        let topic = String::from_utf8_lossy(&body[2..2 + tlen]).into_owned();
                        let mut pos = 2 + tlen;
                        if qos > 0 {
                            if body.len() < pos + 2 {
                                break;
                            }
                            let pkid_hi = body[pos];
                            let pkid_lo = body[pos + 1];
                            pos += 2;
                            if qos == 1
                                && stream.write_all(&[0x40, 0x02, pkid_hi, pkid_lo]).await.is_err()
                            {
                                break;
                            }
                        }
                        let payload = body[pos..].to_vec();
                        published.lock().expect("pubs lock").push(BrokerPublish {
                            topic,
                            payload,
                            qos,
                            retain,
                        });
                    }
                    4 => {
                        // PUBACK
                        if body.len() >= 2 {
                            let pkid = u16::from_be_bytes([body[0], body[1]]);
                            pubacks.lock().expect("pubacks lock").push(pkid);
                        }
                    }
                    8 => {
                        // SUBSCRIBE -> SUBACK
                        if body.len() < 2 {
                            break;
                        }
                        let pkid_hi = body[0];
                        let pkid_lo = body[1];
                        let mut pos = 2;
                        let mut granted = Vec::new();
                        while pos + 2 <= body.len() {
                            let tlen = usize::from(u16::from_be_bytes([body[pos], body[pos + 1]]));
                            pos += 2;
                            if pos + tlen + 1 > body.len() {
                                break;
                            }
                            let filter = String::from_utf8_lossy(&body[pos..pos + tlen]).into_owned();
                            pos += tlen;
                            let req_qos = body[pos];
                            pos += 1;
                            subscriptions.lock().expect("subs lock").push((filter, req_qos));
                            granted.push(req_qos);
                        }
                        let mut suback = vec![
                            0x90,
                            u8::try_from(2 + granted.len()).unwrap_or(2),
                            pkid_hi,
                            pkid_lo,
                        ];
                        suback.extend_from_slice(&granted);
                        if stream.write_all(&suback).await.is_err() {
                            break;
                        }
                    }
                    12 => {
                        // PINGREQ -> PINGRESP
                        if stream.write_all(&[0xD0, 0x00]).await.is_err() {
                            break;
                        }
                    }
                    14 => {
                        // DISCONNECT
                        break;
                    }
                    _ => {}
                }
                let _ = stream.flush().await;
            }
        }
    }
}

async fn wait_until<F>(timeout: Duration, mut condition: F)
where
    F: FnMut() -> bool,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if condition() {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for expected condition"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

async fn http_post_json(
    addr: SocketAddr,
    path: &str,
    bearer_key: &str,
    idem_key: Option<&str>,
    body: &Value,
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect HTTP");
    let body_bytes = serde_json::to_vec(body).expect("serialize JSON");
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: Bearer {bearer_key}\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if let Some(k) = idem_key {
        req.push_str("Idempotency-Key: ");
        req.push_str(k);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.expect("write req");
    stream.write_all(&body_bytes).await.expect("write body");
    stream.flush().await.expect("flush HTTP");

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read resp");
    let raw_str = String::from_utf8_lossy(&raw).into_owned();
    let (head, body_part) = raw_str.split_once("\r\n\r\n").expect("HTTP split");
    let status: u16 = head
        .lines()
        .next()
        .expect("status line")
        .split_whitespace()
        .nth(1)
        .expect("status code")
        .parse()
        .expect("numeric status");
    (status, body_part.to_owned())
}

#[test]
fn mqtt_public_types_are_send_and_sync() {
    assert_send_sync::<MqttConfigRecord>();
    assert_send_sync::<UpsertMqttConfigInput>();
    assert_send_sync::<MqttBridgeConfig>();
    assert_send_sync::<MqttBridgeHandle>();
    assert_send_sync::<MqttBridgeMetrics>();
    assert_send_sync::<MqttPrintRequest>();
    assert_send_sync::<MqttPoolTelemetry>();
    assert_send_sync::<MqttPoolEventPayload>();
}

#[test]
fn mqtt_config_persists_in_sqlite_with_uns_defaults() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("edge-mqtt.db");
    let clock = Arc::new(ManualClock::new(1_733_640_000_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x51),
        clock,
    )
    .expect("open EdgeStore");

    let input = UpsertMqttConfigInput::new("factory-uns", "127.0.0.1", 1883, "zetik-edge-01")
        .with_site_id("lyon-plant-1")
        .with_enabled(true);
    let saved = store.upsert_mqtt_config(input).expect("upsert mqtt config");

    assert_eq!(saved.name, "factory-uns");
    assert_eq!(saved.site_id, "lyon-plant-1");
    assert_eq!(saved.broker_host, "127.0.0.1");
    assert_eq!(saved.broker_port, 1883);
    assert_eq!(saved.client_id, "zetik-edge-01");
    assert!(!saved.use_tls);
    assert_eq!(saved.subscribe_topic, DEFAULT_SUBSCRIBE_TOPIC_TEMPLATE);
    assert_eq!(saved.telemetry_topic, DEFAULT_TELEMETRY_TOPIC_TEMPLATE);
    assert_eq!(saved.events_topic, DEFAULT_EVENTS_TOPIC_TEMPLATE);
    assert_eq!(saved.qos, 1);
    assert!(saved.enabled);

    let fetched = store
        .get_mqtt_config(&saved.id)
        .expect("get mqtt config")
        .expect("mqtt config exists");
    assert_eq!(fetched, saved);

    let listed = store.list_mqtt_configs().expect("list mqtt configs");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0], saved);

    assert_eq!(
        resolve_topic_template(&saved.subscribe_topic, &saved.site_id, "line-a"),
        "zetik/lyon-plant-1/line-a/print/request"
    );
    assert_eq!(
        resolve_topic_template(&saved.telemetry_topic, &saved.site_id, "line-a"),
        "zetik/lyon-plant-1/line-a/telemetry"
    );
    assert_eq!(
        resolve_topic_template(&saved.events_topic, &saved.site_id, "line-a"),
        "zetik/lyon-plant-1/line-a/events"
    );
    assert_eq!(
        subscription_filter_from_template(&saved.subscribe_topic, &saved.site_id),
        "zetik/lyon-plant-1/+/print/request"
    );
    assert_eq!(
        extract_pool_from_topic(
            &saved.subscribe_topic,
            &saved.site_id,
            "zetik/lyon-plant-1/line-a/print/request"
        ),
        Some("line-a".to_owned())
    );
    assert_eq!(
        extract_pool_from_topic(
            &saved.subscribe_topic,
            &saved.site_id,
            "zetik/other-site/line-a/print/request"
        ),
        None
    );

    assert!(
        store
            .delete_mqtt_config(&saved.id)
            .expect("delete mqtt config")
    );
    assert_eq!(
        store.list_mqtt_configs().expect("list after delete"),
        Vec::<MqttConfigRecord>::new()
    );
}

#[tokio::test]
async fn mqtt_qos1_print_request_dispatches_and_deduplicates_redeliveries() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("edge-mqtt-qos1.db");
    let clock = Arc::new(ManualClock::new(1_733_640_100_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x52),
        clock.clone(),
    )
    .expect("open EdgeStore");

    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("vp-mqtt-1")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn virtual printer");

    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("line-a".to_owned()),
            site_id: "plant-a".to_owned(),
            name: "Line A".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("vp-mqtt-1".to_owned()),
            pool_id: pool.id.clone(),
            name: "Primary".to_owned(),
            host: printer.tcp_addr().ip().to_string(),
            port: printer.tcp_addr().port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");

    let server = EdgeServer::new(store.clone(), clock, EdgeServerConfig::default())
        .expect("create EdgeServer");
    let broker = LoopbackMqttBroker::start().await;

    let mqtt_cfg = store
        .upsert_mqtt_config(
            UpsertMqttConfigInput::new(
                "plant-a-uns",
                broker.addr().ip().to_string(),
                broker.addr().port(),
                "zetik-edge-test",
            )
            .with_site_id("plant-a")
            .with_enabled(true),
        )
        .expect("persist mqtt config");

    let bridge = MqttBridgeHandle::spawn(server.print_pipeline(), MqttBridgeConfig::new(mqtt_cfg))
        .expect("spawn mqtt bridge");

    wait_until(Duration::from_secs(5), || {
        bridge.is_connected()
            && broker
                .subscriptions()
                .iter()
                .any(|(f, q)| f == "zetik/plant-a/+/print/request" && *q == 1)
    })
    .await;

    let payload = serde_json::to_vec(&json!({
        "idempotency_key": "mes-order-42",
        "variables": { "lot": "L2026-42", "sku": "ZTK-001" },
        "quantity": 3
    }))
    .expect("serialize request");

    // Initial QoS 1 delivery.
    broker.send_qos1_publish(
        "zetik/plant-a/line-a/print/request",
        payload.clone(),
        1,
        false,
    );
    wait_until(Duration::from_secs(5), || {
        bridge.metrics().requests_dispatched == 1 && broker.pubacks().contains(&1)
    })
    .await;

    // Duplicate QoS 1 redelivery with identical idempotency_key.
    broker.send_qos1_publish("zetik/plant-a/line-a/print/request", payload, 2, true);
    wait_until(Duration::from_secs(5), || {
        bridge.metrics().requests_deduplicated == 1 && broker.pubacks().contains(&2)
    })
    .await;

    assert_eq!(
        printer.printed_count().await,
        3,
        "QoS 1 redelivery must never reprint labels"
    );

    let ledger_entries = store.read_ledger_entries(1, 50).expect("read ledger");
    assert!(
        ledger_entries
            .iter()
            .any(|e| e.event_type == "PRINT_COMPLETED" && e.actor_id == "mqtt:zetik-edge-test"),
        "print_ledger must record MQTT print completion"
    );
    let vk = store.verifying_key();
    let report = store.verify_ledger(Some(&vk)).expect("verify ledger");
    assert!(report.total_entries >= 1);

    bridge.shutdown().await;
    broker.shutdown().await;
    printer.shutdown().await;
}

#[tokio::test]
async fn mqtt_publishes_pool_telemetry_and_retained_failover_events() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("edge-mqtt-telemetry.db");
    let clock = Arc::new(ManualClock::new(1_733_640_200_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x53),
        clock.clone(),
    )
    .expect("open EdgeStore");

    let primary = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("vp-primary")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn primary");
    primary
        .schedule_fault_at_label(2, FaultKind::RibbonOut)
        .await;
    let standby = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("vp-standby")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn standby");

    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("line-b".to_owned()),
            site_id: "plant-b".to_owned(),
            name: "Line B".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");

    let server = EdgeServer::new(store.clone(), clock, EdgeServerConfig::default())
        .expect("create EdgeServer");
    let http_handle = server
        .spawn(loopback_ephemeral())
        .await
        .expect("spawn HTTP");
    let admin_key = store
        .create_api_key("admin-key", ApiKeyScope::Admin, None, "test")
        .expect("create admin key");

    // Register primary and standby via HTTP so spooler event forwarding is active.
    let (s1, _) = http_post_json(
        http_handle.local_addr(),
        &format!("/api/v1/pools/{}/printers", pool.id),
        &admin_key.api_key,
        None,
        &json!({
            "id": "vp-primary",
            "name": "Primary",
            "host": primary.tcp_addr().ip().to_string(),
            "port": primary.tcp_addr().port(),
            "role": "PRIMARY"
        }),
    )
    .await;
    assert_eq!(s1, 201);
    let (s2, _) = http_post_json(
        http_handle.local_addr(),
        &format!("/api/v1/pools/{}/printers", pool.id),
        &admin_key.api_key,
        None,
        &json!({
            "id": "vp-standby",
            "name": "Standby",
            "host": standby.tcp_addr().ip().to_string(),
            "port": standby.tcp_addr().port(),
            "role": "STANDBY_FAILOVER"
        }),
    )
    .await;
    assert_eq!(s2, 201);

    let broker = LoopbackMqttBroker::start().await;
    let mqtt_cfg = store
        .upsert_mqtt_config(
            UpsertMqttConfigInput::new(
                "plant-b-uns",
                broker.addr().ip().to_string(),
                broker.addr().port(),
                "zetik-edge-telemetry",
            )
            .with_site_id("plant-b")
            .with_enabled(true),
        )
        .expect("persist mqtt config");

    let bridge = MqttBridgeHandle::spawn(server.print_pipeline(), MqttBridgeConfig::new(mqtt_cfg))
        .expect("spawn mqtt bridge");

    // Initial retained pool_state must be published on connect.
    wait_until(Duration::from_secs(5), || {
        broker
            .published()
            .iter()
            .any(|m| m.topic == "zetik/plant-b/line-b/events" && m.qos == 1 && m.retain)
    })
    .await;

    // Trigger 5 labels: primary prints 2 then faults -> automatic failover prints 3 on standby.
    let (status, _) = http_post_json(
        http_handle.local_addr(),
        "/api/v1/print",
        &admin_key.api_key,
        Some("failover-mqtt-1"),
        &json!({
            "pool_id": "line-b",
            "quantity": 5,
            "variables": { "batch": "B-99" }
        }),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(primary.printed_count().await, 2);
    assert_eq!(standby.printed_count().await, 3);

    wait_until(Duration::from_secs(5), || {
        let pubs = broker.published();
        let has_telemetry = pubs.iter().any(|m| {
            m.topic == "zetik/plant-b/line-b/telemetry"
                && serde_json::from_slice::<MqttPoolTelemetry>(&m.payload)
                    .is_ok_and(|t| t.labels_printed_total == 5 && t.jobs_completed_total == 1)
        });
        let has_failover = pubs.iter().any(|m| {
            m.topic == "zetik/plant-b/line-b/events"
                && m.qos == 1
                && m.retain
                && serde_json::from_slice::<MqttPoolEventPayload>(&m.payload)
                    .is_ok_and(|e| e.event_type == "failover_triggered")
        });
        has_telemetry && has_failover
    })
    .await;

    bridge.shutdown().await;
    broker.shutdown().await;
    http_handle.shutdown().await;
    primary.shutdown().await;
    standby.shutdown().await;
}

#[tokio::test]
async fn rfid_reconciliation_required_publishes_a_team_lead_alert() {
    let dir = TempDir::new().expect("tempdir");
    let clock = Arc::new(ManualClock::new(1_733_640_200_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge-mqtt-rfid.db")),
        test_signing_key(0x55),
        clock.clone(),
    )
    .expect("open EdgeStore");
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("line-r".to_owned()),
            site_id: "plant-r".to_owned(),
            name: "Line R".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");
    let server = EdgeServer::new(store.clone(), clock, EdgeServerConfig::default())
        .expect("create EdgeServer");

    let broker = LoopbackMqttBroker::start().await;
    let mqtt_cfg = store
        .upsert_mqtt_config(
            UpsertMqttConfigInput::new(
                "plant-r-uns",
                broker.addr().ip().to_string(),
                broker.addr().port(),
                "zetik-edge-rfid",
            )
            .with_site_id("plant-r")
            .with_enabled(true),
        )
        .expect("persist mqtt config");
    let bridge = MqttBridgeHandle::spawn(server.print_pipeline(), MqttBridgeConfig::new(mqtt_cfg))
        .expect("spawn mqtt bridge");
    wait_until(Duration::from_secs(5), || {
        broker
            .published()
            .iter()
            .any(|m| m.topic == "zetik/plant-r/line-r/events")
    })
    .await;

    server.publish_event(EdgeEvent::RfidReconciliationRequired(RfidPendingDecision {
        decision_id: "rfd-1".to_owned(),
        job_id: "job-1".to_owned(),
        pool_id: "line-r".to_owned(),
        printer_id: Some("vp-rfid".to_owned()),
        sequence: 4,
        sscc: Some("006141410000000012".to_owned()),
        intended_epc: "3114257BF4000000000C0000".to_owned(),
        expected: None,
        observed: None,
    }));

    wait_until(Duration::from_secs(5), || {
        broker.published().iter().any(|m| {
            m.topic == "zetik/plant-r/line-r/events"
                && m.qos == 1
                && serde_json::from_slice::<MqttPoolEventPayload>(&m.payload).is_ok_and(|e| {
                    e.event_type == "rfid_reconciliation_required"
                        && e.detail.as_ref().is_some_and(|d| {
                            d["decision_id"] == "rfd-1"
                                && d["job_id"] == "job-1"
                                && d["sequence"] == 4
                                && d["sscc"] == "006141410000000012"
                        })
                })
        })
    })
    .await;

    bridge.shutdown().await;
    broker.shutdown().await;
}

#[tokio::test]
async fn mqtt_broker_outage_never_blocks_local_rest_printing_and_recovers_automatically() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("edge-mqtt-outage.db");
    let clock = Arc::new(ManualClock::new(1_733_640_300_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x54),
        clock.clone(),
    )
    .expect("open EdgeStore");

    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("vp-outage")
            .with_tcp_bind(loopback_ephemeral())
            .with_snmp_bind(loopback_ephemeral()),
    )
    .await
    .expect("spawn printer");
    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("line-c".to_owned()),
            site_id: "plant-c".to_owned(),
            name: "Line C".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("vp-outage".to_owned()),
            pool_id: "line-c".to_owned(),
            name: "Primary".to_owned(),
            host: printer.tcp_addr().ip().to_string(),
            port: printer.tcp_addr().port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");

    let server = EdgeServer::new(store.clone(), clock, EdgeServerConfig::default())
        .expect("create EdgeServer");
    let http_handle = server
        .spawn(loopback_ephemeral())
        .await
        .expect("spawn HTTP");
    let admin_key = store
        .create_api_key("admin-outage", ApiKeyScope::Admin, None, "test")
        .expect("create admin key");

    // Reserve an unused loopback port with no broker listening yet.
    let free_listener = TcpListener::bind(loopback_ephemeral())
        .await
        .expect("bind free port");
    let broker_addr = free_listener.local_addr().expect("free port addr");
    drop(free_listener);

    // Persist MQTT config via REST endpoint as well.
    let (cfg_status, cfg_body) = http_post_json(
        http_handle.local_addr(),
        "/api/v1/mqtt/configs",
        &admin_key.api_key,
        None,
        &json!({
            "name": "plant-c-uns",
            "site_id": "plant-c",
            "broker_host": broker_addr.ip().to_string(),
            "broker_port": broker_addr.port(),
            "client_id": "zetik-edge-outage",
            "enabled": true
        }),
    )
    .await;
    assert_eq!(cfg_status, 201);
    let mqtt_cfg: MqttConfigRecord = serde_json::from_str(&cfg_body).expect("parse mqtt config");

    let mut bridge_cfg = MqttBridgeConfig::new(mqtt_cfg);
    bridge_cfg.reconnect_initial_backoff = Duration::from_millis(40);
    bridge_cfg.reconnect_max_backoff = Duration::from_millis(120);

    let bridge =
        MqttBridgeHandle::spawn(server.print_pipeline(), bridge_cfg).expect("spawn mqtt bridge");

    // Wait for at least one failed connect attempt while broker is down.
    wait_until(Duration::from_secs(3), || {
        !bridge.is_connected() && bridge.metrics().reconnect_count >= 1
    })
    .await;

    // Local REST printing must succeed immediately while broker is unavailable.
    let (print_status, _) = http_post_json(
        http_handle.local_addr(),
        "/api/v1/print",
        &admin_key.api_key,
        Some("local-rest-during-outage"),
        &json!({
            "pool_id": "line-c",
            "quantity": 2
        }),
    )
    .await;
    assert_eq!(print_status, 201);
    assert_eq!(printer.printed_count().await, 2);

    // Bring up the loopback MQTT broker on the configured port; bridge must recover automatically.
    let broker = LoopbackMqttBroker::start_on(broker_addr).await;
    wait_until(Duration::from_secs(5), || {
        bridge.is_connected()
            && broker
                .subscriptions()
                .iter()
                .any(|(f, q)| f == "zetik/plant-c/+/print/request" && *q == 1)
    })
    .await;

    let payload = serde_json::to_vec(&json!({
        "idempotency_key": "after-reconnect-1",
        "quantity": 2
    }))
    .expect("serialize request");
    broker.send_qos1_publish("zetik/plant-c/line-c/print/request", payload, 7, false);

    wait_until(Duration::from_secs(5), || {
        bridge.metrics().requests_dispatched == 1
    })
    .await;
    assert_eq!(printer.printed_count().await, 4);

    bridge.shutdown().await;
    broker.shutdown().await;
    http_handle.shutdown().await;
    printer.shutdown().await;
}

#[tokio::test]
async fn mqtt_tls_request_fails_closed_without_plaintext_downgrade() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("edge-mqtt-tls.db");
    let clock = Arc::new(ManualClock::new(1_733_640_400_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x55),
        clock.clone(),
    )
    .expect("open EdgeStore");
    let server = EdgeServer::new(store.clone(), clock, EdgeServerConfig::default())
        .expect("create EdgeServer");

    let tls_cfg = store
        .upsert_mqtt_config(
            UpsertMqttConfigInput::new("tls-uns", "127.0.0.1", 8883, "zetik-tls")
                .with_use_tls(true)
                .with_enabled(true),
        )
        .expect("persist tls config");

    let err = MqttBridgeHandle::spawn(server.print_pipeline(), MqttBridgeConfig::new(tls_cfg))
        .expect_err("use_tls=true must fail closed without plaintext downgrade");
    assert!(matches!(err, EdgeError::InvalidConfig(_)));
}

#[tokio::test]
async fn live_edge_server_auto_spawns_persisted_mqtt_bridge() {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("edge-server-mqtt-auto.db");
    let clock = Arc::new(ManualClock::new(1_733_640_500_000));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(&db_path),
        test_signing_key(0x66),
        clock.clone(),
    )
    .expect("open EdgeStore");

    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("AUTO-MQTT-PRN")
            .with_tcp_bind(SocketAddr::from(([127, 0, 0, 1], 0)))
            .with_snmp_bind(SocketAddr::from(([127, 0, 0, 1], 0))),
    )
    .await
    .expect("spawn virtual printer");

    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("line-auto".to_owned()),
            site_id: "plant-auto".to_owned(),
            name: "Line Auto".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("create pool");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prn-auto".to_owned()),
            pool_id: pool.id.clone(),
            name: "Auto Primary".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: printer.tcp_addr().port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");

    let broker = LoopbackMqttBroker::start_on(SocketAddr::from(([127, 0, 0, 1], 0))).await;
    store
        .upsert_mqtt_config(
            UpsertMqttConfigInput::new(
                "auto-uns",
                "127.0.0.1",
                broker.addr.port(),
                "zetik-edge-auto",
            )
            .with_site_id("plant-auto")
            .with_enabled(true),
        )
        .expect("persist enabled mqtt config");

    // Spawning EdgeServer must automatically start the persisted MQTT bridge.
    let server =
        EdgeServer::new(store.clone(), clock, EdgeServerConfig::default()).expect("create server");
    let http_handle = server
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("spawn EdgeServer");

    wait_until(Duration::from_secs(5), || {
        !broker.subscriptions().is_empty()
    })
    .await;

    let payload = serde_json::to_vec(&serde_json::json!({
        "idempotency_key": "mqtt-auto-001",
        "raw_payload": "^XA^FO10,10^FDAUTO^FS^XZ",
        "quantity": 2
    }))
    .expect("serialize request");
    broker.send_qos1_publish(
        "zetik/plant-auto/line-auto/print/request",
        payload,
        11,
        false,
    );

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if printer.printed_count().await == 2 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for auto-spawned MQTT bridge to print"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    http_handle.shutdown().await;
    broker.shutdown().await;
    printer.shutdown().await;
}
