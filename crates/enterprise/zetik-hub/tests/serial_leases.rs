//! End-to-end integration tests for `zetik-hub` serial pools and collision-free Range Leases.

#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::similar_names,
    reason = "integration tests assert multi-step HTTP and PostgreSQL flows with expect"
)]

use std::env;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::Barrier;
use tokio_postgres::NoTls;
use zetik_hub::{
    AllocateSerialLeaseRequest, DEFAULT_SLICE_SIZE, DEFAULT_WATERMARK_PCT, HubConfig, HubError,
    HubServer, HubServerHandle, HubStore, MAX_CLOSE_REASON_LEN, MAX_SERIAL_POOL_NAME_LEN,
    MAX_SERIAL_PREFIX_LEN, MigrateStandalonePoolResponse, PgTlsMode, SerialLeaseRecord,
    SerialLeaseStatus, SerialPoolRecord, SerialScheme,
};

const DEFAULT_PG17_URL: &str = "postgres://zetik:zetik@127.0.0.1:55432/zetik";
const CONCURRENT_REQUESTS: usize = 24;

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
        let db_name = format!("zetik_hub_lease_test_{suffix}");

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
        cfg.max_pool_size = 32;
        cfg.ca_master_key = Some([0x2E_u8; 32]);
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

    async fn shutdown(self) {
        self.handle.shutdown().await;
        drop(self.store);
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
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to test HubServer");

    let payload = body.map_or_else(String::new, Value::to_string);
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
    let status_line = head.lines().next().expect("HTTP status line");
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .expect("HTTP status code token")
        .parse()
        .expect("numeric HTTP status code");
    let parsed = if resp_body.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(resp_body).unwrap_or_else(|_| Value::String(resp_body.to_owned()))
    };
    (status_code, parsed)
}

async fn bootstrap_admin(addr: SocketAddr) -> String {
    let (bs, _) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/bootstrap",
        None,
        Some(&json!({"username": "hub-admin", "password": "BreakGlass!Lease2026"})),
    )
    .await;
    assert_eq!(bs, 201);
    let (ls, login_body) = http_json(
        addr,
        "POST",
        "/api/v1/auth/break-glass/login",
        None,
        Some(&json!({"username": "hub-admin", "password": "BreakGlass!Lease2026"})),
    )
    .await;
    assert_eq!(ls, 200);
    login_body["token"]
        .as_str()
        .expect("bearer token")
        .to_owned()
}

