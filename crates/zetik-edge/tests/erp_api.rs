//! Integration tests for the ERP Bridge REST/SSE and inbound payload API (EPIC 4.2).

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "integration tests panic via expect on setup and end-to-end assertions"
)]

use std::collections::BTreeMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CreatePrinterPoolInput, EdgeCapability, EdgeError, EdgeEvent, EdgeServer,
    EdgeServerConfig, EdgeServerHandle, EdgeStore, EdgeStoreConfig, EntitlementProvider,
    ErpBridgePort, ErpBridgeStatus, ErpConnectorHealth, ErpConnectorKind, ErpConnectorProfileInput,
    ErpConnectorProfileRecord, ErpConnectorStatus, ErpFieldMappingInput, ErpFieldMappingRecord,
    ErpFieldMappingRule, ErpInboundKind, ErpInboundRequest, ErpInboundResponse,
    ErpSubscriptionRenewalStatus, ErpSubscriptionStateInput, ErpTestConnectionResult,
    ErpTransportMode, MAX_ERP_ADMIN_BODY_BYTES, MAX_ERP_INBOUND_BODY_BYTES, ManualClock,
};

const T0_MS: i64 = 1_760_000_000_000;
const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn erp_route_public_types_are_send_and_sync_and_redact_inbound_headers() {
    assert_send_sync::<ErpTestConnectionResult>();
    assert_send_sync::<ErpInboundKind>();
    assert_send_sync::<ErpInboundRequest>();
    assert_send_sync::<ErpInboundResponse>();

    let mut headers = BTreeMap::new();
    headers.insert(
        "authorization".to_owned(),
        "Bearer super-secret-erp-token-123".to_owned(),
    );
    let req = ErpInboundRequest {
        kind: ErpInboundKind::SapIdoc,
        profile_id: "erp_sap_1".to_owned(),
        query: Some("validationToken=secret-tok".to_owned()),
        headers,
        body: b"<IDOC>secret-payload</IDOC>".to_vec(),
    };
    let debug = format!("{req:?}");
    assert!(!debug.contains("super-secret-erp-token-123"));
    assert!(!debug.contains("secret-tok"));
    assert!(!debug.contains("secret-payload"));
    assert!(debug.contains("authorization"));
}

#[derive(Debug)]
struct EnterpriseEntitlement;

impl EntitlementProvider for EnterpriseEntitlement {
    fn is_enabled(&self, _capability: EdgeCapability) -> bool {
        true
    }

    fn edition_label(&self) -> &'static str {
        "enterprise"
    }
}

#[derive(Debug)]
struct RecordingErpBridge {
    reloads: AtomicUsize,
    inbound_count: AtomicUsize,
}

impl RecordingErpBridge {
    fn new() -> Self {
        Self {
            reloads: AtomicUsize::new(0),
            inbound_count: AtomicUsize::new(0),
        }
    }
}

impl ErpBridgePort for RecordingErpBridge {
    fn status(&self) -> ErpBridgeStatus {
        ErpBridgeStatus {
            enabled: true,
            connectors: vec![ErpConnectorStatus {
                profile_id: "erp_sap_1".to_owned(),
                name: "SAP Plant 01".to_owned(),
                connector_kind: ErpConnectorKind::SapIdoc,
                transport_mode: ErpTransportMode::IdocXmlHttp,
                health: ErpConnectorHealth::Connected,
                last_event_at: Some("2026-10-09T12:00:00Z".to_owned()),
                error_count: 0,
                last_error: None,
            }],
        }
    }

    fn reload(&self) {
        self.reloads.fetch_add(1, Ordering::SeqCst);
    }

