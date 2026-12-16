//! Integration tests for Controlled Reprint workflow (Issue #71).

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "Integration tests panic via expect on test setup and assertions"
)]

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, ControlledReprintRequest, ControlledReprintResponse, CreatePrinterEndpointInput,
    CreatePrinterPoolInput, CreateStationOperatorInput, CreateTemplateCommitInput,
    CreateTemplateInput, EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig,
    LABEL_REPRINTED_EVENT_TYPE, StationOperatorRole, StationPrintJobRecord, StationPrintJobSummary,
    StationWorkOrderStatus, SystemClock, UpsertStationProductInput, UpsertStationProfileInput,
    UpsertStationWorkOrderInput, check_pg17_ddl_parity, expected_schema_tables,
};
use zetik_spool::{PoolRole, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn controlled_reprint_public_types_are_send_sync_and_redact_credentials() {
    assert_send_sync::<ControlledReprintRequest>();
    assert_send_sync::<ControlledReprintResponse>();
    assert_send_sync::<StationPrintJobRecord>();
    assert_send_sync::<StationPrintJobSummary>();

    let req = ControlledReprintRequest {
        original_job_id: "job_orig_001".to_owned(),
        reason: "DAMAGED_LABEL".to_owned(),
        note: None,
        supervisor_badge: Some("SUP-SECRET-BADGE-8842".to_owned()),
        supervisor_pin: Some("9173".to_owned()),
        supervisor_operator_id: Some("op-sup".to_owned()),
        idempotency_key: None,
    };
    let debug_output = format!("{req:?}");
    assert!(
        !debug_output.contains("SUP-SECRET-BADGE-8842"),
        "supervisor_badge must be redacted in Debug output: {debug_output}"
    );
    assert!(
        !debug_output.contains("9173"),
        "supervisor_pin must be redacted in Debug output: {debug_output}"
    );
    assert!(
        debug_output.contains("[REDACTED]"),
        "redacted marker should appear in Debug output: {debug_output}"
    );
}

#[test]
fn migrations_include_station_print_jobs_with_pg17_ddl_parity() {
    check_pg17_ddl_parity().expect("PG17 DDL parity must hold after reprint migration");
    assert!(
        expected_schema_tables().contains(&"station_print_jobs"),
        "expected_schema_tables() missing `station_print_jobs`"
    );

    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[9_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock,
    )
    .expect("store");
    let actual_tables = store.list_tables().expect("list tables");
    assert!(
        actual_tables.iter().any(|t| t == "station_print_jobs"),
        "SQLite database missing migrated table `station_print_jobs`"
    );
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
        let _ = write!(req, "{k}: {v}\r\n");
    }
    req.push_str("\r\n");
    req.push_str(body_bytes);

    stream
        .write_all(req.as_bytes())
        .await
        .expect("write http request");
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .expect("read http response");

    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("http header terminator");
    let header_str = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = header_str
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .expect("http status code");
    let body = raw[split + 4..].to_vec();

    HttpResponse {
        status,
        headers: header_str,
        body,
    }
}

fn sample_label_ir(version_tag: &str) -> Vec<u8> {
    let doc = serde_json::json!({
        "schema_version": "1.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc71",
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
            "sscc": { "type": "string", "max_length": 32 }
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
                "text_expr": format!("'{version_tag} ' + product_name"),
                "font_family": "sans",
                "font_size_um": 3_000,
                "align": "left"
            },
            {
                "type": "rich_text",
                "layer_id": "lot_and_sscc",
                "x_um": 4_000,
                "y_um": 20_000,
                "width_um": 92_000,
                "height_um": 12_000,
                "rotation": 0,
                "text_expr": "'LOT ' + lot + ' SSCC ' + sscc",
                "font_family": "mono",
                "font_size_um": 2_800,
                "align": "left"
            }
        ]
    });
    serde_json::to_vec(&doc).expect("serialize sample IR")
}

struct ReprintTestHarness {
    _dir: tempfile::TempDir,
    addr: SocketAddr,
    admin_key: String,
    supervise_key: String,
    printer: VirtualPrinterHandle,
    store: EdgeStore,
    template_id: String,
    commit_v1_id: String,
    station_id: String,
}

