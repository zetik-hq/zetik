//! Integration tests for Zetik Station core tracer bullet (Issue #68).

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "Integration tests panic via expect on test setup and assertions"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CreatePrinterEndpointInput, CreatePrinterPoolInput, CreateScaleInput,
    CreateStationOperatorInput, CreateTemplateCommitInput, CreateTemplateInput, EdgeEvent,
    EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig, MAX_STATION_PHOTO_BYTES,
    ScaleProtocol, ScaleTransportType, StationKioskSummary, StationOperatorPublic,
    StationOperatorRecord, StationOperatorRole, StationPhotoAsset, StationProductRecord,
    StationProfileRecord, StationStateSnapshot, StationWorkOrderRecord, StationWorkOrderStatus,
    StationWorkOrderView, SystemClock, UpdateStationOperatorInput, UpsertStationProductInput,
    UpsertStationProfileInput, UpsertStationWorkOrderInput, check_pg17_ddl_parity,
    expected_schema_tables,
};
use zetik_spool::{PoolRole, VirtualPrinter, VirtualPrinterConfig};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn station_public_types_are_send_and_sync_and_redact_secrets() {
    assert_send_sync::<StationOperatorRole>();
    assert_send_sync::<StationOperatorRecord>();
    assert_send_sync::<StationOperatorPublic>();
    assert_send_sync::<CreateStationOperatorInput>();
    assert_send_sync::<UpdateStationOperatorInput>();
    assert_send_sync::<StationProductRecord>();
    assert_send_sync::<UpsertStationProductInput>();
    assert_send_sync::<StationPhotoAsset>();
    assert_send_sync::<StationWorkOrderStatus>();
    assert_send_sync::<StationWorkOrderRecord>();
    assert_send_sync::<StationWorkOrderView>();
    assert_send_sync::<UpsertStationWorkOrderInput>();
    assert_send_sync::<StationProfileRecord>();
    assert_send_sync::<UpsertStationProfileInput>();
    assert_send_sync::<StationKioskSummary>();
    assert_send_sync::<StationStateSnapshot>();

    let input = CreateStationOperatorInput {
        id: None,
        display_name: "Alice Martin".to_owned(),
        badge: "BADGE-SECRET-9991".to_owned(),
        pin: Some("4829".to_owned()),
        role: StationOperatorRole::Operator,
        active: true,
    };
    let debug_str = format!("{input:?}");
    assert!(
        !debug_str.contains("BADGE-SECRET-9991"),
        "badge must be redacted in Debug output: {debug_str}"
    );
    assert!(
        !debug_str.contains("4829"),
        "PIN must be redacted in Debug output: {debug_str}"
    );

    let update_input = UpdateStationOperatorInput {
        display_name: "Alice Martin".to_owned(),
        badge: Some("BADGE-UPDATE-SECRET-7777".to_owned()),
        pin: Some("9182".to_owned()),
        role: StationOperatorRole::Supervisor,
        active: true,
    };
    let update_debug = format!("{update_input:?}");
    assert!(
        !update_debug.contains("BADGE-UPDATE-SECRET-7777"),
        "UpdateStationOperatorInput badge must be redacted in Debug output: {update_debug}"
    );
    assert!(
        !update_debug.contains("9182"),
        "UpdateStationOperatorInput PIN must be redacted in Debug output: {update_debug}"
    );
}

#[test]
fn migrations_include_station_tables_with_pg17_ddl_parity() {
    check_pg17_ddl_parity().expect("PG17 DDL parity must hold after station migration");
    let expected = expected_schema_tables();
    for table in [
        "station_operators",
        "station_products",
        "station_work_orders",
        "station_profiles",
    ] {
        assert!(
            expected.contains(&table),
            "expected_schema_tables() missing `{table}`"
        );
    }

    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[7_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock,
    )
    .expect("store");
    let actual_tables = store.list_tables().expect("list tables");
    for table in [
        "station_operators",
        "station_products",
        "station_work_orders",
        "station_profiles",
    ] {
        assert!(
            actual_tables.iter().any(|t| t == table),
            "SQLite database missing migrated table `{table}`"
        );
    }
}

struct HttpResponse {
    status: u16,
    headers: String,
    body: Vec<u8>,
}