    fn test_connection<'a>(
        &'a self,
        profile_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<ErpTestConnectionResult, EdgeError>> + Send + 'a>> {
        let id = profile_id.to_owned();
        Box::pin(async move {
            Ok(ErpTestConnectionResult {
                profile_id: id,
                ok: true,
                latency_ms: 12,
                diagnostic: "HTTP 200 OK".to_owned(),
            })
        })
    }

    fn handle_inbound<'a>(
        &'a self,
        request: ErpInboundRequest,
    ) -> Pin<Box<dyn Future<Output = Result<ErpInboundResponse, EdgeError>> + Send + 'a>> {
        self.inbound_count.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if request.kind == ErpInboundKind::DynamicsBcWebhook
                && let Some(q) = request.query.as_deref()
                && let Some(token) = q.strip_prefix("validationToken=")
            {
                return Ok(ErpInboundResponse {
                    status_code: 200,
                    content_type: "text/plain; charset=utf-8".to_owned(),
                    body: token.as_bytes().to_vec(),
                });
            }
            let summary = serde_json::json!({
                "kind": request.kind,
                "profile_id": request.profile_id,
                "bytes": request.body.len(),
            });
            Ok(ErpInboundResponse {
                status_code: 200,
                content_type: "application/json".to_owned(),
                body: serde_json::to_vec(&summary).expect("serialize inbound reply"),
            })
        })
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    store: EdgeStore,
    server: EdgeServer,
    handle: EdgeServerHandle,
    auth: String,
}

impl Rig {
    fn addr(&self) -> SocketAddr {
        self.handle.local_addr()
    }
}

async fn rig(configure: impl FnOnce(&mut EdgeServerConfig)) -> Rig {
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[47_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");
    let admin = store
        .create_api_key("erp-admin", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    let mut config = EdgeServerConfig::default();
    configure(&mut config);
    let server = EdgeServer::new(store.clone(), clock, config).expect("server");
    let handle = server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    Rig {
        _dir: dir,
        store,
        server,
        handle,
        auth: format!("Bearer {}", admin.api_key),
    }
}

struct RawResponse {
    status: u16,
    content_type: String,
    body: String,
}

async fn send_raw(
    addr: SocketAddr,
    method: &str,
    path: &str,
    auth: Option<&str>,
    content_type: &str,
    payload: &[u8],
) -> RawResponse {
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut stream = TcpStream::connect(addr).await.expect("connect edge");
        let auth_header = auth
            .map(|value| format!("Authorization: {value}\r\n"))
            .unwrap_or_default();
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n{auth_header}Content-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        );
        stream.write_all(head.as_bytes()).await.expect("write head");
        stream.write_all(payload).await.expect("write body");
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.expect("read response");
        let text = String::from_utf8_lossy(&buf);
        let (header_block, body) = text.split_once("\r\n\r\n").expect("HTTP response framing");
        let status = header_block
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .expect("HTTP status code");
        let content_type = header_block
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-type")
                    .then(|| value.trim().to_owned())
            })
            .unwrap_or_default();
        RawResponse {
            status,
            content_type,
            body: body.to_owned(),
        }
    })
    .await
    .expect("HTTP request timed out")
}

#[tokio::test]
async fn community_rejects_every_erp_route_with_403_naming_enterprise_before_body_parsing() {
    let rig = rig(|_| {}).await;
    let invalid_body = b"{{not-json-or-xml";

    let admin_routes = [
        ("GET", "/api/v1/erp/status", b"".as_slice()),
        ("GET", "/api/v1/erp/events", b"".as_slice()),
        ("GET", "/api/v1/erp/profiles", b"".as_slice()),
        ("POST", "/api/v1/erp/profiles", invalid_body.as_slice()),
        ("GET", "/api/v1/erp/profiles/erp_1", b"".as_slice()),
        ("PUT", "/api/v1/erp/profiles/erp_1", invalid_body.as_slice()),
        ("DELETE", "/api/v1/erp/profiles/erp_1", b"".as_slice()),
        (
            "POST",
            "/api/v1/erp/profiles/erp_1/test-connection",
            b"".as_slice(),
        ),
        ("GET", "/api/v1/erp/mappings", b"".as_slice()),
        ("POST", "/api/v1/erp/mappings", invalid_body.as_slice()),
        ("DELETE", "/api/v1/erp/mappings/efm_1", b"".as_slice()),
        ("GET", "/api/v1/erp/subscriptions", b"".as_slice()),
    ];

    for (method, path, payload) in admin_routes {
        let resp = send_raw(
            rig.addr(),
            method,
            path,
            Some(&rig.auth),
            "application/json",
            payload,
        )
        .await;
        assert_eq!(
            resp.status, 403,
            "Community {method} {path} must return 403, got {} ({})",
            resp.status, resp.body
        );
        assert!(
            resp.body.contains("Enterprise"),
            "Community {method} {path} error must name Enterprise: {}",
            resp.body
        );
    }

    // Inbound ERP receiver routes must also reject Community with 403 naming "Enterprise"
    // BEFORE reading/parsing even an oversized or malformed payload.
    let inbound_routes = [
        "/api/v1/erp/inbound/sap/idoc/erp_sap_1",
        "/api/v1/erp/inbound/dynamics/bc/webhook/erp_bc_1?validationToken=abc",
        "/api/v1/erp/inbound/dynamics/fscm/events/erp_fscm_1",
    ];
    for path in inbound_routes {
        let resp = send_raw(
            rig.addr(),
            "POST",
            path,
            None,
            "application/xml",
            invalid_body,
        )
        .await;
        assert_eq!(
            resp.status, 403,
            "Community POST {path} must return 403, got {} ({})",
            resp.status, resp.body
        );
        assert!(
            resp.body.contains("Enterprise"),
            "Community POST {path} must name Enterprise: {}",
            resp.body
        );
    }

    rig.handle.shutdown().await;
}

