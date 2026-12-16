//! Integration tests for Match & Verify barcode cross-check (Issue #72).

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
    ApiKeyScope, CreatePrinterEndpointInput, CreatePrinterPoolInput, CreateStationOperatorInput,
    CreateTemplateCommitInput, CreateTemplateInput, EdgeEvent, EdgeServer, EdgeServerConfig,
    EdgeStore, EdgeStoreConfig, MATCH_VERIFY_FAILED_EVENT_TYPE, MATCH_VERIFY_UNLOCKED_EVENT_TYPE,
    MatchVerifyClearedEvent, MatchVerifyConfig, MatchVerifyLockInfo, MatchVerifyLockedEvent,
    MatchVerifyPhase, MatchVerifyScanRequest, MatchVerifyScanResponse, MatchVerifyStatus,
    MatchVerifyUnlockRequest, MatchVerifyUnlockResponse, StationOperatorRole,
    StationWorkOrderStatus, SystemClock, UpsertStationProductInput, UpsertStationProfileInput,
    UpsertStationWorkOrderInput, evaluate_match_verify_scan,
};
use zetik_spool::{PoolRole, VirtualPrinter, VirtualPrinterConfig};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn match_verify_public_types_are_send_sync_and_redact_credentials() {
    assert_send_sync::<MatchVerifyConfig>();
    assert_send_sync::<MatchVerifyPhase>();
    assert_send_sync::<MatchVerifyLockInfo>();
    assert_send_sync::<MatchVerifyStatus>();
    assert_send_sync::<MatchVerifyScanRequest>();
    assert_send_sync::<MatchVerifyScanResponse>();
    assert_send_sync::<MatchVerifyUnlockRequest>();
    assert_send_sync::<MatchVerifyUnlockResponse>();
    assert_send_sync::<MatchVerifyLockedEvent>();
    assert_send_sync::<MatchVerifyClearedEvent>();

    let req = MatchVerifyUnlockRequest {
        badge: Some("SUP-BADGE-SECRET-777".to_owned()),
        pin: Some("9182".to_owned()),
        operator_id: Some("op-sup-1".to_owned()),
        note: Some("Quarantined wrong tote".to_owned()),
    };
    let debug_str = format!("{req:?}");
    assert!(
        !debug_str.contains("SUP-BADGE-SECRET-777"),
        "supervisor badge must be redacted in Debug output: {debug_str}"
    );
    assert!(
        !debug_str.contains("9182"),
        "supervisor PIN must be redacted in Debug output: {debug_str}"
    );
    assert!(debug_str.contains("REDACTED"));
}

