//! License status and `.zlic` administration routes over the neutral `LicensePort`
//! (issue #150).
//!
//! A scripted port stands in for the Enterprise runtime, so these tests cover only the
//! HTTP contract: authorization, error mapping, Fountain Code progress and ledger audit.

// Rust guideline compliant 2026-12-11

#![expect(
    clippy::expect_used,
    reason = "integration tests panic via expect on setup and assertions"
)]

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use tempfile::{TempDir, tempdir};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use zetik_crypto::{CompositeSigningKey, SuiteId};
use zetik_edge::{
    ApiKeyScope, EdgeServer, EdgeServerConfig, EdgeStore, EdgeStoreConfig, FountainIngest,
    FountainReception, LICENSE_EVENT_TYPE, LicenseAdminError, LicenseAuditEvent, LicenseDetails,
    LicensePort, LicenseStatus, ManualClock, decode_deterministic_cbor,
};

/// 2026-12-11T00:00:00Z.
const T0_MS: i64 = 1_796_947_200_000;
const EXPIRES_MS: i64 = T0_MS + 365 * 86_400_000;
const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn license_admin_types_are_send_and_sync() {
    assert_send_sync::<LicenseAdminError>();
    assert_send_sync::<FountainReception>();
    assert_send_sync::<FountainIngest>();
    assert_send_sync::<LicenseDetails>();
    assert_send_sync::<LicenseAuditEvent>();
}

#[derive(Debug, Default)]
struct ScriptState {
    installed: Option<Vec<u8>>,
    frames: Vec<String>,
    audit: Vec<LicenseAuditEvent>,
}

/// Port that accepts `.zlic` bodies equal to `GOOD`, needs two Fountain frames and
/// queues one audit event per successful call.
#[derive(Debug, Default)]
struct ScriptedPort {
    state: Mutex<ScriptState>,
}

const GOOD: &[u8] = b"good-zlic";

impl ScriptedPort {
    fn audit(state: &mut ScriptState, action: &str, actor_id: &str) {
        state.audit.push(LicenseAuditEvent {
            action: action.to_owned(),
            actor_id: actor_id.to_owned(),
            attributes: BTreeMap::from([("license_id".to_owned(), "lic-1".to_owned())]),
        });
    }
}

impl LicensePort for ScriptedPort {
    fn status(&self) -> LicenseStatus {
        let state = self.state.lock().expect("lock");
        if state.installed.is_some() {
            LicenseStatus::Valid {
                expires_at_unix_ms: EXPIRES_MS,
            }
        } else {
            LicenseStatus::Community
        }
    }

    fn details(&self) -> LicenseDetails {
        let status = self.status();
        let state = self.state.lock().expect("lock");
        LicenseDetails {
            status,
            edition: if state.installed.is_some() {
                "enterprise".to_owned()
            } else {
                "community".to_owned()
            },
            license_id: state.installed.as_ref().map(|_| "lic-1".to_owned()),
            tenant_id: None,
            max_sites: state.installed.as_ref().map(|_| 12),
            hardware_fingerprint: Some("hw-fp".to_owned()),
            fountain: (!state.frames.is_empty()).then_some(FountainReception {
                recovered: state.frames.len(),
                needed: 2,
            }),
        }
    }

    fn install_license(
        &self,
        zlic: &[u8],
        actor_id: &str,
    ) -> Result<LicenseStatus, LicenseAdminError> {
        if zlic != GOOD {
            return Err(LicenseAdminError::Rejected("signature mismatch".to_owned()));
        }
        let mut state = self.state.lock().expect("lock");
        state.installed = Some(zlic.to_vec());
        Self::audit(&mut state, "LICENSE_INSTALLED", actor_id);
        drop(state);
        Ok(self.status())
    }

    fn push_fountain_frame(
        &self,
        frame: &str,
        actor_id: &str,
    ) -> Result<FountainIngest, LicenseAdminError> {
        if !frame.starts_with("ZF1:") {
            return Err(LicenseAdminError::Conflict("other session".to_owned()));
        }
        let mut state = self.state.lock().expect("lock");
        state.frames.push(frame.to_owned());
        if state.frames.len() < 2 {
            return Ok(FountainIngest::Pending(FountainReception {
                recovered: state.frames.len(),
                needed: 2,
            }));
        }
        state.frames.clear();
        state.installed = Some(GOOD.to_vec());
        Self::audit(&mut state, "LICENSE_INSTALLED", actor_id);
        Ok(FountainIngest::Installed(LicenseStatus::Valid {
            expires_at_unix_ms: EXPIRES_MS,
        }))
    }

    fn reset_fountain(&self) -> Result<(), LicenseAdminError> {
        self.state.lock().expect("lock").frames.clear();
        Ok(())
    }

