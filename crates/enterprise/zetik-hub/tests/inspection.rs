//! Sanitary Inspection / EBR integration tests against real ephemeral PostgreSQL 17 databases:
//! in-transaction print index population, lot and SSCC search with label duplicates and the
//! verified approval chain, the sealed `PDF/A-2b` audit dossier, and role and scope checks.

#![expect(
    clippy::expect_used,
    reason = "integration tests assert setup and HTTP contract invariants with expect"
)]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end inspection tests exercise multi-step flows sequentially"
)]

use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_postgres::NoTls;
use zetik_compliance::SealedComplianceReport;
use zetik_crypto::{
    AUDIT_HASH_LEN, AuditHash, CompositeSignature, CompositeSigningKey, Domain, SuiteId,
    compute_audit_entry_hash,
};
use zetik_hub::{
    CreateEdgeNodeRequest, EdgeLedgerEntryDto, EdgeLedgerSealDto, EnqueueRenderedPreviewRequest,
    HUB_MIGRATIONS, HubConfig, HubServer, HubServerHandle, HubStore, LedgerSegmentPayload,
    MAX_INSPECTION_RESULTS, PgTlsMode, compress_ledger_segment_zstd,
};

const DEFAULT_PG17_URL: &str = "postgres://zetik:zetik@127.0.0.1:55432/zetik";
const MASTER_KEY: [u8; 32] = [0x5A_u8; 32];
const QA_PIN: &str = "QaPin#2026-inspection";
const GTIN: &str = "09506000134352";
const PREVIEW_PNG: &[u8] = b"\x89PNG\r\n\x1a\nrendered-preview-of-lot-a1";

// ---------------------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------------------

struct EphemeralDb {
    admin_url: String,
    db_name: String,
    db_url: String,
}

impl EphemeralDb {
    async fn create() -> Self {
        let admin_url =
            env::var("ZETIK_HUB_TEST_DATABASE_URL").unwrap_or_else(|_| DEFAULT_PG17_URL.to_owned());
        let mut rand_bytes = [0_u8; 8];
        getrandom::fill(&mut rand_bytes).expect("OS CSPRNG should succeed");
        let db_name = format!("zetik_hub_inspection_{}", encode_hex(&rand_bytes));

        let (client, conn) = tokio_postgres::connect(&admin_url, NoTls)
            .await
            .expect("connect to local PostgreSQL 17 admin database");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        client
            .batch_execute(&format!("CREATE DATABASE {db_name};"))
            .await
            .expect("create ephemeral test database");

        let db_url = replace_url_database(&admin_url, &db_name);
        Self {
            admin_url,
            db_name,
            db_url,
        }
    }

    async fn drop_db(self) {
        if let Ok((client, conn)) = tokio_postgres::connect(&self.admin_url, NoTls).await {
            tokio::spawn(async move {
                let _ = conn.await;
            });
            let _ = client
                .batch_execute(&format!(
                    "DROP DATABASE IF EXISTS {} WITH (FORCE);",
                    self.db_name
                ))
                .await;
        }
    }
}

fn replace_url_database(base_url: &str, db_name: &str) -> String {
    let (without_query, query) = match base_url.split_once('?') {
        Some((left, right)) => (left, Some(right)),
        None => (base_url, None),
    };
    let prefix = match without_query.rfind('/') {
        Some(idx) => &without_query[..=idx],
        None => without_query,
    };
    match query {
        Some(q) => format!("{prefix}{db_name}?{q}"),
        None => format!("{prefix}{db_name}"),
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn decode_hex(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).expect("ascii hex"), 16)
                .expect("valid hex digit pair")
        })
        .collect()
}

fn hub_config(db_url: &str) -> HubConfig {
    let mut cfg = HubConfig::new(db_url);
    cfg.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    cfg.pg_tls_mode = PgTlsMode::Prefer;
    cfg.ca_master_key = Some(MASTER_KEY);
    cfg
}

struct TestHub {
    db: EphemeralDb,
    store: HubStore,
    handle: HubServerHandle,
}

impl TestHub {
    async fn start() -> Self {
        let db = EphemeralDb::create().await;
        let cfg = hub_config(&db.db_url);
        let store = HubStore::connect(&cfg)
            .await
            .expect("HubStore should connect and apply embedded PG17 migrations");
        let handle = HubServer::bind(&cfg, store.clone())
            .await
            .expect("HubServer should bind ephemeral loopback port");
        Self { db, store, handle }
    }

    fn addr(&self) -> SocketAddr {
        self.handle.local_addr()
    }

    async fn sql(&self) -> tokio_postgres::Client {
        let (client, conn) = tokio_postgres::connect(&self.db.db_url, NoTls)
            .await
            .expect("connect to ephemeral test database");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        client
    }

    async fn shutdown(self) {
        self.handle.shutdown().await;
        self.db.drop_db().await;
    }
}

/// Raw HTTP response: status, lowercase header pairs, and body bytes.
struct RawResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl RawResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn json(&self) -> Value {
        if self.body.is_empty() {
            return Value::Null;
        }
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&self.body).into_owned()))
    }
}