#[tokio::test]
async fn create_and_inspect_serial_pools_for_all_schemes_with_validation() {
    let hub = TestHub::start().await;
    let admin = bootstrap_admin(hub.addr()).await;

    let (ts, tenant) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/tenants",
        Some(&admin),
        Some(&json!({"slug": "acme-serial", "name": "Acme Serial Corp"})),
    )
    .await;
    assert_eq!(ts, 201);
    let tenant_id = tenant["id"].as_str().expect("tenant id").to_owned();

    let (ss, site) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin),
        Some(&json!({"slug": "lyon", "name": "Lyon Plant", "timezone": "Europe/Paris"})),
    )
    .await;
    assert_eq!(ss, 201);
    let site_id = site["id"].as_str().expect("site id").to_owned();

    // 1. SSCC-18 pool with default slice size (1000) and default watermark_pct (70%).
    let (s1, p1_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "site_id": site_id,
            "name": "lyon-sscc-pallets",
            "scheme": "SSCC_18",
            "prefix": "3612345",
            "min_value": 1,
            "max_value": 999_999_999
        })),
    )
    .await;
    assert_eq!(s1, 201, "SSCC-18 pool creation failed: {p1_json}");
    let p1: SerialPoolRecord = serde_json::from_value(p1_json).expect("deserialize pool");
    assert_eq!(p1.scheme, SerialScheme::Sscc18);
    assert_eq!(p1.prefix, "3612345");
    assert_eq!(p1.default_slice_size, DEFAULT_SLICE_SIZE);
    assert_eq!(p1.watermark_pct, DEFAULT_WATERMARK_PCT);
    assert_eq!(p1.next_value, 1);

    // 2. SGTIN-96 pool with custom slice size and watermark_pct.
    let (s2, p2_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "name": "global-sgtin-items",
            "scheme": "SGTIN_96",
            "prefix": "0361234500001",
            "min_value": 100,
            "max_value": 1_000_000,
            "default_slice_size": 250,
            "watermark_pct": 80
        })),
    )
    .await;
    assert_eq!(s2, 201, "SGTIN-96 pool creation failed: {p2_json}");
    let p2: SerialPoolRecord = serde_json::from_value(p2_json).expect("deserialize pool");
    assert_eq!(p2.scheme, SerialScheme::Sgtin96);
    assert_eq!(p2.default_slice_size, 250);
    assert_eq!(p2.watermark_pct, 80);
    assert_eq!(p2.next_value, 100);

    // 3. GENERIC_NUMERIC and DPP_NUMERIC pools.
    let (s3, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "name": "generic-batch",
            "scheme": "GENERIC_NUMERIC",
            "max_value": 50_000,
            "step": 2,
            "default_slice_size": 500
        })),
    )
    .await;
    assert_eq!(s3, 201);

    let (s4, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "name": "eu-dpp-batteries",
            "scheme": "DPP_NUMERIC",
            "prefix": "DPP-EU-2026-",
            "max_value": 10_000_000
        })),
    )
    .await;
    assert_eq!(s4, 201);

    // List and get pools.
    let (ls, list_json) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(ls, 200);
    assert_eq!(list_json.as_array().expect("pool list").len(), 4);

    let (gs, get_json) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/serial-pools/{}", p1.id),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(gs, 200);
    assert_eq!(get_json["id"], p1.id);

    // Negative boundary checks: invalid SSCC prefix, watermark_pct out of 1..=99, oversized name/prefix.
    let (bad_sscc, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "name": "bad-sscc",
            "scheme": "SSCC_18",
            "prefix": "ABC",
            "max_value": 1000
        })),
    )
    .await;
    assert_eq!(bad_sscc, 400);

    let (bad_wm, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "name": "bad-wm",
            "scheme": "GENERIC_NUMERIC",
            "max_value": 1000,
            "watermark_pct": 100
        })),
    )
    .await;
    assert_eq!(bad_wm, 400);

    let oversized_name = "x".repeat(MAX_SERIAL_POOL_NAME_LEN + 1);
    let (bad_name, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "name": oversized_name,
            "scheme": "GENERIC_NUMERIC",
            "max_value": 1000
        })),
    )
    .await;
    assert_eq!(bad_name, 400);

    let oversized_prefix = "p".repeat(MAX_SERIAL_PREFIX_LEN + 1);
    let (bad_prefix, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "name": "bad-prefix",
            "scheme": "DPP_NUMERIC",
            "prefix": oversized_prefix,
            "max_value": 1000
        })),
    )
    .await;
    assert_eq!(bad_prefix, 400);

    hub.shutdown().await;
}

async fn create_edge_node(addr: SocketAddr, bearer: &str, site_id: &str, hostname: &str) -> String {
    let (s, body) = http_json(
        addr,
        "POST",
        &format!("/api/v1/sites/{site_id}/edge-nodes"),
        Some(bearer),
        Some(&json!({"hostname": hostname, "display_name": hostname})),
    )
    .await;
    assert_eq!(s, 201, "create edge node failed: {body}");
    body["id"].as_str().expect("edge node id").to_owned()
}

