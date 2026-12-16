//! The loopback edge client talks to a real `zetik-edge` server and refuses remote hosts.

use std::net::SocketAddr;
use std::sync::Arc;

use tempfile::tempdir;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig, SystemClock};
use zetik_os::{
    ApplianceHost, DEFAULT_EDGE_PORT, EdgeClient, EdgeEndpoint, FileApplianceHost, FileHostConfig,
    OsError,
};

#[test]
fn endpoints_must_be_loopback() {
    let remote = SocketAddr::from(([10, 0, 0, 7], DEFAULT_EDGE_PORT));
    assert!(matches!(
        EdgeEndpoint::new(remote),
        Err(OsError::NonLoopbackEndpoint { .. })
    ));
    let v6 = "[::1]:4175".parse().expect("addr");
    assert!(EdgeEndpoint::new(v6).is_ok());
    assert_eq!(
        EdgeEndpoint::default().addr(),
        SocketAddr::from(([127, 0, 0, 1], 4175))
    );
}

#[test]
fn hosts_report_their_configured_edge_endpoint() {
    let dir = tempdir().expect("tempdir");
    let endpoint = EdgeEndpoint::new(SocketAddr::from(([127, 0, 0, 1], 9999))).expect("endpoint");
    let host = FileApplianceHost::create(
        dir.path(),
        FileHostConfig {
            edge_endpoint: endpoint,
            ..FileHostConfig::default()
        },
    )
    .expect("host");
    assert_eq!(host.edge_endpoint(), endpoint);
}

#[test]
fn unsafe_paths_and_credentials_are_rejected_before_connecting() {
    let client = EdgeClient::new(EdgeEndpoint::default());
    for path in ["healthz", "/a b", "/a\r\nX-Injected: 1"] {
        assert!(
            matches!(client.get(path, None), Err(OsError::InvalidValue { .. })),
            "{path:?}"
        );
    }
    assert!(matches!(
        client.get("/healthz", Some("abc\r\nX: y")),
        Err(OsError::InvalidValue { .. })
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn health_check_reaches_a_live_edge_server() {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(SystemClock);
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        CompositeSigningKey::generate(SuiteId::Ed25519MlDsa65).expect("key"),
        clock.clone(),
    )
    .expect("store");
    let handle = EdgeServer::new(store, clock, EdgeServerConfig::default())
        .expect("server")
        .spawn(SocketAddr::from(([127, 0, 0, 1], 0)))
        .await
        .expect("spawn");

    let endpoint = EdgeEndpoint::new(handle.local_addr()).expect("loopback endpoint");
    let response =
        tokio::task::spawn_blocking(move || EdgeClient::new(endpoint).get("/healthz", None))
            .await
            .expect("join")
            .expect("healthz");
    assert!(response.is_success(), "status {}", response.status);
    let body = String::from_utf8(response.body).expect("utf-8");
    assert!(body.contains("\"status\":\"ok\""), "{body}");
}

#[test]
fn a_closed_port_is_an_io_error() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    drop(listener);
    let client = EdgeClient::new(EdgeEndpoint::new(addr).expect("endpoint"));
    assert!(matches!(
        client.get("/healthz", None),
        Err(OsError::Io { .. })
    ));
}
