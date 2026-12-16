//! Integration tests for `zetik-edge` production fail-closed guards, rate limiting, and security headers.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests assert edge hardening invariants with expect"
)]

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use tempfile::tempdir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig, SystemClock};
use zetik_http_guard::{
    FixedRateLimitClock, HSTS_HEADER_VALUE, RateLimitClock, RateLimitConfig, RateLimitRule,
    WASM_COMPATIBLE_CSP, ZetikEnv,
};

fn run_edge_bin(args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_zetik-edge"));
    cmd.env_clear();
    cmd.env("ZETIK_ENV", "production");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.args(args);
    cmd.output().expect("spawn zetik-edge binary")
}

#[test]
fn edge_binary_fails_closed_in_production_for_every_insecure_setting() {
    let dir = tempdir().expect("tempdir");
    let db = dir.path().join("edge.db");
    let db_str = db.to_str().expect("utf8 path");

    // 1. --loopback-relay is forbidden in production.
    let out = run_edge_bin(&["serve", "--db", db_str, "--loopback-relay"], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--loopback-relay"));

    // 2. Non-Secure session cookies are forbidden in production.
    let out = run_edge_bin(
        &["serve", "--db", db_str],
        &[("ZETIK_EDGE_COOKIE_SECURE", "false")],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ZETIK_EDGE_COOKIE_SECURE"));

    // 3. Non-loopback HTTP bind without ZETIK_TRUSTED_PROXY=true is forbidden.
    let out = run_edge_bin(&["serve", "--db", db_str, "--bind", "0.0.0.0:4175"], &[]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ZETIK_TRUSTED_PROXY"));

    // 4. Weak cloud tunnel token is forbidden in production.
    let out = run_edge_bin(
        &[
            "serve",
            "--db",
            db_str,
            "--cloud-tunnel-url",
            "wss://relay.example.test:443",
            "--cloud-tunnel-token",
            "weak",
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ZETIK_CLOUD_TUNNEL_TOKEN"));
}

async fn raw_http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: &str,
) -> (u16, String, String) {
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut stream = TcpStream::connect(addr).await.expect("connect");
        let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
        for (k, v) in extra_headers {
            let _ = write!(&mut req, "{k}: {v}\r\n");
        }
        if !body.is_empty() {
            let _ = write!(
                &mut req,
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            );
        }
        req.push_str("\r\n");
        req.push_str(body);
        stream.write_all(req.as_bytes()).await.expect("write");
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).await.expect("read");
        let text = String::from_utf8_lossy(&buf).into_owned();
        let (headers, resp_body) = text.split_once("\r\n\r\n").expect("split");
        let status: u16 = headers
            .lines()
            .next()
            .expect("status line")
            .split_whitespace()
            .nth(1)
            .expect("code")
            .parse()
            .expect("numeric");
        (status, headers.to_owned(), resp_body.to_owned())
    })
    .await
    .expect("HTTP request timed out")
}

fn header_value(raw_headers: &str, name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    for line in raw_headers.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().to_ascii_lowercase() == lower
        {
            return Some(v.trim().to_owned());
        }
    }
    None
}

