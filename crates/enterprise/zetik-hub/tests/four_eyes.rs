//! Four-Eyes compliance workflow integration tests against real ephemeral PostgreSQL 17
//! databases: separation of duties, transitive fragment gating, step-up re-authentication
//! tokens, PQC-signed approval manifests, and the compliance payload and diff endpoints.

#![expect(
    clippy::expect_used,
    reason = "integration tests assert setup and HTTP contract invariants with expect"
)]
#![expect(
    clippy::too_many_lines,
    reason = "end-to-end Four-Eyes lifecycle tests exercise multi-step flows sequentially"
)]

use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio_postgres::NoTls;
use zetik_compliance::{
    ApprovalDecision, ApprovalTargetKind, ReauthMethod, SignatureMeaning, SignedApprovalManifest,
};
use zetik_crypto::{CompositeSignature, CompositeVerifyingKey, compute_content_hash};
use zetik_hub::{
    CreateFragmentCommitRequest, CreateFragmentRequest, HUB_MIGRATIONS, HubConfig, HubServer,
    HubServerHandle, HubStore, MAX_REAUTH_FAILURES, PgTlsMode, REAUTH_LOCKOUT_SECS,
    REAUTH_TOKEN_TTL_SECS,
};

const DEFAULT_PG17_URL: &str = "postgres://zetik:zetik@127.0.0.1:55432/zetik";
const MASTER_KEY: [u8; 32] = [0x5A_u8; 32];
const QA_PIN: &str = "QaPin#2026-four-eyes";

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
        let db_name = format!("zetik_hub_four_eyes_{suffix}");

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

async fn set_pin(addr: SocketAddr, admin_tok: &str, user_id: &str) {
    let (st, body) = http_json(
        addr,
        "PUT",
        &format!("/api/v1/users/{user_id}/compliance-pin"),
        Some(admin_tok),
        Some(&json!({"pin": QA_PIN})),
    )
    .await;
    assert_eq!(st, 204, "{body}");
}

/// Completes a local PIN step-up and returns the HTTP status and body.
async fn reauth(
    addr: SocketAddr,
    user_tok: &str,
    commit_id: &str,
    kind: &str,
    state: &str,
    pin: &str,
) -> (u16, Value) {
    http_json(
        addr,
        "POST",
        "/api/v1/reauth/local",
        Some(user_tok),
        Some(&json!({
            "commit_id": commit_id,
            "target_kind": kind,
            "target_state": state,
            "password": pin
        })),
    )
    .await
}

async fn reauth_token(
    addr: SocketAddr,
    user_tok: &str,
    commit_id: &str,
    kind: &str,
    state: &str,
) -> String {
    let (st, body) = reauth(addr, user_tok, commit_id, kind, state, QA_PIN).await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["reauth_method"], json!("LOCAL_COMPLIANCE"));
    body["reauth_token"]
        .as_str()
        .expect("reauth_token")
        .to_owned()
}

fn transition_path(kind: &str, commit_id: &str) -> String {
    match kind {
        "FRAGMENT_COMMIT" => format!("/api/v1/fragment-commits/{commit_id}/transition"),
        _ => format!("/api/v1/template-commits/{commit_id}/transition"),
    }
}

async fn transition(
    addr: SocketAddr,
    tok: &str,
    kind: &str,
    commit_id: &str,
    body: &Value,
) -> (u16, Value) {
    http_json(
        addr,
        "POST",
        &transition_path(kind, commit_id),
        Some(tok),
        Some(body),
    )
    .await
}

fn submit() -> Value {
    json!({"target_state": "QA_REVIEW"})
}

fn governed(state: &str, meaning: &str, reason: &str, token: Option<&str>) -> Value {
    json!({
        "target_state": state,
        "reason": reason,
        "signature_meaning": meaning,
        "reauth_token": token
    })
}

fn approve(token: Option<&str>) -> Value {
    governed(
        "APPROVED_PROD",
        "APPROVED_FOR_PRODUCTION",
        "OQ protocol verified for release",
        token,
    )
}

fn label_json(title_x_um: i64) -> String {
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
            "x_um": title_x_um, "y_um": 5000, "width_um": 60_000, "height_um": 8000,
            "font_family": "Liberation Sans", "font_size_um": 3000,
            "text_expr": "'Organic Oat Drink.'"
        }]
    })
    .to_string()
}

async fn create_template_commit(
    addr: SocketAddr,
    tok: &str,
    template_id: &str,
    ir_payload: &str,
) -> String {
    let (st, commit) = http_json(
        addr,
        "POST",
        &format!("/api/v1/templates/{template_id}/commits"),
        Some(tok),
        Some(&json!({"ir_payload": ir_payload, "commit_message": "layout"})),
    )
    .await;
    assert_eq!(st, 201, "{commit}");
    commit["id"].as_str().expect("commit id").to_owned()
}

