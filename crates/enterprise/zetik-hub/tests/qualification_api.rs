//! IQ/OQ qualification and SBOM integration tests against real ephemeral PostgreSQL 17
//! databases: RBAC, sealed PDF/A-2b reports archived to the WORM outbox, the sandboxed
//! 45-check OQ, and offline SBOM envelope verification.

#![expect(
    clippy::expect_used,
    reason = "integration tests assert setup and HTTP contract invariants with expect"
)]

use std::collections::BTreeMap;
use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_postgres::NoTls;
use zetik_compliance::{OQ_CHECK_COUNT, SealedComplianceReport, verify_sbom};
use zetik_crypto::{CompositeSignature, CompositeVerifyingKey, compute_content_hash};
use zetik_hub::{HubConfig, HubServer, HubServerHandle, HubStore, PgTlsMode};

const DEFAULT_PG17_URL: &str = "postgres://zetik:zetik@127.0.0.1:55432/zetik";
const MASTER_KEY: [u8; 32] = [0x6B_u8; 32];
const IQ_PATH: &str = "/api/v1/compliance/qualification/iq";
const OQ_PATH: &str = "/api/v1/compliance/qualification/oq";
const SBOM_PATH: &str = "/api/v1/compliance/sbom";
const SBOM_VERIFY_PATH: &str = "/api/v1/compliance/sbom/verify";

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
        let mut suffix = String::with_capacity(16);
        for byte in rand_bytes {
            let _ = write!(&mut suffix, "{byte:02x}");
        }
        let db_name = format!("zetik_hub_qualification_{suffix}");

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

struct TestHub {
    db: EphemeralDb,
    store: HubStore,
    handle: HubServerHandle,
}