impl HttpResponse {
    fn body_str(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|err| {
            panic!(
                "invalid JSON body (status {}): {err}\nraw: {}",
                self.status,
                self.body_str()
            )
        })
    }

    fn extract_cookie(&self, name: &str) -> Option<String> {
        let prefix = format!("{name}=");
        for line in self.headers.lines() {
            if let Some((_, val)) = line.split_once(':')
                && line.to_ascii_lowercase().starts_with("set-cookie:")
            {
                let trimmed = val.trim();
                if let Some(rest) = trimmed.strip_prefix(&prefix) {
                    let token = rest.split(';').next().unwrap_or("");
                    return Some(token.to_owned());
                }
            }
        }
        None
    }
}

async fn send_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&str>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to edge server");
    let body_bytes = body.unwrap_or("");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_bytes.len()
    );
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in extra_headers {
        req.push_str(k);
        req.push_str(": ");
        req.push_str(v);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    req.push_str(body_bytes);

    stream
        .write_all(req.as_bytes())
        .await
        .expect("write request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");

    let split_pos = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP header/body delimiter");
    let head = String::from_utf8_lossy(&raw[..split_pos]).into_owned();
    let resp_body = raw[split_pos + 4..].to_vec();
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("HTTP status code");
    HttpResponse {
        status,
        headers: head,
        body: resp_body,
    }
}

fn minimal_label_ir_json() -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "ir_version": "1.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc09",
        "canvas": {
            "width_um": 100_000,
            "height_um": 50_000,
            "corner_radius_um": 0,
            "gap_um": 3_000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "variables": {
            "product_name": { "type": "string", "max_length": 64 },
            "lot": { "type": "string", "max_length": 32 },
            "of_number": { "type": "string", "max_length": 32 }
        },
        "layers": [
            {
                "type": "rich_text",
                "layer_id": "title",
                "x_um": 4_000,
                "y_um": 4_000,
                "width_um": 92_000,
                "height_um": 12_000,
                "rotation": 0,
                "text_expr": "product_name",
                "font_family": "sans",
                "font_size_um": 3_000,
                "align": "left"
            }
        ]
    }))
    .expect("serialize IR")
}