#[tokio::test]
async fn enterprise_serves_crud_test_connection_inbound_and_enforces_body_caps() {
    let bridge = Arc::new(RecordingErpBridge::new());
    let port: Arc<dyn ErpBridgePort> = bridge.clone();
    let rig = rig(move |cfg| {
        cfg.entitlement = Arc::new(EnterpriseEntitlement);
        cfg.erp_bridge = port;
    })
    .await;

    // 1. Status endpoint
    let status_resp = send_raw(
        rig.addr(),
        "GET",
        "/api/v1/erp/status",
        Some(&rig.auth),
        "application/json",
        b"",
    )
    .await;
    assert_eq!(status_resp.status, 200);
    let status: ErpBridgeStatus = serde_json::from_str(&status_resp.body).expect("status json");
    assert!(status.enabled);
    assert_eq!(status.connectors.len(), 1);

    // 2. Profile CRUD triggers reload on every mutation
    let profile_input = ErpConnectorProfileInput {
        name: "SAP Plant 01".to_owned(),
        connector_kind: ErpConnectorKind::SapIdoc,
        transport_mode: ErpTransportMode::IdocXmlHttp,
        endpoint_url: "https://sap.internal.local:8443/idoc".to_owned(),
        callback_url: Some("https://sap.internal.local:8443/aleaud".to_owned()),
        secret_env_ref: Some("SAP_PLANT_01".to_owned()),
        options_json: r#"{"auth_mode":"basic"}"#.to_owned(),
        enabled: true,
    };
    let created = send_raw(
        rig.addr(),
        "POST",
        "/api/v1/erp/profiles",
        Some(&rig.auth),
        "application/json",
        &serde_json::to_vec(&profile_input).expect("encode input"),
    )
    .await;
    assert_eq!(created.status, 201, "create profile: {}", created.body);
    let record: ErpConnectorProfileRecord =
        serde_json::from_str(&created.body).expect("profile record");
    assert_eq!(bridge.reloads.load(Ordering::SeqCst), 1);

    // 3. Test-connection probe
    let probe = send_raw(
        rig.addr(),
        "POST",
        &format!("/api/v1/erp/profiles/{}/test-connection", record.id),
        Some(&rig.auth),
        "application/json",
        b"",
    )
    .await;
    assert_eq!(probe.status, 200, "test connection: {}", probe.body);
    let probe_result: ErpTestConnectionResult =
        serde_json::from_str(&probe.body).expect("probe result");
    assert!(probe_result.ok);
    assert_eq!(probe_result.profile_id, record.id);

    // 4. Field mapping upsert + list + delete
    let pool = rig
        .store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool_ship".to_owned()),
            name: "Shipping Pool".to_owned(),
            site_id: "site_01".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .expect("seed printer pool");
    let mapping_input = ErpFieldMappingInput {
        profile_id: record.id.clone(),
        document_type: "DELVRY07".to_owned(),
        template_commit_id: None,
        pool_id: pool.id,
        rules: vec![ErpFieldMappingRule {
            source_path: "E1EDL37/EXIDV".to_owned(),
            target_variable: "sscc".to_owned(),
            default_value: None,
            required: true,
        }],
        enabled: true,
    };
    let mapping_resp = send_raw(
        rig.addr(),
        "POST",
        "/api/v1/erp/mappings",
        Some(&rig.auth),
        "application/json",
        &serde_json::to_vec(&mapping_input).expect("encode mapping"),
    )
    .await;
    assert_eq!(
        mapping_resp.status, 200,
        "upsert mapping: {}",
        mapping_resp.body
    );
    let mapping: ErpFieldMappingRecord =
        serde_json::from_str(&mapping_resp.body).expect("mapping record");
    assert_eq!(bridge.reloads.load(Ordering::SeqCst), 2);

    // 5. Subscriptions list
    let _ = rig
        .store
        .upsert_erp_subscription_state(ErpSubscriptionStateInput {
            profile_id: record.id.clone(),
            subscription_id: "sub-001".to_owned(),
            resource: "api/v2.0/companies(1)/salesShipments".to_owned(),
            notification_url: "https://relay.zetik.example/nodes/edge-1/api/v1/erp/inbound/dynamics/bc/webhook/erp_1".to_owned(),
            client_state_ref: Some("BC_CLIENT_STATE".to_owned()),
            expiration_date_time: "2026-10-12T12:00:00Z".to_owned(),
            last_renewed_at: None,
            last_renewal_status: ErpSubscriptionRenewalStatus::Active,
            last_error: None,
        })
        .expect("seed subscription");
    let subs_resp = send_raw(
        rig.addr(),
        "GET",
        &format!("/api/v1/erp/subscriptions?profile_id={}", record.id),
        Some(&rig.auth),
        "application/json",
        b"",
    )
    .await;
    assert_eq!(subs_resp.status, 200);
    assert!(subs_resp.body.contains("sub-001"));

    // 6. Inbound BC validationToken handshake echoes text/plain 200 OK
    let bc_handshake = send_raw(
        rig.addr(),
        "POST",
        &format!(
            "/api/v1/erp/inbound/dynamics/bc/webhook/{}?validationToken=bc-ok-42",
            record.id
        ),
        None,
        "text/plain",
        b"",
    )
    .await;
    assert_eq!(bc_handshake.status, 200);
    assert!(bc_handshake.content_type.starts_with("text/plain"));
    assert_eq!(bc_handshake.body, "bc-ok-42");
    assert_eq!(bridge.inbound_count.load(Ordering::SeqCst), 1);

    // 7. Bounded body cap (+1 byte) on admin CRUD (64 KiB + 1)
    let oversize_admin = vec![b'a'; MAX_ERP_ADMIN_BODY_BYTES + 1];
    let admin_too_large = send_raw(
        rig.addr(),
        "POST",
        "/api/v1/erp/profiles",
        Some(&rig.auth),
        "application/json",
        &oversize_admin,
    )
    .await;
    assert_eq!(
        admin_too_large.status, 413,
        "admin body > 64 KiB must return 413, got {} ({})",
        admin_too_large.status, admin_too_large.body
    );

    // 8. Bounded body cap (+1 byte) on inbound payload (2 MiB + 1)
    let oversize_inbound = vec![b'x'; MAX_ERP_INBOUND_BODY_BYTES + 1];
    let inbound_too_large = send_raw(
        rig.addr(),
        "POST",
        &format!("/api/v1/erp/inbound/sap/idoc/{}", record.id),
        None,
        "application/xml",
        &oversize_inbound,
    )
    .await;
    assert_eq!(
        inbound_too_large.status, 413,
        "inbound body > 2 MiB must return 413, got {} ({})",
        inbound_too_large.status, inbound_too_large.body
    );

    // 9. Delete mapping & profile
    let del_map = send_raw(
        rig.addr(),
        "DELETE",
        &format!("/api/v1/erp/mappings/{}", mapping.id),
        Some(&rig.auth),
        "application/json",
        b"",
    )
    .await;
    assert_eq!(del_map.status, 204);
    let del_prof = send_raw(
        rig.addr(),
        "DELETE",
        &format!("/api/v1/erp/profiles/{}", record.id),
        Some(&rig.auth),
        "application/json",
        b"",
    )
    .await;
    assert_eq!(del_prof.status, 204);
    assert_eq!(bridge.reloads.load(Ordering::SeqCst), 4);

    rig.handle.shutdown().await;
}