async fn create_user_with_role(
    addr: SocketAddr,
    admin: &str,
    username: &str,
    role: &str,
    scope_type: &str,
    scope_id: &str,
) -> String {
    let (us, ubody) = http_json(
        addr,
        "POST",
        "/api/v1/users",
        Some(admin),
        Some(&json!({"username": username, "display_name": username})),
    )
    .await;
    assert_eq!(us, 201, "create user failed: {ubody}");
    let user_id = ubody["id"].as_str().expect("user id");

    let (rs, rbody) = http_json(
        addr,
        "POST",
        "/api/v1/rbac/assignments",
        Some(admin),
        Some(&json!({
            "user_id": user_id,
            "role": role,
            "scope_type": scope_type,
            "scope_id": scope_id,
        })),
    )
    .await;
    assert_eq!(rs, 201, "create rbac assignment failed: {rbody}");

    let (ss, sbody) = http_json(
        addr,
        "POST",
        &format!("/api/v1/users/{user_id}/sessions"),
        Some(admin),
        None,
    )
    .await;
    assert_eq!(ss, 201, "issue session failed: {sbody}");
    sbody["token"].as_str().expect("session token").to_owned()
}

#[tokio::test]
async fn concurrent_allocations_across_sites_produce_strictly_disjoint_slices() {
    let hub = TestHub::start().await;
    let admin = bootstrap_admin(hub.addr()).await;

    let (ts, tenant) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/tenants",
        Some(&admin),
        Some(&json!({"slug": "concurrent-co", "name": "Concurrent Co"})),
    )
    .await;
    assert_eq!(ts, 201);
    let tenant_id = tenant["id"].as_str().expect("tenant id").to_owned();

    let (s1, site_a) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin),
        Some(&json!({"slug": "lyon", "name": "Lyon"})),
    )
    .await;
    assert_eq!(s1, 201);
    let site_a_id = site_a["id"].as_str().expect("site a id").to_owned();

    let (s2, site_b) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin),
        Some(&json!({"slug": "munich", "name": "Munich"})),
    )
    .await;
    assert_eq!(s2, 201);
    let site_b_id = site_b["id"].as_str().expect("site b id").to_owned();

    let nodes = [
        create_edge_node(hub.addr(), &admin, &site_a_id, "edge-lyon-1").await,
        create_edge_node(hub.addr(), &admin, &site_a_id, "edge-lyon-2").await,
        create_edge_node(hub.addr(), &admin, &site_b_id, "edge-munich-1").await,
        create_edge_node(hub.addr(), &admin, &site_b_id, "edge-munich-2").await,
    ];

    let (ps, pool_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "name": "multi-site-sscc",
            "scheme": "SSCC_18",
            "prefix": "3612345",
            "min_value": 1,
            "max_value": 100_000,
            "default_slice_size": 50
        })),
    )
    .await;
    assert_eq!(ps, 201);
    let pool_id = pool_json["id"].as_str().expect("pool id").to_owned();

    let principal = hub
        .store
        .authenticate_bearer(&admin)
        .await
        .expect("authenticate admin principal");

    let barrier = Arc::new(Barrier::new(CONCURRENT_REQUESTS));
    let mut handles = Vec::with_capacity(CONCURRENT_REQUESTS);

    for idx in 0..CONCURRENT_REQUESTS {
        let store = hub.store.clone();
        let actor = principal.clone();
        let pid = pool_id.clone();
        let edge_id = nodes[idx % nodes.len()].clone();
        let gate = Arc::clone(&barrier);
        handles.push(tokio::spawn(async move {
            gate.wait().await;
            store
                .allocate_serial_lease_at(
                    &actor,
                    &pid,
                    &AllocateSerialLeaseRequest {
                        edge_node_id: edge_id,
                        slice_size: None,
                        advisory_ttl_secs: None,
                    },
                    1_750_000_000,
                )
                .await
                .expect("concurrent allocation should succeed")
        }));
    }

    let mut leases = Vec::with_capacity(CONCURRENT_REQUESTS);
    for h in handles {
        leases.push(h.await.expect("allocation task joined"));
    }
    leases.sort_by_key(|l| l.range_start);

    assert_eq!(leases.len(), CONCURRENT_REQUESTS);
    for (idx, lease) in leases.iter().enumerate() {
        let expected_start = 1_i64 + i64::try_from(idx).expect("idx") * 50;
        let expected_end = expected_start + 49;
        assert_eq!(lease.range_start, expected_start);
        assert_eq!(lease.range_end, expected_end);
        assert_eq!(lease.cursor, expected_start);
        assert_eq!(lease.status, SerialLeaseStatus::Active);
    }

    let pool_after = hub
        .store
        .get_serial_pool(&pool_id)
        .await
        .expect("fetch pool");
    assert_eq!(pool_after.next_value, 1_201);

    hub.shutdown().await;
}

