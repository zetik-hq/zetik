//! Printer registration: address check, faulty printers, and removal.
//!
//! Every socket is on loopback. Printers are mock TCP listeners.

// Rust guideline compliant 2026-10-09

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::io::{BufRead as _, BufReader};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;

use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, CreatePrinterEndpointInput, CreatePrinterPoolInput, EdgeServer, EdgeServerConfig,
    EdgeServerHandle, EdgeStore, EdgeStoreConfig, IdempotencyReservation, ReservePrintJobInput,
    SystemClock,
};
use zetik_spool::{PoolRole, VirtualPrinter, VirtualPrinterConfig, VirtualPrinterHandle};

const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// One edge database with an admin key and an operator key.
struct Rig {
    _dir: TempDir,
    db: PathBuf,
    store: EdgeStore,
    admin: String,
    operator: String,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("edge.db");
    let key = CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[161_u8; 64]).expect("key");
    let store =
        EdgeStore::open(&EdgeStoreConfig::new(&db), key, Arc::new(SystemClock)).expect("store");
    let admin = store
        .create_api_key("installer", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    let operator = store
        .create_api_key("operator", ApiKeyScope::Supervise, None, "test-bootstrap")
        .expect("operator key");
    Rig {
        _dir: dir,
        db,
        store,
        admin: format!("Bearer {}", admin.api_key),
        operator: format!("Bearer {}", operator.api_key),
    }
}

impl Rig {
    fn add_pool(&self, pool_id: &str) {
        let _ = self
            .store
            .create_printer_pool(CreatePrinterPoolInput {
                id: Some(pool_id.to_owned()),
                site_id: "site-1".to_owned(),
                name: pool_id.to_owned(),
                failover_policy: "ACTIVE_STANDBY".to_owned(),
                max_in_flight: 1,
            })
            .expect("create pool");
    }

    fn add_printer(&self, pool_id: &str, id: &str, addr: SocketAddr) {
        let _ = self
            .store
            .create_printer_endpoint(CreatePrinterEndpointInput {
                id: Some(id.to_owned()),
                pool_id: pool_id.to_owned(),
                name: format!("{id} name"),
                host: addr.ip().to_string(),
                port: addr.port(),
                protocol: "ZPL".to_owned(),
                role: PoolRole::Primary,
                dpi: 203,
                head_max_um: 50_000_000_000,
            })
            .expect("create printer");
    }

