//! End-to-end integration tests for `zetik-hub` against real ephemeral PostgreSQL 17 databases.

#![expect(
    clippy::expect_used,
    reason = "integration tests assert setup and HTTP contract invariants with expect"
)]

use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_postgres::NoTls;
use zetik_crypto::{
    AUDIT_HASH_LEN, AuditChainEntry, AuditHash, compute_content_hash, verify_audit_chain,
};
use zetik_hub::{
    AuditLedgerEntry, AuthSessionToken, HUB_MIGRATIONS, HealthResponse, HubConfig, HubServer,
    HubServerHandle, HubStore, PgTlsMode,
};

const DEFAULT_PG17_URL: &str = "postgres://zetik:zetik@127.0.0.1:55432/zetik";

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
        let db_name = format!("zetik_hub_test_{suffix}");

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
    handle: HubServerHandle,
}

impl TestHub {
    async fn start(max_body_bytes: Option<usize>) -> Self {
        let db = EphemeralDb::create().await;
        let mut cfg = HubConfig::new(&db.db_url);
        cfg.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        cfg.pg_tls_mode = PgTlsMode::Prefer;
        cfg.ca_master_key = Some([0x2D_u8; 32]);
        if let Some(cap) = max_body_bytes {
            cfg.max_request_body_bytes = cap;
        }
        let store = HubStore::connect(&cfg)
            .await
            .expect("HubStore should connect and apply embedded PG17 migrations");
        let handle = HubServer::bind(&cfg, store)
            .await
            .expect("HubServer should bind ephemeral loopback port");
        Self { db, handle }
    }

    fn addr(&self) -> SocketAddr {
        self.handle.local_addr()
    }

    async fn shutdown(self) {
        self.handle.shutdown().await;
        self.db.drop_db().await;
    }
}

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&str>,
) -> (u16, String) {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to test HubServer");

    let payload = body.unwrap_or("");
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
    req.push_str(payload);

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
    let status_line = head.lines().next().expect("HTTP status line");
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("HTTP status code token")
        .parse()
        .expect("numeric HTTP status code");
    (status_code, resp_body.to_owned())
}

async fn http_json(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (u16, Value) {
    let serialized = body.map(Value::to_string);
    let (status, resp_body) = http_request(addr, method, path, bearer, serialized.as_deref()).await;
    let parsed = if resp_body.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&resp_body).unwrap_or(Value::String(resp_body))
    };
    (status, parsed)
}

async fn bootstrap_and_login(addr: SocketAddr, username: &str, password: &str) -> String {
    let (bs, _) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/bootstrap",
        None,
        Some(&json!({"username": username, "password": password})),
    )
    .await;
    assert_eq!(bs, 201);
    let (st, login_val) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/login",
        None,
        Some(&json!({"username": username, "password": password})),
    )
    .await;
    assert_eq!(st, 200);
    login_val["token"].as_str().expect("admin token").to_owned()
}

async fn create_scoped_user_token(
    addr: SocketAddr,
    admin_tok: &str,
    username: &str,
    role: &str,
    scope_type: &str,
    scope_id: &str,
) -> String {
    create_scoped_user(addr, admin_tok, username, role, scope_type, scope_id)
        .await
        .1
}