fn encode_b64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(TABLE[usize::from(b0 >> 2)] as char);
        out.push(TABLE[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))] as char);
        if chunk.len() > 1 {
            out.push(TABLE[usize::from(((b1 & 0x0F) << 2) | (b2 >> 6))] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[usize::from(b2 & 0x3F)] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "End-to-end integration test verifies the full Zetik Station tracer bullet"
)]
async fn station_end_to_end_tracer_bullet_and_embedded_routes() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[42_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");

    // Seed admin and least-privilege station API keys
    let admin_key = store
        .create_api_key("admin-test", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    let station_key = store
        .create_api_key("kiosk-line-1", ApiKeyScope::Station, None, "test-bootstrap")
        .expect("station key");
    let admin_auth = format!("Bearer {}", admin_key.api_key);
    let station_auth = format!("Bearer {}", station_key.api_key);

    // Seed virtual TCP 9100 printer + pool + template + commit
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("STATION-PRN")
            .with_tcp_bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .with_snmp_bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)),
    )
    .await
    .expect("virtual printer");
    let printer_addr = printer.tcp_addr();

    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-line-1".to_owned()),
            name: "Line 1 Pool".to_owned(),
            site_id: "site-local".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 4,
        })
        .expect("create pool");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("printer-zt411-1".to_owned()),
            pool_id: "pool-line-1".to_owned(),
            name: "Zebra ZT411 #1".to_owned(),
            host: printer_addr.ip().to_string(),
            port: printer_addr.port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create printer");
    store
        .create_template(CreateTemplateInput {
            id: Some("tpl-salmon".to_owned()),
            tenant_id: "local".to_owned(),
            slug: "salmon-tray".to_owned(),
            name: "Salmon Tray Label".to_owned(),
            description: "Catch-weight tray label".to_owned(),
        })
        .expect("create template");
    store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("commit-salmon-v1".to_owned()),
            template_id: "tpl-salmon".to_owned(),
            parent_commit_id: None,
            ir_payload: minimal_label_ir_json(),
            author_id: "admin".to_owned(),
            commit_message: "Initial release".to_owned(),
            activate: true,
        })
        .expect("create commit");

    let server = EdgeServer::new(store, clock, EdgeServerConfig::default()).expect("server");
    let mut events_sub = server.subscribe_events();
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    // 1. Verify embedded /station/ serving, / edge-ui preservation, and /api/* JSON 404 isolation.
    let redirect_resp = send_http(addr, "GET", "/station", &[], None).await;
    assert!(
        redirect_resp.status == 301 || redirect_resp.status == 308 || redirect_resp.status == 307,
        "GET /station must redirect to /station/, got {}",
        redirect_resp.status
    );
    assert!(
        redirect_resp
            .headers
            .to_ascii_lowercase()
            .contains("location: /station/"),
        "redirect must point to /station/: {}",
        redirect_resp.headers
    );

    let station_html = send_http(addr, "GET", "/station/", &[], None).await;
    assert_eq!(station_html.status, 200);
    assert!(station_html.body_str().contains("<!doctype html>"));

    let station_sub = send_http(addr, "GET", "/station/line-1/kiosk", &[], None).await;
    assert_eq!(station_sub.status, 200);
    assert!(station_sub.body_str().contains("<!doctype html>"));

    let root_html = send_http(addr, "GET", "/", &[], None).await;
    assert_eq!(root_html.status, 200);
    assert!(root_html.body_str().contains("<!doctype html>"));

    let api_404 = send_http(addr, "GET", "/api/v1/unknown-station-route", &[], None).await;
    assert_eq!(api_404.status, 404);
    assert_eq!(api_404.json()["error"], "not_found");

    // 2. Verify least-privilege `station` scope cannot access admin endpoints.
    let forbidden_keys = send_http(
        addr,
        "GET",
        "/api/v1/auth/keys",
        &[("Authorization", &station_auth)],
        None,
    )
    .await;
    assert_eq!(forbidden_keys.status, 403);

    let forbidden_create_op = send_http(
        addr,
        "POST",
        "/api/v1/station-operators",
        &[("Authorization", &station_auth)],
        Some(r#"{"display_name":"Intruder","badge":"BAD","role":"SUPERVISOR"}"#),
    )
    .await;
    assert_eq!(forbidden_create_op.status, 403);

    // 3. Admin creates operator (badge + PIN), product with 1x1 PNG photo, work order, and station profile.
    let op_resp = send_http(
        addr,
        "POST",
        "/api/v1/station-operators",
        &[("Authorization", &admin_auth)],
        Some(
            r#"{
                "id": "op-alice",
                "display_name": "Alice Martin",
                "badge": "RFID-ALICE-001",
                "pin": "2580",
                "role": "OPERATOR",
                "active": true
            }"#,
        ),
    )
    .await;
    assert_eq!(
        op_resp.status,
        201,
        "create operator: {}",
        op_resp.body_str()
    );
    let op_body = op_resp.body_str();
    assert!(
        !op_body.contains("RFID-ALICE-001"),
        "badge leaked in response"
    );
    assert!(!op_body.contains("2580"), "PIN leaked in response");
    assert!(
        !op_body.contains("badge_hash"),
        "badge_hash leaked in response"
    );
    assert!(!op_body.contains("pin_hash"), "pin_hash leaked in response");

    // Minimal valid 1x1 PNG bytes
    let png_bytes: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE,
    ];
    let png_b64 = encode_b64(png_bytes);

    // Reject oversized photo (> 512 KB)
    let oversized_b64 = encode_b64(&vec![0_u8; MAX_STATION_PHOTO_BYTES + 1]);
    let oversized_resp = send_http(
        addr,
        "POST",
        "/api/v1/station-products",
        &[("Authorization", &admin_auth)],
        Some(
            &serde_json::json!({
                "sku": "TOO-BIG",
                "gtin": "03760123456789",
                "name": "Too Big Photo",
                "photo_mime": "image/png",
                "photo_base64": oversized_b64
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(oversized_resp.status, 400);

    let prod_resp = send_http(
        addr,
        "POST",
        "/api/v1/station-products",
        &[("Authorization", &admin_auth)],
        Some(
            &serde_json::json!({
                "id": "prod-salmon-250",
                "sku": "SALMON-250G",
                "gtin": "03760123456789",
                "name": "Atlantic Salmon Fillet 250g",
                "min_target_mg": 240_000,
                "max_target_mg": 265_000,
                "photo_mime": "image/png",
                "photo_base64": png_b64
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(
        prod_resp.status,
        201,
        "create product: {}",
        prod_resp.body_str()
    );
    assert_eq!(
        prod_resp.json()["photo_url"],
        "/api/v1/stations/assets/prod-salmon-250"
    );

    let wo_resp = send_http(
        addr,
        "POST",
        "/api/v1/station-work-orders",
        &[("Authorization", &admin_auth)],
        Some(
            &serde_json::json!({
                "id": "wo-1001",
                "of_number": "OF-2026-1001",
                "product_id": "prod-salmon-250",
                "locked_lot": "LOT-26-441A",
                "target_quantity": 50,
                "status": "ACTIVE"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(
        wo_resp.status,
        201,
        "create work order: {}",
        wo_resp.body_str()
    );

    let profile_resp = send_http(
        addr,
        "POST",
        "/api/v1/stations",
        &[("Authorization", &admin_auth)],
        Some(
            &serde_json::json!({
                "id": "station-line-1",
                "name": "Packaging Line 1",
                "template_id": "tpl-salmon",
                "pool_id": "pool-line-1",
                "allow_remote_tare_zero": false,
                "visible_fields": ["product_name", "lot", "of_number"]
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(
        profile_resp.status,
        201,
        "create station profile: {}",
        profile_resp.body_str()
    );

    // 4. Operator signs in via badge scan and receives HttpOnly station session cookie.
    let badge_login = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-line-1/auth/login",
        &[],
        Some(r#"{"badge":"RFID-ALICE-001"}"#),
    )
    .await;
    assert_eq!(
        badge_login.status,
        200,
        "badge login failed: {}",
        badge_login.body_str()
    );
    let session_cookie = badge_login
        .extract_cookie("zetik_station_session")
        .expect("station session cookie must be issued");
    let cookie_header = format!("zetik_station_session={session_cookie}");
    assert_eq!(
        badge_login.json()["active_operator"]["display_name"],
        "Alice Martin"
    );

    // Also verify PIN sign-in works.
    let pin_login = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-line-1/auth/login",
        &[],
        Some(r#"{"pin":"2580"}"#),
    )
    .await;
    assert_eq!(
        pin_login.status,
        200,
        "PIN login failed: {}",
        pin_login.body_str()
    );

    // Station session cookie must NOT grant admin privileges.
    let cookie_admin_attempt = send_http(
        addr,
        "POST",
        "/api/v1/ledger/seal",
        &[("Cookie", &cookie_header)],
        None,
    )
    .await;
    assert_eq!(cookie_admin_attempt.status, 403);

    // 5. Fetch local Air-Gap product reference photo via station cookie.
    let photo_resp = send_http(
        addr,
        "GET",
        "/api/v1/stations/assets/prod-salmon-250",
        &[("Cookie", &cookie_header)],
        None,
    )
    .await;
    assert_eq!(photo_resp.status, 200);
    assert!(
        photo_resp
            .headers
            .to_ascii_lowercase()
            .contains("content-type: image/png")
    );
    assert_eq!(photo_resp.body, png_bytes);

    // 6. Select active Work Order by OF scan.
    let select_resp = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-line-1/select-work-order",
        &[("Cookie", &cookie_header)],
        Some(r#"{"of_number":"OF-2026-1001"}"#),
    )
    .await;
    assert_eq!(
        select_resp.status,
        200,
        "select work order: {}",
        select_resp.body_str()
    );
    assert_eq!(
        select_resp.json()["active_work_order"]["locked_lot"],
        "LOT-26-441A"
    );

    // 7. Render live monochrome thermal preview.
    let preview_resp = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-line-1/preview",
        &[("Cookie", &cookie_header)],
        Some("{}"),
    )
    .await;
    assert_eq!(
        preview_resp.status,
        200,
        "station preview: {}",
        preview_resp.body_str()
    );
    assert!(
        !preview_resp.json()["png_base64"]
            .as_str()
            .unwrap_or("")
            .is_empty(),
        "preview must return non-empty 1-bit PNG base64"
    );

    // 8. Trigger manual print -> dispatches to TCP 9100 virtual printer, updates printed_quantity, seals in print_ledger.
    let print_resp = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-line-1/print",
        &[("Cookie", &cookie_header)],
        Some(r#"{"quantity":2}"#),
    )
    .await;
    assert_eq!(
        print_resp.status,
        201,
        "station print: {}",
        print_resp.body_str()
    );
    assert_eq!(print_resp.json()["total_labels"], 2);

    // Confirm virtual TCP 9100 printer received the ZPL payload.
    let received = printer.printed_labels().await;
    assert_eq!(
        received.len(),
        2,
        "virtual TCP 9100 printer must receive 2 dispatched ZPL payloads"
    );

    // Confirm printed_quantity incremented to 2 on active work order.
    let state_resp = send_http(
        addr,
        "GET",
        "/api/v1/stations/station-line-1/state",
        &[("Cookie", &cookie_header)],
        None,
    )
    .await;
    assert_eq!(state_resp.status, 200);
    assert_eq!(
        state_resp.json()["active_work_order"]["printed_quantity"],
        2
    );
    assert_eq!(
        state_resp.json()["visible_fields"],
        serde_json::json!(["product_name", "lot", "of_number"])
    );

    // Confirm print_ledger integrity via /api/v1/ledger/verify.
    let verify_resp = send_http(
        addr,
        "GET",
        "/api/v1/ledger/verify",
        &[("Authorization", &admin_auth)],
        None,
    )
    .await;
    assert_eq!(verify_resp.status, 200);
    assert_eq!(verify_resp.json()["valid"], true);
    assert!(
        verify_resp.json()["total_entries"].as_u64().unwrap_or(0) >= 1,
        "print_ledger must contain sealed print entry"
    );

    // Confirm at least one `station_state` SSE event was broadcast.
    let mut saw_station_state = false;
    for _ in 0..16 {
        match tokio::time::timeout(Duration::from_millis(50), events_sub.recv()).await {
            Ok(Ok(EdgeEvent::StationState(snapshot))) => {
                if snapshot.station_id == "station-line-1" {
                    saw_station_state = true;
                    break;
                }
            }
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
    assert!(
        saw_station_state,
        "expected EdgeEvent::StationState broadcast on station mutations"
    );

    handle.shutdown().await;
    printer.shutdown().await;
}

#[tokio::test]
async fn station_profile_tare_zero_opt_in_is_strictly_authoritative() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[43_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");

    let admin_key = store
        .create_api_key(
            "admin-tare-test",
            ApiKeyScope::Admin,
            None,
            "test-bootstrap",
        )
        .expect("admin key");
    let admin_auth = format!("Bearer {}", admin_key.api_key);

    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-tare".to_owned()),
            name: "Tare Pool".to_owned(),
            site_id: "site-local".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 2,
        })
        .expect("create pool");
    store
        .create_template(CreateTemplateInput {
            id: Some("tpl-tare".to_owned()),
            tenant_id: "local".to_owned(),
            slug: "tare-label".to_owned(),
            name: "Tare Label".to_owned(),
            description: "Tare gate test".to_owned(),
        })
        .expect("create template");

    // Underlying scale has allow_remote_tare_zero = true.
    store
        .create_scale(&CreateScaleInput {
            id: Some("scale-opt-in".to_owned()),
            name: "Scale Opt-In".to_owned(),
            protocol: ScaleProtocol::MettlerToledoSics,
            transport_type: ScaleTransportType::Tcp,
            host: Some("127.0.0.1".to_owned()),
            port: Some(49999),
            device_path: None,
            baud_rate: None,
            data_bits: None,
            parity: None,
            stop_bits: None,
            poll_interval_ms: Some(200),
            allow_remote_tare_zero: Some(true),
            enabled: Some(true),
        })
        .expect("create scale");

    // Station profile explicitly has allow_remote_tare_zero = false.
    store
        .create_station_profile(UpsertStationProfileInput {
            id: Some("station-no-tare".to_owned()),
            name: "Station No Tare".to_owned(),
            template_id: "tpl-tare".to_owned(),
            pool_id: "pool-tare".to_owned(),
            scale_id: Some("scale-opt-in".to_owned()),
            auto_print_config: serde_json::json!({}),
            match_verify_config: serde_json::json!({}),
            allow_remote_tare_zero: false,
            reprint_reasons: vec!["DAMAGED_LABEL".to_owned()],
            max_reprints_per_job: None,
            visible_fields: vec![],
        })
        .expect("create station profile");

    let server = EdgeServer::new(store, clock, EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    // Station endpoint MUST reject Tare/Zero with 403 Forbidden even though edge_scales allows it.
    for cmd in ["tare", "zero"] {
        let resp = send_http(
            addr,
            "POST",
            &format!("/api/v1/stations/station-no-tare/scale/{cmd}"),
            &[("Authorization", &admin_auth)],
            Some("{}"),
        )
        .await;
        assert_eq!(
            resp.status,
            403,
            "station profile allow_remote_tare_zero=false must strictly reject {cmd}: {}",
            resp.body_str()
        );
    }

    handle.shutdown().await;
}