#[tokio::test]
async fn unreturned_leases_are_never_reissued_after_multi_day_simulated_outage() {
    let hub = TestHub::start().await;
    let admin = bootstrap_admin(hub.addr()).await;

    let (_, tenant) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/tenants",
        Some(&admin),
        Some(&json!({"slug": "outage-co", "name": "Outage Co"})),
    )
    .await;
    let tenant_id = tenant["id"].as_str().expect("tenant id");
    let (_, site) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin),
        Some(&json!({"slug": "bordeaux", "name": "Bordeaux"})),
    )
    .await;
    let site_id = site["id"].as_str().expect("site id");
    let edge_a = create_edge_node(hub.addr(), &admin, site_id, "edge-a").await;
    let edge_b = create_edge_node(hub.addr(), &admin, site_id, "edge-b").await;

    let (ps, pool_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "site_id": site_id,
            "name": "small-outage-pool",
            "scheme": "GENERIC_NUMERIC",
            "min_value": 1,
            "max_value": 200,
            "default_slice_size": 100
        })),
    )
    .await;
    assert_eq!(ps, 201);
    let pool_id = pool_json["id"].as_str().expect("pool id");

    let actor = hub
        .store
        .authenticate_bearer(&admin)
        .await
        .expect("authenticate admin");

    let t0 = 1_750_000_000_u64;
    let lease_a = hub
        .store
        .allocate_serial_lease_at(
            &actor,
            pool_id,
            &AllocateSerialLeaseRequest {
                edge_node_id: edge_a.clone(),
                slice_size: Some(100),
                advisory_ttl_secs: Some(3_600),
            },
            t0,
        )
        .await
        .expect("first slice allocated");
    assert_eq!((lease_a.range_start, lease_a.range_end), (1, 100));

    // Simulate a 30-day WAN outage (far beyond advisory expires_at) with zero sleep.
    let t_plus_30_days = t0 + 30 * 86_400;
    let lease_b = hub
        .store
        .allocate_serial_lease_at(
            &actor,
            pool_id,
            &AllocateSerialLeaseRequest {
                edge_node_id: edge_b.clone(),
                slice_size: Some(100),
                advisory_ttl_secs: Some(3_600),
            },
            t_plus_30_days,
        )
        .await
        .expect("second slice allocated");
    assert_eq!((lease_b.range_start, lease_b.range_end), (101, 200));

    // Original unreturned lease remains ACTIVE and untouched.
    let reloaded_a = hub
        .store
        .get_serial_lease(&lease_a.id)
        .await
        .expect("reload lease_a");
    assert_eq!(reloaded_a.status, SerialLeaseStatus::Active);

    // Even 90 days later when the pool is exhausted, unreturned slices are NEVER reissued.
    let t_plus_90_days = t0 + 90 * 86_400;
    let exhausted = hub
        .store
        .allocate_serial_lease_at(
            &actor,
            pool_id,
            &AllocateSerialLeaseRequest {
                edge_node_id: edge_b,
                slice_size: Some(10),
                advisory_ttl_secs: None,
            },
            t_plus_90_days,
        )
        .await;
    assert!(
        matches!(exhausted, Err(HubError::Conflict(_))),
        "expected Conflict on exhausted pool, got {exhausted:?}"
    );

    hub.shutdown().await;
}