/// Loads and verifies the signed manifest of `approval_id` stored in `compliance_approvals`.
async fn verified_manifest(
    hub: &TestHub,
    key: &CompositeVerifyingKey,
    approval_id: &str,
) -> zetik_compliance::ApprovalManifest {
    let row = hub
        .sql()
        .await
        .query_one(
            "SELECT manifest_bytes, manifest_signature FROM compliance_approvals WHERE id = $1",
            &[&approval_id],
        )
        .await
        .expect("approval row");
    let signature =
        CompositeSignature::from_bytes(row.get::<_, Vec<u8>>(1)).expect("stored signature");
    SignedApprovalManifest::from_parts(row.get(0), signature)
        .verify(key)
        .expect("stored manifest verifies under the Compliance PQC Authority Key")
}

/// Returns the `approval_id` recorded in the ledger for the governed transition of `commit_id`.
async fn ledger_approval_id(hub: &TestHub, commit_id: &str, to_state: &str) -> String {
    let entries = hub.store.list_audit_ledger(1_000).await.expect("ledger");
    let payload = entries
        .iter()
        .filter_map(|e| serde_json::from_str::<Value>(&e.payload_json).ok())
        .find(|p| p["commit_id"] == json!(commit_id) && p["to_state"] == json!(to_state))
        .expect("ledger entry for the governed transition");
    payload["approval_id"]
        .as_str()
        .expect("ledger entry carries approval_id")
        .to_owned()
}

#[tokio::test]
async fn compliance_key_survives_restart_and_migrations_are_complete() {
    let hub = TestHub::start().await;
    assert_eq!(hub.store.applied_migrations().len(), HUB_MIGRATIONS.len());
    let key_id = hub.store.compliance_key_id().to_owned();
    let verifying_key = hub.store.compliance_verifying_key();

    let restarted = HubStore::connect(&hub_config(&hub.db.db_url))
        .await
        .expect("restarted HubStore reloads the encrypted compliance key");
    assert_eq!(restarted.compliance_key_id(), key_id);
    assert_eq!(
        restarted.compliance_verifying_key().to_bytes(),
        verifying_key.to_bytes()
    );

    let mut wrong_key = hub_config(&hub.db.db_url);
    wrong_key.ca_master_key = Some([0xFF_u8; 32]);
    assert!(
        HubStore::connect(&wrong_key).await.is_err(),
        "a wrong master key must fail closed"
    );

    hub.shutdown().await;
}