impl TestHub {
    async fn start() -> Self {
        let db = EphemeralDb::create().await;
        let mut cfg = HubConfig::new(&db.db_url);
        cfg.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        cfg.pg_tls_mode = PgTlsMode::Prefer;
        cfg.ca_master_key = Some(MASTER_KEY);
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

async fn http_json(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (u16, Value) {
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
    let text = String::from_utf8(raw).expect("valid UTF-8 HTTP response");
    let (head, resp_body) = text
        .split_once("\r\n\r\n")
        .expect("HTTP response should contain header/body separator");
    let status: u16 = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .expect("HTTP status code token")
        .parse()
        .expect("numeric HTTP status code");
    let parsed = if resp_body.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(resp_body).unwrap_or_else(|_| Value::String(resp_body.to_owned()))
    };
    (status, parsed)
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

async fn create_tenant(addr: SocketAddr, admin_tok: &str, slug: &str) -> String {
    let (st, tenant) = http_json(
        addr,
        "POST",
        "/api/v1/tenants",
        Some(admin_tok),
        Some(&json!({"slug": slug, "name": slug})),
    )
    .await;
    assert_eq!(st, 201, "{tenant}");
    tenant["id"].as_str().expect("tenant id").to_owned()
}

/// Creates a user holding one `(role, scope_type, scope_id)` grant and returns its token.
async fn user_token(
    addr: SocketAddr,
    admin_tok: &str,
    username: &str,
    grant: (&str, &str, &str),
) -> String {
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
    let (role, scope_type, scope_id) = grant;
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
    let (st, sess) = http_json(
        addr,
        "POST",
        &format!("/api/v1/users/{uid}/sessions"),
        Some(admin_tok),
        None,
    )
    .await;
    assert_eq!(st, 201);
    sess["token"].as_str().expect("token").to_owned()
}

fn b64(value: &Value, field: &str) -> Vec<u8> {
    BASE64
        .decode(value[field].as_str().expect("base64 field"))
        .expect("valid base64")
}

/// Verifies the PQC seal of a qualification response against the Hub compliance key.
fn assert_sealed(report: &Value, key: &CompositeVerifyingKey) -> Vec<u8> {
    let pdf = b64(report, "pdf_base64");
    assert!(pdf.starts_with(b"%PDF-"), "report must be a PDF");
    assert_eq!(
        report["pdf_sha512"].as_str().expect("pdf_sha512"),
        compute_content_hash(&pdf).to_string()
    );
    let signature = CompositeSignature::from_bytes(b64(report, "signature_base64"))
        .expect("composite signature");
    SealedComplianceReport::from_parts(pdf.clone(), signature)
        .verify(key)
        .expect("report seal must verify under Domain::ComplianceReport");
    pdf
}

/// Asserts the run archived its PDF and JSON evidence to the WORM outbox as compliance reports.
async fn assert_archived(hub: &TestHub, report: &Value, tenant_id: &str, pdf: &[u8]) {
    let client = hub.sql().await;
    let run_id = report["run_id"].as_str().expect("run_id");
    let rows = client
        .query(
            "SELECT artifact_kind, tenant_id, content_type, payload, s3_object_key, status
             FROM s3_archive_outbox WHERE reference_id = $1 ORDER BY content_type",
            &[&run_id],
        )
        .await
        .expect("query outbox");
    assert_eq!(rows.len(), 2, "PDF and JSON evidence are archived");
    for row in &rows {
        assert_eq!(row.get::<_, String>(0), "COMPLIANCE_REPORT");
        assert_eq!(row.get::<_, String>(1), tenant_id);
        assert_eq!(row.get::<_, String>(5), "PENDING");
        assert!(
            row.get::<_, String>(4)
                .starts_with(&format!("tenants/{tenant_id}/compliance/qualification/"))
        );
    }
    assert_eq!(rows[0].get::<_, String>(2), "application/json");
    assert_eq!(rows[1].get::<_, String>(2), "application/pdf");
    assert_eq!(rows[1].get::<_, Vec<u8>>(3), pdf);
    let evidence: Value =
        serde_json::from_slice(&rows[0].get::<_, Vec<u8>>(3)).expect("JSON evidence");
    assert_eq!(evidence["run_id"], json!(run_id));
    assert_eq!(evidence["pdf_sha512"], report["pdf_sha512"]);
    assert_eq!(evidence["signature_base64"], report["signature_base64"]);
}

/// Counts the rows of every table in the public schema.
async fn table_row_counts(hub: &TestHub) -> BTreeMap<String, i64> {
    let client = hub.sql().await;
    let tables = client
        .query(
            "SELECT table_name::TEXT FROM information_schema.tables
             WHERE table_schema = 'public' AND table_type = 'BASE TABLE'",
            &[],
        )
        .await
        .expect("list tables");
    let mut counts = BTreeMap::new();
    for row in tables {
        let name: String = row.get(0);
        let count: i64 = client
            .query_one(&format!("SELECT COUNT(*) FROM \"{name}\""), &[])
            .await
            .expect("count rows")
            .get(0);
        counts.insert(name, count);
    }
    counts
}

#[tokio::test]
async fn qualification_routes_require_authentication_and_rbac() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;
    let tenant_id = create_tenant(addr, &admin_tok, "rbac-pharma").await;
    let other_tenant = create_tenant(addr, &admin_tok, "rbac-other").await;
    let body = json!({"tenant_id": tenant_id});

    for path in [IQ_PATH, OQ_PATH] {
        let (st, _) = http_json(addr, "POST", path, None, Some(&body)).await;
        assert_eq!(st, 401, "{path} without a token");
    }
    let (st, _) = http_json(addr, "GET", SBOM_PATH, None, None).await;
    assert_eq!(st, 401);
    let (st, _) = http_json(addr, "POST", SBOM_VERIFY_PATH, None, Some(&json!({}))).await;
    assert_eq!(st, 401);

    let operator = user_token(addr, &admin_tok, "op", ("OPERATOR", "GLOBAL", "*")).await;
    let designer = user_token(addr, &admin_tok, "designer", ("DESIGNER", "GLOBAL", "*")).await;
    let other_qa = user_token(
        addr,
        &admin_tok,
        "qa-other",
        ("QUALITY_APPROVER", "TENANT", &other_tenant),
    )
    .await;
    for tok in [&operator, &designer, &other_qa] {
        for path in [IQ_PATH, OQ_PATH] {
            let (st, resp) = http_json(addr, "POST", path, Some(tok), Some(&body)).await;
            assert_eq!(st, 403, "{path}: {resp}");
        }
    }
    for tok in [&operator, &designer] {
        let (st, _) = http_json(addr, "GET", SBOM_PATH, Some(tok), None).await;
        assert_eq!(st, 403);
    }

    let qa = user_token(addr, &admin_tok, "qa", ("QUALITY_APPROVER", "GLOBAL", "*")).await;
    let (st, resp) = http_json(
        addr,
        "POST",
        IQ_PATH,
        Some(&qa),
        Some(&json!({"tenant_id": "tenant-missing"})),
    )
    .await;
    assert_eq!(st, 404, "{resp}");

    hub.shutdown().await;
}

#[tokio::test]
async fn iq_flags_unsigned_build_and_archives_sealed_report() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;
    let tenant_id = create_tenant(addr, &admin_tok, "iq-pharma").await;
    let qa = user_token(
        addr,
        &admin_tok,
        "qa-iq",
        ("QUALITY_APPROVER", "TENANT", &tenant_id),
    )
    .await;

    let started = Instant::now();
    let (st, resp) = http_json(
        addr,
        "POST",
        IQ_PATH,
        Some(&qa),
        Some(&json!({"tenant_id": tenant_id})),
    )
    .await;
    assert_eq!(st, 200, "{resp}");
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "IQ must finish under 30 s"
    );