    fn import_delegation(&self, cert: &[u8], actor_id: &str) -> Result<String, LicenseAdminError> {
        if cert.is_empty() {
            return Err(LicenseAdminError::Rejected("empty certificate".to_owned()));
        }
        let mut state = self.state.lock().expect("lock");
        Self::audit(&mut state, "DELEGATION_IMPORTED", actor_id);
        Ok("ldc-1".to_owned())
    }

    fn rebind_fingerprint(&self, actor_id: &str) -> Result<String, LicenseAdminError> {
        let mut state = self.state.lock().expect("lock");
        Self::audit(&mut state, "FINGERPRINT_REBOUND", actor_id);
        Ok("hw-fp-2".to_owned())
    }

    fn drain_audit_events(&self) -> Vec<LicenseAuditEvent> {
        std::mem::take(&mut self.state.lock().expect("lock").audit)
    }
}

struct Rig {
    store: EdgeStore,
    server: EdgeServer,
    admin: String,
    operator: String,
    _dir: TempDir,
}

fn rig(port: Option<Arc<dyn LicensePort>>) -> Rig {
    let dir = tempdir().expect("tempdir");
    let clock = Arc::new(ManualClock::new(T0_MS));
    let store = EdgeStore::open(
        &EdgeStoreConfig::new(dir.path().join("edge.db")),
        CompositeSigningKey::from_seed(SuiteId::Ed25519MlDsa65, &[150_u8; 64]).expect("key"),
        clock.clone(),
    )
    .expect("store");
    let admin = store
        .create_api_key("license-admin", ApiKeyScope::Admin, None, "test-bootstrap")
        .expect("admin key");
    let operator = store
        .create_api_key("license-op", ApiKeyScope::Supervise, None, "test-bootstrap")
        .expect("operator key");
    let mut config = EdgeServerConfig::default();
    if let Some(port) = port {
        config.license = port;
    }
    let server = EdgeServer::new(store.clone(), clock, config).expect("server");
    Rig {
        store,
        server,
        admin: format!("Bearer {}", admin.api_key),
        operator: format!("Bearer {}", operator.api_key),
        _dir: dir,
    }
}

struct RawResponse {
    status: u16,
    body: String,
}

impl RawResponse {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).expect("JSON body")
    }
}

async fn call(addr: SocketAddr, method: &str, path: &str, auth: &str, body: &[u8]) -> RawResponse {
    let mut stream = TcpStream::connect(addr).await.expect("connect edge");
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/octet-stream\r\nAuthorization: {auth}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await.expect("write head");
    stream.write_all(body).await.expect("write body");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.expect("read response");
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("HTTP delimiter");
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .expect("HTTP status");
    RawResponse {
        status,
        body: String::from_utf8_lossy(&raw[split + 4..]).into_owned(),
    }
}

fn license_rows(store: &EdgeStore) -> Vec<String> {
    store
        .read_ledger_entries(1, 100)
        .expect("read ledger")
        .into_iter()
        .filter(|entry| entry.event_type == LICENSE_EVENT_TYPE)
        .map(|entry| {
            format!(
                "{}:{:?}",
                entry.actor_id,
                decode_deterministic_cbor(&entry.payload_cbor).expect("payload")
            )
        })
        .collect()
}

#[tokio::test]
async fn community_status_is_readable_and_every_mutation_names_enterprise() {
    let rig = rig(None);
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let status = call(addr, "GET", "/api/v1/license", &rig.operator, b"").await;
    let mutations = [
        ("POST", "/api/v1/license/zlic", GOOD),
        (
            "POST",
            "/api/v1/license/fountain/frames",
            b"ZF1:a".as_slice(),
        ),
        ("DELETE", "/api/v1/license/fountain", b"".as_slice()),
        ("POST", "/api/v1/license/delegations", b"cert".as_slice()),
        ("POST", "/api/v1/license/rebind", b"".as_slice()),
    ];
    let mut refusals = Vec::new();
    for (method, path, body) in mutations {
        refusals.push(call(addr, method, path, &rig.admin, body).await);
    }
    handle.shutdown().await;

    assert_eq!(status.status, 200, "{}", status.body);
    assert_eq!(status.json()["status"], "community");
    assert_eq!(status.json()["edition"], "community");
    assert!(status.json()["hardware_fingerprint_qr_svg"].is_null());
    for refusal in refusals {
        assert_eq!(refusal.status, 403, "{}", refusal.body);
        assert!(refusal.body.contains("Enterprise"), "{}", refusal.body);
    }
    assert_eq!(license_rows(&rig.store), Vec::<String>::new());
}