    /// Writes the row that Edge 1.4.0 saved before it refused the address.
    fn insert_old_printer(&self, pool_id: &str, id: &str, host: &str) {
        let conn = rusqlite::Connection::open(&self.db).expect("open database");
        let _ = conn
            .execute(
                "INSERT INTO printer_endpoints
                    (id, pool_id, name, host, port, protocol, role, dpi, head_odometer_um,
                     head_max_um, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 9100, 'ZPL', 'PRIMARY', 203, 0, 50000000000, 'ONLINE',
                         '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [id, pool_id, &format!("{id} name"), host],
            )
            .expect("insert old printer");
    }

    async fn start(&self) -> EdgeServerHandle {
        EdgeServer::new(
            self.store.clone(),
            Arc::new(SystemClock),
            EdgeServerConfig::default(),
        )
        .expect("server")
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn")
    }

    async fn remove(
        &self,
        handle: &EdgeServerHandle,
        auth: &str,
        pool_id: &str,
        id: &str,
    ) -> (u16, String) {
        let path = format!("/api/v1/pools/{pool_id}/printers/{id}");
        http(handle.local_addr(), "DELETE", &path, auth, &Value::Null).await
    }

    /// Reads from the API which printers `pool-1` has.
    async fn live_printer_ids(&self, handle: &EdgeServerHandle) -> Vec<String> {
        let path = "/api/v1/pools/pool-1";
        let (status, body) = http(
            handle.local_addr(),
            "GET",
            path,
            &self.operator,
            &Value::Null,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        let pool: Value = serde_json::from_str(&body).expect("pool JSON");
        let live = pool["live_printers"].as_array().expect("live printers");
        live.iter()
            .map(|p| p["id"].as_str().expect("printer id").to_owned())
            .collect()
    }
}

async fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    auth: &str,
    body: &Value,
) -> (u16, String) {
    let body = if body.is_null() {
        String::new()
    } else {
        body.to_string()
    };
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nAuthorization: {auth}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(req.as_bytes())
        .await
        .expect("write request");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("HTTP delimiter");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("HTTP status");
    (status, body.to_owned())
}

async fn mock_printer() -> VirtualPrinterHandle {
    let any_port = SocketAddr::new(LOOPBACK, 0);
    VirtualPrinter::spawn(
        VirtualPrinterConfig::new("MOCK")
            .with_tcp_bind(any_port)
            .with_snmp_bind(any_port),
    )
    .await
    .expect("spawn mock printer")
}

async fn print(handle: &EdgeServerHandle, auth: &str, pool_id: &str, job: &str) -> (u16, String) {
    let body = json!({
        "pool_id": pool_id,
        "idempotency_key": format!("{pool_id}-{job}"),
        "raw_payload": "^XA^FO20,20^FDTEST^FS^XZ",
        "quantity": 1,
    });
    http(handle.local_addr(), "POST", "/api/v1/print", auth, &body).await
}

fn by_id<'a>(list: &'a Value, id: &str) -> &'a Value {
    list.as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == id))
        .expect("entry with this id")
}

fn printer(id: &str, host: &str, port: u16) -> Value {
    json!({
        "id": id,
        "name": format!("{id} name"),
        "host": host,
        "port": port,
        "protocol": "ZPL",
        "role": "PRIMARY",
        "dpi": 203,
        "head_max_um": 50_000_000_000_i64,
    })
}