#[test]
fn match_verify_evaluates_gs1_gtin_lot_and_plain_barcodes() {
    let config_relaxed = MatchVerifyConfig {
        pre_print_enabled: true,
        post_print_enabled: false,
        require_lot_match: false,
    };
    let config_strict_lot = MatchVerifyConfig {
        pre_print_enabled: true,
        post_print_enabled: false,
        require_lot_match: true,
    };

    // Parenthesized GS1-128 with GTIN-14 and Lot matches
    let ok_gs1 = evaluate_match_verify_scan(
        "(01)03760123456789(10)LOT-26-441A",
        "03760123456789",
        "LOT-26-441A",
        None,
        &config_strict_lot,
    );
    assert!(ok_gs1.is_ok(), "expected GS1 match, got {ok_gs1:?}");

    // Unparenthesized GS1-128 with symbology prefix ]C1 and FNC1 group separator matches
    let ok_raw_gs1 = evaluate_match_verify_scan(
        "]C1010376012345678910LOT-26-441A\x1d17261231",
        "03760123456789",
        "LOT-26-441A",
        None,
        &config_strict_lot,
    );
    assert!(
        ok_raw_gs1.is_ok(),
        "expected raw GS1 match, got {ok_raw_gs1:?}"
    );

    // EAN-13 matches GTIN-14 with leading zero when lot is not required
    let ok_ean13 = evaluate_match_verify_scan(
        "3760123456789",
        "03760123456789",
        "LOT-26-441A",
        None,
        &config_relaxed,
    );
    assert!(ok_ean13.is_ok(), "expected EAN-13 match, got {ok_ean13:?}");

    // Missing lot fails when require_lot_match is true
    let missing_lot = evaluate_match_verify_scan(
        "03760123456789",
        "03760123456789",
        "LOT-26-441A",
        None,
        &config_strict_lot,
    );
    assert!(missing_lot.is_err(), "missing lot must fail in strict mode");

    // Wrong lot fails even when require_lot_match is false (explicit lot mismatch)
    let wrong_lot = evaluate_match_verify_scan(
        "(01)03760123456789(10)LOT-WRONG-999",
        "03760123456789",
        "LOT-26-441A",
        None,
        &config_relaxed,
    );
    assert!(wrong_lot.is_err(), "conflicting lot must always fail");

    // Wrong GTIN fails
    let wrong_gtin = evaluate_match_verify_scan(
        "(01)03769999999999(10)LOT-26-441A",
        "03760123456789",
        "LOT-26-441A",
        None,
        &config_relaxed,
    );
    assert!(wrong_gtin.is_err(), "wrong GTIN must fail");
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

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "End-to-end integration test covers Pre-Print, Post-Print, mismatch lock, RBAC unlock, SSE, and ledger verification"
)]
async fn match_verify_end_to_end_pre_print_post_print_lock_supervisor_unlock_and_ledger() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[42_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");

    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("MV-PRN")
            .with_tcp_bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .with_snmp_bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)),
    )
    .await
    .expect("spawn virtual printer");
    let printer_addr = printer.tcp_addr();

    store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-mv-1".to_owned()),
            name: "Match Verify Pool".to_owned(),
            site_id: "site-local".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 4,
        })
        .expect("create pool");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("prn-mv-1".to_owned()),
            pool_id: "pool-mv-1".to_owned(),
            name: "Primary ZPL".to_owned(),
            host: printer_addr.ip().to_string(),
            port: printer_addr.port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create endpoint");

    store
        .create_template(CreateTemplateInput {
            id: Some("tpl-mv-1".to_owned()),
            tenant_id: "local".to_owned(),
            slug: "carton-label".to_owned(),
            name: "Carton Label".to_owned(),
            description: "Carton label for Match & Verify".to_owned(),
        })
        .expect("create template");
    store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("commit-mv-1".to_owned()),
            template_id: "tpl-mv-1".to_owned(),
            parent_commit_id: None,
            ir_payload: minimal_label_ir_json(),
            author_id: "methods@plant.local".to_owned(),
            commit_message: "Initial commit".to_owned(),
            activate: true,
        })
        .expect("create commit");

    // Seed operators across all 3 roles
    store
        .create_station_operator(&CreateStationOperatorInput {
            id: Some("op-std".to_owned()),
            display_name: "Alice Standard".to_owned(),
            badge: "BADGE-OP-STD".to_owned(),
            pin: Some("1111".to_owned()),
            role: StationOperatorRole::Operator,
            active: true,
        })
        .expect("create standard operator");
    store
        .create_station_operator(&CreateStationOperatorInput {
            id: Some("op-rep".to_owned()),
            display_name: "Bob Reprint".to_owned(),
            badge: "BADGE-OP-REP".to_owned(),
            pin: Some("2222".to_owned()),
            role: StationOperatorRole::OperatorReprint,
            active: true,
        })
        .expect("create reprint operator");
    store
        .create_station_operator(&CreateStationOperatorInput {
            id: Some("op-sup".to_owned()),
            display_name: "Claire Supervisor".to_owned(),
            badge: "BADGE-SUP-01".to_owned(),
            pin: Some("9999".to_owned()),
            role: StationOperatorRole::Supervisor,
            active: true,
        })
        .expect("create supervisor");

    // Seed product & work order
    let product = store
        .create_station_product(UpsertStationProductInput {
            id: Some("prod-mv-1".to_owned()),
            sku: "SALMON-250G".to_owned(),
            gtin: "03760123456789".to_owned(),
            name: "Atlantic Salmon Fillet 250g".to_owned(),
            min_target_mg: Some(240_000),
            max_target_mg: Some(265_000),
            photo_mime: None,
            photo_base64: None,
            metadata: serde_json::json!({}),
        })
        .expect("create product");

    let work_order = store
        .create_station_work_order(UpsertStationWorkOrderInput {
            id: Some("wo-mv-1".to_owned()),
            of_number: "OF-2026-MV01".to_owned(),
            product_id: product.id,
            locked_lot: "LOT-26-441A".to_owned(),
            target_quantity: 50,
            status: StationWorkOrderStatus::Active,
            metadata: serde_json::json!({}),
        })
        .expect("create work order");

    // Station with both Pre-Print and Post-Print Match & Verify enabled
    store
        .create_station_profile(UpsertStationProfileInput {
            id: Some("station-mv-1".to_owned()),
            name: "Line 1 Match & Verify".to_owned(),
            template_id: "tpl-mv-1".to_owned(),
            pool_id: "pool-mv-1".to_owned(),
            scale_id: None,
            auto_print_config: serde_json::json!({}),
            match_verify_config: serde_json::json!({
                "pre_print_enabled": true,
                "post_print_enabled": true,
                "require_lot_match": true
            }),
            allow_remote_tare_zero: false,
            reprint_reasons: vec!["DAMAGED_LABEL".to_owned()],
            max_reprints_per_job: Some(3),
            visible_fields: vec![],
        })
        .expect("create station profile");

    let supervise_key = store
        .create_api_key(
            "supervise-test",
            ApiKeyScope::Supervise,
            None,
            "test-bootstrap",
        )
        .expect("issue supervise key");

    let server = EdgeServer::new(store, clock, EdgeServerConfig::default()).expect("server");
    let mut events = server.subscribe_events();
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn server");
    let addr = handle.local_addr();

    // 1. Standard operator signs in and selects Work Order
    let login_resp = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/auth/login",
        &[],
        Some(r#"{"badge":"BADGE-OP-STD"}"#),
    )
    .await;
    assert_eq!(login_resp.status, 200);
    let session_cookie = login_resp
        .extract_cookie("zetik_station_session")
        .expect("station session cookie");
    let cookie_header = format!("zetik_station_session={session_cookie}");

    let select_resp = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/select-work-order",
        &[("Cookie", &cookie_header)],
        Some(&format!(
            r#"{{"work_order_id":"{}"}}"#,
            work_order.work_order.id
        )),
    )
    .await;
    assert_eq!(select_resp.status, 200);

    // 2. Printing BEFORE Pre-Print scan must be blocked (409 Conflict)
    let blocked_print = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/print",
        &[("Cookie", &cookie_header)],
        Some(r#"{"quantity":1}"#),
    )
    .await;
    assert_eq!(
        blocked_print.status,
        409,
        "print must be blocked until Pre-Print scan passes: {}",
        blocked_print.body_str()
    );

    // 3. Valid Pre-Print scan arms printing
    let pre_ok = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/match-verify/scan",
        &[("Cookie", &cookie_header)],
        Some(r#"{"payload":"(01)03760123456789(10)LOT-26-441A"}"#),
    )
    .await;
    assert_eq!(
        pre_ok.status,
        200,
        "pre-print scan failed: {}",
        pre_ok.body_str()
    );
    let pre_ok_json = pre_ok.json();
    assert_eq!(pre_ok_json["matched"], true);
    assert_eq!(pre_ok_json["phase"], "PRE_PRINT");
    assert_eq!(
        pre_ok_json["station_state"]["match_verify"]["pre_print_verified"],
        true
    );

    // 4. Printing now succeeds (201 Created) and arms Post-Print verification
    let print_ok = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/print",
        &[("Cookie", &cookie_header)],
        Some(r#"{"quantity":1}"#),
    )
    .await;
    assert_eq!(
        print_ok.status,
        201,
        "print after Pre-Print failed: {}",
        print_ok.body_str()
    );

    // 5. Attempting a second print before Post-Print scan is blocked (409 Conflict)
    let blocked_post = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/print",
        &[("Cookie", &cookie_header)],
        Some(r#"{"quantity":1}"#),
    )
    .await;
    assert_eq!(
        blocked_post.status, 409,
        "next print must be blocked until Post-Print scan passes"
    );

    // 6. Valid Post-Print carton scan clears post_print_pending
    let post_ok = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/match-verify/scan",
        &[("Cookie", &cookie_header)],
        Some(r#"{"payload":"(01)03760123456789(10)LOT-26-441A"}"#),
    )
    .await;
    assert_eq!(post_ok.status, 200);
    let post_ok_json = post_ok.json();
    assert_eq!(post_ok_json["matched"], true);
    assert_eq!(post_ok_json["phase"], "POST_PRINT");
    assert_eq!(
        post_ok_json["station_state"]["match_verify"]["post_print_pending"],
        false
    );

    // 7. Mismatch scan locks station, broadcasts match_verify_locked SSE, seals MATCH_VERIFY_FAILED
    let mismatch = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/match-verify/scan",
        &[("Cookie", &cookie_header)],
        Some(r#"{"payload":"(01)03769999999999(10)LOT-WRONG"}"#),
    )
    .await;
    assert_eq!(mismatch.status, 200);
    let mismatch_json = mismatch.json();
    assert_eq!(mismatch_json["matched"], false);
    assert_eq!(mismatch_json["locked"], true);
    assert_eq!(mismatch_json["station_state"]["match_verify_locked"], true);
    assert!(mismatch_json["ledger_ref"].as_str().is_some());

    // Verify match_verify_locked SSE event was emitted
    let mut saw_locked_event = false;
    for _ in 0..16 {
        match tokio::time::timeout(Duration::from_millis(100), events.recv()).await {
            Ok(Ok(EdgeEvent::MatchVerifyLocked(ev))) if ev.station_id == "station-mv-1" => {
                assert_eq!(ev.scanned, "(01)03769999999999(10)LOT-WRONG");
                assert_eq!(ev.operator_id.as_deref(), Some("op-std"));
                saw_locked_event = true;
                break;
            }
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
    assert!(saw_locked_event, "expected MatchVerifyLocked SSE event");

    // 8. Print while locked is rejected (409 Conflict)
    let locked_print = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/print",
        &[("Cookie", &cookie_header)],
        Some(r#"{"quantity":1}"#),
    )
    .await;
    assert_eq!(locked_print.status, 409);

    // 9. Standard OPERATOR and OPERATOR_REPRINT cannot unlock (403 Forbidden)
    let op_unlock = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/match-verify/unlock",
        &[("Cookie", &cookie_header)],
        Some(r#"{"badge":"BADGE-OP-STD"}"#),
    )
    .await;
    assert_eq!(op_unlock.status, 403, "OPERATOR must not unlock station");

    let rep_unlock = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/match-verify/unlock",
        &[("Cookie", &cookie_header)],
        Some(r#"{"pin":"2222"}"#),
    )
    .await;
    assert_eq!(
        rep_unlock.status, 403,
        "OPERATOR_REPRINT must not unlock station"
    );

    let bad_unlock = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/match-verify/unlock",
        &[("Cookie", &cookie_header)],
        Some(r#"{"badge":"UNKNOWN-BADGE"}"#),
    )
    .await;
    assert_eq!(bad_unlock.status, 401, "unknown badge must return 401");

    // 10. SUPERVISOR unlocks station, emits match_verify_cleared SSE, seals MATCH_VERIFY_UNLOCKED
    let sup_unlock = send_http(
        addr,
        "POST",
        "/api/v1/stations/station-mv-1/match-verify/unlock",
        &[("Cookie", &cookie_header)],
        Some(r#"{"badge":"BADGE-SUP-01","note":"Wrong raw tote removed"}"#),
    )
    .await;
    assert_eq!(
        sup_unlock.status,
        200,
        "supervisor unlock failed: {}",
        sup_unlock.body_str()
    );
    let sup_json = sup_unlock.json();
    assert_eq!(sup_json["unlocked"], true);
    assert_eq!(sup_json["supervisor"]["id"], "op-sup");
    assert_eq!(sup_json["station_state"]["match_verify_locked"], false);
    assert!(sup_json["ledger_ref"].as_str().is_some());

    let mut saw_cleared_event = false;
    for _ in 0..16 {
        match tokio::time::timeout(Duration::from_millis(100), events.recv()).await {
            Ok(Ok(EdgeEvent::MatchVerifyCleared(ev))) if ev.station_id == "station-mv-1" => {
                assert_eq!(ev.supervisor_id, "op-sup");
                saw_cleared_event = true;
                break;
            }
            Ok(Ok(_)) => {}
            _ => break,
        }
    }
    assert!(saw_cleared_event, "expected MatchVerifyCleared SSE event");

    // 11. Verify print_ledger contains MATCH_VERIFY_FAILED and MATCH_VERIFY_UNLOCKED with intact SHA-512 chain
    let auth_header = format!("Bearer {}", supervise_key.api_key);
    let verify_resp = send_http(
        addr,
        "GET",
        "/api/v1/ledger/verify",
        &[("Authorization", &auth_header)],
        None,
    )
    .await;
    assert_eq!(verify_resp.status, 200);
    let verify_json = verify_resp.json();
    assert_eq!(verify_json["valid"], true);

    let entries_resp = send_http(
        addr,
        "GET",
        "/api/v1/ledger/entries?from_seq=1&limit=100",
        &[("Authorization", &auth_header)],
        None,
    )
    .await;
    assert_eq!(entries_resp.status, 200);
    let entries = entries_resp.json();
    let arr = entries.as_array().expect("ledger entries array");
    assert!(
        arr.iter()
            .any(|e| e["event_type"] == MATCH_VERIFY_FAILED_EVENT_TYPE),
        "expected {MATCH_VERIFY_FAILED_EVENT_TYPE} in print_ledger: {arr:?}"
    );
    assert!(
        arr.iter()
            .any(|e| e["event_type"] == MATCH_VERIFY_UNLOCKED_EVENT_TYPE),
        "expected {MATCH_VERIFY_UNLOCKED_EVENT_TYPE} in print_ledger: {arr:?}"
    );

    handle.shutdown().await;
    printer.shutdown().await;
}