#[expect(
    clippy::too_many_lines,
    reason = "end-to-end integration test exercises headers, Secure cookies, auth rate limits, NAT station isolation, and HSTS"
)]
#[tokio::test]
async fn edge_server_rate_limits_auth_routes_isolates_stations_and_attaches_headers() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let rl_clock = Arc::new(FixedRateLimitClock::new(1_000_000));
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x21_u8; 64])
        .expect("signing key");
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        key,
        Arc::clone(&clock) as Arc<_>,
    )
    .expect("open store");

    // Verify programmatic production spawn rejects non-Secure cookies.
    let bad_prod_cfg = EdgeServerConfig {
        env: ZetikEnv::Production,
        cookie_secure: false,
        ..EdgeServerConfig::default()
    };
    let bad_server = EdgeServer::new(store.clone(), Arc::clone(&clock) as Arc<_>, bad_prod_cfg)
        .expect("new server");
    let err = bad_server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect_err("production spawn without Secure cookies must fail");
    assert!(err.to_string().contains("Secure"));

    // Spawn hardened server with trusted_proxy=false, cookie_secure=true, tight auth rate limit.
    let cfg = EdgeServerConfig {
        env: ZetikEnv::Production,
        cookie_secure: true,
        trusted_proxy: false,
        rate_limit: RateLimitConfig {
            trusted_proxy: false,
            max_buckets: 64,
            auth_rule: RateLimitRule::new(2, 30_000),
            clock: Arc::clone(&rl_clock) as Arc<dyn RateLimitClock>,
            ..RateLimitConfig::default()
        },
        ..EdgeServerConfig::default()
    };
    let server = EdgeServer::new(store, Arc::clone(&clock) as Arc<_>, cfg).expect("new server");
    let handle = server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn server");
    let addr = handle.local_addr();

    // 1. Security headers on /healthz (no HSTS since native_tls=false and trusted_proxy=false).
    let (status, headers, _) = raw_http(addr, "GET", "/healthz", &[], "").await;
    assert_eq!(status, 200);
    assert_eq!(
        header_value(&headers, "x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(
        header_value(&headers, "x-frame-options").as_deref(),
        Some("DENY")
    );
    assert_eq!(
        header_value(&headers, "referrer-policy").as_deref(),
        Some("no-referrer")
    );
    assert_eq!(
        header_value(&headers, "content-security-policy").as_deref(),
        Some(WASM_COMPATIBLE_CSP)
    );
    assert!(header_value(&headers, "strict-transport-security").is_none());

    // 2. Bootstrap + login verifies Secure cookie attribute is set.
    let (boot_code, _, _) = raw_http(
        addr,
        "POST",
        "/api/v1/auth/bootstrap",
        &[],
        r#"{"username":"admin","password":"StrongPassword!2026"}"#,
    )
    .await;
    assert_eq!(boot_code, 201);

    let (login_code, login_headers, _) = raw_http(
        addr,
        "POST",
        "/api/v1/auth/login",
        &[],
        r#"{"username":"admin","password":"StrongPassword!2026"}"#,
    )
    .await;
    assert_eq!(login_code, 200);
    let set_cookie = header_value(&login_headers, "set-cookie").expect("Set-Cookie header");
    assert!(
        set_cookie.contains("; Secure"),
        "expected Secure attribute in Set-Cookie: {set_cookie}"
    );

    // 3. Burst on /api/v1/auth/login with spoofed X-Forwarded-For hits 429 on 3rd attempt.
    let (second_code, _, _) = raw_http(
        addr,
        "POST",
        "/api/v1/auth/login",
        &[("X-Forwarded-For", "198.51.100.1")],
        r#"{"username":"admin","password":"wrong"}"#,
    )
    .await;
    assert_ne!(second_code, 429);

    let (third_code, third_headers, _) = raw_http(
        addr,
        "POST",
        "/api/v1/auth/login",
        &[("X-Forwarded-For", "198.51.100.2")],
        r#"{"username":"admin","password":"wrong"}"#,
    )
    .await;
    assert_eq!(third_code, 429);
    assert_eq!(
        header_value(&third_headers, "retry-after").as_deref(),
        Some("30")
    );

    // 4. Shop-floor NAT isolation: station-1 exhausting its login quota does not block station-2.
    for _ in 0..2 {
        let (code, _, _) = raw_http(
            addr,
            "POST",
            "/api/v1/stations/station-line-1/auth/login",
            &[],
            r#"{"badge":"B001"}"#,
        )
        .await;
        assert_ne!(code, 429);
    }
    let (st1_blocked, _, _) = raw_http(
        addr,
        "POST",
        "/api/v1/stations/station-line-1/auth/login",
        &[],
        r#"{"badge":"B001"}"#,
    )
    .await;
    assert_eq!(st1_blocked, 429);

    let (st2_allowed, _, _) = raw_http(
        addr,
        "POST",
        "/api/v1/stations/station-line-2/auth/login",
        &[],
        r#"{"badge":"B002"}"#,
    )
    .await;
    assert_ne!(st2_allowed, 429);

    handle.shutdown().await;

    // 5. HSTS is attached when trusted_proxy=true.
    let key2 = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x22_u8; 64])
        .expect("signing key");
    let store2 = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge-tp.db")),
        key2,
        Arc::clone(&clock) as Arc<_>,
    )
    .expect("open store2");
    let tp_cfg = EdgeServerConfig {
        env: ZetikEnv::Production,
        cookie_secure: true,
        trusted_proxy: true,
        ..EdgeServerConfig::default()
    };
    let tp_server = EdgeServer::new(store2, clock, tp_cfg).expect("tp server");
    let tp_handle = tp_server
        .spawn(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
        .await
        .expect("spawn tp server");
    let (tp_status, tp_headers, _) =
        raw_http(tp_handle.local_addr(), "GET", "/healthz", &[], "").await;
    assert_eq!(tp_status, 200);
    assert_eq!(
        header_value(&tp_headers, "strict-transport-security").as_deref(),
        Some(HSTS_HEADER_VALUE)
    );
    tp_handle.shutdown().await;
}