#[tokio::test]
async fn zlic_upload_needs_admin_installs_and_is_audited() {
    let rig = rig(Some(Arc::new(ScriptedPort::default())));
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let as_operator = call(addr, "POST", "/api/v1/license/zlic", &rig.operator, GOOD).await;
    let rejected = call(addr, "POST", "/api/v1/license/zlic", &rig.admin, b"forged").await;
    let installed = call(addr, "POST", "/api/v1/license/zlic", &rig.admin, GOOD).await;
    let status = call(addr, "GET", "/api/v1/license", &rig.operator, b"").await;
    handle.shutdown().await;

    assert_eq!(as_operator.status, 403, "{}", as_operator.body);
    assert_eq!(rejected.status, 400, "{}", rejected.body);
    assert!(
        rejected.body.contains("signature mismatch"),
        "{}",
        rejected.body
    );
    assert_eq!(installed.status, 200, "{}", installed.body);
    assert_eq!(installed.json()["status"], "valid");
    assert_eq!(installed.json()["license_id"], "lic-1");
    assert_eq!(installed.json()["max_sites"], 12);
    assert_eq!(installed.json()["expires_at_unix_ms"], EXPIRES_MS);
    assert_eq!(status.json()["edition"], "enterprise");
    let qr = status.json()["hardware_fingerprint_qr_svg"]
        .as_str()
        .expect("fingerprint QR SVG")
        .to_owned();
    assert!(qr.starts_with("<svg"), "{qr}");
    assert!(qr.contains("<path"), "{qr}");
    let rows = license_rows(&rig.store);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].contains("LICENSE_INSTALLED"), "{rows:?}");
    assert!(rows[0].contains("lic-1"), "{rows:?}");
}

#[tokio::test]
async fn fountain_frames_report_progress_then_install_once_complete() {
    let rig = rig(Some(Arc::new(ScriptedPort::default())));
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();
    let path = "/api/v1/license/fountain/frames";

    let first = call(addr, "POST", path, &rig.admin, b"ZF1:a\n").await;
    let progress = call(addr, "GET", "/api/v1/license", &rig.admin, b"").await;
    let foreign = call(addr, "POST", path, &rig.admin, b"ZF9:x").await;
    let reset = call(addr, "DELETE", "/api/v1/license/fountain", &rig.admin, b"").await;
    let restart = call(addr, "POST", path, &rig.admin, b"ZF1:b").await;
    let last = call(addr, "POST", path, &rig.admin, b"ZF1:c").await;
    let oversize = call(addr, "POST", path, &rig.admin, &[b'A'; 8_192]).await;
    handle.shutdown().await;

    assert_eq!(first.status, 200, "{}", first.body);
    assert_eq!(first.json()["complete"], false);
    assert_eq!(first.json()["recovered"], 1);
    assert_eq!(first.json()["needed"], 2);
    assert_eq!(progress.json()["fountain"]["recovered"], 1);
    assert_eq!(foreign.status, 409, "{}", foreign.body);
    assert_eq!(reset.status, 204, "{}", reset.body);
    assert_eq!(restart.json()["recovered"], 1, "reset discarded frame a");
    assert_eq!(last.status, 200, "{}", last.body);
    assert_eq!(last.json()["complete"], true);
    assert_eq!(last.json()["license"]["status"], "valid");
    assert_eq!(oversize.status, 413, "{}", oversize.body);
    assert_eq!(license_rows(&rig.store).len(), 1);
}

#[tokio::test]
async fn fountain_frame_keeps_a_trailing_base45_space_and_drops_only_line_breaks() {
    let port = Arc::new(ScriptedPort::default());
    let rig = rig(Some(port.clone()));
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let resp = call(
        addr,
        "POST",
        "/api/v1/license/fountain/frames",
        &rig.admin,
        b"ZF1:a \r\n",
    )
    .await;
    handle.shutdown().await;

    assert_eq!(resp.status, 200, "{}", resp.body);
    let frames = port.state.lock().expect("lock").frames.clone();
    assert_eq!(frames, vec!["ZF1:a ".to_owned()]);
}

#[tokio::test]
async fn delegation_import_and_rebind_answer_identifiers_and_are_audited() {
    let rig = rig(Some(Arc::new(ScriptedPort::default())));
    let handle = rig
        .server
        .spawn(SocketAddr::new(LOOPBACK, 0))
        .await
        .expect("spawn");
    let addr = handle.local_addr();

    let empty = call(addr, "POST", "/api/v1/license/delegations", &rig.admin, b"").await;
    let imported = call(
        addr,
        "POST",
        "/api/v1/license/delegations",
        &rig.admin,
        b"c",
    )
    .await;
    let rebound = call(addr, "POST", "/api/v1/license/rebind", &rig.admin, b"").await;
    handle.shutdown().await;

    assert_eq!(empty.status, 400, "{}", empty.body);
    assert_eq!(imported.status, 201, "{}", imported.body);
    assert_eq!(imported.json()["cert_id"], "ldc-1");
    assert_eq!(rebound.status, 200, "{}", rebound.body);
    assert_eq!(rebound.json()["hardware_fingerprint"], "hw-fp-2");
    let rows = license_rows(&rig.store);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows[0].contains("DELEGATION_IMPORTED"), "{rows:?}");
    assert!(rows[1].contains("FINGERPRINT_REBOUND"), "{rows:?}");
}