#[tokio::test]
async fn a_printer_with_a_host_name_is_refused_and_leaves_its_id_free() {
    let rig = rig();
    rig.add_pool("pool-1");
    let handle = rig.start().await;
    let printers = "/api/v1/pools/pool-1/printers";

    for host in ["printer.local", "10.0.0.300", "10.0.0.5:9100"] {
        let (status, body) = http(
            handle.local_addr(),
            "POST",
            printers,
            &rig.admin,
            &printer("prn-a", host, 9),
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert!(body.contains("prn-a name"), "{body}");
        assert!(body.contains(host), "{body}");
    }
    let saved = rig.store.list_printer_endpoints(None).expect("list");
    assert_eq!(saved.len(), 0);

    for (id, host) in [("prn-a", "127.0.0.1"), ("prn-b", "::1")] {
        let (status, body) = http(
            handle.local_addr(),
            "POST",
            printers,
            &rig.admin,
            &printer(id, host, 9),
        )
        .await;
        assert_eq!(status, 201, "{body}");
    }
}

#[tokio::test]
async fn an_old_printer_with_a_host_name_is_faulty_and_the_others_print() {
    let rig = rig();
    rig.add_pool("pool-1");
    rig.add_pool("pool-2");
    rig.insert_old_printer("pool-1", "prn-old", "printer.local");
    let mut mocks = Vec::new();
    for (pool, id) in [("pool-1", "prn-ok"), ("pool-2", "prn-far")] {
        let mock = mock_printer().await;
        rig.add_printer(pool, id, mock.tcp_addr());
        mocks.push(mock);
    }

    let handle = rig.start().await;
    for (pool, mock) in [("pool-1", &mocks[0]), ("pool-2", &mocks[1])] {
        let (status, body) = print(&handle, &rig.admin, pool, "job-1").await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(mock.printed_count().await, 1);
    }

    let (status, body) = http(
        handle.local_addr(),
        "GET",
        "/api/v1/pools/pool-1",
        &rig.operator,
        &Value::Null,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let pool: Value = serde_json::from_str(&body).expect("pool JSON");
    assert_eq!(by_id(&pool["endpoints"], "prn-old")["status"], "FAULT");
    let health = &by_id(&pool["live_printers"], "prn-old")["health"];
    assert_eq!(health["state"], "faulted");
    assert!(health.to_string().contains("printer.local"), "{health}");
    let health = &by_id(&pool["live_printers"], "prn-ok")["health"];
    assert_eq!(health["state"], "online");
}

#[tokio::test]
async fn a_pool_whose_only_printer_has_a_host_name_says_why_it_cannot_print() {
    let rig = rig();
    rig.add_pool("pool-1");
    rig.insert_old_printer("pool-1", "prn-old", "printer.local");
    let handle = rig.start().await;
    let addr = handle.local_addr();
    let self_test = "/api/v1/system/self-test";

    let (status, body) = http(addr, "GET", self_test, &rig.admin, &Value::Null).await;
    assert_eq!(status, 200, "{body}");

    let failover = json!({ "from_printer_id": "prn-old" });
    for (status, body) in [
        print(&handle, &rig.admin, "pool-1", "job-1").await,
        http(
            addr,
            "POST",
            "/api/v1/pools/pool-1/failover",
            &rig.operator,
            &failover,
        )
        .await,
        http(
            addr,
            "POST",
            "/api/v1/pools/pool-1/printers/prn-old/recover",
            &rig.operator,
            &Value::Null,
        )
        .await,
    ] {
        assert_eq!(status, 409, "{body}");
        assert!(body.contains("printer.local"), "{body}");
    }

    // Saved behind the back of the server, so the pool has no spooler for it yet.
    let mock = mock_printer().await;
    rig.add_printer("pool-1", "prn-ok", mock.tcp_addr());
    let (status, body) = http(addr, "GET", self_test, &rig.admin, &Value::Null).await;
    assert_eq!(status, 503, "{body}");

    let (status, body) = print(&handle, &rig.admin, "pool-1", "job-1").await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(mock.printed_count().await, 1);
}

#[test]
fn the_installed_program_warns_about_an_old_printer_with_a_host_name() {
    let rig = rig();
    rig.add_pool("pool-1");
    rig.insert_old_printer("pool-1", "prn-old", "printer.local");

    let mut edge = Command::new(env!("CARGO_BIN_EXE_zetik-edge"))
        .env_clear()
        .args(["serve", "--bind", "127.0.0.1:0", "--db"])
        .arg(&rig.db)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start zetik-edge");
    let mut started = String::new();
    let _ = BufReader::new(edge.stdout.take().expect("stdout"))
        .read_line(&mut started)
        .expect("read stdout");
    edge.kill().expect("stop zetik-edge");
    let out = edge.wait_with_output().expect("read stderr");

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(started.contains("listening"), "{started}{stderr}");
    for named in ["pool-1", "prn-old name", "printer.local"] {
        assert!(stderr.contains(named), "{stderr}");
    }
}

#[tokio::test]
async fn a_removed_printer_leaves_its_pool_at_once_and_for_good() {
    let rig = rig();
    rig.add_pool("pool-1");
    rig.insert_old_printer("pool-1", "prn-old", "printer.local");
    let mocks = [mock_printer().await, mock_printer().await];
    rig.add_printer("pool-1", "prn-gone", mocks[0].tcp_addr());
    rig.add_printer("pool-1", "prn-stays", mocks[1].tcp_addr());
    let handle = rig.start().await;

    for id in ["prn-old", "prn-gone"] {
        let (status, body) = rig.remove(&handle, &rig.admin, "pool-1", id).await;
        assert_eq!(status, 204, "{body}");
    }
    let (status, body) = print(&handle, &rig.admin, "pool-1", "job-1").await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(mocks[0].printed_count().await, 0);
    assert_eq!(mocks[1].printed_count().await, 1);
    assert_eq!(rig.live_printer_ids(&handle).await, ["prn-stays"]);

    handle.shutdown().await;
    let handle = rig.start().await;
    assert_eq!(rig.live_printer_ids(&handle).await, ["prn-stays"]);
}

#[tokio::test]
async fn a_pool_stops_printing_when_its_last_printer_is_removed() {
    let rig = rig();
    rig.add_pool("pool-1");
    let mock = mock_printer().await;
    rig.add_printer("pool-1", "prn-a", mock.tcp_addr());
    let handle = rig.start().await;

    let (status, body) = rig.remove(&handle, &rig.admin, "pool-1", "prn-a").await;
    assert_eq!(status, 204, "{body}");
    let (status, body) = print(&handle, &rig.admin, "pool-1", "job-1").await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(mock.printed_count().await, 0);
}

#[tokio::test]
async fn a_printer_removal_that_cannot_be_done_changes_nothing() {
    let rig = rig();
    rig.add_pool("pool-1");
    rig.add_pool("pool-2");
    let mock = mock_printer().await;
    rig.add_printer("pool-1", "prn-a", mock.tcp_addr());
    let _ = rig
        .store
        .create_coder_endpoint(CreatePrinterEndpointInput {
            id: Some("coder-1".to_owned()),
            pool_id: "pool-1".to_owned(),
            name: "Line 1 coder".to_owned(),
            host: "127.0.0.1".to_owned(),
            port: 9,
            protocol: "CODER_VIDEOJET".to_owned(),
            role: PoolRole::Primary,
            dpi: 203,
            head_max_um: 50_000_000_000,
        })
        .expect("create coder");
    let handle = rig.start().await;

    for (auth, pool, id, expected) in [
        (&rig.operator, "pool-1", "prn-a", 403),
        (&rig.admin, "pool-1", "prn-unknown", 404),
        (&rig.admin, "pool-2", "prn-a", 404),
        (&rig.admin, "pool-1", "coder-1", 404),
    ] {
        let (status, body) = rig.remove(&handle, auth, pool, id).await;
        assert_eq!(status, expected, "{pool}/{id}: {body}");
    }

    let (status, body) = print(&handle, &rig.admin, "pool-1", "job-1").await;
    assert_eq!(status, 201, "{body}");
    let (status, body) = rig.remove(&handle, &rig.admin, "pool-1", "prn-a").await;
    assert_eq!(status, 409, "{body}");
    assert!(body.contains("a print job"), "{body}");

    let saved = rig.store.list_printer_endpoints(None).expect("list");
    assert_eq!(saved.len(), 2);
    let (status, body) = print(&handle, &rig.admin, "pool-1", "job-2").await;
    assert_eq!(status, 201, "{body}");
}

#[test]
fn a_job_that_ends_after_the_removal_of_its_printer_is_completed() {
    let rig = rig();
    rig.add_pool("pool-1");
    rig.add_printer("pool-1", "prn-a", SocketAddr::new(LOOPBACK, 9));
    let IdempotencyReservation::Created(job) = rig
        .store
        .reserve_print_job(ReservePrintJobInput {
            idempotency_key: "job-1".to_owned(),
            payload_hash: [7; 32],
            template_commit_id: None,
            pool_id: "pool-1".to_owned(),
            quantity: 1,
            source: "REST".to_owned(),
        })
        .expect("reserve job")
    else {
        unreachable!("the key is new");
    };

    rig.store
        .delete_printer_endpoint("pool-1", "prn-a")
        .expect("remove printer");
    rig.store
        .complete_print_job(&job.id, Some("prn-a"), 1)
        .expect("complete job");

    let job = rig.store.get_print_job(&job.id).expect("read job");
    let job = job.expect("job is kept");
    assert_eq!(job.status, "COMPLETED");
    assert_eq!(job.printed_count, 1);
    assert_eq!(job.printer_endpoint_id, None);
}