#[tokio::test]
async fn four_eyes_governs_template_and_fragment_lifecycles() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;

    let (_, tenant) = http_json(
        addr,
        "POST",
        "/api/v1/tenants",
        Some(&admin_tok),
        Some(&json!({"slug": "pharma", "name": "Pharma Corp"})),
    )
    .await;
    let tenant_id = tenant["id"].as_str().expect("tenant id").to_owned();
    let mut site_ids = Vec::new();
    for slug in ["site-a", "site-b"] {
        let (_, site) = http_json(
            addr,
            "POST",
            &format!("/api/v1/tenants/{tenant_id}/sites"),
            Some(&admin_tok),
            Some(&json!({"slug": slug, "name": slug})),
        )
        .await;
        site_ids.push(site["id"].as_str().expect("site id").to_owned());
    }
    let (site_a, site_b) = (&site_ids[0], &site_ids[1]);

    let (_, designer_tok) = create_user(
        addr,
        &admin_tok,
        "designer",
        &[("DESIGNER", "TENANT", &tenant_id)],
    )
    .await;
    let (qa_id, qa_tok) = create_user(
        addr,
        &admin_tok,
        "qa",
        &[("QUALITY_APPROVER", "TENANT", &tenant_id)],
    )
    .await;
    set_pin(addr, &admin_tok, &qa_id).await;
    // A designer who also holds QUALITY_APPROVER must still never sign their own commit.
    let (dual_id, dual_tok) = create_user(
        addr,
        &admin_tok,
        "dual",
        &[
            ("DESIGNER", "TENANT", &tenant_id),
            ("QUALITY_APPROVER", "TENANT", &tenant_id),
        ],
    )
    .await;
    set_pin(addr, &admin_tok, &dual_id).await;
    let (_, remote_tok) =
        create_user(addr, &admin_tok, "remote", &[("DESIGNER", "SITE", site_b)]).await;

    // ---- Templates: self-approval and missing role are forbidden. ----
    let (st, tpl) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/templates"),
        Some(&designer_tok),
        Some(&json!({"site_id": site_a, "slug": "batch", "name": "Batch label"})),
    )
    .await;
    assert_eq!(st, 201, "{tpl}");
    let tpl_id = tpl["id"].as_str().expect("tpl id").to_owned();

    let dual_commit = create_template_commit(addr, &dual_tok, &tpl_id, &label_json(20_000)).await;
    let (st, _) = transition(addr, &dual_tok, "TEMPLATE_COMMIT", &dual_commit, &submit()).await;
    assert_eq!(st, 200);
    let dual_token = reauth_token(
        addr,
        &dual_tok,
        &dual_commit,
        "TEMPLATE_COMMIT",
        "APPROVED_PROD",
    )
    .await;
    let (st, body) = transition(
        addr,
        &dual_tok,
        "TEMPLATE_COMMIT",
        &dual_commit,
        &approve(Some(&dual_token)),
    )
    .await;
    assert_eq!(st, 403, "template self-approval must be forbidden: {body}");
    let (st, _) = transition(
        addr,
        &designer_tok,
        "TEMPLATE_COMMIT",
        &dual_commit,
        &approve(None),
    )
    .await;
    assert_eq!(st, 403, "a DESIGNER without QUALITY_APPROVER must get 403");

    // ---- Templates: governed request validation and token lifecycle. ----
    let commit_v1 = create_template_commit(addr, &designer_tok, &tpl_id, &label_json(10_000)).await;
    let (st, _) = transition(
        addr,
        &designer_tok,
        "TEMPLATE_COMMIT",
        &commit_v1,
        &submit(),
    )
    .await;
    assert_eq!(st, 200);

    let (st, _) = transition(addr, &qa_tok, "TEMPLATE_COMMIT", &commit_v1, &approve(None)).await;
    assert_eq!(
        st, 401,
        "a governed transition without a token must get 401"
    );
    let (st, _) = transition(
        addr,
        &qa_tok,
        "TEMPLATE_COMMIT",
        &commit_v1,
        &governed(
            "APPROVED_PROD",
            "APPROVED_FOR_PRODUCTION",
            "  too short  ",
            None,
        ),
    )
    .await;
    assert_eq!(st, 400, "a reason under 10 trimmed characters must get 400");
    let (st, _) = transition(
        addr,
        &qa_tok,
        "TEMPLATE_COMMIT",
        &commit_v1,
        &governed("APPROVED_PROD", "REJECTED_QA", "OQ protocol verified", None),
    )
    .await;
    assert_eq!(st, 400, "a mismatched signature meaning must get 400");

    let (st, _) = reauth(
        addr,
        &qa_tok,
        &commit_v1,
        "TEMPLATE_COMMIT",
        "APPROVED_PROD",
        "wrong-pin-value",
    )
    .await;
    assert_eq!(st, 401, "a wrong PIN must not issue a token");

    // A token bound to another target state is rejected.
    let retire_token = reauth_token(addr, &qa_tok, &commit_v1, "TEMPLATE_COMMIT", "RETIRED").await;
    let (st, _) = transition(
        addr,
        &qa_tok,
        "TEMPLATE_COMMIT",
        &commit_v1,
        &approve(Some(&retire_token)),
    )
    .await;
    assert_eq!(st, 401, "a token bound to RETIRED must not approve");

    // An expired token is rejected.
    let stale = reauth_token(
        addr,
        &qa_tok,
        &commit_v1,
        "TEMPLATE_COMMIT",
        "APPROVED_PROD",
    )
    .await;
    hub.store
        .advance_clock_secs(i64::try_from(REAUTH_TOKEN_TTL_SECS).expect("ttl fits i64") + 1);
    let (st, _) = transition(
        addr,
        &qa_tok,
        "TEMPLATE_COMMIT",
        &commit_v1,
        &approve(Some(&stale)),
    )
    .await;
    assert_eq!(st, 401, "an expired token must get 401");

    // A rejection consumes its token: replaying it after resubmission is rejected.
    let reject_token = reauth_token(addr, &qa_tok, &commit_v1, "TEMPLATE_COMMIT", "DRAFT").await;
    let reject = governed(
        "DRAFT",
        "REJECTED_QA",
        "Allergen emphasis missing",
        Some(&reject_token),
    );
    let (st, body) = transition(addr, &qa_tok, "TEMPLATE_COMMIT", &commit_v1, &reject).await;
    assert_eq!(st, 200, "{body}");
    let (st, _) = transition(
        addr,
        &designer_tok,
        "TEMPLATE_COMMIT",
        &commit_v1,
        &submit(),
    )
    .await;
    assert_eq!(st, 200);
    let (st, _) = transition(addr, &qa_tok, "TEMPLATE_COMMIT", &commit_v1, &reject).await;
    assert_eq!(st, 401, "a replayed token must get 401");

    // ---- Fragments: transitive gating, self-approval, and signed manifests. ----
    let designer = hub
        .store
        .authenticate_bearer(&designer_tok)
        .await
        .expect("designer principal");
    let dual = hub
        .store
        .authenticate_bearer(&dual_tok)
        .await
        .expect("dual principal");
    let mut fragment_commits = Vec::new();
    for (slug, author) in [("child", &designer), ("parent", &designer), ("own", &dual)] {
        let fragment = hub
            .store
            .create_fragment(
                &tenant_id,
                &CreateFragmentRequest {
                    slug: slug.to_owned(),
                    name: slug.to_owned(),
                },
            )
            .await
            .expect("create fragment");
        let commit = hub
            .store
            .create_fragment_commit(
                author,
                &fragment.id,
                &CreateFragmentCommitRequest {
                    parent_commit_id: None,
                    ir_payload: format!(r#"{{"fragment":"{slug}"}}"#),
                    commit_message: None,
                    activate: true,
                },
            )
            .await
            .expect("create fragment commit");
        fragment_commits.push(commit.id);
    }
    let (child, parent, own) = (
        &fragment_commits[0],
        &fragment_commits[1],
        &fragment_commits[2],
    );
    hub.store
        .attach_fragment_dependency(parent, child, "batch")
        .await
        .expect("attach transitive fragment");
    for (tok, commit) in [
        (&designer_tok, child),
        (&designer_tok, parent),
        (&dual_tok, own),
    ] {
        let (st, body) = transition(addr, tok, "FRAGMENT_COMMIT", commit, &submit()).await;
        assert_eq!(st, 200, "{body}");
    }

    let own_token = reauth_token(addr, &dual_tok, own, "FRAGMENT_COMMIT", "APPROVED_PROD").await;
    let (st, _) = transition(
        addr,
        &dual_tok,
        "FRAGMENT_COMMIT",
        own,
        &approve(Some(&own_token)),
    )
    .await;
    assert_eq!(st, 403, "fragment self-approval must be forbidden");
    let (st, _) = transition(addr, &designer_tok, "FRAGMENT_COMMIT", own, &approve(None)).await;
    assert_eq!(
        st, 403,
        "fragment approval without QUALITY_APPROVER must get 403"
    );

    // The parent is blocked by its unapproved child; the rejection does not burn the token.
    let parent_token =
        reauth_token(addr, &qa_tok, parent, "FRAGMENT_COMMIT", "APPROVED_PROD").await;
    let (st, body) = transition(
        addr,
        &qa_tok,
        "FRAGMENT_COMMIT",
        parent,
        &approve(Some(&parent_token)),
    )
    .await;
    assert_eq!(st, 409, "unapproved transitive fragment must block: {body}");

    let child_token = reauth_token(addr, &qa_tok, child, "FRAGMENT_COMMIT", "APPROVED_PROD").await;
    let (st, body) = transition(
        addr,
        &qa_tok,
        "FRAGMENT_COMMIT",
        child,
        &approve(Some(&child_token)),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let (st, body) = transition(
        addr,
        &qa_tok,
        "FRAGMENT_COMMIT",
        parent,
        &approve(Some(&parent_token)),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["lifecycle_state"], json!("APPROVED_PROD"));

    let key = hub.store.compliance_verifying_key();
    let approval_id = ledger_approval_id(&hub, parent, "APPROVED_PROD").await;
    let manifest = verified_manifest(&hub, &key, &approval_id).await;
    assert_eq!(manifest.target_kind, ApprovalTargetKind::FragmentCommit);
    assert_eq!(&manifest.commit_id, parent);
    assert_eq!(manifest.approver_id, qa_id);
    assert_eq!(manifest.approver_role, "QUALITY_APPROVER");
    assert_eq!(manifest.decision, ApprovalDecision::Approved);
    assert_eq!(
        manifest.signature_meaning,
        SignatureMeaning::ApprovedForProduction
    );
    assert_eq!(manifest.reauth_method, ReauthMethod::LocalCompliance);
    assert_eq!(
        manifest.content_hash,
        compute_content_hash(br#"{"fragment":"parent"}"#)
    );
    assert_eq!(manifest.key_id, hub.store.compliance_key_id());

    // ---- Template approval with a signed manifest and a WORM snapshot. ----
    let commit_v2 = create_template_commit(addr, &designer_tok, &tpl_id, &label_json(10_100)).await;
    let (st, _) = transition(
        addr,
        &designer_tok,
        "TEMPLATE_COMMIT",
        &commit_v2,
        &submit(),
    )
    .await;
    assert_eq!(st, 200);
    let token = reauth_token(
        addr,
        &qa_tok,
        &commit_v2,
        "TEMPLATE_COMMIT",
        "APPROVED_PROD",
    )
    .await;
    let (st, body) = transition(
        addr,
        &qa_tok,
        "TEMPLATE_COMMIT",
        &commit_v2,
        &approve(Some(&token)),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let template_approval = ledger_approval_id(&hub, &commit_v2, "APPROVED_PROD").await;
    let manifest = verified_manifest(&hub, &key, &template_approval).await;
    assert_eq!(manifest.target_kind, ApprovalTargetKind::TemplateCommit);
    assert_eq!(manifest.target_id, tpl_id);
    assert_eq!(
        manifest.regulatory_reason,
        "OQ protocol verified for release"
    );

    let outbox = hub
        .store
        .list_s3_outbox(None, Some(&tenant_id), 1_000)
        .await
        .expect("outbox");
    for approval in [&approval_id, &template_approval] {
        assert!(
            outbox.iter().any(|r| {
                r.idempotency_key == format!("approval-manifest:{approval}")
                    && &r.reference_id == approval
            }),
            "approval {approval} must enqueue a WORM snapshot"
        );
    }

    // ---- Compliance REST: payloads and structural diff, scoped by RBAC. ----
    let (st, payload) = http_json(
        addr,
        "GET",
        &format!("/api/v1/template-commits/{commit_v2}"),
        Some(&qa_tok),
        None,
    )
    .await;
    assert_eq!(st, 200, "{payload}");
    assert_eq!(payload["ir_payload"], json!(label_json(10_100)));
    let (st, payload) = http_json(
        addr,
        "GET",
        &format!("/api/v1/fragment-commits/{parent}"),
        Some(&qa_tok),
        None,
    )
    .await;
    assert_eq!(st, 200, "{payload}");
    assert_eq!(payload["ir_payload"], json!(r#"{"fragment":"parent"}"#));

    let diff_path = format!("/api/v1/templates/{tpl_id}/diff?from={commit_v1}&to={commit_v2}");
    let (st, diff) = http_json(addr, "GET", &diff_path, Some(&qa_tok), None).await;
    assert_eq!(st, 200, "{diff}");
    let changes = diff["changes"].as_array().expect("changes");
    assert_eq!(changes.len(), 1, "{diff}");
    assert_eq!(changes[0]["layer_id"], json!("title"));
    assert_eq!(changes[0]["category"], json!("geometry"));
    assert_eq!(
        diff["changed_region"],
        json!({"x_um": 10_000, "y_um": 5000, "width_um": 60_100, "height_um": 8000})
    );

    for path in [
        format!("/api/v1/template-commits/{commit_v2}"),
        diff_path.clone(),
    ] {
        let (st, _) = http_json(addr, "GET", &path, Some(&remote_tok), None).await;
        assert_eq!(
            st, 403,
            "{path} must be forbidden outside the template scope"
        );
        let (st, _) = http_json(addr, "GET", &path, None, None).await;
        assert_eq!(st, 401, "{path} requires authentication");
    }

    hub.shutdown().await;
}

#[tokio::test]
async fn master_fragment_rest_routes_author_list_and_gate_templates() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;

    let mut tenant_ids = Vec::new();
    for slug in ["pharma", "other"] {
        let (st, tenant) = http_json(
            addr,
            "POST",
            "/api/v1/tenants",
            Some(&admin_tok),
            Some(&json!({"slug": slug, "name": slug})),
        )
        .await;
        assert_eq!(st, 201, "{tenant}");
        tenant_ids.push(tenant["id"].as_str().expect("tenant id").to_owned());
    }
    let (tenant_id, other_tenant) = (&tenant_ids[0], &tenant_ids[1]);
    let (_, designer_tok) = create_user(
        addr,
        &admin_tok,
        "designer",
        &[("DESIGNER", "TENANT", tenant_id)],
    )
    .await;
    let (_, auditor_tok) = create_user(
        addr,
        &admin_tok,
        "auditor",
        &[("AUDITOR", "TENANT", tenant_id)],
    )
    .await;
    let (_, outsider_tok) = create_user(
        addr,
        &admin_tok,
        "outsider",
        &[("DESIGNER", "TENANT", other_tenant)],
    )
    .await;
    let fragments_path = format!("/api/v1/tenants/{tenant_id}/fragments");

    // Authoring needs ManageTemplates on the tenant scope.
    let (st, _) = http_json(
        addr,
        "POST",
        &fragments_path,
        Some(&auditor_tok),
        Some(&json!({"slug": "allergens", "name": "Allergen block"})),
    )
    .await;
    assert_eq!(st, 403, "an AUDITOR must not author fragments");
    let (st, fragment) = http_json(
        addr,
        "POST",
        &fragments_path,
        Some(&designer_tok),
        Some(&json!({"slug": "allergens", "name": "Allergen block"})),
    )
    .await;
    assert_eq!(st, 201, "{fragment}");
    assert_eq!(fragment["tenant_id"], json!(tenant_id));
    let fragment_id = fragment["id"].as_str().expect("fragment id").to_owned();

    let (st, listed) = http_json(addr, "GET", &fragments_path, Some(&auditor_tok), None).await;
    assert_eq!(st, 200, "{listed}");
    assert_eq!(listed.as_array().expect("fragment list").len(), 1);
    assert_eq!(listed[0]["slug"], json!("allergens"));
    let (st, _) = http_json(addr, "GET", &fragments_path, Some(&outsider_tok), None).await;
    assert_eq!(st, 403, "fragments are invisible outside the tenant scope");

    // Commits: authored by the designer, listed newest first, scoped to the tenant.
    let commits_path = format!("/api/v1/fragments/{fragment_id}/commits");
    let master_payload = json!({"ir_version": "1.0", "id": "frag", "width_um": 40_000,
        "height_um": 10_000, "layers": []})
    .to_string();
    let (st, _) = http_json(
        addr,
        "POST",
        &commits_path,
        Some(&outsider_tok),
        Some(&json!({"ir_payload": master_payload, "commit_message": "v1"})),
    )
    .await;
    assert_eq!(st, 403, "an outsider must not commit to the fragment");
    let (st, commit) = http_json(
        addr,
        "POST",
        &commits_path,
        Some(&designer_tok),
        Some(&json!({"ir_payload": master_payload, "commit_message": "v1"})),
    )
    .await;
    assert_eq!(st, 201, "{commit}");
    assert_eq!(commit["lifecycle_state"], json!("DRAFT"));
    let fragment_commit = commit["id"].as_str().expect("fragment commit").to_owned();
    let (st, commits) = http_json(addr, "GET", &commits_path, Some(&auditor_tok), None).await;
    assert_eq!(st, 200, "{commits}");
    assert_eq!(commits[0]["id"], json!(fragment_commit));
    let (st, _) = http_json(
        addr,
        "GET",
        "/api/v1/fragments/frg_missing/commits",
        Some(&designer_tok),
        None,
    )
    .await;
    assert_eq!(st, 404);

    // A template commit that references the DRAFT fragment cannot be approved.
    let (st, tpl) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/templates"),
        Some(&designer_tok),
        Some(&json!({"slug": "carton", "name": "Carton"})),
    )
    .await;
    assert_eq!(st, 201, "{tpl}");
    let tpl_id = tpl["id"].as_str().expect("tpl id").to_owned();
    let tpl_commit =
        create_template_commit(addr, &designer_tok, &tpl_id, &label_json(10_000)).await;
    let deps_path = format!("/api/v1/template-commits/{tpl_commit}/fragment-dependencies");
    let (st, _) = http_json(
        addr,
        "POST",
        &deps_path,
        Some(&outsider_tok),
        Some(&json!({"fragment_commit_id": fragment_commit, "alias": "allergens"})),
    )
    .await;
    assert_eq!(st, 403, "an outsider must not attach dependencies");
    let (st, body) = http_json(
        addr,
        "POST",
        &deps_path,
        Some(&designer_tok),
        Some(&json!({"fragment_commit_id": fragment_commit, "alias": "allergens"})),
    )
    .await;
    assert_eq!(st, 204, "{body}");

    let (other_frag_st, other_frag) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{other_tenant}/fragments"),
        Some(&outsider_tok),
        Some(&json!({"slug": "foreign", "name": "Foreign"})),
    )
    .await;
    assert_eq!(other_frag_st, 201, "{other_frag}");
    let (st, foreign_commit) = http_json(
        addr,
        "POST",
        &format!(
            "/api/v1/fragments/{}/commits",
            other_frag["id"].as_str().expect("foreign fragment")
        ),
        Some(&outsider_tok),
        Some(&json!({"ir_payload": master_payload})),
    )
    .await;
    assert_eq!(st, 201, "{foreign_commit}");
    let (st, _) = http_json(
        addr,
        "POST",
        &deps_path,
        Some(&designer_tok),
        Some(&json!({"fragment_commit_id": foreign_commit["id"], "alias": "foreign"})),
    )
    .await;
    assert_eq!(
        st, 403,
        "a cross-tenant fragment dependency must be refused"
    );

    let (_, qa_tok) = {
        let (qa_id, qa_tok) = create_user(
            addr,
            &admin_tok,
            "qa",
            &[("QUALITY_APPROVER", "TENANT", tenant_id)],
        )
        .await;
        set_pin(addr, &admin_tok, &qa_id).await;
        (qa_id, qa_tok)
    };
    let (st, _) = transition(
        addr,
        &designer_tok,
        "TEMPLATE_COMMIT",
        &tpl_commit,
        &submit(),
    )
    .await;
    assert_eq!(st, 200);
    let token = reauth_token(
        addr,
        &qa_tok,
        &tpl_commit,
        "TEMPLATE_COMMIT",
        "APPROVED_PROD",
    )
    .await;
    let (st, body) = transition(
        addr,
        &qa_tok,
        "TEMPLATE_COMMIT",
        &tpl_commit,
        &approve(Some(&token)),
    )
    .await;
    assert_eq!(st, 409, "{body}");
    assert!(
        body.to_string().contains(&fragment_commit),
        "the 409 names the unapproved fragment commit: {body}"
    );

    hub.shutdown().await;
}

/// Creates a tenant with one site; returns `(tenant_id, site_id)`.
async fn tenant_with_site(addr: SocketAddr, admin_tok: &str, slug: &str) -> (String, String) {
    let (st, tenant) = http_json(
        addr,
        "POST",
        "/api/v1/tenants",
        Some(admin_tok),
        Some(&json!({"slug": slug, "name": slug})),
    )
    .await;
    assert_eq!(st, 201, "{tenant}");
    let tenant_id = tenant["id"].as_str().expect("tenant id").to_owned();
    let (st, site) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(admin_tok),
        Some(&json!({"slug": format!("{slug}-site"), "name": slug})),
    )
    .await;
    assert_eq!(st, 201, "{site}");
    (tenant_id, site["id"].as_str().expect("site id").to_owned())
}

async fn put_pin(addr: SocketAddr, tok: &str, user_id: &str) -> u16 {
    http_json(
        addr,
        "PUT",
        &format!("/api/v1/users/{user_id}/compliance-pin"),
        Some(tok),
        Some(&json!({"pin": QA_PIN})),
    )
    .await
    .0
}

#[tokio::test]
async fn compliance_pin_requires_manage_rbac_over_every_target_scope() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;
    let (tenant_a, site_a) = tenant_with_site(addr, &admin_tok, "alpha").await;
    let (tenant_b, site_b) = tenant_with_site(addr, &admin_tok, "bravo").await;

    let (qa_a, _) = create_user(
        addr,
        &admin_tok,
        "qa-a",
        &[("QUALITY_APPROVER", "TENANT", &tenant_a)],
    )
    .await;
    let (qa_b, _) = create_user(
        addr,
        &admin_tok,
        "qa-b",
        &[("QUALITY_APPROVER", "SITE", &site_b)],
    )
    .await;
    let (qa_both, _) = create_user(
        addr,
        &admin_tok,
        "qa-both",
        &[
            ("QUALITY_APPROVER", "TENANT", &tenant_a),
            ("QUALITY_APPROVER", "TENANT", &tenant_b),
        ],
    )
    .await;
    let (_, admin_b) = create_user(
        addr,
        &admin_tok,
        "admin-b",
        &[("SITE_ADMIN", "TENANT", &tenant_b)],
    )
    .await;
    let (_, site_admin_a) = create_user(
        addr,
        &admin_tok,
        "site-admin-a",
        &[("SITE_ADMIN", "SITE", &site_a)],
    )
    .await;

    assert_eq!(
        put_pin(addr, &admin_b, &qa_a).await,
        403,
        "a tenant-B admin must not set the PIN of a tenant-A approver"
    );
    assert_eq!(
        put_pin(addr, &site_admin_a, &qa_a).await,
        403,
        "a site admin must not set the PIN of a tenant-wide approver"
    );
    assert_eq!(
        put_pin(addr, &admin_b, &qa_both).await,
        403,
        "an admin must cover every scope the target user holds"
    );
    assert_eq!(
        put_pin(addr, &admin_b, &qa_b).await,
        204,
        "a tenant-B admin covers a site-B approver"
    );
    assert_eq!(put_pin(addr, &admin_tok, &qa_a).await, 204);
    assert_eq!(put_pin(addr, &admin_tok, &qa_both).await, 204);

    hub.shutdown().await;
}