    let iq = &resp["qualification"];
    let ids: Vec<&str> = iq["probes"]
        .as_array()
        .expect("probes")
        .iter()
        .map(|p| p["id"].as_str().expect("probe id"))
        .collect();
    let expected: Vec<String> = (1..=10).map(|n| format!("IQ-{n:02}")).collect();
    assert_eq!(ids, expected);
    assert_eq!(iq["probes"][1]["status"], json!("SKIPPED_DEV_UNSIGNED"));
    assert_eq!(iq["non_production"], json!(true));
    assert_eq!(iq["environment"], json!("NON-PRODUCTION"));
    let binary_detail = iq["probes"][0]["detail"].as_str().expect("IQ-01 detail");
    assert!(binary_detail.starts_with("sha512="), "{binary_detail}");
    assert_eq!(
        iq["probes"][6]["status"],
        json!("PASS"),
        "{}",
        iq["probes"][6]
    );
    for index in [7, 8, 9] {
        assert_eq!(
            iq["probes"][index]["status"],
            json!("PASS"),
            "{}",
            iq["probes"][index]
        );
    }

    let report = &resp["report"];
    assert_eq!(report["key_id"], json!(hub.store.compliance_key_id()));
    let pdf = assert_sealed(report, &hub.store.compliance_verifying_key());
    assert_archived(&hub, report, &tenant_id, &pdf).await;

    hub.shutdown().await;
}

fn probe_status(resp: &Value, id: &str) -> Value {
    resp["qualification"]["probes"]
        .as_array()
        .expect("probes")
        .iter()
        .find(|p| p["id"] == json!(id))
        .unwrap_or_else(|| panic!("probe {id} missing"))["status"]
        .clone()
}