/// Creates a user with one scoped role and returns `(user_id, session_token)`.
async fn create_scoped_user(
    addr: SocketAddr,
    admin_tok: &str,
    username: &str,
    role: &str,
    scope_type: &str,
    scope_id: &str,
) -> (String, String) {
    let (st, user) = http_json(
        addr,
        "POST",
        "/api/v1/users",
        Some(admin_tok),
        Some(&json!({"username": username, "display_name": username})),
    )
    .await;
    assert_eq!(st, 201);
    let uid = user["id"].as_str().expect("uid").to_owned();
    let (st, _) = http_json(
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
    assert_eq!(st, 201);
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

/// Sets a compliance PIN for `user_id` and returns a local step-up token for `target_state`.
async fn local_reauth_token(
    addr: SocketAddr,
    admin_tok: &str,
    user_id: &str,
    user_tok: &str,
    commit_id: &str,
    target_state: &str,
) -> String {
    let pin = "QaPin#2026-secure";
    let (st, _) = http_json(
        addr,
        "PUT",
        &format!("/api/v1/users/{user_id}/compliance-pin"),
        Some(admin_tok),
        Some(&json!({"pin": pin})),
    )
    .await;
    assert_eq!(st, 204);
    let (st, tok) = http_json(
        addr,
        "POST",
        "/api/v1/reauth/local",
        Some(user_tok),
        Some(&json!({
            "commit_id": commit_id,
            "target_kind": "TEMPLATE_COMMIT",
            "target_state": target_state,
            "password": pin
        })),
    )
    .await;
    assert_eq!(st, 200, "{tok}");
    tok["reauth_token"]
        .as_str()
        .expect("reauth token")
        .to_owned()
}

fn decode_hex_64(hex: &str) -> [u8; AUDIT_HASH_LEN] {
    assert_eq!(hex.len(), AUDIT_HASH_LEN * 2);
    let mut out = [0_u8; AUDIT_HASH_LEN];
    for (i, slot) in out.iter_mut().enumerate() {
        let pair = &hex[i * 2..i * 2 + 2];
        *slot = u8::from_str_radix(pair, 16).expect("valid hex byte");
    }
    out
}

#[tokio::test]
async fn hub_bootstrap_migrations_healthz_and_append_only_ledger() {
    let hub = TestHub::start(None).await;

    let (status, body) = http_json(hub.addr(), "GET", "/healthz", None, None).await;
    assert_eq!(status, 200);
    let health: HealthResponse = serde_json::from_value(body).expect("parse healthz");
    assert_eq!(health.status, "ok");
    let expected_versions: Vec<u32> = HUB_MIGRATIONS.iter().map(|m| m.version).collect();
    assert_eq!(health.migrations, expected_versions);

    let _tok = bootstrap_and_login(
        hub.addr(),
        "root-breakglass",
        "StrongBreakGlassPassword!2026",
    )
    .await;

    let (pg_client, conn) = tokio_postgres::connect(&hub.db.db_url, NoTls)
        .await
        .expect("connect to test db");
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let update_err = pg_client
        .execute(
            "UPDATE print_ledger SET event_type = 'TAMPERED' WHERE seq_no = 1",
            &[],
        )
        .await;
    assert!(
        update_err.is_err(),
        "PG17 trigger must reject UPDATE on print_ledger"
    );
    let delete_err = pg_client
        .execute("DELETE FROM print_ledger WHERE seq_no = 1", &[])
        .await;
    assert!(
        delete_err.is_err(),
        "PG17 trigger must reject DELETE on print_ledger"
    );

    hub.shutdown().await;
}

#[tokio::test]
async fn break_glass_bootstrap_login_rotate_and_verified_audit_chain() {
    let hub = TestHub::start(None).await;
    let addr = hub.addr();

    let (s1, _) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/bootstrap",
        None,
        Some(&json!({"username": "emergency-admin", "password": "InitialPassword#2026"})),
    )
    .await;
    assert_eq!(s1, 201);

    let (s_dup, _) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/bootstrap",
        None,
        Some(&json!({"username": "emergency-admin-2", "password": "AnotherPassword#2026"})),
    )
    .await;
    assert_eq!(s_dup, 409);

    let (s_bad, _) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/login",
        None,
        Some(&json!({"username": "emergency-admin", "password": "WrongPassword#2026"})),
    )
    .await;
    assert_eq!(s_bad, 401);

    let (s_ok, login_val) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/login",
        None,
        Some(&json!({"username": "emergency-admin", "password": "InitialPassword#2026"})),
    )
    .await;
    assert_eq!(s_ok, 200);
    let session1: AuthSessionToken = serde_json::from_value(login_val).expect("parse session");
    assert!(session1.is_break_glass);

    let (s_rot, rot_val) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/rotate",
        Some(&session1.token),
        Some(&json!({
            "current_password": "InitialPassword#2026",
            "new_password": "RotatedPassword#2026!"
        })),
    )
    .await;
    assert_eq!(s_rot, 200);
    let session2: AuthSessionToken = serde_json::from_value(rot_val).expect("parse rotated token");

    let (s_old_tok, _) = http_json(
        addr,
        "GET",
        "/api/v1/audit/ledger",
        Some(&session1.token),
        None,
    )
    .await;
    assert_eq!(s_old_tok, 401);

    let (s_old_pw, _) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/login",
        None,
        Some(&json!({"username": "emergency-admin", "password": "InitialPassword#2026"})),
    )
    .await;
    assert_eq!(s_old_pw, 401);

    let (s_led, led_val) = http_json(
        addr,
        "GET",
        "/api/v1/audit/ledger",
        Some(&session2.token),
        None,
    )
    .await;
    assert_eq!(s_led, 200);
    let entries: Vec<AuditLedgerEntry> = serde_json::from_value(led_val).expect("parse ledger");
    let event_types: Vec<&str> = entries.iter().map(|e| e.event_type.as_str()).collect();
    assert!(event_types.contains(&"BREAK_GLASS_BOOTSTRAPPED"));
    assert!(event_types.contains(&"BREAK_GLASS_LOGIN_FAILED"));
    assert!(event_types.contains(&"BREAK_GLASS_LOGIN_SUCCEEDED"));
    assert!(event_types.contains(&"BREAK_GLASS_CREDENTIAL_ROTATED"));

    let chain_entries: Vec<AuditChainEntry<'_>> = entries
        .iter()
        .map(|e| AuditChainEntry {
            seq_no: u64::try_from(e.seq_no).expect("positive seq_no"),
            prev_hash: AuditHash::from_bytes(decode_hex_64(&e.prev_entry_hash_hex)),
            payload: e.payload_json.as_bytes(),
            entry_hash: AuditHash::from_bytes(decode_hex_64(&e.entry_hash_hex)),
        })
        .collect();
    verify_audit_chain(&AuditHash::GENESIS, 1, &chain_entries)
        .expect("central audit ledger SHA-512 chain must verify cleanly");

    hub.shutdown().await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end HTTP test covering tenant/site/line/node/pool hierarchy and RBAC isolation"
)]
async fn org_hierarchy_crud_and_cross_site_cross_line_rbac_denial() {
    let hub = TestHub::start(None).await;
    let addr = hub.addr();
    let admin_tok = bootstrap_and_login(addr, "bg-admin", "BreakGlassSecret#2026").await;

    let (st, ten) = http_json(
        addr,
        "POST",
        "/api/v1/tenants",
        Some(&admin_tok),
        Some(&json!({"slug": "acme-pharma", "name": "Acme Pharma"})),
    )
    .await;
    assert_eq!(st, 201);
    let tenant_id = ten["id"].as_str().expect("tenant id").to_owned();

    let (_, lyon) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin_tok),
        Some(&json!({"slug": "lyon", "name": "Lyon Plant", "timezone": "Europe/Paris"})),
    )
    .await;
    let lyon_id = lyon["id"].as_str().expect("lyon id").to_owned();

    let (_, basel) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin_tok),
        Some(&json!({"slug": "basel", "name": "Basel Plant", "timezone": "Europe/Zurich"})),
    )
    .await;
    let basel_id = basel["id"].as_str().expect("basel id").to_owned();

    let (_, first_line) = http_json(
        addr,
        "POST",
        &format!("/api/v1/sites/{lyon_id}/lines"),
        Some(&admin_tok),
        Some(&json!({"slug": "line-1", "name": "Packaging Line 1"})),
    )
    .await;
    let first_line_id = first_line["id"].as_str().expect("first line id").to_owned();

    let (_, second_line) = http_json(
        addr,
        "POST",
        &format!("/api/v1/sites/{lyon_id}/lines"),
        Some(&admin_tok),
        Some(&json!({"slug": "line-2", "name": "Packaging Line 2"})),
    )
    .await;
    let second_line_id = second_line["id"]
        .as_str()
        .expect("second line id")
        .to_owned();

    let (st, node) = http_json(
        addr,
        "POST",
        &format!("/api/v1/sites/{lyon_id}/edge-nodes"),
        Some(&admin_tok),
        Some(&json!({
            "line_id": first_line_id,
            "hostname": "edge-lyon-01.local",
            "display_name": "Lyon Edge 01"
        })),
    )
    .await;
    assert_eq!(st, 201);
    let node_id = node["id"].as_str().expect("node id").to_owned();

    let (st, pool) = http_json(
        addr,
        "POST",
        &format!("/api/v1/sites/{lyon_id}/printer-pools"),
        Some(&admin_tok),
        Some(&json!({
            "line_id": first_line_id,
            "edge_node_id": node_id,
            "name": "Zebra Line 1 Pool",
            "failover_policy": "ACTIVE_STANDBY",
            "max_in_flight": 4
        })),
    )
    .await;
    assert_eq!(st, 201);
    let pool_id = pool["id"].as_str().expect("pool id").to_owned();

    // SITE_ADMIN on Lyon inherits downward to lines/pools in Lyon, denied on Basel.
    let alice_tok = create_scoped_user_token(
        addr,
        &admin_tok,
        "alice-lyon",
        "SITE_ADMIN",
        "SITE",
        &lyon_id,
    )
    .await;

    let (st, _) = http_json(
        addr,
        "PATCH",
        &format!("/api/v1/lines/{first_line_id}"),
        Some(&alice_tok),
        Some(&json!({"name": "Packaging Line 1 Updated"})),
    )
    .await;
    assert_eq!(st, 200);
    let (st, _) = http_json(
        addr,
        "PATCH",
        &format!("/api/v1/printer-pools/{pool_id}"),
        Some(&alice_tok),
        Some(&json!({"max_in_flight": 8})),
    )
    .await;
    assert_eq!(st, 200);
    let (st, _) = http_json(
        addr,
        "GET",
        &format!("/api/v1/sites/{basel_id}"),
        Some(&alice_tok),
        None,
    )
    .await;
    assert_eq!(st, 403);

    // OPERATOR on first_line can read first_line, denied on second_line.
    let bob_tok = create_scoped_user_token(
        addr,
        &admin_tok,
        "bob-op",
        "OPERATOR",
        "LINE",
        &first_line_id,
    )
    .await;
    let (st, _) = http_json(
        addr,
        "GET",
        &format!("/api/v1/lines/{first_line_id}"),
        Some(&bob_tok),
        None,
    )
    .await;
    assert_eq!(st, 200);
    let (st, _) = http_json(
        addr,
        "GET",
        &format!("/api/v1/lines/{second_line_id}"),
        Some(&bob_tok),
        None,
    )
    .await;
    assert_eq!(st, 403);

    hub.shutdown().await;
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end HTTP test verifying all 7 roles and cross-site approval blocking"
)]
async fn template_approval_requires_quality_approver_within_scope() {
    let hub = TestHub::start(None).await;
    let addr = hub.addr();
    let admin_tok = bootstrap_and_login(addr, "bg-admin", "BreakGlassSecret#2026").await;

    let (_, ten) = http_json(
        addr,
        "POST",
        "/api/v1/tenants",
        Some(&admin_tok),
        Some(&json!({"slug": "medtech", "name": "MedTech Corp"})),
    )
    .await;
    let tenant_id = ten["id"].as_str().expect("tenant id").to_owned();

    let (_, primary_site) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin_tok),
        Some(&json!({"slug": "site-a", "name": "Site A"})),
    )
    .await;
    let primary_site_id = primary_site["id"]
        .as_str()
        .expect("primary site")
        .to_owned();

    let (_, remote_site) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin_tok),
        Some(&json!({"slug": "site-b", "name": "Site B"})),
    )
    .await;
    let remote_site_id = remote_site["id"].as_str().expect("remote site").to_owned();

    let designer_tok = create_scoped_user_token(
        addr,
        &admin_tok,
        "designer",
        "DESIGNER",
        "SITE",
        &primary_site_id,
    )
    .await;
    let site_admin_tok = create_scoped_user_token(
        addr,
        &admin_tok,
        "site_admin",
        "SITE_ADMIN",
        "SITE",
        &primary_site_id,
    )
    .await;
    let supervisor_tok = create_scoped_user_token(
        addr,
        &admin_tok,
        "supervisor",
        "SUPERVISOR",
        "SITE",
        &primary_site_id,
    )
    .await;
    let operator_tok = create_scoped_user_token(
        addr,
        &admin_tok,
        "operator",
        "OPERATOR",
        "SITE",
        &primary_site_id,
    )
    .await;
    let auditor_tok = create_scoped_user_token(
        addr,
        &admin_tok,
        "auditor",
        "AUDITOR",
        "SITE",
        &primary_site_id,
    )
    .await;
    let wrong_site_qa_tok = create_scoped_user_token(
        addr,
        &admin_tok,
        "qa_site_b",
        "QUALITY_APPROVER",
        "SITE",
        &remote_site_id,
    )
    .await;
    let (right_qa_id, right_qa_tok) = create_scoped_user(
        addr,
        &admin_tok,
        "qa_tenant",
        "QUALITY_APPROVER",
        "TENANT",
        &tenant_id,
    )
    .await;

    let (st, tpl) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/templates"),
        Some(&designer_tok),
        Some(
            &json!({"site_id": primary_site_id, "slug": "udi-label", "name": "UDI Medical Label"}),
        ),
    )
    .await;
    assert_eq!(st, 201);
    let tpl_id = tpl["id"].as_str().expect("tpl id").to_owned();

    let ir_payload = r#"{"schema":"zetik.ir.v1","width_um":100000,"height_um":50000}"#;
    let expected_sha512 = compute_content_hash(ir_payload.as_bytes()).to_string();
    let (st, commit) = http_json(
        addr,
        "POST",
        &format!("/api/v1/templates/{tpl_id}/commits"),
        Some(&designer_tok),
        Some(&json!({"ir_payload": ir_payload, "commit_message": "Initial UDI layout"})),
    )
    .await;
    assert_eq!(st, 201);
    assert_eq!(
        commit["content_hash_hex"].as_str(),
        Some(expected_sha512.as_str())
    );
    let commit_id = commit["id"].as_str().expect("commit id").to_owned();

    let (st, submitted) = http_json(
        addr,
        "POST",
        &format!("/api/v1/template-commits/{commit_id}/transition"),
        Some(&designer_tok),
        Some(&json!({"target_state": "QA_REVIEW"})),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(submitted["lifecycle_state"].as_str(), Some("QA_REVIEW"));

    for (label, tok) in [
        ("DESIGNER", &designer_tok),
        ("SITE_ADMIN", &site_admin_tok),
        ("SUPER_ADMIN", &admin_tok),
        ("SUPERVISOR", &supervisor_tok),
        ("OPERATOR", &operator_tok),
        ("AUDITOR", &auditor_tok),
        ("QUALITY_APPROVER on remote site", &wrong_site_qa_tok),
    ] {
        let (st, _) = http_json(
            addr,
            "POST",
            &format!("/api/v1/template-commits/{commit_id}/transition"),
            Some(tok),
            Some(&json!({"target_state": "APPROVED_PROD", "reason": "attempt"})),
        )
        .await;
        assert_eq!(st, 403, "{label} must receive 403 Forbidden");
    }

    let approve_tok = local_reauth_token(
        addr,
        &admin_tok,
        &right_qa_id,
        &right_qa_tok,
        &commit_id,
        "APPROVED_PROD",
    )
    .await;
    let (st, approved) = http_json(
        addr,
        "POST",
        &format!("/api/v1/template-commits/{commit_id}/transition"),
        Some(&right_qa_tok),
        Some(&json!({
            "target_state": "APPROVED_PROD",
            "reason": "OQ protocol verified",
            "signature_meaning": "APPROVED_FOR_PRODUCTION",
            "reauth_token": approve_tok
        })),
    )
    .await;
    assert_eq!(st, 200, "{approved}");
    assert_eq!(approved["lifecycle_state"].as_str(), Some("APPROVED_PROD"));

    let retire_tok = local_reauth_token(
        addr,
        &admin_tok,
        &right_qa_id,
        &right_qa_tok,
        &commit_id,
        "RETIRED",
    )
    .await;
    let (st, retired) = http_json(
        addr,
        "POST",
        &format!("/api/v1/template-commits/{commit_id}/transition"),
        Some(&right_qa_tok),
        Some(&json!({
            "target_state": "RETIRED",
            "reason": "Superseded by revision B",
            "signature_meaning": "RETIRED_OBSOLETE",
            "reauth_token": retire_tok
        })),
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(retired["lifecycle_state"].as_str(), Some("RETIRED"));

    hub.shutdown().await;
}

#[tokio::test]
async fn oversized_request_body_rejected_with_413() {
    let cap = 256_usize;
    let hub = TestHub::start(Some(cap)).await;

    let oversized_body = "x".repeat(cap + 1);
    let (status, _) = http_request(
        hub.addr(),
        "POST",
        "/api/v1/auth/break-glass/bootstrap",
        None,
        Some(&oversized_body),
    )
    .await;
    assert_eq!(status, 413);

    hub.shutdown().await;
}