#[expect(
    clippy::too_many_lines,
    reason = "Test harness seeds realistic edge store, virtual printer, operators, and station profile"
)]
async fn setup_reprint_harness(max_reprints_per_job: Option<i64>) -> ReprintTestHarness {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[42_u8; 64]).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("open store");

    let admin_key = store
        .create_api_key(
            "admin-reprint-test",
            ApiKeyScope::Admin,
            None,
            "test-bootstrap",
        )
        .expect("admin key")
        .api_key;
    let supervise_key = store
        .create_api_key(
            "supervise-reprint-test",
            ApiKeyScope::Supervise,
            None,
            "test-bootstrap",
        )
        .expect("supervise key")
        .api_key;

    let ephemeral = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("REPRINT-PRN")
            .with_tcp_bind(ephemeral)
            .with_snmp_bind(ephemeral),
    )
    .await
    .expect("spawn virtual printer");
    let pool = store
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-reprint-1".to_owned()),
            name: "Reprint Line Pool".to_owned(),
            site_id: "site-local".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 4,
        })
        .expect("create pool");
    store
        .create_printer_endpoint(CreatePrinterEndpointInput {
            id: Some("printer-reprint-1".to_owned()),
            pool_id: pool.id.clone(),
            name: "Zebra-Reprint-1".to_owned(),
            host: printer.tcp_addr().ip().to_string(),
            port: printer.tcp_addr().port(),
            protocol: "ZPL".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create endpoint");

    let template = store
        .create_template(CreateTemplateInput {
            id: Some("tpl-reprint".to_owned()),
            tenant_id: "plant-1".to_owned(),
            slug: "reprint-label".to_owned(),
            name: "Reprint Label".to_owned(),
            description: "Controlled reprint test".to_owned(),
        })
        .expect("create template");
    let commit_v1 = store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("commit-reprint-v1".to_owned()),
            template_id: template.id.clone(),
            parent_commit_id: None,
            ir_payload: sample_label_ir("V1"),
            author_id: "admin:test".to_owned(),
            commit_message: "Initial v1".to_owned(),
            activate: true,
        })
        .expect("create commit v1");

    // Seed three operators covering all roles: OPERATOR, OPERATOR_REPRINT, SUPERVISOR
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
            id: Some("op-reprint".to_owned()),
            display_name: "Bob Reprint".to_owned(),
            badge: "BADGE-OP-REPRINT".to_owned(),
            pin: Some("2222".to_owned()),
            role: StationOperatorRole::OperatorReprint,
            active: true,
        })
        .expect("create reprint operator");
    store
        .create_station_operator(&CreateStationOperatorInput {
            id: Some("op-sup".to_owned()),
            display_name: "Claire Supervisor".to_owned(),
            badge: "BADGE-SUPERVISOR".to_owned(),
            pin: Some("9999".to_owned()),
            role: StationOperatorRole::Supervisor,
            active: true,
        })
        .expect("create supervisor");

    let product = store
        .create_station_product(UpsertStationProductInput {
            id: Some("prod-cod-500".to_owned()),
            sku: "COD-500G".to_owned(),
            gtin: "03760123450001".to_owned(),
            name: "Fresh Cod Fillet 500g".to_owned(),
            min_target_mg: Some(490_000),
            max_target_mg: Some(520_000),
            photo_mime: None,
            photo_base64: None,
            metadata: serde_json::json!({}),
        })
        .expect("create product");

    store
        .create_station_work_order(UpsertStationWorkOrderInput {
            id: Some("wo-reprint-1".to_owned()),
            of_number: "OF-2026-8801".to_owned(),
            product_id: product.id,
            locked_lot: "LOT-26-901C".to_owned(),
            target_quantity: 100,
            status: StationWorkOrderStatus::Active,
            metadata: serde_json::json!({}),
        })
        .expect("create work order");

    let station = store
        .create_station_profile(UpsertStationProfileInput {
            id: Some("station-reprint-1".to_owned()),
            name: "Line 1 Controlled Reprint".to_owned(),
            template_id: template.id.clone(),
            pool_id: pool.id,
            scale_id: None,
            auto_print_config: serde_json::json!({}),
            match_verify_config: serde_json::json!({}),
            allow_remote_tare_zero: false,
            reprint_reasons: vec![
                "DAMAGED_LABEL".to_owned(),
                "ROLL_CHANGE".to_owned(),
                "PRINT_DEFECT".to_owned(),
                "PEEL_ERROR".to_owned(),
                "OTHER".to_owned(),
            ],
            max_reprints_per_job,
            visible_fields: vec!["lot".to_owned(), "sscc".to_owned()],
        })
        .expect("create station profile");

    let server = EdgeServer::new(store.clone(), clock, EdgeServerConfig::default())
        .expect("create edge server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn edge server");
    let addr = handle.local_addr();
    // Keep server running for the duration of the test
    std::mem::forget(handle);

    ReprintTestHarness {
        _dir: dir,
        addr,
        admin_key,
        supervise_key,
        printer,
        store,
        template_id: template.id,
        commit_v1_id: commit_v1.id,
        station_id: station.id,
    }
}