#[tokio::test]
async fn explicit_return_and_exhaustion_record_final_cursor_without_reissuing_serials() {
    let hub = TestHub::start().await;
    let admin = bootstrap_admin(hub.addr()).await;

    let (_, tenant) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/tenants",
        Some(&admin),
        Some(&json!({"slug": "audit-co", "name": "Audit Co"})),
    )
    .await;
    let tenant_id = tenant["id"].as_str().expect("tenant id");
    let (_, site) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin),
        Some(&json!({"slug": "nantes", "name": "Nantes"})),
    )
    .await;
    let site_id = site["id"].as_str().expect("site id");
    let edge = create_edge_node(hub.addr(), &admin, site_id, "edge-nantes-1").await;

    let (ps, pool_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "site_id": site_id,
            "name": "dpp-audit-pool",
            "scheme": "DPP_NUMERIC",
            "min_value": 1,
            "max_value": 300,
            "default_slice_size": 100
        })),
    )
    .await;
    assert_eq!(ps, 201);
    let pool_id = pool_json["id"].as_str().expect("pool id");

    let (a1, l1_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-pools/{pool_id}/leases"),
        Some(&admin),
        Some(&json!({"edge_node_id": edge})),
    )
    .await;
    assert_eq!(a1, 201);
    let l1: SerialLeaseRecord = serde_json::from_value(l1_json).expect("lease 1");
    assert_eq!((l1.range_start, l1.range_end), (1, 100));

    let (a2, l2_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-pools/{pool_id}/leases"),
        Some(&admin),
        Some(&json!({"edge_node_id": edge})),
    )
    .await;
    assert_eq!(a2, 201);
    let l2: SerialLeaseRecord = serde_json::from_value(l2_json).expect("lease 2");
    assert_eq!((l2.range_start, l2.range_end), (101, 200));

    // Reject oversized close reason and out-of-bounds cursor.
    let (bad_reason, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-leases/{}/close", l1.id),
        Some(&admin),
        Some(&json!({
            "disposition": "RELEASED",
            "final_cursor": 38,
            "reason": "r".repeat(MAX_CLOSE_REASON_LEN + 1)
        })),
    )
    .await;
    assert_eq!(bad_reason, 400);

    let (bad_cursor, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-leases/{}/close", l1.id),
        Some(&admin),
        Some(&json!({
            "disposition": "RELEASED",
            "final_cursor": 102
        })),
    )
    .await;
    assert_eq!(bad_cursor, 400);

    // Explicitly release lease 1 at final_cursor 38 (37 serials consumed: 1..=37).
    let (c1, closed1_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-leases/{}/close", l1.id),
        Some(&admin),
        Some(&json!({
            "disposition": "RELEASED",
            "final_cursor": 38,
            "reason": "line maintenance shutdown"
        })),
    )
    .await;
    assert_eq!(c1, 200, "release failed: {closed1_json}");
    let closed1: SerialLeaseRecord = serde_json::from_value(closed1_json).expect("closed lease 1");
    assert_eq!(closed1.status, SerialLeaseStatus::Released);
    assert_eq!(closed1.cursor, 38);
    assert_eq!(closed1.consumed_count, 37);
    assert!(closed1.closed_at.is_some());
    assert_eq!(
        closed1.close_reason.as_deref(),
        Some("line maintenance shutdown")
    );

    // Double-closing returns 409 Conflict.
    let (dup_close, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-leases/{}/close", l1.id),
        Some(&admin),
        Some(&json!({"disposition": "EXHAUSTED"})),
    )
    .await;
    assert_eq!(dup_close, 409);

    // Explicitly exhaust lease 2 (defaults final_cursor to range_end + step = 201).
    let (c2, closed2_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-leases/{}/close", l2.id),
        Some(&admin),
        Some(&json!({"disposition": "EXHAUSTED"})),
    )
    .await;
    assert_eq!(c2, 200);
    let closed2: SerialLeaseRecord = serde_json::from_value(closed2_json).expect("closed lease 2");
    assert_eq!(closed2.status, SerialLeaseStatus::Exhausted);
    assert_eq!(closed2.cursor, 201);
    assert_eq!(closed2.consumed_count, 100);

    // Next allocation starts at 201..=300; never re-issues serials from lease 1 or 2.
    let (a3, l3_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-pools/{pool_id}/leases"),
        Some(&admin),
        Some(&json!({"edge_node_id": edge})),
    )
    .await;
    assert_eq!(a3, 201);
    let l3: SerialLeaseRecord = serde_json::from_value(l3_json).expect("lease 3");
    assert_eq!((l3.range_start, l3.range_end), (201, 300));

    // Status filter query on lease inspection endpoint.
    let (fs, active_list) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/serial-pools/{pool_id}/leases?status=ACTIVE"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(fs, 200);
    assert_eq!(active_list.as_array().expect("active list").len(), 1);
    assert_eq!(active_list[0]["id"], l3.id);

    // Audit ledger captured all lease lifecycle events.
    let (ls, ledger_json) = http_json(
        hub.addr(),
        "GET",
        "/api/v1/audit/ledger?limit=50",
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(ls, 200);
    let event_types: Vec<&str> = ledger_json
        .as_array()
        .expect("ledger array")
        .iter()
        .filter_map(|e| e["event_type"].as_str())
        .collect();
    assert!(event_types.contains(&"SERIAL_POOL_CREATED"));
    assert!(event_types.contains(&"SERIAL_LEASE_ALLOCATED"));
    assert!(event_types.contains(&"SERIAL_LEASE_RELEASED"));
    assert!(event_types.contains(&"SERIAL_LEASE_EXHAUSTED"));

    hub.shutdown().await;
}

