//! Integration tests for the `zetik-edge` connector API: scoped auth, pairing, schema, preview, and rendering.

// Rust guideline compliant 2026-12-08

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "Integration tests panic via expect and exercise multi-step end-to-end scenarios"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, DEFAULT_PAIRING_KEY_TTL_MS, EdgeServer, EdgeServerConfig, EdgeStore,
    EdgeStoreConfig, IssuedPairingKey, LedgerEntryView, ManualClock, PAIRING_KEY_PREFIX,
    PairExchangeResponse, PairingPayload, PreviewDiagnostic, PreviewResponse, PrintJobRecord,
    PrintJobResponse, SystemClock, TemplateCanvasSchema, TemplateSchemaResponse,
    TemplateVariableSchema, cbor_from_json, cbor_to_json, decode_deterministic_cbor,
    decode_pairing_key, encode_deterministic_cbor,
};
use zetik_spool::{VirtualPrinter, VirtualPrinterConfig};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn connector_api_types_are_send_and_sync() {
    assert_send_sync::<ApiKeyScope>();
    assert_send_sync::<EdgeServer>();
    assert_send_sync::<PairingPayload>();
    assert_send_sync::<IssuedPairingKey>();
    assert_send_sync::<PairExchangeResponse>();
    assert_send_sync::<TemplateCanvasSchema>();
    assert_send_sync::<TemplateVariableSchema>();
    assert_send_sync::<TemplateSchemaResponse>();
    assert_send_sync::<PreviewDiagnostic>();
    assert_send_sync::<PreviewResponse>();
}

struct HttpResponse {
    status: u16,
    body: String,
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
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, resp_body) = text
        .split_once("\r\n\r\n")
        .expect("HTTP header/body delimiter");
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("HTTP status code");
    HttpResponse {
        status,
        body: resp_body.to_owned(),
    }
}

fn open_test_store(path: std::path::PathBuf) -> (EdgeStore, Arc<SystemClock>) {
    let clock = Arc::new(SystemClock);
    let key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("key");
    let store = EdgeStore::open(&EdgeStoreConfig::new(path), key, clock.clone()).expect("store");
    (store, clock)
}

