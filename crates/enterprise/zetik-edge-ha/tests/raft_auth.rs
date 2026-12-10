//! Integration tests for Raft RPC HMAC-SHA256 authentication and non-loopback enforcement.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests assert Raft RPC authentication invariants with expect"
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{CreatePrinterPoolInput, EdgeStore, EdgeStoreConfig, ManualClock};
use zetik_edge_ha::{HaError, HaMutationGuardHook, HaNode, HaNodeConfig, NodeRole, PeerInfo};

fn unique_db_path(node_id: u64) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!(
        "zetik-raft-auth-{}-n{node_id}.db",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&p);
    p
}

async fn send_raw_post(
    addr: SocketAddr,
    path: &str,
    auth_header: Option<&str>,
    body: &[u8],
) -> u16 {
    let mut stream = TcpStream::connect(addr).await.expect("connect Raft RPC");
    let auth_line = auth_header
        .map(|h| format!("x-zetik-raft-auth: {h}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\n{auth_line}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(req.as_bytes()).await.expect("write head");
    stream.write_all(body).await.expect("write body");
    stream.flush().await.expect("flush");

    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).await.expect("read resp");
    let text = String::from_utf8_lossy(&resp);
    text.lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .expect("parse HTTP status code")
}

#[test]
fn non_loopback_raft_bind_requires_cluster_auth_secret_and_redacts_debug() {
    let mut cfg = HaNodeConfig::edge("auth-cluster", 1);
    cfg.raft_bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 4190);
    cfg.cluster_auth_secret = None;

    let err = cfg
        .validate()
        .expect_err("non-loopback raft_bind_addr without cluster_auth_secret must fail");
    assert!(matches!(err, HaError::InvalidConfig(_)));

    let secret = [0xAB_u8; 32];
    cfg.cluster_auth_secret = Some(secret);
    cfg.validate()
        .expect("non-loopback raft_bind_addr with cluster_auth_secret must validate");

    let debug_str = format!("{cfg:?}");
    assert!(
        debug_str.contains("[REDACTED]"),
        "HaNodeConfig Debug must redact cluster_auth_secret: {debug_str}"
    );
    assert!(
        !debug_str.contains("171"),
        "secret byte value 0xAB (171) must never appear in Debug: {debug_str}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn raft_rpc_rejects_unauthenticated_and_tampered_requests_and_allows_authenticated_cluster() {
    let secret = [0x5A_u8; 32];
    let clock = Arc::new(ManualClock::new(1_735_000_000_000));
    let make_key = || {
        CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[0x43_u8; 64])
            .expect("deterministic composite key")
    };

    let db1 = unique_db_path(1);
    let db2 = unique_db_path(2);

    let (p1, h1) = HaMutationGuardHook::new_prewired();
    let mut sc1 = EdgeStoreConfig::new(&db1);
    sc1.mutation_hook = h1;
    let s1 = EdgeStore::open(&sc1, make_key(), clock.clone()).expect("open s1");
    let mut cfg1 = HaNodeConfig::edge("auth-3node", 1);
    cfg1.cluster_auth_secret = Some(secret);
    let n1 = HaNode::start_with_ports(cfg1, Some(s1), p1)
        .await
        .expect("start node 1");

    let (p2, h2) = HaMutationGuardHook::new_prewired();
    let mut sc2 = EdgeStoreConfig::new(&db2);
    sc2.mutation_hook = h2;
    let s2 = EdgeStore::open(&sc2, make_key(), clock).expect("open s2");
    let mut cfg2 = HaNodeConfig::edge("auth-3node", 2);
    cfg2.cluster_auth_secret = Some(secret);
    let n2 = HaNode::start_with_ports(cfg2, Some(s2), p2)
        .await
        .expect("start node 2");

    let (p3, _) = HaMutationGuardHook::new_prewired();
    let mut cfg3 = HaNodeConfig::witness("auth-3node", 3);
    cfg3.cluster_auth_secret = Some(secret);
    let n3 = HaNode::start_with_ports(cfg3, None, p3)
        .await
        .expect("start witness 3");

    // 1. Missing X-Zetik-Raft-Auth header -> 401 Unauthorized.
    let status_missing = send_raw_post(n1.raft_addr(), "/raft/append", None, b"{}").await;
    assert_eq!(status_missing, 401);

    // 2. Tampered / wrong MAC -> 401 Unauthorized.
    let bad_mac = "00".repeat(32);
    let status_bad = send_raw_post(n1.raft_addr(), "/raft/vote", Some(&bad_mac), b"{}").await;
    assert_eq!(status_bad, 401);

    // 3. Authenticated 3-voter cluster initializes, elects a leader, and replicates writes.
    let peers = vec![
        PeerInfo {
            node_id: 1,
            raft_addr: n1.raft_addr().to_string(),
            http_url: None,
            role: NodeRole::Edge,
        },
        PeerInfo {
            node_id: 2,
            raft_addr: n2.raft_addr().to_string(),
            http_url: None,
            role: NodeRole::Edge,
        },
        PeerInfo {
            node_id: 3,
            raft_addr: n3.raft_addr().to_string(),
            http_url: None,
            role: NodeRole::Witness,
        },
    ];
    n1.initialize_cluster(&peers)
        .await
        .expect("initialize authenticated cluster");

    let leader_event = n1
        .wait_for_leader(Duration::from_secs(5))
        .await
        .expect("authenticated cluster must elect leader");
    let leader_id = leader_event.leader_id.expect("leader id");
    let leader = if leader_id == 1 { &n1 } else { &n2 };
    let _ = leader
        .wait_until_leader(Duration::from_secs(3))
        .await
        .expect("leader acquires quorum lease");

    let pool = leader
        .create_printer_pool(CreatePrinterPoolInput {
            id: Some("pool-auth".to_owned()),
            site_id: "site-auth".to_owned(),
            name: "Authenticated Pool".to_owned(),
            failover_policy: "ACTIVE_STANDBY".to_owned(),
            max_in_flight: 1,
        })
        .await
        .expect("authenticated Raft replication must succeed");
    assert_eq!(pool.id, "pool-auth");

    let _ = n3.shutdown().await;
    let _ = n2.shutdown().await;
    let _ = n1.shutdown().await;
    let _ = std::fs::remove_file(&db1);
    let _ = std::fs::remove_file(&db2);
}
