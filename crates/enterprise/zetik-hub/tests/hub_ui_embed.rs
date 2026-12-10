//! Integration tests for embedded `hub-ui` serving and auth discovery endpoints.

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
use zetik_hub::{
    AuthMeResponse, AuthSessionToken, HubConfig, HubServer, HubStore, PgTlsMode,
    PublicAuthDiscoveryResponse, Role, ScopeType,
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
        let db_name = format!("zetik_hub_ui_{suffix}");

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

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (u16, String, String) {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to hub HTTP server");
    let body_str = body.map(Value::to_string).unwrap_or_default();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Length: {}\r\n",
        body_str.len()
    );
    if !body_str.is_empty() {
        req.push_str("Content-Type: application/json\r\n");
    }
    if let Some(tok) = bearer {
        let _ = write!(&mut req, "Authorization: Bearer {tok}\r\n");
    }
    req.push_str("\r\n");
    req.push_str(&body_str);

    stream
        .write_all(req.as_bytes())
        .await
        .expect("write HTTP request");
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .expect("read HTTP response");
    let text = String::from_utf8(raw).expect("UTF-8 HTTP response");
    let (head, resp_body) = text
        .split_once("\r\n\r\n")
        .expect("valid HTTP response separator");
    let status_line = head.lines().next().expect("HTTP status line");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("HTTP status code")
        .parse()
        .expect("numeric status code");
    (status, head.to_owned(), resp_body.to_owned())
}

#[tokio::test]
async fn hub_serves_embedded_spa_isolates_api_404s_and_exposes_auth_helpers() {
    let db = EphemeralDb::create().await;
    let mut config = HubConfig::new(db.db_url.clone());
    config.bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    config.pg_tls_mode = PgTlsMode::Disable;
    config.ca_master_key = Some([0x2A_u8; 32]);

    let store = HubStore::connect(&config).await.expect("connect HubStore");
    let handle = HubServer::bind(&config, store)
        .await
        .expect("bind HubServer");
    let addr = handle.local_addr();

    // 1. Root serves HTML (embedded bundle or dev fallback).
    let (status, head, body) = http_request(addr, "GET", "/", None, None).await;
    assert_eq!(status, 200);
    assert!(head.to_ascii_lowercase().contains("text/html"));
    assert!(body.contains("<!doctype html>"));

    // 2. Client-side SPA route also resolves to HTML.
    let (status, head, _body) = http_request(addr, "GET", "/fleet/nodes", None, None).await;
    assert_eq!(status, 200);
    assert!(head.to_ascii_lowercase().contains("text/html"));

    // 3. Unknown /api/* routes return JSON 404 (never SPA HTML).
    let (status, head, body) =
        http_request(addr, "GET", "/api/v1/does-not-exist", None, None).await;
    assert_eq!(status, 404);
    assert!(head.to_ascii_lowercase().contains("application/json"));
    let err_json: Value = serde_json::from_str(&body).expect("JSON 404 body");
    assert_eq!(err_json["error"], "not_found");

    // 4. Healthz stays intact.
    let (status, _head, body) = http_request(addr, "GET", "/healthz", None, None).await;
    assert_eq!(status, 200);
    let health: Value = serde_json::from_str(&body).expect("JSON healthz");
    assert_eq!(health["status"], "ok");

    // 5. Public auth discovery before bootstrap.
    let (status, _head, body) =
        http_request(addr, "GET", "/api/v1/auth/providers", None, None).await;
    assert_eq!(status, 200);
    let disc: PublicAuthDiscoveryResponse =
        serde_json::from_str(&body).expect("parse discovery response");
    assert!(!disc.break_glass_bootstrapped);
    assert_eq!(disc.providers.len(), 0);

    // 6. /api/v1/auth/me requires Bearer auth.
    let (status, _head, _body) = http_request(addr, "GET", "/api/v1/auth/me", None, None).await;
    assert_eq!(status, 401);

    // 7. Bootstrap & login break-glass admin, then check /auth/me and /auth/providers.
    let (status, _head, _body) = http_request(
        addr,
        "POST",
        "/api/v1/auth/break-glass/bootstrap",
        None,
        Some(&json!({
            "username": "root-admin",
            "password": "break-glass-strong-password-123"
        })),
    )
    .await;
    assert_eq!(status, 201);

    let (status, _head, body) = http_request(
        addr,
        "POST",
        "/api/v1/auth/break-glass/login",
        None,
        Some(&json!({
            "username": "root-admin",
            "password": "break-glass-strong-password-123"
        })),
    )
    .await;
    assert_eq!(status, 200);
    let session: AuthSessionToken = serde_json::from_str(&body).expect("parse login session");

    let (status, _head, body) =
        http_request(addr, "GET", "/api/v1/auth/me", Some(&session.token), None).await;
    assert_eq!(status, 200);
    let me: AuthMeResponse = serde_json::from_str(&body).expect("parse auth me");
    assert_eq!(me.username, "root-admin");
    assert!(me.is_break_glass);
    assert_eq!(me.assignments.len(), 1);
    assert_eq!(me.assignments[0].role, Role::SuperAdmin);
    assert_eq!(me.assignments[0].scope_type, ScopeType::Global);
    assert_eq!(me.assignments[0].scope_id, "*");

    let (status, _head, body) =
        http_request(addr, "GET", "/api/v1/auth/providers", None, None).await;
    assert_eq!(status, 200);
    let disc_after: PublicAuthDiscoveryResponse =
        serde_json::from_str(&body).expect("parse discovery after bootstrap");
    assert!(disc_after.break_glass_bootstrapped);

    handle.shutdown().await;
    db.drop_db().await;
}