async fn http_raw(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> RawResponse {
    let payload = body.map(Value::to_string).unwrap_or_default();
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to test HubServer");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n",
        payload.len()
    );
    if body.is_some() {
        req.push_str("Content-Type: application/json\r\n");
    }
    if let Some(tok) = bearer {
        let _ = write!(&mut req, "Authorization: Bearer {tok}\r\n");
    }
    req.push_str("\r\n");
    req.push_str(&payload);
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write HTTP request");

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .expect("read HTTP response");
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP response should contain header/body separator");
    let head = std::str::from_utf8(&raw[..split]).expect("ASCII HTTP head");
    let mut lines = head.lines();
    let status: u16 = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .expect("HTTP status code token")
        .parse()
        .expect("numeric HTTP status code");
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    RawResponse {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

async fn http_json(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (u16, Value) {
    let resp = http_raw(addr, method, path, bearer, body).await;
    (resp.status, resp.json())
}

async fn bootstrap_admin(addr: SocketAddr) -> String {
    let creds = json!({"username": "bg-admin", "password": "BreakGlassSecret#2026"});
    let (st, _) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/bootstrap",
        None,
        Some(&creds),
    )
    .await;
    assert_eq!(st, 201);
    let (st, login) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/login",
        None,
        Some(&creds),
    )
    .await;
    assert_eq!(st, 200);
    login["token"].as_str().expect("admin token").to_owned()
}

/// Creates a user holding every `(role, scope_type, scope_id)` grant; returns `(id, token)`.
async fn create_user(
    addr: SocketAddr,
    admin_tok: &str,
    username: &str,
    grants: &[(&str, &str, &str)],
) -> (String, String) {
    let (st, user) = http_json(
        addr,
        "POST",
        "/api/v1/users",
        Some(admin_tok),
        Some(&json!({"username": username, "display_name": username})),
    )
    .await;
    assert_eq!(st, 201, "{user}");
    let uid = user["id"].as_str().expect("uid").to_owned();
    for (role, scope_type, scope_id) in grants {
        let (st, body) = http_json(
            addr,
            "POST",
            "/api/v1/rbac/assignments",
            Some(admin_tok),
            Some(&json!({
                "user_id": uid,
                "role": role,
                "scope_type": scope_type,
                "scope_id": scope_id
            })),
        )
        .await;
        assert_eq!(st, 201, "{body}");
    }
    let (st, sess) = http_json(
        addr,
        "POST",
        &format!("/api/v1/users/{uid}/sessions"),
        Some(admin_tok),
        None,
    )
    .await;
    assert_eq!(st, 201);
    (uid, sess["token"].as_str().expect("token").to_owned())
}

fn label_json() -> String {
    json!({
        "ir_version": "1.0",
        "id": "0194f1a2-7b3c-7def-8012-3456789abc00",
        "canvas": {
            "width_um": 100_000,
            "height_um": 150_000,
            "corner_radius_um": 2000,
            "gap_um": 3000,
            "media_type": "thermal_transfer",
            "orientation": 0
        },
        "layers": [{
            "type": "rich_text", "layer_id": "title",
            "x_um": 10_000, "y_um": 5000, "width_um": 60_000, "height_um": 8000,
            "font_family": "Liberation Sans", "font_size_um": 3000,
            "text_expr": "'Organic Oat Drink.'"
        }]
    })
    .to_string()
}

/// Creates, submits, and approves one template commit; returns its id.
async fn approved_template_commit(
    addr: SocketAddr,
    admin_tok: &str,
    tenant_id: &str,
    site_id: &str,
) -> String {
    let (_, designer_tok) = create_user(
        addr,
        admin_tok,
        "designer",
        &[("DESIGNER", "TENANT", tenant_id)],
    )
    .await;
    let (qa_id, qa_tok) = create_user(
        addr,
        admin_tok,
        "qa",
        &[("QUALITY_APPROVER", "TENANT", tenant_id)],
    )
    .await;
    let (st, body) = http_json(
        addr,
        "PUT",
        &format!("/api/v1/users/{qa_id}/compliance-pin"),
        Some(admin_tok),
        Some(&json!({"pin": QA_PIN})),
    )
    .await;
    assert_eq!(st, 204, "{body}");

    let (st, tpl) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/templates"),
        Some(&designer_tok),
        Some(&json!({"site_id": site_id, "slug": "batch", "name": "Batch label"})),
    )
    .await;
    assert_eq!(st, 201, "{tpl}");
    let tpl_id = tpl["id"].as_str().expect("tpl id");
    let (st, commit) = http_json(
        addr,
        "POST",
        &format!("/api/v1/templates/{tpl_id}/commits"),
        Some(&designer_tok),
        Some(&json!({"ir_payload": label_json(), "commit_message": "layout"})),
    )
    .await;
    assert_eq!(st, 201, "{commit}");
    let commit_id = commit["id"].as_str().expect("commit id").to_owned();
    let transition = format!("/api/v1/template-commits/{commit_id}/transition");

    let (st, _) = http_json(
        addr,
        "POST",
        &transition,
        Some(&designer_tok),
        Some(&json!({"target_state": "QA_REVIEW"})),
    )
    .await;
    assert_eq!(st, 200);
    let (st, reauth) = http_json(
        addr,
        "POST",
        "/api/v1/reauth/local",
        Some(&qa_tok),
        Some(&json!({
            "commit_id": commit_id,
            "target_kind": "TEMPLATE_COMMIT",
            "target_state": "APPROVED_PROD",
            "password": QA_PIN
        })),
    )
    .await;
    assert_eq!(st, 200, "{reauth}");
    let (st, body) = http_json(
        addr,
        "POST",
        &transition,
        Some(&qa_tok),
        Some(&json!({
            "target_state": "APPROVED_PROD",
            "reason": "OQ protocol verified for release",
            "signature_meaning": "APPROVED_FOR_PRODUCTION",
            "reauth_token": reauth["reauth_token"]
        })),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    commit_id
}

// ---------------------------------------------------------------------------------------
// Minimal deterministic CBOR encoder for Edge PRINT_COMPLETED payloads
// ---------------------------------------------------------------------------------------

enum Cbor {
    Uint(u64),
    Text(String),
    Array(Vec<Cbor>),
    Map(Vec<(&'static str, Cbor)>),
}

fn text(value: &str) -> Cbor {
    Cbor::Text(value.to_owned())
}

fn encode_head(major: u8, len: u64, out: &mut Vec<u8>) {
    let major = major << 5;
    if let Ok(small) = u8::try_from(len)
        && small < 24
    {
        out.push(major | small);
    } else if let Ok(byte) = u8::try_from(len) {
        out.extend_from_slice(&[major | 0x18, byte]);
    } else if let Ok(short) = u16::try_from(len) {
        out.push(major | 0x19);
        out.extend_from_slice(&short.to_be_bytes());
    } else if let Ok(word) = u32::try_from(len) {
        out.push(major | 0x1a);
        out.extend_from_slice(&word.to_be_bytes());
    } else {
        out.push(major | 0x1b);
        out.extend_from_slice(&len.to_be_bytes());
    }
}

fn encode_cbor(value: &Cbor, out: &mut Vec<u8>) {
    match value {
        Cbor::Uint(n) => encode_head(0, *n, out),
        Cbor::Text(s) => {
            encode_head(3, s.len() as u64, out);
            out.extend_from_slice(s.as_bytes());
        }
        Cbor::Array(items) => {
            encode_head(4, items.len() as u64, out);
            for item in items {
                encode_cbor(item, out);
            }
        }
        Cbor::Map(entries) => {
            let mut encoded: Vec<(Vec<u8>, Vec<u8>)> = entries
                .iter()
                .map(|(k, v)| {
                    let mut key = Vec::new();
                    encode_cbor(&text(k), &mut key);
                    let mut val = Vec::new();
                    encode_cbor(v, &mut val);
                    (key, val)
                })
                .collect();
            encoded.sort();
            encode_head(5, encoded.len() as u64, out);
            for (key, val) in encoded {
                out.extend_from_slice(&key);
                out.extend_from_slice(&val);
            }
        }
    }
}

fn cbor(value: &Cbor) -> Vec<u8> {
    let mut out = Vec::new();
    encode_cbor(value, &mut out);
    out
}

fn gs1(sscc: &str, lot: &str) -> Cbor {
    Cbor::Map(vec![
        ("00", text(sscc)),
        ("01", text(GTIN)),
        ("10", text(lot)),
    ])
}

/// One ledger entry to build: `(event_type, occurred_at, payload_cbor)`.
type EntrySpec = (&'static str, &'static str, Vec<u8>);

fn build_signed_segment(
    edge_node_id: &str,
    specs: Vec<EntrySpec>,
    signing_key: &CompositeSigningKey,
) -> LedgerSegmentPayload {
    let mut entries = Vec::new();
    let mut prev_hash = AuditHash::GENESIS;
    let count = specs.len();
    for (offset, (event_type, occurred_at, payload_cbor)) in specs.into_iter().enumerate() {
        let seq_no = offset as u64 + 1;
        let entry_hash = compute_audit_entry_hash(seq_no, &prev_hash, &payload_cbor);
        let seal = (offset + 1 == count).then(|| {
            let mut msg = [0_u8; 8 + AUDIT_HASH_LEN];
            msg[..8].copy_from_slice(&seq_no.to_be_bytes());
            msg[8..].copy_from_slice(entry_hash.as_bytes());
            let sig = signing_key
                .sign(Domain::AuditSeal, msg)
                .expect("Ed25519+ML-DSA-65 signing should succeed");
            EdgeLedgerSealDto {
                suite_id: SuiteId::Ed25519MlDsa65.as_byte(),
                signature_hex: encode_hex(&sig.to_bytes()),
                verifying_key_hex: encode_hex(&signing_key.verifying_key().to_bytes()),
            }
        });
        entries.push(EdgeLedgerEntryDto {
            seq_no,
            event_id: format!("evt-{edge_node_id}-{seq_no}"),
            event_type: event_type.to_owned(),
            occurred_at: occurred_at.to_owned(),
            job_id: Some(format!("job-{seq_no}")),
            actor_id: "operator:line1".to_owned(),
            payload_cbor_b64: BASE64_STANDARD.encode(&payload_cbor),
            prev_entry_hash_hex: encode_hex(prev_hash.as_bytes()),
            entry_hash_hex: encode_hex(entry_hash.as_bytes()),
            seal,
        });
        prev_hash = entry_hash;
    }
    LedgerSegmentPayload {
        edge_node_id: edge_node_id.to_owned(),
        entries,
    }
}

// ---------------------------------------------------------------------------------------
// Shared fixture: tenant, two sites, approved commit, one ingested Edge segment
// ---------------------------------------------------------------------------------------

struct Fixture {
    admin_tok: String,
    tenant_id: String,
    site_a: String,
    site_b: String,
    edge_node_id: String,
    commit_id: String,
    preview_key: String,
}

async fn seed_fixture(hub: &TestHub) -> Fixture {
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;
    let (st, tenant) = http_json(
        addr,
        "POST",
        "/api/v1/tenants",
        Some(&admin_tok),
        Some(&json!({"slug": "dairy", "name": "Dairy Corp"})),
    )
    .await;
    assert_eq!(st, 201, "{tenant}");
    let tenant_id = tenant["id"].as_str().expect("tenant id").to_owned();
    let mut site_ids = Vec::new();
    for slug in ["site-a", "site-b"] {
        let (st, site) = http_json(
            addr,
            "POST",
            &format!("/api/v1/tenants/{tenant_id}/sites"),
            Some(&admin_tok),
            Some(&json!({"slug": slug, "name": slug})),
        )
        .await;
        assert_eq!(st, 201, "{site}");
        site_ids.push(site["id"].as_str().expect("site id").to_owned());
    }
    let site_b = site_ids.pop().expect("site b");
    let site_a = site_ids.pop().expect("site a");

    let commit_id = approved_template_commit(addr, &admin_tok, &tenant_id, &site_a).await;

    let edge = hub
        .store
        .create_edge_node(
            &site_a,
            &CreateEdgeNodeRequest {
                line_id: None,
                hostname: "edge-a.local".to_owned(),
                display_name: "Edge A".to_owned(),
            },
        )
        .await
        .expect("create edge node");
    let preview = hub
        .store
        .enqueue_rendered_preview_archive(&EnqueueRenderedPreviewRequest {
            tenant_id: tenant_id.clone(),
            site_id: Some(site_a.clone()),
            edge_node_id: Some(edge.id.clone()),
            preview_ref: "job-1".to_owned(),
            content_type: "image/png".to_owned(),
            payload: PREVIEW_PNG.to_vec(),
        })
        .await
        .expect("enqueue rendered preview");

    let single_label = Cbor::Map(vec![
        ("commit_id", text(&commit_id)),
        ("rendered_preview_s3_key", text(&preview.s3_object_key)),
        ("gs1", gs1("003456789012345678", "LOT-A1")),
        ("printed_count", Cbor::Uint(1)),
    ]);
    let two_labels = Cbor::Map(vec![
        ("commit_id", text(&commit_id)),
        (
            "gs1",
            Cbor::Array(vec![
                gs1("003456789012345685", "LOT-B2"),
                gs1("003456789012345692", "LOT-B2"),
            ]),
        ),
        ("printed_count", Cbor::Uint(2)),
        (
            "variables",
            Cbor::Map(vec![("best_before", text("2027-06-30"))]),
        ),
    ]);
    let before_approval = Cbor::Map(vec![
        ("template_commit_id", text(&commit_id)),
        ("variables", Cbor::Map(vec![("lot", text("LOT-OLD"))])),
    ]);
    let segment = build_signed_segment(
        &edge.id,
        vec![
            (
                "PRINT_COMPLETED",
                "2099-01-01T08:00:00Z",
                cbor(&single_label),
            ),
            ("PRINT_COMPLETED", "2099-01-02T08:00:00Z", cbor(&two_labels)),
            (
                "PRINT_COMPLETED",
                "2000-01-01T08:00:00Z",
                cbor(&before_approval),
            ),
            (
                "PERIODIC_PQC_SEAL",
                "2099-01-02T09:00:00Z",
                b"not-a-cbor-seal-payload".to_vec(),
            ),
        ],
        &CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge key"),
    );
    let zst = compress_ledger_segment_zstd(&serde_json::to_vec(&segment).expect("segment json"))
        .expect("compress segment");
    hub.store
        .ingest_ledger_segment(&edge.id, &zst)
        .await
        .expect("ingest ledger segment with CBOR print payloads");

    Fixture {
        admin_tok,
        tenant_id,
        site_a,
        site_b,
        edge_node_id: edge.id,
        commit_id,
        preview_key: preview.s3_object_key,
    }
}

fn search_path(tenant_id: &str, key: &str, value: &str) -> String {
    format!("/api/v1/compliance/inspection/search?tenant_id={tenant_id}&{key}={value}")
}

fn records(body: &Value) -> &Vec<Value> {
    body["records"].as_array().expect("records array")
}

/// Registers a fresh Edge node on `site_id` and ingests one signed segment from it.
async fn ingest_on_new_edge(
    hub: &TestHub,
    site_id: &str,
    hostname: &str,
    specs: Vec<EntrySpec>,
) -> String {
    let edge = hub
        .store
        .create_edge_node(
            site_id,
            &CreateEdgeNodeRequest {
                line_id: None,
                hostname: hostname.to_owned(),
                display_name: hostname.to_owned(),
            },
        )
        .await
        .expect("create edge node");
    let segment = build_signed_segment(
        &edge.id,
        specs,
        &CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge key"),
    );
    let zst = compress_ledger_segment_zstd(&serde_json::to_vec(&segment).expect("segment json"))
        .expect("compress segment");
    hub.store
        .ingest_ledger_segment(&edge.id, &zst)
        .await
        .expect("ingest ledger segment");
    edge.id
}

/// Creates a second tenant with one site; returns `(tenant_id, site_id)`.
async fn other_tenant_site(addr: SocketAddr, admin_tok: &str) -> (String, String) {
    let (st, tenant) = http_json(
        addr,
        "POST",
        "/api/v1/tenants",
        Some(admin_tok),
        Some(&json!({"slug": "bakery", "name": "Bakery Corp"})),
    )
    .await;
    assert_eq!(st, 201, "{tenant}");
    let tenant_id = tenant["id"].as_str().expect("tenant id").to_owned();
    let (st, site) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(admin_tok),
        Some(&json!({"slug": "oven", "name": "oven"})),
    )
    .await;
    assert_eq!(st, 201, "{site}");
    (tenant_id, site["id"].as_str().expect("site id").to_owned())
}

// ---------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn ingest_indexes_prints_and_search_returns_duplicate_and_verified_chain() {
    let hub = TestHub::start().await;
    assert_eq!(hub.store.applied_migrations().len(), HUB_MIGRATIONS.len());
    let fx = seed_fixture(&hub).await;
    let addr = hub.addr();

    let indexed: i64 = hub
        .sql()
        .await
        .query_one("SELECT COUNT(*) FROM print_inspection_index", &[])
        .await
        .expect("count index rows")
        .get(0);
    assert_eq!(
        indexed, 4,
        "one row per label; the non-CBOR seal entry indexes nothing"
    );

    let (_, auditor_tok) = create_user(
        addr,
        &fx.admin_tok,
        "auditor",
        &[("AUDITOR", "TENANT", &fx.tenant_id)],
    )
    .await;

    // ---- Lot search: archived RENDERED_PREVIEW duplicate and the verified approval. ----
    let (st, body) = http_json(
        addr,
        "GET",
        &search_path(&fx.tenant_id, "lot", "LOT-A1"),
        Some(&auditor_tok),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let found = records(&body);
    assert_eq!(found.len(), 1, "{body}");
    let rec = &found[0];
    assert_eq!(rec["lot_number"], json!("LOT-A1"));
    assert_eq!(rec["sscc"], json!("003456789012345678"));
    assert_eq!(rec["gtin"], json!(GTIN));
    assert_eq!(rec["template_commit_id"], json!(fx.commit_id));
    assert_eq!(rec["edge_node_id"], json!(fx.edge_node_id));
    assert_eq!(rec["site_id"], json!(fx.site_a));
    assert_eq!(rec["seq_no"], json!(1));
    assert_eq!(rec["occurred_at"], json!("2099-01-01T08:00:00Z"));
    assert_eq!(rec["rendered_preview_s3_key"], json!(fx.preview_key));

    let dup = &rec["label_duplicate"];
    assert_eq!(dup["source"], json!("RENDERED_PREVIEW"));
    assert_eq!(dup["s3_object_key"], json!(fx.preview_key));
    assert_eq!(dup["content_type"], json!("image/png"));
    assert_eq!(
        BASE64_STANDARD
            .decode(dup["content_b64"].as_str().expect("content_b64"))
            .expect("base64 duplicate"),
        PREVIEW_PNG
    );

    let anchor = &rec["ledger_anchor"];
    assert_eq!(
        anchor["seal_seq_no"],
        json!(4),
        "anchored by the next PQC seal"
    );
    let stored_hash: Vec<u8> = hub
        .sql()
        .await
        .query_one(
            "SELECT entry_hash FROM edge_ledger_entries WHERE edge_node_id = $1 AND seq_no = 1",
            &[&fx.edge_node_id],
        )
        .await
        .expect("ledger entry")
        .get(0);
    assert_eq!(anchor["entry_hash_hex"], json!(encode_hex(&stored_hash)));

    let chain = rec["approval_chain"].as_array().expect("approval chain");
    assert_eq!(chain.len(), 1, "{body}");
    assert_eq!(chain[0]["verified"], json!(true));
    assert_eq!(chain[0]["decision"], json!("APPROVED"));
    assert_eq!(
        chain[0]["signature_meaning"],
        json!("APPROVED_FOR_PRODUCTION")
    );
    assert_eq!(chain[0]["commit_id"], json!(fx.commit_id));
    assert_eq!(chain[0]["key_id"], json!(hub.store.compliance_key_id()));
    let manifest_bytes = BASE64_STANDARD
        .decode(chain[0]["manifest_b64"].as_str().expect("manifest_b64"))
        .expect("manifest base64");
    let manifest_sig = CompositeSignature::from_bytes(
        BASE64_STANDARD
            .decode(
                chain[0]["manifest_signature_b64"]
                    .as_str()
                    .expect("manifest_signature_b64"),
            )
            .expect("signature base64"),
    )
    .expect("composite signature");
    let manifest =
        zetik_compliance::SignedApprovalManifest::from_parts(manifest_bytes, manifest_sig)
            .verify(&hub.store.compliance_verifying_key())
            .expect("returned manifest verifies offline");
    assert_eq!(manifest.commit_id, fx.commit_id);

    // ---- SSCC search on a multi-label print: commit IR fallback with variables. ----
    let (st, body) = http_json(
        addr,
        "GET",
        &search_path(&fx.tenant_id, "sscc", "003456789012345692"),
        Some(&auditor_tok),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let found = records(&body);
    assert_eq!(found.len(), 1, "{body}");
    assert_eq!(found[0]["label_index"], json!(1));
    assert_eq!(found[0]["lot_number"], json!("LOT-B2"));
    let dup = &found[0]["label_duplicate"];
    assert_eq!(dup["source"], json!("COMMIT_IR"));
    assert_eq!(dup["variables"]["best_before"], json!("2027-06-30"));
    let ir = BASE64_STANDARD
        .decode(dup["content_b64"].as_str().expect("content_b64"))
        .expect("base64 IR");
    assert!(
        String::from_utf8(ir)
            .expect("UTF-8 IR")
            .contains("Organic Oat Drink"),
        "the fallback duplicate is the immutable commit IR"
    );

    let (st, body) = http_json(
        addr,
        "GET",
        &search_path(&fx.tenant_id, "lot", "LOT-B2"),
        Some(&auditor_tok),
        None,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(
        records(&body).len(),
        2,
        "both labels of the print share the lot"
    );

    // ---- A print dated before the approval carries no approval in effect. ----
    let (st, body) = http_json(
        addr,
        "GET",
        &search_path(&fx.tenant_id, "lot", "LOT-OLD"),
        Some(&auditor_tok),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let found = records(&body);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["approval_chain"], json!([]));

    // ---- Request validation. ----
    for bad in [
        format!(
            "/api/v1/compliance/inspection/search?tenant_id={}",
            fx.tenant_id
        ),
        format!(
            "/api/v1/compliance/inspection/search?tenant_id={}&lot=A&sscc=B",
            fx.tenant_id
        ),
        "/api/v1/compliance/inspection/search?lot=LOT-A1".to_owned(),
    ] {
        let (st, _) = http_json(addr, "GET", &bad, Some(&auditor_tok), None).await;
        assert_eq!(st, 400, "{bad}");
    }
    let (st, _) = http_json(
        addr,
        "GET",
        &search_path(&fx.tenant_id, "lot", "LOT-A1"),
        None,
        None,
    )
    .await;
    assert_eq!(st, 401);

    // ---- Offline or revoked Edge: the Hub answers from its own index well under 10 s. ----
    hub.sql()
        .await
        .execute(
            "UPDATE edge_nodes SET status = 'REVOKED' WHERE id = $1",
            &[&fx.edge_node_id],
        )
        .await
        .expect("revoke edge node");
    let started = Instant::now();
    let (st, body) = http_json(
        addr,
        "GET",
        &search_path(&fx.tenant_id, "lot", "LOT-A1"),
        Some(&auditor_tok),
        None,
    )
    .await;
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(st, 200, "{body}");
    assert_eq!(records(&body).len(), 1);

    hub.shutdown().await;
}

#[tokio::test]
async fn dossier_is_sealed_pdf_a2b_with_vector_text() {
    let hub = TestHub::start().await;
    let fx = seed_fixture(&hub).await;
    let addr = hub.addr();
    let (_, auditor_tok) = create_user(
        addr,
        &fx.admin_tok,
        "auditor",
        &[("AUDITOR", "SITE", &fx.site_a)],
    )
    .await;

    let (st, body) = http_json(
        addr,
        "GET",
        &search_path(&fx.tenant_id, "lot", "LOT-A1"),
        Some(&auditor_tok),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let entry_id = records(&body)[0]["entry_id"]
        .as_str()
        .expect("entry_id")
        .to_owned();

    let resp = http_raw(
        addr,
        "GET",
        &format!("/api/v1/compliance/inspection/{entry_id}/dossier.pdf"),
        Some(&auditor_tok),
        None,
    )
    .await;
    assert_eq!(resp.status, 200, "{}", resp.json());
    assert_eq!(resp.header("content-type"), Some("application/pdf"));
    assert_eq!(
        resp.header("x-zetik-compliance-key-id"),
        Some(hub.store.compliance_key_id())
    );
    let pdf = resp.body.clone();
    assert!(pdf.starts_with(b"%PDF-1.7\n%"));
    assert_eq!(
        &pdf[10..14],
        &[0xE2, 0xE3, 0xCF, 0xD3],
        "binary header marker"
    );
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/OutputIntents"));
    assert!(text.contains("/OutputConditionIdentifier (sRGB IEC61966-2.1)"));
    assert!(text.contains("<pdfaid:part>2</pdfaid:part>"));
    assert!(text.contains("<pdfaid:conformance>B</pdfaid:conformance>"));
    assert!(text.contains("Sanitary Inspection Dossier"), "XMP dc:title");
    for forbidden in ["/Font", "/Type1", "/BaseFont", "/FontFile"] {
        assert!(
            !text.contains(forbidden),
            "glyphs must be vector outlines: {forbidden}"
        );
    }

    let signature = CompositeSignature::from_bytes(decode_hex(
        resp.header("x-zetik-compliance-signature")
            .expect("signature header"),
    ))
    .expect("composite seal signature");
    let sealed = SealedComplianceReport::from_parts(pdf.clone(), signature.clone());
    sealed
        .verify(&hub.store.compliance_verifying_key())
        .expect("dossier carries a valid Domain::ComplianceReport PQC seal");
    let mut tampered = pdf;
    tampered[20] ^= 0x01;
    assert!(
        SealedComplianceReport::from_parts(tampered, signature)
            .verify(&hub.store.compliance_verifying_key())
            .is_err()
    );

    let resp = http_raw(
        addr,
        "GET",
        "/api/v1/compliance/inspection/pii_unknown/dossier.pdf",
        Some(&auditor_tok),
        None,
    )
    .await;
    assert_eq!(resp.status, 404);

    hub.shutdown().await;
}

#[tokio::test]
async fn inspection_endpoints_enforce_roles_and_scope() {
    let hub = TestHub::start().await;
    let fx = seed_fixture(&hub).await;
    let addr = hub.addr();
    let search = search_path(&fx.tenant_id, "lot", "LOT-A1");

    let (_, auditor_tok) = create_user(
        addr,
        &fx.admin_tok,
        "auditor",
        &[("AUDITOR", "TENANT", &fx.tenant_id)],
    )
    .await;
    let (_, body) = http_json(addr, "GET", &search, Some(&auditor_tok), None).await;
    let dossier = format!(
        "/api/v1/compliance/inspection/{}/dossier.pdf",
        records(&body)[0]["entry_id"].as_str().expect("entry_id")
    );

    let cases: [(&str, &str, &str, &str, u16); 7] = [
        ("qa-site", "QUALITY_APPROVER", "SITE", &fx.site_a, 200),
        ("site-admin", "SITE_ADMIN", "SITE", &fx.site_a, 200),
        ("super-admin", "SUPER_ADMIN", "GLOBAL", "*", 200),
        ("auditor-site-a", "AUDITOR", "SITE", &fx.site_a, 200),
        ("auditor-site-b", "AUDITOR", "SITE", &fx.site_b, 403),
        ("operator", "OPERATOR", "TENANT", &fx.tenant_id, 403),
        ("designer2", "DESIGNER", "TENANT", &fx.tenant_id, 403),
    ];
    for (username, role, scope_type, scope_id, expected) in cases {
        let (_, tok) = create_user(
            addr,
            &fx.admin_tok,
            username,
            &[(role, scope_type, scope_id)],
        )
        .await;
        let (st, body) = http_json(addr, "GET", &search, Some(&tok), None).await;
        assert_eq!(st, expected, "search as {role}@{scope_type}: {body}");
        if expected == 200 {
            assert_eq!(records(&body).len(), 1, "{role}");
        }
        let resp = http_raw(addr, "GET", &dossier, Some(&tok), None).await;
        assert_eq!(resp.status, expected, "dossier as {role}@{scope_type}");
    }

    let resp = http_raw(addr, "GET", &dossier, None, None).await;
    assert_eq!(resp.status, 401);

    hub.shutdown().await;
}

#[tokio::test]
async fn edge_rfid_payloads_index_each_tag_and_malformed_payloads_index_nothing() {
    let hub = TestHub::start().await;
    let fx = seed_fixture(&hub).await;
    let addr = hub.addr();
    let edge = hub
        .store
        .create_edge_node(
            &fx.site_a,
            &CreateEdgeNodeRequest {
                line_id: None,
                hostname: "edge-rfid.local".to_owned(),
                display_name: "Edge RFID".to_owned(),
            },
        )
        .await
        .expect("create edge node");

    // Shape of the Edge `PRINT_COMPLETED` payload: no `gs1` map, one SSCC per RFID tag.
    let rfid_print = Cbor::Map(vec![
        ("commit_id", text(&fx.commit_id)),
        ("printed_count", Cbor::Uint(2)),
        (
            "rfid",
            Cbor::Array(vec![
                Cbor::Map(vec![("sscc", text("003456789012345708"))]),
                Cbor::Map(vec![("sscc", text("003456789012345715"))]),
            ]),
        ),
        (
            "variables",
            Cbor::Map(vec![("gtin", text(GTIN)), ("lot", text("LOT-RFID"))]),
        ),
    ]);
    let forged_length = vec![0x9b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
    let control_lot = cbor(&Cbor::Map(vec![("lot", text("LOT\n1"))]));
    let segment = build_signed_segment(
        &edge.id,
        vec![
            ("PRINT_COMPLETED", "2099-02-01T08:00:00Z", cbor(&rfid_print)),
            ("PRINT_COMPLETED", "2099-02-01T08:01:00Z", forged_length),
            ("PRINT_COMPLETED", "2099-02-01T08:02:00Z", vec![0x81; 100]),
            ("PRINT_COMPLETED", "2099-02-01T08:03:00Z", control_lot),
        ],
        &CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("edge key"),
    );
    let zst = compress_ledger_segment_zstd(&serde_json::to_vec(&segment).expect("segment json"))
        .expect("compress segment");
    hub.store
        .ingest_ledger_segment(&edge.id, &zst)
        .await
        .expect("malformed print payloads must not fail ingestion");

    let indexed: i64 = hub
        .sql()
        .await
        .query_one(
            "SELECT COUNT(*) FROM print_inspection_index WHERE edge_node_id = $1",
            &[&edge.id],
        )
        .await
        .expect("count index rows")
        .get(0);
    assert_eq!(
        indexed, 2,
        "one row per RFID tag, none for malformed payloads"
    );

    let (st, body) = http_json(
        addr,
        "GET",
        &search_path(&fx.tenant_id, "sscc", "003456789012345715"),
        Some(&fx.admin_tok),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let found = records(&body);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["lot_number"], "LOT-RFID");
    assert_eq!(found[0]["gtin"], GTIN);
    assert_eq!(found[0]["label_index"], 1);
    assert_eq!(found[0]["label_duplicate"]["source"], "COMMIT_IR");

    let (st, body) = http_json(
        addr,
        "GET",
        &search_path(&fx.tenant_id, "lot", "LOT-RFID"),
        Some(&fx.admin_tok),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(records(&body).len(), 2);

    hub.shutdown().await;
}

#[tokio::test]
async fn only_events_that_produced_labels_are_indexed() {
    let hub = TestHub::start().await;
    let fx = seed_fixture(&hub).await;
    let addr = hub.addr();
    let print = |lot: &str| {
        cbor(&Cbor::Map(vec![
            ("commit_id", text(&fx.commit_id)),
            ("gs1", gs1("003456789012345722", lot)),
        ]))
    };
    ingest_on_new_edge(
        &hub,
        &fx.site_a,
        "edge-events.local",
        vec![
            (
                "PRINT_DISPATCHED",
                "2099-04-01T08:00:00Z",
                print("LOT-PAIR"),
            ),
            ("PRINT_COMPLETED", "2099-04-01T08:00:01Z", print("LOT-PAIR")),
            (
                "PRINT_DISPATCH_ERROR",
                "2099-04-01T08:01:00Z",
                print("LOT-ERR"),
            ),
            ("PRINT_DEFECT", "2099-04-01T08:02:00Z", print("LOT-ERR")),
            (
                "PRINTHEAD_WEAR_ALERT",
                "2099-04-01T08:03:00Z",
                print("LOT-ERR"),
            ),
            (
                "LABEL_REPRINTED",
                "2099-04-01T08:04:00Z",
                print("LOT-REPRINT"),
            ),
            ("PRINT_PAUSED", "2099-04-01T08:05:00Z", print("LOT-PAUSED")),
        ],
    )
    .await;

    for (lot, expected_event) in [
        ("LOT-PAIR", Some("PRINT_COMPLETED")),
        ("LOT-ERR", None),
        ("LOT-REPRINT", Some("LABEL_REPRINTED")),
        ("LOT-PAUSED", Some("PRINT_PAUSED")),
    ] {
        let (st, body) = http_json(
            addr,
            "GET",
            &search_path(&fx.tenant_id, "lot", lot),
            Some(&fx.admin_tok),
            None,
        )
        .await;
        assert_eq!(st, 200, "{lot}: {body}");
        let found = records(&body);
        match expected_event {
            Some(event) => {
                assert_eq!(found.len(), 1, "{lot} indexes exactly once: {body}");
                assert_eq!(found[0]["event_type"], json!(event), "{lot}");
            }
            None => assert!(found.is_empty(), "{lot} printed no label: {body}"),
        }
    }

    hub.shutdown().await;
}

#[tokio::test]
async fn search_applies_scope_before_the_page_limit_and_paginates() {
    let hub = TestHub::start().await;
    let fx = seed_fixture(&hub).await;
    let addr = hub.addr();
    let bulk_count = MAX_INSPECTION_RESULTS + 1;
    let bulk = Cbor::Map(vec![(
        "gs1",
        Cbor::Array(
            (0..bulk_count)
                .map(|n| gs1(&format!("10{n:016}"), "LOT-BULK"))
                .collect(),
        ),
    )]);
    ingest_on_new_edge(
        &hub,
        &fx.site_b,
        "edge-bulk-b.local",
        vec![("PRINT_COMPLETED", "2099-05-01T08:00:00Z", cbor(&bulk))],
    )
    .await;
    let in_scope = Cbor::Map(vec![("gs1", gs1("003456789012345739", "LOT-BULK"))]);
    ingest_on_new_edge(
        &hub,
        &fx.site_a,
        "edge-bulk-a.local",
        vec![("PRINT_COMPLETED", "2099-05-02T08:00:00Z", cbor(&in_scope))],
    )
    .await;

    // Every one of the first 501 matches lies outside the auditor's site.
    let (_, auditor_tok) = create_user(
        addr,
        &fx.admin_tok,
        "auditor-site-a",
        &[("AUDITOR", "SITE", &fx.site_a)],
    )
    .await;
    let (st, body) = http_json(
        addr,
        "GET",
        &search_path(&fx.tenant_id, "lot", "LOT-BULK"),
        Some(&auditor_tok),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let found = records(&body);
    assert_eq!(found.len(), 1, "{body}");
    assert_eq!(found[0]["sscc"], json!("003456789012345739"));
    assert_eq!(found[0]["site_id"], json!(fx.site_a));
    assert_eq!(body["next_cursor"], Value::Null);

    // A tenant-wide caller pages through all 502 matches.
    let (st, first) = http_json(
        addr,
        "GET",
        &search_path(&fx.tenant_id, "lot", "LOT-BULK"),
        Some(&fx.admin_tok),
        None,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(records(&first).len(), MAX_INSPECTION_RESULTS);
    let cursor = first["next_cursor"]
        .as_str()
        .expect("next_cursor")
        .to_owned();
    assert_eq!(
        Some(cursor.as_str()),
        records(&first).last().and_then(|r| r["entry_id"].as_str()),
        "the cursor is the last entry of the page"
    );
    let (st, second) = http_json(
        addr,
        "GET",
        &format!(
            "{}&cursor={cursor}",
            search_path(&fx.tenant_id, "lot", "LOT-BULK")
        ),
        Some(&fx.admin_tok),
        None,
    )
    .await;
    assert_eq!(st, 200, "{second}");
    let rest = records(&second);
    assert_eq!(rest.len(), bulk_count + 1 - MAX_INSPECTION_RESULTS);
    assert_eq!(second["next_cursor"], Value::Null);
    assert_eq!(
        rest.last().expect("last")["sscc"],
        json!("003456789012345739")
    );

    let (st, _) = http_json(
        addr,
        "GET",
        &format!(
            "{}&cursor=pii_unknown",
            search_path(&fx.tenant_id, "lot", "LOT-BULK")
        ),
        Some(&fx.admin_tok),
        None,
    )
    .await;
    assert_eq!(st, 400, "an unknown cursor is rejected");

    hub.shutdown().await;
}

#[tokio::test]
async fn approval_chain_compares_instants_not_strings() {
    let hub = TestHub::start().await;
    let fx = seed_fixture(&hub).await;
    let addr = hub.addr();
    let updated = hub
        .sql()
        .await
        .execute(
            "UPDATE compliance_approvals SET signed_at = '2099-03-01T10:00:00Z'
             WHERE template_commit_id = $1",
            &[&fx.commit_id],
        )
        .await
        .expect("pin the approval instant");
    assert_eq!(updated, 1);
    let print = |lot: &str| {
        cbor(&Cbor::Map(vec![
            ("commit_id", text(&fx.commit_id)),
            ("gs1", gs1("003456789012345746", lot)),
        ]))
    };
    ingest_on_new_edge(
        &hub,
        &fx.site_a,
        "edge-clock.local",
        vec![
            // Half a second after the approval, but sorts before `...10:00:00Z` as text.
            (
                "PRINT_COMPLETED",
                "2099-03-01T10:00:00.500Z",
                print("LOT-FRAC"),
            ),
            // 09:30Z, before the approval, but sorts after `...10:00:00Z` as text.
            (
                "PRINT_COMPLETED",
                "2099-03-01T10:30:00+01:00",
                print("LOT-OFFSET"),
            ),
            ("PRINT_COMPLETED", "not-a-timestamp", print("LOT-BADTIME")),
        ],
    )
    .await;

    for (lot, approvals) in [("LOT-FRAC", 1), ("LOT-OFFSET", 0), ("LOT-BADTIME", 0)] {
        let (st, body) = http_json(
            addr,
            "GET",
            &search_path(&fx.tenant_id, "lot", lot),
            Some(&fx.admin_tok),
            None,
        )
        .await;
        assert_eq!(st, 200, "{lot}: {body}");
        let found = records(&body);
        assert_eq!(found.len(), 1, "{lot}: {body}");
        let chain = found[0]["approval_chain"].as_array().expect("chain");
        assert_eq!(chain.len(), approvals, "{lot}: {body}");
    }

    hub.shutdown().await;
}

#[tokio::test]
async fn site_grant_in_another_tenant_cannot_probe_lot_existence() {
    let hub = TestHub::start().await;
    let fx = seed_fixture(&hub).await;
    let addr = hub.addr();
    let (tenant_b, site_b) = other_tenant_site(addr, &fx.admin_tok).await;

    for (username, scope_type, scope_id) in [
        ("auditor-b-site", "SITE", site_b.as_str()),
        ("auditor-b-tenant", "TENANT", tenant_b.as_str()),
    ] {
        let (_, tok) = create_user(
            addr,
            &fx.admin_tok,
            username,
            &[("AUDITOR", scope_type, scope_id)],
        )
        .await;
        let existing = http_json(
            addr,
            "GET",
            &search_path(&fx.tenant_id, "lot", "LOT-A1"),
            Some(&tok),
            None,
        )
        .await;
        let missing = http_json(
            addr,
            "GET",
            &search_path(&fx.tenant_id, "lot", "LOT-NONE"),
            Some(&tok),
            None,
        )
        .await;
        assert_eq!(existing.0, 403, "{scope_type}: {}", existing.1);
        assert_eq!(existing, missing, "{scope_type}: same answer either way");

        // The grant still reaches its own tenant.
        let (st, body) = http_json(
            addr,
            "GET",
            &search_path(&tenant_b, "lot", "LOT-NONE"),
            Some(&tok),
            None,
        )
        .await;
        assert_eq!(st, 200, "{scope_type}: {body}");
        assert_eq!(records(&body).len(), 0, "{scope_type}: {body}");
    }

    hub.shutdown().await;
}