#[tokio::test]
async fn iq_fails_on_failed_worm_uploads_and_leaderless_raft_clusters() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;
    let tenant_id = create_tenant(addr, &admin_tok, "iq-degraded").await;
    let qa = user_token(
        addr,
        &admin_tok,
        "qa-degraded",
        ("QUALITY_APPROVER", "GLOBAL", "*"),
    )
    .await;
    let body = json!({"tenant_id": tenant_id});

    let (st, first) = http_json(addr, "POST", IQ_PATH, Some(&qa), Some(&body)).await;
    assert_eq!(st, 200, "{first}");
    let outbox_id = first["report"]["outbox_ids"][0]
        .as_str()
        .expect("outbox id")
        .to_owned();

    let db = hub.sql().await;
    db.execute(
        "UPDATE s3_archive_outbox SET status = 'FAILED', last_error = 'bucket unreachable' \
         WHERE id = $1",
        &[&outbox_id],
    )
    .await
    .expect("mark outbox row failed");
    // The cursor references an Edge node row; replica mode skips the FK so the test
    // seeds only the heartbeat state the probe reads.
    db.batch_execute(
        "BEGIN;
         SET LOCAL session_replication_role = replica;
         INSERT INTO edge_sync_cursors (edge_node_id, updated_at, raft_role, raft_term, \
                                        raft_leader_id, raft_voter_count)
         VALUES ('edge-ha-1', '2026-12-11T00:00:00Z', 'FOLLOWER', 4, NULL, 3);
         COMMIT;",
    )
    .await
    .expect("seed leaderless Raft heartbeat");

    let (st, second) = http_json(addr, "POST", IQ_PATH, Some(&qa), Some(&body)).await;
    assert_eq!(st, 200, "{second}");
    assert_eq!(probe_status(&second, "IQ-08"), json!("FAIL"));
    assert_eq!(probe_status(&second, "IQ-09"), json!("FAIL"));
    // The outbox counters say nothing about the bucket's retention mode.
    let worm_detail = probe(&second, "IQ-08")["detail"]
        .as_str()
        .expect("IQ-08 detail")
        .to_owned();
    assert!(!worm_detail.contains("COMPLIANCE"), "{worm_detail}");

    hub.shutdown().await;
}

fn probe(resp: &Value, id: &str) -> Value {
    resp["qualification"]["probes"]
        .as_array()
        .expect("probes")
        .iter()
        .find(|p| p["id"] == json!(id))
        .unwrap_or_else(|| panic!("probe {id} missing"))
        .clone()
}

#[tokio::test]
async fn iq_fails_when_the_stored_compliance_seed_is_not_the_one_the_hub_decrypted() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;
    let tenant_id = create_tenant(addr, &admin_tok, "iq-key").await;
    let qa = user_token(
        addr,
        &admin_tok,
        "qa-key",
        ("QUALITY_APPROVER", "GLOBAL", "*"),
    )
    .await;
    let body = json!({"tenant_id": tenant_id});

    let (st, first) = http_json(addr, "POST", IQ_PATH, Some(&qa), Some(&body)).await;
    assert_eq!(st, 200, "{first}");
    assert_eq!(
        probe_status(&first, "IQ-07"),
        json!("PASS"),
        "{}",
        probe(&first, "IQ-07")
    );

    // Same length and nonce, different bytes: the row no longer holds the sealed seed this
    // Hub decrypted under its master key, so nothing proves it decrypts.
    let db = hub.sql().await;
    let replaced = db
        .execute(
            "UPDATE hub_compliance_keys SET seed_ciphertext = $1 WHERE status = 'ACTIVE'",
            &[&vec![0_u8; 80]],
        )
        .await
        .expect("replace sealed seed");
    assert_eq!(replaced, 1);

    let (st, second) = http_json(addr, "POST", IQ_PATH, Some(&qa), Some(&body)).await;
    assert_eq!(st, 200, "{second}");
    assert_eq!(
        probe_status(&second, "IQ-07"),
        json!("FAIL"),
        "{}",
        probe(&second, "IQ-07")
    );

    hub.shutdown().await;
}