#[tokio::test]
async fn rejecting_a_non_active_commit_keeps_the_active_lifecycle_state() {
    let hub = TestHub::start().await;
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;
    let (tenant_id, site_id) = tenant_with_site(addr, &admin_tok, "pharma").await;
    let (_, designer_tok) = create_user(
        addr,
        &admin_tok,
        "designer",
        &[("DESIGNER", "TENANT", &tenant_id)],
    )
    .await;
    let (qa_id, qa_tok) = create_user(
        addr,
        &admin_tok,
        "qa",
        &[("QUALITY_APPROVER", "TENANT", &tenant_id)],
    )
    .await;
    set_pin(addr, &admin_tok, &qa_id).await;
    let designer = hub
        .store
        .authenticate_bearer(&designer_tok)
        .await
        .expect("designer principal");

    // ---- Fragment: approve v1, then reject a newer, non-activated v2. ----
    let fragment = hub
        .store
        .create_fragment(
            &tenant_id,
            &CreateFragmentRequest {
                slug: "footer".to_owned(),
                name: "Footer".to_owned(),
            },
        )
        .await
        .expect("create fragment");
    let mut commits = Vec::new();
    for (version, activate) in [("v1", true), ("v2", false)] {
        let commit = hub
            .store
            .create_fragment_commit(
                &designer,
                &fragment.id,
                &CreateFragmentCommitRequest {
                    parent_commit_id: None,
                    ir_payload: format!(r#"{{"fragment":"{version}"}}"#),
                    commit_message: None,
                    activate,
                },
            )
            .await
            .expect("create fragment commit");
        commits.push(commit.id);
    }
    let (frag_v1, frag_v2) = (&commits[0], &commits[1]);
    let (st, _) = transition(addr, &designer_tok, "FRAGMENT_COMMIT", frag_v1, &submit()).await;
    assert_eq!(st, 200);
    let token = reauth_token(addr, &qa_tok, frag_v1, "FRAGMENT_COMMIT", "APPROVED_PROD").await;
    let (st, body) = transition(
        addr,
        &qa_tok,
        "FRAGMENT_COMMIT",
        frag_v1,
        &approve(Some(&token)),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let (st, _) = transition(addr, &designer_tok, "FRAGMENT_COMMIT", frag_v2, &submit()).await;
    assert_eq!(st, 200);
    let token = reauth_token(addr, &qa_tok, frag_v2, "FRAGMENT_COMMIT", "DRAFT").await;
    let reject = governed(
        "DRAFT",
        "REJECTED_QA",
        "Allergen emphasis missing",
        Some(&token),
    );
    let (st, body) = transition(addr, &qa_tok, "FRAGMENT_COMMIT", frag_v2, &reject).await;
    assert_eq!(st, 200, "{body}");
    let after = hub
        .store
        .get_fragment(&fragment.id)
        .await
        .expect("fragment");
    assert_eq!(after.active_commit_id.as_deref(), Some(frag_v1.as_str()));
    assert_eq!(
        after.lifecycle_state.as_str(),
        "APPROVED_PROD",
        "rejecting a newer commit must not demote the active fragment"
    );

    // ---- Template: same rule. ----
    let (st, tpl) = http_json(
        addr,
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/templates"),
        Some(&designer_tok),
        Some(&json!({"site_id": site_id, "slug": "batch", "name": "Batch label"})),
    )
    .await;
    assert_eq!(st, 201, "{tpl}");
    let tpl_id = tpl["id"].as_str().expect("tpl id").to_owned();
    let tpl_v1 = create_template_commit(addr, &designer_tok, &tpl_id, &label_json(10_000)).await;
    let (st, _) = transition(addr, &designer_tok, "TEMPLATE_COMMIT", &tpl_v1, &submit()).await;
    assert_eq!(st, 200);
    let token = reauth_token(addr, &qa_tok, &tpl_v1, "TEMPLATE_COMMIT", "APPROVED_PROD").await;
    let (st, body) = transition(
        addr,
        &qa_tok,
        "TEMPLATE_COMMIT",
        &tpl_v1,
        &approve(Some(&token)),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    let tpl_v2 = create_template_commit(addr, &designer_tok, &tpl_id, &label_json(10_100)).await;
    let (st, _) = transition(addr, &designer_tok, "TEMPLATE_COMMIT", &tpl_v2, &submit()).await;
    assert_eq!(st, 200);
    let token = reauth_token(addr, &qa_tok, &tpl_v2, "TEMPLATE_COMMIT", "DRAFT").await;
    let reject = governed(
        "DRAFT",
        "REJECTED_QA",
        "Allergen emphasis missing",
        Some(&token),
    );
    let (st, body) = transition(addr, &qa_tok, "TEMPLATE_COMMIT", &tpl_v2, &reject).await;
    assert_eq!(st, 200, "{body}");
    let after = hub.store.get_template(&tpl_id).await.expect("template");
    assert_eq!(after.active_commit_id.as_deref(), Some(tpl_v1.as_str()));
    assert_eq!(
        after.lifecycle_state.as_str(),
        "APPROVED_PROD",
        "rejecting a newer commit must not demote the active template"
    );

    hub.shutdown().await;
}

#[tokio::test]
async fn repeated_wrong_pins_lock_step_up_until_the_window_expires() {
    let hub = TestHub::start().await;
    // Drive the lockout from the logical clock only: with the wall clock running, slow
    // PIN checks under load could let real seconds push the lockout past its expiry.
    hub.store.freeze_clock();
    let addr = hub.addr();
    let admin_tok = bootstrap_admin(addr).await;
    let (tenant_id, _) = tenant_with_site(addr, &admin_tok, "pharma").await;
    let (qa_id, qa_tok) = create_user(
        addr,
        &admin_tok,
        "qa",
        &[("QUALITY_APPROVER", "TENANT", &tenant_id)],
    )
    .await;
    set_pin(addr, &admin_tok, &qa_id).await;
    let commit = "0194f1a2-7b3c-7def-8012-3456789abc01";
    let attempt =
        |pin: &'static str| reauth(addr, &qa_tok, commit, "TEMPLATE_COMMIT", "DRAFT", pin);
    let max = usize::try_from(MAX_REAUTH_FAILURES).expect("max fits usize");

    // A success resets the counter: max - 1 failures, a success, then max - 1 more.
    for _ in 1..max {
        assert_eq!(attempt("wrong-pin-value").await.0, 401);
    }
    assert_eq!(attempt(QA_PIN).await.0, 200, "under the limit a PIN works");
    for _ in 1..max {
        assert_eq!(attempt("wrong-pin-value").await.0, 401);
    }
    assert_eq!(attempt(QA_PIN).await.0, 200, "the counter was reset");

    for _ in 0..max {
        assert_eq!(attempt("wrong-pin-value").await.0, 401);
    }
    let (st, body) = attempt(QA_PIN).await;
    assert_eq!(
        st, 429,
        "a locked-out user is refused even with the PIN: {body}"
    );
    hub.store
        .advance_clock_secs(i64::try_from(REAUTH_LOCKOUT_SECS).expect("lockout fits i64") - 1);
    assert_eq!(attempt(QA_PIN).await.0, 429, "still locked before expiry");
    hub.store.advance_clock_secs(2);
    assert_eq!(attempt(QA_PIN).await.0, 200, "the lockout expires");

    hub.shutdown().await;
}