#[tokio::test]
async fn standalone_pool_migration_records_high_water_mark_before_first_hub_slice() {
    let hub = TestHub::start().await;
    let admin = bootstrap_admin(hub.addr()).await;

    let (_, tenant) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/tenants",
        Some(&admin),
        Some(&json!({"slug": "migrate-co", "name": "Migrate Co"})),
    )
    .await;
    let tenant_id = tenant["id"].as_str().expect("tenant id");
    let (_, site) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/sites"),
        Some(&admin),
        Some(&json!({"slug": "toulouse", "name": "Toulouse"})),
    )
    .await;
    let site_id = site["id"].as_str().expect("site id");
    let edge_a = create_edge_node(hub.addr(), &admin, site_id, "edge-legacy-a").await;
    let edge_b = create_edge_node(hub.addr(), &admin, site_id, "edge-legacy-b").await;

    let (ps, pool_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{tenant_id}/serial-pools"),
        Some(&admin),
        Some(&json!({
            "site_id": site_id,
            "name": "legacy-sscc-migration",
            "scheme": "SSCC_18",
            "prefix": "3612345",
            "min_value": 1,
            "max_value": 100_000,
            "default_slice_size": 500
        })),
    )
    .await;
    assert_eq!(ps, 201);
    let pool_id = pool_json["id"].as_str().expect("pool id");

    // Edge A printed standalone serials up to 42_000; first Hub slice must start at 42_001.
    let (m1, m1_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-pools/{pool_id}/migrations"),
        Some(&admin),
        Some(&json!({
            "edge_node_id": edge_a,
            "high_water_mark": 42_000
        })),
    )
    .await;
    assert_eq!(m1, 201, "migration 1 failed: {m1_json}");
    let mig1: MigrateStandalonePoolResponse =
        serde_json::from_value(m1_json).expect("deserialize migration 1");
    assert_eq!(mig1.migration.reported_high_water_mark, 42_000);
    assert_eq!(mig1.migration.pool_next_value_before, 1);
    assert_eq!(mig1.migration.pool_next_value_after, 42_501);
    assert_eq!(mig1.initial_lease.range_start, 42_001);
    assert_eq!(mig1.initial_lease.range_end, 42_500);
    assert_eq!(mig1.migration.initial_lease_id, mig1.initial_lease.id);

    // Edge B had a lower standalone HWM (12_000); pool next_value never rewinds, starts at 42_501.
    let (m2, m2_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-pools/{pool_id}/migrations"),
        Some(&admin),
        Some(&json!({
            "edge_node_id": edge_b,
            "high_water_mark": 12_000
        })),
    )
    .await;
    assert_eq!(m2, 201);
    let mig2: MigrateStandalonePoolResponse =
        serde_json::from_value(m2_json).expect("deserialize migration 2");
    assert_eq!(mig2.initial_lease.range_start, 42_501);
    assert_eq!(mig2.initial_lease.range_end, 43_000);

    // Re-migrating the same edge node on the same pool returns 409 Conflict.
    let (dup_m, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-pools/{pool_id}/migrations"),
        Some(&admin),
        Some(&json!({
            "edge_node_id": edge_a,
            "high_water_mark": 50_000
        })),
    )
    .await;
    assert_eq!(dup_m, 409);

    let (lm, list_json) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/serial-pools/{pool_id}/migrations"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(lm, 200);
    assert_eq!(list_json.as_array().expect("migrations list").len(), 2);

    hub.shutdown().await;
}