#[tokio::test]
async fn oq_runs_45_sandboxed_checks_without_touching_production_rows() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;
    let tenant_id = create_tenant(addr, &admin_tok, "oq-pharma").await;
    let qa = user_token(
        addr,
        &admin_tok,
        "qa-oq",
        ("QUALITY_APPROVER", "GLOBAL", "*"),
    )
    .await;

    let before = table_row_counts(&hub).await;
    let (st, resp) = http_json(
        addr,
        "POST",
        OQ_PATH,
        Some(&qa),
        Some(&json!({"tenant_id": tenant_id})),
    )
    .await;
    assert_eq!(st, 200, "{resp}");
    let after = table_row_counts(&hub).await;

    let oq = &resp["qualification"];
    let checks = oq["checks"].as_array().expect("checks");
    assert_eq!(checks.len(), OQ_CHECK_COUNT);
    for check in checks {
        assert_eq!(check["passed"], json!(true), "{check}");
    }
    assert_eq!(oq["passed"], json!(true));

    for (table, count) in &before {
        let expected = if table == "s3_archive_outbox" {
            count + 2
        } else {
            *count
        };
        assert_eq!(after[table], expected, "row count of `{table}`");
    }

    let report = &resp["report"];
    let pdf = assert_sealed(report, &hub.store.compliance_verifying_key());
    assert_archived(&hub, report, &tenant_id, &pdf).await;

    hub.shutdown().await;
}

#[tokio::test]
async fn sbom_export_verifies_offline_and_rejects_tampering() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;
    let auditor = user_token(addr, &admin_tok, "auditor", ("AUDITOR", "GLOBAL", "*")).await;

    let (st, export) = http_json(addr, "GET", SBOM_PATH, Some(&auditor), None).await;
    assert_eq!(st, 200, "{export}");
    let sbom = b64(&export, "sbom_base64");
    let envelope = b64(&export, "envelope_base64");
    let key = CompositeVerifyingKey::from_bytes(b64(&export, "verifying_key_base64"))
        .expect("SBOM verifying key");
    assert_eq!(
        export["sbom_sha512"].as_str().expect("sbom_sha512"),
        compute_content_hash(&sbom).to_string()
    );
    let cyclonedx: Value = serde_json::from_slice(&sbom).expect("CycloneDX JSON");
    assert_eq!(cyclonedx["bomFormat"], json!("CycloneDX"));
    assert_eq!(cyclonedx["specVersion"], json!("1.6"));
    assert!(verify_sbom(&sbom, &envelope, &key).is_valid());

    let bundle = |sbom: &[u8], envelope: &[u8]| {
        json!({
            "sbom_base64": BASE64.encode(sbom),
            "envelope_base64": BASE64.encode(envelope),
        })
    };
    let (st, verdict) = http_json(
        addr,
        "POST",
        SBOM_VERIFY_PATH,
        Some(&auditor),
        Some(&bundle(&sbom, &envelope)),
    )
    .await;
    assert_eq!(st, 200, "{verdict}");
    assert_eq!(verdict["valid"], json!(true));

    let mut tampered_sbom = sbom.clone();
    let mid = tampered_sbom.len() / 2;
    tampered_sbom[mid] ^= 0x01;
    let mut tampered_envelope = envelope.clone();
    let last = tampered_envelope.len() - 1;
    tampered_envelope[last] ^= 0x01;
    for body in [
        bundle(&tampered_sbom, &envelope),
        bundle(&sbom, &tampered_envelope),
    ] {
        let (st, verdict) =
            http_json(addr, "POST", SBOM_VERIFY_PATH, Some(&auditor), Some(&body)).await;
        assert_eq!(st, 422, "{verdict}");
        assert_eq!(verdict["valid"], json!(false));
    }

    let (st, _) = http_json(
        addr,
        "POST",
        SBOM_VERIFY_PATH,
        Some(&auditor),
        Some(&json!({"sbom_base64": "%%%", "envelope_base64": ""})),
    )
    .await;
    assert_eq!(st, 400);

    hub.shutdown().await;
}