async fn login_operator(addr: SocketAddr, station_id: &str, badge: &str) -> String {
    let resp = send_http(
        addr,
        "POST",
        &format!("/api/v1/stations/{station_id}/auth/login"),
        &[],
        Some(&serde_json::json!({ "badge": badge }).to_string()),
    )
    .await;
    assert_eq!(resp.status, 200, "login failed: {}", resp.body_str());
    let token = resp
        .extract_cookie("zetik_station_session")
        .expect("station session cookie");
    format!("zetik_station_session={token}")
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "End-to-end integration test exercises all RBAC, override, cap, and ledger verification paths"
)]
async fn controlled_reprint_enforces_rbac_supervisor_override_exact_payload_cap_and_ledger() {
    let h = setup_reprint_harness(Some(2)).await;
    let op_cookie = login_operator(h.addr, &h.station_id, "BADGE-OP-STD").await;

    // Select active Work Order
    let sel = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/select-work-order", h.station_id),
        &[("Cookie", &op_cookie)],
        Some(r#"{"of_number":"OF-2026-8801"}"#),
    )
    .await;
    assert_eq!(sel.status, 200, "select work order: {}", sel.body_str());

    // Print an original label with an explicit SSCC under template commit v1
    let sscc = "337601234500000124";
    let print_resp = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/print", h.station_id),
        &[("Cookie", &op_cookie)],
        Some(
            &serde_json::json!({
                "quantity": 1,
                "variables": { "sscc": sscc }
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(
        print_resp.status,
        201,
        "initial print failed: {}",
        print_resp.body_str()
    );
    let orig_job_id = print_resp.json()["job_id"]
        .as_str()
        .expect("job_id")
        .to_owned();

    let initial_frames = h.printer.printed_labels().await;
    assert_eq!(initial_frames.len(), 1, "expected 1 initial label printed");
    let original_payload = initial_frames[0].clone();

    // Advance the template to v2 AFTER the original print to prove reprint uses exact original commit_v1!
    let _commit_v2 = h
        .store
        .create_template_commit(CreateTemplateCommitInput {
            id: Some("commit-reprint-v2".to_owned()),
            template_id: h.template_id.clone(),
            parent_commit_id: Some(h.commit_v1_id.clone()),
            ir_payload: sample_label_ir("V2-NEW"),
            author_id: "admin:test".to_owned(),
            commit_message: "Updated v2".to_owned(),
            activate: true,
        })
        .expect("create commit v2");

    // Recent jobs listing exposes the original job and its SSCC
    let jobs_resp = send_http(
        h.addr,
        "GET",
        &format!("/api/v1/stations/{}/jobs", h.station_id),
        &[("Cookie", &op_cookie)],
        None,
    )
    .await;
    assert_eq!(jobs_resp.status, 200, "list jobs: {}", jobs_resp.body_str());
    let jobs_json = jobs_resp.json();
    let jobs_arr = jobs_json.as_array().expect("jobs array");
    assert_eq!(jobs_arr.len(), 1);
    assert_eq!(jobs_arr[0]["job_id"], orig_job_id);
    assert_eq!(jobs_arr[0]["sscc"], sscc);
    assert_eq!(jobs_arr[0]["reprint_count"], 0);
    assert_eq!(jobs_arr[0]["max_reprints_per_job"], 2);

    // 1. Standard OPERATOR without supervisor override -> 403 Forbidden
    let denied = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/reprint", h.station_id),
        &[("Cookie", &op_cookie)],
        Some(
            &serde_json::json!({
                "original_job_id": orig_job_id,
                "reason": "DAMAGED_LABEL"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(
        denied.status,
        403,
        "standard OPERATOR without override must be forbidden: {}",
        denied.body_str()
    );
    assert_eq!(h.printer.printed_labels().await.len(), 1);

    // 2. Standard OPERATOR with wrong supervisor PIN -> 401 Unauthorized
    let bad_pin = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/reprint", h.station_id),
        &[("Cookie", &op_cookie)],
        Some(
            &serde_json::json!({
                "original_job_id": orig_job_id,
                "reason": "DAMAGED_LABEL",
                "supervisor_pin": "0000"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(bad_pin.status, 401, "wrong PIN must be 401");

    // 3. Standard OPERATOR with non-SUPERVISOR badge (OPERATOR_REPRINT) -> 403 Forbidden
    let non_sup = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/reprint", h.station_id),
        &[("Cookie", &op_cookie)],
        Some(
            &serde_json::json!({
                "original_job_id": orig_job_id,
                "reason": "DAMAGED_LABEL",
                "supervisor_badge": "BADGE-OP-REPRINT"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(non_sup.status, 403, "override must require SUPERVISOR role");

    // 4. Invalid reason code not in station catalog -> 400 Bad Request
    let bad_reason = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/reprint", h.station_id),
        &[("Cookie", &op_cookie)],
        Some(
            &serde_json::json!({
                "original_job_id": orig_job_id,
                "reason": "BOGUS_REASON",
                "supervisor_badge": "BADGE-SUPERVISOR"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(bad_reason.status, 400, "invalid reason must be 400");

    // 5. OTHER reason without note -> 400 Bad Request
    let missing_note = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/reprint", h.station_id),
        &[("Cookie", &op_cookie)],
        Some(
            &serde_json::json!({
                "original_job_id": orig_job_id,
                "reason": "OTHER",
                "note": "   ",
                "supervisor_badge": "BADGE-SUPERVISOR"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(missing_note.status, 400, "OTHER without note must be 400");

    // 6. Standard OPERATOR with valid inline SUPERVISOR badge override -> 201 Created
    let reprint_1 = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/reprint", h.station_id),
        &[("Cookie", &op_cookie)],
        Some(
            &serde_json::json!({
                "original_job_id": orig_job_id,
                "reason": "DAMAGED_LABEL",
                "supervisor_badge": "BADGE-SUPERVISOR"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(
        reprint_1.status,
        201,
        "supervisor badge override failed: {}",
        reprint_1.body_str()
    );
    let r1_json = reprint_1.json();
    let reprint_1_job_id = r1_json["job_id"]
        .as_str()
        .expect("reprint job id")
        .to_owned();
    assert_eq!(r1_json["original_job_id"], orig_job_id);
    assert_eq!(r1_json["reprint_count"], 1);
    assert_eq!(r1_json["reprint_reason"], "DAMAGED_LABEL");
    assert_eq!(r1_json["reprint_operator"], "op-std");
    assert_eq!(r1_json["approver_operator"], "op-sup");

    // Verify printer received byte-for-byte identical thermal payload (v1 commit + exact SSCC)
    let frames_after_r1 = h.printer.printed_labels().await;
    assert_eq!(frames_after_r1.len(), 2);
    assert_eq!(
        frames_after_r1[1], original_payload,
        "controlled reprint MUST re-dispatch identical template commit and variables/SSCC"
    );

    // Verify signed-in OPERATOR session was NOT logged out or replaced by supervisor
    let state_after = send_http(
        h.addr,
        "GET",
        &format!("/api/v1/stations/{}/state", h.station_id),
        &[("Cookie", &op_cookie)],
        None,
    )
    .await;
    assert_eq!(state_after.status, 200);
    assert_eq!(state_after.json()["active_operator"]["id"], "op-std");

    // 7. Second reprint via SUPERVISOR PIN override + OTHER reason with note -> 201 Created
    let reprint_2 = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/reprint", h.station_id),
        &[("Cookie", &op_cookie)],
        Some(
            &serde_json::json!({
                "original_job_id": orig_job_id,
                "reason": "OTHER",
                "note": "Ribbon wrinkle across barcode",
                "supervisor_pin": "9999"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(
        reprint_2.status,
        201,
        "supervisor PIN override with OTHER note failed: {}",
        reprint_2.body_str()
    );
    let r2_json = reprint_2.json();
    assert_eq!(r2_json["reprint_count"], 2);
    assert_eq!(r2_json["reprint_note"], "Ribbon wrinkle across barcode");
    assert_eq!(r2_json["approver_operator"], "op-sup");

    // 8. Third reprint exceeds max_reprints_per_job (2) -> 409 Conflict
    let cap_exceeded = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/reprint", h.station_id),
        &[("Cookie", &op_cookie)],
        Some(
            &serde_json::json!({
                "original_job_id": orig_job_id,
                "reason": "ROLL_CHANGE",
                "supervisor_badge": "BADGE-SUPERVISOR"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(
        cap_exceeded.status,
        409,
        "3rd reprint must be rejected with 409 Conflict: {}",
        cap_exceeded.body_str()
    );

    // 9. Attempting to bypass cap by reprinting the reprint job ID itself -> 404 Not Found
    let bypass_attempt = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/reprint", h.station_id),
        &[("Cookie", &op_cookie)],
        Some(
            &serde_json::json!({
                "original_job_id": reprint_1_job_id,
                "reason": "ROLL_CHANGE",
                "supervisor_badge": "BADGE-SUPERVISOR"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(
        bypass_attempt.status, 404,
        "reprinting a reprint job ID must not bypass max_reprints_per_job"
    );

    // 10. Verify LABEL_REPRINTED entries in print_ledger and intact SHA-512 chain
    let auth_sup = format!("Bearer {}", h.supervise_key);
    let ledger_resp = send_http(
        h.addr,
        "GET",
        "/api/v1/ledger/entries?from_seq=1&limit=50",
        &[("Authorization", &auth_sup)],
        None,
    )
    .await;
    assert_eq!(ledger_resp.status, 200);
    let entries = ledger_resp.json();
    let entries_arr = entries.as_array().expect("ledger entries array");
    let reprint_entries: Vec<&serde_json::Value> = entries_arr
        .iter()
        .filter(|e| e["event_type"] == LABEL_REPRINTED_EVENT_TYPE)
        .collect();
    assert_eq!(
        reprint_entries.len(),
        2,
        "expected 2 LABEL_REPRINTED ledger entries: {entries_arr:?}"
    );
    assert_eq!(reprint_entries[0]["original_job_id"], orig_job_id);
    assert_eq!(reprint_entries[0]["reprint_reason"], "DAMAGED_LABEL");
    assert_eq!(reprint_entries[0]["reprint_operator"], "op-std");
    assert_eq!(reprint_entries[0]["approver_operator"], "op-sup");
    assert_eq!(reprint_entries[1]["original_job_id"], orig_job_id);
    assert_eq!(reprint_entries[1]["reprint_reason"], "OTHER");
    assert_eq!(
        reprint_entries[1]["reprint_note"],
        "Ribbon wrinkle across barcode"
    );
    assert_eq!(reprint_entries[1]["reprint_operator"], "op-std");
    assert_eq!(reprint_entries[1]["approver_operator"], "op-sup");

    // Seal and verify SHA-512 + PQC ledger chain
    let auth_admin = format!("Bearer {}", h.admin_key);
    let seal_resp = send_http(
        h.addr,
        "POST",
        "/api/v1/ledger/seal",
        &[("Authorization", &auth_admin)],
        Some("{}"),
    )
    .await;
    assert_eq!(seal_resp.status, 200);

    let verify_resp = send_http(
        h.addr,
        "GET",
        "/api/v1/ledger/verify",
        &[("Authorization", &auth_sup)],
        None,
    )
    .await;
    assert_eq!(verify_resp.status, 200);
    assert_eq!(verify_resp.json()["valid"], true);
}

#[tokio::test]
async fn operator_reprint_and_supervisor_roles_authorize_directly_without_override() {
    let h = setup_reprint_harness(None).await;

    // Sign in as OPERATOR_REPRINT
    let reprint_cookie = login_operator(h.addr, &h.station_id, "BADGE-OP-REPRINT").await;
    let print_resp = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/print", h.station_id),
        &[("Cookie", &reprint_cookie)],
        Some(r#"{"quantity":1,"variables":{"sscc":"337601234500000209"}}"#),
    )
    .await;
    assert_eq!(print_resp.status, 201);
    let orig_job_id = print_resp.json()["job_id"]
        .as_str()
        .expect("job_id")
        .to_owned();

    // OPERATOR_REPRINT reprints directly without supervisor credentials
    let r1 = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/reprint", h.station_id),
        &[("Cookie", &reprint_cookie)],
        Some(
            &serde_json::json!({
                "original_job_id": orig_job_id,
                "reason": "PEEL_ERROR"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(
        r1.status,
        201,
        "OPERATOR_REPRINT must authorize directly: {}",
        r1.body_str()
    );
    let r1_json = r1.json();
    assert_eq!(r1_json["reprint_operator"], "op-reprint");
    assert!(r1_json.get("approver_operator").is_none());

    // Sign in as SUPERVISOR and reprint directly without override
    let sup_cookie = login_operator(h.addr, &h.station_id, "BADGE-SUPERVISOR").await;
    let r2 = send_http(
        h.addr,
        "POST",
        &format!("/api/v1/stations/{}/reprint", h.station_id),
        &[("Cookie", &sup_cookie)],
        Some(
            &serde_json::json!({
                "original_job_id": orig_job_id,
                "reason": "PRINT_DEFECT"
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(
        r2.status,
        201,
        "SUPERVISOR must authorize directly: {}",
        r2.body_str()
    );
    let r2_json = r2.json();
    assert_eq!(r2_json["reprint_operator"], "op-sup");
    assert!(r2_json.get("approver_operator").is_none());
}