#[tokio::test]
async fn rbac_enforces_tenant_and_site_scope_on_pools_and_leases() {
    let hub = TestHub::start().await;
    let admin = bootstrap_admin(hub.addr()).await;

    let (_, t1) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/tenants",
        Some(&admin),
        Some(&json!({"slug": "tenant-one", "name": "Tenant One"})),
    )
    .await;
    let t1_id = t1["id"].as_str().expect("t1 id").to_owned();

    let (_, t2) = http_json(
        hub.addr(),
        "POST",
        "/api/v1/tenants",
        Some(&admin),
        Some(&json!({"slug": "tenant-two", "name": "Tenant Two"})),
    )
    .await;
    let t2_id = t2["id"].as_str().expect("t2 id").to_owned();

    let (_, site_a) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{t1_id}/sites"),
        Some(&admin),
        Some(&json!({"slug": "site-a", "name": "Site A"})),
    )
    .await;
    let site_a_id = site_a["id"].as_str().expect("site a id").to_owned();

    let (_, site_b) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{t1_id}/sites"),
        Some(&admin),
        Some(&json!({"slug": "site-b", "name": "Site B"})),
    )
    .await;
    let site_b_id = site_b["id"].as_str().expect("site b id").to_owned();

    let edge_a = create_edge_node(hub.addr(), &admin, &site_a_id, "edge-site-a").await;
    let edge_b = create_edge_node(hub.addr(), &admin, &site_b_id, "edge-site-b").await;

    let site_a_admin = create_user_with_role(
        hub.addr(),
        &admin,
        "site-a-admin",
        "SITE_ADMIN",
        "SITE",
        &site_a_id,
    )
    .await;
    let site_a_auditor = create_user_with_role(
        hub.addr(),
        &admin,
        "site-a-auditor",
        "AUDITOR",
        "SITE",
        &site_a_id,
    )
    .await;
    let site_a_operator = create_user_with_role(
        hub.addr(),
        &admin,
        "site-a-operator",
        "OPERATOR",
        "SITE",
        &site_a_id,
    )
    .await;
    let tenant1_admin = create_user_with_role(
        hub.addr(),
        &admin,
        "tenant1-admin",
        "SITE_ADMIN",
        "TENANT",
        &t1_id,
    )
    .await;

    // site_a_admin can create a pool in site_a, but NOT in site_b, tenant-wide, or tenant 2.
    let (ok_a, pool_a_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{t1_id}/serial-pools"),
        Some(&site_a_admin),
        Some(&json!({
            "site_id": site_a_id,
            "name": "site-a-pool",
            "scheme": "GENERIC_NUMERIC",
            "max_value": 10_000
        })),
    )
    .await;
    assert_eq!(ok_a, 201);
    let pool_a_id = pool_a_json["id"].as_str().expect("pool a id").to_owned();

    let (deny_b, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{t1_id}/serial-pools"),
        Some(&site_a_admin),
        Some(&json!({
            "site_id": site_b_id,
            "name": "site-b-pool-denied",
            "scheme": "GENERIC_NUMERIC",
            "max_value": 10_000
        })),
    )
    .await;
    assert_eq!(deny_b, 403);

    let (deny_tenant_wide, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{t1_id}/serial-pools"),
        Some(&site_a_admin),
        Some(&json!({
            "name": "tenant-wide-denied",
            "scheme": "GENERIC_NUMERIC",
            "max_value": 10_000
        })),
    )
    .await;
    assert_eq!(deny_tenant_wide, 403);

    let (deny_t2, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{t2_id}/serial-pools"),
        Some(&tenant1_admin),
        Some(&json!({
            "name": "t2-denied",
            "scheme": "GENERIC_NUMERIC",
            "max_value": 10_000
        })),
    )
    .await;
    assert_eq!(deny_t2, 403);

    // tenant1_admin inherits downward and creates a pool in site_b.
    let (ok_b, pool_b_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/tenants/{t1_id}/serial-pools"),
        Some(&tenant1_admin),
        Some(&json!({
            "site_id": site_b_id,
            "name": "site-b-pool",
            "scheme": "GENERIC_NUMERIC",
            "max_value": 10_000
        })),
    )
    .await;
    assert_eq!(ok_b, 201);
    let pool_b_id = pool_b_json["id"].as_str().expect("pool b id").to_owned();

    // Cross-site edge node rejected when allocating from site-scoped pool_a.
    let (cross_edge, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-pools/{pool_a_id}/leases"),
        Some(&site_a_admin),
        Some(&json!({"edge_node_id": edge_b})),
    )
    .await;
    assert_eq!(cross_edge, 400);

    // Valid lease allocation on site_a.
    let (alloc_a, lease_a_json) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-pools/{pool_a_id}/leases"),
        Some(&site_a_admin),
        Some(&json!({"edge_node_id": edge_a})),
    )
    .await;
    assert_eq!(alloc_a, 201);
    let lease_a_id = lease_a_json["id"].as_str().expect("lease a id");

    // site_a_auditor can inspect site_a pool & leases, cannot mutate, cannot see site_b.
    let (aud_get_a, _) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/serial-pools/{pool_a_id}/leases"),
        Some(&site_a_auditor),
        None,
    )
    .await;
    assert_eq!(aud_get_a, 200);

    let (aud_get_lease_a, _) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/serial-leases/{lease_a_id}"),
        Some(&site_a_auditor),
        None,
    )
    .await;
    assert_eq!(aud_get_lease_a, 200);

    let (aud_deny_alloc, _) = http_json(
        hub.addr(),
        "POST",
        &format!("/api/v1/serial-pools/{pool_a_id}/leases"),
        Some(&site_a_auditor),
        Some(&json!({"edge_node_id": edge_a})),
    )
    .await;
    assert_eq!(aud_deny_alloc, 403);

    let (aud_deny_b, _) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/serial-pools/{pool_b_id}/leases"),
        Some(&site_a_auditor),
        None,
    )
    .await;
    assert_eq!(aud_deny_b, 403);

    // site_a_admin listing pools under tenant 1 only sees site_a's pool.
    let (list_a, pools_for_a) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/tenants/{t1_id}/serial-pools"),
        Some(&site_a_admin),
        None,
    )
    .await;
    assert_eq!(list_a, 200);
    let visible_ids: Vec<&str> = pools_for_a
        .as_array()
        .expect("visible pools")
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    assert_eq!(visible_ids, vec![pool_a_id.as_str()]);

    // site_a_operator is denied both creation and lease inspection.
    let (op_deny_get, _) = http_json(
        hub.addr(),
        "GET",
        &format!("/api/v1/serial-pools/{pool_a_id}/leases"),
        Some(&site_a_operator),
        None,
    )
    .await;
    assert_eq!(op_deny_get, 403);

    hub.shutdown().await;
}