#[test]
fn cbor_roundtrips_label_document_json() {
    let original = serde_json::json!({
        "ir_version": "1.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
        "canvas": {
            "width_um": 100_000,
            "height_um": 150_000,
            "corner_radius_um": 2000,
            "gap_um": 3000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "variables": {
            "sku": { "type": "string", "max_length": 32 },
            "qty": { "type": "int", "min": -5, "max": 999 }
        },
        "layers": []
    });
    let cbor = cbor_from_json(&original).expect("to cbor");
    let bytes = encode_deterministic_cbor(&cbor);
    let decoded = decode_deterministic_cbor(&bytes).expect("decode cbor");
    assert_eq!(cbor_to_json(&decoded), original);
}

#[tokio::test]
async fn connector_scope_enforces_least_privilege_boundaries() {
    let dir = tempdir().expect("tempdir");
    let (store, clock) = open_test_store(dir.path().join("edge.db"));
    let _manual_clock_import_check = ManualClock::new(1_700_000_000_000);

    let connector_key = store
        .create_api_key("odoo-prod", ApiKeyScope::Connector, None, "admin:test")
        .expect("create connector key");
    let auth = format!("Bearer {}", connector_key.api_key);

    let server = EdgeServer::new(store, clock, EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    // Allowed read endpoints for connector scope
    assert_eq!(
        send_http(
            addr,
            "GET",
            "/api/v1/pools",
            &[("Authorization", &auth)],
            None
        )
        .await
        .status,
        200
    );
    assert_eq!(
        send_http(
            addr,
            "GET",
            "/api/v1/templates",
            &[("Authorization", &auth)],
            None
        )
        .await
        .status,
        200
    );

    // Rejected with 403 Forbidden: auth/*, assist/*, ledger/seal, pool/template write endpoints
    assert_eq!(
        send_http(
            addr,
            "GET",
            "/api/v1/auth/keys",
            &[("Authorization", &auth)],
            None
        )
        .await
        .status,
        403
    );
    assert_eq!(
        send_http(
            addr,
            "GET",
            "/api/v1/assist/status",
            &[("Authorization", &auth)],
            None
        )
        .await
        .status,
        403
    );
    assert_eq!(
        send_http(
            addr,
            "POST",
            "/api/v1/assist/start",
            &[("Authorization", &auth)],
            Some(r#"{"level":"level1"}"#)
        )
        .await
        .status,
        403
    );
    assert_eq!(
        send_http(
            addr,
            "POST",
            "/api/v1/ledger/seal",
            &[("Authorization", &auth)],
            None
        )
        .await
        .status,
        403
    );
    assert_eq!(
        send_http(
            addr,
            "POST",
            "/api/v1/pools",
            &[("Authorization", &auth)],
            Some(r#"{"name":"P1","site_id":"s1"}"#)
        )
        .await
        .status,
        403
    );
    assert_eq!(
        send_http(
            addr,
            "POST",
            "/api/v1/templates",
            &[("Authorization", &auth)],
            Some(r#"{"slug":"t1","name":"T1"}"#)
        )
        .await
        .status,
        403
    );
    assert_eq!(
        send_http(
            addr,
            "POST",
            "/api/v1/pools/p1/failover",
            &[("Authorization", &auth)],
            Some(r#"{"from_printer_id":"pr1"}"#)
        )
        .await
        .status,
        403
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn pairing_key_exchanges_once_for_connector_key_and_rejects_replay_and_expiry() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(1_760_000_000_000));
    let key = CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        clock.clone(),
    )
    .expect("store");

    let admin_key = store
        .create_api_key("admin-ops", ApiKeyScope::Admin, None, "admin:test")
        .expect("create admin key");
    let admin_auth = format!("Bearer {}", admin_key.api_key);

    let server =
        EdgeServer::new(store, clock.clone(), EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    // Mint a 15-minute self-describing pairing key as admin.
    let mint_resp = send_http(
        addr,
        "POST",
        "/api/v1/auth/pairing-keys",
        &[("Authorization", &admin_auth)],
        Some(r#"{"name":"odoo-eu","edge_url":"http://192.168.10.20:4175","relay_url":"https://relay.zetik.example"}"#),
    )
    .await;
    assert_eq!(mint_resp.status, 201, "body: {}", mint_resp.body);
    let issued: IssuedPairingKey =
        serde_json::from_str(&mint_resp.body).expect("parse IssuedPairingKey");
    assert!(issued.pairing_key.starts_with(PAIRING_KEY_PREFIX));
    assert_eq!(
        issued.expires_at_ms,
        1_760_000_000_000 + DEFAULT_PAIRING_KEY_TTL_MS
    );

    let decoded: PairingPayload =
        decode_pairing_key(&issued.pairing_key).expect("decode pairing key");
    assert_eq!(decoded.edge_url, "http://192.168.10.20:4175");
    assert_eq!(
        decoded.relay_url.as_deref(),
        Some("https://relay.zetik.example")
    );
    assert_eq!(decoded.node_id, issued.node_id);
    assert_ne!(decoded.token, "");

    // Public exchange succeeds once and returns a connector-scoped API key + HMAC webhook secret.
    let pair_body = serde_json::json!({ "pairing_key": issued.pairing_key }).to_string();
    let exchange_resp = send_http(addr, "POST", "/api/v1/auth/pair", &[], Some(&pair_body)).await;
    assert_eq!(exchange_resp.status, 200, "body: {}", exchange_resp.body);
    let exchanged: PairExchangeResponse =
        serde_json::from_str(&exchange_resp.body).expect("parse PairExchangeResponse");
    assert_eq!(exchanged.scope, ApiKeyScope::Connector);
    assert!(exchanged.api_key.starts_with("ztk_"));
    assert!(exchanged.webhook_secret.starts_with("whsec_"));
    assert_eq!(exchanged.node_id, issued.node_id);

    // Minted connector key can read pools and cannot mint another pairing key.
    let connector_auth = format!("Bearer {}", exchanged.api_key);
    assert_eq!(
        send_http(
            addr,
            "GET",
            "/api/v1/pools",
            &[("Authorization", &connector_auth)],
            None
        )
        .await
        .status,
        200
    );
    assert_eq!(
        send_http(
            addr,
            "POST",
            "/api/v1/auth/pairing-keys",
            &[("Authorization", &connector_auth)],
            Some("{}")
        )
        .await
        .status,
        403
    );

    // Replay of the same pairing key is rejected with 401.
    let replay_resp = send_http(addr, "POST", "/api/v1/auth/pair", &[], Some(&pair_body)).await;
    assert_eq!(replay_resp.status, 401, "body: {}", replay_resp.body);

    // Mint a second pairing key and advance the clock past the 15-minute TTL.
    let mint2 = send_http(
        addr,
        "POST",
        "/api/v1/auth/pairing-keys",
        &[("Authorization", &admin_auth)],
        Some("{}"),
    )
    .await;
    assert_eq!(mint2.status, 201);
    let issued2: IssuedPairingKey = serde_json::from_str(&mint2.body).expect("parse second key");
    clock.advance_ms(DEFAULT_PAIRING_KEY_TTL_MS + 1);

    let expired_body = serde_json::json!({ "pairing_key": issued2.pairing_key }).to_string();
    let expired_resp = send_http(addr, "POST", "/api/v1/auth/pair", &[], Some(&expired_body)).await;
    assert_eq!(expired_resp.status, 401, "body: {}", expired_resp.body);

    handle.shutdown().await;
}

fn sample_shipping_label_ir(inco_font_um: i64) -> serde_json::Value {
    serde_json::json!({
        "ir_version": "1.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc01",
        "canvas": {
            "width_um": 100_000,
            "height_um": 50000,
            "corner_radius_um": 0,
            "gap_um": 3000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "variables": {
            "product_name": { "type": "string", "max_length": 64 },
            "gtin14": { "type": "gs1_gtin14" },
            "qty": { "type": "int", "min": 1, "max": 10000 },
            "best_before": { "type": "date" }
        },
        "layers": [
            {
                "type": "rich_text",
                "layer_id": "title",
                "x_um": 4000,
                "y_um": 4000,
                "width_um": 92000,
                "height_um": 12000,
                "rotation": 0,
                "text_expr": "product_name",
                "font_family": "sans",
                "font_size_um": inco_font_um,
                "align": "left",
                "inco_formatter": {
                    "language": "en",
                    "emphasis": "bold"
                }
            }
        ]
    })
}

fn decode_base64_std_test(input: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let bytes: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace() && *b != b'=')
        .collect();
    let val = |b: u8| -> u8 {
        match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("invalid base64 byte: {b}"),
        }
    };
    let mut i = 0;
    while i < bytes.len() {
        let rem = bytes.len() - i;
        let v0 = val(bytes[i]);
        let v1 = val(bytes[i + 1]);
        out.push((v0 << 2) | (v1 >> 4));
        if rem >= 3 {
            let v2 = val(bytes[i + 2]);
            out.push((v1 << 4) | (v2 >> 2));
            if rem >= 4 {
                let v3 = val(bytes[i + 3]);
                out.push((v2 << 6) | v3);
            }
        }
        i += 4;
    }
    out
}

#[tokio::test]
async fn template_schema_and_thermal_preview_return_1bit_png_and_compliance_diagnostics() {
    let dir = tempdir().expect("tempdir");
    let (store, clock) = open_test_store(dir.path().join("edge.db"));

    let admin_key = store
        .create_api_key("admin-schema", ApiKeyScope::Admin, None, "admin:test")
        .expect("admin key");
    let connector_key = store
        .create_api_key("odoo-schema", ApiKeyScope::Connector, None, "admin:test")
        .expect("connector key");
    let admin_auth = format!("Bearer {}", admin_key.api_key);
    let connector_auth = format!("Bearer {}", connector_key.api_key);

    let server = EdgeServer::new(store, clock, EdgeServerConfig::default()).expect("server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    // Create template and activate a commit with an intentionally sub-minimum INCO font (900 um < 1200 um).
    let tpl_resp = send_http(
        addr,
        "POST",
        "/api/v1/templates",
        &[("Authorization", &admin_auth)],
        Some(r#"{"id":"tpl-ship-1","slug":"shipping-label","name":"Shipping Label"}"#),
    )
    .await;
    assert_eq!(tpl_resp.status, 201, "body: {}", tpl_resp.body);

    let commit_body = serde_json::json!({
        "id": "cmt-ship-1",
        "ir_payload": sample_shipping_label_ir(900),
        "commit_message": "Initial shipping label",
        "activate": true
    })
    .to_string();
    let cmt_resp = send_http(
        addr,
        "POST",
        "/api/v1/templates/tpl-ship-1/commits",
        &[("Authorization", &admin_auth)],
        Some(&commit_body),
    )
    .await;
    assert_eq!(cmt_resp.status, 201, "body: {}", cmt_resp.body);

    // Connector can introspect template schema.
    let schema_resp = send_http(
        addr,
        "GET",
        "/api/v1/templates/tpl-ship-1/schema",
        &[("Authorization", &connector_auth)],
        None,
    )
    .await;
    assert_eq!(schema_resp.status, 200, "body: {}", schema_resp.body);
    let schema: TemplateSchemaResponse =
        serde_json::from_str(&schema_resp.body).expect("parse TemplateSchemaResponse");
    assert_eq!(schema.template_id, "tpl-ship-1");
    assert_eq!(schema.active_commit_id, "cmt-ship-1");
    assert_eq!(schema.canvas.width_um, 100_000);
    assert_eq!(schema.canvas.height_um, 50_000);
    assert_eq!(schema.variables.len(), 4);
    assert!(
        schema
            .variables
            .iter()
            .any(|v| v.name == "gtin14" && v.var_type == "gs1_gtin14" && v.required)
    );
    assert!(
        schema
            .variables
            .iter()
            .any(|v| v.name == "qty" && v.var_type == "int" && v.min == Some(1))
    );

    // Connector requests a 300 DPI thermal preview with an invalid GTIN-14 check digit.
    let preview_body = serde_json::json!({
        "template_commit_id": "cmt-ship-1",
        "dpi": 300,
        "variables": {
            "product_name": "Organic Milk with Nuts",
            "gtin14": "03760123456789",
            "qty": 12,
            "best_before": "2027-06-30"
        }
    })
    .to_string();
    let preview_resp = send_http(
        addr,
        "POST",
        "/api/v1/preview",
        &[("Authorization", &connector_auth)],
        Some(&preview_body),
    )
    .await;
    assert_eq!(preview_resp.status, 200, "body: {}", preview_resp.body);
    let preview: PreviewResponse =
        serde_json::from_str(&preview_resp.body).expect("parse PreviewResponse");
    assert_eq!(preview.dpi, 300);
    assert!(preview.width_dots > 0);
    assert!(preview.height_dots > 0);

    // Verify the returned image is a genuine 1-bit monochrome PNG (IHDR bit_depth=1, color_type=0).
    let png_bytes = decode_base64_std_test(&preview.png_base64);
    assert_eq!(&png_bytes[..8], b"\x89PNG\r\n\x1a\n");
    // IHDR starts at byte 16: width(4), height(4), bit_depth(1), color_type(1).
    assert_eq!(png_bytes[24], 1, "expected 1-bit PNG depth");
    assert_eq!(png_bytes[25], 0, "expected grayscale PNG color_type=0");

    // Verify both INCO and GS1 diagnostics are reported.
    assert!(
        preview.diagnostics.iter().any(|d| d.category == "inco"),
        "expected INCO diagnostic, got: {:?}",
        preview.diagnostics
    );
    assert!(
        preview.diagnostics.iter().any(|d| d.category == "gs1"),
        "expected GS1 diagnostic for invalid GTIN-14, got: {:?}",
        preview.diagnostics
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn print_and_batch_compile_real_zpl2_and_tspl2_streams_and_record_verifiable_ledger() {
    let dir = tempdir().expect("tempdir");
    let (store, clock) = open_test_store(dir.path().join("edge.db"));

    let admin_key = store
        .create_api_key("admin-print", ApiKeyScope::Admin, None, "admin:test")
        .expect("admin key");
    let connector_key = store
        .create_api_key("odoo-print", ApiKeyScope::Connector, None, "admin:test")
        .expect("connector key");
    let admin_auth = format!("Bearer {}", admin_key.api_key);
    let connector_auth = format!("Bearer {}", connector_key.api_key);

    let loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let printer = VirtualPrinter::spawn(
        VirtualPrinterConfig::new("ODOO-DOCK-1")
            .with_tcp_bind(loopback)
            .with_snmp_bind(loopback),
    )
    .await
    .expect("spawn virtual printer");

    let server =
        EdgeServer::new(store.clone(), clock, EdgeServerConfig::default()).expect("server");
    let handle = server.spawn(loopback).await.expect("spawn");
    let addr = handle.local_addr();

    // Provision pool, printer (300 DPI), template, and valid LabelDocument commit.
    assert_eq!(
        send_http(
            addr,
            "POST",
            "/api/v1/pools",
            &[("Authorization", &admin_auth)],
            Some(r#"{"id":"pool-odoo","name":"Odoo Dock 1","max_in_flight":2}"#),
        )
        .await
        .status,
        201
    );
    let prn_body = serde_json::json!({
        "id": "prn-odoo-1",
        "name": "Zebra ZT411",
        "host": printer.tcp_addr().ip().to_string(),
        "port": printer.tcp_addr().port(),
        "dpi": 300,
        "role": "PRIMARY"
    })
    .to_string();
    assert_eq!(
        send_http(
            addr,
            "POST",
            "/api/v1/pools/pool-odoo/printers",
            &[("Authorization", &admin_auth)],
            Some(&prn_body),
        )
        .await
        .status,
        201
    );
    assert_eq!(
        send_http(
            addr,
            "POST",
            "/api/v1/templates",
            &[("Authorization", &admin_auth)],
            Some(r#"{"id":"tpl-real","slug":"real-label","name":"Real Label"}"#),
        )
        .await
        .status,
        201
    );
    let commit_body = serde_json::json!({
        "id": "cmt-real-1",
        "ir_payload": sample_shipping_label_ir(1800),
        "commit_message": "Approved 1800um INCO label",
        "activate": true
    })
    .to_string();
    assert_eq!(
        send_http(
            addr,
            "POST",
            "/api/v1/templates/tpl-real/commits",
            &[("Authorization", &admin_auth)],
            Some(&commit_body),
        )
        .await
        .status,
        201
    );

    // 1. Single print (ZPL II) via connector key.
    let single_body = serde_json::json!({
        "pool_id": "pool-odoo",
        "template_commit_id": "cmt-real-1",
        "variables": {
            "product_name": "Fresh Cheese (Milk)",
            "gtin14": "03760123456786",
            "qty": 5,
            "best_before": "2027-12-31"
        }
    })
    .to_string();
    let single_resp = send_http(
        addr,
        "POST",
        "/api/v1/print",
        &[
            ("Authorization", &connector_auth),
            ("Idempotency-Key", "odoo-pick-101"),
        ],
        Some(&single_body),
    )
    .await;
    assert_eq!(single_resp.status, 201, "body: {}", single_resp.body);
    let single_job: PrintJobResponse =
        serde_json::from_str(&single_resp.body).expect("parse PrintJobResponse");
    assert_eq!(single_job.status, "COMPLETED");
    assert_eq!(single_job.total_labels, 1);
    let single_ledger_ref = single_job
        .ledger_ref
        .as_deref()
        .expect("POST /api/v1/print must return ledger_ref");
    assert!(
        single_ledger_ref.starts_with("sha512:") && single_ledger_ref.len() == 7 + 128,
        "unexpected ledger_ref format: {single_ledger_ref}"
    );

    // Idempotent replay must also preserve ledger_ref.
    let replay_resp = send_http(
        addr,
        "POST",
        "/api/v1/print",
        &[
            ("Authorization", &connector_auth),
            ("Idempotency-Key", "odoo-pick-101"),
        ],
        Some(&single_body),
    )
    .await;
    assert_eq!(replay_resp.status, 200, "body: {}", replay_resp.body);
    let replay_job: PrintJobResponse =
        serde_json::from_str(&replay_resp.body).expect("parse replay PrintJobResponse");
    assert!(replay_job.deduplicated);
    assert_eq!(replay_job.ledger_ref.as_deref(), Some(single_ledger_ref));

    // Connector can query job status and receives matching ledger_ref.
    let job_resp = send_http(
        addr,
        "GET",
        &format!("/api/v1/jobs/{}", single_job.job_id),
        &[("Authorization", &connector_auth)],
        None,
    )
    .await;
    assert_eq!(job_resp.status, 200, "body: {}", job_resp.body);
    let queried_job: PrintJobRecord =
        serde_json::from_str(&job_resp.body).expect("parse PrintJobRecord");
    assert_eq!(queried_job.ledger_ref.as_deref(), Some(single_ledger_ref));

    // 2. Batch print (TSPL2) via connector key, plus a raw_payload override item.
    let batch_body = serde_json::json!({
        "pool_id": "pool-odoo",
        "template_commit_id": "cmt-real-1",
        "format": "TSPL2",
        "reprint_reason": "Damaged pallet label",
        "reprint_operator": "alice.martin",
        "items": [
            {
                "variables": {
                    "product_name": "Pallet A",
                    "gtin14": "03760123456786",
                    "qty": 10,
                    "best_before": "2027-12-31"
                }
            },
            {
                "raw_payload": "^XA^FO10,10^FDRAW-OVERRIDE^FS^XZ"
            }
        ]
    })
    .to_string();
    let batch_resp = send_http(
        addr,
        "POST",
        "/api/v1/print/batch",
        &[
            ("Authorization", &connector_auth),
            ("Idempotency-Key", "odoo-batch-202"),
        ],
        Some(&batch_body),
    )
    .await;
    assert_eq!(batch_resp.status, 201, "body: {}", batch_resp.body);
    let batch_job: PrintJobResponse =
        serde_json::from_str(&batch_resp.body).expect("parse batch PrintJobResponse");
    let batch_ledger_ref = batch_job
        .ledger_ref
        .as_deref()
        .expect("POST /api/v1/print/batch must return ledger_ref");
    assert!(
        batch_ledger_ref.starts_with("sha512:") && batch_ledger_ref.len() == 7 + 128,
        "unexpected batch ledger_ref: {batch_ledger_ref}"
    );
    assert_ne!(batch_ledger_ref, single_ledger_ref);

    // 3. Controlled single reprint persists reprint_reason and reprint_operator in print_ledger.
    let reprint_body = serde_json::json!({
        "pool_id": "pool-odoo",
        "template_commit_id": "cmt-real-1",
        "reprint_reason": "Smudged barcode on parcel 3",
        "reprint_operator": "bob.warehouse",
        "variables": {
            "product_name": "Fresh Cheese (Milk)",
            "gtin14": "03760123456786",
            "qty": 5,
            "best_before": "2027-12-31"
        }
    })
    .to_string();
    let reprint_resp = send_http(
        addr,
        "POST",
        "/api/v1/print",
        &[
            ("Authorization", &connector_auth),
            ("Idempotency-Key", "odoo-reprint-303"),
        ],
        Some(&reprint_body),
    )
    .await;
    assert_eq!(reprint_resp.status, 201, "body: {}", reprint_resp.body);
    let reprint_job: PrintJobResponse =
        serde_json::from_str(&reprint_resp.body).expect("parse reprint PrintJobResponse");

    // Inspect ledger via GET /api/v1/ledger/entries to verify reprint metadata is exposed and persisted.
    let admin_auth = format!("Bearer {}", admin_key.api_key);
    let ledger_resp = send_http(
        addr,
        "GET",
        "/api/v1/ledger/entries?from_seq=1&limit=100",
        &[("Authorization", &admin_auth)],
        None,
    )
    .await;
    assert_eq!(ledger_resp.status, 200, "body: {}", ledger_resp.body);
    let entries: Vec<LedgerEntryView> =
        serde_json::from_str(&ledger_resp.body).expect("parse LedgerEntryView list");
    let reprint_entry = entries
        .iter()
        .find(|e| e.job_id.as_deref() == Some(reprint_job.job_id.as_str()))
        .expect("reprint ledger entry");
    assert_eq!(
        reprint_entry.reprint_reason.as_deref(),
        Some("Smudged barcode on parcel 3")
    );
    assert_eq!(
        reprint_entry.reprint_operator.as_deref(),
        Some("bob.warehouse")
    );
    assert_eq!(
        reprint_job.ledger_ref.as_deref(),
        Some(format!("sha512:{}", reprint_entry.entry_hash).as_str())
    );

    let batch_entry = entries
        .iter()
        .find(|e| e.job_id.as_deref() == Some(batch_job.job_id.as_str()))
        .expect("batch ledger entry");
    assert_eq!(
        batch_entry.reprint_reason.as_deref(),
        Some("Damaged pallet label")
    );
    assert_eq!(
        batch_entry.reprint_operator.as_deref(),
        Some("alice.martin")
    );

    let captured = printer.printed_labels().await;
    assert_eq!(
        captured.len(),
        4,
        "expected 1 single + 2 batch + 1 reprint labels"
    );

    let zpl = String::from_utf8_lossy(&captured[0]);
    assert!(
        zpl.contains("^XA") && zpl.contains("^PW") && zpl.contains("^LL"),
        "expected real compiled ZPL II, got: {zpl}"
    );
    assert!(
        !zpl.contains("cmt-real-1|000000"),
        "stub ZPL must not be emitted for valid LabelDocument"
    );

    let tspl = String::from_utf8_lossy(&captured[1]);
    assert!(
        tspl.contains("SIZE ") && tspl.contains("CLS") && tspl.contains("PRINT "),
        "expected real compiled TSPL2, got: {tspl}"
    );

    let raw_override = String::from_utf8_lossy(&captured[2]);
    assert_eq!(raw_override, "^XA^FO10,10^FDRAW-OVERRIDE^FS^XZ");

    // Verify append-only print_ledger integrity with reprint metadata present.
    let report = store.verify_ledger(None).expect("verify ledger");
    assert!(report.total_entries >= 3);

    handle.shutdown().await;
    printer.shutdown().await;
}

#[test]
fn pairing_types_debug_redacts_secrets() {
    let payload = PairingPayload {
        edge_url: "https://edge.local:8080".to_owned(),
        relay_url: Some("https://relay.zetik.io/nodes/edge-site-1".to_owned()),
        node_id: "edge-site-1".to_owned(),
        token: "ztk_pair_secret_token_999".to_owned(),
    };
    let payload_dbg = format!("{payload:?}");
    assert!(
        !payload_dbg.contains("ztk_pair_secret_token_999"),
        "PairingPayload Debug must redact token: {payload_dbg}"
    );
    assert!(payload_dbg.contains("[REDACTED]"));

    let issued = IssuedPairingKey {
        id: "pair_01".to_owned(),
        pairing_key: "ztk_pair_v1_secret_blob_888".to_owned(),
        node_id: "edge-site-1".to_owned(),
        edge_url: "https://edge.local:8080".to_owned(),
        relay_url: Some("https://relay.zetik.io/nodes/edge-site-1".to_owned()),
        expires_at: "2026-12-08T12:15:00Z".to_owned(),
        expires_at_ms: 1_796_732_100_000,
    };
    let issued_dbg = format!("{issued:?}");
    assert!(
        !issued_dbg.contains("ztk_pair_v1_secret_blob_888"),
        "IssuedPairingKey Debug must redact pairing_key: {issued_dbg}"
    );
    assert!(issued_dbg.contains("[REDACTED]"));

    let exchange = PairExchangeResponse {
        node_id: "edge-site-1".to_owned(),
        edge_url: "https://edge.local:8080".to_owned(),
        relay_url: None,
        api_key: "ztk_test_key_0000".to_owned(),
        api_key_id: "key_01".to_owned(),
        scope: ApiKeyScope::Connector,
        webhook_secret: "whsec_test_0000".to_owned(),
    };
    let exchange_dbg = format!("{exchange:?}");
    assert!(
        !exchange_dbg.contains("ztk_test_key_0000"),
        "PairExchangeResponse Debug must redact api_key: {exchange_dbg}"
    );
    assert!(
        !exchange_dbg.contains("whsec_test_0000"),
        "PairExchangeResponse Debug must redact webhook_secret: {exchange_dbg}"
    );
    assert!(exchange_dbg.contains("[REDACTED]"));
}