#[tokio::test]
async fn erp_sse_streams_status_and_generic_events_filters_it_out() {
    let bridge = Arc::new(RecordingErpBridge::new());
    let port: Arc<dyn ErpBridgePort> = bridge.clone();
    let rig = rig(move |cfg| {
        cfg.entitlement = Arc::new(EnterpriseEntitlement);
        cfg.erp_bridge = port;
    })
    .await;

    // Connect to /api/v1/erp/events and verify initial snapshot + live event
    let mut erp_stream = TcpStream::connect(rig.addr())
        .await
        .expect("connect erp sse");
    let erp_req = format!(
        "GET /api/v1/erp/events HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: {}\r\nAccept: text/event-stream\r\n\r\n",
        rig.auth
    );
    erp_stream
        .write_all(erp_req.as_bytes())
        .await
        .expect("write erp sse req");

    // Connect to generic /api/v1/events
    let mut generic_stream = TcpStream::connect(rig.addr())
        .await
        .expect("connect generic sse");
    let generic_req = format!(
        "GET /api/v1/events HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: {}\r\nAccept: text/event-stream\r\n\r\n",
        rig.auth
    );
    generic_stream
        .write_all(generic_req.as_bytes())
        .await
        .expect("write generic sse req");

    // Wait until both SSE endpoints have written their initial response headers & snapshot
    // before publishing live events.
    let mut erp_buf = vec![0_u8; 4096];
    let mut erp_text = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline && !erp_text.contains("erp_sap_1") {
        let n = tokio::time::timeout(Duration::from_secs(2), erp_stream.read(&mut erp_buf))
            .await
            .expect("erp sse initial timeout")
            .expect("erp sse initial read");
        if n == 0 {
            break;
        }
        erp_text.push_str(&String::from_utf8_lossy(&erp_buf[..n]));
    }
    let mut gen_buf = vec![0_u8; 4096];
    let mut gen_text = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline && !gen_text.contains("pool_state") {
        let n = tokio::time::timeout(Duration::from_secs(2), generic_stream.read(&mut gen_buf))
            .await
            .expect("generic sse initial timeout")
            .expect("generic sse initial read");
        if n == 0 {
            break;
        }
        gen_text.push_str(&String::from_utf8_lossy(&gen_buf[..n]));
    }

    // Publish a live ErpStatus update followed by a generic PrinterFaulted marker
    rig.server
        .publish_event(EdgeEvent::ErpStatus(Box::new(ErpConnectorStatus {
            profile_id: "erp_sap_live".to_owned(),
            name: "SAP Live".to_owned(),
            connector_kind: ErpConnectorKind::SapIdoc,
            transport_mode: ErpTransportMode::IdocXmlHttp,
            health: ErpConnectorHealth::Degraded,
            last_event_at: Some("2026-10-09T12:05:00Z".to_owned()),
            error_count: 2,
            last_error: Some("ALEAUD timeout".to_owned()),
        })));
    rig.server.publish_event(EdgeEvent::PrinterFaulted {
        pool_id: "pool_1".to_owned(),
        printer_id: "prn_1".to_owned(),
        reason: "marker".to_owned(),
    });

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline && !erp_text.contains("erp_sap_live") {
        let n = tokio::time::timeout(Duration::from_secs(2), erp_stream.read(&mut erp_buf))
            .await
            .expect("erp sse timeout")
            .expect("erp sse read");
        if n == 0 {
            break;
        }
        erp_text.push_str(&String::from_utf8_lossy(&erp_buf[..n]));
    }
    assert!(erp_text.contains("event: erp_status"));
    assert!(erp_text.contains("erp_sap_1"));
    assert!(erp_text.contains("erp_sap_live"));

    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio::time::Instant::now() < deadline && !gen_text.contains("printer_faulted") {
        let n = tokio::time::timeout(Duration::from_secs(2), generic_stream.read(&mut gen_buf))
            .await
            .expect("generic sse timeout")
            .expect("generic sse read");
        if n == 0 {
            break;
        }
        gen_text.push_str(&String::from_utf8_lossy(&gen_buf[..n]));
    }
    assert!(gen_text.contains("event: printer_faulted"));
    assert!(
        !gen_text.contains("erp_status") && !gen_text.contains("erp_sap_live"),
        "generic /api/v1/events must filter out capability-gated erp_status events: {gen_text}"
    );

    drop(erp_stream);
    drop(generic_stream);
    tokio::time::timeout(Duration::from_secs(5), rig.handle.shutdown())
        .await
        .expect("edge server shutdown timed out");
}
